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

//! The identity of the volume a host folder lives on, for saved folder sizes (x1 §3.11): a number
//! that changes when the drive is formatted or replaced. Blocking; call it on the background
//! executor.

use std::path::Path;

/// The volume serial of the drive holding `path` (Windows: the serial `GetVolumeInformationW`
/// reports; elsewhere: the device number of the folder). `None` when the system cannot say:
/// saved sizes are then neither loaded nor written for that drive.
pub fn serial(path: &Path) -> Option<u64> {
    imp::serial(path)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    use windows_sys::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};

    /// Most UTF-16 units in a path we pass to the system (`MAX_PATH` extended).
    const MAX_UNITS: usize = 32_768;

    pub fn serial(path: &Path) -> Option<u64> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.is_empty() || wide.len() >= MAX_UNITS || wide.contains(&0) {
            return None;
        }
        wide.push(0);

        let mut root = vec![0u16; wide.len().saturating_add(1).max(261)];
        // SAFETY: `wide` is NUL-terminated and outlives the call; `root` holds `root.len()` units
        // and that length is passed, so the system writes within it.
        let found =
            unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
        if found == 0 {
            return None;
        }
        // The call NUL-terminates `root` on success; keep the terminator inside the buffer.
        let end = root.iter().position(|&unit| unit == 0)?;
        root.truncate(end + 1);

        let mut serial = 0u32;
        // SAFETY: `root` is NUL-terminated; `serial` is a valid out pointer; every other
        // pointer is null with a zero length, which the function allows.
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                ptr::null_mut(),
                0,
                &mut serial,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                0,
            )
        };
        (ok != 0).then_some(u64::from(serial))
    }
}

#[cfg(unix)]
mod imp {
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    pub fn serial(path: &Path) -> Option<u64> {
        std::fs::metadata(path).ok().map(|metadata| metadata.dev())
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use std::path::Path;

    pub fn serial(_path: &Path) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_folder_has_a_serial_and_a_missing_or_hostile_path_does_not_panic() {
        let here = std::env::temp_dir();
        assert_eq!(serial(&here), serial(&here));
        // Whatever the system says about these, it must not crash.
        let _ = serial(Path::new(""));
        let _ = serial(Path::new("\\\\?\\Z:\\no\\such\\place"));
        let long = "x".repeat(40_000);
        assert_eq!(serial(Path::new(&long)), None);
    }
}
