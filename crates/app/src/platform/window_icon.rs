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

//! The window's own icon (X3 S2, item 12). GPUI 0.2.2 sets only the window class icon (icon
//! resource 1), so a window answers `WM_GETICON` with nothing. Seelen's dock and other shell
//! tools ask `WM_GETICON` first and draw a generic square when it is empty. This posts
//! `WM_SETICON` big and small from the icon resource, at the system's icon sizes. The Night
//! theme uses the dark logo (resource 1), the Day theme the light one (resource 2); the choice
//! follows the theme while the app runs (`theme::refresh_backgrounds` calls [`apply`] for every
//! open window). The exe file icon and the window class icon stay the dark logo.
//!
//! - Windows: done for every window we open (main and auxiliary).
//! - macOS and Linux: nothing to do (the Dock and the desktop file carry the icon).

use gpui::{App, Window};

use crate::theme::{Appearance, Theme};

/// [`apply`] with the theme that is installed now (Night before any theme exists).
pub fn apply_current(window: &Window, cx: &App) {
    let appearance = cx
        .try_global::<Theme>()
        .map_or(Appearance::Night, |theme| theme.appearance);
    apply(window, appearance);
}

/// Gives `window` its big and small icons from the executable's icon resources, the light logo
/// for Day and the dark one for Night. A build without the resource (a plain `cargo build`
/// before the brand assets are embedded) keeps the old behaviour; nothing here can fail loudly.
pub fn apply(window: &Window, appearance: Appearance) {
    // GPUI's test windows panic when asked for a native handle (as in `hide::native`).
    if cfg!(test) {
        return;
    }
    #[cfg(windows)]
    windows::apply(window, appearance);
    #[cfg(not(windows))]
    let _ = (window, appearance);
}

#[cfg(windows)]
mod windows {
    use crate::theme::Appearance;
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, PostMessageW,
        SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    /// The icon resource id GPUI loads for its window class (`load_icon` in gpui's
    /// `platform/windows/platform.rs`), declared by `assets/brand/disk-atlas.rc`: the dark logo.
    const ICON_NIGHT: usize = 1;
    /// The light logo, resource 2 of the same script.
    const ICON_DAY: usize = 2;

    #[allow(unsafe_code)]
    pub(super) fn apply(window: &Window, appearance: Appearance) {
        let resource = match appearance {
            Appearance::Day => ICON_DAY,
            Appearance::Night => ICON_NIGHT,
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd: HWND = win32.hwnd.get() as HWND;
        // SAFETY: a null module name asks for the handle of this process's own executable,
        // which stays loaded for the life of the process; nothing is retained.
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        if module.is_null() {
            return;
        }
        for (kind, cx, cy) in [
            (ICON_BIG, SM_CXICON, SM_CYICON),
            (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
        ] {
            // SAFETY: GetSystemMetrics takes a documented index and only returns a number.
            let (width, height) = unsafe { (GetSystemMetrics(cx), GetSystemMetrics(cy)) };
            // SAFETY: `module` is our executable's handle (checked non-null above). The name is
            // an integer resource id (MAKEINTRESOURCE: a value below 0x10000 passed as the
            // pointer), which LoadImageW never dereferences. LR_SHARED makes the system own and
            // cache the icon, so it is never destroyed by us and loading it per window does not
            // leak. A missing resource returns null, handled below.
            let icon = unsafe {
                LoadImageW(
                    module,
                    resource as *const u16,
                    IMAGE_ICON,
                    width,
                    height,
                    LR_SHARED,
                )
            };
            if icon.is_null() {
                return;
            }
            // SAFETY: `hwnd` is the live top-level window GPUI owns for `window`, read from its
            // handle during this call. PostMessageW only queues the message (no re-entry into
            // GPUI's window procedure while the window is being built); WM_SETICON's lParam is
            // the shared icon handle, valid for the life of the process. A failed post leaves the
            // class icon, which is the old behaviour.
            let posted = unsafe { PostMessageW(hwnd, WM_SETICON, kind as usize, icon as isize) };
            if posted == 0 {
                tracing::debug!("WM_SETICON could not be posted; the window keeps the class icon");
            }
        }
    }
}
