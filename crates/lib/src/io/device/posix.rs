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

//! Raw block devices on Linux and macOS (Y3 F3): positional reads and writes
//! over an open descriptor, and the one flow that opens a range for writing.
//!
//! The platform modules (`linux`, `macos`) supply four things through
//! [`sys`]: the disk's geometry, the refusal while a volume of the disk is
//! mounted, and the descriptor itself (read-only, or read-write through
//! `O_EXCL` / `authopen` / udisks2). Everything else, the guard included, is
//! here and the same on both. No `unsafe`: positional I/O is
//! `std::os::unix::fs::FileExt`.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use super::{MountedVolume, is_legal_sector_size, read_aligned, write_guard};
use crate::error::{Error, IoContext, Result};
use crate::io::block::check_range;

#[cfg(target_os = "linux")]
use super::linux as sys;
#[cfg(target_os = "macos")]
use super::macos as sys;

/// How a device is opened, which decides whether the system may ask the
/// person for their password (Y4 F5). A background read (the listing, the
/// scan at startup and every poll) must never put up a dialog, or each disk
/// would ask once a few seconds; a person's own action may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    /// Read-only, never asking: without the right, `AccessDenied`.
    Read,
    /// Read-only for an action the person took (Enable writing's guard):
    /// polkit or `authopen` may ask.
    ReadAsked,
    /// Read-write, always for the person's own action: may ask.
    Write,
}

/// The size of a device and its logical sector size, as the platform reports
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Geometry {
    pub(super) len: u64,
    pub(super) sector_size: u32,
}

impl Geometry {
    /// Checks what the platform said: a legal sector size and a non-empty
    /// size that is a whole number of sectors.
    pub(super) fn checked(len: u64, sector_size: u32) -> io::Result<Self> {
        let bad = |what| io::Error::new(io::ErrorKind::InvalidData, what);
        if !is_legal_sector_size(sector_size) {
            return Err(bad("the sector size of the device is unusable"));
        }
        if len == 0 || !len.is_multiple_of(u64::from(sector_size)) {
            return Err(bad(
                "the size of the device is not a whole number of sectors",
            ));
        }
        Ok(Self { len, sector_size })
    }
}

fn path_context(op: &'static str, path: &Path) -> IoContext {
    IoContext::Path {
        op,
        path: path.to_path_buf(),
    }
}

/// A device opened for reading.
#[derive(Debug)]
pub(super) struct Source {
    file: File,
    geometry: Geometry,
}

impl Source {
    pub(super) fn len(&self) -> u64 {
        self.geometry.len
    }

    pub(super) fn sector_size(&self) -> u32 {
        self.geometry.sector_size
    }

    pub(super) fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        read_range(&self.file, self.geometry, 0, offset, buf)
    }
}

/// Reads `buf` at `offset` of the range that starts at `start` on the device
/// and is `geometry.len - start` long at most; the caller bounds the range.
fn read_range(
    file: &File,
    geometry: Geometry,
    start: u64,
    offset: u64,
    buf: &mut [u8],
) -> Result<()> {
    let range = geometry.len.saturating_sub(start);
    check_range(offset, buf.len(), range)?;
    if buf.is_empty() {
        return Ok(());
    }
    let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
    let base = start.checked_add(offset).ok_or(Error::OutOfBounds {
        offset,
        len,
        size: range,
    })?;
    read_aligned(base, buf, geometry.sector_size, |at, chunk| {
        file.read_exact_at(chunk, at)
    })
    .map_err(|e| Error::io(IoContext::Read { offset, len }, e))
}

/// Opens the device at `path` for reading only, never asking for a password.
pub(super) fn open(path: &Path) -> Result<Source> {
    open_with(path, Access::Read)
}

fn open_with(path: &Path, access: Access) -> Result<Source> {
    let geometry = sys::geometry(path)?;
    let file = sys::open_file(path, access)?;
    Ok(Source { file, geometry })
}

/// A byte range of a device opened for reading and writing.
#[derive(Debug)]
pub(super) struct Writable {
    file: File,
    geometry: Geometry,
    start: u64,
    len: u64,
    /// Held across one read-modify-write of a partial sector.
    lock: std::sync::Mutex<()>,
}

impl Writable {
    pub(super) fn len(&self) -> u64 {
        self.len
    }

    pub(super) fn sector_size(&self) -> u32 {
        self.geometry.sector_size
    }

    pub(super) fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let range = Geometry {
            len: self.start.saturating_add(self.len),
            ..self.geometry
        };
        read_range(&self.file, range, self.start, offset, buf)
    }

    /// Writes `buf` at `offset` of the range, at any offset and length: a
    /// partial sector at either end is read, patched and written back
    /// (`write_aligned`, the helper's tested widening), under one lock so
    /// that two writers cannot patch the same sector at once. The write never
    /// leaves the range.
    pub(super) fn write_at(&self, offset: u64, buf: &[u8]) -> Result<()> {
        check_range(offset, buf.len(), self.len)?;
        if buf.is_empty() {
            return Ok(());
        }
        let _one_at_a_time = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::ipc::write_aligned(
            offset,
            buf,
            self.geometry.sector_size,
            self.len,
            |at, out| self.read_at(at, out),
            |at, bytes| self.write_sectors(at, bytes),
        )
    }

    /// Writes whole sectors at a sector-aligned `offset` of the range.
    fn write_sectors(&self, offset: u64, buf: &[u8]) -> Result<()> {
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        let write_error = |e| Error::io(IoContext::Write { offset, len }, e);
        let sector = u64::from(self.geometry.sector_size);
        if !offset.is_multiple_of(sector) || !len.is_multiple_of(sector) {
            return Err(write_error(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a write to a drive must be sector-aligned",
            )));
        }
        let base = self.start.checked_add(offset).ok_or(Error::OutOfBounds {
            offset,
            len,
            size: self.len,
        })?;
        // `write_all_at` loops over short writes and retries `Interrupted`;
        // a write that makes no progress is an error, so the loop ends.
        self.file.write_all_at(buf, base).map_err(write_error)
    }

    pub(super) fn flush(&self) -> Result<()> {
        self.file
            .sync_all()
            .map_err(|e| Error::io(path_context("flushing", Path::new("the drive")), e))
    }
}

/// Opens `len` bytes at `start` of the disk at `path` for writing, in this
/// order: the platform refuses while a volume of the disk is mounted; the
/// disk is read **read-only** and the guard decides about the range (one
/// whole partition of the right kind, an NTFS, BitLocker, APFS or HFS
/// signature); only then is a write handle opened, and its geometry must
/// agree with what the guard saw. A refusal never gets a write handle.
pub(super) fn open_writable(
    path: &Path,
    start: u64,
    len: u64,
    container: bool,
) -> Result<Writable> {
    sys::ensure_unmounted(path)?;
    // Enable writing is the person's own action: the guard's read may ask.
    let source = super::DeviceSource {
        inner: open_with(path, Access::ReadAsked)?,
    };
    write_guard::check_writable_full(
        &source,
        path,
        &[],
        start,
        len,
        !cfg!(target_os = "macos"),
        container,
    )?;
    let geometry = source.inner.geometry;
    let file = sys::open_file(path, Access::Write)?;
    // The guard checked the range against the geometry it read; nothing can
    // make the two differ except a device that changed under us.
    let inside = start
        .checked_add(len)
        .is_some_and(|end| end <= geometry.len);
    if !inside {
        return Err(Error::io(
            path_context("opening for writing", path),
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the range does not fit the drive",
            ),
        ));
    }
    Ok(Writable {
        file,
        geometry,
        start,
        len,
        lock: std::sync::Mutex::new(()),
    })
}

/// The refusal used by the platforms when a volume is in the way.
pub(super) fn mounted_refusal(volumes: &[MountedVolume], what: &str) -> Error {
    let first = volumes
        .first()
        .map(|v| v.device.display().to_string())
        .unwrap_or_default();
    let more = volumes.len().saturating_sub(1);
    let reason = if more == 0 {
        format!("{first} {what}: unmount it first")
    } else {
        format!("{first} and {more} more volume(s) of this disk {what}: unmount them first")
    };
    Error::ReadOnly {
        reason: reason.into(),
    }
}

/// The mounted volumes of the disk at `path`.
pub(super) fn mounted_volumes(path: &Path) -> Result<Vec<MountedVolume>> {
    sys::mounted_volumes(path)
}

/// Unmounts one volume.
pub(super) fn unmount(volume: &Path) -> Result<()> {
    sys::unmount(volume)
}

/// Mounts one volume again.
pub(super) fn mount(volume: &Path) -> Result<PathBuf> {
    sys::mount(volume)
}
