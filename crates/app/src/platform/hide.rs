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

//! Hiding a window before GPUI tears it down (spec x1 §2.2).
//!
//! GPUI 0.2.2 on Windows removes a window from the app first and calls `DestroyWindow` a moment
//! later. Everything the system sends during `DestroyWindow` (deactivation, focus, mouse leave)
//! then reaches a window the app no longer has, and GPUI logs `window not found` for it. When the
//! system destroys the window itself (Alt+F4, the caption's close button), GPUI's teardown runs
//! afterwards on a handle already gone: `RevokeDragDrop` fails with `DRAGDROP_E_INVALIDHWND` and
//! `DestroyWindow` with `ERROR_INVALID_WINDOW_HANDLE`.
//!
//! The app therefore closes every window itself (`aux_window::close_window`, the system's close
//! is refused and routed there) and hides it first, while GPUI still knows it, so the
//! deactivation is handled normally and `DestroyWindow` later meets a hidden, inactive window.

use gpui::Window;

/// A window's native handle, read inside an update and used just after it.
pub struct Native {
    #[cfg(windows)]
    hwnd: isize,
}

/// The native handle of `window`; `None` off Windows, or when it has none (test windows).
///
/// The handle is valid until GPUI destroys the window, which happens only in a task on this
/// thread: use it in the same synchronous step it was read in, never across an `await`.
pub fn native(window: &Window) -> Option<Native> {
    // GPUI's test windows panic when asked for a native handle.
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    return windows::hwnd(window).map(|hwnd| Native { hwnd });
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

impl Native {
    /// Hides the window at once. Call it outside any update: the system sends the deactivation
    /// synchronously, and GPUI can only deliver it while the app is not borrowed.
    pub fn hide(self) {
        #[cfg(windows)]
        windows::hide(self.hwnd);
    }
}

#[cfg(windows)]
mod windows {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};

    pub(super) fn hwnd(window: &Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get())
    }

    #[allow(unsafe_code)]
    pub(super) fn hide(hwnd: isize) {
        // SAFETY: `hwnd` was read from a GPUI window's handle on this UI thread in the same
        // synchronous step (see `native`); GPUI destroys windows only from a task on this thread,
        // which cannot run before this call returns, so the handle is live and ours. `SW_HIDE` is
        // a documented command; the return value is the previous visibility, not an error.
        unsafe {
            ShowWindow(hwnd as HWND, SW_HIDE);
        }
    }
}
