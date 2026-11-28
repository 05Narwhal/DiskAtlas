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

//! What Disk Atlas keeps on disk besides the settings file, for Settings, Storage and cache
//! (Y1 U1, item 16): thumbnails, staged files, saved indexes and logs, each with a size and a
//! Clear. Blocking filesystem work: call it from a background task. Clearing empties a folder's
//! contents and never the settings file, which lives in the config folder, not in any of these.

use std::fs;
use std::path::{Path, PathBuf};

/// Entries looked at per folder before a size stops counting. Bounds a runaway folder.
const MAX_ENTRIES: usize = 2_000_000;

/// One kind of kept data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Thumbnails,
    Staged,
    Indexes,
    Logs,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Thumbnails, Kind::Staged, Kind::Indexes, Kind::Logs];

    pub const fn label(self) -> &'static str {
        match self {
            Kind::Thumbnails => "Thumbnails",
            Kind::Staged => "Staged copies",
            Kind::Indexes => "Saved indexes",
            Kind::Logs => "Logs",
        }
    }

    pub const fn help(self) -> &'static str {
        match self {
            Kind::Thumbnails => "Pictures made for the list and Quick Look; made again when needed",
            Kind::Staged => {
                "Files set aside while dragging out or playing media; made again when needed"
            }
            Kind::Indexes => {
                "Saved search indexes and folder sizes; each volume is scanned again next time"
            }
            Kind::Logs => "Older log files; the current log stays",
        }
    }

    /// The folders this kind lives in, those this system has.
    pub fn folders(self) -> Vec<PathBuf> {
        match self {
            Kind::Thumbnails => super::thumb_cache::dir().into_iter().collect(),
            Kind::Staged => [
                crate::state::drag_stage::root(),
                Some(crate::media::extract::folder()),
            ]
            .into_iter()
            .flatten()
            .collect(),
            Kind::Indexes => [super::search::saved_index_dir(), super::saved_sizes::dir()]
                .into_iter()
                .flatten()
                .collect(),
            Kind::Logs => crate::logging::log_dir().into_iter().collect(),
        }
    }

    /// Whether `name` (an entry at the top of a folder) is spared by Clear.
    fn spared(self, name: &str) -> bool {
        self == Kind::Logs && name == "disk-atlas.log"
    }
}

/// Bytes in `folder`, not following links. Entries over [`MAX_ENTRIES`] are not counted.
pub fn measure(kind: Kind) -> u64 {
    let mut seen = 0;
    kind.folders()
        .iter()
        .map(|folder| {
            let spared = fs::symlink_metadata(folder.join("disk-atlas.log"))
                .ok()
                .filter(|_| kind == Kind::Logs)
                .map_or(0, |meta| meta.len());
            size_of(folder, &mut seen).saturating_sub(spared)
        })
        .sum()
}

fn size_of(folder: &Path, seen: &mut usize) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        *seen += 1;
        if *seen > MAX_ENTRIES {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            total = total.saturating_add(size_of(&entry.path(), seen));
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Removes what `kind` keeps; returns the bytes freed. A file in use stays, and the next count
/// shows it. Links are removed, never followed.
pub fn clear(kind: Kind) -> u64 {
    let before = measure(kind);
    for folder in kind.folders() {
        clear_folder(kind, &folder);
    }
    before.saturating_sub(measure(kind))
}

fn clear_folder(kind: Kind, folder: &Path) {
    // A folder with no parent, or a bare root, is never emptied.
    if folder.parent().is_none() || folder.components().count() < 3 {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if kind.spared(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        let is_real_dir = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
        let result = if is_real_dir {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = result {
            tracing::debug!(%error, path = %path.display(), "storage: not removed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("da-storage-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.bin"), [0u8; 10]).unwrap();
        fs::write(dir.join("sub").join("b.bin"), [0u8; 5]).unwrap();
        fs::write(dir.join("disk-atlas.log"), [0u8; 7]).unwrap();
        dir
    }

    #[test]
    fn size_counts_nested_files() {
        let dir = scratch("size");
        assert_eq!(size_of(&dir, &mut 0), 22);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clear_empties_the_folder_but_spares_the_live_log() {
        let dir = scratch("clear");
        clear_folder(Kind::Logs, &dir);
        assert_eq!(size_of(&dir, &mut 0), 7);
        clear_folder(Kind::Thumbnails, &dir);
        assert_eq!(size_of(&dir, &mut 0), 0);
        assert!(dir.is_dir());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bare_root_is_never_emptied() {
        clear_folder(Kind::Thumbnails, Path::new("/"));
        clear_folder(Kind::Thumbnails, Path::new("C:\\"));
    }
}
