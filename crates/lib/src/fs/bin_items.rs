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

//! What is in a volume's bin, and Restore and Empty (Y3 S4, `y3-ntfs-write.md` 11.1).
//!
//! - A Mac bin is every `.Trashes/<uid>` folder (HFS+, HFSX) or the root `Trash` (classic HFS).
//!   Where an item came from is Finder's put-back record (`ptbL`, `ptbN`) in the `.DS_Store` of
//!   its folder (`atlas-dsstore`); an item with no record restores to the top folder.
//! - A Windows bin is every SID folder of `$RECYCLE.BIN`: `$I` files (`atlas_ntfs::recycle::Info`)
//!   paired with their `$R` items by name.
//! - A freedesktop trash is every `.Trash-<uid>` of the top folder: `info/*.trashinfo` records
//!   paired with the items of `files` by name.
//!
//! Everything read from the disk is hostile: a recorded path is split into names and any empty,
//! `.` or `..` name, a UNC form, a name with a separator, a path that begins in a bin or is more
//! than [`MAX_PATH_DEPTH`] deep is "unknown", which restores to the top folder.
//!
//! Restore and Empty are writes: the caller holds whatever keeps other writes out and has asked
//! the person. A recursive delete is the caller's (`Remover`): this module has no second walk.
//! Order: an item goes first, its record after (a crash leaves a listed record without an item,
//! never an item no list shows); a restore renames first and drops the record after.

use std::collections::HashMap;
use std::io::Cursor;
use std::ops::ControlFlow;

use atlas_ntfs::recycle::Info;

use super::bin::{BinKind, is_folder, is_linux_format, is_shared_format, is_sid, numbered, uid_of};
use super::bin_linux::{self, is_bin_name};
use crate::error::{Error, Result};
use crate::fs::{
    DirBatch, DirProgress, FileSystem, FileSystemWrite, NewTimes, NodeId, NodeKind, Stream,
    Timestamp,
};
use crate::mac::ds_store;

/// Most entries one bin lists; more is an error, not a silent cut.
pub const MAX_BIN_ENTRIES: usize = 100_000;
/// Deepest recorded folder path followed.
pub const MAX_PATH_DEPTH: usize = 64;
/// Most bytes read of a `$I` file: the header and 32,767 UTF-16 units.
const MAX_RECORD_BYTES: u64 = 28 + 2 * 32_767;
/// Most UTF-16 units of one name.
const MAX_NAME_UNITS: usize = 255;
/// Calls of `next_batch` after which a listing that never ends is given up.
const MAX_BATCHES: usize = MAX_BIN_ENTRIES + 1024;

/// One binned item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinEntry {
    /// Which bin.
    pub kind: BinKind,
    /// The bin folder that holds it (its `.Trashes/<uid>` or SID folder).
    pub bin: NodeId,
    /// The item, when it is there (a `$I` record can be left without its `$R`).
    pub node: Option<NodeId>,
    /// The `$I` file of a Windows bin item.
    pub record: Option<NodeId>,
    /// The item's name in the bin (`$RABC123.txt`, or the Finder's name, numbered on a clash).
    pub name: String,
    /// The name it had before, when the bin says.
    pub original_name: Option<String>,
    /// The folders from the volume's top folder to where it was, when the bin says and the path
    /// is sound.
    pub original_folder: Option<Vec<String>>,
    /// When it was deleted, when the bin says.
    pub deleted: Option<Timestamp>,
    /// The size of a file, when known; `None` for a folder.
    pub size: Option<u64>,
    /// Whether it is a folder.
    pub is_dir: bool,
}

impl BinEntry {
    /// The name to show: the original one, else the one in the bin.
    pub fn display_name(&self) -> &str {
        self.original_name.as_deref().unwrap_or(&self.name)
    }
}

/// What to do with a name that is taken where an item goes back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clash {
    /// Remove what is there, then put the item back.
    Replace,
    /// Leave the item in the bin.
    Skip,
    /// Put it back as "name 2".
    KeepBoth,
}

/// Removes items (node and name in `parent`) and what is in them, for good. The caller's bounded
/// walk (`HfsWriter::delete_in`), so that this module has none of its own.
pub type Remover<'a> = &'a dyn Fn(NodeId, &[(NodeId, String)]) -> Result<()>;

/// One item put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// Index in the `entries` given.
    pub index: usize,
    /// The folder it is in now.
    pub folder: NodeId,
    /// Its name there.
    pub name: String,
}

pub(super) struct Item {
    pub(super) node: NodeId,
    pub(super) name: String,
    pub(super) dir: bool,
    pub(super) size: Option<u64>,
}

/// Every entry of `dir`, or `Error::Unsupported` when the bin as a whole goes over
/// [`MAX_BIN_ENTRIES`] (`budget` counts what is left).
pub(super) fn items_of(fs: &dyn FileSystem, dir: NodeId, budget: &mut usize) -> Result<Vec<Item>> {
    let mut stream = fs.read_dir(dir)?;
    let mut out = Vec::new();
    let mut batch = DirBatch::new();
    for _ in 0..MAX_BATCHES {
        batch.clear();
        let progress = stream.next_batch(&mut batch, 512)?;
        for entry in batch.iter() {
            *budget = budget
                .checked_sub(1)
                .ok_or_else(|| Error::unsupported("the bin has more than 100,000 items"))?;
            out.push(Item {
                node: entry.node,
                name: entry.name.to_owned(),
                dir: matches!(entry.kind, NodeKind::Directory),
                size: entry.size,
            });
        }
        if matches!(progress, DirProgress::Done) {
            return Ok(out);
        }
    }
    Err(Error::unsupported("a bin folder's listing never ends"))
}

fn unix(seconds: u64) -> Timestamp {
    Timestamp::from_unix(i64::try_from(seconds).unwrap_or(i64::MAX), 0)
}

/// `path` as the folders to walk and a last name, or `None` when anything in it is unsound.
/// `windows` allows a drive letter and `\`; a Mac path (`ptbL`) is `/` only.
pub(super) fn split_path(path: &str, windows: bool) -> Option<Vec<String>> {
    let rest = if windows {
        match path.as_bytes() {
            [letter, b':', ..] if letter.is_ascii_alphabetic() => path.get(2..)?,
            _ => path,
        }
    } else {
        path
    };
    let is_sep = |c: char| c == '/' || (windows && c == '\\');
    // One leading and one trailing separator are the form of a rooted path and of Finder's.
    let rest = rest.strip_prefix(is_sep).unwrap_or(rest);
    let rest = rest.strip_suffix(is_sep).unwrap_or(rest);
    if rest.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in rest.split(is_sep) {
        if !sound_name(part) {
            return None;
        }
        out.push(part.to_owned());
    }
    if out.len() > MAX_PATH_DEPTH {
        return None;
    }
    // A path that begins in a bin would put the item back into the bin.
    let first = out.first()?;
    if first.eq_ignore_ascii_case(".Trashes")
        || first.eq_ignore_ascii_case("$RECYCLE.BIN")
        || is_bin_name(first)
    {
        return None;
    }
    Some(out)
}

/// A name that is one component: not empty, not `.` or `..`, no separator, no NUL, no more
/// than 255 UTF-16 units.
pub(super) fn sound_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && name.encode_utf16().count() <= MAX_NAME_UNITS
}

pub(super) fn read_all(fs: &dyn FileSystem, node: NodeId, limit: u64) -> Option<Vec<u8>> {
    let source = fs.open(node, Stream::Data).ok()?;
    let len = source.len().min(limit);
    let mut bytes = vec![0u8; usize::try_from(len).ok()?];
    source.read_at(0, &mut bytes).ok()?;
    Some(bytes)
}

fn mac_bin_folders(fs: &dyn FileSystem, budget: &mut usize) -> Result<Vec<NodeId>> {
    let root = fs.root();
    if fs.info().format == Some("HFS") {
        return Ok(match fs.lookup(root, "Trash")? {
            Some(folder) if is_folder(fs, folder) => vec![folder],
            _ => Vec::new(),
        });
    }
    let Some(container) = fs.lookup(root, ".Trashes")?.filter(|&n| is_folder(fs, n)) else {
        return Ok(Vec::new());
    };
    let mut folders: Vec<(u32, NodeId)> = items_of(fs, container, budget)?
        .into_iter()
        .filter(|item| item.dir)
        .filter_map(|item| Some((uid_of(&item.name)?, item.node)))
        .collect();
    folders.sort_by_key(|&(uid, _)| uid);
    Ok(folders.into_iter().map(|(_, node)| node).collect())
}

fn windows_bin_folders(fs: &dyn FileSystem, budget: &mut usize) -> Result<Vec<NodeId>> {
    let Some(container) = fs
        .lookup(fs.root(), "$RECYCLE.BIN")?
        .filter(|&n| is_folder(fs, n))
    else {
        return Ok(Vec::new());
    };
    let mut folders: Vec<(String, NodeId)> = items_of(fs, container, budget)?
        .into_iter()
        .filter(|item| item.dir && is_sid(&item.name))
        .map(|item| (item.name, item.node))
        .collect();
    folders.sort();
    Ok(folders.into_iter().map(|(_, node)| node).collect())
}

fn mac_entries(fs: &dyn FileSystem, out: &mut Vec<BinEntry>, budget: &mut usize) -> Result<()> {
    for bin in mac_bin_folders(fs, budget)? {
        let store = ds_store::read_store(fs, bin);
        for item in items_of(fs, bin, budget)? {
            if item.name == ".DS_Store" || item.name.starts_with("._") {
                continue;
            }
            let back = store.as_ref().and_then(|store| store.put_back(&item.name));
            let (folder, original) = match back {
                Some((folder, name)) => (
                    split_path(folder, false).filter(|_| sound_name(name)),
                    sound_name(name).then(|| name.to_owned()),
                ),
                None => (None, None),
            };
            out.push(BinEntry {
                kind: BinKind::Mac,
                bin,
                node: Some(item.node),
                record: None,
                name: item.name,
                original_name: original,
                // The folder is only as good as the name beside it.
                original_folder: folder,
                // Finder's record carries no time, and `Metadata` has no change time (the
                // rename sets that one): the deletion time is unknown.
                deleted: None,
                size: if item.dir { None } else { item.size },
                is_dir: item.dir,
            });
        }
    }
    Ok(())
}

fn windows_entries(fs: &dyn FileSystem, out: &mut Vec<BinEntry>, budget: &mut usize) -> Result<()> {
    for bin in windows_bin_folders(fs, budget)? {
        let items = items_of(fs, bin, budget)?;
        let by_name: HashMap<String, usize> = items
            .iter()
            .enumerate()
            .map(|(at, item)| (item.name.to_uppercase(), at))
            .collect();
        let mut paired = vec![false; items.len()];
        for item in &items {
            let Some(data) = atlas_ntfs::recycle::data_name(&item.name) else {
                continue;
            };
            if item.dir {
                continue;
            }
            let found = by_name.get(&data.to_uppercase()).copied();
            if let Some(flag) = found.and_then(|at| paired.get_mut(at)) {
                *flag = true;
            }
            let thing = found.and_then(|at| items.get(at));
            let info = read_all(fs, item.node, MAX_RECORD_BYTES)
                .and_then(|bytes| Info::parse(&bytes).ok());
            let (folder, original) = match info.as_ref().and_then(|info| {
                let mut parts = split_path(&info.path, true)?;
                let name = parts.pop()?;
                Some((parts, name))
            }) {
                Some((parts, name)) => (Some(parts), Some(name)),
                None => (None, None),
            };
            out.push(BinEntry {
                kind: BinKind::Windows,
                bin,
                node: thing.map(|thing| thing.node),
                record: Some(item.node),
                name: thing.map_or_else(|| item.name.clone(), |thing| thing.name.clone()),
                original_name: original,
                original_folder: folder,
                deleted: info.as_ref().map(|info| unix(info.deleted_unix())),
                size: match thing {
                    Some(thing) if !thing.dir => thing.size,
                    Some(_) => None,
                    None => info.as_ref().map(|info| info.size),
                },
                is_dir: thing.is_some_and(|thing| thing.dir),
            });
        }
        // An `$R` with no `$I` is listed with what is known.
        for (item, done) in items.iter().zip(&paired) {
            let is_data = item.name.len() > 2
                && item
                    .name
                    .get(..2)
                    .is_some_and(|head| head.eq_ignore_ascii_case("$R"));
            if *done || !is_data {
                continue;
            }
            out.push(BinEntry {
                kind: BinKind::Windows,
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

/// Every item of the volume's bin. A volume with no bin, or one this module does not know,
/// lists nothing. Blocking; reads only.
pub fn list_bin(fs: &dyn FileSystem) -> Result<Vec<BinEntry>> {
    let mut out = Vec::new();
    let mut budget = MAX_BIN_ENTRIES;
    match fs.info().format {
        Some("HFS+" | "HFSX" | "HFS" | "APFS") => mac_entries(fs, &mut out, &mut budget)?,
        Some("NTFS") => windows_entries(fs, &mut out, &mut budget)?,
        Some(format) if is_linux_format(format) => bin_linux::entries(fs, &mut out, &mut budget)?,
        // A disk every system uses travels: whatever any of them put in a bin is listed.
        Some(format) if is_shared_format(format) => {
            windows_entries(fs, &mut out, &mut budget)?;
            mac_entries(fs, &mut out, &mut budget)?;
            bin_linux::entries(fs, &mut out, &mut budget)?;
        }
        _ => {}
    }
    Ok(out)
}

fn write_of(fs: &dyn FileSystem) -> Result<&dyn FileSystemWrite> {
    fs.writer().ok_or_else(|| Error::ReadOnly {
        reason: "the volume is not open for writing".into(),
    })
}

/// The folder at `parts` below the top folder, made where it is missing.
fn folder_at(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    parts: &[String],
) -> Result<NodeId> {
    let mut at = fs.root();
    for part in parts.iter().take(MAX_PATH_DEPTH) {
        at = match fs.lookup(at, part)? {
            Some(node) if is_folder(fs, node) => node,
            Some(_) => {
                return Err(Error::unsupported(format!(
                    "\"{part}\" is a file where the original folder should be"
                )));
            }
            None => writer.create_dir(at, part, &NewTimes::default())?,
        };
    }
    Ok(at)
}

/// Rewrites the `.DS_Store` of `bin`: drops the put-back of each of `drop`, adds each of
/// `add` (name in the bin, folder path, original name). A store that exists and does not parse
/// is never overwritten. Whether it was written.
pub(crate) fn rewrite_put_backs(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    bin: NodeId,
    drop: &[&str],
    add: &[(&str, String, &str)],
) -> Result<bool> {
    if drop.is_empty() && add.is_empty() {
        return Ok(false);
    }
    let existing = fs.lookup(bin, ".DS_Store")?;
    let mut store = match existing {
        Some(node) => {
            let bytes = (fs.metadata(node)?.kind == NodeKind::File)
                .then(|| read_all(fs, node, (ds_store::MAX_DS_STORE as u64).saturating_add(1)))
                .flatten();
            let parsed = bytes
                .filter(|bytes| bytes.len() <= ds_store::MAX_DS_STORE)
                .and_then(|bytes| atlas_dsstore::Store::parse(&bytes).ok());
            match parsed {
                Some(store) => store,
                None => return Ok(false),
            }
        }
        None if add.is_empty() => return Ok(false),
        None => atlas_dsstore::Store::default(),
    };
    for name in drop {
        store.remove_put_back(name);
    }
    for (name, folder, original) in add {
        if store.set_put_back(name, folder, original).is_err() {
            return Ok(false);
        }
    }
    let Ok(bytes) = store.to_bytes() else {
        return Ok(false);
    };
    let len = bytes.len() as u64;
    let times = NewTimes::default();
    match existing {
        Some(node) => writer.overwrite(node, &mut Cursor::new(bytes), len, &times, &mut |_| {
            ControlFlow::Continue(())
        })?,
        None => {
            writer.create_file(
                bin,
                ".DS_Store",
                &mut Cursor::new(bytes),
                len,
                &times,
                &mut |_| ControlFlow::Continue(()),
            )?;
        }
    }
    Ok(true)
}

/// Puts `entries` back, each into its original folder (made again when missing) under its
/// original name, or into the top folder when the bin does not say. `on_clash` decides when the
/// name is taken; `remove` clears a name for [`Clash::Replace`]. `progress` gets the index of
/// the entry about to be put back; `Break` ends the run with [`Error::Cancelled`].
///
/// Renames first, then the record goes (a `$I` file is removed at once; a Mac's put-back
/// entries are dropped in one rewrite of each bin's `.DS_Store` after the last rename). Stops at
/// the first error: what was put back stays put back, and its records are dropped before the
/// error is returned.
pub fn restore_from_bin(
    fs: &dyn FileSystem,
    entries: &[BinEntry],
    on_clash: &mut dyn FnMut(&BinEntry, &str) -> Clash,
    remove: Remover<'_>,
    progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
) -> Result<Vec<Restored>> {
    let writer = write_of(fs)?;
    let mut done: Vec<Restored> = Vec::new();
    let mut result = Ok(());
    for (index, entry) in entries.iter().enumerate() {
        if progress(index).is_break() {
            result = Err(Error::Cancelled);
            break;
        }
        match restore_one(fs, writer, entry, on_clash, remove) {
            Ok(Some((folder, name))) => done.push(Restored {
                index,
                folder,
                name,
            }),
            Ok(None) => {}
            Err(error) => {
                result = Err(error);
                break;
            }
        }
    }
    // The records of what was put back, one rewrite per bin folder.
    let mut per_bin: Vec<(NodeId, Vec<&str>)> = Vec::new();
    for restored in &done {
        let Some(entry) = entries.get(restored.index) else {
            continue;
        };
        if entry.kind != BinKind::Mac {
            continue;
        }
        match per_bin.iter_mut().find(|(bin, _)| *bin == entry.bin) {
            Some((_, names)) => names.push(&entry.name),
            None => per_bin.push((entry.bin, vec![&entry.name])),
        }
    }
    for (bin, names) in &per_bin {
        // A store that cannot be rewritten leaves its records: a stale put-back of a name
        // that is not there is harmless, and the error of the run, if any, comes first.
        let written = rewrite_put_backs(fs, writer, *bin, names, &[]);
        if result.is_ok() {
            written?;
        }
    }
    result.map(|()| done)
}

fn restore_one(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    entry: &BinEntry,
    on_clash: &mut dyn FnMut(&BinEntry, &str) -> Clash,
    remove: Remover<'_>,
) -> Result<Option<(NodeId, String)>> {
    let Some(node) = entry.node else {
        // A record whose item is gone: nothing to put back, the record has no use.
        if let Some(record) = entry.record {
            writer.remove(record)?;
        }
        return Ok(None);
    };
    let folder = match &entry.original_folder {
        Some(parts) => folder_at(fs, writer, parts)?,
        None => fs.root(),
    };
    let wanted = entry
        .original_name
        .as_deref()
        .filter(|name| sound_name(name))
        .unwrap_or(&entry.name);
    let mut name = wanted.to_owned();
    if let Some(existing) = fs.lookup(folder, &name)? {
        if existing == node {
            return Ok(None);
        }
        match on_clash(entry, &name) {
            Clash::Skip => return Ok(None),
            Clash::Replace => remove(folder, &[(existing, name.clone())])?,
            Clash::KeepBoth => {
                let mut tries = 1u32;
                loop {
                    tries = tries.saturating_add(1);
                    if tries > 1000 {
                        return Err(Error::unsupported("too many items of that name"));
                    }
                    let candidate = numbered(wanted, tries, entry.is_dir);
                    match writer.check_name(folder, &candidate) {
                        Ok(()) => {
                            name = candidate;
                            break;
                        }
                        Err(Error::AlreadyExists { .. }) => {}
                        Err(other) => return Err(other),
                    }
                }
            }
        }
    }
    super::bin::rename_item(writer, entry.bin, &entry.name, node, folder, &name)?;
    if let Some(record) = entry.record {
        writer.remove(record)?;
    }
    Ok(Some((folder, name)))
}

/// Removes `entries` for good: each item through `remove`, then its `$I` file; a Mac's put-back
/// entries go in one rewrite of each bin's `.DS_Store` at the end. `progress` is told the
/// index of the entry about to go; `Break` ends the run with [`Error::Cancelled`] (what went
/// stays gone). How many entries were emptied.
pub fn empty_bin(
    fs: &dyn FileSystem,
    entries: &[BinEntry],
    remove: Remover<'_>,
    progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
) -> Result<usize> {
    let writer = write_of(fs)?;
    let mut count = 0usize;
    let mut result = Ok(());
    let mut gone: Vec<usize> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if progress(index).is_break() {
            result = Err(Error::Cancelled);
            break;
        }
        let step = (|| -> Result<()> {
            if let Some(node) = entry.node {
                remove(entry.bin, &[(node, entry.name.clone())])?;
            }
            if let Some(record) = entry.record {
                writer.remove(record)?;
            }
            Ok(())
        })();
        match step {
            Ok(()) => {
                count = count.saturating_add(1);
                gone.push(index);
            }
            Err(error) => {
                result = Err(error);
                break;
            }
        }
    }
    let mut per_bin: Vec<(NodeId, Vec<&str>)> = Vec::new();
    for &index in &gone {
        let Some(entry) = entries.get(index).filter(|e| e.kind == BinKind::Mac) else {
            continue;
        };
        match per_bin.iter_mut().find(|(bin, _)| *bin == entry.bin) {
            Some((_, names)) => names.push(&entry.name),
            None => per_bin.push((entry.bin, vec![&entry.name])),
        }
    }
    for (bin, names) in &per_bin {
        let written = rewrite_put_backs(fs, writer, *bin, names, &[]);
        if result.is_ok() {
            written?;
        }
    }
    result.map(|()| count)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::fs::hfsplus::test_blank::{Blank, blank};
    use crate::fs::probe::Content;
    use crate::fs::writable::mount_writable;
    use crate::io::block::{BlockTarget, MemTarget};

    fn mount(content: Content, spec: &Blank) -> Arc<dyn FileSystem> {
        let target: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(blank(spec)));
        mount_writable(target, content, 0).unwrap()
    }

    fn dir(fs: &dyn FileSystem, parent: NodeId, name: &str) -> NodeId {
        fs.writer()
            .unwrap()
            .create_dir(parent, name, &NewTimes::default())
            .unwrap()
    }

    fn file(fs: &dyn FileSystem, parent: NodeId, name: &str, data: &[u8]) -> NodeId {
        fs.writer()
            .unwrap()
            .create_file(
                parent,
                name,
                &mut Cursor::new(data.to_vec()),
                data.len() as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap()
    }

    fn names(fs: &dyn FileSystem, dir: NodeId) -> Vec<String> {
        let mut budget = MAX_BIN_ENTRIES;
        let mut out: Vec<String> = items_of(fs, dir, &mut budget)
            .unwrap()
            .into_iter()
            .map(|item| item.name)
            .collect();
        out.sort();
        out
    }

    fn walk(fs: &dyn FileSystem, node: NodeId) -> Result<()> {
        let mut budget = MAX_BIN_ENTRIES;
        for item in items_of(fs, node, &mut budget).unwrap_or_default() {
            if item.dir {
                walk(fs, item.node)?;
            } else {
                fs.writer().unwrap().remove(item.node)?;
            }
        }
        fs.writer().unwrap().remove(node)
    }

    /// The caller's walk, for the tests: children first.
    fn remover(fs: &dyn FileSystem) -> impl Fn(NodeId, &[(NodeId, String)]) -> Result<()> + '_ {
        move |_, items| {
            for (node, _) in items {
                if fs.metadata(*node)?.kind == NodeKind::Directory {
                    walk(fs, *node)?;
                } else {
                    fs.writer().unwrap().remove(*node)?;
                }
            }
            Ok(())
        }
    }

    fn keep(_: &BinEntry, _: &str) -> Clash {
        Clash::KeepBoth
    }

    fn go(_: usize) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn path(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    fn hfsx() -> (Blank, Content) {
        (
            Blank {
                hfsx: Some(0xCF),
                ..Blank::default()
            },
            Content::Hfsx,
        )
    }

    fn trash_from(
        fs: &dyn FileSystem,
        from: NodeId,
        from_path: &[String],
        items: &[(NodeId, String)],
    ) -> super::super::bin::Trashed {
        super::super::bin::move_to_trash_from(fs, from, Some(from_path), items).unwrap()
    }

    #[test]
    fn recorded_paths_are_sound_or_unknown() {
        let mac = |p: &str| split_path(p, false);
        assert_eq!(mac(""), Some(vec![]));
        assert_eq!(
            mac("Users/a/Desktop"),
            Some(path(&["Users", "a", "Desktop"]))
        );
        assert_eq!(mac("/Users/a/"), Some(path(&["Users", "a"])));
        for hostile in [
            "//server/share",
            "Users//a",
            "Users/./a",
            "Users/../a",
            "..",
            ".Trashes/501",
            ".trashes",
            "a\0b",
            "a\\b",
        ] {
            assert_eq!(mac(hostile), None, "{hostile:?}");
        }
        let deep = vec!["d"; MAX_PATH_DEPTH + 1].join("/");
        assert_eq!(mac(&deep), None);
        let ok = vec!["d"; MAX_PATH_DEPTH].join("/");
        assert_eq!(mac(&ok).map(|parts| parts.len()), Some(MAX_PATH_DEPTH));
        assert_eq!(mac(&"x".repeat(256)), None);

        let win = |p: &str| split_path(p, true);
        assert_eq!(
            win("D:\\Users\\a\\x.txt"),
            Some(path(&["Users", "a", "x.txt"]))
        );
        assert_eq!(win("x.txt"), Some(path(&["x.txt"])));
        assert_eq!(win("D:\\"), Some(vec![]));
        for hostile in [
            "\\\\server\\share\\x",
            "D:\\a\\..\\x",
            "D:\\$RECYCLE.BIN\\S-1-5-18\\x",
            "D:\\a\\\\x",
            "D:\\a\\.\\x",
        ] {
            assert_eq!(win(hostile), None, "{hostile:?}");
        }
    }

    #[test]
    fn a_delete_leaves_a_put_back_record_and_restore_follows_it() {
        for (spec, content) in [(Blank::default(), Content::HfsPlus), hfsx()] {
            let fs = mount(content, &spec);
            let fs = fs.as_ref();
            let root = fs.root();
            let docs = dir(fs, root, "Docs");
            let deep = dir(fs, docs, "Deep");
            let a = file(fs, deep, "a.txt", b"first");
            let folder = dir(fs, deep, "Stuff");
            file(fs, folder, "inner.txt", b"inner");
            let before = fs.metadata(a).unwrap().modified;

            let from = path(&["Docs", "Deep"]);
            let moved = trash_from(
                fs,
                deep,
                &from,
                &[(a, "a.txt".into()), (folder, "Stuff".into())],
            );
            assert!(moved.put_back);
            // The rename leaves the item's own modification time alone (the bin has no
            // other time to show, S4 measurement).
            assert_eq!(fs.metadata(a).unwrap().modified, before);

            let entries = list_bin(fs).unwrap();
            assert_eq!(entries.len(), 2, "the .DS_Store is not an item");
            let first = entries.iter().find(|e| e.name == "a.txt").unwrap();
            assert_eq!(first.original_folder, Some(from.clone()));
            assert_eq!(first.original_name.as_deref(), Some("a.txt"));
            assert_eq!(first.size, Some(5));
            assert_eq!(first.deleted, None);
            let stuff = entries.iter().find(|e| e.name == "Stuff").unwrap();
            assert!(stuff.is_dir && stuff.size.is_none());

            // The same name again: numbered in the bin, the record keeps the real name.
            let again = file(fs, deep, "a.txt", b"second");
            let moved = trash_from(fs, deep, &from, &[(again, "a.txt".into())]);
            assert_eq!(moved.names, ["a 2.txt"]);
            let entries = list_bin(fs).unwrap();
            let second = entries.iter().find(|e| e.name == "a 2.txt").unwrap();
            assert_eq!(second.original_name.as_deref(), Some("a.txt"));

            // The folder it came from is gone: restore makes it again; the second "a.txt"
            // finds the name taken by the first and keeps both.
            remover(fs)(root, &[(docs, "Docs".into())]).unwrap();
            assert!(fs.lookup(root, "Docs").unwrap().is_none());
            let restored =
                restore_from_bin(fs, &entries, &mut keep, &remover(fs), &mut go).unwrap();
            assert_eq!(restored.len(), 3);
            let docs = fs.lookup(root, "Docs").unwrap().unwrap();
            let deep = fs.lookup(docs, "Deep").unwrap().unwrap();
            assert_eq!(names(fs, deep), ["Stuff", "a 2.txt", "a.txt"]);
            let stuff = fs.lookup(deep, "Stuff").unwrap().unwrap();
            let inner = fs.lookup(stuff, "inner.txt").unwrap().unwrap();
            assert_eq!(fs.metadata(inner).unwrap().size, Some(5));

            // The bin is empty and the records are gone.
            assert!(list_bin(fs).unwrap().is_empty());
            let store = ds_store::read_store(fs, entries[0].bin).unwrap();
            assert_eq!(store.records().count(), 0);
            fs.writer().unwrap().close().unwrap();
        }
    }

    #[test]
    fn an_item_with_no_record_restores_to_the_top_folder() {
        let fs = mount(Content::HfsPlus, &Blank::default());
        let fs = fs.as_ref();
        let docs = dir(fs, fs.root(), "Docs");
        let a = file(fs, docs, "a.txt", b"x");
        // The old entry point writes no record.
        let moved = super::super::bin::move_to_trash(fs, docs, &[(a, "a.txt".into())]).unwrap();
        assert!(!moved.put_back);
        let entries = list_bin(fs).unwrap();
        assert_eq!(entries[0].original_folder, None);
        assert_eq!(entries[0].original_name, None);
        assert_eq!(entries[0].display_name(), "a.txt");
        restore_from_bin(fs, &entries, &mut keep, &remover(fs), &mut go).unwrap();
        assert_eq!(names(fs, fs.root()), [".Trashes", "Docs", "a.txt"]);
    }

    #[test]
    fn a_taken_name_goes_to_the_callers_choice() {
        let fs = mount(Content::HfsPlus, &Blank::default());
        let fs = fs.as_ref();
        let root = fs.root();
        let docs = dir(fs, root, "Docs");
        let from = path(&["Docs"]);
        let bin_it = |name: &str, data: &[u8]| {
            let node = file(fs, docs, name, data);
            trash_from(fs, docs, &from, &[(node, name.into())]);
        };
        bin_it("a.txt", b"old");
        let entries = list_bin(fs).unwrap();
        // Skip: nothing moves, the record stays.
        let taken = file(fs, docs, "a.txt", b"new");
        let restored =
            restore_from_bin(fs, &entries, &mut |_, _| Clash::Skip, &remover(fs), &mut go).unwrap();
        assert!(restored.is_empty());
        assert_eq!(list_bin(fs).unwrap().len(), 1);
        // Replace: what was there is removed first.
        restore_from_bin(
            fs,
            &entries,
            &mut |_, _| Clash::Replace,
            &remover(fs),
            &mut go,
        )
        .unwrap();
        let back = fs.lookup(docs, "a.txt").unwrap().unwrap();
        assert_ne!(back, taken);
        let source = fs.open(back, Stream::Data).unwrap();
        let mut bytes = vec![0u8; 3];
        source.read_at(0, &mut bytes).unwrap();
        assert_eq!(bytes, b"old");
        assert!(list_bin(fs).unwrap().is_empty());
        // Keep both: "a 2.txt".
        remover(fs)(docs, &[(back, "a.txt".into())]).unwrap();
        bin_it("a.txt", b"third");
        file(fs, docs, "a.txt", b"fourth");
        let entries = list_bin(fs).unwrap();
        restore_from_bin(fs, &entries, &mut keep, &remover(fs), &mut go).unwrap();
        assert_eq!(names(fs, docs), ["a 2.txt", "a.txt"]);
    }

    #[test]
    fn hostile_records_are_unknown_and_a_damaged_store_is_left_alone() {
        use crate::mac::ds_store::test_store::{build, leaf, record, ustr};
        let fs = mount(Content::HfsPlus, &Blank::default());
        let fs = fs.as_ref();
        let root = fs.root();
        dir(fs, root, "Docs");
        let trashes = dir(fs, root, ".Trashes");
        let bin = dir(fs, trashes, "501");
        file(fs, bin, "a.txt", b"a");
        file(fs, bin, "b.txt", b"b");
        let bytes = build(&[leaf(&[
            record("a.txt", b"ptbL", b"ustr", &ustr("../../etc")),
            record("a.txt", b"ptbN", b"ustr", &ustr("a.txt")),
            record("b.txt", b"ptbL", b"ustr", &ustr("Docs")),
            record("b.txt", b"ptbN", b"ustr", &ustr("..")),
        ])]);
        file(fs, bin, ".DS_Store", &bytes);
        let entries = list_bin(fs).unwrap();
        assert_eq!(entries.len(), 2);
        let a = entries.iter().find(|e| e.name == "a.txt").unwrap();
        assert_eq!(a.original_folder, None, "a path with .. is unknown");
        let b = entries.iter().find(|e| e.name == "b.txt").unwrap();
        // A sound folder beside an unsound name: neither is trusted.
        assert_eq!(b.original_name, None);
        assert_eq!(b.original_folder, None);

        // A store that does not parse is never overwritten.
        let fs2 = mount(Content::HfsPlus, &Blank::default());
        let fs2 = fs2.as_ref();
        let trashes = dir(fs2, fs2.root(), ".Trashes");
        let bin = dir(fs2, trashes, "501");
        let junk = file(fs2, bin, ".DS_Store", b"this is not a store");
        let docs = dir(fs2, fs2.root(), "Docs");
        let x = file(fs2, docs, "x.txt", b"x");
        let moved = trash_from(fs2, docs, &path(&["Docs"]), &[(x, "x.txt".into())]);
        assert!(!moved.put_back);
        let source = fs2.open(junk, Stream::Data).unwrap();
        assert_eq!(source.len(), 19);
        let mut bytes = vec![0u8; 19];
        source.read_at(0, &mut bytes).unwrap();
        assert_eq!(bytes, b"this is not a store");
    }

    #[test]
    fn emptying_removes_items_and_records() {
        let (spec, content) = hfsx();
        let fs = mount(content, &spec);
        let fs = fs.as_ref();
        let docs = dir(fs, fs.root(), "Docs");
        let folder = dir(fs, docs, "Stuff");
        file(fs, folder, "inner.txt", b"inner");
        let a = file(fs, docs, "a.txt", b"a");
        let from = path(&["Docs"]);
        trash_from(
            fs,
            docs,
            &from,
            &[(folder, "Stuff".into()), (a, "a.txt".into())],
        );
        let entries = list_bin(fs).unwrap();
        assert_eq!(entries.len(), 2);
        let mut seen = Vec::new();
        let count = empty_bin(fs, &entries, &remover(fs), &mut |i| {
            seen.push(i);
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(count, 2);
        assert_eq!(seen, [0, 1]);
        assert!(list_bin(fs).unwrap().is_empty());
        let bin = entries[0].bin;
        assert_eq!(ds_store::read_store(fs, bin).unwrap().records().count(), 0);
        // Cancel: stops before the next entry, what went stays gone.
        let b = file(fs, docs, "b.txt", b"b");
        let c = file(fs, docs, "c.txt", b"c");
        trash_from(fs, docs, &from, &[(b, "b.txt".into()), (c, "c.txt".into())]);
        let entries = list_bin(fs).unwrap();
        let stop = empty_bin(fs, &entries, &remover(fs), &mut |i| {
            if i == 1 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        assert!(matches!(stop, Err(Error::Cancelled)));
        assert_eq!(list_bin(fs).unwrap().len(), 1);
    }

    #[test]
    fn a_volume_without_a_bin_lists_nothing_and_a_read_only_one_refuses_writes() {
        let fs = mount(Content::HfsPlus, &Blank::default());
        assert!(list_bin(fs.as_ref()).unwrap().is_empty());
        let native = crate::fs::native::NativeFs::new(std::env::temp_dir(), "temp").unwrap();
        assert!(list_bin(&native).unwrap().is_empty());
        let none: [BinEntry; 0] = [];
        let refused = empty_bin(&native, &none, &|_, _| Ok(()), &mut go);
        assert!(matches!(refused, Err(Error::ReadOnly { .. })));
    }

    /// Windows' own bin (`recycle-item.vhd`, `DISK_ATLAS_RECYCLE_IMAGE`): lists it, then in two
    /// copies of the image restores and empties it through the NTFS writer, and checks each with
    /// `atlas_ntfs::check`. With `DISK_ATLAS_QUEUE_DIR` set the two results are written there
    /// as fixed VHDs for Windows' chkdsk (`s4-bin-restore.vhd`, `s4-bin-empty.vhd`).
    #[test]
    #[ignore = "needs a Windows-made NTFS image with a binned item (DISK_ATLAS_RECYCLE_IMAGE)"]
    #[allow(clippy::print_stdout)]
    fn windows_bin_lists_restores_and_empties() {
        let Some(path) = std::env::var_os("DISK_ATLAS_RECYCLE_IMAGE") else {
            return;
        };
        let image = std::fs::read(path).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .expect("no NTFS boot sector");
        // A fixed VHD ends with a 512-byte footer that is never written.
        let end = image.len() - 512;
        for scenario in ["restore", "empty"] {
            let target = Arc::new(MemTarget::new(image[at..end].to_vec()));
            let as_target: Arc<dyn BlockTarget> = target.clone();
            let fs = mount_writable(as_target, Content::Ntfs, 0).unwrap();
            let fs = fs.as_ref();
            let entries = list_bin(fs).unwrap();
            for entry in &entries {
                println!("{entry:?}");
            }
            assert!(!entries.is_empty(), "the image has a binned item");
            assert!(entries.iter().all(|e| e.name != "desktop.ini"));
            let item = entries.iter().find(|e| e.record.is_some()).unwrap();
            assert!(item.node.is_some() && item.deleted.is_some());
            assert!(item.original_name.is_some(), "the $I path was read");
            if scenario == "restore" {
                let restored =
                    restore_from_bin(fs, &entries, &mut keep, &remover(fs), &mut go).unwrap();
                assert_eq!(restored.len(), entries.len());
                let name = item.original_name.as_deref().unwrap();
                let folder = folder_at(
                    fs,
                    fs.writer().unwrap(),
                    item.original_folder.as_deref().unwrap_or(&[]),
                )
                .unwrap();
                let back = fs.lookup(folder, name).unwrap().expect("the item is back");
                let source = fs.open(back, Stream::Data).unwrap();
                let mut bytes = vec![0u8; source.len() as usize];
                source.read_at(0, &mut bytes).unwrap();
                println!("restored {name}: {bytes:?}");
            } else {
                let count = empty_bin(fs, &entries, &remover(fs), &mut go).unwrap();
                assert_eq!(count, entries.len());
            }
            assert!(list_bin(fs).unwrap().is_empty());
            fs.writer().unwrap().close().unwrap();
            let after = target.snapshot();
            let report =
                atlas_ntfs::check::check(Arc::new(crate::io::block::MemSource::new(after.clone())));
            assert!(report.is_clean(), "{scenario}: {:?}", report.problems);
            if let Some(dir) = std::env::var_os("DISK_ATLAS_QUEUE_DIR") {
                let mut out = image.clone();
                out[at..end].copy_from_slice(&after);
                let file = std::path::Path::new(&dir).join(format!("s4-bin-{scenario}.vhd"));
                std::fs::write(file, out).unwrap();
            }
        }
    }

    /// Writes images after deletes with put-back records, a restore, and an empty, for
    /// `fsck.hfsplus -fn` (WSL, hfsprogs):
    /// `DISK_ATLAS_FSCK_DIR=... cargo test -p disk-atlas-lib --lib write_bin_item_fsck_images -- --ignored`.
    #[test]
    #[ignore = "writes files; run with a checker"]
    fn write_bin_item_fsck_images() {
        let Some(dir_var) = std::env::var_os("DISK_ATLAS_FSCK_DIR") else {
            return;
        };
        let out = std::path::PathBuf::from(dir_var);
        std::fs::create_dir_all(&out).unwrap();
        for (label, (spec, content)) in [
            ("plain", (Blank::default(), Content::HfsPlus)),
            ("hfsx", hfsx()),
        ] {
            for scenario in ["binned", "restored", "emptied"] {
                let target = Arc::new(MemTarget::new(blank(&spec)));
                let as_target: Arc<dyn BlockTarget> = target.clone();
                let fs = mount_writable(as_target, content, 0).unwrap();
                let fs = fs.as_ref();
                let docs = dir(fs, fs.root(), "Docs");
                let from = path(&["Docs"]);
                for round in 0..3u8 {
                    let mut items = Vec::new();
                    for i in 0..20 {
                        let name = format!("file {i}.txt");
                        items.push((file(fs, docs, &name, &[round; 3000]), name));
                    }
                    let folder = dir(fs, docs, "Stuff");
                    file(fs, folder, "inner.txt", b"inner");
                    items.push((folder, "Stuff".into()));
                    trash_from(fs, docs, &from, &items);
                }
                let entries = list_bin(fs).unwrap();
                assert_eq!(entries.len(), 63);
                match scenario {
                    "restored" => {
                        remover(fs)(fs.root(), &[(docs, "Docs".into())]).unwrap();
                        restore_from_bin(fs, &entries, &mut keep, &remover(fs), &mut go).unwrap();
                    }
                    "emptied" => {
                        empty_bin(fs, &entries, &remover(fs), &mut go).unwrap();
                    }
                    _ => {}
                }
                fs.writer().unwrap().close().unwrap();
                std::fs::write(
                    out.join(format!("bin-item-{label}-{scenario}.img")),
                    target.snapshot(),
                )
                .unwrap();
            }
        }
    }

    /// Rule 5: how long listing, restoring and emptying take on a bin of 10,000 items.
    /// `cargo test -p disk-atlas-lib --lib --release bin_of_ten_thousand -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, prints timings"]
    #[allow(clippy::print_stdout)]
    fn bin_of_ten_thousand_items_is_listed_fast() {
        use std::time::Instant;
        let spec = Blank {
            total_blocks: 20_000,
            ..Blank::default()
        };
        let fs = mount(Content::HfsPlus, &spec);
        let fs = fs.as_ref();
        let docs = dir(fs, fs.root(), "Docs");
        let from = path(&["Docs"]);
        let mut items = Vec::new();
        for i in 0..10_000 {
            let name = format!("file {i:05}.txt");
            items.push((file(fs, docs, &name, b"x"), name));
        }
        let started = Instant::now();
        let moved = trash_from(fs, docs, &from, &items);
        println!(
            "bin 10,000 items + put-back records: {:?}",
            started.elapsed()
        );
        assert!(moved.put_back);
        let started = Instant::now();
        let entries = list_bin(fs).unwrap();
        println!(
            "list_bin: {:?} ({} entries)",
            started.elapsed(),
            entries.len()
        );
        assert_eq!(entries.len(), 10_000);
        assert!(entries.iter().all(|e| e.original_folder.is_some()));
        let started = Instant::now();
        let restored = restore_from_bin(fs, &entries, &mut keep, &remover(fs), &mut go).unwrap();
        println!("restore 10,000: {:?}", started.elapsed());
        assert_eq!(restored.len(), 10_000);
    }
}
