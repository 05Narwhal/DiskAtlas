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

//! The window that follows the pointer while a tab is dragged out of its window (Y2 T3).
//!
//! GPUI 0.2.2 can neither draw outside a window nor move one after it is made, so the lifted tab
//! becomes a small borderless pop-up (made by `components::tab_ghost`) that this module turns into
//! a non-activating, topmost window and moves by its native handle.
//!
//! The pop-up must never take the foreground: the drag's moves keep arriving only because the
//! window the press began in holds the mouse capture, and the system honours a capture only for
//! the foreground window. So the window is made hidden (`show: false`), marked
//! `WS_EX_NOACTIVATE` before it is first shown, and shown by `SetWindowPos` with `SWP_NOACTIVATE`.
//!
//! - Windows: all of it. - macOS and Linux: not done ([`supported`] is false and the tab behaves as
//!   in Y1: it stays in its window and is made a window on release).

use gpui::Window;

/// A window handle as a plain number, kept by the strip between frames.
pub type Handle = isize;

/// Whether the platform can make and move such a window.
pub const fn supported() -> bool {
    cfg!(windows)
}

/// The native handle of `window`; `None` when the platform has none to give. Reads only, so it is
/// safe inside the window's own update (see [`prepare`]).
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

/// Marks the window a tool window that never activates, without a window edge, and gives it
/// `size` (physical pixels): GPUI leaves a window made hidden at a default size. The system sends
/// the window messages for these (style, size) and GPUI handles them by borrowing the window, so
/// call this after the update that gave out the handle has returned, never inside it.
pub fn prepare(handle: Handle, size: (i32, i32)) {
    #[cfg(windows)]
    windows::prepare(handle, size);
    #[cfg(not(windows))]
    let _ = (handle, size);
}

/// Puts the window's top left at the screen point `(x, y)` (physical pixels), above every other
/// window, without activating it; `show` also makes it visible.
pub fn place(handle: Handle, x: i32, y: i32, show: bool) {
    #[cfg(windows)]
    windows::place(handle, x, y, show);
    #[cfg(not(windows))]
    let _ = (handle, x, y, show);
}

/// Hides the window (it is kept, to show again).
pub fn hide(handle: Handle) {
    #[cfg(windows)]
    windows::hide(handle);
    #[cfg(not(windows))]
    let _ = handle;
}

#[cfg(windows)]
mod windows {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_WINDOWEDGE,
    };

    pub(super) fn handle_of(window: &Window) -> Option<super::Handle> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get())
    }

    #[allow(unsafe_code)]
    pub(super) fn prepare(handle: super::Handle, size: (i32, i32)) {
        let hwnd = handle as HWND;
        // SAFETY: `handle` is the native handle of a window GPUI made and the strip keeps open
        // for the drag, taken by `handle_of`, and this runs on the UI thread that owns it; were
        // the window gone, the calls fail and return 0. Reading and writing the extended style
        // of one's own window takes no pointer; the written value is the old one with flag bits
        // added and one removed. `SetWindowPos` with SWP_NOMOVE, SWP_NOZORDER and SWP_NOACTIVATE
        // ignores the position and order arguments and keeps the focus where it is, so the zeros
        // and the null insert-after are unused; the size is two plain integers. The window is
        // not yet visible (it was opened with `show: false`).
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            // Topmost is not set here: only `SetWindowPos` with `HWND_TOPMOST` does that (`place`).
            let flags = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (style | flags) & !(WS_EX_WINDOWEDGE as isize),
            );
            let ok = SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                size.0,
                size.1,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if ok == 0 {
                tracing::warn!("SetWindowPos failed; the dragged tab's window keeps its size");
            }
        }
        no_frame(hwnd);
    }

    /// DWM draws a hairline border and rounds the corners of every top-level window; the ghost is
    /// a transparent rectangle with its own drawn plate, so both would show as a frame around it.
    #[allow(unsafe_code)]
    fn no_frame(hwnd: HWND) {
        // DWMWA_WINDOW_CORNER_PREFERENCE and DWMWA_BORDER_COLOR (Windows 11); an older system
        // answers with an error code, which is ignored: it has neither.
        const CORNER_PREFERENCE: u32 = 33;
        const BORDER_COLOR: u32 = 34;
        const DO_NOT_ROUND: u32 = 1;
        const COLOR_NONE: u32 = 0xFFFF_FFFE;
        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: HWND,
                attribute: u32,
                value: *const core::ffi::c_void,
                size: u32,
            ) -> i32;
        }
        let set = |attribute: u32, value: &u32| {
            // SAFETY: `hwnd` is the live window `prepare` was given, on the UI thread that owns
            // it. `value` points at a `u32` that lives through the call and `size` is its size,
            // as the attribute documents (a DWORD); the call keeps no pointer after returning.
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    attribute,
                    std::ptr::from_ref(value).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
            }
        };
        set(CORNER_PREFERENCE, &DO_NOT_ROUND);
        set(BORDER_COLOR, &COLOR_NONE);
    }

    #[allow(unsafe_code)]
    pub(super) fn place(handle: super::Handle, x: i32, y: i32, show: bool) {
        let hwnd = handle as HWND;
        let flags = SWP_NOSIZE | SWP_NOACTIVATE | if show { SWP_SHOWWINDOW } else { 0 };
        // SAFETY: `handle` came from `handle_of` for a window GPUI made, and every call runs on
        // the UI thread that owns it. The strip calls this only while it still holds that window
        // (it checks, in the same task, right before the call), so the handle has not gone and
        // been reused; were it gone anyway, `SetWindowPos` fails and returns 0. `HWND_TOPMOST` is a documented
        // sentinel. The size arguments are ignored (SWP_NOSIZE) and no pointer outlives the call.
        let ok = unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, flags) };
        if ok == 0 {
            tracing::warn!("SetWindowPos failed; the dragged tab's window did not move");
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn hide(handle: super::Handle) {
        let hwnd = handle as HWND;
        // SAFETY: as in `place` (the strip checks it still holds the window, or hides it in the
        // task that then removes it); SWP_NOMOVE, SWP_NOSIZE and SWP_NOZORDER make the position, size
        // and order arguments ignored, so the zeros and the null insert-after are unused.
        let ok = unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if ok == 0 {
            tracing::warn!("SetWindowPos failed; the dragged tab's window stays shown");
        }
    }
}
