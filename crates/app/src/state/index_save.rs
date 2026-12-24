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

//! Saving a search index in place (Y6 IX4). The first save of an index writes its base; a later
//! one adds what changed to the change log behind it ([`Journal`]), so it writes kilobytes and
//! not the whole index. A new base is written when there is no log to add to, or when the log has
//! grown long, and then at most once per [`BASE_GAP`].
//!
//! One instance writes an index folder: the first to save there holds its lock file until it
//! exits, and any other only reads.
//!
//! Everything here blocks: the background executor only.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use disk_atlas_lib::error::Error;
use disk_atlas_lib::search::Index;
use disk_atlas_lib::search::dict::Dictionaries;
use disk_atlas_lib::search::journal::Journal;
use disk_atlas_lib::search::persist;

use super::index_trace;
use super::search::{cache_file_name, write_base};

/// The shortest time between two bases of one index written by one run, however much its log
/// wants a new one: a base of a large drive is hundreds of megabytes.
const BASE_GAP: Duration = Duration::from_secs(60 * 60);
/// The lock file of an index folder.
const LOCK_FILE: &str = "writer.lock";

/// What this process knows of the saved file of one index it holds. Its calls take turns.
#[derive(Default)]
pub struct SavedIndex {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The change log behind the file at `path`; `None` when the next save writes a base.
    journal: Option<Journal>,
    path: PathBuf,
    /// When this run last wrote a base of this index.
    base_written: Option<Instant>,
}

impl SavedIndex {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The saved index at `path` of the volume `id`, base and changes, in whatever state it was
    /// saved; keeps its log for the saves that follow. `None` for a file that is not there or not
    /// usable.
    pub fn load(&self, path: &Path, id: [u8; 16]) -> Option<Index> {
        let file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        match persist::load_by_id_journaled(&mut BufReader::new(file), len, id) {
            Ok(Some((index, journal))) => {
                let mut state = self.lock();
                state.journal = Some(journal);
                state.path = path.to_path_buf();
                Some(index)
            }
            Ok(None) => None,
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "a saved host index was not usable");
                None
            }
        }
    }

    /// Adds what changed from `old` to `new` to the log. Nothing is written. Does nothing when
    /// there is no log; drops a log that does not describe `old`.
    pub fn push(&self, old: &Index, new: &Index) {
        let mut state = self.lock();
        let Some(journal) = state.journal.as_mut() else {
            return;
        };
        if let Err(error) = journal.push(old, new) {
            tracing::warn!(%error, "the saved search index will be written again");
            state.journal = None;
        }
    }

    /// Saves to `dir`: appends what the log holds, or writes a base of `index` when there is no
    /// log or a long one is worth merging. True when the file is as good as this save makes it;
    /// false when nothing could be written, or another instance writes `dir`.
    pub fn save(&self, dir: &Path, index: &Index, dicts: &Dictionaries) -> bool {
        let Some(identity) = index.identity() else {
            return false;
        };
        if !is_writer(dir) {
            return false;
        }
        let name = cache_file_name(&identity.id);
        let path = dir.join(&name);
        let mut state = self.lock();
        let due = state.base_written.is_none_or(|at| at.elapsed() >= BASE_GAP);
        if state.path == path
            && let Some(journal) = &state.journal
        {
            // A base of an index the log has already moved past would lose its state.
            let merge = due && journal.wants_merge() && journal.describes(index);
            if !merge && let Some(written) = state.append() {
                return written;
            }
        }
        if !due {
            index_trace::line(|| format!("{name}: not saved, a base was written too recently"));
            return false;
        }
        match write_base(dir, &name, index, dicts) {
            Ok(journal) => {
                index_trace::line(|| format!("{name}: whole index saved"));
                state.journal = Some(journal);
                state.path = path;
                state.base_written = Some(Instant::now());
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the search index could not be saved");
                false
            }
        }
    }

    /// Appends what the log holds and never writes a base: cheap enough for quit.
    pub fn flush(&self) {
        let mut state = self.lock();
        let writes = state
            .journal
            .as_ref()
            .is_some_and(|journal| journal.pending_len() > 0);
        if writes && state.path.parent().is_some_and(is_writer) {
            state.append();
        }
    }
}

impl State {
    /// Appends the pending records. `Some(true)` when they are on disk (or there were none),
    /// `Some(false)` when the write failed and is worth another try, `None` when the file is no
    /// longer this log's and the log is dropped: a base is needed.
    fn append(&mut self) -> Option<bool> {
        let journal = self.journal.as_mut()?;
        let bytes = journal.pending_len();
        if bytes == 0 {
            return Some(true);
        }
        let _job = disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexSave);
        let mut file = match OpenOptions::new().read(true).write(true).open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.journal = None;
                return None;
            }
            Err(error) => {
                tracing::warn!(%error, "the search index could not be saved");
                return Some(false);
            }
        };
        match journal.append_to(&mut file) {
            Ok(()) => {
                index_trace::line(|| {
                    let name = self.path.file_name().unwrap_or_default();
                    format!("{}: {bytes} bytes of changes saved", name.display())
                });
                Some(true)
            }
            Err(Error::Unsupported(what)) => {
                tracing::warn!(%what, "the saved search index will be written again");
                self.journal = None;
                None
            }
            Err(error) => {
                tracing::warn!(%error, "the search index could not be saved");
                Some(false)
            }
        }
    }
}

/// True when this process writes the indexes of `dir`: the first instance to save there, until
/// it exits. Asked again at each save, so a later instance takes over once that one has gone.
fn is_writer(dir: &Path) -> bool {
    static HELD: Mutex<Vec<(PathBuf, File)>> = Mutex::new(Vec::new());
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if held.iter().any(|(of, _)| of == dir) {
        return true;
    }
    // A folder or a lock file that cannot be made: the save itself will say so.
    let opened = fs::create_dir_all(dir).and_then(|()| {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(LOCK_FILE))
    });
    let Ok(file) = opened else {
        return true;
    };
    match file.try_lock() {
        Ok(()) => {
            held.push((dir.to_path_buf(), file));
            true
        }
        Err(TryLockError::WouldBlock) => false,
        // A file system without locks: one instance is the usual case.
        Err(TryLockError::Error(_)) => true,
    }
}

#[cfg(test)]
#[path = "index_save_tests.rs"]
mod tests;
