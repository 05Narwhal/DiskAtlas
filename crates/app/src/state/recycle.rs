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

//! The Recycle Bin (Trash on Linux): what is in it, and Restore, Delete permanently and Empty
//! (`x1-explorer-parity.md` 3.5). The system lists the bin; nothing here parses a file. On
//! macOS the crate cannot list the Trash, so [`SUPPORTED`] is false and the sidebar leaves the
//! row out (Finder owns the Trash there).
//!
//! Everything here blocks; the view runs it on the background executor.

use std::ffi::OsString;
use std::path::PathBuf;

/// Whether this platform can list the bin.
pub const SUPPORTED: bool = cfg!(any(windows, all(unix, not(target_os = "macos"))));

/// How big an item in the bin is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinSize {
    /// A file, in bytes.
    Bytes(u64),
    /// A folder, by the number of things directly in it.
    Entries(usize),
    /// The system would not say.
    Unknown,
}

/// One item in the bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinRow {
    /// The system's identifier for the item; what the actions match on.
    pub id: OsString,
    /// The name it had.
    pub name: String,
    /// The folder it was deleted from.
    pub parent: PathBuf,
    /// Seconds since the Unix epoch.
    pub deleted: i64,
    /// Its size.
    pub size: BinSize,
}

/// The size column: "1.2 MB", "3 items" or an empty cell.
pub fn size_text(size: BinSize) -> String {
    match size {
        BinSize::Bytes(bytes) => crate::format::size(bytes),
        BinSize::Entries(count) => crate::format::items(count),
        BinSize::Unknown => String::new(),
    }
}

/// Newest deletion first, then by name, so the order is the same every time.
pub fn sort_newest(rows: &mut [BinRow]) {
    rows.sort_by(|a, b| {
        b.deleted
            .cmp(&a.deleted)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
mod system {
    use std::collections::HashSet;
    use std::ffi::OsString;

    use super::{BinRow, BinSize, sort_newest};
    use crate::platform::com_thread::run;

    pub fn load() -> Result<Vec<BinRow>, String> {
        run(load_inner)
    }

    fn load_inner() -> Result<Vec<BinRow>, String> {
        let items = trash::os_limited::list().map_err(|error| error.to_string())?;
        let mut rows: Vec<BinRow> = items
            .into_iter()
            .map(|item| {
                let size = match trash::os_limited::metadata(&item).map(|meta| meta.size) {
                    Ok(trash::TrashItemSize::Bytes(bytes)) => BinSize::Bytes(bytes),
                    Ok(trash::TrashItemSize::Entries(count)) => BinSize::Entries(count),
                    Err(_) => BinSize::Unknown,
                };
                BinRow {
                    name: item.name.to_string_lossy().into_owned(),
                    parent: item.original_parent.clone(),
                    deleted: item.time_deleted,
                    size,
                    id: item.id,
                }
            })
            .collect();
        sort_newest(&mut rows);
        Ok(rows)
    }

    /// The bin's items whose ids are in `ids`.
    fn items_of(ids: &[OsString]) -> Result<Vec<trash::TrashItem>, String> {
        let wanted: HashSet<&OsString> = ids.iter().collect();
        let all = trash::os_limited::list().map_err(|error| error.to_string())?;
        let found: Vec<trash::TrashItem> = all
            .into_iter()
            .filter(|item| wanted.contains(&item.id))
            .collect();
        if found.is_empty() && !ids.is_empty() {
            return Err("Those items are no longer in the bin.".to_owned());
        }
        Ok(found)
    }

    pub fn restore(ids: &[OsString]) -> Result<(), String> {
        run(|| trash::os_limited::restore_all(items_of(ids)?).map_err(|error| error.to_string()))
    }

    pub fn purge(ids: &[OsString]) -> Result<(), String> {
        run(|| trash::os_limited::purge_all(items_of(ids)?).map_err(|error| error.to_string()))
    }

    pub fn empty() -> Result<(), String> {
        run(|| {
            let all = trash::os_limited::list().map_err(|error| error.to_string())?;
            trash::os_limited::purge_all(all).map_err(|error| error.to_string())
        })
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod system {
    use std::ffi::OsString;

    use super::BinRow;

    const NO: &str = "Open the Trash in Finder.";

    pub fn load() -> Result<Vec<BinRow>, String> {
        Err(NO.to_owned())
    }
    pub fn restore(_: &[OsString]) -> Result<(), String> {
        Err(NO.to_owned())
    }
    pub fn purge(_: &[OsString]) -> Result<(), String> {
        Err(NO.to_owned())
    }
    pub fn empty() -> Result<(), String> {
        Err(NO.to_owned())
    }
}

/// Lists the bin, newest deletion first.
pub fn load() -> Result<Vec<BinRow>, String> {
    system::load()
}

/// Puts the items with these ids back where they were deleted from.
pub fn restore(ids: &[OsString]) -> Result<(), String> {
    system::restore(ids)
}

/// Deletes the items with these ids for good.
pub fn purge(ids: &[OsString]) -> Result<(), String> {
    system::purge(ids)
}

/// Deletes everything in the bin for good.
pub fn empty() -> Result<(), String> {
    system::empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, deleted: i64) -> BinRow {
        BinRow {
            id: OsString::from(format!("{name}-{deleted}")),
            name: name.to_owned(),
            parent: PathBuf::from("/x"),
            deleted,
            size: BinSize::Unknown,
        }
    }

    #[test]
    fn newest_first_then_by_name_ignoring_case() {
        let mut rows = vec![row("b", 5), row("A", 9), row("a", 5), row("c", 9)];
        sort_newest(&mut rows);
        let names: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.deleted)).collect();
        assert_eq!(names, [("A", 9), ("c", 9), ("a", 5), ("b", 5)]);
    }

    #[test]
    fn size_column_reads_files_folders_and_unknown() {
        assert_eq!(size_text(BinSize::Bytes(0)), crate::format::size(0));
        assert_eq!(size_text(BinSize::Entries(3)), crate::format::items(3));
        assert_eq!(size_text(BinSize::Unknown), "");
    }

    #[test]
    fn extreme_times_and_empty_names_sort_without_panicking() {
        let mut rows = vec![row("", i64::MIN), row("", i64::MAX), row("\u{0}", 0)];
        sort_newest(&mut rows);
        assert_eq!(rows[0].deleted, i64::MAX);
        assert_eq!(rows[2].deleted, i64::MIN);
    }
}
