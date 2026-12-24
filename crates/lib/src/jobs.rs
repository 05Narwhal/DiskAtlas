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

//! Which background work is running now, for the app's freeze recorder (Y6 I1). Counting only:
//! one atomic add when a piece of work starts and one when it ends.

use std::sync::atomic::{AtomicU32, Ordering};

/// A kind of background work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// An index is built or loaded.
    IndexBuild,
    /// A ready index is brought up to date.
    IndexRefresh,
    /// An index is written to its saved file.
    IndexSave,
    /// The index service's answer is turned into an index.
    IndexMirror,
    /// A folder-size worker reads a folder.
    SizeRead,
    /// A filesystem's size table is built.
    SizeTable,
    /// The folder sizes are written to disk.
    SizeSave,
    /// A copy, move, delete or other queued transfer runs.
    Transfer,
    /// A thumbnail or icon is made.
    Thumbnail,
    /// The storage page scans a drive.
    StorageScan,
}

/// How many kinds there are.
pub const KINDS: usize = 10;

impl Job {
    /// Every kind, in the order of [`counts`].
    pub const ALL: [Self; KINDS] = [
        Self::IndexBuild,
        Self::IndexRefresh,
        Self::IndexSave,
        Self::IndexMirror,
        Self::SizeRead,
        Self::SizeTable,
        Self::SizeSave,
        Self::Transfer,
        Self::Thumbnail,
        Self::StorageScan,
    ];

    /// The name a record shows.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::IndexBuild => "index-build",
            Self::IndexRefresh => "index-refresh",
            Self::IndexSave => "index-save",
            Self::IndexMirror => "index-mirror",
            Self::SizeRead => "size-read",
            Self::SizeTable => "size-table",
            Self::SizeSave => "size-save",
            Self::Transfer => "transfer",
            Self::Thumbnail => "thumbnail",
            Self::StorageScan => "storage-scan",
        }
    }
}

static RUNNING: [AtomicU32; KINDS] = [const { AtomicU32::new(0) }; KINDS];

/// Counts a piece of work while it lives.
#[must_use = "the work is counted until this is dropped"]
#[derive(Debug)]
pub struct Running(Job);

/// Starts counting a `job`.
pub fn running(job: Job) -> Running {
    if let Some(count) = RUNNING.get(job as usize) {
        count.fetch_add(1, Ordering::Relaxed);
    }
    Running(job)
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(count) = RUNNING.get(self.0 as usize) {
            count.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// How many of each kind run now, in the order of [`Job::ALL`].
#[must_use]
pub fn counts() -> [u32; KINDS] {
    std::array::from_fn(|i| {
        RUNNING
            .get(i)
            .map_or(0, |count| count.load(Ordering::Relaxed))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_counted_while_it_lives() {
        for (place, job) in Job::ALL.into_iter().enumerate() {
            assert_eq!(job as usize, place);
        }
        // Nothing else in this crate's tests saves an index, so this kind is ours alone.
        let kind = Job::IndexSave as usize;
        let first = running(Job::IndexSave);
        let second = running(Job::IndexSave);
        assert_eq!(counts()[kind], 2);
        drop(first);
        assert_eq!(counts()[kind], 1);
        drop(second);
        assert_eq!(counts()[kind], 0);
    }
}
