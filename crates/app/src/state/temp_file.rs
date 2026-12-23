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

//! Saving one file from two processes (the app and the picker a program opens). A save writes a
//! temporary file and renames it: with one shared name their bytes would mix, so each has its
//! own, and a file that holds both processes' changes is read and rewritten under its lock.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// A temporary file older than this belongs to a process that was stopped while it saved.
const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Where to write the next `target`: a name beside it that nothing else is writing. Removes the
/// temporary files of `target` that a stopped process left behind.
pub fn beside(target: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    if let Some(dir) = target.parent() {
        sweep(dir, &name, SystemTime::now());
    }
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!("{name}.{}-{unique}.tmp", std::process::id()))
}

/// The lock every process takes before it reads and rewrites `path`, released when dropped.
/// `None` where it cannot be had; the save then goes ahead without it.
pub fn hold(path: &Path) -> Option<File> {
    fs::create_dir_all(path.parent()?).ok()?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Removes the stale temporary files of the file called `name` in `dir`, and nothing else.
fn sweep(dir: &Path, name: &str, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|f| is_temp_of(f, name))
        {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > STALE_AFTER));
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// True when `file` is a name [`beside`] gives for `name`.
fn is_temp_of(file: &str, name: &str) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    file.strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .and_then(|middle| middle.split_once('-'))
        .is_some_and(|(process, unique)| number(process) && number(unique))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_save_has_its_own_name_and_only_stale_ones_of_this_file_go() {
        let dir = std::env::temp_dir().join(format!("disk-atlas-temp-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a scratch folder");
        let target = dir.join("a.idx");
        let (first, second) = (beside(&target), beside(&target));
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(dir.as_path()));

        // What a stopped process left, a file being written now, and files that only look alike.
        let names = [
            "a.idx.7-0.tmp",
            "a.idx.tmp",
            "a.idx.x-0.tmp",
            "b.idx.7-0.tmp",
            "a.idx",
        ];
        for name in names {
            fs::write(dir.join(name), "x").expect("a file");
        }
        let left = |dir: &Path| {
            let mut left: Vec<String> = fs::read_dir(dir)
                .expect("the folder")
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            left.sort();
            left
        };
        sweep(&dir, "a.idx", SystemTime::now());
        assert_eq!(left(&dir).len(), names.len(), "a day has not passed");
        sweep(&dir, "a.idx", SystemTime::now() + STALE_AFTER * 2);
        assert_eq!(
            left(&dir),
            ["a.idx", "a.idx.tmp", "a.idx.x-0.tmp", "b.idx.7-0.tmp"]
        );
        fs::remove_dir_all(&dir).ok();
    }
}
