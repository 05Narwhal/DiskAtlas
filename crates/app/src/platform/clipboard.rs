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

//! The system clipboard's side of copy and paste (x9 §2.3).
//!
//! On Windows every write happens on one long-lived single-threaded apartment, the "clipboard"
//! thread, which owns the data objects it puts there. Host files go on as the shell's own store
//! and are flushed, so they outlive the app. Rows with no host path go on with their CF_HDROP
//! rendered late: only when another program asks for the files are they copied into a stage
//! folder, and the wait for that copy happens on the clipboard thread, never the UI thread.
//!
//! Elsewhere there is no system clipboard here: the app's own record is all there is.
//!
//! A confined test instance (feature `test-driver`) keeps a clipboard of its own here and never
//! touches the system one, so a script can copy and paste on a computer somebody is using.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::platform::virtual_files::VirtualSource;
use crate::state::drag_stage::Staging;

/// A stamp's `sequence` while its set has not happened yet.
const PENDING: u64 = u64::MAX;
/// A stamp's `sequence` when its set did not happen.
const FAILED: u64 = u64::MAX - 1;

/// What our last set put on the clipboard. Clone is cheap.
#[derive(Clone)]
pub struct Stamp {
    /// Which set of ours this is, counting from 1; 0 for what was read from the clipboard.
    serial: u64,
    /// The clipboard sequence number after the set, or [`PENDING`] or [`FAILED`].
    sequence: Arc<AtomicU64>,
}

impl Stamp {
    fn new(serial: u64, sequence: u64) -> Stamp {
        Stamp {
            serial,
            sequence: Arc::new(AtomicU64::new(sequence)),
        }
    }

    fn recorded(&self) -> u64 {
        self.sequence.load(Ordering::Acquire)
    }

    fn record(&self, sequence: u64) {
        self.sequence.store(sequence, Ordering::Release);
    }
}

/// Called on the clipboard thread when another program asks for the files; returns the copy into a
/// stage folder that will produce them, or `None` when that cannot start (source gone).
pub type Render = Box<dyn FnMut() -> Option<Arc<Staging>> + Send>;

/// The files on the clipboard.
pub struct Files {
    pub paths: Vec<PathBuf>,
    /// They were cut: a paste moves them.
    pub cut: bool,
    pub stamp: Stamp,
}

/// Puts host files on the clipboard. Never blocks the caller.
pub fn set_files(paths: Vec<PathBuf>, cut: bool) -> Stamp {
    #[cfg(feature = "test-driver")]
    if own::on() {
        return own::set(paths, cut);
    }
    os::set_files(paths, cut)
}

/// Puts files that do not exist yet on the clipboard: `text` now, the file list when asked for.
/// With `virtuals`, programs that take virtual files (Explorer) are offered the rows as a file
/// group descriptor and streams read from the engine; the stage `render` makes is the fallback
/// for the ones that refuse. Never blocks the caller.
pub fn set_late(text: String, render: Render, virtuals: Option<VirtualSource>) -> Stamp {
    #[cfg(feature = "test-driver")]
    if own::on() {
        // No other program is offered anything: the app's record holds the rows.
        return own::set(Vec::new(), false);
    }
    os::set_late(text, render, virtuals)
}

/// Whether the clipboard still holds what `stamp` names. Cheap, safe on the UI thread, and moves
/// no clipboard data.
pub fn is_current(stamp: &Stamp) -> bool {
    #[cfg(feature = "test-driver")]
    if own::on() {
        return own::is_current(stamp);
    }
    os::is_current(stamp)
}

/// Whether the clipboard holds a file list.
pub fn has_files() -> bool {
    #[cfg(feature = "test-driver")]
    if own::on() {
        return own::has_files();
    }
    os::has_files()
}

/// The files on the clipboard. Blocking: run it on a background thread. Not for our own late set
/// (ask [`is_current`] first): reading that one stages its files.
pub fn read_files() -> Option<Files> {
    #[cfg(feature = "test-driver")]
    if own::on() {
        return own::read_files();
    }
    os::read_files()
}

/// Empties the clipboard if it still holds what `stamp` names. Never blocks.
pub fn clear(stamp: &Stamp) {
    #[cfg(feature = "test-driver")]
    if own::on() {
        return own::clear(stamp);
    }
    os::clear(stamp);
}

/// For app quit: a late object cannot answer once we are gone, so it is taken off the clipboard.
/// Waits for that, but not long.
pub fn shutdown() {
    #[cfg(feature = "test-driver")]
    if own::on() {
        return;
    }
    os::shutdown();
}

/// The clipboard of a confined test instance: one list of files, in this process.
#[cfg(feature = "test-driver")]
mod own {
    use std::sync::{Mutex, PoisonError};

    use super::{Files, PathBuf, Stamp};

    struct Store {
        serial: u64,
        paths: Vec<PathBuf>,
        cut: bool,
    }

    static STORE: Mutex<Store> = Mutex::new(Store {
        serial: 0,
        paths: Vec::new(),
        cut: false,
    });

    pub(super) fn on() -> bool {
        crate::platform::test_pipe::private_clipboard()
    }

    fn store() -> std::sync::MutexGuard<'static, Store> {
        STORE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn set(paths: Vec<PathBuf>, cut: bool) -> Stamp {
        let mut store = store();
        store.serial += 1;
        store.paths = paths;
        store.cut = cut;
        Stamp::new(store.serial, store.serial)
    }

    pub(super) fn is_current(stamp: &Stamp) -> bool {
        store().serial == stamp.serial
    }

    pub(super) fn has_files() -> bool {
        !store().paths.is_empty()
    }

    pub(super) fn read_files() -> Option<Files> {
        let store = store();
        (!store.paths.is_empty()).then(|| Files {
            paths: store.paths.clone(),
            cut: store.cut,
            stamp: Stamp::new(store.serial, store.serial),
        })
    }

    pub(super) fn clear(stamp: &Stamp) {
        let mut store = store();
        if store.serial == stamp.serial {
            store.serial += 1;
            store.paths.clear();
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::{Files, PENDING, PathBuf, Render, Stamp};

    pub fn set_files(_paths: Vec<PathBuf>, _cut: bool) -> Stamp {
        Stamp::new(0, PENDING)
    }

    pub fn set_late(
        _text: String,
        _render: Render,
        _virtuals: Option<super::VirtualSource>,
    ) -> Stamp {
        Stamp::new(0, PENDING)
    }

    pub fn is_current(stamp: &Stamp) -> bool {
        stamp.recorded() == PENDING
    }

    pub fn has_files() -> bool {
        false
    }

    pub fn read_files() -> Option<Files> {
        None
    }

    pub fn clear(_stamp: &Stamp) {}

    pub fn shutdown() {}
}

#[cfg(windows)]
mod os {
    // Clipboard, OLE and global-memory FFI; every block carries its SAFETY note.
    #![allow(unsafe_code)]

    use std::cell::{Cell, RefCell};
    use std::ffi::OsString;
    use std::mem::ManuallyDrop;
    use std::os::windows::ffi::OsStringExt;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        DV_E_FORMATETC, DV_E_TYMED, E_FAIL, E_INVALIDARG, GlobalFree, HGLOBAL, LPARAM, S_OK, WPARAM,
    };
    use windows::Win32::System::Com::{
        DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
        IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL, TYMED_ISTREAM,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::{
        CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, OleFlushClipboard,
        OleInitialize, OleSetClipboard, OleUninitialize,
    };
    use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows::Win32::UI::Shell::{
        CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, CFSTR_PREFERREDDROPEFFECT, DragQueryFileW,
        HDROP, SHCreateDataObject, SHCreateStdEnumFmtEtc,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, GetWindowThreadProcessId, MSG, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, TranslateMessage, WM_APP,
    };
    use windows::core::{BOOL, HRESULT, IUnknownImpl, PCWSTR, Ref, Result, implement, w};

    use super::{FAILED, Files, PENDING, PathBuf, Render, Staging, Stamp, VirtualSource};
    use crate::platform::drop_data::{dropfiles, moveable_block, pump, set_hdrop};
    use crate::platform::virtual_files::Virtuals;
    use crate::platform::virtual_files::ole::{Plan, Poll, stream_medium};

    /// Wakes the clipboard thread: there is a command in the channel.
    const WAKE: u32 = WM_APP + 1;
    /// Our own format, so a set of ours can be told from anyone else's.
    const MARKER: PCWSTR = w!("DiskAtlas.Clipboard");
    /// Keep clipboard history, the cloud clipboard and monitors from forcing a late render.
    const NOT_FOR_MONITORS: [PCWSTR; 3] = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ];
    /// Tries for a clipboard another program holds open, 20 ms apart.
    const ATTEMPTS: usize = 10;
    /// Most names read from another program's file list.
    const MAX_NAMES: usize = 100_000;
    /// The longest path Windows has, in UTF-16 units; longer names are left out.
    const MAX_NAME: usize = 32_767;
    /// Size of the `DROPFILES` header.
    const DROPFILES_LEN: usize = 20;
    /// Most requests for the files that wait one inside another.
    const MAX_WAITING: u32 = 8;
    /// Longest wait for the flattening of a selection, on a request for its descriptor.
    const VIRTUAL_WAIT: Duration = Duration::from_secs(120);
    /// Longest wait, when the clipboard is set, for the verdict of the flattening: whether the
    /// rows go as virtual files. OLE fixes the list of formats at that moment, so the file list
    /// is left out only when the verdict is yes; a selection too big to be judged in this time
    /// goes the old way (the stage).
    const VERDICT_WAIT: Duration = Duration::from_millis(500);
    /// How long [`shutdown`] waits for the clipboard thread.
    const QUIT_WAIT: Duration = Duration::from_millis(500);

    /// The serial of the latest set asked for.
    static LATEST: AtomicU64 = AtomicU64::new(0);
    static LINK: OnceLock<Link> = OnceLock::new();

    enum Content {
        Files {
            paths: Vec<PathBuf>,
            cut: bool,
        },
        Late {
            text: String,
            render: Render,
            virtuals: Option<VirtualSource>,
        },
    }

    enum Command {
        Set(Content, Stamp),
        Clear(Stamp),
        Shutdown(SyncSender<()>),
    }

    // ---- the callers' side ----------------------------------------------------------------

    struct Link {
        commands: Mutex<Sender<Command>>,
        /// The clipboard thread's id once it has a message queue; 0 before.
        thread: Arc<Mutex<u32>>,
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn start() -> Link {
        let (sender, receiver) = mpsc::channel();
        let thread = Arc::new(Mutex::new(0));
        let published = Arc::clone(&thread);
        // A failed spawn drops the receiver, so every send fails and says so.
        if let Err(error) = std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || run(receiver, &published))
        {
            tracing::warn!(%error, "clipboard: no thread");
        }
        Link {
            commands: Mutex::new(sender),
            thread,
        }
    }

    impl Link {
        /// Sends under the held sender and wakes the thread. A thread with no id yet reads the
        /// channel once it has one, so nothing is lost.
        fn send(&self, commands: &Sender<Command>, command: Command) -> bool {
            if commands.send(command).is_err() {
                return false;
            }
            let thread = *lock(&self.thread);
            if thread != 0 {
                // SAFETY: a plain post with no pointers; a stale id only makes it fail.
                let posted = unsafe { PostThreadMessageW(thread, WAKE, WPARAM(0), LPARAM(0)) };
                if let Err(error) = posted {
                    tracing::debug!(%error, "clipboard: thread not woken");
                }
            }
            true
        }
    }

    fn set(content: Content) -> Stamp {
        let link = LINK.get_or_init(start);
        // The serial is taken under the sender's lock, so serials and the channel agree.
        let commands = lock(&link.commands);
        let stamp = Stamp::new(LATEST.fetch_add(1, Ordering::SeqCst) + 1, PENDING);
        if !link.send(&commands, Command::Set(content, stamp.clone())) {
            stamp.record(FAILED);
        }
        stamp
    }

    pub fn set_files(paths: Vec<PathBuf>, cut: bool) -> Stamp {
        set(Content::Files { paths, cut })
    }

    pub fn set_late(text: String, render: Render, virtuals: Option<VirtualSource>) -> Stamp {
        set(Content::Late {
            text,
            render,
            virtuals,
        })
    }

    pub fn clear(stamp: &Stamp) {
        let link = LINK.get_or_init(start);
        let commands = lock(&link.commands);
        link.send(&commands, Command::Clear(stamp.clone()));
    }

    pub fn shutdown() {
        let Some(link) = LINK.get() else {
            return;
        };
        let (done, wait) = mpsc::sync_channel(1);
        let sent = link.send(&lock(&link.commands), Command::Shutdown(done));
        if sent && wait.recv_timeout(QUIT_WAIT).is_err() {
            tracing::debug!("clipboard: did not answer at quit");
        }
    }

    pub fn is_current(stamp: &Stamp) -> bool {
        stamp.recorded() == PENDING || holds(stamp)
    }

    /// Whether the clipboard holds `stamp`'s content now; a set still pending does not.
    fn holds(stamp: &Stamp) -> bool {
        let recorded = stamp.recorded();
        if recorded == PENDING || recorded == FAILED {
            return false;
        }
        let now = sequence();
        if now != 0 && now == recorded {
            return true;
        }
        // A late render moves the sequence number on while the content stays ours.
        stamp.serial != 0
            && stamp.serial == LATEST.load(Ordering::SeqCst)
            && owner_is_ours()
            && registered(MARKER).is_some_and(|format| available(u32::from(format)))
    }

    fn sequence() -> u64 {
        // SAFETY: plain call with no arguments.
        u64::from(unsafe { GetClipboardSequenceNumber() })
    }

    fn owner_is_ours() -> bool {
        // SAFETY: plain call with no arguments.
        let Ok(owner) = (unsafe { GetClipboardOwner() }) else {
            return false;
        };
        let mut process = 0u32;
        // SAFETY: `process` is a live u32; a handle that has gone only leaves it 0.
        unsafe { GetWindowThreadProcessId(owner, Some(&mut process)) };
        // SAFETY: plain call with no arguments.
        process != 0 && process == unsafe { GetCurrentProcessId() }
    }

    fn available(format: u32) -> bool {
        // SAFETY: plain call with a number; it moves no data.
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    pub fn has_files() -> bool {
        available(u32::from(CF_HDROP.0))
    }

    fn registered(name: PCWSTR) -> Option<u16> {
        // SAFETY: every caller passes a constant, NUL-terminated name.
        let format = unsafe { RegisterClipboardFormatW(name) };
        u16::try_from(format).ok().filter(|format| *format != 0)
    }

    // ---- reading --------------------------------------------------------------------------

    /// The clipboard, open for this thread until dropped.
    struct Open;

    impl Open {
        fn new() -> Result<Open> {
            // SAFETY: no window: opened for this thread, closed by `Drop` on the same thread.
            unsafe { OpenClipboard(None) }.map(|()| Open)
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: balances the successful `OpenClipboard` in `new`.
            if let Err(error) = unsafe { CloseClipboard() } {
                tracing::debug!(%error, "clipboard: not closed");
            }
        }
    }

    pub fn read_files() -> Option<Files> {
        if !has_files() {
            return None;
        }
        let mut open = Open::new();
        for _ in 1..ATTEMPTS {
            if open.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            open = Open::new();
        }
        let open = open.ok()?;
        let paths = file_names(&open)?;
        if paths.is_empty() {
            return None;
        }
        let cut = preferred_effect(&open).is_some_and(|effect| {
            effect & DROPEFFECT_MOVE.0 != 0 && effect & DROPEFFECT_COPY.0 == 0
        });
        // Read last: a delayed render by the owner moves the number on.
        Some(Files {
            paths,
            cut,
            stamp: Stamp::new(0, sequence()),
        })
    }

    /// The block the clipboard holds under `format`. It stays the clipboard's: never freed here,
    /// and good only while `Open` lives.
    fn clipboard_block(_open: &Open, format: u32) -> Option<HGLOBAL> {
        // SAFETY: plain call; the clipboard is open (`_open`).
        let handle = unsafe { GetClipboardData(format) }.ok()?;
        Some(HGLOBAL(handle.0))
    }

    /// Runs `read` over the bytes of a global block; `None` when `block` is not one.
    ///
    /// # Safety
    /// `block` must be a handle the system or a data object gave out as global memory, alive and
    /// unchanged for the length of the call.
    unsafe fn with_block<R>(block: HGLOBAL, read: impl FnOnce(&[u8]) -> R) -> Option<R> {
        // SAFETY: `block` is live (the caller's contract). The slice covers exactly the size the
        // system reports, only under a successful lock, and `R` cannot borrow from it; the lock is
        // matched by one unlock.
        unsafe {
            let size = GlobalSize(block);
            if size == 0 {
                return None;
            }
            let bytes = GlobalLock(block);
            if bytes.is_null() {
                return None;
            }
            let result = read(std::slice::from_raw_parts(bytes.cast::<u8>(), size));
            let _ = GlobalUnlock(block);
            Some(result)
        }
    }

    fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
        let four = bytes.get(at..)?.first_chunk::<4>()?;
        Some(u32::from_le_bytes(*four))
    }

    /// A `DROPFILES` block another program wrote, once checked.
    enum Hdrop {
        Paths(Vec<PathBuf>),
        /// Old one-byte names that end inside the block: `DragQueryFileW` converts them.
        Ansi,
    }

    /// `None` unless the list starts and ends inside the block. Wide names are read here, in one
    /// pass (`DragQueryFileW` walks the list again for every name), at most `limit` of them;
    /// only absolute paths are kept.
    fn parse_hdrop(block: &[u8], limit: usize) -> Option<Hdrop> {
        let start = usize::try_from(u32_at(block, 0)?).ok()?;
        let wide = u32_at(block, 16)? != 0;
        if start < DROPFILES_LEN {
            return None;
        }
        let list = block.get(start..)?;
        if !wide {
            let ends = list.first() == Some(&0) || list.windows(2).any(|pair| pair == [0, 0]);
            return ends.then_some(Hdrop::Ansi);
        }
        let mut paths = Vec::new();
        let mut name = Vec::new();
        let mut seen = 0;
        for pair in list.as_chunks::<2>().0 {
            let unit = u16::from_le_bytes(*pair);
            if unit != 0 {
                // One past the limit is enough to know the name is too long.
                if name.len() <= MAX_NAME {
                    name.push(unit);
                }
                continue;
            }
            if name.is_empty() {
                return Some(Hdrop::Paths(paths));
            }
            if name.len() <= MAX_NAME {
                let path = PathBuf::from(OsString::from_wide(&name));
                if path.is_absolute() {
                    paths.push(path);
                }
            }
            name.clear();
            seen += 1;
            if seen >= limit {
                return Some(Hdrop::Paths(paths));
            }
        }
        None
    }

    fn file_names(open: &Open) -> Option<Vec<PathBuf>> {
        let block = clipboard_block(open, u32::from(CF_HDROP.0))?;
        // SAFETY: the open clipboard's own block, unchanged while it stays open.
        match unsafe { with_block(block, |bytes| parse_hdrop(bytes, MAX_NAMES)) }.flatten()? {
            Hdrop::Paths(paths) => Some(paths),
            Hdrop::Ansi => Some(ansi_names(open, HDROP(block.0))),
        }
    }

    /// The names of a one-byte list that [`parse_hdrop`] has found to end inside its block.
    fn ansi_names(_open: &Open, drop: HDROP) -> Vec<PathBuf> {
        // SAFETY: `drop` is the open clipboard's CF_HDROP block, checked to be a list that ends
        // inside it; with no buffer the call only counts.
        let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
        let mut paths = Vec::new();
        for index in 0..count.min(MAX_NAMES as u32) {
            // SAFETY: as above; with no buffer the call returns the name's length.
            let length = unsafe { DragQueryFileW(drop, index, None) } as usize;
            if length == 0 || length > MAX_NAME {
                continue;
            }
            let mut name = vec![0u16; length + 1];
            // SAFETY: as above; the call writes at most `name.len()` units.
            let got = unsafe { DragQueryFileW(drop, index, Some(&mut name)) } as usize;
            let path = PathBuf::from(OsString::from_wide(&name[..got.min(length)]));
            if path.is_absolute() {
                paths.push(path);
            }
        }
        paths
    }

    fn preferred_effect(open: &Open) -> Option<u32> {
        let format = registered(CFSTR_PREFERREDDROPEFFECT)?;
        let block = clipboard_block(open, u32::from(format))?;
        // SAFETY: the open clipboard's own block; `u32_at` refuses one under 4 bytes.
        unsafe { with_block(block, |bytes| u32_at(bytes, 0)) }.flatten()
    }

    // ---- the clipboard thread -------------------------------------------------------------

    struct Worker {
        commands: Receiver<Command>,
        /// The late object we put on the clipboard last, if the last set was late.
        late: RefCell<Option<Stamp>>,
        quitting: Cell<bool>,
        /// Whom to tell once the quit has been seen to.
        done: RefCell<Option<SyncSender<()>>>,
    }

    fn run(commands: Receiver<Command>, published: &Mutex<u32>) {
        // SAFETY: first thing on this new thread; balanced by `OleUninitialize` below.
        if let Err(error) = unsafe { OleInitialize(None) } {
            tracing::warn!(%error, "clipboard: OLE not initialised");
            for command in commands {
                if let Command::Set(_, stamp) = command {
                    stamp.record(FAILED);
                }
            }
            return;
        }
        let mut message = MSG::default();
        // SAFETY: `message` is a live MSG. The call makes this thread's queue, so no post made
        // after the id is published can be lost.
        let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
        // SAFETY: plain call with no arguments.
        *lock(published) = unsafe { GetCurrentThreadId() };
        let worker = Rc::new(Worker {
            commands,
            late: RefCell::new(None),
            quitting: Cell::new(false),
            done: RefCell::new(None),
        });
        loop {
            // After every message, not only a wake: a nested loop may have eaten one.
            worker.drain();
            worker.finish_quit();
            // SAFETY: `message` is a live MSG; blocks until there is one.
            if unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0 {
                break;
            }
            // SAFETY: `message` came from `GetMessageW` just now.
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        *lock(published) = 0;
        drop(worker);
        // SAFETY: balances the successful `OleInitialize` above, on the same thread.
        unsafe { OleUninitialize() };
    }

    impl Worker {
        /// Runs the commands waiting. Also called from inside a late render's wait, so nothing
        /// here holds a borrow while another command could run.
        fn drain(self: &Rc<Self>) {
            while let Ok(command) = self.commands.try_recv() {
                match command {
                    Command::Set(content, stamp) => self.put(content, &stamp),
                    Command::Clear(stamp) => empty_if_held(&stamp),
                    Command::Shutdown(done) => {
                        self.quitting.set(true);
                        *self.done.borrow_mut() = Some(done);
                    }
                }
            }
        }

        /// From the outer loop only: any late render has returned by now.
        fn finish_quit(&self) {
            let done = self.done.borrow_mut().take();
            let Some(done) = done else {
                return;
            };
            let late = self.late.borrow_mut().take();
            if let Some(stamp) = late {
                empty_if_held(&stamp);
            }
            let _ = done.send(());
        }

        fn put(self: &Rc<Self>, content: Content, stamp: &Stamp) {
            let late = matches!(content, Content::Late { .. });
            let object = match content {
                Content::Files { paths, cut } => files_object(&paths, cut),
                Content::Late {
                    text,
                    render,
                    virtuals,
                } => late_object(&text, render, Some(Rc::clone(self)), virtuals),
            };
            // A newer set makes this one moot, and must not be written over by it.
            let moot = || stamp.serial != LATEST.load(Ordering::SeqCst);
            let placed = object.and_then(|object| {
                retry(
                    // SAFETY: a live data object, on the thread where OLE is initialised.
                    || unsafe { OleSetClipboard(&object) },
                    moot,
                )
            });
            if let Err(error) = placed {
                tracing::warn!(%error, "clipboard: not set");
                stamp.record(FAILED);
                return;
            }
            if !late
                // SAFETY: plain call on the thread that set the clipboard.
                && let Err(error) = retry(|| unsafe { OleFlushClipboard() }, moot)
            {
                tracing::warn!(%error, "clipboard: the copy will not outlive the app");
            }
            stamp.record(sequence());
            *self.late.borrow_mut() = late.then(|| stamp.clone());
        }
    }

    /// Tries `action` again, with short pumped waits, while another program holds the clipboard
    /// open; gives up early once `moot`.
    fn retry(mut action: impl FnMut() -> Result<()>, moot: impl Fn() -> bool) -> Result<()> {
        let mut result = action();
        for _ in 1..ATTEMPTS {
            if result.is_ok() {
                break;
            }
            for _ in 0..4 {
                if !pump() {
                    return result;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if moot() {
                break;
            }
            result = action();
        }
        result
    }

    fn empty_if_held(stamp: &Stamp) {
        let emptied = retry(
            || {
                let _open = Open::new()?;
                // Asked with the clipboard open, so nobody can change it in between.
                if holds(stamp) {
                    // SAFETY: the clipboard is open on this thread (`_open`).
                    unsafe { EmptyClipboard() }?;
                }
                Ok(())
            },
            || false,
        );
        if let Err(error) = emptied {
            tracing::debug!(%error, "clipboard: not emptied");
        }
    }

    // ---- the data objects -----------------------------------------------------------------

    fn format_etc(format: u16) -> FORMATETC {
        FORMATETC {
            cfFormat: format,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        }
    }

    fn hglobal_medium(block: HGLOBAL) -> STGMEDIUM {
        STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: block },
            // No release object: whoever owns the medium frees the block with `GlobalFree`.
            pUnkForRelease: ManuallyDrop::new(None),
        }
    }

    fn set_block(data: &IDataObject, format: u16, bytes: &[u8]) -> Result<()> {
        let block = moveable_block(bytes)?;
        let etc = format_etc(format);
        let medium = hglobal_medium(block);
        // SAFETY: `etc` and `medium` live for the call; on success `SetData` (release = true)
        // owns the block, on failure it is still ours and is freed here.
        unsafe {
            let set = data.SetData(&etc, &medium, true);
            if set.is_err() {
                let _ = GlobalFree(Some(block));
            }
            set
        }
    }

    fn set_registered(data: &IDataObject, name: PCWSTR, bytes: &[u8]) -> Result<()> {
        let format = registered(name).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        set_block(data, format, bytes)
    }

    /// The shell's empty store with our formats. The order is what readers see: text first, so
    /// GPUI's read takes it and never asks for the file list (which could be a late render).
    ///
    /// `paths` is `None` for an object that must not offer CF_HDROP at all.
    fn store(text: &str, paths: Option<&[PathBuf]>, effect: DROPEFFECT) -> Result<IDataObject> {
        // SAFETY: no folder and no items: the shell makes an empty data object, a store for the
        // formats set on it. COM is initialised on the calling thread.
        let data: IDataObject = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>) }?;
        let wide: Vec<u8> = text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        set_block(&data, CF_UNICODETEXT.0, &wide)?;
        if let Some(paths) = paths {
            set_hdrop(&data, paths)?;
        }
        set_registered(&data, CFSTR_PREFERREDDROPEFFECT, &effect.0.to_le_bytes())?;
        set_registered(&data, MARKER, &1u32.to_le_bytes())?;
        Ok(data)
    }

    fn files_object(paths: &[PathBuf], cut: bool) -> Result<IDataObject> {
        let text = paths
            .iter()
            .map(|path| path.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\r\n");
        let effect = if cut {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_COPY
        };
        store(&text, Some(paths), effect)
    }

    fn late_object(
        text: &str,
        render: Render,
        worker: Option<Rc<Worker>>,
        virtuals: Option<VirtualSource>,
    ) -> Result<IDataObject> {
        // Both formats must register; without them there are no virtual files.
        let formats = registered(CFSTR_FILEDESCRIPTORW).zip(registered(CFSTR_FILECONTENTS));
        tracing::debug!(
            ?formats,
            "clipboard: virtual file format ids (descriptor, contents)"
        );
        let virtuals = virtuals
            .zip(formats)
            .map(|(source, (descriptor, contents))| Virtual {
                files: Virtuals::new(source),
                descriptor,
                contents,
            })
            .filter(|virtuals| fits(&virtuals.files));
        // Explorer asks for CF_HDROP first whenever it is on offer and takes it, so a selection
        // that goes as virtual files must not list it. Otherwise the empty list only makes the
        // store report CF_HDROP; it is never handed out.
        let hdrop = virtuals.is_none();
        let inner = store(text, hdrop.then_some(&[][..]), DROPEFFECT_COPY)?;
        for name in NOT_FOR_MONITORS {
            set_registered(&inner, name, &0u32.to_le_bytes())?;
        }
        Ok(LateFiles {
            inner,
            virtuals,
            hdrop,
            render: RefCell::new(Some(render)),
            staging: RefCell::new(None),
            worker,
            waiting: Cell::new(0),
        }
        .into())
    }

    /// The store, with CF_HDROP rendered when asked for. Not agile: COM must bring every call to
    /// the clipboard thread, which its cells and its `Rc` rely on.
    #[implement(IDataObject, Agile = false)]
    struct LateFiles {
        inner: IDataObject,
        /// The rows as virtual files, when they can be offered that way.
        virtuals: Option<Virtual>,
        /// Whether the file list (the stage) is on offer: only when `virtuals` is `None`.
        hdrop: bool,
        render: RefCell<Option<Render>>,
        /// The copy the last request started or joined.
        staging: RefCell<Option<Arc<Staging>>>,
        /// `None` in tests, which have no clipboard thread.
        worker: Option<Rc<Worker>>,
        waiting: Cell<u32>,
    }

    /// The virtual files of a late object and the ids of their two clipboard formats.
    struct Virtual {
        files: Virtuals,
        descriptor: u16,
        contents: u16,
    }

    impl Virtual {
        /// Whether the selection can still go as virtual files.
        fn offered(&self) -> bool {
            self.files.offered()
        }
    }

    /// Waits up to [`VERDICT_WAIT`] for the flattening and says whether it found the whole
    /// selection fits. No: or still working: the stage serves instead, and the flattening is
    /// stopped when `files` drops.
    fn fits(files: &Virtuals) -> bool {
        let started = Instant::now();
        let deadline = started + VERDICT_WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match files.poll(left) {
                Poll::Done(plan) => {
                    tracing::info!(
                        offered = plan.is_some(),
                        ms = started.elapsed().as_millis() as u64,
                        "clipboard: virtual files verdict"
                    );
                    return plan.is_some();
                }
                Poll::Working if left.is_zero() => {
                    tracing::info!(
                        "clipboard: virtual files not judged in time, the stage will be used"
                    );
                    return false;
                }
                Poll::Working => {}
            }
        }
    }

    /// The formats `inner` lists, in its order.
    fn inner_formats(inner: &IDataObject) -> Vec<FORMATETC> {
        // SAFETY: a live data object; the enumerator and the buffers live for the calls.
        let Ok(list) = (unsafe { inner.EnumFormatEtc(DATADIR_GET.0 as u32) }) else {
            return Vec::new();
        };
        let mut formats = Vec::new();
        while formats.len() < 64 {
            let mut next = [FORMATETC::default()];
            let mut fetched = 0;
            // SAFETY: room for one element, and `fetched` is live.
            let _ = unsafe { list.Next(&mut next, Some(&mut fetched)) };
            if fetched != 1 {
                break;
            }
            formats.push(next[0]);
        }
        formats
    }

    impl LateFiles {
        /// The copy to wait for: the one in hand while it runs or its files are still there,
        /// else a new one from `render`.
        fn staging(&self) -> Option<Arc<Staging>> {
            let held = self.staging.borrow().clone();
            if let Some(held) = held {
                let usable = match held.wait(Duration::ZERO) {
                    None => true,
                    Some(Ok(staged)) => staged
                        .paths
                        .iter()
                        .all(|path| path.symlink_metadata().is_ok()),
                    Some(Err(_)) => false,
                };
                if usable {
                    return Some(held);
                }
            }
            tracing::debug!("clipboard: another program asked for the files");
            // Taken out for the call, so no borrow is held inside it.
            let mut render = self.render.borrow_mut().take()?;
            let fresh = render();
            *self.render.borrow_mut() = Some(render);
            *self.staging.borrow_mut() = fresh.clone();
            fresh
        }

        /// The virtual files' plan, waiting for the flattening to end the way [`Self::paths`]
        /// waits for a copy: in short slices, with messages and commands going on, so this thread
        /// never parks.
        fn virtual_plan(&self, files: &Virtuals) -> Option<Arc<Plan>> {
            let quitting = || self.worker.as_ref().is_some_and(|w| w.quitting.get());
            if quitting() || self.waiting.get() >= MAX_WAITING {
                return None;
            }
            self.waiting.set(self.waiting.get() + 1);
            let deadline = Instant::now() + VIRTUAL_WAIT;
            let plan = loop {
                if let Poll::Done(plan) = files.poll(Duration::from_millis(15)) {
                    break plan;
                }
                if Instant::now() >= deadline || !pump() {
                    break None;
                }
                if let Some(worker) = &self.worker {
                    worker.drain();
                }
                if quitting() {
                    break None;
                }
            };
            self.waiting.set(self.waiting.get() - 1);
            plan
        }

        /// The real paths, waiting for the copy to end while messages and commands keep going.
        fn paths(&self) -> Option<Vec<PathBuf>> {
            let quitting = || self.worker.as_ref().is_some_and(|w| w.quitting.get());
            if quitting() || self.waiting.get() >= MAX_WAITING {
                return None;
            }
            let staging = self.staging()?;
            self.waiting.set(self.waiting.get() + 1);
            let result = loop {
                if let Some(result) = staging.wait(Duration::from_millis(15)) {
                    break Some(result);
                }
                if !pump() {
                    break None;
                }
                if let Some(worker) = &self.worker {
                    worker.drain();
                }
                if quitting() {
                    break None;
                }
            };
            self.waiting.set(self.waiting.get() - 1);
            match result? {
                Ok(staged) => Some(staged.paths),
                Err(error) => {
                    tracing::debug!(%error, "clipboard: stage failed");
                    None
                }
            }
        }
    }

    impl LateFiles_Impl {
        /// Whether a request names one of the virtual formats.
        fn is_virtual(&self, format: *const FORMATETC) -> bool {
            // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
            let etc = unsafe { format.as_ref() };
            match (&self.virtuals, etc) {
                (Some(v), Some(etc)) => etc.cfFormat == v.descriptor || etc.cfFormat == v.contents,
                _ => false,
            }
        }
    }

    /// Whether a request names the file list.
    fn names_hdrop(format: *const FORMATETC) -> bool {
        // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
        unsafe { format.as_ref() }.is_some_and(|format| format.cfFormat == CF_HDROP.0)
    }

    impl LateFiles_Impl {
        fn query_get_data(&self, format: *const FORMATETC) -> HRESULT {
            // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
            if let (Some(virtuals), Some(etc)) = (&self.virtuals, unsafe { format.as_ref() }) {
                let tymed = if etc.cfFormat == virtuals.descriptor {
                    Some(TYMED_HGLOBAL)
                } else if etc.cfFormat == virtuals.contents {
                    Some(TYMED_ISTREAM)
                } else {
                    None
                };
                if let Some(tymed) = tymed {
                    // Yes until the flattening has found the rows cannot go this way; it never
                    // waits for it.
                    return if etc.tymed & tymed.0 as u32 == 0 {
                        DV_E_TYMED
                    } else if virtuals.offered() {
                        S_OK
                    } else {
                        DV_E_FORMATETC
                    };
                }
            }
            // The shell's store says yes to formats it was never given (it can make them from
            // items), so what this object does not offer is refused here.
            // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
            if let Some(etc) = unsafe { format.as_ref() } {
                let unoffered = if self.virtuals.is_some() {
                    etc.cfFormat == CF_HDROP.0 && !self.hdrop
                } else {
                    [CFSTR_FILEDESCRIPTORW, CFSTR_FILECONTENTS]
                        .into_iter()
                        .any(|name| registered(name) == Some(etc.cfFormat))
                };
                if unoffered {
                    return DV_E_FORMATETC;
                }
            }
            // SAFETY: forwards OLE's own argument.
            unsafe { self.inner.QueryGetData(format) }
        }
    }

    impl IDataObject_Impl for LateFiles_Impl {
        fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
            // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
            let Some(etc) = (unsafe { format.as_ref() }) else {
                return Err(E_INVALIDARG.into());
            };
            tracing::debug!(
                cf = etc.cfFormat,
                tymed = etc.tymed,
                lindex = etc.lindex,
                "clipboard: GetData"
            );
            if let Some(virtuals) = &self.virtuals {
                if etc.cfFormat == virtuals.descriptor {
                    if etc.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
                        return Err(DV_E_TYMED.into());
                    }
                    let plan = self
                        .virtual_plan(&virtuals.files)
                        .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
                    return Ok(hglobal_medium(moveable_block(&plan.descriptor)?));
                }
                if etc.cfFormat == virtuals.contents {
                    if etc.tymed & TYMED_ISTREAM.0 as u32 == 0 {
                        return Err(DV_E_TYMED.into());
                    }
                    let index = usize::try_from(etc.lindex)
                        .map_err(|_| windows::core::Error::from(DV_E_FORMATETC))?;
                    let stream = self
                        .virtual_plan(&virtuals.files)
                        .and_then(|plan| virtuals.files.stream(plan, index))
                        .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
                    return Ok(stream_medium(stream));
                }
            }
            if etc.cfFormat != CF_HDROP.0 {
                // SAFETY: forwards OLE's own argument to the wrapped object.
                return unsafe { self.inner.GetData(format) };
            }
            if !self.hdrop {
                // Offered as virtual files only: there is no stage to make.
                return Err(DV_E_FORMATETC.into());
            }
            tracing::info!("clipboard: the file list was asked for, the stage will be made");
            if etc.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
                return Err(DV_E_TYMED.into());
            }
            // The clipboard may be replaced during the wait; this keeps the object until then.
            let _alive: IDataObject = self.to_interface();
            let paths = self
                .paths()
                .ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            Ok(hglobal_medium(moveable_block(&dropfiles(&paths))?))
        }

        fn GetDataHere(&self, format: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
            if names_hdrop(format) || self.is_virtual(format) {
                // The store only holds the empty placeholder.
                return Err(DV_E_FORMATETC.into());
            }
            // SAFETY: forwards OLE's own arguments.
            unsafe { self.inner.GetDataHere(format, medium) }
        }

        fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
            let answer = self.query_get_data(format);
            // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
            if let Some(etc) = unsafe { format.as_ref() } {
                tracing::debug!(
                    cf = etc.cfFormat,
                    tymed = etc.tymed,
                    lindex = etc.lindex,
                    answer = answer.0,
                    "clipboard: QueryGetData"
                );
            }
            answer
        }

        fn GetCanonicalFormatEtc(&self, format: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
            // SAFETY: forwards OLE's own arguments.
            unsafe { self.inner.GetCanonicalFormatEtc(format, out) }
        }

        fn SetData(
            &self,
            format: *const FORMATETC,
            medium: *const STGMEDIUM,
            release: BOOL,
        ) -> Result<()> {
            // SAFETY: forwards OLE's own arguments; ownership of the medium passes on with
            // `release` exactly as the caller gave it.
            unsafe { self.inner.SetData(format, medium, release.as_bool()) }
        }

        fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
            let Some(virtuals) = self
                .virtuals
                .as_ref()
                .filter(|v| v.offered() && direction == DATADIR_GET.0 as u32)
            else {
                // SAFETY: plain forward.
                return unsafe { self.inner.EnumFormatEtc(direction) };
            };
            // The text stays first; the virtual files come before the file list, which is
            // only the fallback.
            let mut formats = inner_formats(&self.inner);
            let at = formats.len().min(1);
            let make = |format: u16, tymed: i32| FORMATETC {
                cfFormat: format,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: tymed as u32,
            };
            tracing::debug!(
                count = formats.len() + 2,
                "clipboard: EnumFormatEtc (virtual files)"
            );
            formats.insert(at, make(virtuals.descriptor, TYMED_HGLOBAL.0));
            formats.insert(at + 1, make(virtuals.contents, TYMED_ISTREAM.0));
            // SAFETY: the slice lives for the call; the shell copies it.
            unsafe { SHCreateStdEnumFmtEtc(&formats) }
        }

        fn DAdvise(
            &self,
            format: *const FORMATETC,
            advf: u32,
            sink: Ref<'_, IAdviseSink>,
        ) -> Result<u32> {
            // SAFETY: forwards OLE's own arguments.
            unsafe { self.inner.DAdvise(format, advf, sink.as_ref()) }
        }

        fn DUnadvise(&self, connection: u32) -> Result<()> {
            // SAFETY: plain forward.
            unsafe { self.inner.DUnadvise(connection) }
        }

        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            // SAFETY: plain forward.
            unsafe { self.inner.EnumDAdvise() }
        }
    }

    // These never touch the system clipboard: they ask the data objects directly.
    #[cfg(test)]
    mod tests {
        use std::sync::atomic::AtomicUsize;

        use windows::Win32::System::Com::DATADIR_GET;
        use windows::Win32::System::Ole::ReleaseStgMedium;

        use super::*;
        use crate::state::drag_stage::Staged;

        struct Ole;

        impl Ole {
            fn new() -> Ole {
                // SAFETY: test-only; balanced by `Drop` on the same thread.
                unsafe { OleInitialize(None) }.expect("OLE");
                Ole
            }
        }

        impl Drop for Ole {
            fn drop(&mut self) {
                // SAFETY: balances `new`.
                unsafe { OleUninitialize() };
            }
        }

        /// The bytes `data` hands out under `format`; `None` when it refuses.
        fn bytes_of(data: &IDataObject, format: u16) -> Option<Vec<u8>> {
            // SAFETY: test-only; a live data object, and the medium is released once.
            unsafe {
                let mut medium = data.GetData(&format_etc(format)).ok()?;
                let bytes = with_block(medium.u.hGlobal, <[u8]>::to_vec);
                ReleaseStgMedium(&mut medium);
                bytes
            }
        }

        fn paths_of(data: &IDataObject) -> Option<Vec<PathBuf>> {
            match parse_hdrop(&bytes_of(data, CF_HDROP.0)?, MAX_NAMES)? {
                Hdrop::Paths(paths) => Some(paths),
                Hdrop::Ansi => None,
            }
        }

        fn formats(data: &IDataObject) -> Vec<u16> {
            // SAFETY: test-only; a live data object.
            let list = unsafe { data.EnumFormatEtc(DATADIR_GET.0 as u32) }.expect("formats");
            let mut formats = Vec::new();
            while formats.len() < 64 {
                let mut next = [FORMATETC::default()];
                let mut fetched = 0;
                // SAFETY: test-only; room for one, and `fetched` is live.
                let _ = unsafe { list.Next(&mut next, Some(&mut fetched)) };
                if fetched != 1 {
                    break;
                }
                formats.push(next[0].cfFormat);
            }
            formats
        }

        #[test]
        fn a_files_data_object_lists_the_paths_with_the_effect_and_text_first() {
            let _ole = Ole::new();
            let paths = vec![PathBuf::from(r"C:\a.txt"), PathBuf::from(r"D:\folder\b")];
            let preferred = registered(CFSTR_PREFERREDDROPEFFECT).expect("format");
            let marker = registered(MARKER).expect("format");
            for (cut, effect) in [(false, DROPEFFECT_COPY), (true, DROPEFFECT_MOVE)] {
                let data = files_object(&paths, cut).expect("data object");
                assert_eq!(paths_of(&data), Some(paths.clone()));
                let stored = bytes_of(&data, preferred).and_then(|bytes| u32_at(&bytes, 0));
                assert_eq!(stored, Some(effect.0));
                assert_eq!(
                    formats(&data).get(..4),
                    Some(&[CF_UNICODETEXT.0, CF_HDROP.0, preferred, marker][..])
                );
            }
        }

        #[test]
        fn virtual_files_describe_and_stream_the_rows_without_rendering_the_stage() {
            use disk_atlas_lib::extract::Item;
            use disk_atlas_lib::fs::FileSystem;
            use disk_atlas_lib::fs::native::NativeFs;
            use windows::Win32::System::Com::IStream;

            let _ole = Ole::new();
            let root = std::env::temp_dir().join(format!("da-virtual-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("d")).expect("temp folder");
            let data_bytes: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
            std::fs::write(root.join("d").join("a.bin"), &data_bytes).expect("file");
            std::fs::write(root.join("b.txt"), b"hello").expect("file");
            let fs = Arc::new(NativeFs::new(&root, "t").expect("fs"));
            let node = |name: &str| fs.lookup(fs.root(), name).expect("lookup").expect("there");
            let items = vec![
                Item {
                    node: node("d"),
                    name: "d".into(),
                },
                Item {
                    node: node("b.txt"),
                    name: "b.txt".into(),
                },
            ];
            let asked = Arc::new(AtomicUsize::new(0));
            let render: Render = {
                let asked = Arc::clone(&asked);
                Box::new(move || {
                    asked.fetch_add(1, Ordering::SeqCst);
                    None
                })
            };
            let source = VirtualSource {
                fs,
                items,
                options: Default::default(),
            };
            let data = late_object("d", render, None, Some(source)).expect("data object");

            let descriptor = registered(CFSTR_FILEDESCRIPTORW).expect("descriptor format");
            let contents = registered(CFSTR_FILECONTENTS).expect("contents format");
            // SAFETY: test-only; a live data object and FORMATETCs that outlive the calls.
            unsafe {
                assert!(data.QueryGetData(&format_etc(descriptor)).is_ok());
                let mut istream = format_etc(contents);
                istream.tymed = TYMED_ISTREAM.0 as u32;
                assert!(data.QueryGetData(&istream).is_ok());
            }
            // The text, then the two virtual formats; the file list is not offered at all,
            // so a target that asks for it first (Explorer does) cannot start a stage.
            let listed = formats(&data);
            let at = |format: u16| listed.iter().position(|f| *f == format).expect("listed");
            assert_eq!(at(CF_UNICODETEXT.0), 0);
            assert!(at(descriptor) == 1 && at(contents) == 2);
            assert!(
                !listed.contains(&CF_HDROP.0),
                "CF_HDROP must not be offered"
            );
            // SAFETY: test-only; a live data object and a FORMATETC that outlives the calls.
            unsafe {
                assert!(data.QueryGetData(&format_etc(CF_HDROP.0)).is_err());
                assert!(data.GetData(&format_etc(CF_HDROP.0)).is_err());
            }

            let bytes = bytes_of(&data, descriptor).expect("descriptor");
            assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), 3);
            // d, d.bin, then b.txt: the folder, its file, the top-level file.
            let name_at = |index: usize| {
                let start = 4 + index * 592 + 72;
                let units: Vec<u16> = bytes[start..start + 520]
                    .chunks(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .take_while(|unit| *unit != 0)
                    .collect();
                String::from_utf16(&units).unwrap()
            };
            let names: Vec<String> = (0..3).map(name_at).collect();
            assert_eq!(names, ["d", r"d\a.bin", "b.txt"]);

            let read_all = |index: i32| -> Vec<u8> {
                let mut etc = format_etc(contents);
                etc.tymed = TYMED_ISTREAM.0 as u32;
                etc.lindex = index;
                // SAFETY: test-only; the medium holds a stream, released once below.
                unsafe {
                    let mut medium = data.GetData(&etc).expect("stream");
                    let stream: IStream = (*medium.u.pstm).clone().expect("stream");
                    let mut out = Vec::new();
                    let mut chunk = vec![0u8; 65_536];
                    loop {
                        let mut got = 0u32;
                        stream
                            .Read(
                                chunk.as_mut_ptr().cast(),
                                chunk.len() as u32,
                                Some(&mut got),
                            )
                            .ok()
                            .expect("read");
                        if got == 0 {
                            break;
                        }
                        out.extend_from_slice(&chunk[..got as usize]);
                    }
                    ReleaseStgMedium(&mut medium);
                    out
                }
            };
            assert_eq!(read_all(1), data_bytes);
            assert_eq!(read_all(2), b"hello");
            // A folder, and an index past the end, have no contents.
            // SAFETY: as above.
            unsafe {
                let mut etc = format_etc(contents);
                etc.tymed = TYMED_ISTREAM.0 as u32;
                etc.lindex = 0;
                assert!(data.GetData(&etc).is_err());
                etc.lindex = 99;
                assert!(data.GetData(&etc).is_err());
            }
            assert_eq!(asked.load(Ordering::SeqCst), 0, "no stage was made");
            let _ = std::fs::remove_dir_all(&root);
        }

        #[test]
        fn a_selection_the_flatten_cannot_hold_keeps_the_file_list_and_offers_no_virtual_files() {
            use disk_atlas_lib::fs::native::NativeFs;

            let _ole = Ole::new();
            let root = std::env::temp_dir().join(format!("da-unfit-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("temp folder");
            let fs = Arc::new(NativeFs::new(&root, "t").expect("fs"));
            // Nothing selected: the descriptor would be empty, so it is not offered.
            let source = VirtualSource {
                fs,
                items: Vec::new(),
                options: Default::default(),
            };
            let render: Render = Box::new(|| None);
            let data = late_object("d", render, None, Some(source)).expect("data object");
            let descriptor = registered(CFSTR_FILEDESCRIPTORW).expect("descriptor format");
            let listed = formats(&data);
            assert!(listed.contains(&CF_HDROP.0), "the stage is the fallback");
            assert!(!listed.contains(&descriptor));
            // SAFETY: test-only; a live data object and a FORMATETC that outlives the call.
            unsafe {
                assert!(data.QueryGetData(&format_etc(CF_HDROP.0)).is_ok());
                assert!(data.QueryGetData(&format_etc(descriptor)).is_err());
            }
            let _ = std::fs::remove_dir_all(&root);
        }

        /// Manual (Y1 T1 check 1): puts 2,000 files on the real clipboard and has Explorer's own
        /// paste verb take them. `cargo test -p disk-atlas --bin disk-atlas explorer_paste --
        /// --ignored --nocapture`. Passes when Explorer took virtual files, not the stage.
        #[test]
        #[ignore = "uses the real clipboard and Explorer"]
        fn explorer_paste_takes_virtual_files_not_the_stage() {
            use disk_atlas_lib::extract::Item;
            use disk_atlas_lib::fs::FileSystem;
            use disk_atlas_lib::fs::native::NativeFs;

            let _ = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::DEBUG)
                .try_init();
            let base = std::env::temp_dir().join(format!("da-explorer-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let (src, dest) = (base.join("src"), base.join("dest"));
            std::fs::create_dir_all(src.join("tree/sub")).expect("src");
            std::fs::create_dir_all(&dest).expect("dest");
            for n in 0..2_000 {
                let dir = if n % 2 == 0 { "tree" } else { "tree/sub" };
                std::fs::write(
                    src.join(dir).join(format!("f{n}.bin")),
                    vec![n as u8; 4_096],
                )
                .expect("file");
            }
            let fs = Arc::new(NativeFs::new(&src, "t").expect("fs"));
            let tree = fs
                .lookup(fs.root(), "tree")
                .expect("lookup")
                .expect("there");
            let asked = Arc::new(AtomicUsize::new(0));
            // DA_BASELINE=1: the stage path instead of virtual files, as a lower bound for what
            // today's stage costs (a plain host copy into a temp folder, then Explorer's copy).
            let baseline = std::env::var_os("DA_BASELINE").is_some();
            let render: Render = {
                let asked = Arc::clone(&asked);
                let tree_dir = src.join("tree");
                let stage_root = base.join("stage");
                Box::new(move || {
                    asked.fetch_add(1, Ordering::SeqCst);
                    if !baseline {
                        return None;
                    }
                    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
                        std::fs::create_dir_all(to).expect("stage folder");
                        for entry in std::fs::read_dir(from).expect("read").flatten() {
                            let target = to.join(entry.file_name());
                            if entry.path().is_dir() {
                                copy_tree(&entry.path(), &target);
                            } else {
                                std::fs::copy(entry.path(), target).expect("copy");
                            }
                        }
                    }
                    let staging = Staging::pending(stage_root.clone());
                    let finisher = Arc::clone(&staging);
                    let (from, root) = (tree_dir.clone(), stage_root.clone());
                    std::thread::spawn(move || {
                        let started = std::time::Instant::now();
                        let top = root.join("tree");
                        copy_tree(&from, &top);
                        tracing::info!(
                            ms = started.elapsed().as_millis() as u64,
                            "baseline: stage made"
                        );
                        finisher.finish(Ok(Staged {
                            paths: vec![top],
                            failed: 0,
                        }));
                    });
                    Some(staging)
                })
            };
            let items = vec![Item {
                node: tree,
                name: "tree".into(),
            }];
            let stamp = crate::platform::clipboard::set_late(
                "tree".into(),
                render,
                (!baseline).then_some(VirtualSource {
                    fs,
                    items,
                    options: Default::default(),
                }),
            );
            std::thread::sleep(Duration::from_millis(800));
            assert!(crate::platform::clipboard::is_current(&stamp));
            // A real Explorer window gets Ctrl+V (needs the UI lock and an idle mouse); the script
            // is named by DA_PASTE_SCRIPT so it stays out of the tree.
            let script = std::env::var("DA_PASTE_SCRIPT").expect("DA_PASTE_SCRIPT");
            let started = std::time::Instant::now();
            let mut child = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-File", &script, "-Dest"])
                .arg(&dest)
                .spawn()
                .expect("powershell");
            fn count(dir: &std::path::Path) -> usize {
                std::fs::read_dir(dir).map_or(0, |entries| {
                    entries
                        .flatten()
                        .map(|e| {
                            if e.path().is_dir() {
                                count(&e.path())
                            } else {
                                1
                            }
                        })
                        .sum()
                })
            }
            // Time to the last file (the script's own start-up, about 3 s, is in both figures).
            let mut pasted = 0;
            while started.elapsed() < Duration::from_secs(120) {
                pasted = count(&dest);
                if pasted >= 2_000 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            tracing::info!(
                pasted,
                baseline,
                ms = started.elapsed().as_millis() as u64,
                stage_asked = asked.load(Ordering::SeqCst),
                "explorer paste result"
            );
            let _ = child.kill();
            let _ = child.wait();
            crate::platform::clipboard::clear(&stamp);
            let _ = std::fs::remove_dir_all(&base);
            assert_eq!(pasted, 2_000);
            assert!(
                baseline || asked.load(Ordering::SeqCst) == 0,
                "Explorer took the stage (CF_HDROP)"
            );
        }

        #[test]
        fn a_late_data_object_asks_for_the_stage_once_and_again_after_a_failure() {
            let _ole = Ole::new();
            let root = std::env::temp_dir().join(format!("da-clipboard-{}", std::process::id()));
            std::fs::create_dir_all(&root).expect("temp folder");
            let file = root.join("a.txt");
            std::fs::write(&file, b"x").expect("temp file");
            let asked = Arc::new(AtomicUsize::new(0));
            let render: Render = {
                let (asked, root, file) = (Arc::clone(&asked), root.clone(), file.clone());
                Box::new(move || {
                    let result = if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                        Err("the source is gone".to_owned())
                    } else {
                        Ok(Staged {
                            paths: vec![file.clone()],
                            failed: 0,
                        })
                    };
                    let staging = Staging::pending(root.clone());
                    let finisher = Arc::clone(&staging);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(40));
                        finisher.finish(result);
                    });
                    Some(staging)
                })
            };
            let data = late_object("a.txt", render, None, None).expect("data object");
            // Asking what is there stages nothing.
            // SAFETY: test-only; a live data object and a FORMATETC that outlives the call.
            assert!(unsafe { data.QueryGetData(&format_etc(CF_HDROP.0)) }.is_ok());
            assert_eq!(
                formats(&data).get(..2),
                Some(&[CF_UNICODETEXT.0, CF_HDROP.0][..])
            );
            assert_eq!(asked.load(Ordering::SeqCst), 0);

            assert_eq!(paths_of(&data), None);
            assert_eq!(asked.load(Ordering::SeqCst), 1);
            assert_eq!(paths_of(&data), Some(vec![file.clone()]));
            assert_eq!(paths_of(&data), Some(vec![file.clone()]));
            assert_eq!(asked.load(Ordering::SeqCst), 2);

            // A stage folder that has been swept is staged afresh.
            std::fs::remove_file(&file).expect("remove");
            assert_eq!(paths_of(&data), Some(vec![file]));
            assert_eq!(asked.load(Ordering::SeqCst), 3);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
