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

//! Zip reader on the `zip` crate: central directory listing, stored entries
//! as ranges of the archive, everything else decompressed through the guard.

use std::io::Read;
use std::sync::Arc;

use zip::read::ZipArchiveMetadata;
use zip::result::ZipError;
use zip::{CompressionMethod, ZipArchive, ZipReadOptions};

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::stream::{Guard, Input, SourceReader, copy_all, from_io};
use super::{Backend, Opened, Rec, Shared};
use crate::error::{CorruptKind, Corruption, Error, Location, Result};
use crate::fs::{NodeKind, Owner, Timestamp};
use crate::io::block::{BlockSource, Slice};

/// Longest symlink target read at listing time.
const MAX_LINK: u64 = 1024;

pub(crate) struct ZipBackend {
    meta: Arc<ZipArchiveMetadata>,
}

fn map_zip(e: ZipError) -> Error {
    match e {
        ZipError::InvalidPassword => Error::WrongPassword,
        ZipError::UnsupportedArchive(msg) if msg == ZipError::PASSWORD_REQUIRED => {
            Error::PasswordRequired
        }
        ZipError::Io(io) => from_io(io),
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
            Error::unsupported("zip compression method or feature")
        }
        _ => Corruption::new(
            "zip archive",
            Location::Unspecified,
            CorruptKind::Other("the zip structure is invalid"),
        )
        .into(),
    }
}

/// Days since 1970-01-01 of a civil date (Hinnant's algorithm). Inputs are
/// small and already range-checked, so the arithmetic cannot overflow.
#[allow(clippy::arithmetic_side_effects)]
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A zip (MS-DOS, local) time read as UTC; `None` for impossible fields.
#[allow(clippy::arithmetic_side_effects)]
fn timestamp(t: zip::DateTime) -> Option<Timestamp> {
    let (month, day) = (i64::from(t.month()), i64::from(t.day()));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || t.hour() > 23 || t.minute() > 59 {
        return None;
    }
    let days = days_from_civil(i64::from(t.year()), month, day);
    let secs = days * 86_400
        + i64::from(t.hour()) * 3600
        + i64::from(t.minute()) * 60
        + i64::from(t.second().min(59));
    Some(Timestamp::from_unix(secs, 0))
}

pub(crate) fn list(shared: &Shared) -> Result<Opened> {
    let limits = shared.opts.limits;
    let mut reader = SourceReader::new(Arc::clone(&shared.source));
    let archive = ZipArchive::new(&mut reader).map_err(map_zip)?;
    let meta = archive.metadata();
    drop(archive);
    let count = meta.len();
    if u64::try_from(count).unwrap_or(u64::MAX) > limits.max_entries {
        return Err(Corruption::new(
            "zip archive",
            Location::Unspecified,
            CorruptKind::LimitExceeded {
                what: "entries in the archive",
                limit: limits.max_entries,
            },
        )
        .into());
    }
    let mut builder = IndexBuilder::new(limits);
    let mut recs: Vec<Rec> = Vec::new();
    for i in 0..count {
        let entry = meta.entry(i).map_err(map_zip)?;
        let raw_name = entry.name_raw().to_vec();
        let name = entry.name().map_or_else(
            |_| String::from_utf8_lossy(&raw_name).into_owned(),
            |n| n.into_owned(),
        );
        let is_dir = entry.is_dir() || name.ends_with('/') || name.ends_with('\\');
        let kind = if is_dir {
            NodeKind::Directory
        } else if entry.is_symlink() {
            NodeKind::Symlink
        } else {
            NodeKind::File
        };
        let size = entry.size();
        let encrypted = entry.encrypted();
        let mode = entry.unix_mode();
        let modified = entry.last_modified().and_then(timestamp);
        let link = if kind == NodeKind::Symlink && !encrypted && size <= MAX_LINK {
            read_link(&meta, i, &mut reader)
        } else {
            None
        };
        let rec = if kind == NodeKind::File {
            let index =
                u32::try_from(recs.len()).map_err(|_| Error::unsupported("too many entries"))?;
            recs.push(Rec {
                id: u64::try_from(i).unwrap_or(u64::MAX),
                size: Some(size),
                encrypted,
            });
            index
        } else {
            NO_REC
        };
        builder.add(EntryInfo {
            path: &name,
            kind,
            size: (kind == NodeKind::File).then_some(size),
            modified,
            owner: mode.map(|m| Owner {
                user: 0,
                group: 0,
                mode: u16::try_from(m & 0o7777).unwrap_or(0),
            }),
            link,
            rec,
        })?;
    }
    let index = builder.finish(shared.source.len())?;
    Ok(Opened {
        index,
        recs,
        backend: Box::new(ZipBackend { meta }),
    })
}

/// The target text of a symlink entry, read through a bounded buffer.
fn read_link(
    meta: &Arc<ZipArchiveMetadata>,
    index: usize,
    reader: &mut SourceReader,
) -> Option<String> {
    let entry = meta.entry(index).ok()?;
    let mut file = entry.with_reader(reader, ZipReadOptions::new()).ok()?;
    let mut text = Vec::new();
    (&mut file).take(MAX_LINK).read_to_end(&mut text).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

impl Backend for ZipBackend {
    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        let index = usize::try_from(rec.id).map_err(|_| Error::NotFound { node: rec.id })?;
        let entry = self.meta.entry(index).map_err(map_zip)?;
        let password = if rec.encrypted {
            Some(shared.password()?)
        } else {
            None
        };
        let mut reader = SourceReader::new(Arc::clone(&shared.source));
        let options = ZipReadOptions::new().password(password.as_deref().map(str::as_bytes));
        let mut file = entry.with_reader(&mut reader, options).map_err(map_zip)?;
        let size = file.size();
        if !rec.encrypted
            && file.compression() == CompressionMethod::Stored
            && size == file.compressed_size()
            && let Some(start) = file.data_start()
        {
            // Stored: the entry is a range of the archive. No copy.
            let slice = Slice::new(Arc::clone(&shared.source), start, size)?;
            return Ok(Arc::new(slice));
        }
        let limits = shared.opts.limits;
        let progress = shared.opts.progress.clone();
        let packed = file.compressed_size();
        let encrypted = rec.encrypted;
        shared.materialize(rec.id, Some(size), &mut |out| {
            let mut guard = Guard::new(
                &mut file,
                Input::Fixed(packed),
                Some(size),
                limits,
                progress.clone(),
                Some(size),
            );
            match copy_all(&mut guard, out) {
                Ok(_) => Ok(()),
                // A bad checksum or MAC on an encrypted entry means the key was wrong.
                Err(Error::Corrupt(c)) if encrypted && matches!(c.kind, CorruptKind::Other(_)) => {
                    Err(Error::WrongPassword)
                }
                Err(e) => Err(e),
            }
        })
    }
}
