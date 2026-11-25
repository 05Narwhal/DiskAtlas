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

//! Full screen that Windows does not take for a full-screen game (X6 Z8, item 8).
//!
//! GPUI's `toggle_fullscreen` sets the window to exactly the monitor's rectangle. Windows then
//! counts it as a full-screen app (`SHQueryUserNotificationState` = busy), the same kind of check
//! game overlays and G-SYNC's windowed mode use; on Julian's machine full screen flickered,
//! juddered and brought up the NVIDIA overlay's notices. One pixel short at the bottom it counts
//! as an ordinary window (measured in S2, `x6-progress/s2-probe4.txt` and `s2-probe5.txt`).
//!
//! - Windows: after GPUI's own (deferred) resize, the window is made one pixel shorter.
//!   `DISK_ATLAS_FULLSCREEN_EXACT=1` keeps GPUI's exact rectangle, for comparing by eye.
//! - macOS and Linux: GPUI's full screen unchanged.

use gpui::{App, Window};

/// Keeps GPUI's exact monitor rectangle in full screen (for an A/B test by eye).
pub const EXACT_VAR: &str = "DISK_ATLAS_FULLSCREEN_EXACT";

/// Enters or leaves full screen, as `Window::toggle_fullscreen`, and on Windows keeps the full
/// screen window one pixel short of the monitor.
pub fn toggle(window: &mut Window, cx: &mut App) {
    // Leaving needs nothing: GPUI restores the style and rectangle it saved on the way in.
    let entering = !window.is_fullscreen();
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

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use gpui::{App, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    };

    /// How often, and how far apart, to look for GPUI's resize having happened.
    const TRIES: u32 = 10;
    const EVERY: Duration = Duration::from_millis(16);

    /// GPUI resizes in a task of its own, so this waits for the window to cover the monitor
    /// exactly and then takes one pixel off the bottom.
    pub(super) fn shorten_when_full(window: &Window, cx: &App) {
        window
            .spawn(cx, async move |cx| {
                for _ in 0..TRIES {
                    cx.background_executor().timer(EVERY).await;
                    let done = cx
                        .update(|window, _| window.is_fullscreen() && shorten(window))
                        .unwrap_or(true);
                    if done {
                        return;
                    }
                }
                tracing::debug!("full screen kept the monitor's exact rectangle");
            })
            .detach();
    }

    /// Takes one pixel off the bottom when the window covers its monitor exactly. Returns
    /// whether there is nothing more to do (shortened, or no handle to work with).
    #[allow(unsafe_code)]
    fn shorten(window: &Window) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return true;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return true;
        };
        let hwnd: HWND = win32.hwnd.get() as HWND;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is the live top-level window GPUI owns for `window`, read from its
        // handle during this call on the UI thread that owns it; `rect` is a local that lives
        // for the whole call.
        if unsafe { GetWindowRect(hwnd, &raw mut rect) } == 0 {
            return true;
        }
        // SAFETY: `hwnd` is the window above; the call takes no pointer and never returns null
        // with MONITOR_DEFAULTTONEAREST.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: rect,
            rcWork: rect,
            dwFlags: 0,
        };
        // SAFETY: `info` is a `MONITORINFO` local with `cbSize` set, as the call requires, and
        // lives for the whole call.
        if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
            return true;
        }
        let m = info.rcMonitor;
        if (rect.left, rect.top, rect.right, rect.bottom) != (m.left, m.top, m.right, m.bottom) {
            // GPUI's resize has not run yet (or the window is already short).
            return rect.bottom == m.bottom.saturating_sub(1) && rect.top == m.top;
        }
        let (width, height) = (
            m.right.saturating_sub(m.left),
            m.bottom.saturating_sub(m.top).saturating_sub(1),
        );
        // SAFETY: `hwnd` is the live window from above. SWP_NOZORDER makes the order argument
        // ignored, so the null is unused; SWP_NOACTIVATE leaves focus alone. The call keeps no
        // pointer after it returns.
        let ok = unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                m.left,
                m.top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if ok == 0 {
            tracing::warn!("SetWindowPos failed; full screen keeps the monitor's exact rectangle");
        }
        true
    }
}
