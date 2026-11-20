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

//! Starting the system's window move from a press that GPUI already delivered as a client click.
//! The breadcrumb's empty part and the path field must stay clickable (a click edits the path),
//! so they are not a caption area; a press that then moves past the drag threshold hands the
//! window to the system instead (X3 items 6 and 21).
//!
//! - Windows: `ReleaseCapture`, then post `WM_NCLBUTTONDOWN` with `HTCAPTION`, which makes the
//!   system run its own move loop while the button is still down. GPUI 0.2.2's
//!   `start_window_move` does nothing on Windows.
//! - Linux: GPUI's `start_window_move`. macOS: the transparent title bar drags natively; no-op.

use gpui::Window;

/// Starts moving `window` with the pointer, which must be held down. A failure is logged, never fatal.
pub fn begin(window: &Window) {
    // GPUI's test windows panic when asked for a native handle (as in `keep_on_top`).
    if cfg!(test) {
        return;
    }
    #[cfg(windows)]
    windows::begin(window);
    #[cfg(target_os = "linux")]
    window.start_window_move();
    #[cfg(target_os = "macos")]
    let _ = window;
}

#[cfg(windows)]
mod windows {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::{HTCAPTION, PostMessageW, WM_NCLBUTTONDOWN};

    #[allow(unsafe_code)]
    pub(super) fn begin(window: &Window) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd: HWND = win32.hwnd.get() as HWND;
        // SAFETY: `hwnd` is the live top-level window GPUI owns for `window`, taken from its
        // window handle during this call on the UI thread. `ReleaseCapture` takes no arguments
        // and only drops this thread's mouse capture, which the system's move loop needs to
        // take. `PostMessageW` only queues a message: the three scalar arguments are plain
        // values (the hit-test code in `wparam`, zero for the unused `lparam`) and no pointer
        // outlives the call. Posting rather than sending keeps the modal move loop out of this
        // event handler, which holds GPUI's app state.
        let posted = unsafe {
            ReleaseCapture();
            PostMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0)
        };
        if posted == 0 {
            tracing::warn!("PostMessageW failed; the window was not moved");
        }
    }
}
