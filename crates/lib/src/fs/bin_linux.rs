// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! The trash of a volume as freedesktop.org's *Trash specification* 1.0 defines it for a
//! volume's top folder (`y4-writers.md` section 2.3): `.Trash-<uid>/files` holds the items,
//! `.Trash-<uid>/info/<name>.trashinfo` says where each was and when it went. ext, XFS, Btrfs
//! and F2FS use it, and FAT, exFAT and UDF when the system deleting is Linux.
//!
//! The record is written before the item moves, so a cut-off write can leave a record with no
//! item (listed as such) and never an item that no list shows. A record read from a disk is
//! hostile: its size is bounded and its path is used only when it is relative to the volume's
//! top folder and every name in it is sound.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::ops::ControlFlow;
use std::time::{SystemTime, UNIX_EPOCH};

use super::bin::{BinKind, TrashTarget, Trashed, is_folder, uid_of};
use super::bin_items::{BinEntry, items_of, read_all, sound_name, split_path};
use super::writable::local_utc_offset_secs;
use crate::error::{Error, Result};
use crate::fs::{
    FileSystem, FileSystemWrite, NewFile, NewTimes, NodeId, NodeKind, Owner, Timestamp, UnixMeta,
};

/// What the name of a user's trash folder begins with.
const PREFIX: &str = ".Trash-";
/// What the name of a record ends with.
const SUFFIX: &str = ".trashinfo";
/// The longest name, in bytes, on the formats that use this trash.
const MAX_NAME_BYTES: usize = 255;
/// Most bytes read of a record: a 4096-byte path, every byte escaped, and the rest.
const MAX_RECORD_BYTES: u64 = 16 * 1024;
/// Names tried for a clash before giving up.
const MAX_NAME_TRIES: u32 = 1000;
/// Seconds in a day.
const DAY: i64 = 86_400;

fn folder_name(uid: u32) -> String {
    format!("{PREFIX}{uid}")
}

/// True for the name of a trash folder in a volume's top folder.
pub(super) fn is_bin_name(name: &str) -> bool {
    name == ".Trash" || name.strip_prefix(PREFIX).and_then(uid_of).is_some()
}

/// Where a delete goes: `.Trash-<uid>` in the top folder, there or to be made.
pub(super) fn target(fs: &dyn FileSystem, uid: u32, gid: u32) -> TrashTarget {
    let name = folder_name(uid);
    match fs.lookup(fs.root(), &name) {
        Ok(Some(node)) if !is_folder(fs, node) => TrashTarget::Unavailable(format!(
            "the volume has a file called {name} where its bin folder should be"
        )),
        Ok(folder) => TrashTarget::Freedesktop {
            folder,
            name,
            owner: Owner {
                user: uid,
                group: gid,
                mode: 0o700,
            },
        },
        Err(_) => TrashTarget::Unavailable("the volume's top folder could not be read".into()),
    }
}

/// The folder `name` in `parent`, made for `owner` when it is not there.
fn folder_in(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    parent: NodeId,
    name: &str,
    owner: Owner,
) -> Result<NodeId> {
    match fs.lookup(parent, name)? {
        Some(node) if is_folder(fs, node) => Ok(node),
        Some(_) => Err(Error::unsupported(format!(
            "\"{name}\" is a file where a folder of the bin should be"
        ))),
        None => writer.create_dir_as(parent, name, &NewTimes::default(), owner),
    }
}

/// The `n`th name to try in the bin for `name` ("name", "name 2", ..., before a file's
/// extension), cut so that its record's name still fits.
fn fitted(name: &str, n: u32, is_dir: bool) -> String {
    let room = MAX_NAME_BYTES.saturating_sub(SUFFIX.len());
    let (mut stem, mut ext) = match name.rfind('.') {
        Some(dot) if !is_dir && dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    // An "extension" that would take most of the room is part of the name.
    if ext.len() > 64 {
        (stem, ext) = (name, "");
    }
    let tail = if n > 1 {
        format!(" {n}{ext}")
    } else {
        ext.to_owned()
    };
    let keep = room.saturating_sub(tail.len());
    let mut kept = String::new();
    for c in stem.chars() {
        if kept.len().saturating_add(c.len_utf8()) > keep {
            break;
        }
        kept.push(c);
    }
    kept.push_str(&tail);
    kept
}

/// `parts` as the value of `Path=`: relative to the top folder, every byte outside the
/// unreserved set escaped.
fn encode_path(parts: &[&str]) -> String {
    let mut out = String::new();
    for (at, part) in parts.iter().enumerate() {
        if at > 0 {
            out.push('/');
        }
        for byte in part.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                out.push(char::from(byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

fn decode_path(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        let high = digit(bytes.next())?;
        let low = digit(bytes.next())?;
        out.push(u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?);
    }
    String::from_utf8(out).ok()
}

/// The date of day `days` after 1970-01-01 (the proleptic Gregorian calendar).
#[allow(clippy::arithmetic_side_effects)] // `days` comes from seconds clamped to four-digit years, so every step stays far inside i64
fn date_of(days: i64) -> (i64, i64, i64) {
    // Days from 0000-03-01, so that a leap day ends its year.
    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The days from 1970-01-01 to a date of a four-digit year.
#[allow(clippy::arithmetic_side_effects)] // the year has four digits, the month and day are range-checked by the one caller
fn days_of(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `seconds` of local time since 1970 as `YYYY-MM-DDThh:mm:ss`.
#[allow(clippy::arithmetic_side_effects)] // `seconds` is clamped to four-digit years just below
fn date_text(seconds: i64) -> String {
    // Kept inside four-digit years.
    let seconds = seconds.clamp(0, 253_402_300_799);
    let (year, month, day) = date_of(seconds.div_euclid(DAY));
    let time = seconds.rem_euclid(DAY);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

/// The local seconds since 1970 of a `DeletionDate`, or `None` when it is not one.
#[allow(clippy::arithmetic_side_effects)] // every field is at most four digits and range-checked
fn parse_date(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 19 {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<i64> {
        let digits = bytes.get(from..to)?;
        digits.iter().all(u8::is_ascii_digit).then_some(())?;
        std::str::from_utf8(digits).ok()?.parse().ok()
    };
    let marks = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if marks.iter().any(|&(at, mark)| bytes.get(at) != Some(&mark)) {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let sound = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    sound.then(|| days_of(year, month, day) * DAY + hour * 3600 + minute * 60 + second)
}

fn record_of(path: &[&str], deleted_local: i64) -> Vec<u8> {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encode_path(path),
        date_text(deleted_local)
    )
    .into_bytes()
}

/// What a record says: the path and the local deletion time, each when it is sound.
#[derive(Debug, Default, PartialEq, Eq)]
struct Record {
    /// Relative to the volume's top folder.
    path: Option<String>,
    deleted_local: Option<i64>,
}

fn parse_record(bytes: &[u8]) -> Record {
    let mut record = Record::default();
    let Ok(text) = std::str::from_utf8(bytes) else {
        return record;
    };
    let mut lines = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    if lines.next() != Some("[Trash Info]") {
        return record;
    }
    let (mut path, mut date) = (None, None);
    for line in lines {
        if line.starts_with('[') {
            break;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        // The first of each key counts.
        match key.trim_end() {
            "Path" => path = path.or(Some(value.trim_start())),
            "DeletionDate" => date = date.or(Some(value.trim_start())),
            _ => {}
        }
    }
    // An absolute path belongs to a mount point, not to this volume.
    record.path = path
        .and_then(decode_path)
        .filter(|path| !path.starts_with('/'));
    record.deleted_local = date.and_then(parse_date);
    record
}

/// One item on its way into the bin.
struct Move {
    node: NodeId,
    data_name: String,
    record: Vec<u8>,
}

/// Moves `items` (node and name) of the folder `from_path` into the trash `name` of the top
/// folder, making it when needed: for each a record, then a rename, committed together where
/// the volume batches. `utc_offset_secs` is added to UTC for the record's local time. Stops at
/// the first error: what was committed stays moved. A rename refused here takes its record
/// with it.
pub(super) fn move_into(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    name: &str,
    owner: Owner,
    from_path: &[String],
    items: &[(NodeId, String)],
    utc_offset_secs: i32,
) -> Result<Trashed> {
    if from_path.first().is_some_and(|first| is_bin_name(first)) {
        return Err(Error::unsupported(
            "these items are already in the bin: delete them for good instead",
        ));
    }
    let container = folder_in(fs, writer, fs.root(), name, owner)?;
    let files = folder_in(fs, writer, container, "files", owner)?;
    let info = folder_in(fs, writer, container, "info", owner)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let local = i64::try_from(now.as_secs())
        .unwrap_or(i64::MAX)
        .saturating_add(i64::from(utc_offset_secs));

    // Every name and record is made before the first move.
    let mut taken: HashSet<String> = HashSet::new();
    let mut moves = Vec::with_capacity(items.len());
    for (node, original) in items {
        let is_dir = matches!(fs.metadata(*node)?.kind, NodeKind::Directory);
        let free = |folder: NodeId, name: &str| match writer.check_name(folder, name) {
            Ok(()) => Ok(true),
            Err(Error::AlreadyExists { .. }) => Ok(false),
            Err(other) => Err(other),
        };
        let mut chosen = None;
        for n in 1..=MAX_NAME_TRIES {
            let candidate = fitted(original, n, is_dir);
            if !taken.contains(&candidate.to_lowercase())
                && free(files, &candidate)?
                && free(info, &format!("{candidate}{SUFFIX}"))?
            {
                chosen = Some(candidate);
                break;
            }
        }
        let data_name =
            chosen.ok_or_else(|| Error::unsupported("the bin has too many items of that name"))?;
        taken.insert(data_name.to_lowercase());
        let mut path: Vec<&str> = from_path.iter().map(String::as_str).collect();
        path.push(original);
        moves.push(Move {
            node: *node,
            data_name,
            record: record_of(&path, local),
        });
    }

    writer.batch(&mut |w| {
        for item in &moves {
            let spec = NewFile {
                len: item.record.len() as u64,
                unix: Some(UnixMeta {
                    mode: 0o600,
                    uid: owner.user,
                    gid: owner.group,
                }),
                ..NewFile::default()
            };
            let record = w.create_file_with(
                info,
                &format!("{}{SUFFIX}", item.data_name),
                &mut Cursor::new(&item.record),
                &spec,
                &mut |_| ControlFlow::Continue(()),
            )?;
            if let Err(error) = w.rename(item.node, files, &item.data_name) {
                // Best effort: the rename's own error is what the person is told.
                let _ = w.remove(record);
                return Err(error);
            }
        }
        Ok(())
    })?;
    Ok(Trashed {
        folder: files,
        names: moves.into_iter().map(|item| item.data_name).collect(),
        put_back: false,
    })
}

/// Every item of every user's trash in the volume's top folder.
pub(super) fn entries(
    fs: &dyn FileSystem,
    out: &mut Vec<BinEntry>,
    budget: &mut usize,
) -> Result<()> {
    // The top folder is not the bin: it has its own allowance.
    let mut top = *budget;
    let mut bins: Vec<(u32, NodeId)> = items_of(fs, fs.root(), &mut top)?
        .into_iter()
        .filter(|item| item.dir)
        .filter_map(|item| Some((uid_of(item.name.strip_prefix(PREFIX)?)?, item.node)))
        .collect();
    bins.sort_by_key(|&(uid, _)| uid);
    for (_, container) in bins {
        let folder = |name: &str| -> Result<Option<NodeId>> {
            Ok(fs
                .lookup(container, name)?
                .filter(|&node| is_folder(fs, node)))
        };
        let (files, info) = (folder("files")?, folder("info")?);
        let items = match files {
            Some(files) => items_of(fs, files, budget)?,
            None => Vec::new(),
        };
        let records = match info {
            Some(info) => items_of(fs, info, budget)?,
            None => Vec::new(),
        };
        let bin = files.unwrap_or(container);
        let by_name: HashMap<&str, usize> = items
            .iter()
            .enumerate()
            .map(|(at, item)| (item.name.as_str(), at))
            .collect();
        let mut paired = vec![false; items.len()];
        for entry in records.iter().filter(|entry| !entry.dir) {
            let Some(name) = entry.name.strip_suffix(SUFFIX).filter(|n| sound_name(n)) else {
                continue;
            };
            let found = by_name.get(name).copied();
            if let Some(flag) = found.and_then(|at| paired.get_mut(at)) {
                *flag = true;
            }
            let thing = found.and_then(|at| items.get(at));
            let record = read_all(fs, entry.node, MAX_RECORD_BYTES.saturating_add(1))
                .filter(|bytes| bytes.len() as u64 <= MAX_RECORD_BYTES)
                .map(|bytes| parse_record(&bytes))
                .unwrap_or_default();
            let place = record
                .path
                .as_deref()
                .and_then(|path| split_path(path, false))
                .and_then(|mut parts| {
                    let name = parts.pop()?;
                    Some((parts, name))
                });
            let (folder, original) = match place {
                Some((folder, name)) => (Some(folder), Some(name)),
                None => (None, None),
            };
            out.push(BinEntry {
                kind: BinKind::Linux,
                bin,
                node: thing.map(|thing| thing.node),
                record: Some(entry.node),
                name: name.to_owned(),
                original_name: original,
                original_folder: folder,
                deleted: record.deleted_local.map(|local| {
                    Timestamp::from_unix(
                        local.saturating_sub(i64::from(local_utc_offset_secs())),
                        0,
                    )
                }),
                size: thing
                    .filter(|thing| !thing.dir)
                    .and_then(|thing| thing.size),
                is_dir: thing.is_some_and(|thing| thing.dir),
            });
        }
        // An item with no record is listed with what is known.
        for (item, done) in items.iter().zip(&paired) {
            if *done {
                continue;
            }
            out.push(BinEntry {
                kind: BinKind::Linux,
                bin,
                node: Some(item.node),
                record: None,
                name: item.name.clone(),
                original_name: None,
                original_folder: None,
                deleted: None,
                size: if item.dir { None } else { item.size },
                is_dir: item.dir,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways_across_leap_days() {
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00"),
            (951_782_399, "2000-02-28T23:59:59"),
            (951_782_400, "2000-02-29T00:00:00"),
            (4_107_542_400, "2100-03-01T00:00:00"),
            (1_764_849_906, "2025-12-04T12:05:06"),
        ] {
            assert_eq!(date_text(seconds), text);
            assert_eq!(parse_date(text), Some(seconds));
        }
        assert_eq!(date_text(i64::MIN), "1970-01-01T00:00:00");
        for bad in [
            "",
            "2026-13-01T00:00:00",
            "2026-01-00T00:00:00",
            "2026-01-01 00:00:00",
            "2026-01-01T24:00:00",
            "2026-01-01T00:00:00Z",
            "+026-01-01T00:00:00",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_record_is_written_escaped_and_read_back() {
        let bytes = record_of(&["Docs", "a b%\u{e9}.txt"], 951_782_400);
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            "[Trash Info]\nPath=Docs/a%20b%25%C3%A9.txt\nDeletionDate=2000-02-29T00:00:00\n"
        );
        assert_eq!(
            parse_record(&bytes),
            Record {
                path: Some("Docs/a b%\u{e9}.txt".into()),
                deleted_local: Some(951_782_400),
            }
        );
    }

    #[test]
    fn hostile_records_give_unknowns() {
        for bytes in [
            &b""[..],
            b"Path=a\n",
            b"[Trash Info]\nPath=/etc/passwd\n",
            b"[Trash Info]\nPath=%2Fetc\n",
            b"[Trash Info]\nPath=a%zz\n",
            b"[Trash Info]\nPath=a%4\n",
            b"[Trash Info]\nPath=%ff%fe\n",
            b"[Other]\nPath=a\n",
            b"[Trash Info]\n[Other]\nPath=a\n",
            b"\xff\xfe",
        ] {
            assert_eq!(parse_record(bytes).path, None, "{bytes:?}");
        }
        // Comments, Windows line ends and a second key do not confuse it.
        let record = parse_record(b"# x\r\n[Trash Info]\r\nPath=a\r\nPath=b\r\nOdd\r\n");
        assert_eq!(record.path.as_deref(), Some("a"));
        assert_eq!(record.deleted_local, None);
    }

    #[test]
    fn names_are_cut_so_their_record_fits() {
        assert_eq!(fitted("a.txt", 1, false), "a.txt");
        assert_eq!(fitted("a.txt", 2, false), "a 2.txt");
        assert_eq!(fitted("a.d", 2, true), "a.d 2");
        assert_eq!(fitted(".hidden", 2, false), ".hidden 2");
        let long = format!("{}.txt", "\u{e9}".repeat(200));
        for n in [1, 2, 1000] {
            let cut = fitted(&long, n, false);
            assert!(cut.len() + SUFFIX.len() <= MAX_NAME_BYTES, "{}", cut.len());
            assert!(cut.ends_with(".txt"));
        }
        let all_ext = format!("a.{}", "b".repeat(300));
        assert!(fitted(&all_ext, 3, false).len() + SUFFIX.len() <= MAX_NAME_BYTES);
        assert!(is_bin_name(".Trash-0") && is_bin_name(".Trash"));
        assert!(!is_bin_name(".Trash-x") && !is_bin_name(".Trashes") && !is_bin_name("Trash"));
    }
}
