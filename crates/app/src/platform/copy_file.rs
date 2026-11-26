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

//! One file of the host copied with progress: what `std::fs::copy` does, plus a callback that
//! hears how far it is and can stop it (or hold it, by not returning yet).
//!
//! On Windows it is `CopyFileExW` with no flags, the call `std::fs::copy` makes, so attributes,
//! alternate streams and times are kept as before. A stopped copy leaves no destination file.
//! Elsewhere it is `std::fs::copy`, and the callback hears of the whole file at the end.

use std::io;
use std::path::Path;

/// Copies the file `from` to `to`. `progress` gets the bytes of this file written so far and
/// returns false to stop, which ends in an [`io::ErrorKind::Interrupted`] error. Blocking.
pub fn copy_with_progress(
    from: &Path,
    to: &Path,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<()> {
    #[cfg(windows)]
    {
        win::copy(from, to, progress)
    }
    #[cfg(not(windows))]
    {
        // The file is whole by now: there is nothing left to stop.
        let written = std::fs::copy(from, to)?;
        progress(written);
        Ok(())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // `CopyFileExW` and its progress routine.
mod win {
    use std::any::Any;
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::path::Path;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        CopyFileExW, PROGRESS_CANCEL, PROGRESS_CONTINUE,
    };

    /// From this length on (in UTF-16 units) a path is given in its verbatim form, as the
    /// standard library does.
    const LEGACY_MAX_PATH: usize = 248;

    /// What the progress routine works on, for the length of one copy.
    struct Watching<'a> {
        progress: &'a mut dyn FnMut(u64) -> bool,
        stopped: bool,
        /// A panic of the callback, kept until the system call has returned.
        panic: Option<Box<dyn Any + Send>>,
    }

    unsafe extern "system" fn routine(
        _total_size: i64,
        transferred: i64,
        _stream_size: i64,
        _stream_transferred: i64,
        _stream: u32,
        _reason: u32,
        _source: HANDLE,
        _destination: HANDLE,
        data: *const c_void,
    ) -> u32 {
        // SAFETY: `data` is the pointer `copy` gave to `CopyFileExW`: it was made from a unique
        // reference to a `Watching` on that function's stack, which outlives the call. The
        // system calls this routine only during that call and one call at a time, and nothing
        // else touches the value until the call has returned.
        let watching = unsafe { &mut *data.cast_mut().cast::<Watching<'_>>() };
        let bytes = u64::try_from(transferred).unwrap_or(0);
        // A panic must not cross into the system's frames.
        match catch_unwind(AssertUnwindSafe(|| (watching.progress)(bytes))) {
            Ok(true) => PROGRESS_CONTINUE,
            Ok(false) => {
                watching.stopped = true;
                PROGRESS_CANCEL
            }
            Err(payload) => {
                watching.panic = Some(payload);
                PROGRESS_CANCEL
            }
        }
    }

    pub(super) fn copy(
        from: &Path,
        to: &Path,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> io::Result<()> {
        let (from, to) = (wide(from)?, wide(to)?);
        let mut watching = Watching {
            progress,
            stopped: false,
            panic: None,
        };
        let data: *mut Watching<'_> = &mut watching;
        // SAFETY: both paths are NUL-terminated UTF-16 buffers that live across the call;
        // `routine` matches `LPPROGRESS_ROUTINE` and `data` points at `watching`, which lives
        // across the call and is not used by this function while it runs. The cancel flag
        // pointer may be null.
        let done = unsafe {
            CopyFileExW(
                from.as_ptr(),
                to.as_ptr(),
                Some(routine),
                data.cast_const().cast(),
                std::ptr::null_mut(),
                0,
            )
        };
        // Read before anything else can replace the thread's last error.
        let error = (done == 0).then(io::Error::last_os_error);
        if let Some(payload) = watching.panic.take() {
            resume_unwind(payload);
        }
        match error {
            None => Ok(()),
            Some(_) if watching.stopped => Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the copy was stopped",
            )),
            Some(error) => Err(error),
        }
    }

    /// `path` as a NUL-terminated UTF-16 string, in verbatim form when it is long.
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a path cannot hold a NUL",
            ));
        }
        if !starts_with(&units, r"\\?\") && !starts_with(&units, r"\??\") {
            let full: Vec<u16> = std::path::absolute(path)?
                .as_os_str()
                .encode_wide()
                .collect();
            if full.len() >= LEGACY_MAX_PATH {
                units = verbatim(&full);
            }
        }
        units.push(0);
        Ok(units)
    }

    fn starts_with(units: &[u16], text: &str) -> bool {
        let mut at = units.iter();
        text.encode_utf16().all(|unit| at.next() == Some(&unit))
    }

    /// The verbatim form of an absolute path: `\\?\C:\...`, or `\\?\UNC\server\share\...`.
    pub(super) fn verbatim(full: &[u16]) -> Vec<u16> {
        let joined = |prefix: &str, rest: &[u16]| {
            prefix
                .encode_utf16()
                .chain(rest.iter().copied())
                .collect::<Vec<u16>>()
        };
        if starts_with(full, r"\\?\") || starts_with(full, r"\??\") {
            full.to_vec()
        } else if starts_with(full, r"\\.\") {
            joined(r"\\?\", full.get(4..).unwrap_or_default())
        } else if starts_with(full, r"\\") {
            joined(r"\\?\UNC\", full.get(2..).unwrap_or_default())
        } else {
            joined(r"\\?\", full)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::Temp;

    #[test]
    fn a_path_past_260_characters_is_copied() {
        let temp = Temp::new("long");
        let mut deep = temp.0.clone();
        for letter in ["a", "b", "c"] {
            deep.push(letter.repeat(100));
        }
        std::fs::create_dir_all(&deep).expect("the standard library makes long paths");
        let (from, to) = (deep.join("source.bin"), deep.join("copy.bin"));
        assert!(to.as_os_str().len() > 300);
        std::fs::write(&from, b"long enough").unwrap();
        let mut last = 0;
        copy_with_progress(&from, &to, &mut |bytes| {
            last = bytes;
            true
        })
        .expect("copies");
        assert_eq!(std::fs::read(&to).unwrap(), b"long enough");
        assert_eq!(last, 11);
    }

    #[cfg(windows)]
    #[test]
    fn a_stopped_copy_leaves_no_file_and_the_source_alone() {
        let temp = Temp::new("stop");
        let (from, to) = (temp.0.join("big.bin"), temp.0.join("half.bin"));
        std::fs::write(&from, vec![7u8; 4 * 1024 * 1024]).unwrap();
        let error = copy_with_progress(&from, &to, &mut |_| false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert!(!to.exists());
        assert_eq!(std::fs::metadata(&from).unwrap().len(), 4 * 1024 * 1024);
    }

    #[cfg(windows)]
    #[test]
    fn long_drive_and_share_paths_get_their_verbatim_form() {
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let form = |text: &str| String::from_utf16_lossy(&win::verbatim(&units(text)));
        assert_eq!(form(r"C:\a\b"), r"\\?\C:\a\b");
        assert_eq!(form(r"\\server\share\a"), r"\\?\UNC\server\share\a");
        assert_eq!(form(r"\\?\C:\a"), r"\\?\C:\a");
        assert_eq!(form(r"\\.\C:\a"), r"\\?\C:\a");
    }
}
