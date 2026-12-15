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

//! A file two processes map, for the frames of the 3D helper (Y5 S2).
//!
//! The app creates the file and sizes it; the helper maps the same file and writes a frame into
//! it, then says so on its pipe; the app reads the frame, copies it out, and only then asks for
//! the next one. The pipe messages are the only synchronisation, and they keep the two sides
//! from touching the mapping at the same time, so there is never a reader and a writer at once.
//!
//! This is the one file of the viewer with `unsafe`: mapping a file is unsafe because another
//! process could change it under a slice. Here the other process is our own helper, it writes
//! only between a request and its reply, and a helper that breaks that can at worst garble
//! pixels (never an index or a length: those are checked against `len()` after each reply).

#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use memmap2::MmapMut;

/// A mapped file of fixed size.
pub struct Frames {
    map: MmapMut,
    /// The file, removed by the creator when this is dropped.
    path: PathBuf,
    owner: bool,
    _file: File,
}

impl Frames {
    /// Creates `path` with room for `len` bytes and maps it.
    pub fn create(path: &Path, len: usize) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        file.set_len(len as u64)?;
        Self::map(file, path, true)
    }

    /// Maps the existing file at `path` (at least `len` bytes long).
    pub fn open(path: &Path, len: usize) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        if file.metadata()?.len() < len as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the frame file is smaller than the frame",
            ));
        }
        Self::map(file, path, false)
    }

    fn map(file: File, path: &Path, owner: bool) -> io::Result<Self> {
        // SAFETY: the file is private to this app and its helper, in a folder of the app's own
        // making; the helper writes only between a request and its reply, and the app reads
        // only after the reply and before the next request, so no slice of the mapping is read
        // while the other process writes it. A process that broke this would garble pixels but
        // cannot make a read out of bounds, because the mapping's length is fixed here. The
        // helper is not trusted beyond that: on Windows a mapped file cannot be truncated, but on
        // Linux a helper that truncated the file would make the app's next read of the mapping
        // raise SIGBUS (open item for unit S2b; the helper's own code never truncates).
        let map = unsafe { MmapMut::map_mut(&file)? };
        Ok(Self {
            map,
            path: path.to_path_buf(),
            owner,
            _file: file,
        })
    }

    /// Bytes mapped.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether nothing is mapped.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The first `len` bytes, to read a frame; `None` when the frame would not fit.
    pub fn read(&self, len: usize) -> Option<&[u8]> {
        self.map.get(..len)
    }

    /// The first `len` bytes, to write a frame; `None` when the frame would not fit.
    pub fn write(&mut self, len: usize) -> Option<&mut [u8]> {
        self.map.get_mut(..len)
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }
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
    fn a_frame_written_by_one_mapping_is_read_by_the_other_and_oversize_is_refused() {
        let path = std::env::temp_dir().join(format!("da-s2-shm-{}", std::process::id()));
        let mut app = Frames::create(&path, 64).unwrap();
        let mut helper = Frames::open(&path, 64).unwrap();
        helper.write(16).unwrap().copy_from_slice(&[7; 16]);
        assert_eq!(app.read(16).unwrap(), &[7; 16]);
        assert!(app.read(65).is_none() && app.write(65).is_none());
        assert!(Frames::open(&path, 65).is_err(), "a short file is refused");
        drop(helper);
        drop(app);
        assert!(!path.exists(), "the creator removes it");
    }
}
