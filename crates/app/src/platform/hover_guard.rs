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

//! Hover that ends when the pointer leaves the window (X5 L1, item 19).
//!
//! GPUI 0.2.2 on Windows and Linux never sends a "mouse exited" event: when the pointer leaves
//! the window it only flips `Window::is_window_hovered` and redraws. Every hover decision
//! (`.hover()` styles, `on_hover` listeners, tooltips) reads the hit test of the *last known*
//! pointer position, so whatever was under the pointer on its way out, typically the red close
//! button at the window's top edge, stays hovered until the pointer comes back. Moving fast makes
//! the last position inside the window a button, which is why it shows only after a quick exit.
//!
//! The fix is made once per window instead of in each widget: when the window is no longer
//! hovered, one pointer move to a point far outside the window is posted to it (`WM_MOUSEMOVE`
//! with a position no client area reaches), so GPUI's own input path empties the hit test and
//! every `on_hover` listener, ours and its own, sees `false`. The next real move brings the
//! position back. Windows only; Linux keeps the old behaviour (X5 L1 notes).

use gpui::{App, Window};

/// A position no window reaches (it fits the 16 bits a mouse message carries).
const OUTSIDE: f32 = -20_000.0;

/// Whether `window` needs its hover cleared: the system says the pointer is elsewhere while GPUI
/// still holds a position inside. Pure, so it can be checked without a window.
pub fn needs_clearing(hovered: bool, last_x: f32, dragging: bool) -> bool {
    !hovered && !dragging && last_x > OUTSIDE / 2.0
}

/// Call from the root view's `render`: posts the clearing move when the pointer has left. Costs
/// two reads while the pointer is in the window.
pub fn clear_on_leave(window: &mut Window, cx: &mut App) {
    if !cfg!(windows) || cfg!(test) {
        return;
    }
    let position = window.mouse_position();
    if !needs_clearing(
        window.is_window_hovered(),
        f32::from(position.x),
        cx.has_active_drag(),
    ) {
        return;
    }
    #[cfg(windows)]
    post_outside_move(window);
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn post_outside_move(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEMOVE};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd: HWND = win32.hwnd.get() as HWND;
    // MAKELPARAM(x, y): two signed 16-bit coordinates.
    let coordinate = OUTSIDE as i16 as u16 as usize;
    let lparam = (coordinate | (coordinate << 16)) as isize;
    // SAFETY: `hwnd` is the live top-level window GPUI owns for `window`, read from its window
    // handle during this call on the UI thread. `PostMessageW` only queues a message to it; a
    // window destroyed meanwhile makes the call fail, which is ignored.
    unsafe {
        PostMessageW(hwnd, WM_MOUSEMOVE, 0, lparam);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_once_after_the_pointer_left() {
        assert!(needs_clearing(false, 640.0, false));
        // Already cleared: the position is outside, nothing more to do.
        assert!(!needs_clearing(false, OUTSIDE, false));
        // Inside the window, or a drag in progress: leave it alone.
        assert!(!needs_clearing(true, 640.0, false));
        assert!(!needs_clearing(false, 640.0, true));
    }
}
