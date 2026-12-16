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
//! The shell runs the folder's `open` verb (our folder handler, with the folder only), then waits
//! for a window that shows that folder to appear in the shell's window list and tells it what to
//! select. A launch with a folder therefore puts a hidden window into that list for a few seconds,
//! takes the `SelectItem` calls and reports the items. This is the documented `IShellWindows`
//! list; nothing is injected anywhere.
//!
//! Measured (Windows 11, `X:\disk-atlas-testing\y5-s\s4\e2e-*.ps1`): a call that comes while the
//! window is already listed is answered at once and the file is selected, also from another
//! process. A call that starts the launch itself is not: the shell never looks at a window that
//! appears after its call began (it gives up after 20 s with `E_ABORT`, as it did before this
//! module; `RegisterPending` with `OnCreated` makes no difference). So today this covers the second
//! request of a burst; selecting on a first request needs a window that is listed for as long as
//! the folder is open (the lane's Open block).
//!
//! Everything runs on one short-lived thread of its own (an STA with a message pump), so a dead
//! share holds that thread and nothing else. What the other process sends is untrusted: at most
//! [`MAX_ITEMS`] items, each turned into a path by the shell.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    E_NOINTERFACE, E_NOTIMPL, HWND, LPARAM, RECT, SHANDLE_PTR, VARIANT_BOOL,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl,
    IServiceProvider, IServiceProvider_Impl, ITypeInfo,
};
use windows::Win32::System::Ole::IOleWindow_Impl;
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
    PeekMessageW, QS_ALLINPUT, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{BOOL, BSTR, GUID, HRESULT, Interface, PCWSTR, Ref, Result, implement, w};

/// How long the window stays in the list waiting to be told what to select.
pub const SELECT_WAIT: Duration = Duration::from_secs(4);
/// After the first item, how long more items of the same request are waited for.
const SETTLE: Duration = Duration::from_millis(150);
/// Most items one request can select.
const MAX_ITEMS: usize = 64;

/// A folder that was put into the shell's window list.
pub struct Watch {
    picked: mpsc::Receiver<Vec<PathBuf>>,
    #[cfg_attr(not(test), allow(dead_code))]
    ready: mpsc::Receiver<()>,
}

impl Watch {
    /// The items the caller asked to select; empty when nothing asked in time. Blocks for at most
    /// a little over [`SELECT_WAIT`].
    pub fn wait(&self) -> Vec<PathBuf> {
        self.picked
            .recv_timeout(SELECT_WAIT + Duration::from_secs(1))
            .unwrap_or_default()
    }
}

/// Puts a window showing `folder` into the shell's window list, on a thread of its own. A path
/// that is not a folder, or a shell that refuses, gives an empty answer.
pub fn watch(folder: PathBuf) -> Watch {
    let (picked_sender, picked) = mpsc::channel();
    let (ready_sender, ready) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("shell-window".into())
        .spawn(move || {
            let items = serve(&folder, &ready_sender).unwrap_or_else(|error| {
                tracing::debug!(%error, "shell window not registered");
                Vec::new()
            });
            picked_sender.send(items).ok();
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "shell window thread failed");
    }
    Watch { picked, ready }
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

/// What the COM objects share. All of it is used on the one STA thread.
struct Shared {
    folder: Pidl,
    window: HWND,
    picked: RefCell<Vec<PathBuf>>,
}

impl Shared {
    /// Records the item `child` of the folder, when `flags` ask for it to be selected.
    fn select(&self, child: *const ITEMIDLIST, flags: u32) {
        let wanted = (SVSI_SELECT.0 | SVSI_FOCUSED.0) as u32;
        tracing::debug!(flags, "the shell asked the folder window to select an item");
        if child.is_null() || flags & wanted == 0 {
            return;
        }
        let mut picked = self.picked.borrow_mut();
        if picked.len() >= MAX_ITEMS {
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
        if let Ok(path) = path.map(PathBuf::from)
            && !picked.contains(&path)
        {
            picked.push(path);
        }
    }
}

fn serve(folder: &Path, ready: &mpsc::Sender<()>) -> Result<Vec<PathBuf>> {
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    // SAFETY: paired with `CoUninitialize` below, after every COM object of this thread is gone.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let items = registered(folder, ready);
    // SAFETY: matches the successful `CoInitializeEx` above.
    unsafe { CoUninitialize() };
    items
}

fn registered(folder: &Path, ready: &mpsc::Sender<()>) -> Result<Vec<PathBuf>> {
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
        picked: RefCell::new(Vec::new()),
    });
    let items = listed(&shared, ready);
    // SAFETY: the window was created on this thread.
    unsafe { DestroyWindow(window) }.ok();
    items
}

/// Lists the window, serves calls until the items are in or the time is over, and takes it out.
fn listed(shared: &Rc<Shared>, ready: &mpsc::Sender<()>) -> Result<Vec<PathBuf>> {
    // SAFETY: the shell's own class; called on an initialised STA.
    let windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }?;
    let browser: IWebBrowserApp = Browser {
        shared: Rc::clone(shared),
    }
    .into();
    let browser: IDispatch = browser.into();
    // SAFETY: the list takes its own reference on `browser`.
    let cookie =
        unsafe { windows.Register(&browser, shared.window.0 as usize as i32, SWC_BROWSER) }?;
    // SAFETY: the list is measured by the shell and copied into the variant.
    let navigated =
        unsafe { InitVariantFromBuffer(shared.folder.0.cast(), ILGetSize(Some(shared.folder.0))) }
            // SAFETY: `location` outlives the call.
            .and_then(|location: VARIANT| unsafe { windows.OnNavigate(cookie, &location) });
    tracing::debug!(
        registered = navigated.is_ok(),
        "folder window put in the shell's list"
    );
    if navigated.is_ok() {
        ready.send(()).ok();
        pump(shared);
    }
    // SAFETY: the cookie came from `Register`.
    unsafe { windows.Revoke(cookie) }.ok();
    navigated.map(|()| shared.picked.borrow().clone())
}

/// Serves incoming calls until [`SELECT_WAIT`] is over, or [`SETTLE`] after the first item.
fn pump(shared: &Shared) {
    let mut deadline = Instant::now() + SELECT_WAIT;
    let mut seen = false;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let millis = u32::try_from(left.as_millis()).unwrap_or(u32::MAX).max(1);
        // SAFETY: no handles are waited on; only this thread's input wakes it.
        unsafe { MsgWaitForMultipleObjects(None, false, millis, QS_ALLINPUT) };
        let mut message = MSG::default();
        // SAFETY: `message` is a valid out pointer, and dispatching runs on this thread.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if !seen && !shared.picked.borrow().is_empty() {
            seen = true;
            deadline = deadline.min(Instant::now() + SETTLE);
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
    fn a_file_is_not_a_folder_to_show() {
        assert!(watch(std::env::current_exe().unwrap()).wait().is_empty());
    }

    /// Needs the desktop's shell, so by hand:
    /// `cargo test -p disk-atlas live_shell_window -- --ignored`. The window is in the list before
    /// the call, so nothing is launched.
    #[test]
    #[ignore = "talks to the running shell"]
    #[allow(clippy::print_stdout)]
    fn live_shell_window_is_told_what_to_select() {
        let folder = std::env::temp_dir().join(format!("disk-atlas-sw-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("pick me.txt");
        std::fs::write(&file, b"x").unwrap();
        let watch = watch(folder.clone());
        watch.ready.recv_timeout(Duration::from_secs(5)).unwrap();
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
        let picked = watch.wait();
        std::fs::remove_dir_all(&folder).ok();
        assert_eq!(picked.len(), 1, "{picked:?}");
        assert!(picked[0].ends_with("pick me.txt"), "{picked:?}");
    }
}
