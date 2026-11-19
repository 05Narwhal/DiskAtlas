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

//! Hosts the Windows shell preview handler (`IPreviewHandler`) for a host file, the same
//! component Explorer's preview pane uses for Word, Excel, PowerPoint and many more types
//! (x2 §4.5). Windows only.
//!
//! The handler draws into a window we give it. GPUI presents through DirectComposition, so a
//! child window of the GPUI window cannot be seen; like the HTML preview, the handler is
//! parented to an **owned top-level popup** laid over the preview body
//! ([`crate::components::html_pane`]'s `imp` module owns the popup helpers).
//!
//! Handlers are third-party code that reads hostile files. They are created **out of process
//! only** (`CLSCTX_LOCAL_SERVER`), so a crash in one cannot take Disk Atlas down. Everything runs
//! on one worker thread per [`Host`], an STA with its own message loop. The UI side never waits
//! for it: a handler that blocks inside a COM call is abandoned by dropping its [`Host`], and the
//! worker checks for that after every blocking call. Abandoned workers that are still stuck are
//! counted, and [`Host::start`] refuses new ones once too many pile up.

use std::ffi::OsString;
use std::num::NonZeroIsize;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{COLORREF, HWND as ComHwnd, RECT as ComRect};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IBindCtx, IStream, STGM_READ, STGM_SHARE_DENY_WRITE,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::{
    ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_SHELLEXTENSION, AssocQueryStringW, IInitializeWithItem,
    IPreviewHandler, IPreviewHandlerVisuals, IShellItem, SHCreateItemFromParsingName,
    SHCreateStreamOnFileEx,
};
use windows::core::{GUID, IUnknown, Interface, PCWSTR, PWSTR, w};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, IsIconic, IsWindow, IsWindowVisible, MSG, PM_NOREMOVE,
    PeekMessageW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SetTimer, SetWindowPos,
    ShowWindow, TranslateMessage, WM_APP, WM_TIMER,
};

use crate::components::html_pane::Area;
use crate::components::html_pane::imp::{
    FOLLOW_MS, IDLE_MS, create_popup, destroy, screen_rect, wake,
};

/// How far showing the preview has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The handler is being created and loaded; `DoPreview` has not returned yet.
    Creating,
    /// The handler is showing the file.
    Ready,
    /// It could not be shown; the sentence says why.
    Failed(String),
}

/// Workers that were abandoned while blocked inside a COM call and have not exited yet.
static STUCK: AtomicUsize = AtomicUsize::new(0);
/// [`Host::start`] refuses once this many workers are stuck, so a bad handler cannot pile up
/// threads.
const MAX_STUCK: usize = 3;
/// The longest file extension (without the dot) that is looked up, in UTF-16 units.
const MAX_EXTENSION_UNITS: usize = 32;
/// The IID of `IPreviewHandler`, the "extra" string of the shell-extension lookup.
const PREVIEW_HANDLER_IID: PCWSTR = w!("{8895b1c6-b41f-4c1c-a562-0d564250836f}");
/// The colours offered to handlers that take them (`IPreviewHandlerVisuals`), as `0x00BBGGRR`:
/// background, then text. Word ignores them and follows the Office theme; others follow these.
pub type Visuals = (u32, u32);

/// Whether the shell has a preview handler registered for this file's extension. A cheap
/// registry lookup; any thread.
pub fn has_handler(path: &Path) -> bool {
    extension_wide(path).is_some_and(|extension| handler_clsid(&extension).is_some())
}

/// Whether another worker may be started when `stuck` are abandoned and still blocked.
fn spawn_allowed(stuck: usize) -> bool {
    stuck < MAX_STUCK
}

/// `.ext` of `path` as NUL-terminated UTF-16, or `None` when there is no usable extension.
/// Works on the raw wide units, so paths that are not valid Unicode are fine.
fn extension_wide(path: &Path) -> Option<Vec<u16>> {
    let mut out = vec![u16::from(b'.')];
    out.extend(path.extension()?.encode_wide());
    let units = out.len() - 1;
    let bad = |unit: u16| {
        unit == 0
            || char::from_u32(u32::from(unit))
                .is_some_and(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    };
    if units == 0 || units > MAX_EXTENSION_UNITS || out.iter().any(|&unit| bad(unit)) {
        return None;
    }
    out.push(0);
    Some(out)
}

/// The file's extension and its NUL-terminated path, both UTF-16; an error sentence when the
/// path is not an existing file with an extension.
fn validate_target(path: &Path) -> Result<(Vec<u16>, Vec<u16>), String> {
    if !path.is_file() {
        return Err("The file to preview does not exist.".to_owned());
    }
    let Some(extension) = extension_wide(path) else {
        return Err(
            "This file has no extension, so there is no preview handler for it.".to_owned(),
        );
    };
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("The file path is not valid.".to_owned());
    }
    wide.push(0);
    Ok((extension, wide))
}

/// Parses the text the shell returns for a CLSID, with or without braces.
fn parse_clsid(text: &[u16]) -> Option<GUID> {
    let end = text
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(text.len());
    let text = OsString::from_wide(text.get(..end)?).into_string().ok()?;
    let text = text.trim();
    let text = text.strip_prefix('{').unwrap_or(text);
    let text = text.strip_suffix('}').unwrap_or(text);
    GUID::try_from(text).ok()
}

/// The CLSID of the preview handler for `extension` (`.ext`, NUL-terminated), found the way
/// Explorer finds it: through ProgIDs and SystemFileAssociations, falling back to `*`.
fn handler_clsid(extension: &[u16]) -> Option<GUID> {
    if extension.last() != Some(&0) {
        return None;
    }
    let mut buffer = [0u16; 64];
    let mut length = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `extension` and the IID string are NUL-terminated (checked above, `w!`); the
    // output pointer addresses `buffer`, whose length in units is `length`, which the call may
    // only lower; `length` is a valid in/out pointer for the call.
    #[allow(unsafe_code)]
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_DEFAULTTOSTAR,
            ASSOCSTR_SHELLEXTENSION,
            PCWSTR(extension.as_ptr()),
            PREVIEW_HANDLER_IID,
            Some(PWSTR(buffer.as_mut_ptr())),
            &raw mut length,
        )
    };
    if result.0 != 0 {
        return None;
    }
    let used = usize::try_from(length).ok()?.min(buffer.len());
    parse_clsid(buffer.get(..used)?)
}

/// Accounting for one worker: whether the UI abandoned it, and whether it is inside a call.
struct Shared {
    /// Set once by the UI side; the worker reads it after every blocking call.
    abandoned: AtomicBool,
    flags: Mutex<Flags>,
}

#[derive(Default)]
struct Flags {
    in_call: bool,
    counted: bool,
    exited: bool,
}

impl Shared {
    fn new() -> Self {
        Self {
            abandoned: AtomicBool::new(false),
            flags: Mutex::new(Flags::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Flags> {
        self.flags.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::Acquire)
    }

    /// The UI side lets go. A worker that is inside a call right now is counted as stuck until
    /// it exits.
    fn abandon(&self, stuck: &AtomicUsize) {
        let mut flags = self.lock();
        self.abandoned.store(true, Ordering::Release);
        if flags.in_call && !flags.exited && !flags.counted {
            flags.counted = true;
            stuck.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// The worker is done; it stops counting as stuck.
    fn exit(&self, stuck: &AtomicUsize) {
        let mut flags = self.lock();
        flags.exited = true;
        flags.in_call = false;
        if flags.counted {
            flags.counted = false;
            stuck.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Marks a blocking call; the mark clears when the guard drops. A call made after the UI
    /// let go (`Unload` on the way out) counts as stuck at once, until the worker exits, so a
    /// handler that hangs in it still holds back new workers.
    fn enter(&self, stuck: &AtomicUsize) -> CallGuard<'_> {
        let mut flags = self.lock();
        flags.in_call = true;
        if self.is_abandoned() && !flags.exited && !flags.counted {
            flags.counted = true;
            stuck.fetch_add(1, Ordering::AcqRel);
        }
        CallGuard(self)
    }
}

struct CallGuard<'a>(&'a Shared);

impl Drop for CallGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().in_call = false;
    }
}

enum Command {
    Bounds(Area),
    Visible(bool),
    Quit,
}

/// A preview handler showing one file over the preview body. Dropping it stops the worker
/// without waiting for it.
pub struct Host {
    commands: Sender<Command>,
    thread: Arc<AtomicU32>,
    status: Arc<Mutex<Status>>,
    shared: Arc<Shared>,
}

impl Host {
    /// Starts the worker thread. Errors, as a plain sentence: the window is not a Win32 window,
    /// the file is not an existing file, no handler is registered for it, handlers are not
    /// responding, or the thread cannot start.
    pub fn start(
        window: &Window,
        area: Area,
        path: PathBuf,
        visuals: Visuals,
    ) -> Result<Host, String> {
        if !spawn_allowed(STUCK.load(Ordering::Acquire)) {
            return Err("The system's preview handler is not responding.".to_owned());
        }
        let RawWindowHandle::Win32(win32) = HasWindowHandle::window_handle(window)
            .map_err(|error| error.to_string())?
            .as_raw()
        else {
            return Err("The window is not a Win32 window.".to_owned());
        };
        let (extension, wide_path) = validate_target(&path)?;
        let Some(clsid) = handler_clsid(&extension) else {
            return Err("There is no preview handler for this type of file.".to_owned());
        };
        let (commands, inbox) = channel();
        let thread = Arc::new(AtomicU32::new(0));
        let status = Arc::new(Mutex::new(Status::Creating));
        let shared = Arc::new(Shared::new());
        let job = Job {
            owner: win32.hwnd,
            area,
            clsid,
            visuals,
            path: wide_path,
            inbox,
            thread: Arc::clone(&thread),
            status: Arc::clone(&status),
            shared: Arc::clone(&shared),
        };
        std::thread::Builder::new()
            .name("preview-handler".to_owned())
            .spawn(move || run(&job))
            .map_err(|_| "The preview could not be started.".to_owned())?;
        Ok(Host {
            commands,
            thread,
            status,
            shared,
        })
    }

    /// `Creating` until `DoPreview` returned OK.
    pub fn status(&self) -> Status {
        self.status.lock().map_or_else(
            |_| Status::Failed("The preview stopped unexpectedly.".to_owned()),
            |status| status.clone(),
        )
    }

    /// Moves the preview: logical pixels in the owner's client area, and the window's scale.
    pub fn set_bounds(&self, area: Area) {
        self.send(Command::Bounds(area));
    }

    /// Shows or hides the preview (the host is not showing this page).
    pub fn set_visible(&self, visible: bool) {
        self.send(Command::Visible(visible));
    }

    fn send(&self, command: Command) {
        if self.commands.send(command).is_ok() {
            wake(self.thread.load(Ordering::Acquire));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shared.abandon(&STUCK);
        self.send(Command::Quit);
    }
}

/// Everything the worker thread takes with it.
struct Job {
    owner: NonZeroIsize,
    area: Area,
    clsid: GUID,
    visuals: Visuals,
    /// NUL-terminated UTF-16 path of the file.
    path: Vec<u16>,
    inbox: Receiver<Command>,
    thread: Arc<AtomicU32>,
    status: Arc<Mutex<Status>>,
    shared: Arc<Shared>,
}

fn set_status(status: &Mutex<Status>, value: Status) {
    if let Ok(mut held) = status.lock() {
        *held = value;
    }
}

/// A sentence for a failed COM call.
fn describe(what: &str, error: &windows::core::Error) -> String {
    format!(
        "The system's preview handler could not {what} (error {:#010x}).",
        error.code().0 as u32
    )
}

/// The worker thread: an STA with a message loop, the handler and its popup.
fn run(job: &Job) {
    // SAFETY: FFI calls on this thread's own message queue; `msg` is a valid out-pointer.
    #[allow(unsafe_code)]
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        // Make the queue before anyone is told where to post.
        PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        job.thread.store(GetCurrentThreadId(), Ordering::Release);
    }
    // SAFETY: initialises COM for this thread only; paired with `CoUninitialize` below.
    #[allow(unsafe_code)]
    let initialised = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    if initialised {
        match catch_unwind(AssertUnwindSafe(|| work(job))) {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => {
                tracing::warn!(%reason, "the preview handler could not show the file");
                set_status(&job.status, Status::Failed(reason));
            }
            Err(_) => set_status(
                &job.status,
                Status::Failed("The system's preview handler stopped unexpectedly.".to_owned()),
            ),
        }
        // SAFETY: `work` returned or unwound, so every interface pointer it held is released;
        // balances the successful `CoInitializeEx` above.
        #[allow(unsafe_code)]
        unsafe {
            CoUninitialize();
        }
    } else {
        set_status(
            &job.status,
            Status::Failed("Windows could not start the preview handler.".to_owned()),
        );
    }
    job.shared.exit(&STUCK);
}

/// The popup and the handler showing in it. Dropping unloads the handler, releases it and
/// destroys the popup, in that order, on the thread that made them.
struct Session<'a> {
    handler: Option<IPreviewHandler>,
    popup: HWND,
    shared: &'a Shared,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            let _guard = self.shared.enter(&STUCK);
            let _ = unload(&handler);
            drop(handler);
        }
        destroy(self.popup);
    }
}

fn unload(handler: &IPreviewHandler) -> windows::core::Result<()> {
    // SAFETY: `handler` is a live interface owned by this STA thread.
    #[allow(unsafe_code)]
    unsafe {
        handler.Unload()
    }
}

fn set_window(
    handler: &IPreviewHandler,
    popup: HWND,
    size: (i32, i32),
) -> windows::core::Result<()> {
    let rect = ComRect {
        left: 0,
        top: 0,
        right: size.0,
        bottom: size.1,
    };
    // SAFETY: `handler` is a live interface owned by this STA thread; `popup` is the live
    // window this thread created; `rect` is a valid local the call only reads.
    #[allow(unsafe_code)]
    unsafe {
        handler.SetWindow(ComHwnd(popup), &raw const rect)
    }
}

fn set_rect(handler: &IPreviewHandler, size: (i32, i32)) -> windows::core::Result<()> {
    let rect = ComRect {
        left: 0,
        top: 0,
        right: size.0,
        bottom: size.1,
    };
    // SAFETY: `handler` is a live interface owned by this STA thread; `rect` is a valid local.
    #[allow(unsafe_code)]
    unsafe {
        handler.SetRect(&raw const rect)
    }
}

fn do_preview(handler: &IPreviewHandler) -> windows::core::Result<()> {
    // SAFETY: `handler` is a live interface owned by this STA thread, initialised and given
    // its window.
    #[allow(unsafe_code)]
    unsafe {
        handler.DoPreview()
    }
}

/// Hands the file to the handler through the first initialisation interface it supports:
/// file path, then stream, then shell item.
fn initialise(handler: &IPreviewHandler, path: &[u16]) -> Result<(), String> {
    if path.last() != Some(&0) {
        return Err("The file path is not valid.".to_owned());
    }
    let path = PCWSTR(path.as_ptr());
    if let Ok(init) = handler.cast::<IInitializeWithFile>() {
        // SAFETY: `init` is a live interface; `path` is NUL-terminated (checked above) and
        // outlives the call.
        #[allow(unsafe_code)]
        let result = unsafe { init.Initialize(path, STGM_READ.0) };
        return result.map_err(|error| describe("open this file", &error));
    }
    if let Ok(init) = handler.cast::<IInitializeWithStream>() {
        // SAFETY: `path` is NUL-terminated and outlives the call; the other arguments are
        // plain values and no template stream.
        #[allow(unsafe_code)]
        let stream = unsafe {
            SHCreateStreamOnFileEx(
                path,
                (STGM_READ | STGM_SHARE_DENY_WRITE).0,
                0,
                false,
                None::<&IStream>,
            )
        }
        .map_err(|error| describe("read this file", &error))?;
        // SAFETY: `init` and `stream` are live interfaces.
        #[allow(unsafe_code)]
        let result = unsafe { init.Initialize(&stream, STGM_READ.0) };
        return result.map_err(|error| describe("open this file", &error));
    }
    if let Ok(init) = handler.cast::<IInitializeWithItem>() {
        // SAFETY: `path` is NUL-terminated and outlives the call; no bind context.
        #[allow(unsafe_code)]
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(path, None::<&IBindCtx>) }
            .map_err(|error| describe("read this file", &error))?;
        // SAFETY: `init` and `item` are live interfaces.
        #[allow(unsafe_code)]
        let result = unsafe { init.Initialize(&item, STGM_READ.0) };
        return result.map_err(|error| describe("open this file", &error));
    }
    Err("The system's preview handler cannot open files this way.".to_owned())
}

/// Offers the handler neutral colours when it takes them; failure is ignored.
fn set_visuals(handler: &IPreviewHandler, (background, text): Visuals) {
    if let Ok(visuals) = handler.cast::<IPreviewHandlerVisuals>() {
        // SAFETY: `visuals` is a live interface owned by this STA thread; plain value arguments.
        #[allow(unsafe_code)]
        unsafe {
            let _ = visuals.SetBackgroundColor(COLORREF(background));
            let _ = visuals.SetTextColor(COLORREF(text));
        }
    }
}

/// Creates the handler, shows the file, then serves commands until told to stop. An `Err`
/// is a failure before the preview was showing.
fn work(job: &Job) -> Result<(), String> {
    let shared = &*job.shared;
    if shared.is_abandoned() {
        return Ok(());
    }
    let handler: IPreviewHandler = {
        let _guard = shared.enter(&STUCK);
        // SAFETY: `clsid` is a valid local; no aggregation. Out of process only: a crash in a
        // third-party handler must not take this process down.
        #[allow(unsafe_code)]
        unsafe {
            CoCreateInstance(&raw const job.clsid, None::<&IUnknown>, CLSCTX_LOCAL_SERVER)
        }
    }
    .map_err(|error| describe("start", &error))?;
    if shared.is_abandoned() {
        return Ok(());
    }
    {
        let _guard = shared.enter(&STUCK);
        initialise(&handler, &job.path)?;
    }
    if shared.is_abandoned() {
        return Ok(());
    }
    let owner = job.owner.get() as HWND;
    let popup = create_popup(owner, job.area)?;
    let session = Session {
        handler: Some(handler),
        popup,
        shared,
    };
    let Some(handler) = session.handler.clone() else {
        return Ok(());
    };
    let size = screen_rect(owner, job.area).map_or((1, 1), |(_, _, width, height)| {
        (width.max(1), height.max(1))
    });
    {
        let _guard = shared.enter(&STUCK);
        set_window(&handler, popup, size).map_err(|error| describe("show the preview", &error))?;
        if shared.is_abandoned() {
            return Ok(());
        }
        set_visuals(&handler, job.visuals);
        do_preview(&handler).map_err(|error| describe("preview this file", &error))?;
    }
    if shared.is_abandoned() {
        return Ok(());
    }
    set_status(&job.status, Status::Ready);
    let mut follower = Follower {
        owner,
        window: popup,
        area: job.area,
        visible: true,
        shown: false,
        placed: None,
        size,
    };
    // SAFETY: a thread timer (no window, no callback) posts `WM_TIMER` to this queue.
    #[allow(unsafe_code)]
    let timer = unsafe { SetTimer(std::ptr::null_mut(), 0, FOLLOW_MS, None) };
    // Commands sent while the handler was loading waited in the channel.
    let mut running = drain(&job.inbox, &mut follower, timer) && follower.follow(&handler, shared);
    // SAFETY: FFI on this thread's own queue; `msg` is filled by `GetMessageW` before it is read.
    #[allow(unsafe_code)]
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while running && GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.hwnd.is_null() && (msg.message == WM_APP || msg.message == WM_TIMER) {
                running =
                    drain(&job.inbox, &mut follower, timer) && follower.follow(&handler, shared);
            } else {
                TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }
        }
    }
    drop(handler);
    drop(session);
    Ok(())
}

/// The popup and what it needs to follow its owner.
struct Follower {
    owner: HWND,
    window: HWND,
    area: Area,
    visible: bool,
    shown: bool,
    /// Last placement applied: left, top, width, height in screen pixels.
    placed: Option<(i32, i32, i32, i32)>,
    /// The size last given to the handler.
    size: (i32, i32),
}

impl Follower {
    /// Moves, sizes, shows or hides the popup to match the owner, and tells the handler its new
    /// size. False when the owner or the popup is gone.
    fn follow(&mut self, handler: &IPreviewHandler, shared: &Shared) -> bool {
        // SAFETY: plain FFI queries on window handles; stale handles return false.
        #[allow(unsafe_code)]
        let (alive, owner_up) = unsafe {
            (
                IsWindow(self.owner) != 0 && IsWindow(self.window) != 0,
                IsWindowVisible(self.owner) != 0 && IsIconic(self.owner) == 0,
            )
        };
        if !alive {
            return false;
        }
        let target = if self.visible && owner_up {
            screen_rect(self.owner, self.area)
        } else {
            None
        };
        let Some((x, y, width, height)) = target else {
            if self.shown {
                // SAFETY: as above.
                #[allow(unsafe_code)]
                unsafe {
                    ShowWindow(self.window, SW_HIDE);
                }
                self.shown = false;
            }
            return true;
        };
        if self.placed != Some((x, y, width, height)) {
            // SAFETY: as above; keeps the z-order (an owned window stays above its owner).
            #[allow(unsafe_code)]
            unsafe {
                SetWindowPos(
                    self.window,
                    std::ptr::null_mut(),
                    x,
                    y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            if self.size != (width, height) {
                let _guard = shared.enter(&STUCK);
                let _ = set_rect(handler, (width, height));
                self.size = (width, height);
            }
            self.placed = Some((x, y, width, height));
        }
        if !self.shown {
            // SAFETY: as above.
            #[allow(unsafe_code)]
            unsafe {
                ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
            self.shown = true;
        }
        true
    }
}

/// Applies every waiting command; false once told to quit (or the host is gone).
fn drain(inbox: &Receiver<Command>, follower: &mut Follower, timer: usize) -> bool {
    loop {
        match inbox.try_recv() {
            Ok(Command::Bounds(area)) => follower.area = area,
            Ok(Command::Visible(visible)) => {
                follower.visible = visible;
                let every = if visible { FOLLOW_MS } else { IDLE_MS };
                // With no window, an id that matches no timer makes a new one, so a failed
                // first `SetTimer` (id 0) must not be re-armed or timers would pile up.
                if timer != 0 {
                    // SAFETY: re-arms the same thread timer with the other period.
                    #[allow(unsafe_code)]
                    unsafe {
                        SetTimer(std::ptr::null_mut(), timer, every, None);
                    }
                }
            }
            Ok(Command::Quit) | Err(TryRecvError::Disconnected) => return false,
            Err(TryRecvError::Empty) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_handler_for_nonsense_or_missing_extensions() {
        assert!(!has_handler(Path::new("C:\\nowhere\\file.zzqxnotreal9")));
        assert!(!has_handler(Path::new("C:\\nowhere\\README")));
        assert!(!has_handler(Path::new("")));
    }

    #[test]
    fn targets_are_checked_before_anything_starts() {
        // Not a file.
        assert!(validate_target(Path::new("C:\\definitely\\not\\here.docx")).is_err());
        assert!(validate_target(&std::env::temp_dir()).is_err());
        // Extensions work on raw wide units: an unpaired surrogate is carried through.
        let odd = OsString::from_wide(&[
            u16::from(b'a'),
            u16::from(b'.'),
            u16::from(b'x'),
            0xD800,
            u16::from(b'y'),
        ]);
        let wide = extension_wide(Path::new(&odd)).expect("an extension");
        assert_eq!(
            wide,
            [u16::from(b'.'), u16::from(b'x'), 0xD800, u16::from(b'y'), 0]
        );
        // Unusable extensions.
        assert_eq!(extension_wide(Path::new("a.")), None);
        assert_eq!(extension_wide(Path::new("noext")), None);
        let long = format!("a.{}", "x".repeat(MAX_EXTENSION_UNITS + 1));
        assert_eq!(extension_wide(Path::new(&long)), None);
        // The CLSID text the shell returns, with and without braces, and garbage.
        let text: Vec<u16> = "{00020827-0000-0000-C000-000000000046}\0\0\0"
            .encode_utf16()
            .collect();
        let guid = parse_clsid(&text).expect("a CLSID");
        assert_eq!(guid.to_u128(), 0x0002_0827_0000_0000_C000_0000_0000_0046);
        let bare: Vec<u16> = "00020827-0000-0000-C000-000000000046"
            .encode_utf16()
            .collect();
        assert_eq!(parse_clsid(&bare), Some(guid));
        assert_eq!(parse_clsid(&[0xD800, 0]), None);
        assert_eq!(parse_clsid(&[]), None);
    }

    #[test]
    fn abandoned_workers_count_as_stuck_until_they_exit() {
        assert!(spawn_allowed(0));
        assert!(spawn_allowed(MAX_STUCK - 1));
        assert!(!spawn_allowed(MAX_STUCK));
        let stuck = AtomicUsize::new(0);
        // Abandoned while idle: never counted.
        let idle = Shared::new();
        idle.abandon(&stuck);
        assert!(idle.is_abandoned());
        idle.exit(&stuck);
        assert_eq!(stuck.load(Ordering::SeqCst), 0);
        // Abandoned inside a call: counted once, released when the worker exits.
        let blocked = Shared::new();
        let guard = blocked.enter(&stuck);
        blocked.abandon(&stuck);
        blocked.abandon(&stuck);
        assert_eq!(stuck.load(Ordering::SeqCst), 1);
        drop(guard);
        blocked.exit(&stuck);
        blocked.exit(&stuck);
        assert_eq!(stuck.load(Ordering::SeqCst), 0);
        // A worker that already exited is not counted by a late abandon.
        let late = Shared::new();
        late.exit(&stuck);
        late.abandon(&stuck);
        assert_eq!(stuck.load(Ordering::SeqCst), 0);
        // A call made after the abandon (Unload on the way out) counts at once.
        let unloading = Shared::new();
        unloading.abandon(&stuck);
        let guard = unloading.enter(&stuck);
        assert_eq!(stuck.load(Ordering::SeqCst), 1);
        drop(guard);
        unloading.exit(&stuck);
        assert_eq!(stuck.load(Ordering::SeqCst), 0);
    }
}
