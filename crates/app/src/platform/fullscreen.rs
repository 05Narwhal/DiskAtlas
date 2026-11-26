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

//! Full screen that Windows does not take for a full-screen game (X6 Z8, item 8; X7 item 3).
//!
//! GPUI's `toggle_fullscreen` sets the window to exactly the monitor's rectangle. Windows then
//! counts it as a full-screen app (`SHQueryUserNotificationState` = busy), the same kind of check
//! game overlays and G-SYNC's windowed mode use; on Julian's machine full screen flickered,
//! juddered and brought up the NVIDIA overlay's notices. One pixel short at the bottom it counts
//! as an ordinary window (measured in S2, `x6-progress/s2-probe4.txt` and `s2-probe5.txt`).
//!
//! - Windows: after GPUI's own (deferred) resize, the window is made one pixel shorter, and a
//!   plain black Win32 window (the backdrop: no GPUI, no swap chain, never activated, no taskbar
//!   or Alt+Tab entry) covers the monitor's bottom row directly below it, so that row is black
//!   instead of whatever is behind. The backdrop is that one row only: as large as the monitor it
//!   counts as a full-screen app itself. A watch keeps the backdrop below its window, hides it while the
//!   window is minimized or hidden, and destroys it when full screen ends or the window goes.
//!   `DISK_ATLAS_FULLSCREEN_EXACT=1` keeps GPUI's exact rectangle and no backdrop, for comparing
//!   by eye.
//! - macOS and Linux: GPUI's full screen unchanged.

use gpui::{App, Window};

/// Keeps GPUI's exact monitor rectangle in full screen (for an A/B test by eye).
pub const EXACT_VAR: &str = "DISK_ATLAS_FULLSCREEN_EXACT";

/// Enters or leaves full screen, as `Window::toggle_fullscreen`, and on Windows keeps the full
/// screen window one pixel short of the monitor, over a black backdrop.
pub fn toggle(window: &mut Window, cx: &mut App) {
    // Leaving needs only the backdrop gone: GPUI restores the style and rectangle it saved on
    // the way in.
    let entering = !window.is_fullscreen();
    #[cfg(windows)]
    if !entering && !cfg!(test) {
        windows::drop_backdrop(window);
    }
    window.toggle_fullscreen();
    #[cfg(windows)]
    if entering
        && !cfg!(test)
        && std::env::var_os(EXACT_VAR).is_none_or(|v| v.is_empty() || v == "0")
    {
        windows::shorten_when_full(window, cx);
    }
    #[cfg(not(windows))]
    let _ = (entering, cx);
}

/// The window is closing: its backdrop goes now rather than at the watch's next look.
pub fn closing(window: &Window) {
    #[cfg(windows)]
    if !cfg!(test) {
        windows::drop_backdrop(window);
    }
    #[cfg(not(windows))]
    let _ = window;
}

#[cfg(windows)]
mod windows {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::time::Duration;

    use gpui::{App, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BLACK_BRUSH, GetMonitorInfoW, GetStockObject, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDNEXT, GWL_EXSTYLE, GetWindow,
        GetWindowLongW, GetWindowRect, HWND_NOTOPMOST, IDC_ARROW, IsIconic, IsWindow,
        IsWindowVisible, LoadCursorW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    /// How often, and how far apart, to look for GPUI's resize having happened.
    const TRIES: u32 = 10;
    const EVERY: Duration = Duration::from_millis(16);
    /// How often the watch checks the backdrop against its window (Z-order, minimized, monitor).
    /// Each look is a handful of Win32 reads and asks GPUI for no frame.
    const WATCH: Duration = Duration::from_millis(50);

    const CLASS: &str = "DiskAtlasFullScreenBackdrop";

    thread_local! {
        /// The backdrop under each full-screen window, by the window's handle. UI thread only:
        /// a window is destroyed by the thread that created it.
        static BACKDROPS: RefCell<HashMap<usize, Backdrop>> = RefCell::new(HashMap::new());
    }

    /// A black popup window this module created; destroyed when dropped.
    struct Backdrop(HWND);

    impl Drop for Backdrop {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            // SAFETY: `self.0` is a window `create` made on this (UI) thread and nothing else
            // destroys it; it is dropped once, from the thread-local map on the same thread.
            unsafe { DestroyWindow(self.0) };
        }
    }

    /// GPUI resizes in a task of its own, so this waits for the window to cover the monitor
    /// exactly, takes one pixel off the bottom, puts the backdrop under it and then watches it
    /// until full screen ends.
    pub(super) fn shorten_when_full(window: &Window, cx: &App) {
        window
            .spawn(cx, async move |cx| {
                let mut short = None;
                for _ in 0..TRIES {
                    cx.background_executor().timer(EVERY).await;
                    let step = cx
                        .update(|window, _| {
                            if !window.is_fullscreen() {
                                return Step::Done(None);
                            }
                            look(window)
                        })
                        .unwrap_or(Step::Done(None));
                    // The resize is made here, after the update has ended: SetWindowPos sends
                    // WM_SIZE straight into GPUI's window procedure, whose resize callback needs
                    // the app an update holds ("RefCell already borrowed", spec x8 §1).
                    let step = match step {
                        Step::Shorten(hwnd, to) => Step::Done(shorten(hwnd, to)),
                        other => other,
                    };
                    if let Step::Done(hwnd) = step {
                        short = hwnd;
                        break;
                    }
                }
                let Some(hwnd) = short else {
                    tracing::debug!("full screen kept the monitor's exact rectangle");
                    return;
                };
                if !add_backdrop(hwnd) {
                    return;
                }
                loop {
                    cx.background_executor().timer(WATCH).await;
                    let full = cx
                        .update(|window, _| window.is_fullscreen())
                        .unwrap_or(false);
                    if !watch(hwnd, full) {
                        return;
                    }
                }
            })
            .detach();
    }

    /// What one look at the window found.
    pub(super) enum Step {
        /// GPUI's resize has not run yet.
        Wait,
        /// The window covers its monitor exactly: make it this rectangle, outside the update.
        Shorten(HWND, RECT),
        /// Nothing more to try; the window's handle when it is now one pixel short.
        Done(Option<HWND>),
    }

    fn hwnd_of(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get() as HWND)
    }

    #[allow(unsafe_code)]
    fn window_rect(hwnd: HWND) -> Option<RECT> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is a window handle (a stale one makes the call fail, no more); `rect`
        // is a local that lives for the whole call.
        (unsafe { GetWindowRect(hwnd, &raw mut rect) } != 0).then_some(rect)
    }

    /// The rectangle of the monitor `hwnd` is on.
    #[allow(unsafe_code)]
    fn monitor_rect(hwnd: HWND) -> Option<RECT> {
        // SAFETY: the call takes no pointer and never returns null with
        // MONITOR_DEFAULTTONEAREST.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let zero = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: zero,
            rcWork: zero,
            dwFlags: 0,
        };
        // SAFETY: `info` is a `MONITORINFO` local with `cbSize` set, as the call requires, and
        // lives for the whole call.
        (unsafe { GetMonitorInfoW(monitor, &raw mut info) } != 0).then_some(info.rcMonitor)
    }

    /// The monitor's bottom row: the row the short window leaves open. Only that row, because a
    /// backdrop as large as the monitor counts as a full-screen app itself
    /// (`SHQueryUserNotificationState` 2 again, measured in X7 U2).
    pub(super) fn strip(m: RECT) -> RECT {
        RECT {
            top: m.bottom.saturating_sub(1),
            ..m
        }
    }

    fn same(a: RECT, b: RECT) -> bool {
        (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
    }

    /// Looks at the window, inside an update: reads only, never resizes.
    fn look(window: &Window) -> Step {
        let Some(hwnd) = hwnd_of(window) else {
            return Step::Done(None);
        };
        let (Some(rect), Some(m)) = (window_rect(hwnd), monitor_rect(hwnd)) else {
            return Step::Done(None);
        };
        decide(hwnd, rect, m)
    }

    /// What to do with a window at `rect` on a monitor at `m`: one pixel off the bottom when it
    /// covers the monitor exactly.
    pub(super) fn decide(hwnd: HWND, rect: RECT, m: RECT) -> Step {
        if !same(rect, m) {
            // GPUI's resize has not run yet, or the window is already short.
            let already = rect.bottom == m.bottom.saturating_sub(1) && rect.top == m.top;
            return if already {
                Step::Done(Some(hwnd))
            } else {
                Step::Wait
            };
        }
        Step::Shorten(
            hwnd,
            RECT {
                bottom: m.bottom.saturating_sub(1),
                ..m
            },
        )
    }

    /// Makes `hwnd` the rectangle `to`. Outside any GPUI update only: the WM_SIZE this sends
    /// reaches GPUI's resize callback at once. The handle when it worked.
    #[allow(unsafe_code)]
    fn shorten(hwnd: HWND, to: RECT) -> Option<HWND> {
        // SAFETY: `hwnd` was read from GPUI's window a moment ago on this UI thread; a window
        // closed since makes the call fail, no more. SWP_NOZORDER makes the order argument
        // ignored, so the null is unused; SWP_NOACTIVATE leaves focus alone. The call keeps no
        // pointer after it returns.
        let ok = unsafe {
            IsWindow(hwnd) != 0
                && SetWindowPos(
                    hwnd,
                    null_mut(),
                    to.left,
                    to.top,
                    to.right.saturating_sub(to.left),
                    to.bottom.saturating_sub(to.top),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ) != 0
        };
        if !ok {
            tracing::warn!("SetWindowPos failed; full screen keeps the monitor's exact rectangle");
            return None;
        }
        Some(hwnd)
    }

    /// Registers the backdrop's window class once: a black class brush, the arrow cursor, the
    /// default window procedure.
    #[allow(unsafe_code)]
    fn class() -> Option<&'static [u16]> {
        static CLASS_NAME: OnceLock<Option<Vec<u16>>> = OnceLock::new();
        CLASS_NAME
            .get_or_init(|| {
                let name: Vec<u16> = CLASS.encode_utf16().chain(Some(0)).collect();
                // SAFETY: a null name gives the handle of this executable.
                let instance = unsafe { GetModuleHandleW(null()) };
                let class = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(DefWindowProcW),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: null_mut(),
                    // SAFETY: a system cursor; a null instance asks for the system's own.
                    hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
                    // SAFETY: a stock object, never freed.
                    hbrBackground: unsafe { GetStockObject(BLACK_BRUSH) },
                    lpszMenuName: null(),
                    lpszClassName: name.as_ptr(),
                };
                // SAFETY: `class` and the name it points to live through the call; the system
                // copies the name.
                if unsafe { RegisterClassW(&raw const class) } == 0 {
                    tracing::warn!("the full screen backdrop's class did not register");
                    return None;
                }
                Some(name)
            })
            .as_deref()
    }

    /// Creates the backdrop for `hwnd` (once) and puts it below. Returns whether there is one.
    #[allow(unsafe_code)]
    fn add_backdrop(hwnd: HWND) -> bool {
        if BACKDROPS.with_borrow(|map| map.contains_key(&(hwnd as usize))) {
            return true;
        }
        let Some(class) = class() else {
            return false;
        };
        // SAFETY: the class is registered above and its name lives for the program; every other
        // pointer is null. A popup with no owner and no parent; the size comes in `place`. The
        // tool-window style keeps it off the taskbar and Alt+Tab, no-activate keeps clicks and
        // the system from ever making it the foreground window.
        let backdrop = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if backdrop.is_null() {
            tracing::warn!("the full screen backdrop was not created");
            return false;
        }
        BACKDROPS.with_borrow_mut(|map| map.insert(hwnd as usize, Backdrop(backdrop)));
        watch(hwnd, true)
    }

    /// Destroys the backdrop of `window`, if it has one.
    pub(super) fn drop_backdrop(window: &Window) {
        if let Some(hwnd) = hwnd_of(window) {
            remove(hwnd);
        }
    }

    fn remove(hwnd: HWND) {
        // Dropped outside the borrow: DestroyWindow sends messages, and nothing may reenter the
        // map while it is borrowed.
        let gone = BACKDROPS.with_borrow_mut(|map| map.remove(&(hwnd as usize)));
        drop(gone);
    }

    /// One look: keeps the backdrop on the bottom row of `hwnd`'s monitor, directly below it, hidden while
    /// `hwnd` is minimized or hidden. Returns whether to keep watching (false once full screen
    /// ended, the window is gone, or the backdrop was dropped).
    #[allow(unsafe_code)]
    fn watch(hwnd: HWND, full: bool) -> bool {
        let Some(backdrop) = BACKDROPS.with_borrow(|map| map.get(&(hwnd as usize)).map(|b| b.0))
        else {
            return false;
        };
        // SAFETY: takes a handle and no pointer; a stale handle gives false.
        if !full || unsafe { IsWindow(hwnd) } == 0 {
            remove(hwnd);
            return false;
        }
        // SAFETY: `hwnd` is a live window (checked above, on the thread that owns it) and
        // `backdrop` is the live window this module created for it; every call in the block
        // takes handles and flags only and keeps nothing.
        unsafe {
            let away = IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0;
            let shown = IsWindowVisible(backdrop) != 0;
            if away {
                if shown {
                    ShowWindow(backdrop, SW_HIDE);
                }
                return true;
            }
            let Some(m) = monitor_rect(hwnd).map(strip) else {
                return true;
            };
            let placed = window_rect(backdrop).is_some_and(|r| same(r, m));
            let below = GetWindow(hwnd, GW_HWNDNEXT) == backdrop;
            if shown && placed && below {
                return true;
            }
            // Placed after a topmost window (Keep on top), the backdrop becomes topmost too; it
            // must not stay so once its window is not, or it would cover everything.
            let topmost = |w: HWND| GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            if topmost(backdrop) && !topmost(hwnd) {
                SetWindowPos(
                    backdrop,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            SetWindowPos(
                backdrop,
                hwnd,
                m.left,
                m.top,
                m.right.saturating_sub(m.left),
                m.bottom.saturating_sub(m.top),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        true
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn the_backdrop_is_the_monitors_bottom_row_only() {
        let monitor = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let row = super::windows::strip(monitor);
        assert_eq!(
            (row.left, row.top, row.right, row.bottom),
            (-1920, 1079, 0, 1080)
        );
    }

    /// Spec x8 §1: the look inside the update only plans the resize. A null handle would make
    /// any SetWindowPos fail; the plan comes back to be made after the update ends.
    #[test]
    fn a_full_window_is_planned_short_not_resized_inside_the_look() {
        use super::windows::{Step, decide};
        let m = RECT {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
        };
        let hwnd = std::ptr::null_mut();
        let Step::Shorten(_, to) = decide(hwnd, m, m) else {
            panic!("a window covering its monitor is planned one pixel short");
        };
        assert_eq!((to.left, to.top, to.right, to.bottom), (0, 0, 3840, 2159));
        assert!(matches!(decide(hwnd, to, m), Step::Done(Some(_))));
        let half = RECT { right: 1920, ..m };
        assert!(matches!(decide(hwnd, half, m), Step::Wait));
    }
}
