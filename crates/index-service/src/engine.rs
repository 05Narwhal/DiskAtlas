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
//! enumerates the volume, reads every folder's security descriptor, then polls
//! the change journal and applies it.
#![allow(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use disk_atlas_lib::io::device;
use disk_atlas_lib::usn::record::{REASON_CLOSE, REASON_SECURITY_CHANGE};
use disk_atlas_lib::usn::wire::WireRecord;
use disk_atlas_lib::usn::{UsnError, UsnTree, Volume};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

use crate::access::{DirAcls, is_metafile};
use crate::state::{Change, Service, VolumeState, note_permissions};
use crate::winacl::Descriptors;

/// `FILE_ATTRIBUTE_HIDDEN`.
const ATTR_HIDDEN: u32 = 0x2;
/// Most threads one volume reads descriptors on.
const READERS: usize = 4;
/// The low 48 bits of a file reference: the MFT record number.
const RECORD_MASK: u128 = (1 << 48) - 1;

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

/// Whether the service indexes `drive`: the system drive always, another one only when its disk
/// is not `detachable`, since an open volume would keep the disk from being ejected.
fn indexes(drive: char, system: Option<char>, detachable: impl FnOnce() -> bool) -> bool {
    Some(drive) == system || !detachable()
}

/// The running workers.
pub struct Engine {
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl Engine {
    /// Starts a worker for every local fixed drive that stays: a disk the user can eject or
    /// unplug (a USB SSD also reports as fixed) is left to the app, whose own watcher lets go of
    /// it for the eject.
    pub fn start(service: &Arc<Service>, stop: &Arc<AtomicBool>) -> Self {
        let mut workers = Vec::new();
        // "C:"; the system drive cannot leave, however it is attached.
        let system = std::env::var("SystemDrive")
            .ok()
            .and_then(|drive| drive.chars().next())
            .map(|letter| letter.to_ascii_uppercase());
        for drive in fixed_drives() {
            let root = format!("{drive}:\\");
            if !indexes(drive, system, || {
                device::on_detachable_disk(Path::new(&root))
            }) {
                log(&format!(
                    "{drive}: skipped (the disk can be ejected or unplugged)"
                ));
                continue;
            }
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

/// Runs `read` over parts of `items` on up to [`READERS`] threads. Each part
/// opens its own handles: calls on one handle wait for each other.
fn in_parts<T: Sync, R: Send>(
    items: &[T],
    read: impl Fn(&[T]) -> io::Result<R> + Sync,
) -> io::Result<Vec<R>> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(READERS));
    let share = items.len().div_ceil(threads).max(1);
    let read = &read;
    std::thread::scope(|scope| {
        let workers: Vec<_> = items
            .chunks(share)
            .map(|part| scope.spawn(move || read(part)))
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| io::Error::other("a descriptor reader panicked"))?
            })
            .collect()
    })
}

fn open_volume(drive: char) -> io::Result<Volume> {
    Volume::open(drive).map_err(io::Error::other)
}

/// The descriptor of each of `folders`, and how many security ids they have. A
/// folder whose descriptor cannot be read is left out, and so stays hidden.
///
/// A volume has millions of folders and a few thousand descriptors, so the
/// security ids are read first (one MFT record each), then one folder of each
/// id is opened.
fn load_acls(
    drive: char,
    mut folders: Vec<u128>,
    stop: &AtomicBool,
) -> io::Result<(DirAcls, usize)> {
    let stopped = || stop.load(Ordering::Relaxed);
    // MFT order.
    folders.sort_unstable_by_key(|f| f & RECORD_MASK);
    let ids = in_parts(&folders, |part| {
        let vol = open_volume(drive)?;
        Ok(part
            .iter()
            .map(|&f| (!stopped()).then(|| vol.folder_security_id(f)).flatten())
            .collect::<Vec<_>>())
    })?;
    let mut groups: HashMap<u32, Vec<u128>> = HashMap::new();
    let mut alone = Vec::new();
    for (&folder, id) in folders.iter().zip(ids.into_iter().flatten()) {
        match id {
            Some(id) => groups.entry(id).or_default().push(folder),
            None => alone.push(folder),
        }
    }
    let groups: Vec<(u32, Vec<u128>)> = groups.into_iter().collect();
    let shared = in_parts(&groups, |part| {
        let vol = open_volume(drive)?;
        let reader = Descriptors::open(drive)?;
        Ok(part
            .iter()
            .map(|(id, members)| {
                members
                    .iter()
                    .take_while(|_| !stopped())
                    .find_map(|&folder| {
                        let descriptor = reader.read(folder)?;
                        // The permissions may have changed since the ids were
                        // read. What was read is the id's only if the folder
                        // still has it.
                        (vol.folder_security_id(folder) == Some(*id)).then_some(descriptor)
                    })
            })
            .collect::<Vec<_>>())
    })?;
    let own = in_parts(&alone, |part| {
        let reader = Descriptors::open(drive)?;
        let mut acls = DirAcls::default();
        for &folder in part.iter().take_while(|_| !stopped()) {
            acls.set(folder, reader.read(folder).as_deref());
        }
        Ok(acls)
    })?;
    let mut acls = DirAcls::default();
    for ((_, members), descriptor) in groups.iter().zip(shared.into_iter().flatten()) {
        if let Some(descriptor) = descriptor {
            acls.set_all(members, &descriptor);
        }
    }
    for part in &own {
        acls.merge(part);
    }
    Ok((acls, groups.len()))
}

/// The folders with a permission change that the journal has not seen closed.
/// NTFS names a reason once until the last close, so a further change to such
/// a folder writes nothing: when the first one was made before the volume was
/// read, only this says the folder must be watched.
fn open_permission_changes(vol: &Volume, stop: &AtomicBool) -> Result<HashSet<u128>, UsnError> {
    let info = vol.query()?;
    let mut open = HashSet::new();
    vol.read_changes(info.journal_id, info.first_usn, stop, &mut |rec| {
        note_permissions(
            &mut open,
            rec.frn,
            rec.is_dir(),
            rec.is_delete(),
            rec.reason & REASON_SECURITY_CHANGE != 0,
            rec.reason & REASON_CLOSE != 0,
        );
        Ok(())
    })?;
    Ok(open)
}

/// Applies what the journal holds past the state's position. The descriptors
/// are read before the lock is taken for writing, so no client is told about a
/// folder's contents before its permissions are known. Only the caller's thread
/// changes the state, so nothing moves in between. After an error the state
/// must be thrown away.
fn catch_up(
    vol: &Volume,
    reader: &Descriptors,
    state: &RwLock<VolumeState>,
    stop: &AtomicBool,
) -> Result<(), UsnError> {
    let (from, journal_id) = {
        let st = state.read().unwrap_or_else(PoisonError::into_inner);
        (st.next_usn, st.journal_id)
    };
    let mut changes = Vec::new();
    let to = vol.read_changes(journal_id, from, stop, &mut |rec| {
        if !rec.is_rename_old() {
            changes.push(Change {
                record: WireRecord {
                    frn: rec.frn,
                    parent: rec.parent,
                    name: rec.name(),
                    dir: rec.is_dir(),
                    deleted: rec.is_delete(),
                    hidden: rec.attributes & ATTR_HIDDEN != 0,
                },
                security: rec.reason & REASON_SECURITY_CHANGE != 0,
                closed: rec.reason & REASON_CLOSE != 0,
            });
        }
        Ok(())
    })?;
    let stale = state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .stale_folders(&changes);
    let fresh: HashMap<u128, Option<Vec<u8>>> = stale
        .into_iter()
        .map(|folder| (folder, reader.read(folder)))
        .collect();
    state
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .apply(to, changes, &fresh)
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
    let started = Instant::now();
    let mut tree = UsnTree::new();
    if let Err(e) = vol.enumerate(stop, &mut tree) {
        return classify(drive, "enumerate", &e);
    }
    let listed = started.elapsed();
    let root = vol.root_frn();
    let mut folders: Vec<u128> = tree.folders().filter(|&f| !is_metafile(f)).collect();
    folders.push(root);
    let count = folders.len();
    let loaded = load_acls(drive, folders, stop)
        .and_then(|(acls, ids)| Ok((acls, ids, Descriptors::open(drive)?)));
    let (acls, ids, reader) = match loaded {
        Ok(loaded) => loaded,
        Err(e) => {
            log(&format!(
                "{drive}: reading folder permissions failed, retrying later: {e}"
            ));
            return Next::Retry;
        }
    };
    if stop.load(Ordering::SeqCst) {
        return Next::Done;
    }
    let open = match open_permission_changes(&vol, stop) {
        Ok(open) => open,
        Err(e) => return classify(drive, "read journal", &e),
    };
    log(&format!(
        "{drive}: indexed {} entries in {listed:.1?}, {} of {count} folder permissions \
         ({ids} security ids, {} still open) in {:.1?}",
        tree.len(),
        acls.len(),
        open.len(),
        started.elapsed().saturating_sub(listed)
    ));
    let mut state = VolumeState::new(root, info.journal_id, info.next_usn, tree, acls);
    state.watch(open);
    let state = RwLock::new(state);
    // What changed while the volume was read is applied before anyone is
    // served: a folder closed meanwhile is not served as it was.
    if let Err(e) = catch_up(&vol, &reader, &state, stop) {
        return classify(drive, "read journal", &e);
    }
    service.set(
        drive,
        state.into_inner().unwrap_or_else(PoisonError::into_inner),
    );
    loop {
        if !sleep_unless_stopped(POLL, stop) {
            return Next::Done;
        }
        let Some(state) = service.get(drive) else {
            return Next::Resync;
        };
        // On an error the tree may be half updated: it is rebuilt from scratch.
        if let Err(e) = catch_up(&vol, &reader, &state, stop) {
            return classify(drive, "read journal", &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_can_leave_is_not_indexed_unless_it_holds_the_system() {
        let system = Some('C');
        assert!(indexes('C', system, || true));
        assert!(!indexes('E', system, || true));
        assert!(indexes('D', system, || false));
        assert!(!indexes('C', None, || true));
    }
}
