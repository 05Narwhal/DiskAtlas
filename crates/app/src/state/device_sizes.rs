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

//! Folder sizes on an iPhone (x5 Y9). A phone has no search index and no change feed, so a folder
//! row is measured by walking it over AFC, one folder at a time, in the background.
//!
//! The walk is capped ([`MAX_ENTRIES`] entries and [`MAX_TIME`] per folder row; the rest of the
//! folder counts as "at least"), cancellable (a flag the listing sets when the folder shown
//! changes) and never follows a link. Everything the device says is hostile: every count is
//! saturating and the stack and the entry count are bounded.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use disk_atlas_lib::fs::{DirBatch, DirProgress, FileSystem, NodeId, NodeKind};
use disk_atlas_lib::sizes::Totals;

/// The most entries one folder row's walk visits before it stops and reports a lower bound.
pub const MAX_ENTRIES: u64 = 200_000;

/// The longest one folder row's walk runs.
pub const MAX_TIME: Duration = Duration::from_secs(90);

/// The most folder rows of one listing that are measured.
pub const MAX_FOLDERS: usize = 256;

/// The deepest folder the walk enters.
const MAX_DEPTH: usize = 64;

/// Entries asked of the device per call.
const CHUNK: usize = 256;

/// Sets its flag when dropped: the walks of a listing that is no longer shown stop.
pub struct CancelOnDrop(pub std::sync::Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Measures the folder `root`: its bytes, files and folders, and whether the total is only a
/// lower bound (a cap was hit, a folder could not be read, or the walk was cancelled). `None` when
/// cancelled before anything useful was found. Blocking: background executor only.
pub fn walk(fs: &dyn FileSystem, root: NodeId, cancel: &AtomicBool) -> Option<(Totals, bool)> {
    let started = Instant::now();
    let mut totals = Totals::default();
    let mut lower = false;
    let mut seen = 0u64;
    let mut stack = vec![(root, 0usize)];
    let mut batch = DirBatch::new();
    while let Some((dir, depth)) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let Ok(mut stream) = fs.read_dir(dir) else {
            lower = true;
            continue;
        };
        loop {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            if seen >= MAX_ENTRIES || started.elapsed() >= MAX_TIME {
                return Some((totals, true));
            }
            batch.clear();
            let progress = stream.next_batch(&mut batch, CHUNK);
            for entry in batch.iter() {
                seen = seen.saturating_add(1);
                match entry.kind {
                    NodeKind::Directory => {
                        totals.folders = totals.folders.saturating_add(1);
                        if depth + 1 < MAX_DEPTH {
                            stack.push((entry.node, depth + 1));
                        } else {
                            lower = true;
                        }
                    }
                    _ => {
                        totals.files = totals.files.saturating_add(1);
                        totals.bytes = totals.bytes.saturating_add(entry.size.unwrap_or(0));
                    }
                }
            }
            match progress {
                Ok(DirProgress::More) => {}
                Ok(DirProgress::Done) => break,
                Err(_) => {
                    lower = true;
                    break;
                }
            }
        }
    }
    Some((totals, lower))
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk_atlas_lib::fs::native::NativeFs;

    #[test]
    fn walk_counts_a_tree_and_stops_when_cancelled() {
        let dir = std::env::temp_dir().join(format!("atlas-devsizes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/one.bin"), [0u8; 10]).unwrap();
        std::fs::write(dir.join("a/b/two.bin"), [0u8; 5]).unwrap();
        let fs = NativeFs::new(dir.clone(), "t").unwrap();
        let cancel = AtomicBool::new(false);
        let (totals, lower) = walk(&fs, fs.root(), &cancel).unwrap();
        assert_eq!((totals.bytes, totals.files, totals.folders), (15, 2, 2));
        assert!(!lower);
        cancel.store(true, Ordering::Release);
        assert!(walk(&fs, fs.root(), &cancel).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
