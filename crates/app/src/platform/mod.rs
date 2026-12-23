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

//! Small questions to the operating system that GPUI 0.2.2 does not answer. Each is blocking and
//! runs on the background executor.

pub mod accounts;
pub mod autoplay;
pub mod clipboard;
pub mod close_filter;
pub mod com_thread;
pub mod console;
pub mod copy_file;
pub mod device_helper;
#[cfg(windows)]
pub mod drag_virtual;
#[cfg(windows)]
pub mod drop_data;
pub mod file_meta;
pub mod fullscreen;
#[allow(dead_code)] // Agent entry points: some are used on some systems only.
pub mod global_shortcut;
pub mod guarded;
#[allow(dead_code)]
// Backend only (x2 S6 part a): the sidebar and mount wiring come in a later part.
pub mod gvfs;
pub mod hide;
pub mod host_facts;
pub mod hover_guard;
#[allow(dead_code)] // The undo record and its planning are pure and built everywhere.
pub mod integration;
pub mod ios;
pub mod keep_on_top;
pub mod picker_parent;
#[cfg(windows)]
pub mod preview_handler;
pub mod reduced_motion;
#[cfg(windows)]
pub mod registry;
#[allow(dead_code)] // The packing and the matcher are built everywhere; the thread is Windows only.
pub mod resident;
#[allow(dead_code)] // Stubs (x1 §6.6) filled in W3 and W7; lanes E and Q call them.
pub mod shell;
#[cfg(windows)]
pub mod shell_window;
pub mod single_instance;
pub mod tab_window;
#[cfg(feature = "test-driver")]
pub mod test_pipe;
pub mod upload;
pub mod virtual_files;
pub mod volume;
pub mod window_drag;
pub mod window_icon;
#[cfg(windows)]
pub mod wpd;

/// Brings `window` to the front. GPUI does it with a synthetic Alt key press and takes the
/// foreground, so a cloaked test instance (`test-driver`) does neither.
pub fn raise(window: &mut gpui::Window) {
    #[cfg(feature = "test-driver")]
    if test_pipe::cloak_wanted() {
        return;
    }
    window.activate_window();
}

/// Whether a new window is opened hidden and unfocused, to be shown by
/// `test_pipe::present_cloaked`: only in a cloaked test instance.
pub fn opens_hidden() -> bool {
    #[cfg(feature = "test-driver")]
    return test_pipe::cloak_wanted();
    #[cfg(not(feature = "test-driver"))]
    false
}
