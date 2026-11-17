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

//! The HTML preview: a child webview laid over the preview body (decision X3).
//!
//! The one place Disk Atlas uses a webview. The webview is a native child window, so GPUI cannot
//! draw above it: the pane follows the bounds of an empty GPUI element each frame, and hides
//! itself when its host stops painting it. JavaScript is on; navigation, new windows, downloads
//! and developer tools are off, and the page cannot reach the network until the user loads
//! remote content (`preview::html::wrap`). If the webview cannot be created (WebView2 missing,
//! or a platform without the backend yet), [`HtmlPane::failure`] says so and the host shows the
//! source text instead.
//!
//! **Windows: the webview lives on its own thread.** `wry` creates WebView2 by running a nested
//! message loop, which would run GPUI's queued tasks while the app state is borrowed ("RefCell
//! already borrowed", seen on 2026-11-17). The worker thread owns the `WebView`, runs its own
//! message loop, and takes commands over a channel; the UI thread never waits for it.

use std::sync::Arc;

use gpui::{App, Bounds, Entity, IntoElement, Pixels, Window, canvas, div, prelude::*};

use crate::preview::html;

/// A rectangle in the parent window's logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// What the webview shows, and under which policy.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Page {
    generation: u64,
    remote: bool,
}

/// How far creating the webview has got.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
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
mod imp {
    use std::num::NonZeroIsize;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};

    use gpui::Window;
    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
        TranslateMessage, WM_APP,
    };
    use wry::dpi::{LogicalPosition, LogicalSize};
    use wry::{NewWindowResponse, Rect, WebView, WebViewBuilder};

    use super::{Area, Status};
    use crate::preview::html;

    enum Command {
        Load(String),
        Bounds(Area),
        Visible(bool),
        Quit,
    }

    /// The thread that owns the webview, and the ways to talk to it.
    pub struct Worker {
        commands: Sender<Command>,
        thread: Arc<AtomicU32>,
        status: Arc<Mutex<Status>>,
    }

    /// The parent window's handle, valid for as long as the window lives; the worker is told to
    /// quit when the pane (owned by that window's panel) is dropped.
    struct Parent(NonZeroIsize);

    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
            // SAFETY: the handle is GPUI's live top-level window, taken from `Window` when the
            // worker started; the worker only uses it while building the child webview, and
            // quits before the pane that owns it is dropped with the window.
            #[allow(unsafe_code)]
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    fn rect(area: Area) -> Rect {
        Rect {
            position: LogicalPosition::new(area.x, area.y).into(),
            size: LogicalSize::new(area.width, area.height).into(),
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
            let parent = Parent(win32.hwnd);
            let (commands, inbox) = channel();
            let thread = Arc::new(AtomicU32::new(0));
            let status = Arc::new(Mutex::new(Status::Creating));
            let (thread_id, thread_status) = (Arc::clone(&thread), Arc::clone(&status));
            std::thread::Builder::new()
                .name("html-preview".to_owned())
                .spawn(move || run(&parent, area, &document, &inbox, &thread_id, &thread_status))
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
    fn wake(thread: u32) {
        if thread != 0 {
            // SAFETY: plain FFI call with integer arguments; a stale thread id just fails.
            #[allow(unsafe_code)]
            unsafe {
                PostThreadMessageW(thread, WM_APP, 0, 0);
            }
        }
    }

    fn run(
        parent: &Parent,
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
        let built = WebViewBuilder::new()
            .with_bounds(rect(area))
            .with_html(document)
            .with_navigation_handler(|url| html::allow_navigation(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .build_as_child(parent);
        let webview = match built {
            Ok(webview) => webview,
            Err(error) => {
                tracing::warn!(%error, "the HTML preview webview could not be created");
                set(status, Status::Failed(error.to_string()));
                return;
            }
        };
        set(status, Status::Ready);
        // Commands sent while the webview was being built were posted into its message loop and
        // dropped there; the channel kept them.
        if !drain(&webview, inbox) {
            return;
        }
        // SAFETY: as above; `msg` is filled by `GetMessageW` before it is read.
        #[allow(unsafe_code)]
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_APP && msg.hwnd.is_null() {
                    if !drain(&webview, inbox) {
                        break;
                    }
                } else {
                    TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                }
            }
        }
    }

    fn set(status: &Mutex<Status>, value: Status) {
        if let Ok(mut held) = status.lock() {
            *held = value;
        }
    }

    /// Applies every waiting command; false once told to quit (or the pane is gone).
    fn drain(webview: &WebView, inbox: &Receiver<Command>) -> bool {
        loop {
            match inbox.try_recv() {
                Ok(Command::Load(document)) => {
                    let _ = webview.load_html(&document);
                }
                Ok(Command::Bounds(area)) => {
                    let _ = webview.set_bounds(rect(area));
                }
                Ok(Command::Visible(visible)) => {
                    let _ = webview.set_visible(visible);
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
