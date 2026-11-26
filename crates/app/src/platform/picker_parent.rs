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

//! `disk-atlas --pick ... --parent <window id>` (`x1-explorer-parity.md` 7): the picker window
//! becomes an owned window of the caller's, so it stays above it and minimises with it, and is
//! centred over it (kept inside the work area of the parent's monitor). GPUI 0.2.2 has no call
//! for either, so this goes to the operating system by the window's native handle.
//!
//! - Windows: `SetWindowLongPtrW(GWLP_HWNDPARENT)` and `SetWindowPos`.
//! - Elsewhere: the id is accepted and ignored (the X11 and Wayland paths belong to W9).

use gpui::Window;

/// Owns `window` to the window `parent` (a window id of the caller) and works out where it goes
/// to sit centred over it. A parent that is not a window is ignored; a failure is logged, never
/// fatal.
///
/// The move itself is returned, not made: `SetWindowPos` sends `WM_MOVE` straight into GPUI's
/// window procedure, whose callback needs the app this update holds, and fails with "RefCell
/// already borrowed" (spec x8 §1). Call [`Placement::apply`] from a task, outside any update.
pub fn attach(window: &Window, parent: u64) -> Option<Placement> {
    // GPUI's test windows panic when asked for a native handle.
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    return windows::attach(window, parent).map(|inner| Placement { inner });
    #[cfg(not(windows))]
    {
        let _ = window;
        tracing::debug!(parent, "--parent is ignored on this platform");
        None
    }
}

/// The picker's move over its parent, made by [`Placement::apply`] once no update holds the app.
#[must_use = "the move is made only by `apply`, outside any update"]
pub struct Placement {
    #[cfg(windows)]
    inner: windows::Move,
}

impl Placement {
    /// Moves the window. Call it outside any GPUI update (from a task, between updates).
    pub fn apply(self) {
        #[cfg(windows)]
        self.inner.apply();
    }
}

/// A rectangle in screen pixels, as the system reports them.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Where the top left of a window of `width` by `height` goes to sit in the middle of `parent`,
/// kept inside `work` (and at its top left when it is larger than `work`).
#[cfg_attr(not(windows), allow(dead_code))]
fn centred(parent: Rect, width: i32, height: i32, work: Rect) -> (i32, i32) {
    let place = |from: i32, to: i32, extent: i32, low: i32, high: i32| {
        let wanted = from.saturating_add(to.saturating_sub(from).saturating_sub(extent) / 2);
        let highest = high.saturating_sub(extent).max(low);
        wanted.clamp(low, highest)
    };
    (
        place(parent.left, parent.right, width, work.left, work.right),
        place(parent.top, parent.bottom, height, work.top, work.bottom),
    )
}

#[cfg(windows)]
mod windows {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWLP_HWNDPARENT, GetWindowRect, IsWindow, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowLongPtrW, SetWindowPos,
    };

    use super::{Rect, centred};

    fn rect_of(rect: RECT) -> Rect {
        Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }

    /// Where the picker goes; made by `apply`, outside any update.
    pub(super) struct Move {
        ours: HWND,
        x: i32,
        y: i32,
    }

    impl Move {
        #[allow(unsafe_code)]
        pub(super) fn apply(self) {
            // SAFETY: a stale handle (the window closed since `attach`) makes the call fail, no
            // more. SWP_NOSIZE and SWP_NOZORDER make the size and the order argument ignored,
            // so the zeros and the null are unused; SWP_NOACTIVATE leaves focus alone. The call
            // keeps no pointer after it returns. It runs outside any GPUI update, so the
            // WM_MOVE it sends finds the app free.
            let ok = unsafe {
                IsWindow(self.ours) != 0
                    && SetWindowPos(
                        self.ours,
                        std::ptr::null_mut(),
                        self.x,
                        self.y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    ) != 0
            };
            if !ok {
                tracing::warn!("SetWindowPos failed; the picker keeps its place");
            }
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn attach(window: &Window, parent: u64) -> Option<Move> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        let ours: HWND = win32.hwnd.get() as HWND;
        let Ok(parent) = usize::try_from(parent) else {
            tracing::warn!("--parent is not a window id on this system");
            return None;
        };
        let parent: HWND = parent as HWND;
        // SAFETY: `IsWindow` takes any value and answers whether it names a window; it
        // dereferences nothing the caller owns and keeps no pointer.
        if unsafe { IsWindow(parent) } == 0 {
            tracing::warn!("--parent is not a window; the picker opens unowned");
            return None;
        }
        // SAFETY: `ours` is the live top-level window GPUI owns for `window`, read from its
        // window handle during this call on the UI thread that owns it. GWLP_HWNDPARENT is the
        // documented index that sets a top-level window's owner; `parent` was just checked to be
        // a window. No pointer is passed and none is kept.
        unsafe { SetWindowLongPtrW(ours, GWLP_HWNDPARENT, parent as isize) };

        let mut ours_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut parent_rect = ours_rect;
        // SAFETY: both pointers are to `RECT` locals that live for the whole call; the handles
        // are the two live windows above.
        let read = unsafe {
            GetWindowRect(ours, &raw mut ours_rect) != 0
                && GetWindowRect(parent, &raw mut parent_rect) != 0
        };
        if !read {
            return None;
        }
        // SAFETY: `parent` is a window; the call returns a monitor handle (never null with
        // MONITOR_DEFAULTTONEAREST) and takes no pointer.
        let monitor = unsafe { MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: parent_rect,
            rcWork: parent_rect,
            dwFlags: 0,
        };
        // SAFETY: `info` is a `MONITORINFO` local with `cbSize` set, as the call requires, and
        // lives for the whole call.
        if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
            info.rcWork = parent_rect;
        }
        let (width, height) = (
            ours_rect.right.saturating_sub(ours_rect.left),
            ours_rect.bottom.saturating_sub(ours_rect.top),
        );
        let (x, y) = centred(rect_of(parent_rect), width, height, rect_of(info.rcWork));
        Some(Move { ours, x, y })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centred_over_the_parent_and_kept_on_the_work_area() {
        let work = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let parent = Rect {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        assert_eq!(centred(parent, 400, 200, work), (300, 300));
        // A parent at the edge pushes the window back inside.
        let edge = Rect {
            left: 1800,
            top: 1000,
            right: 2000,
            bottom: 1100,
        };
        assert_eq!(centred(edge, 400, 200, work), (1520, 840));
        // Larger than the work area: the top left.
        assert_eq!(centred(parent, 3000, 2000, work), (0, 0));
    }
}
