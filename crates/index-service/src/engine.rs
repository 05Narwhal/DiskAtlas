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

//! The indexing loop: one worker thread per local fixed drive that
//! enumerates the volume, then polls the change journal and applies it.
#![allow(unsafe_code)]

use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use disk_atlas_lib::usn::wire::WireRecord;

/// `FILE_ATTRIBUTE_HIDDEN`.
const ATTR_HIDDEN: u32 = 0x2;
use disk_atlas_lib::usn::{UsnError, UsnTree, Volume};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

use crate::state::{Service, VolumeState};

/// How often the journal is read.
const POLL: Duration = Duration::from_secs(2);
/// How long a volume that failed unexpectedly waits before it is tried again.
const RETRY: Duration = Duration::from_secs(30);
/// `DRIVE_FIXED` from `GetDriveTypeW`.
const DRIVE_FIXED: u32 = 3;

/// One line in the log file when the service opened one, else on stderr (the console form
/// shows it).
#[allow(clippy::print_stderr)]
pub fn log(msg: &str) {
    if !crate::logfile::write_line(msg) {
        eprintln!("disk-atlas-index: {msg}");
    }
}

/// The drive letters of local fixed disks.
pub fn fixed_drives() -> Vec<char> {
    // SAFETY: no arguments; returns a bitmask of the logical drives.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for (bit, letter) in ('A'..='Z').enumerate() {
        if mask & (1u32 << bit) == 0 {
            continue;
        }
        let root: Vec<u16> = std::ffi::OsStr::new(&format!("{letter}:\\"))
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `root` is NUL-terminated and outlives the call.
        if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED {
            drives.push(letter);
        }
    }
    drives
}

/// The running workers.
pub struct Engine {
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl Engine {
    /// Starts a worker for every local fixed drive.
    pub fn start(service: &Arc<Service>, stop: &Arc<AtomicBool>) -> Self {
        let mut workers = Vec::new();
        for drive in fixed_drives() {
            let service = Arc::clone(service);
            let stop = Arc::clone(stop);
            let spawned = std::thread::Builder::new()
                .name(format!("index-{drive}"))
                .spawn(move || worker(drive, &service, &stop));
            match spawned {
                Ok(h) => workers.push(h),
                Err(e) => log(&format!("{drive}: could not start a worker: {e}")),
            }
        }
        Self {
            stop: Arc::clone(stop),
            workers,
        }
    }

    /// Asks the workers to stop and waits for them, at most `bound` in all.
    pub fn stop_and_join(self, bound: Duration) {
        self.stop.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + bound;
        for h in self.workers {
            while !h.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

enum Next {
    /// The volume cannot be indexed; leave it.
    Skip,
    /// Enumerate again now.
    Resync,
    /// Try again after a wait.
    Retry,
    /// Stop requested.
    Done,
}

fn worker(drive: char, service: &Service, stop: &AtomicBool) {
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match run_volume(drive, service, stop) {
            Next::Skip | Next::Done => break,
            Next::Resync => {}
            Next::Retry => {
                service.remove(drive);
                if !sleep_unless_stopped(RETRY, stop) {
                    break;
                }
            }
        }
    }
    service.remove(drive);
}

/// Sleeps `total` in short steps; false when `stop` was set meanwhile.
fn sleep_unless_stopped(total: Duration, stop: &AtomicBool) -> bool {
    let deadline = Instant::now() + total;
    while Instant::now() < deadline {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !stop.load(Ordering::SeqCst)
}

fn classify(drive: char, what: &str, e: &UsnError) -> Next {
    match e {
        UsnError::Cancelled => Next::Done,
        UsnError::JournalChanged | UsnError::Purged => Next::Resync,
        UsnError::NotNtfs | UsnError::NoJournal | UsnError::BadDrive | UsnError::AccessDenied => {
            log(&format!("{drive}: skipped ({what}: {e})"));
            Next::Skip
        }
        _ => {
            log(&format!("{drive}: {what} failed, retrying later: {e}"));
            Next::Retry
        }
    }
}

fn run_volume(drive: char, service: &Service, stop: &AtomicBool) -> Next {
    let vol = match Volume::open(drive) {
        Ok(v) => v,
        Err(e) => return classify(drive, "open", &e),
    };
    // The position is read before the walk: changes made during it are then
    // replayed by the first poll (applying a record twice is harmless).
    let info = match vol.query() {
        Ok(i) => i,
        Err(e) => return classify(drive, "query", &e),
    };
    let mut tree = UsnTree::new();
    if let Err(e) = vol.enumerate(stop, &mut tree) {
        return classify(drive, "enumerate", &e);
    }
    log(&format!("{drive}: indexed {} entries", tree.len()));
    service.set(
        drive,
        VolumeState::new(vol.root_frn(), info.journal_id, info.next_usn, tree),
    );
    loop {
        if !sleep_unless_stopped(POLL, stop) {
            return Next::Done;
        }
        let Some(state) = service.get(drive) else {
            return Next::Resync;
        };
        let mut st = state.write().unwrap_or_else(PoisonError::into_inner);
        let (from, journal_id) = (st.next_usn, st.journal_id);
        let mut batch: Vec<WireRecord> = Vec::new();
        let VolumeState { tree, .. } = &mut *st;
        let read = vol.read_changes(journal_id, from, stop, &mut |rec| {
            tree.apply(rec)?;
            if !rec.is_rename_old() {
                batch.push(WireRecord {
                    frn: rec.frn,
                    parent: rec.parent,
                    name: rec.name(),
                    dir: rec.is_dir(),
                    deleted: rec.is_delete(),
                    hidden: rec.attributes & ATTR_HIDDEN != 0,
                });
            }
            Ok(())
        });
        match read {
            Ok(to) => st.push_batch(to, batch),
            // The tree may be half updated: it is rebuilt from scratch.
            Err(e) => {
                drop(st);
                return classify(drive, "read journal", &e);
            }
        }
    }
}
