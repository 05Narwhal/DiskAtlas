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
//!
//! "Not hovered" is not enough to go by (X6 Z2). On the title bar, which Windows treats as
//! non-client, the new area's `WM_NCMOUSEMOVE` arrives before the old area's `WM_MOUSELEAVE`:
//! GPUI then reports the window as not hovered with the pointer still on it, and tracks nothing
//! that would say when it leaves. So the system is asked where the pointer is, and while it is
//! still over the window it is asked again until it is not, or GPUI tracks it again.

#[cfg(windows)]
use std::time::Duration;

use gpui::{App, Window};

/// A position no window reaches (it fits the 16 bits a mouse message carries).
const OUTSIDE: f32 = -20_000.0;

/// How often a pointer that is on the window, untracked by GPUI, is looked for again.
#[cfg(windows)]
const RECHECK: Duration = Duration::from_millis(100);

/// Whether `window` may need its hover cleared: GPUI says the pointer is elsewhere while it still
/// holds a position inside. Pure, so it can be checked without a window.
pub fn needs_clearing(hovered: bool, last_x: f32, dragging: bool) -> bool {
    !hovered && !dragging && last_x > OUTSIDE / 2.0
}

fn wants_clearing(window: &Window, cx: &App) -> bool {
    needs_clearing(
        window.is_window_hovered(),
        f32::from(window.mouse_position().x),
        // An OLE drag out reads this thread's mouse messages: the posted move would drop it.
        cx.has_active_drag() || super::shell::dragging_out(),
    )
}

/// Call from the root view's `render`: starts a look at where the pointer is when GPUI says it
/// has left. Costs two reads while the pointer is in the window.
pub fn clear_on_leave(window: &mut Window, cx: &mut App) {
    #[cfg(windows)]
    if !cfg!(test) && wants_clearing(window, cx) {
        watch(window, cx);
    }
    #[cfg(not(windows))]
    let _ = (window, cx);
}

/// Posts the clearing move once the pointer is off `window`, one watch per window at a time.
#[cfg(windows)]
fn watch(window: &mut Window, cx: &mut App) {
    use std::cell::RefCell;
    use std::collections::HashSet;

    use gpui::WindowId;

    thread_local! {
        static WATCHED: RefCell<HashSet<WindowId>> = RefCell::default();
    }

    let Some(hwnd) = win32::hwnd(window) else {
        return;
    };
    let id = window.window_handle().window_id();
    if !WATCHED.with_borrow_mut(|watched| watched.insert(id)) {
        return;
    }
    window
        .spawn(cx, async move |cx| {
            loop {
                // Asked here, with nothing of GPUI's borrowed: `WindowFromPoint` sends the
                // window a hit test message, which it must be free to answer.
                let over = win32::pointer_over(hwnd);
                let again = cx.update(|window, cx| {
                    if !wants_clearing(window, cx) {
                        return false;
                    }
                    if !over {
                        win32::post_outside_move(hwnd);
                    }
                    over
                });
                if !matches!(again, Ok(true)) {
                    break;
                }
                cx.background_executor().timer(RECHECK).await;
            }
            WATCHED.with_borrow_mut(|watched| watched.remove(&id));
        })
        .detach();
}

/// The three Win32 calls the guard makes.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, PostMessageW, WM_MOUSEMOVE, WindowFromPoint,
    };

    pub fn hwnd(window: &Window) -> Option<isize> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        }
    }

    /// Whether `hwnd` is the window under the pointer, its title bar included. A window above it,
    /// a child of it, or a minimised `hwnd` all say no.
    pub fn pointer_over(hwnd: isize) -> bool {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `GetCursorPos` writes one `POINT` to the valid, aligned local it is given, and
        // `WindowFromPoint` takes that point by value; neither keeps a pointer.
        unsafe { GetCursorPos(&mut point) != 0 && WindowFromPoint(point) == hwnd as HWND }
    }

    pub fn post_outside_move(hwnd: isize) {
        // MAKELPARAM(x, y): two signed 16-bit coordinates.
        let coordinate = super::OUTSIDE as i16 as u16 as usize;
        let lparam = (coordinate | (coordinate << 16)) as isize;
        // SAFETY: `PostMessageW` only queues a message, by value, to the handle read from the
        // GPUI window on the UI thread; for a window destroyed meanwhile the call fails, which
        // is ignored.
        unsafe {
            PostMessageW(hwnd as HWND, WM_MOUSEMOVE, 0, lparam);
        }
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
