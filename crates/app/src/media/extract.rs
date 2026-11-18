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

//! The extraction cache: ffmpeg needs a real file to seek in, so a video
//! inside a disk or an image is copied here first.
//!
//! Bounds (Y12): one file at most [`MAX_FILE`] bytes; the whole folder at
//! most [`MAX_TOTAL`], oldest file evicted first when a new one needs room.
//! The folder is cleared when the app starts (a staged file is only ever a
//! copy). Names are made here, never taken from the disk, so a hostile file
//! name cannot escape the folder.

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use anyhow::{bail, ensure};
use disk_atlas_lib::io::block::BlockSource;

/// Largest file copied out of a disk.
pub const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

/// Most bytes the folder keeps.
pub const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;

const PIECE: usize = 1024 * 1024;

/// The folder staged files live in.
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("disk-atlas-media")
}

/// Empties the folder. Called once at start.
pub fn clear() {
    let _ = fs::remove_dir_all(folder());
}

/// A file name made from the extension of `name` only: letters and digits, at
/// most eight of them.
fn safe_extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| {
            ext.chars()
                .filter(char::is_ascii_alphanumeric)
                .take(8)
                .collect::<String>()
        })
        .filter(|ext| !ext.is_empty())
        .unwrap_or_else(|| "bin".to_owned())
}

/// Deletes the oldest files in `dir` until `incoming` more bytes fit under `cap`.
fn make_room(dir: &Path, incoming: u64, cap: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| {
                (
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    meta.len(),
                    e.path(),
                )
            })
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total.saturating_add(incoming) <= cap {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

/// Copies the stream into the cache and returns the copy's path. Checks
/// `cancel` between pieces; a cancelled copy is removed and is `Ok(None)`.
pub fn stage(
    source: &dyn BlockSource,
    name: &str,
    cancel: &AtomicBool,
) -> anyhow::Result<Option<PathBuf>> {
    stage_in(&folder(), source, name, cancel, MAX_FILE, MAX_TOTAL)
}

fn stage_in(
    dir: &Path,
    source: &dyn BlockSource,
    name: &str,
    cancel: &AtomicBool,
    max_file: u64,
    max_total: u64,
) -> anyhow::Result<Option<PathBuf>> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let len = source.len();
    ensure!(
        len <= max_file,
        "This file is too large to play from inside a disk."
    );
    fs::create_dir_all(dir)?;
    make_room(dir, len, max_total);
    let path = dir.join(format!(
        "{}-{}.{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
        safe_extension(name)
    ));
    let mut file = File::create(&path)?;
    let mut buffer = vec![0u8; PIECE];
    let mut at = 0u64;
    while at < len {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Ok(None);
        }
        let piece = usize::try_from(len - at).unwrap_or(PIECE).min(PIECE);
        if let Err(error) = source.read_bulk(at, &mut buffer[..piece]) {
            drop(file);
            let _ = fs::remove_file(&path);
            bail!("{error}");
        }
        file.write_all(&buffer[..piece])?;
        at += piece as u64;
    }
    file.flush()?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk_atlas_lib::io::block::MemSource;

    fn temp(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("da-extract-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn hostile_names_cannot_leave_the_folder() {
        assert_eq!(safe_extension("../../evil.m\\p4"), "mp4");
        assert_eq!(safe_extension("noext"), "bin");
        assert_eq!(safe_extension("a.averyveryverylongextension"), "averyver");
        let dir = temp("names");
        let source = MemSource::new(vec![1u8; 10]);
        let go = AtomicBool::new(false);
        let path = stage_in(&dir, &source, "..\\..\\x.mkv", &go, 100, 1000)
            .unwrap()
            .unwrap();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(fs::read(&path).unwrap(), vec![1u8; 10]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn size_caps_and_eviction_hold() {
        let dir = temp("caps");
        let go = AtomicBool::new(false);
        let big = MemSource::new(vec![0u8; 50]);
        assert!(stage_in(&dir, &big, "a.mp4", &go, 40, 1000).is_err());
        let first = stage_in(&dir, &big, "a.mp4", &go, 100, 120)
            .unwrap()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let second = stage_in(&dir, &big, "b.mp4", &go, 100, 120)
            .unwrap()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        // The third needs room: the oldest goes.
        let third = stage_in(&dir, &big, "c.mp4", &go, 100, 120)
            .unwrap()
            .unwrap();
        assert!(!first.exists() && second.exists() && third.exists());
        let stop = AtomicBool::new(true);
        assert!(
            stage_in(&dir, &big, "d.mp4", &stop, 100, 120)
                .unwrap()
                .is_none()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
