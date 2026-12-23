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

//! Virtual files: disk rows offered to Explorer and other programs as a file group descriptor
//! plus one `IStream` per file, so the target pulls the bytes straight from the engine and no
//! stage folder is made (Y1 T1, spec §3).
//!
//! [`VirtualSource`] is the selection (a filesystem and its rows). On Windows [`ole::Virtuals`]
//! flattens it on a background thread when the clipboard is set, builds the
//! `FILEGROUPDESCRIPTORW`, and opens a stream for each file the target asks for. A selection a
//! descriptor cannot carry (a path over 259 units, too many entries, a folder that would not
//! list) is offered as nothing: the target then takes the CF_HDROP, which renders the stage.
//!
//! The pure parts, the descriptor bytes and the time conversion, are here for every platform
//! and tested without COM. Elsewhere there are no virtual files.

#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::Arc;

use disk_atlas_lib::extract::flatten::{Entry, EntryKind, Flattened};
use disk_atlas_lib::extract::{CopyOptions, Item};
use disk_atlas_lib::fs::{FileSystem, Timestamp};

/// The rows to offer: what a [`crate::state::transfers::Selection`] holds, without the rest.
#[derive(Clone)]
pub struct VirtualSource {
    pub fs: Arc<dyn FileSystem>,
    pub items: Vec<Item>,
    /// What the copy leaves out or adds: the same options a copy job of the queue runs with
    /// (housekeeping files, resource-fork sidecars). Its naming rules are overridden: Explorer
    /// takes Windows names.
    pub options: CopyOptions,
}

/// `dwFlags` of a descriptor: attributes, size, write time and the shell's progress dialog.
pub const FD_FLAGS: u32 = 0x0004 | 0x0020 | 0x0040 | 0x4000;
/// Size of one `FILEDESCRIPTORW`.
pub const DESCRIPTOR_LEN: usize = 592;
/// Units of the name field, with the end mark.
const NAME_UNITS: usize = 260;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
/// 100 ns ticks from 1601-01-01 to the Unix epoch.
const UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;

/// `time` as a `FILETIME` value (100 ns ticks since 1601), clamped to what it can hold.
pub fn file_time(time: Timestamp) -> u64 {
    let ticks = i128::from(time.unix_seconds()) * 10_000_000
        + i128::from(time.subsec_nanos() / 100)
        + UNIX_EPOCH_TICKS;
    u64::try_from(ticks.max(0)).unwrap_or(u64::MAX)
}

/// A `FILEGROUPDESCRIPTORW`: the count, then one 592-byte descriptor per entry.
pub fn group_descriptor(entries: &[Entry]) -> Vec<u8> {
    let count = u32::try_from(entries.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(4 + entries.len() * DESCRIPTOR_LEN);
    out.extend_from_slice(&count.to_le_bytes());
    for entry in entries {
        let start = out.len();
        out.extend_from_slice(&FD_FLAGS.to_le_bytes());
        out.extend_from_slice(&[0; 16 + 8 + 8]); // clsid, sizel, pointl
        let attributes = match entry.kind {
            EntryKind::File => FILE_ATTRIBUTE_NORMAL,
            EntryKind::Folder => FILE_ATTRIBUTE_DIRECTORY,
        };
        out.extend_from_slice(&attributes.to_le_bytes());
        out.extend_from_slice(&[0; 8]); // creation time (not flagged)
        out.extend_from_slice(&[0; 8]); // access time (not flagged)
        let written = entry.modified.map_or(0, file_time);
        out.extend_from_slice(&written.to_le_bytes());
        let size = if entry.kind == EntryKind::File {
            entry.size
        } else {
            0
        };
        out.extend_from_slice(&((size >> 32) as u32).to_le_bytes());
        out.extend_from_slice(&((size & 0xFFFF_FFFF) as u32).to_le_bytes());
        // The name: at most 259 units and the end mark; the flattener already holds to that.
        let mut units = 0;
        for unit in entry.path.encode_utf16().take(NAME_UNITS - 1) {
            out.extend_from_slice(&unit.to_le_bytes());
            units += 1;
        }
        out.resize(out.len() + (NAME_UNITS - units) * 2, 0);
        debug_assert_eq!(out.len() - start, DESCRIPTOR_LEN);
    }
    out
}

/// What the group descriptor needs of a flattened selection: `Some` only when it holds
/// everything selected.
pub fn usable(flat: &Flattened) -> bool {
    !flat.cancelled && flat.unfit == 0 && !flat.entries.is_empty()
}

#[cfg(windows)]
pub use ole::Virtuals;

#[cfg(windows)]
pub(crate) mod ole {
    // COM FFI: the stream's raw buffers. Every block carries its SAFETY note.
    #![allow(unsafe_code)]

    use std::cell::Cell;
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use disk_atlas_lib::extract::flatten::{self, EntryKind, Flattened};
    use disk_atlas_lib::extract::{CopyOptions, HostRules};
    use disk_atlas_lib::fs::Stream;
    use disk_atlas_lib::io::block::BlockSource;
    use windows::Win32::Foundation::{
        E_FAIL, E_NOTIMPL, E_POINTER, FILETIME, STG_E_ACCESSDENIED, STG_E_INVALIDFUNCTION,
        STG_E_READFAULT, STG_E_WRITEFAULT,
    };
    use windows::Win32::System::Com::{
        ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
        STGMEDIUM, STGMEDIUM_0, STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END,
        STREAM_SEEK_SET, TYMED_ISTREAM,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::core::{HRESULT, Ref, Result, implement};

    use super::{VirtualSource, group_descriptor, usable};
    use crate::state::hfs_writer::ReadHold;

    /// Most bytes one `Read` returns: a target that asks for more gets a short read, which the
    /// interface allows.
    const MAX_READ: u64 = 4 << 20;

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The flattened selection and its descriptor.
    pub struct Plan {
        pub flat: Flattened,
        pub descriptor: Vec<u8>,
        /// Files (not folders) in `flat`.
        files: u64,
    }

    /// What [`Virtuals::poll`] found.
    pub enum Poll {
        Working,
        /// `None`: the selection cannot be offered as virtual files.
        Done(Option<Arc<Plan>>),
    }

    enum State {
        Working,
        /// `None`: the selection cannot be offered as virtual files.
        Done(Option<Arc<Plan>>),
    }

    /// What the streams served, for the log lines.
    #[derive(Default)]
    struct Served {
        files: AtomicU64,
        bytes: AtomicU64,
        /// Nanoseconds spent inside `Read`, on whichever thread served it (a drag's are the UI
        /// thread's: rule 4 wants this number).
        reading: AtomicU64,
        started: Mutex<Option<Instant>>,
    }

    struct Shared {
        source: VirtualSource,
        /// Most bytes one `Read` returns.
        max_read: u64,
        cancel: AtomicBool,
        state: Mutex<State>,
        ready: Condvar,
        served: Served,
    }

    /// The virtual files of one clipboard set. Its background flattening stops when this drops.
    pub struct Virtuals {
        shared: Arc<Shared>,
    }

    impl Drop for Virtuals {
        fn drop(&mut self) {
            self.shared.cancel.store(true, Ordering::Relaxed);
        }
    }

    impl Virtuals {
        /// Starts describing `source` in the background.
        pub fn new(source: VirtualSource) -> Self {
            Self::with_read_cap(source, MAX_READ)
        }

        /// Like [`Virtuals::new`], with a lower bound on what one `Read` returns: a drag's
        /// streams are served on the UI thread, which must not sit in one long read.
        pub fn with_read_cap(source: VirtualSource, max_read: u64) -> Self {
            let shared = Arc::new(Shared {
                source,
                max_read: max_read.clamp(1, MAX_READ),
                cancel: AtomicBool::new(false),
                state: Mutex::new(State::Working),
                ready: Condvar::new(),
                served: Served::default(),
            });
            let work = Arc::clone(&shared);
            let spawned = std::thread::Builder::new()
                .name("virtual-files".into())
                .spawn(move || describe(&work));
            if spawned.is_err() {
                *lock(&shared.state) = State::Done(None);
            }
            Self { shared }
        }

        /// Whether the selection can still be offered: false once the flattening has found it
        /// cannot. Never waits.
        pub fn offered(&self) -> bool {
            !matches!(*lock(&self.shared.state), State::Done(None))
        }

        /// The state of the flattening, waiting at most `wait` for it to end.
        pub fn poll(&self, wait: Duration) -> Poll {
            let mut state = lock(&self.shared.state);
            if matches!(*state, State::Working) {
                state = self
                    .shared
                    .ready
                    .wait_timeout(state, wait)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            match &*state {
                State::Working => Poll::Working,
                State::Done(plan) => Poll::Done(plan.clone()),
            }
        }

        /// Waits up to `wait` for the flattening and returns its plan: `None` when the selection
        /// cannot be offered as virtual files, or the flattening is not done in time (it keeps
        /// running until this drops).
        pub fn verdict(&self, wait: Duration) -> Option<Arc<Plan>> {
            let deadline = Instant::now() + wait;
            loop {
                // A wake-up that is not the flattening's end waits again until the deadline.
                let left = deadline.saturating_duration_since(Instant::now());
                match self.poll(left) {
                    Poll::Done(plan) => return plan,
                    Poll::Working if left.is_zero() => return None,
                    Poll::Working => {}
                }
            }
        }

        /// A stream over the file at descriptor index `index` of `plan`.
        pub fn stream(&self, plan: Arc<Plan>, index: usize) -> Option<IStream> {
            let entry = plan.flat.entries.get(index)?;
            if entry.kind != EntryKind::File {
                return None;
            }
            let source = match self.shared.source.fs.open(entry.node, Stream::Data) {
                Ok(source) => source,
                Err(error) => {
                    tracing::warn!(%error, path = %entry.path, "virtual files: cannot open");
                    return None;
                }
            };
            self.shared
                .served
                .started
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(Instant::now);
            Some(
                ContentStream {
                    // Another program copies from the volume for as long as it holds this.
                    _reading: ReadHold::new(&self.shared.source.fs),
                    len: source.len(),
                    source,
                    position: Cell::new(0),
                    read: Cell::new(0),
                    modified: entry.modified.map_or(0, super::file_time),
                    path: entry.path.clone(),
                    plan,
                    shared: Arc::clone(&self.shared),
                    logged: Cell::new(false),
                }
                .into(),
            )
        }
    }

    /// Flattens the selection and publishes the plan.
    fn describe(shared: &Shared) {
        let started = Instant::now();
        let options = CopyOptions {
            rules: HostRules::Windows,
            ..shared.source.options
        };
        let plan = match flatten::flatten(
            &*shared.source.fs,
            &shared.source.items,
            &options,
            &shared.cancel,
        ) {
            Ok(flat) if usable(&flat) => {
                let files = flat
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == EntryKind::File)
                    .count() as u64;
                tracing::info!(
                    entries = flat.entries.len(),
                    files,
                    bytes = flat.bytes,
                    skipped = flat.skipped,
                    ms = started.elapsed().as_millis() as u64,
                    "virtual files: described"
                );
                let descriptor = group_descriptor(&flat.entries);
                Some(Arc::new(Plan {
                    flat,
                    descriptor,
                    files,
                }))
            }
            Ok(flat) => {
                if !flat.cancelled {
                    tracing::info!(
                        entries = flat.entries.len(),
                        unfit = flat.unfit,
                        "virtual files: not offered, the stage will be used"
                    );
                }
                None
            }
            Err(error) => {
                tracing::info!(%error, "virtual files: not offered, the stage will be used");
                None
            }
        };
        *lock(&shared.state) = State::Done(plan);
        shared.ready.notify_all();
    }

    /// One file's bytes, read from the engine as the target asks.
    #[implement(IStream, Agile = false)]
    struct ContentStream {
        /// Refuses deletes on the volume while this stream may still be read ([`ReadHold`]).
        _reading: ReadHold,
        source: Arc<dyn BlockSource>,
        len: u64,
        position: Cell<u64>,
        /// Bytes handed out, for the log.
        read: Cell<u64>,
        /// `FILETIME` ticks of the modification time, 0 when unknown.
        modified: u64,
        path: String,
        plan: Arc<Plan>,
        shared: Arc<Shared>,
        logged: Cell<bool>,
    }

    impl Drop for ContentStream {
        fn drop(&mut self) {
            let served = &self.shared.served;
            let bytes =
                served.bytes.fetch_add(self.read.get(), Ordering::Relaxed) + self.read.get();
            let files = served.files.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::debug!(path = %self.path, bytes = self.read.get(), "virtual files: stream closed");
            if files == self.plan.files {
                let started = *lock(&served.started);
                tracing::info!(
                    files,
                    bytes,
                    ms = started.map_or(0, |at| at.elapsed().as_millis() as u64),
                    reading_ms = served.reading.load(Ordering::Relaxed) / 1_000_000,
                    "virtual files: all served"
                );
            }
        }
    }

    fn filetime(ticks: u64) -> FILETIME {
        FILETIME {
            dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        }
    }

    impl ISequentialStream_Impl for ContentStream_Impl {
        fn Read(&self, pv: *mut c_void, cb: u32, pcbread: *mut u32) -> HRESULT {
            if !pcbread.is_null() {
                // SAFETY: the caller passes null or a writable u32.
                unsafe { *pcbread = 0 };
            }
            if pv.is_null() && cb > 0 {
                return E_POINTER;
            }
            if !self.logged.replace(true) {
                // SAFETY: plain call with no arguments.
                let thread = unsafe { GetCurrentThreadId() };
                tracing::debug!(thread, path = %self.path, "virtual files: first read");
            }
            let at = self.position.get();
            let want = u64::from(cb)
                .min(self.len.saturating_sub(at))
                .min(self.shared.max_read);
            let began = Instant::now();
            if want > 0 {
                // SAFETY: the caller passes `cb` writable bytes at `pv` (checked non-null
                // above) and `want <= cb`; nothing else touches them during this call.
                let buf = unsafe { std::slice::from_raw_parts_mut(pv.cast::<u8>(), want as usize) };
                if let Err(error) = self.source.read_bulk(at, buf) {
                    tracing::warn!(%error, path = %self.path, at, "virtual files: read failed");
                    return STG_E_READFAULT;
                }
            }
            self.shared
                .served
                .reading
                .fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
            self.position.set(at + want);
            self.read.set(self.read.get() + want);
            if !pcbread.is_null() {
                // SAFETY: as above; `want <= cb` fits u32.
                unsafe { *pcbread = want as u32 };
            }
            HRESULT(0)
        }

        fn Write(&self, _pv: *const c_void, _cb: u32, _written: *mut u32) -> HRESULT {
            STG_E_ACCESSDENIED
        }
    }

    impl IStream_Impl for ContentStream_Impl {
        fn Seek(
            &self,
            dlibmove: i64,
            dworigin: STREAM_SEEK,
            plibnewposition: *mut u64,
        ) -> Result<()> {
            let base = match dworigin {
                STREAM_SEEK_SET => 0,
                STREAM_SEEK_CUR => i128::from(self.position.get()),
                STREAM_SEEK_END => i128::from(self.len),
                _ => return Err(STG_E_INVALIDFUNCTION.into()),
            };
            let target = base + i128::from(dlibmove);
            let target = u64::try_from(target).map_err(|_| STG_E_INVALIDFUNCTION)?;
            self.position.set(target);
            if !plibnewposition.is_null() {
                // SAFETY: the caller passes null or a writable u64.
                unsafe { *plibnewposition = target };
            }
            Ok(())
        }

        fn SetSize(&self, _size: u64) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn CopyTo(
            &self,
            pstm: Ref<'_, IStream>,
            cb: u64,
            pcbread: *mut u64,
            pcbwritten: *mut u64,
        ) -> Result<()> {
            let to = pstm.ok()?;
            let began = Instant::now();
            let mut buf = vec![0u8; 1 << 20];
            let (mut read, mut written) = (0u64, 0u64);
            let mut left = cb;
            let result = loop {
                let at = self.position.get();
                let want = left.min(self.len.saturating_sub(at)).min(buf.len() as u64) as usize;
                if want == 0 {
                    break Ok(());
                }
                if self.source.read_bulk(at, &mut buf[..want]).is_err() {
                    break Err(STG_E_READFAULT.into());
                }
                self.position.set(at + want as u64);
                self.read.set(self.read.get() + want as u64);
                read += want as u64;
                left -= want as u64;
                let mut put = 0u32;
                // SAFETY: `buf` holds `want` initialised bytes and `put` is live for the call.
                let wrote = unsafe { to.Write(buf.as_ptr().cast(), want as u32, Some(&mut put)) };
                written += u64::from(put);
                if wrote.is_err() {
                    break Err(wrote.into());
                }
                if put as usize != want {
                    // A sink that took less than it was given: stop rather than leave a hole.
                    break Err(STG_E_WRITEFAULT.into());
                }
            };
            // The whole call, writes into the target's sink included, is time this thread spent.
            let spent = began.elapsed();
            self.shared
                .served
                .reading
                .fetch_add(spent.as_nanos() as u64, Ordering::Relaxed);
            tracing::info!(
                path = %self.path,
                bytes = read,
                ms = spent.as_millis() as u64,
                ok = result.is_ok(),
                "virtual files: CopyTo"
            );
            for (out, value) in [(pcbread, read), (pcbwritten, written)] {
                if !out.is_null() {
                    // SAFETY: the caller passes null or a writable u64.
                    unsafe { *out = value };
                }
            }
            result
        }

        fn Commit(&self, _flags: &STGC) -> Result<()> {
            Ok(())
        }

        fn Revert(&self) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn LockRegion(&self, _offset: u64, _cb: u64, _kind: &LOCKTYPE) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn UnlockRegion(&self, _offset: u64, _cb: u64, _kind: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn Stat(&self, pstatstg: *mut STATSTG, _flags: &STATFLAG) -> Result<()> {
            if pstatstg.is_null() {
                return Err(E_POINTER.into());
            }
            let stat = STATSTG {
                r#type: STGTY_STREAM.0 as u32,
                cbSize: self.len,
                mtime: filetime(self.modified),
                ..STATSTG::default()
            };
            // SAFETY: non-null, and the caller passes a writable STATSTG. No name is returned
            // (`pwcsName` stays null), which is valid with or without STATFLAG_NONAME.
            unsafe { pstatstg.write(stat) };
            Ok(())
        }

        fn Clone(&self) -> Result<IStream> {
            Err(E_FAIL.into())
        }
    }

    /// A `STGMEDIUM` that hands `stream` to the caller.
    pub fn stream_medium(stream: IStream) -> STGMEDIUM {
        STGMEDIUM {
            tymed: TYMED_ISTREAM.0 as u32,
            u: STGMEDIUM_0 {
                pstm: ManuallyDrop::new(Some(stream)),
            },
            pUnkForRelease: ManuallyDrop::new(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk_atlas_lib::fs::NodeId;

    fn entry(path: &str, kind: EntryKind, size: u64) -> Entry {
        Entry {
            node: NodeId(1),
            path: path.into(),
            kind,
            size,
            modified: Some(Timestamp::from_unix(0, 0)),
        }
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn the_unix_epoch_is_the_filetime_offset() {
        assert_eq!(
            file_time(Timestamp::from_unix(0, 0)),
            116_444_736_000_000_000
        );
        assert_eq!(
            file_time(Timestamp::from_unix(1, 500)),
            116_444_736_000_000_000 + 10_000_000 + 5
        );
        // The earliest time a `Timestamp` holds (1677) is after the FILETIME epoch.
        assert!(file_time(Timestamp::from_unix_nanos(i64::MIN)) > 0);
    }

    #[test]
    fn the_group_descriptor_has_one_fixed_record_per_entry() {
        let entries = [
            entry("d", EntryKind::Folder, 0),
            entry("d\\big.bin", EntryKind::File, (5 << 32) | 7),
        ];
        let bytes = group_descriptor(&entries);
        assert_eq!(bytes.len(), 4 + 2 * DESCRIPTOR_LEN);
        assert_eq!(u32_at(&bytes, 0), 2);
        let first = 4;
        assert_eq!(u32_at(&bytes, first), FD_FLAGS);
        assert_eq!(u32_at(&bytes, first + 36), FILE_ATTRIBUTE_DIRECTORY);
        let second = 4 + DESCRIPTOR_LEN;
        assert_eq!(u32_at(&bytes, second + 36), FILE_ATTRIBUTE_NORMAL);
        assert_eq!(u32_at(&bytes, second + 64), 5, "size high");
        assert_eq!(u32_at(&bytes, second + 68), 7, "size low");
        let name: Vec<u16> = bytes[second + 72..second + 72 + 2 * 9]
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(String::from_utf16(&name).unwrap(), "d\\big.bin");
        assert_eq!(&bytes[second + 72 + 18..second + 72 + 20], &[0, 0]);
    }

    #[test]
    fn a_selection_with_anything_left_out_is_not_offered() {
        let whole = Flattened {
            entries: vec![entry("a", EntryKind::File, 1)],
            ..Flattened::default()
        };
        assert!(usable(&whole));
        assert!(!usable(&Flattened {
            unfit: 1,
            ..whole.clone()
        }));
        assert!(!usable(&Flattened::default()));
        assert!(!usable(&Flattened {
            cancelled: true,
            ..whole
        }));
    }

    /// The housekeeping toggle reaches the virtual files: a `.DS_Store` and an AppleDouble
    /// sidecar inside a copied folder are left out until "Also copy housekeeping files" is on.
    #[cfg(windows)]
    #[test]
    fn the_housekeeping_toggle_decides_what_the_virtual_files_hold() {
        use std::time::Duration;

        use disk_atlas_lib::extract::{CopyOptions, Item};
        use disk_atlas_lib::fs::FileSystem;
        use disk_atlas_lib::fs::native::NativeFs;

        let root = std::env::temp_dir().join(format!("da-vf-options-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("d")).expect("temp folder");
        for name in ["a.txt", ".DS_Store", "._a.txt"] {
            std::fs::write(root.join("d").join(name), b"x").expect("file");
        }
        let fs = Arc::new(NativeFs::new(&root, "t").expect("fs"));
        let node = fs.lookup(fs.root(), "d").expect("lookup").expect("there");
        let paths = |options: CopyOptions| {
            let files = super::ole::Virtuals::new(VirtualSource {
                fs: fs.clone(),
                items: vec![Item {
                    node,
                    name: "d".into(),
                }],
                options,
            });
            let plan = files.verdict(Duration::from_secs(10)).expect("fits");
            let mut paths: Vec<String> = plan.flat.entries.iter().map(|e| e.path.clone()).collect();
            paths.sort();
            paths
        };
        assert_eq!(paths(CopyOptions::default()), ["d", r"d\a.txt"]);
        let all = paths(CopyOptions {
            copy_system_items: true,
            ..CopyOptions::default()
        });
        assert_eq!(all, ["d", r"d\.DS_Store", r"d\._a.txt", r"d\a.txt"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
