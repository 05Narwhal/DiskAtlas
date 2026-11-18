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

//! Output for command-line modes of a GUI-subsystem program (decision Y10). The program has no
//! console of its own, so a CLI mode attaches to its parent's, when it has one, and points the
//! standard handles there unless they are already redirected.

use std::ffi::OsString;

/// True when the arguments ask for a command-line mode (`--pick`, `--portal`, `--agent`,
/// `--help`, `-h`, or any other argument that starts with `-`), whose output a terminal should see.
pub fn wants_console(args: &[OsString]) -> bool {
    args.iter()
        .any(|arg| arg.to_string_lossy().starts_with('-'))
}

/// Attaches to the parent process's console so stdout and stderr show in the terminal that
/// started this program. Standard handles that are already valid (redirected to a file or pipe)
/// are left alone. Does nothing off Windows, or in a build made with `DISK_ATLAS_CONSOLE=1`.
pub fn attach_parent() {
    #[cfg(all(windows, not(disk_atlas_console)))]
    win::attach_parent();
}

#[cfg(all(windows, not(disk_atlas_console)))]
#[allow(unsafe_code)]
mod win {
    use windows_sys::Win32::Foundation::{
        GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };

    fn valid(handle: HANDLE) -> bool {
        !handle.is_null() && handle != INVALID_HANDLE_VALUE
    }

    fn std_valid(which: u32) -> bool {
        // SAFETY: GetStdHandle takes a constant id and returns a handle value; no pointers.
        valid(unsafe { GetStdHandle(which) })
    }

    pub(super) fn attach_parent() {
        // Checked before attaching: a redirect inherited from the parent is valid now.
        let out_ok = std_valid(STD_OUTPUT_HANDLE);
        let err_ok = std_valid(STD_ERROR_HANDLE);
        if out_ok && err_ok {
            return;
        }
        // SAFETY: plain call with a constant process id; fails harmlessly with no parent console.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
            return;
        }
        let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        // SAFETY: `name` is NUL-terminated and outlives the call; the security-attributes and
        // template arguments are null as the API allows.
        let console = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if !valid(console) {
            return;
        }
        // The console handle stays open for the life of the process; the standard handles use it.
        for (ok, which) in [(out_ok, STD_OUTPUT_HANDLE), (err_ok, STD_ERROR_HANDLE)] {
            if !ok {
                // SAFETY: `console` is a valid open handle owned by this process for good.
                unsafe { SetStdHandle(which, console) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn cli_modes_want_a_console() {
        assert!(wants_console(&args(&["--pick", "--title", "x"])));
        assert!(wants_console(&args(&["--agent"])));
        assert!(wants_console(&args(&["-h"])));
        assert!(wants_console(&args(&["C:/x", "--bogus"])));
    }

    #[test]
    fn plain_launches_do_not() {
        assert!(!wants_console(&args(&[])));
        assert!(!wants_console(&args(&["C:/Users/a"])));
    }
}
