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

//! Closing an elevated window from the taskbar (Y4 U4, item 17).
//!
//! Windows' message isolation (UIPI) drops window messages sent from a lower integrity level to a
//! higher one. When Disk Atlas runs as administrator, the close that the taskbar's thumbnail,
//! Seelen UI's dock or any other unelevated shell tool sends (`WM_CLOSE`, `WM_SYSCOMMAND` with
//! `SC_CLOSE`) never arrives, so the window "does not want to close". The fix is the documented
//! per-window message filter: each window we open lets those two messages through, and only while
//! the process is elevated (an unelevated process is not isolated from the shell, so it changes
//! nothing there). The messages then go the way every close does: `close_from_system` refuses
//! the system's own destroy and closes through `aux_window::close_window`.

use gpui::Window;

/// The messages an elevated window must still receive from an unelevated shell.
#[cfg(any(windows, test))]
const ALLOWED: [u32; 2] = [0x0010 /* WM_CLOSE */, 0x0112 /* WM_SYSCOMMAND */];

/// Lets the shell close `window` while this process is elevated. Call it for every window we
/// open. Nothing happens off Windows, in tests, or when the process is not elevated.
pub fn allow(window: &Window) {
    // GPUI's test windows panic when asked for a native handle (as in `hide::native`).
    if cfg!(test) {
        return;
    }
    #[cfg(windows)]
    windows::allow(window);
    #[cfg(not(windows))]
    let _ = window;
}

#[cfg(windows)]
mod windows {
    use std::sync::OnceLock;

    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::UI::WindowsAndMessaging::{ChangeWindowMessageFilterEx, MSGFLT_ALLOW};

    /// Whether this process's token is elevated; asked once.
    #[allow(unsafe_code)]
    fn elevated() -> bool {
        static ELEVATED: OnceLock<bool> = OnceLock::new();
        *ELEVATED.get_or_init(|| {
            let mut token: HANDLE = std::ptr::null_mut();
            // SAFETY: `GetCurrentProcess` returns a pseudo handle that needs no closing; `token`
            // is a valid out pointer. The token handle is closed below on the success path.
            if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
                return false;
            }
            let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut returned = 0u32;
            // SAFETY: `token` is the open token handle from above; the buffer is a
            // `TOKEN_ELEVATION` and its exact size is passed; `returned` is a valid out pointer.
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    TokenElevation,
                    (&mut info as *mut TOKEN_ELEVATION).cast(),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &mut returned,
                )
            };
            // SAFETY: `token` was opened above and is closed once.
            unsafe { CloseHandle(token) };
            ok != 0 && info.TokenIsElevated != 0
        })
    }

    #[allow(unsafe_code)]
    pub(super) fn allow(window: &Window) {
        if !elevated() {
            return;
        }
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as HWND;
        for message in super::ALLOWED {
            // SAFETY: `hwnd` is the handle of a window of this process, read from the window
            // being created on this UI thread; a null `CHANGEFILTERSTRUCT` pointer is allowed
            // ("not used"). Failure only leaves the message filtered, as before.
            let done = unsafe {
                ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, std::ptr::null_mut())
            };
            if done == 0 {
                tracing::warn!(message, "could not let the shell close an elevated window");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lets_through_exactly_the_close_messages() {
        assert_eq!(super::ALLOWED, [0x0010, 0x0112]);
    }
}
