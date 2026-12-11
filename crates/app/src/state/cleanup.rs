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

//! What a drive holds that can go (Y2 B3, item 13): temporary files, browser and app caches, Disk
//! Atlas's own caches and the Recycle Bin. Only these groups (Julian, 2026-11-28). Everything here
//! blocks: the view runs it on the background executor.
//!
//! The candidate folders are a short allowlist, each under the user's profile or the system
//! temp folder and never the profile itself, a drive root or a folder above one ([`safe_folder`]).
//! Measuring is a bounded walk that never follows links. Cleaning sends a folder's direct children
//! to the Recycle Bin in one call, or purges for good where the group says so; it never falls
//! back from one to the other silently.

use std::fs;
use std::path::{Path, PathBuf};

use super::storage::Kind;

/// Entries looked at per group before a size stops counting. Bounds a runaway cache.
const MAX_ENTRIES: usize = 2_000_000;

/// The folders the candidates are made from: a plain value so the rules are testable.
#[derive(Debug, Clone, Default)]
pub struct Dirs {
    pub temp: Option<PathBuf>,
    pub windows_temp: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `%LOCALAPPDATA%`.
    pub local_data: Option<PathBuf>,
    /// `~/Library/Caches` or `$XDG_CACHE_HOME`.
    pub cache_home: Option<PathBuf>,
}

impl Dirs {
    pub fn current() -> Self {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        Self {
            temp: Some(std::env::temp_dir()),
            windows_temp: if cfg!(windows) {
                var("SystemRoot").map(|root| root.join("Temp"))
            } else {
                None
            },
            home: var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }),
            local_data: if cfg!(windows) {
                var("LOCALAPPDATA")
            } else {
                None
            },
            cache_home: if cfg!(target_os = "macos") {
                var("HOME").map(|home| home.join("Library").join("Caches"))
            } else if cfg!(unix) {
                var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache")))
            } else {
                None
            },
        }
    }
}

/// True when `path` may be emptied: a real folder at least two levels down (or the system temp
/// folder), never the profile or its local data folder, and never a folder above them.
pub fn safe_folder(path: &Path, dirs: &Dirs) -> bool {
    let normal = path
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    let is_temp = dirs.temp.as_deref() == Some(path);
    if normal < 2 && !is_temp {
        return false;
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let protected = [dirs.home.as_deref(), dirs.local_data.as_deref()];
    !protected.into_iter().flatten().any(|p| p.starts_with(path))
}

/// How far a measuring has gone: how many entries it has seen, and when it must stop. A walk past
/// either limit stops where it is, and the bytes it returns are then "at least".
struct Walk {
    seen: usize,
    deadline: Option<std::time::Instant>,
    cut: bool,
}

impl Walk {
    fn new(budget: Option<std::time::Duration>) -> Self {
        Self {
            seen: 0,
            deadline: budget.map(|b| std::time::Instant::now() + b),
            cut: false,
        }
    }

    /// Counts one entry; true when the walk must stop.
    fn step(&mut self) -> bool {
        self.seen += 1;
        // The clock is read once per 256 entries, not per entry.
        if self.seen > MAX_ENTRIES
            || (self.seen.is_multiple_of(256)
                && self
                    .deadline
                    .is_some_and(|d| std::time::Instant::now() >= d))
        {
            self.cut = true;
        }
        self.cut
    }
}

fn size_of(folder: &Path, walk: &mut Walk) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        if walk.step() {
            break;
        }
        // `DirEntry::metadata` does not follow links and costs nothing extra on Windows.
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_symlink() {
            continue;
        }
        if meta.is_dir() {
            total = total.saturating_add(size_of(&entry.path(), walk));
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Entries changed within this long are left alone: a download or install in progress, a running
/// browser's cache, a drag in flight.
const RECENT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Every folder Disk Atlas itself keeps: no clean-up of another group takes one, or a folder
/// that holds one.
pub fn own_folders() -> Vec<PathBuf> {
    Kind::ALL
        .into_iter()
        .flat_map(Kind::folders)
        .chain(super::drag_stage::root())
        .chain(std::iter::once(crate::media::extract::folder()))
        .collect()
}

/// Whether a clean-up of temp or caches may take the entry `path` (`meta` is its own, links not
/// followed): a plain file or folder, not hidden on unix (sockets and X11 lock folders live
/// there), not changed within [`RECENT`] of `now`, and not one of `own` or above one.
pub fn takeable(
    path: &Path,
    meta: &fs::Metadata,
    own: &[PathBuf],
    now: std::time::SystemTime,
) -> bool {
    if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
        return false;
    }
    if own
        .iter()
        .any(|o| o.starts_with(path) || path.starts_with(o))
    {
        return false;
    }
    if cfg!(unix)
        && path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
    {
        return false;
    }
    meta.modified()
        .is_ok_and(|modified| now.duration_since(modified).is_ok_and(|age| age >= RECENT))
}

/// The direct children of `folders` that [`takeable`] allows: what a clean-up of temp or caches
/// moves, and what [`measure_takeable`] counts.
pub fn children(folders: &[PathBuf], own: &[PathBuf], now: std::time::SystemTime) -> Vec<PathBuf> {
    folders
        .iter()
        .filter_map(|f| fs::read_dir(f).ok())
        .flat_map(|entries| {
            entries
                .flatten()
                .filter(|e| {
                    e.metadata()
                        .is_ok_and(|m| takeable(&e.path(), &m, own, now))
                })
                .map(|e| e.path())
        })
        .collect()
}

/// Bytes a clean-up of `folder` would move (the size of its takeable children), stopping after
/// `budget` when there is one; the flag says it stopped early ("at least").
pub fn measure_takeable_within(
    folder: &Path,
    own: &[PathBuf],
    now: std::time::SystemTime,
    budget: Option<std::time::Duration>,
) -> (u64, bool) {
    let mut walk = Walk::new(budget);
    let bytes = children(std::slice::from_ref(&folder.to_path_buf()), own, now)
        .iter()
        .map(|child| match fs::symlink_metadata(child) {
            Ok(meta) if meta.is_dir() => size_of(child, &mut walk),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum();
    (bytes, walk.cut)
}

/// What a clean-up did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Items moved or removed.
    pub done: usize,
    /// A line for the toast: what stayed and why, empty when all went.
    pub problem: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> Dirs {
        Dirs {
            temp: Some(PathBuf::from("/tmp")),
            windows_temp: None,
            home: Some(PathBuf::from("/home/me")),
            local_data: Some(PathBuf::from("/home/me/AppData/Local")),
            cache_home: Some(PathBuf::from("/home/me/.cache")),
        }
    }

    #[test]
    fn a_root_the_profile_and_what_holds_them_are_never_candidates() {
        let d = dirs();
        for bad in [
            "/",
            "/home",
            "/home/me",
            "/home/me/AppData",
            "/home/me/AppData/Local",
        ] {
            assert!(!safe_folder(Path::new(bad), &d), "{bad}");
        }
        assert!(!safe_folder(Path::new("/home/me/../x"), &d));
        assert!(safe_folder(Path::new("/tmp"), &d));
        assert!(safe_folder(Path::new("/home/me/.cache"), &d));
        assert!(safe_folder(Path::new("/home/me/AppData/Local/Temp"), &d));
    }

    #[test]
    fn a_measuring_past_its_budget_stops_and_says_so() {
        let dir = std::env::temp_dir().join(format!("da-budget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let week = std::time::Duration::from_secs(7 * 24 * 60 * 60);
        let old = std::time::SystemTime::now() - week;
        for i in 0..600 {
            let path = dir.join(format!("f{i}"));
            fs::write(&path, [0u8; 1]).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let now = std::time::SystemTime::now();
        // A budget of nothing: the walk is cut or finished, never an error, and a cut says so.
        let (bytes, cut) = measure_takeable_within(&dir, &[], now, Some(std::time::Duration::ZERO));
        assert!(bytes <= 600 && (cut || bytes == 600), "{bytes} {cut}");
        let (bytes, cut) = measure_takeable_within(&dir, &[], now, None);
        assert_eq!((bytes, cut), (600, false));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_clean_up_takes_old_plain_entries_only() {
        let dir = std::env::temp_dir().join(format!("da-takeable-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("mine")).unwrap();
        fs::write(dir.join("old"), [0u8; 10]).unwrap();
        fs::write(dir.join("fresh"), [0u8; 4]).unwrap();
        fs::write(dir.join(".hidden"), [0u8; 3]).unwrap();
        fs::write(dir.join("mine").join("x"), [0u8; 2]).unwrap();
        let week = std::time::Duration::from_secs(7 * 24 * 60 * 60);
        let old = std::time::SystemTime::now() - week;
        for name in ["old", ".hidden"] {
            let file = fs::File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap();
            file.set_modified(old).unwrap();
        }
        let own = vec![dir.join("mine")];
        let now = std::time::SystemTime::now();
        let taken = children(std::slice::from_ref(&dir), &own, now);
        // The fresh file and Disk Atlas's own folder stay; a dot-entry stays on unix only.
        let expected = if cfg!(unix) {
            vec![dir.join("old")]
        } else {
            let mut both = vec![dir.join(".hidden"), dir.join("old")];
            both.sort();
            both
        };
        let mut taken_sorted = taken.clone();
        taken_sorted.sort();
        assert_eq!(taken_sorted, expected);
        let sized = measure_takeable_within(&dir, &own, now, None).0;
        assert_eq!(sized, if cfg!(unix) { 10 } else { 13 });
        fs::remove_dir_all(&dir).unwrap();
    }
}
