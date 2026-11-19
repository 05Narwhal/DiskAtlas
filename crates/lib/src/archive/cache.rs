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

//! The extraction cache: decompressed archive entries kept on disk.
//!
//! Entries that cannot be read in place (anything compressed past the
//! in-memory threshold, solid streams) are extracted into one folder. The
//! cache is bounded: when a finished file would pass the cap, the least
//! recently used files that nobody holds open are deleted first. A file that
//! a live [`BlockSource`] still holds is never evicted. A file larger than the
//! whole cap is an error, not a thrash.
//!
//! Files are written under a temporary name and renamed when complete, and
//! named by a hash of (archive id, entry id), never by the entry's own name.
//! Bytes being written are not counted until they are renamed, so the folder
//! can briefly hold `cap` plus one in-flight file per concurrent extraction.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::stream::{Trip, from_io};
use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::io::block::BlockSource;
use crate::io::file::FileSource;

/// Default cap: 2 GiB.
pub const DEFAULT_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Every file the cache makes starts with this, so clearing touches only them.
const PREFIX: &str = "atlas-archive-";

struct Slot {
    path: PathBuf,
    size: u64,
    last_used: u64,
    /// Cloned into every open [`CachedFile`]; a count above 1 means in use.
    pin: Arc<()>,
}

#[derive(Default)]
struct State {
    slots: HashMap<(u64, u64), Slot>,
    total: u64,
    tick: u64,
}

/// Shared, thread-safe store of extracted entries. See the module docs.
pub struct ExtractionCache {
    dir: PathBuf,
    cap: u64,
    state: Mutex<State>,
    next_archive: AtomicU64,
    next_temp: AtomicU64,
}

impl ExtractionCache {
    /// A cache in `dir` (created if missing) holding at most `cap_bytes` of
    /// finished files. Deletes the files a previous run left there (only
    /// those this cache names).
    pub fn new(dir: PathBuf, cap_bytes: u64) -> Result<Self> {
        let io_err = |op: &'static str, path: &Path, e: io::Error| {
            Error::io(
                IoContext::Path {
                    op,
                    path: path.to_path_buf(),
                },
                e,
            )
        };
        fs::create_dir_all(&dir).map_err(|e| io_err("creating", &dir, e))?;
        let entries = fs::read_dir(&dir).map_err(|e| io_err("listing", &dir, e))?;
        for entry in entries.flatten() {
            let is_ours = entry.file_name().to_string_lossy().starts_with(PREFIX)
                && entry.file_type().is_ok_and(|t| t.is_file());
            if is_ours {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(Self {
            dir,
            cap: cap_bytes,
            state: Mutex::new(State::default()),
            next_archive: AtomicU64::new(1),
            next_temp: AtomicU64::new(1),
        })
    }

    /// The folder the files live in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The cap in bytes.
    pub fn cap_bytes(&self) -> u64 {
        self.cap
    }

    /// Bytes of finished files currently held.
    pub fn used_bytes(&self) -> u64 {
        self.lock().total
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A fresh identity for one open archive.
    pub(crate) fn register(&self) -> u64 {
        self.next_archive.fetch_add(1, Ordering::Relaxed)
    }

    fn file_name(archive: u64, entry: u64) -> String {
        let mut h = DefaultHasher::new();
        (archive, entry).hash(&mut h);
        format!("{PREFIX}{:016x}-{archive:x}.bin", h.finish())
    }

    fn open_slot(slot: &mut Slot, tick: u64) -> Option<Arc<dyn BlockSource>> {
        slot.last_used = tick;
        let source = FileSource::open(&slot.path).ok()?;
        Some(Arc::new(CachedFile {
            source,
            _pin: Arc::clone(&slot.pin),
        }))
    }

    /// The extracted file for (`archive`, `entry`): from the cache, or made by
    /// `fill`, which writes the decompressed bytes. `size_hint` (the declared
    /// size) lets an entry that cannot fit fail before any work.
    pub(crate) fn get_or_extract(
        &self,
        archive: u64,
        entry: u64,
        size_hint: Option<u64>,
        fill: &mut dyn FnMut(&mut dyn Write) -> Result<()>,
    ) -> Result<Arc<dyn BlockSource>> {
        let key = (archive, entry);
        {
            let mut state = self.lock();
            state.tick = state.tick.saturating_add(1);
            let tick = state.tick;
            if let Some(slot) = state.slots.get_mut(&key) {
                if let Some(source) = Self::open_slot(slot, tick) {
                    return Ok(source);
                }
                // The file vanished from under us: forget it and extract again.
                let size = slot.size;
                state.slots.remove(&key);
                state.total = state.total.saturating_sub(size);
            }
        }
        let too_large = |limit| -> Error { Trip::TooLarge { limit }.into_error() };
        if size_hint.is_some_and(|s| s > self.cap) {
            return Err(too_large(self.cap));
        }
        let temp = self.dir.join(format!(
            "{PREFIX}{:016x}.tmp",
            self.next_temp.fetch_add(1, Ordering::Relaxed)
        ));
        let written = self.write_temp(&temp, fill);
        let size = match written {
            Ok(size) => size,
            Err(e) => {
                let _ = fs::remove_file(&temp);
                return Err(e);
            }
        };
        let finished = self.finish(key, &temp, size);
        if finished.is_err() {
            let _ = fs::remove_file(&temp);
        }
        finished
    }

    fn write_temp(
        &self,
        temp: &Path,
        fill: &mut dyn FnMut(&mut dyn Write) -> Result<()>,
    ) -> Result<u64> {
        let file = File::create(temp).map_err(|e| {
            Error::io(
                IoContext::Path {
                    op: "creating",
                    path: temp.to_path_buf(),
                },
                e,
            )
        })?;
        let mut writer = CapWriter {
            inner: BufWriter::new(file),
            written: 0,
            cap: self.cap,
        };
        fill(&mut writer)?;
        writer.flush().map_err(from_io)?;
        Ok(writer.written)
    }

    fn finish(&self, key: (u64, u64), temp: &Path, size: u64) -> Result<Arc<dyn BlockSource>> {
        let mut state = self.lock();
        state.tick = state.tick.saturating_add(1);
        let tick = state.tick;
        // Another thread may have finished the same entry meanwhile.
        if let Some(slot) = state.slots.get_mut(&key)
            && let Some(source) = Self::open_slot(slot, tick)
        {
            let _ = fs::remove_file(temp);
            return Ok(source);
        }
        // Evict least recently used, unheld files until the new one fits.
        while state.total.saturating_add(size) > self.cap {
            let victim = state
                .slots
                .iter()
                .filter(|(_, s)| Arc::strong_count(&s.pin) == 1)
                .min_by_key(|(_, s)| s.last_used)
                .map(|(k, _)| *k);
            let Some(victim) = victim else {
                return Err(Corruption::new(
                    "extraction cache",
                    Location::Unspecified,
                    CorruptKind::LimitExceeded {
                        what: "extraction cache bytes (every file in it is open)",
                        limit: self.cap,
                    },
                )
                .into());
            };
            if let Some(slot) = state.slots.remove(&victim) {
                state.total = state.total.saturating_sub(slot.size);
                let _ = fs::remove_file(&slot.path);
            }
        }
        let final_path = self.dir.join(Self::file_name(key.0, key.1));
        // A stale file with this name (not tracked) would block the rename on Windows.
        let _ = fs::remove_file(&final_path);
        fs::rename(temp, &final_path).map_err(|e| {
            Error::io(
                IoContext::Path {
                    op: "renaming",
                    path: final_path.clone(),
                },
                e,
            )
        })?;
        let mut slot = Slot {
            path: final_path,
            size,
            last_used: tick,
            pin: Arc::new(()),
        };
        let source = Self::open_slot(&mut slot, tick).ok_or_else(|| {
            Error::io(
                IoContext::Path {
                    op: "opening",
                    path: slot.path.clone(),
                },
                io::Error::from(io::ErrorKind::NotFound),
            )
        })?;
        state.total = state.total.saturating_add(size);
        state.slots.insert(key, slot);
        Ok(source)
    }
}

impl std::fmt::Debug for ExtractionCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtractionCache")
            .field("dir", &self.dir)
            .field("cap", &self.cap)
            .finish_non_exhaustive()
    }
}

/// Writer that fails once more than `cap` bytes have been written.
struct CapWriter {
    inner: BufWriter<File>,
    written: u64,
    cap: u64,
}

impl Write for CapWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let add = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if self.written.saturating_add(add) > self.cap {
            return Err(io::Error::other(Trip::TooLarge { limit: self.cap }));
        }
        let n = self.inner.write(buf)?;
        self.written = self
            .written
            .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// An open extracted file. Holding it keeps the file from being evicted.
struct CachedFile {
    source: FileSource,
    _pin: Arc<()>,
}

impl BlockSource for CachedFile {
    fn len(&self) -> u64 {
        self.source.len()
    }

    fn sector_size(&self) -> u32 {
        self.source.sector_size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.source.read_at(offset, buf)
    }

    fn read_bulk(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.source.read_bulk(offset, buf)
    }
}
