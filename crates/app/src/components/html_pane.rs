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

//! The HTML preview: a webview laid over the preview body (decision X3). //! //! The one place Disk Atlas uses a webview. A native child window cannot be seen over GPUI on //! Windows (GPUI presents through DirectComposition, which draws above child windows), so on //! Windows the webview sits in an **owned top-level popup** (no caption, no taskbar button, never //! activated) that is laid over the preview body. An owned window keeps above its owner, hides //! with it and minimises with it; the rest is tracked by a short timer on the worker thread: //! move, resize, hide. The popup is also clipped to the owner's client area. A popup cannot fade //! with GPUI content and covers GPUI popovers, so the host hides it ([`HtmlPane::hide`]) whenever //! it is not the page that is showing. JavaScript is on; navigation, new windows, downloads and //! developer tools are off, and the page cannot reach the network until the user loads remote //! content (`preview::html::wrap`). If the webview cannot be created (WebView2 missing, or a //! platform without the backend yet), [`HtmlPane::failure`] says so and the host shows the //! source text instead. //! //! **Windows: the webview lives on its own thread.** `wry` creates WebView2 by running a nested //! message loop, which would run GPUI's queued tasks while the app state is borrowed ("RefCell //! already borrowed", seen on 2026-11-17). The worker thread owns the popup and the `WebView`, //! runs its own message loop, and takes commands over a channel; the UI thread never waits for it.

use std::sync::Arc;

use gpui::{App, Bounds, Entity, IntoElement, Pixels, Window, canvas, div, prelude::*};

use crate::preview::html;

/// A rectangle in the parent window's logical pixels, and the window's scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) scale: f64,
}

/// What the webview shows, and under which policy.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Page {
    generation: u64,
    remote: bool,
}

/// How far creating the webview has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    Creating,
    Ready,
    Failed(String),
}

/// The state behind one webview, owned by the preview panel.
#[derive(Default)]
pub struct HtmlPane {
    worker: Option<imp::Worker>,
    source: Option<(u64, Arc<str>)>,
    wanted_remote: bool,
    loaded: Option<Page>,
    area: Option<Area>,
    visible: bool,
    unavailable: Option<String>,
}

impl HtmlPane {
    /// Why the webview could not be created, when that happened.
    pub fn failure(&self) -> Option<String> {
        if let Some(reason) = &self.unavailable {
            return Some(reason.clone());
        }
        match self.worker.as_ref().map(imp::Worker::status) {
            Some(Status::Failed(reason)) => Some(reason),
            _ => None,
        }
    }

    /// Whether remote content is currently allowed to load.
    pub fn remote(&self) -> bool {
        self.wanted_remote
    }

    /// Sets the page: its text and the generation it belongs to. Remote content is blocked again.
    pub fn set_page(&mut self, generation: u64, text: &str) {
        if self
            .source
            .as_ref()
            .is_none_or(|(held, _)| *held != generation)
        {
            self.source = Some((generation, Arc::from(text)));
            self.wanted_remote = false;
        }
    }

    /// Allows remote content for the current page and reloads it.
    pub fn load_remote(&mut self) {
        self.wanted_remote = true;
    }

    /// Hides the webview: the host is not showing the rendered page.
    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            if let Some(worker) = &self.worker {
                worker.set_visible(false);
            }
        }
    }

    /// Follows the host element: starts the webview on first use, loads the page when it
    /// changed, and moves the webview to `bounds`. Returns whether the webview is still being
    /// created (the host keeps repainting until it is not).
    fn sync(&mut self, bounds: Bounds<Pixels>, window: &Window) -> bool {
        if self.unavailable.is_some() || bounds.size.width <= Pixels::ZERO {
            return false;
        }
        let Some((generation, text)) = self.source.clone() else {
            return false;
        };
        let area = Area {
            x: f64::from(f32::from(bounds.origin.x)),
            y: f64::from(f32::from(bounds.origin.y)),
            width: f64::from(f32::from(bounds.size.width)),
            height: f64::from(f32::from(bounds.size.height)),
            scale: f64::from(window.scale_factor()),
        };
        let page = Page {
            generation,
            remote: self.wanted_remote,
        };
        let document = html::wrap(&text, page.remote);
        let Some(worker) = &self.worker else {
            match imp::Worker::start(window, area, document) {
                Ok(worker) => {
                    self.worker = Some(worker);
                    self.loaded = Some(page);
                    self.area = Some(area);
                    self.visible = true;
                }
                Err(reason) => self.unavailable = Some(reason),
            }
            return true;
        };
        if self.loaded.as_ref() != Some(&page) {
            worker.load(document);
            self.loaded = Some(page);
        }
        if self.area != Some(area) {
            worker.set_bounds(area);
            self.area = Some(area);
        }
        if !self.visible {
            worker.set_visible(true);
            self.visible = true;
        }
        worker.status() == Status::Creating
    }
}

/// An empty element that fills its parent and keeps the pane's webview on top of it.
pub fn html_view(pane: &Entity<HtmlPane>) -> impl IntoElement {
    let pane = pane.clone();
    div().size_full().child(
        canvas(
            move |bounds, window: &mut Window, cx: &mut App| {
                let creating = pane.update(cx, |pane, _| pane.sync(bounds, window));
                if creating {
                    // Frames stop when nothing changes; the worker finishing is not a change
                    // GPUI sees, so keep painting until it has.
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .size_full(),
    )
}

#[cfg(windows)]
pub(crate) mod imp {
    use std::num::NonZeroIsize;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};

    use gpui::Window;
    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    };
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, IsIconic, IsWindow, IsWindowVisible, MA_NOACTIVATE, MSG, PM_NOREMOVE,
        PeekMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
        SWP_NOACTIVATE, SWP_NOZORDER, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_APP,
        WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::{NewWindowResponse, Rect, WebView, WebViewBuilder};

    use super::{Area, Status, place};
    use crate::preview::html;

    /// How often the popup re-reads where its owner is while it is showing. Dragging the owner
    /// sends GPUI no frame, so the popup has to look for itself.
    pub(crate) const FOLLOW_MS: u32 = 16;
    /// The same while the page is hidden: only to notice that the owner went away.
    pub(crate) const IDLE_MS: u32 = 250;

    enum Command {
        Load(String),
        Bounds(Area),
        Visible(bool),
        Quit,
    }

    /// The thread that owns the popup and its webview, and the ways to talk to it.
    pub struct Worker {
        commands: Sender<Command>,
        thread: Arc<AtomicU32>,
        status: Arc<Mutex<Status>>,
    }

    /// Wraps a raw window handle so `wry` can parent a webview to it.
    struct Handle(NonZeroIsize);

    impl HasWindowHandle for Handle {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
            // SAFETY: the handle is a live window: either GPUI's top-level window taken from
            // `Window` when the worker started, or the popup this worker created and destroys
            // itself after the webview is dropped. It is only used while building the webview.
            #[allow(unsafe_code)]
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    /// The popup's window procedure: clicks must not take focus from the app window.
    ///
    /// SAFETY (for callers): only Windows calls it, with the arguments of a real message.
    #[allow(unsafe_code)]
    unsafe extern "system" fn popup_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_MOUSEACTIVATE {
            return MA_NOACTIVATE as LRESULT;
        }
        // SAFETY: forwards the arguments Windows gave this procedure, unchanged.
        #[allow(unsafe_code)]
        unsafe {
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    /// The popup and what it needs to follow its owner.
    struct Popup {
        owner: HWND,
        window: HWND,
        area: Area,
        visible: bool,
        shown: bool,
        /// Last placement applied: left, top, width, height in screen pixels.
        placed: Option<(i32, i32, i32, i32)>,
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Where `area` (logical pixels in the owner's client area) lands on screen, clipped to the
    /// client area; `None` when nothing of it is on screen.
    pub(crate) fn screen_rect(owner: HWND, area: Area) -> Option<(i32, i32, i32, i32)> {
        let mut origin = POINT { x: 0, y: 0 };
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: FFI calls with valid out-pointers; a dead `owner` just makes them fail.
        #[allow(unsafe_code)]
        let ok = unsafe {
            ClientToScreen(owner, &raw mut origin) != 0
                && GetClientRect(owner, &raw mut client) != 0
        };
        if !ok {
            return None;
        }
        place(
            (origin.x, origin.y),
            (client.right.max(0), client.bottom.max(0)),
            area,
        )
    }

    impl Popup {
        /// Moves, sizes, shows or hides the popup to match the owner, and tells the webview its
        /// new size. Returns false when the owner or the popup is gone.
        fn follow(&mut self, webview: &WebView) -> bool {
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
                let _ = webview.set_bounds(Rect {
                    position: PhysicalPosition::new(0, 0).into(),
                    size: PhysicalSize::new(width.unsigned_abs(), height.unsigned_abs()).into(),
                });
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

    impl Worker {
        pub fn start(window: &Window, area: Area, document: String) -> Result<Self, String> {
            let RawWindowHandle::Win32(win32) = HasWindowHandle::window_handle(window)
                .map_err(|error| error.to_string())?
                .as_raw()
            else {
                return Err("the window is not a Win32 window".to_owned());
            };
            let owner = win32.hwnd;
            let (commands, inbox) = channel();
            let thread = Arc::new(AtomicU32::new(0));
            let status = Arc::new(Mutex::new(Status::Creating));
            let (thread_id, thread_status) = (Arc::clone(&thread), Arc::clone(&status));
            std::thread::Builder::new()
                .name("html-preview".to_owned())
                .spawn(move || run(owner, area, &document, &inbox, &thread_id, &thread_status))
                .map_err(|error| error.to_string())?;
            Ok(Self {
                commands,
                thread,
                status,
            })
        }

        pub fn status(&self) -> Status {
            self.status
                .lock()
                .map_or_else(|_| Status::Failed("worker lost".to_owned()), |s| s.clone())
        }

        fn send(&self, command: Command) {
            if self.commands.send(command).is_ok() {
                wake(self.thread.load(Ordering::Acquire));
            }
        }

        pub fn load(&self, document: String) {
            self.send(Command::Load(document));
        }

        pub fn set_bounds(&self, area: Area) {
            self.send(Command::Bounds(area));
        }

        pub fn set_visible(&self, visible: bool) {
            self.send(Command::Visible(visible));
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            self.send(Command::Quit);
        }
    }

    /// Wakes the worker's message loop. A thread that has not made its queue yet reads as 0.
    pub(crate) fn wake(thread: u32) {
        if thread != 0 {
            // SAFETY: plain FFI call with integer arguments; a stale thread id just fails.
            #[allow(unsafe_code)]
            unsafe {
                PostThreadMessageW(thread, WM_APP, 0, 0);
            }
        }
    }

    /// Creates the hidden popup, owned by `owner`, at the area's place on screen.
    pub(crate) fn create_popup(owner: HWND, area: Area) -> Result<HWND, String> {
        let class = wide("DiskAtlasHtmlPreview");
        let (x, y, width, height) = screen_rect(owner, area).unwrap_or((0, 0, 1, 1));
        // SAFETY: FFI. `class` outlives both calls; registering twice fails harmlessly with
        // "class exists"; the window procedure is a plain function; `owner` is GPUI's live window.
        #[allow(unsafe_code)]
        let popup = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let mut class_info: WNDCLASSW = std::mem::zeroed();
            class_info.lpfnWndProc = Some(popup_proc);
            class_info.hInstance = instance;
            class_info.lpszClassName = class.as_ptr();
            RegisterClassW(&raw const class_info);
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                x,
                y,
                width,
                height,
                owner,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if popup.is_null() {
            Err("the preview window could not be created".to_owned())
        } else {
            Ok(popup)
        }
    }

    fn run(
        owner: NonZeroIsize,
        area: Area,
        document: &str,
        inbox: &Receiver<Command>,
        thread: &AtomicU32,
        status: &Mutex<Status>,
    ) {
        // SAFETY: FFI calls on this thread's own message queue; `msg` is a valid out-pointer.
        #[allow(unsafe_code)]
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Make the queue before anyone is told where to post.
            PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            thread.store(GetCurrentThreadId(), Ordering::Release);
        }
        let owner = owner.get() as HWND;
        let window = match create_popup(owner, area) {
            Ok(window) => window,
            Err(error) => {
                tracing::warn!(%error, "the HTML preview window could not be created");
                set(status, Status::Failed(error));
                return;
            }
        };
        let Some(handle) = NonZeroIsize::new(window as isize) else {
            return;
        };
        let (_, _, width, height) = screen_rect(owner, area).unwrap_or((0, 0, 1, 1));
        let built = WebViewBuilder::new()
            .with_bounds(Rect {
                position: PhysicalPosition::new(0, 0).into(),
                size: PhysicalSize::new(width.unsigned_abs(), height.unsigned_abs()).into(),
            })
            .with_html(document)
            .with_navigation_handler(|url| html::allow_navigation(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .build_as_child(&Handle(handle));
        let webview = match built {
            Ok(webview) => webview,
            Err(error) => {
                tracing::warn!(%error, "the HTML preview webview could not be created");
                set(status, Status::Failed(error.to_string()));
                destroy(window);
                return;
            }
        };
        set(status, Status::Ready);
        let mut popup = Popup {
            owner,
            window,
            area,
            visible: true,
            shown: false,
            placed: None,
        };
        // SAFETY: a thread timer (no window, no callback) posts `WM_TIMER` to this queue.
        #[allow(unsafe_code)]
        let timer = unsafe { SetTimer(std::ptr::null_mut(), 0, FOLLOW_MS, None) };
        // Commands sent while the webview was being built were posted into its message loop and
        // dropped there; the channel kept them.
        let mut running = drain(&webview, inbox, &mut popup, timer) && popup.follow(&webview);
        // SAFETY: as above; `msg` is filled by `GetMessageW` before it is read.
        #[allow(unsafe_code)]
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while running && GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.hwnd.is_null() && (msg.message == WM_APP || msg.message == WM_TIMER) {
                    running = drain(&webview, inbox, &mut popup, timer) && popup.follow(&webview);
                } else {
                    TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                }
            }
        }
        drop(webview);
        destroy(window);
    }

    pub(crate) fn destroy(window: HWND) {
        // SAFETY: destroys the popup on the thread that created it; a dead handle just fails.
        #[allow(unsafe_code)]
        unsafe {
            DestroyWindow(window);
        }
    }

    fn set(status: &Mutex<Status>, value: Status) {
        if let Ok(mut held) = status.lock() {
            *held = value;
        }
    }

    /// Applies every waiting command; false once told to quit (or the pane is gone).
    fn drain(
        webview: &WebView,
        inbox: &Receiver<Command>,
        popup: &mut Popup,
        timer: usize,
    ) -> bool {
        loop {
            match inbox.try_recv() {
                Ok(Command::Load(document)) => {
                    let _ = webview.load_html(&document);
                }
                Ok(Command::Bounds(area)) => popup.area = area,
                Ok(Command::Visible(visible)) => {
                    popup.visible = visible;
                    let every = if visible { FOLLOW_MS } else { IDLE_MS };
                    // SAFETY: re-arms the same thread timer with the other period.
                    #[allow(unsafe_code)]
                    unsafe {
                        SetTimer(std::ptr::null_mut(), timer, every, None);
                    }
                }
                Ok(Command::Quit) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use gpui::Window;

    use super::{Area, Status};

    /// No webview backend is wired up here yet; the preview shows the source instead.
    pub struct Worker;

    impl Worker {
        pub fn start(_: &Window, _: Area, _: String) -> Result<Self, String> {
            Err("the page view is not available on this system yet".to_owned())
        }

        pub fn status(&self) -> Status {
            Status::Ready
        }

        pub fn load(&self, _: String) {}

        pub fn set_bounds(&self, _: Area) {}

        pub fn set_visible(&self, _: bool) {}
    }
}

/// Where `area` (logical pixels in the owner's client area) lands on screen, given the screen
/// position of the client area's corner and its size in pixels: `(left, top, width, height)`,
/// clipped to the client area, or `None` when nothing of it is inside.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn place(
    origin: (i32, i32),
    client: (i32, i32),
    area: Area,
) -> Option<(i32, i32, i32, i32)> {
    // Float to int `as` saturates, so absurd areas cannot overflow.
    let scaled = |value: f64| (value * area.scale).round() as i32;
    let left = origin.0.saturating_add(scaled(area.x));
    let top = origin.1.saturating_add(scaled(area.y));
    let right = left.saturating_add(scaled(area.width));
    let bottom = top.saturating_add(scaled(area.height));
    let left = left.max(origin.0);
    let top = top.max(origin.1);
    let right = right.min(origin.0.saturating_add(client.0));
    let bottom = bottom.min(origin.1.saturating_add(client.1));
    (right > left && bottom > top).then_some((left, top, right - left, bottom - top))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f64, y: f64, width: f64, height: f64, scale: f64) -> Area {
        Area {
            x,
            y,
            width,
            height,
            scale,
        }
    }

    #[test]
    fn the_popup_lands_at_the_scaled_area_on_screen() {
        let placed = place((100, 50), (1000, 800), area(10.0, 20.0, 300.0, 200.0, 1.5));
        assert_eq!(placed, Some((115, 80, 450, 300)));
    }

    #[test]
    fn a_window_shrunk_under_the_page_clips_it_and_then_hides_it() {
        let clipped = place((0, 0), (400, 300), area(0.0, 100.0, 800.0, 600.0, 1.0));
        assert_eq!(clipped, Some((0, 100, 400, 200)));
        let gone = place((0, 0), (400, 300), area(0.0, 300.0, 800.0, 600.0, 1.0));
        assert_eq!(gone, None);
        assert_eq!(place((0, 0), (0, 0), area(0.0, 0.0, 10.0, 10.0, 1.0)), None);
    }

    #[test]
    fn absurd_areas_do_not_overflow() {
        let huge = area(1e300, -1e300, 1e300, 1e300, 1e10);
        assert_eq!(place((i32::MAX - 5, i32::MAX - 5), (100, 100), huge), None);
        let wide = area(-1e300, -1e300, 1e300, 1e300, 1.0);
        let _ = place((0, 0), (100, 100), wide);
    }
}
