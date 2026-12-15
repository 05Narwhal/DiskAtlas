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

//! A file two processes share, for the frames of the 3D helper (Y5 S2, S2b).
//!
//! The app creates the file and sizes it; the helper maps the same file and writes a frame into
//! it, then says so on its pipe; the app reads the frame out with ordinary positional reads and
//! only then asks for the next one. The pipe messages are the only synchronisation, so the two
//! sides never touch the frame at the same time.
//!
//! Only the helper maps the file. The app never does: a mapping is read with plain loads, and on
//! Linux a helper that truncated the file under it would turn the app's next load into SIGBUS and
//! kill the app. A positional read of a truncated file is an `UnexpectedEof` error instead, which
//! the session turns into a replaced helper (S2b). A helper that is truncated under *its* mapping
//! can die of SIGBUS: that is a helper crash, which the app already survives.
//!
//! This is the one file of the viewer with `unsafe` (the helper's mapping, below).

#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use memmap2::MmapMut;

/// A frame file of fixed size.
pub struct Frames {
    /// The helper's writable view; `None` on the app's side, which only reads.
    map: Option<MmapMut>,
    /// The file, removed by the creator when this is dropped.
    path: PathBuf,
    owner: bool,
    file: File,
    len: usize,
}

impl Frames {
    /// Creates `path` with room for `len` bytes (the app's side: no mapping).
    pub fn create(path: &Path, len: usize) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        file.set_len(len as u64)?;
        Ok(Self {
            map: None,
            path: path.to_path_buf(),
            owner: true,
            file,
            len,
        })
    }

    /// Maps the existing file at `path` for writing (the helper's side; at least `len` bytes).
    pub fn open(path: &Path, len: usize) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let have = file.metadata()?.len();
        if have < len as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the frame file is smaller than the frame",
            ));
        }
        // SAFETY: the file is private to this app and its helper, in a folder of the app's own
        // making. The helper writes only between a request and its reply and the app reads only
        // after the reply, so no byte is read while the other process writes it; a process that
        // broke that would garble pixels but cannot make an access out of bounds, because the
        // mapping's length is fixed here and every `write` is checked against it. The app never
        // maps the file, so a truncation can at worst stop this helper (SIGBUS), not the app.
        let map = unsafe { MmapMut::map_mut(&file)? };
        let len = map.len();
        Ok(Self {
            map: Some(map),
            path: path.to_path_buf(),
            owner: false,
            file,
            len,
        })
    }

    /// Bytes the frame file holds.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the file holds nothing.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Copies the first `len` bytes out of the file with positional reads. An error (never a
    /// signal) when `len` is more than the file holds, now or because it was truncated.
    pub fn copy_out(&self, len: usize) -> io::Result<Vec<u8>> {
        if len > self.len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the frame is outside its file",
            ));
        }
        let mut bytes = vec![0_u8; len];
        read_exact_at(&self.file, &mut bytes, 0)?;
        Ok(bytes)
    }

    /// The first `len` bytes, to write a frame; `None` when the frame would not fit or this
    /// is the app's side, which does not map the file.
    pub fn write(&mut self, len: usize) -> Option<&mut [u8]> {
        self.map.as_mut()?.get_mut(..len)
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

impl Drop for Frames {
    fn drop(&mut self) {
        if self.owner {
            std::fs::remove_file(&self.path).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_written_by_the_helper_is_read_by_the_app_and_oversize_is_refused() {
        let path = std::env::temp_dir().join(format!("da-s2-shm-{}", std::process::id()));
        let app = Frames::create(&path, 64).unwrap();
        let mut helper = Frames::open(&path, 64).unwrap();
        helper.write(16).unwrap().copy_from_slice(&[7; 16]);
        assert_eq!(app.copy_out(16).unwrap(), vec![7; 16]);
        assert!(app.copy_out(65).is_err() && helper.write(65).is_none());
        assert!(Frames::open(&path, 65).is_err(), "a short file is refused");
        drop(helper);
        drop(app);
        assert!(!path.exists(), "the creator removes it");
    }

    /// A helper that truncates the frame file must give the app an error, not SIGBUS: the app
    /// holds no mapping to fault on.
    #[test]
    fn a_truncated_frame_file_is_an_error_not_a_signal() {
        let path = std::env::temp_dir().join(format!("da-s2b-trunc-{}", std::process::id()));
        let app = Frames::create(&path, 4096).unwrap();
        // Only the file is shortened (as a misbehaving helper could), the app's view is unchanged.
        let other = OpenOptions::new().write(true).open(&path).unwrap();
        other.set_len(8).unwrap();
        let error = app.copy_out(4096).expect_err("the frame is gone");
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        drop(other);
        drop(app);
    }
}
