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

//! "Show in folder" from browsers and editors (`SHOpenFolderAndSelectItems`, Y5 S4).
//!
//! The shell looks in its window list (`IShellWindows`) for a window that shows the folder, and
//! tells that window what to select. So the running app keeps one hidden window listed for the
//! folder each of its main windows shows, from the moment the folder is shown until it changes
//! or the window closes, and turns a `SelectItem` call into a request to show and select that
//! item. This is the documented list; nothing is injected anywhere.
//!
//! Measured (Windows 11, `X:\disk-atlas-testing\y5-s\s4\e2e-*.ps1`): a call that comes while a
//! window of the folder is listed is answered at once, also from another process. A call that
//! has to start the launch itself (the folder is not shown yet) is not: the shell never looks at
//! a window that appears after its call began and gives up after 20 s with `E_ABORT`, as it did
//! before this module (`RegisterPending` with `OnCreated` makes no difference).
//!
//! Everything runs on one thread of its own (an STA with a message pump) that lives for the
//! process, so a dead share holds that thread and nothing else (paths on a network share are not
//! listed). What the other process sends is untrusted: each item is turned into a path by the
//! shell, and a burst of items counts as one request.

#![allow(unsafe_code)]

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, HWND, LPARAM, RECT, SHANDLE_PTR, VARIANT_BOOL, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl,
    IServiceProvider, IServiceProvider_Impl, ITypeInfo,
};
use windows::Win32::System::Ole::IOleWindow_Impl;
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows::Win32::System::Variant::{InitVariantFromBuffer, VARIANT};
use windows::Win32::UI::Controls::LPFNSVADDPROPSHEETPAGE;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    _SVGIO, FOLDERSETTINGS, ILCombine, ILFree, ILGetSize, IShellBrowser, IShellView,
    IShellView_Impl, IShellWindows, IWebBrowser_Impl, IWebBrowserApp, IWebBrowserApp_Impl,
    SHGetNameFromIDList, SHParseDisplayName, SIGDN_FILESYSPATH, SVSI_FOCUSED, SVSI_SELECT,
    SWC_BROWSER, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE,
    PeekMessageW, PostThreadMessageW, QS_ALLINPUT, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_APP,
};
use windows::core::{BOOL, BSTR, GUID, HRESULT, Interface, PCWSTR, Ref, Result, implement, w};

/// Items asked for within this long of an earlier one belong to the same request: the shell
/// calls once per item of a multi-selection, and the app shows one.
const SETTLE: Duration = Duration::from_millis(400);
/// How long [`stop`] waits for the windows to be taken out of the list.
const STOP_WAIT: Duration = Duration::from_secs(1);

enum Command {
    /// The folder `owner` (a main window) shows now, or none.
    Show { owner: u64, folder: Option<PathBuf> },
    /// Takes every window out of the list and ends the thread.
    Stop(mpsc::Sender<()>),
}

struct Hub {
    commands: mpsc::Sender<Command>,
    /// The thread's id, to wake its message wait; 0 until it runs.
    thread: Arc<AtomicU32>,
}

impl Hub {
    fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            return;
        }
        let thread = self.thread.load(Ordering::Acquire);
        if thread != 0 {
            // SAFETY: posts to a thread id; a thread that ended makes the call fail, which is fine.
            unsafe { PostThreadMessageW(thread, WM_APP, WPARAM(0), LPARAM(0)) }.ok();
        }
    }
}

static HUB: OnceLock<Hub> = OnceLock::new();
/// The folder last sent for each window, so an unchanged one costs nothing.
static SHOWN: Mutex<Option<HashMap<u64, PathBuf>>> = Mutex::new(None);

/// Starts the thread that keeps the windows listed; `on_select` is called (on that thread) with
/// each item another program asked to have selected. Once per process; later calls do nothing.
///
/// `listed` says, on that thread and each time a folder is to be listed, whether this program is
/// the folder handler now: a program that is not must not answer for Explorer's windows.
pub fn start(
    on_select: impl Fn(PathBuf) + Send + 'static,
    listed: impl Fn() -> bool + Send + 'static,
) {
    HUB.get_or_init(|| {
        let (commands, receiver) = mpsc::channel();
        let thread = Arc::new(AtomicU32::new(0));
        let id = Arc::clone(&thread);
        let spawned = std::thread::Builder::new()
            .name("shell-windows".into())
            .spawn(move || run(&receiver, &id, on_select, listed));
        if let Err(error) = spawned {
            tracing::warn!(%error, "shell window thread failed");
        }
        Hub { commands, thread }
    });
}

/// Says which folder the main window `owner` shows now (`None`: none, or the window closed). Cheap
/// and never blocks; nothing happens before [`start`] or for a folder already sent.
pub fn show(owner: u64, folder: Option<PathBuf>) {
    let Some(hub) = HUB.get() else {
        return;
    };
    {
        let mut shown = SHOWN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let shown = shown.get_or_insert_with(HashMap::new);
        if shown.get(&owner) == folder.as_ref() {
            return;
        }
        match &folder {
            Some(folder) => shown.insert(owner, folder.clone()),
            None => shown.remove(&owner),
        };
    }
    hub.send(Command::Show { owner, folder });
}

/// Takes the windows out of the shell's list before the process ends.
pub fn stop() {
    let Some(hub) = HUB.get() else {
        return;
    };
    let (done, wait) = mpsc::channel();
    hub.send(Command::Stop(done));
    wait.recv_timeout(STOP_WAIT).ok();
}

/// A folder on a network share: parsing it can block for a long time, and the list is the same
/// thread's for every window.
fn is_remote(path: &Path) -> bool {
    path.to_str().is_none_or(|text| text.starts_with(r"\\"))
}

fn run(
    commands: &mpsc::Receiver<Command>,
    thread: &AtomicU32,
    on_select: impl Fn(PathBuf) + 'static,
    listed: impl Fn() -> bool,
) {
    // SAFETY: paired with `CoUninitialize` at the end, after every COM object of this thread is gone.
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return;
    }
    // SAFETY: the shell's own class; called on an initialised STA.
    let windows: Result<IShellWindows> =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) };
    match windows {
        Ok(windows) => {
            thread.store(
                // SAFETY: no arguments.
                unsafe { GetCurrentThreadId() },
                Ordering::Release,
            );
            serve(commands, &windows, Rc::new(on_select), &listed);
        }
        Err(error) => tracing::debug!(%error, "no shell window list"),
    }
    // SAFETY: matches the successful `CoInitializeEx` above.
    unsafe { CoUninitialize() };
}

/// A window in the list.
struct Entry {
    shared: Rc<Shared>,
    cookie: i32,
}

impl Entry {
    fn register(
        windows: &IShellWindows,
        folder: &Path,
        on_select: &Rc<dyn Fn(PathBuf)>,
    ) -> Result<Self> {
        if is_remote(folder) {
            return Err(E_INVALIDARG.into());
        }
        let pidl = Pidl::parse(folder)?;
        // SAFETY: a hidden window of a system class; no parent, menu or parameter.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }?;
        let shared = Rc::new(Shared {
            folder: pidl,
            window,
            on_select: Rc::clone(on_select),
            last: Cell::new(None),
        });
        let listed = Self::list(windows, &shared);
        match listed {
            Ok(cookie) => Ok(Self { shared, cookie }),
            Err(error) => {
                // SAFETY: the window was created on this thread.
                unsafe { DestroyWindow(window) }.ok();
                Err(error)
            }
        }
    }

    fn list(windows: &IShellWindows, shared: &Rc<Shared>) -> Result<i32> {
        let browser: IWebBrowserApp = Browser {
            shared: Rc::clone(shared),
        }
        .into();
        let browser: IDispatch = browser.into();
        // SAFETY: the list takes its own reference on `browser`.
        let cookie =
            unsafe { windows.Register(&browser, shared.window.0 as usize as i32, SWC_BROWSER) }?;
        // SAFETY: the list is measured by the shell and copied into the variant.
        let navigated = unsafe {
            InitVariantFromBuffer(shared.folder.0.cast(), ILGetSize(Some(shared.folder.0)))
        }
        // SAFETY: `location` outlives the call.
        .and_then(|location: VARIANT| unsafe { windows.OnNavigate(cookie, &location) });
        if let Err(error) = navigated {
            // SAFETY: the cookie came from `Register`.
            unsafe { windows.Revoke(cookie) }.ok();
            return Err(error);
        }
        Ok(cookie)
    }

    fn revoke(self, windows: &IShellWindows) {
        // SAFETY: the cookie came from `Register`; the window was created on this thread.
        unsafe {
            windows.Revoke(self.cookie).ok();
            DestroyWindow(self.shared.window).ok();
        }
    }
}

/// Serves the commands and the calls of other processes until [`Command::Stop`].
fn serve(
    commands: &mpsc::Receiver<Command>,
    windows: &IShellWindows,
    on_select: Rc<dyn Fn(PathBuf)>,
    listed: &dyn Fn() -> bool,
) {
    let mut entries: HashMap<u64, Entry> = HashMap::new();
    // Ends only with the stop command, which brings the sender to tell when the list is clean.
    let done = 'serving: loop {
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Show { owner, folder } => {
                    if let Some(old) = entries.remove(&owner) {
                        old.revoke(windows);
                    }
                    if let Some(folder) = folder.filter(|_| listed()) {
                        match Entry::register(windows, &folder, &on_select) {
                            Ok(entry) => {
                                entries.insert(owner, entry);
                            }
                            Err(error) => {
                                tracing::debug!(%error, folder = %folder.display(), "folder window not listed");
                            }
                        }
                    }
                }
                Command::Stop(sender) => {
                    break 'serving sender;
                }
            }
        }
        // SAFETY: no handles are waited on; this thread's messages, and the posted wake-up, end it.
        unsafe { MsgWaitForMultipleObjects(None, false, INFINITE, QS_ALLINPUT) };
        let mut message = MSG::default();
        // SAFETY: `message` is a valid out pointer, and dispatching runs on this thread.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    };
    for (_, entry) in entries.drain() {
        entry.revoke(windows);
    }
    done.send(()).ok();
}

/// A PIDL this process owns.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn parse(path: &Path) -> Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut pidl = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; `pidl` is a valid out pointer.
        unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None) }?;
        Ok(Self(pidl))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: the list came from the shell's allocator and is freed once.
        unsafe { ILFree(Some(self.0)) };
    }
}

/// What the COM objects of one listed window share. All of it is used on the one STA thread.
struct Shared {
    folder: Pidl,
    window: HWND,
    on_select: Rc<dyn Fn(PathBuf)>,
    last: Cell<Option<Instant>>,
}

impl Shared {
    /// Passes on the item `child` of the folder, when `flags` ask for it to be selected.
    fn select(&self, child: *const ITEMIDLIST, flags: u32) {
        let wanted = (SVSI_SELECT.0 | SVSI_FOCUSED.0) as u32;
        if child.is_null() || flags & wanted == 0 {
            return;
        }
        let now = Instant::now();
        if self
            .last
            .get()
            .is_some_and(|last| now.duration_since(last) < SETTLE)
        {
            return;
        }
        // SAFETY: `child` is the list the marshaller built for this call, valid for its duration.
        let full = Pidl(unsafe { ILCombine(Some(self.folder.0), Some(child)) });
        if full.0.is_null() {
            return;
        }
        // SAFETY: `full` is a valid list; the returned string is freed below.
        let Ok(name) = (unsafe { SHGetNameFromIDList(full.0, SIGDN_FILESYSPATH) }) else {
            return;
        };
        // SAFETY: a NUL-terminated string from the call above.
        let path = unsafe { name.to_string() };
        // SAFETY: the string came from the COM task allocator and is freed once.
        unsafe { CoTaskMemFree(Some(name.0 as *const c_void)) };
        if let Ok(path) = path {
            self.last.set(Some(now));
            (self.on_select)(PathBuf::from(path));
        }
    }
}

/// The window in the shell's list: what `SHOpenFolderAndSelectItems` asks of an Explorer window
/// (found by logging its calls, Windows 11): the window handle, then the document, whose service
/// provider gives the view that is told what to select.
#[implement(IWebBrowserApp, Agile = false)]
struct Browser {
    shared: Rc<Shared>,
}

impl IDispatch_Impl for Browser_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }

    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }

    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(
        &self,
        _: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

/// The web-browser half of an Explorer window: nothing but the window handle is answered.
macro_rules! not_implemented {
    ($(fn $name:ident($($arg:ty),*) -> $out:ty;)*) => {
        $(fn $name(&self, $(_: $arg),*) -> Result<$out> {
            Err(E_NOTIMPL.into())
        })*
    };
}

impl IWebBrowser_Impl for Browser_Impl {
    fn Document(&self) -> Result<IDispatch> {
        Ok(Document {
            shared: Rc::clone(&self.shared),
        }
        .into())
    }

    not_implemented! {
        fn GoBack() -> ();
        fn GoForward() -> ();
        fn GoHome() -> ();
        fn GoSearch() -> ();
        fn Navigate(&BSTR, *const VARIANT, *const VARIANT, *const VARIANT, *const VARIANT) -> ();
        fn Refresh() -> ();
        fn Refresh2(*const VARIANT) -> ();
        fn Stop() -> ();
        fn Application() -> IDispatch;
        fn Parent() -> IDispatch;
        fn Container() -> IDispatch;
        fn TopLevelContainer() -> VARIANT_BOOL;
        fn Type() -> BSTR;
        fn Left() -> i32;
        fn SetLeft(i32) -> ();
        fn Top() -> i32;
        fn SetTop(i32) -> ();
        fn Width() -> i32;
        fn SetWidth(i32) -> ();
        fn Height() -> i32;
        fn SetHeight(i32) -> ();
        fn LocationName() -> BSTR;
        fn LocationURL() -> BSTR;
        fn Busy() -> VARIANT_BOOL;
    }
}

impl IWebBrowserApp_Impl for Browser_Impl {
    fn HWND(&self) -> Result<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(self.shared.window.0 as isize))
    }

    not_implemented! {
        fn Quit() -> ();
        fn ClientToWindow(*mut i32, *mut i32) -> ();
        fn PutProperty(&BSTR, &VARIANT) -> ();
        fn GetProperty(&BSTR) -> VARIANT;
        fn Name() -> BSTR;
        fn FullName() -> BSTR;
        fn Path() -> BSTR;
        fn Visible() -> VARIANT_BOOL;
        fn SetVisible(VARIANT_BOOL) -> ();
        fn StatusBar() -> VARIANT_BOOL;
        fn SetStatusBar(VARIANT_BOOL) -> ();
        fn StatusText() -> BSTR;
        fn SetStatusText(&BSTR) -> ();
        fn ToolBar() -> i32;
        fn SetToolBar(i32) -> ();
        fn MenuBar() -> VARIANT_BOOL;
        fn SetMenuBar(VARIANT_BOOL) -> ();
        fn FullScreen() -> VARIANT_BOOL;
        fn SetFullScreen(VARIANT_BOOL) -> ();
    }
}

/// The window's "document": Explorer's is its folder view, asked for by way of this service
/// provider.
#[implement(IDispatch, IServiceProvider, Agile = false)]
struct Document {
    shared: Rc<Shared>,
}

impl IDispatch_Impl for Document_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }

    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }

    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(
        &self,
        _: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IServiceProvider_Impl for Document_Impl {
    fn QueryService(
        &self,
        _: *const GUID,
        riid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if riid.is_null() || object.is_null() {
            return Err(E_NOINTERFACE.into());
        }
        let view: IShellView = View {
            shared: Rc::clone(&self.shared),
        }
        .into();
        // SAFETY: `riid` and `object` are the caller's, checked for null above; `query` adds the
        // reference the caller takes.
        unsafe { view.query(riid, object) }.ok()
    }
}

#[implement(IShellView, Agile = false)]
struct View {
    shared: Rc<Shared>,
}

impl IOleWindow_Impl for View_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.shared.window)
    }

    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IShellView_Impl for View_Impl {
    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        E_NOTIMPL
    }

    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        Ok(())
    }

    fn UIActivate(&self, _: u32) -> Result<()> {
        Ok(())
    }

    fn Refresh(&self) -> Result<()> {
        Ok(())
    }

    fn CreateViewWindow(
        &self,
        _: Ref<'_, IShellView>,
        _: *const FOLDERSETTINGS,
        _: Ref<'_, IShellBrowser>,
        _: *const RECT,
    ) -> Result<HWND> {
        Err(E_NOTIMPL.into())
    }

    fn DestroyViewWindow(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
        Err(E_NOTIMPL.into())
    }

    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SaveViewState(&self) -> Result<()> {
        Ok(())
    }

    fn SelectItem(&self, item: *const ITEMIDLIST, flags: u32) -> Result<()> {
        self.shared.select(item, flags);
        Ok(())
    }

    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::{ILFindLastID, SHOpenFolderAndSelectItems};

    #[test]
    fn shares_are_not_listed_and_nothing_runs_before_start() {
        assert!(is_remote(Path::new(r"\\server\share\folder")));
        assert!(!is_remote(Path::new(r"C:\Users")));
        // No hub: neither call blocks or fails.
        show(1, Some(PathBuf::from(r"C:\Users")));
        stop();
    }

    /// Needs the desktop's shell, so by hand:
    /// `cargo test -p disk-atlas live_shell_window -- --ignored --nocapture`. The window is listed
    /// before the call, as it is for a folder the app shows.
    #[test]
    #[ignore = "talks to the running shell"]
    #[allow(clippy::print_stdout)]
    fn live_shell_window_is_told_what_to_select() {
        let folder = std::env::temp_dir().join(format!("disk-atlas-sw-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("pick me.txt");
        std::fs::write(&file, b"x").unwrap();
        let (told, picked) = mpsc::channel();
        start(
            move |path| {
                told.send(path).ok();
            },
            || true,
        );
        show(7, Some(folder.clone()));
        std::thread::sleep(Duration::from_millis(500));
        let started = Instant::now();
        // SAFETY: an STA of this thread's own; the lists outlive the call.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let parent = Pidl::parse(&folder).unwrap();
            let item = Pidl::parse(&file).unwrap();
            let child = [ILFindLastID(item.0).cast_const()];
            SHOpenFolderAndSelectItems(parent.0, Some(&child), 0).unwrap();
        }
        println!("told after {:?}", started.elapsed());
        let path = picked.recv_timeout(Duration::from_secs(2)).unwrap();
        stop();
        std::fs::remove_dir_all(&folder).ok();
        assert!(path.ends_with("pick me.txt"), "{path:?}");
    }
}
