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

//! Moving, hiding and finding real windows while a tab is dragged between them (Y4 U2): the
//! window that follows the pointer is a main window of the app, not a drawing of one.
//!
//! The pointer's window keeps the mouse capture for the whole drag, so nothing here may take the
//! foreground: a floating window is shown and moved with `SWP_NOACTIVATE`, and is marked
//! `WS_EX_NOACTIVATE` until the drag ends. A window is hidden with DWM's cloak, which keeps it
//! visible to the system (it goes on painting, and a capturing window keeps the capture) while
//! nothing of it is on screen.
//!
//! The calls that move, size or restyle a window send it messages that GPUI answers by borrowing
//! the app: they must be made from a task, never inside an event or an update.
//!
//! All positions are physical screen pixels.
//!
//! - Windows: all of it. - macOS and Linux: not done ([`supported`] is false and a tab stays in
//!   its window until the release, which makes it a window or moves it to another one).

use gpui::Window;

use crate::state::tab_drag::Rect;

/// A window handle as a plain number, kept between frames.
pub type Handle = isize;

/// Whether a real window can follow the pointer here.
pub const fn supported() -> bool {
    cfg!(windows)
}

/// The native handle of `window`; `None` when the platform has none to give. Reads only, so it is
/// safe inside the window's own update.
pub fn handle_of(window: &Window) -> Option<Handle> {
    // GPUI's test windows panic when asked for a native handle (as in `keep_on_top`).
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    return windows::handle_of(window);
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// Whether a mouse button that could be dragging is still held. `true` where it cannot be asked.
pub fn button_down() -> bool {
    #[cfg(windows)]
    return windows::button_down();
    #[cfg(not(windows))]
    true
}

/// Where a window is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The window's rectangle.
    pub window: Rect,
    /// The client area's top left.
    pub client: (i32, i32),
    /// The client area's width and height.
    pub size: (i32, i32),
    /// Physical pixels per logical pixel on the window's monitor.
    pub scale: f32,
    pub maximized: bool,
}

impl Frame {
    /// The screen point in the window's own logical pixels.
    pub fn local(&self, at: (i32, i32)) -> (f32, f32) {
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        (
            at.0.saturating_sub(self.client.0) as f32 / scale,
            at.1.saturating_sub(self.client.1) as f32 / scale,
        )
    }
}

/// The pointer's place on screen.
pub fn cursor() -> Option<(i32, i32)> {
    #[cfg(windows)]
    return windows::cursor();
    #[cfg(not(windows))]
    None
}

/// Where `handle` is; `None` when the window has gone.
pub fn frame(handle: Handle) -> Option<Frame> {
    #[cfg(windows)]
    return windows::frame(handle);
    #[cfg(not(windows))]
    {
        let _ = handle;
        None
    }
}

/// The size `handle` goes back to when it is restored from maximized.
pub fn restored_size(handle: Handle) -> Option<(i32, i32)> {
    #[cfg(windows)]
    return windows::restored_size(handle);
    #[cfg(not(windows))]
    {
        let _ = handle;
        None
    }
}

/// Hides `handle` from the screen (`on`) or shows it again, without hiding the window from the
/// system. `false` when the system would not.
pub fn cloak(handle: Handle, on: bool) -> bool {
    #[cfg(windows)]
    return windows::cloak(handle, on);
    #[cfg(not(windows))]
    {
        let _ = (handle, on);
        false
    }
}

/// Shows `handle` above every other window with its window rectangle `rect` (left, top, width,
/// height), never activating it. For a window that follows the pointer.
pub fn float(handle: Handle, rect: Rect) {
    #[cfg(windows)]
    windows::float(handle, rect);
    #[cfg(not(windows))]
    let _ = (handle, rect);
}

/// Moves `handle`'s window rectangle to `(x, y)`, keeping its size, order and focus.
pub fn move_to(handle: Handle, x: i32, y: i32) {
    #[cfg(windows)]
    windows::move_to(handle, x, y);
    #[cfg(not(windows))]
    let _ = (handle, x, y);
}

/// A floating window becomes an ordinary one: it may be activated again and goes back among the
/// other windows, or stays above them when the user keeps windows on top.
pub fn settle(handle: Handle, on_top: bool) {
    #[cfg(windows)]
    windows::settle(handle, on_top);
    #[cfg(not(windows))]
    let _ = (handle, on_top);
}

/// Takes a maximized window out of maximized without activating it.
pub fn unmaximize(handle: Handle) {
    #[cfg(windows)]
    windows::unmaximize(handle);
    #[cfg(not(windows))]
    let _ = handle;
}

/// Maximizes `handle` again (Esc, after [`unmaximize`]).
pub fn maximize(handle: Handle) {
    #[cfg(windows)]
    windows::maximize(handle);
    #[cfg(not(windows))]
    let _ = handle;
}

/// The topmost window at the screen point, passing over those in `skip`, hidden, cloaked,
/// minimized and click-through ones; `None` on the bare desktop or where the system cannot say.
pub fn top_window_at(at: (i32, i32), skip: &[Handle]) -> Option<Handle> {
    #[cfg(windows)]
    return windows::top_window_at(at, skip);
    #[cfg(not(windows))]
    {
        let _ = (at, skip);
        None
    }
}

/// An empty, click-through window above all others with nothing of its own to draw: the place a
/// [`Thumbnail`] is shown while one window grows out of a tab or shrinks into it. Made and
/// destroyed on the UI thread; gone when dropped.
pub struct Stage(Handle);

impl Stage {
    /// A stage, not yet shown.
    pub fn new() -> Option<Self> {
        #[cfg(windows)]
        return windows::make_stage().map(Self);
        #[cfg(not(windows))]
        None
    }

    pub fn handle(&self) -> Handle {
        self.0
    }

    /// Shows it over `rect` of the screen without activating it.
    pub fn show(&self, rect: Rect) {
        #[cfg(windows)]
        windows::show_stage(self.0, rect);
        #[cfg(not(windows))]
        let _ = (self.0, rect);
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        #[cfg(windows)]
        windows::destroy_stage(self.0);
    }
}

/// A live, scaled picture of one window drawn over another (DWM's thumbnail). Gone when dropped.
pub struct Thumbnail(isize);

impl Thumbnail {
    /// A picture of `source` over `dest`, shown once [`Thumbnail::place`] is called.
    pub fn new(dest: Handle, source: Handle) -> Option<Self> {
        #[cfg(windows)]
        return windows::register(dest, source).map(Self);
        #[cfg(not(windows))]
        {
            let _ = (dest, source);
            None
        }
    }

    /// Draws it into `rect` (left, top, right, bottom, in `dest`'s client pixels) at `opacity`.
    pub fn place(&self, rect: (i32, i32, i32, i32), opacity: u8) -> bool {
        #[cfg(windows)]
        return windows::place_thumbnail(self.0, rect, opacity);
        #[cfg(not(windows))]
        {
            let _ = (self.0, rect, opacity);
            false
        }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        #[cfg(windows)]
        windows::unregister(self.0);
    }
}

#[cfg(windows)]
mod windows {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
        DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_CLOAK, DWMWA_CLOAKED,
        DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute, DwmRegisterThumbnail,
        DwmSetWindowAttribute, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    };
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_HWNDNEXT, GWL_EXSTYLE, GetClientRect, GetCursorPos,
        GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect,
        HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, IsZoomed, SW_MAXIMIZE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOWPLACEMENT, WS_EX_NOACTIVATE,
        WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use super::{Frame, Handle, Rect};

    /// More top-level windows than this are not looked through: the walk always ends.
    const WALK_LIMIT: usize = 4096;

    const NONE: RECT = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    pub(super) fn handle_of(window: &Window) -> Option<Handle> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get())
    }

    #[allow(unsafe_code)]
    pub(super) fn button_down() -> bool {
        // SAFETY: takes a documented key code and returns a state word; no pointers. Either
        // button counts, so swapped buttons need no asking.
        let (left, right) = unsafe {
            (
                GetAsyncKeyState(i32::from(VK_LBUTTON)),
                GetAsyncKeyState(i32::from(VK_RBUTTON)),
            )
        };
        // The high bit: held now.
        left < 0 || right < 0
    }

    #[allow(unsafe_code)]
    pub(super) fn make_stage() -> Option<Handle> {
        // The system's own static-control class: its window procedure is the system's, so no
        // message reaches the app, and a window with no redirection bitmap draws nothing.
        let class: [u16; 7] = [0x53, 0x54, 0x41, 0x54, 0x49, 0x43, 0];
        // SAFETY: `class` is a live, NUL-terminated UTF-16 string ("STATIC") for the length of
        // the call; the title, parent, menu, instance and parameter are null, which the call
        // allows for a pop-up of a system class. The window belongs to this (the UI) thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST
                    | WS_EX_TRANSPARENT,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        (!hwnd.is_null()).then_some(hwnd as isize)
    }

    pub(super) fn show_stage(handle: Handle, rect: Rect) {
        position(
            handle as HWND,
            HWND_TOPMOST,
            rect,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    #[allow(unsafe_code)]
    pub(super) fn destroy_stage(handle: Handle) {
        // SAFETY: `handle` is the window `make_stage` made on this thread, destroyed once, by
        // its owner's `Drop`.
        unsafe { DestroyWindow(handle as HWND) };
    }

    #[allow(unsafe_code)]
    pub(super) fn cursor() -> Option<(i32, i32)> {
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: `at` is a live, writable POINT for the length of the call, which keeps no
        // pointer to it.
        let ok = unsafe { GetCursorPos(&mut at) };
        (ok != 0).then_some((at.x, at.y))
    }

    #[allow(unsafe_code)]
    pub(super) fn frame(handle: Handle) -> Option<Frame> {
        let hwnd = handle as HWND;
        let (mut window, mut client) = (NONE, NONE);
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: every out-pointer is a live local of the type the call documents, none kept
        // after it returns. A window that has gone makes the calls fail with 0, which is
        // checked; `GetDpiForWindow` and `IsZoomed` take only the handle.
        unsafe {
            if IsWindow(hwnd) == 0
                || GetWindowRect(hwnd, &mut window) == 0
                || GetClientRect(hwnd, &mut client) == 0
                || ClientToScreen(hwnd, &mut origin) == 0
            {
                return None;
            }
            let dpi = GetDpiForWindow(hwnd);
            Some(Frame {
                window: (
                    window.left,
                    window.top,
                    window.right.saturating_sub(window.left),
                    window.bottom.saturating_sub(window.top),
                ),
                client: (origin.x, origin.y),
                size: (client.right, client.bottom),
                scale: if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 },
                maximized: IsZoomed(hwnd) != 0,
            })
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn restored_size(handle: Handle) -> Option<(i32, i32)> {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            flags: 0,
            showCmd: 0,
            ptMinPosition: POINT { x: 0, y: 0 },
            ptMaxPosition: POINT { x: 0, y: 0 },
            rcNormalPosition: NONE,
        };
        // SAFETY: `placement` is a live local with its documented length set; the call writes
        // into it only, and fails with 0 for a window that has gone.
        let ok = unsafe { GetWindowPlacement(handle as HWND, &mut placement) };
        let rect = placement.rcNormalPosition;
        (ok != 0).then(|| {
            (
                rect.right.saturating_sub(rect.left),
                rect.bottom.saturating_sub(rect.top),
            )
        })
    }

    #[allow(unsafe_code)]
    pub(super) fn cloak(handle: Handle, on: bool) -> bool {
        let value = i32::from(on);
        // SAFETY: `value` is a BOOL that lives through the call and its size is passed with it,
        // as DWMWA_CLOAK documents; the call keeps no pointer. A window that has gone makes it
        // return a failure code.
        let result = unsafe {
            DwmSetWindowAttribute(
                handle as HWND,
                DWMWA_CLOAK as u32,
                std::ptr::from_ref(&value).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        };
        if result < 0 {
            tracing::warn!(result, on, "cannot cloak a window");
        }
        result >= 0
    }

    #[allow(unsafe_code)]
    fn set_style(hwnd: HWND, no_activate: bool) {
        // SAFETY: reading and writing the extended style of one's own window takes no pointer;
        // the value written is the one read with one flag bit set or cleared. A window that has
        // gone makes both return 0.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if style == 0 {
                return;
            }
            let flag = WS_EX_NOACTIVATE as isize;
            let next = if no_activate {
                style | flag
            } else {
                style & !flag
            };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }

    #[allow(unsafe_code)]
    fn position(hwnd: HWND, after: HWND, rect: Rect, flags: u32) {
        // SAFETY: `hwnd` names a window of this app, used on the UI thread that owns it; `after`
        // is null or a documented sentinel; the rest are plain integers. No pointer outlives the
        // call, and a window that has gone makes it return 0.
        let ok = unsafe { SetWindowPos(hwnd, after, rect.0, rect.1, rect.2, rect.3, flags) };
        if ok == 0 {
            tracing::warn!("SetWindowPos failed for a dragged window");
        }
    }

    pub(super) fn float(handle: Handle, rect: Rect) {
        let hwnd = handle as HWND;
        set_style(hwnd, true);
        position(hwnd, HWND_TOPMOST, rect, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

    pub(super) fn move_to(handle: Handle, x: i32, y: i32) {
        position(
            handle as HWND,
            std::ptr::null_mut(),
            (x, y, 0, 0),
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }

    pub(super) fn settle(handle: Handle, on_top: bool) {
        let hwnd = handle as HWND;
        set_style(hwnd, false);
        let after = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        position(
            hwnd,
            after,
            (0, 0, 0, 0),
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    #[allow(unsafe_code)]
    pub(super) fn unmaximize(handle: Handle) {
        // SAFETY: takes the handle and a documented show command; no pointers. The return value
        // is the earlier visibility, not an error.
        unsafe { ShowWindow(handle as HWND, SW_SHOWNOACTIVATE) };
    }

    #[allow(unsafe_code)]
    pub(super) fn maximize(handle: Handle) {
        // SAFETY: as in `unmaximize`.
        unsafe { ShowWindow(handle as HWND, SW_MAXIMIZE) };
    }

    #[allow(unsafe_code)]
    pub(super) fn top_window_at(at: (i32, i32), skip: &[Handle]) -> Option<Handle> {
        // SAFETY: a null parent asks for the topmost top-level window; the result is a handle or
        // null and no pointer is involved.
        let mut next = unsafe { GetTopWindow(std::ptr::null_mut()) };
        for _ in 0..WALK_LIMIT {
            if next.is_null() {
                break;
            }
            let hwnd = next;
            // SAFETY: `hwnd` came from the walk; a window that goes meanwhile makes the call
            // return null, which ends it. Handles and a documented relation only.
            next = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
            if skip.contains(&(hwnd as isize)) || !shows_at(hwnd, at) {
                continue;
            }
            return Some(hwnd as isize);
        }
        None
    }

    /// Whether `hwnd` is on screen, takes the pointer and covers the point.
    #[allow(unsafe_code)]
    fn shows_at(hwnd: HWND, at: (i32, i32)) -> bool {
        let mut rect = NONE;
        let mut cloaked = 0u32;
        // SAFETY: the calls take the handle, and where they write, a live local of the type and
        // size the call or attribute documents (a RECT, a DWORD); nothing is kept. A window that
        // has gone makes them report failure, read as "not there".
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return false;
            }
            if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TRANSPARENT as isize != 0 {
                return false;
            }
            // The visible frame: the window rectangle has an invisible resize border around it.
            let framed = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                std::ptr::from_mut(&mut rect).cast(),
                std::mem::size_of::<RECT>() as u32,
            ) >= 0;
            if !framed && GetWindowRect(hwnd, &mut rect) == 0 {
                return false;
            }
            if at.0 < rect.left || at.0 >= rect.right || at.1 < rect.top || at.1 >= rect.bottom {
                return false;
            }
            let read = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                std::ptr::from_mut(&mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            read < 0 || cloaked == 0
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn register(dest: Handle, source: Handle) -> Option<isize> {
        let mut id = 0isize;
        // SAFETY: `id` is a live local the call writes the thumbnail handle into; both windows
        // are handles, and a window that has gone makes the call return a failure code.
        let result = unsafe { DwmRegisterThumbnail(dest as HWND, source as HWND, &mut id) };
        if result < 0 {
            tracing::warn!(result, "cannot picture a window over another");
            return None;
        }
        Some(id)
    }

    #[allow(unsafe_code)]
    pub(super) fn place_thumbnail(id: isize, rect: (i32, i32, i32, i32), opacity: u8) -> bool {
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: rect.0,
                top: rect.1,
                right: rect.2,
                bottom: rect.3,
            },
            rcSource: NONE,
            opacity,
            fVisible: 1,
            fSourceClientAreaOnly: 1,
        };
        // SAFETY: `id` came from `DwmRegisterThumbnail` and is unregistered only by the one
        // `Drop` of its owner; `properties` lives through the call, which keeps no pointer.
        let result = unsafe { DwmUpdateThumbnailProperties(id, &properties) };
        result >= 0
    }

    #[allow(unsafe_code)]
    pub(super) fn unregister(id: isize) {
        // SAFETY: `id` came from `DwmRegisterThumbnail` and this is its owner's only release.
        // Were the destination window gone already, DWM has released it and returns a failure
        // code, which is ignored.
        unsafe { DwmUnregisterThumbnail(id) };
    }
}
