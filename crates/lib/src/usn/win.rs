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

//! Read-only access to an NTFS volume's MFT enumeration and change journal.
//!
//! The volume is opened with `GENERIC_READ` only (never write access). Every
//! `unsafe` block is a single Win32 call on a buffer or struct this file owns;
//! output lengths are clamped to the buffer before anything is sliced.

use std::io;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    FSCTL_ENUM_USN_DATA, FSCTL_GET_NTFS_FILE_RECORD, FSCTL_QUERY_USN_JOURNAL,
    FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V1, NTFS_FILE_RECORD_INPUT_BUFFER,
    READ_USN_JOURNAL_DATA_V1,
};

use super::record::{Record, Records, folder_security_id, parse_enum_head, parse_journal_head};
use super::{UsnError, UsnTree};

const ERROR_INVALID_FUNCTION: i32 = 1;
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_HANDLE_EOF: i32 = 38;
const ERROR_JOURNAL_DELETE_IN_PROGRESS: i32 = 1178;
const ERROR_JOURNAL_NOT_ACTIVE: i32 = 1179;
const ERROR_JOURNAL_ENTRY_DELETED: i32 = 1181;

/// Bytes of the reusable output buffer (1 MiB).
const BUF_LEN: usize = 1024 * 1024;
/// Calls an enumeration or a journal read may make before it gives up.
const MAX_CALLS: u32 = 1 << 24;

/// What `FSCTL_QUERY_USN_JOURNAL` reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalInfo {
    /// Identifies this journal; changes if it is deleted and recreated.
    pub journal_id: u64,
    /// Oldest USN still in the journal.
    pub first_usn: i64,
    /// USN the next change will get.
    pub next_usn: i64,
}

/// Closes the handle once. The pointer is kept as an address so the guard is `Send + Sync`.
struct Handle(usize);

impl Handle {
    fn raw(&self) -> HANDLE {
        std::ptr::with_exposed_provenance_mut(self.0)
    }
}

impl Drop for Handle {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful CreateFileW, is owned by this
        // guard alone and is closed only here.
        unsafe {
            CloseHandle(self.raw());
        }
    }
}

/// An open NTFS volume.
pub struct Volume {
    handle: Handle,
    root_frn: u128,
}

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

fn map_error(what: &'static str, e: io::Error) -> UsnError {
    match e.raw_os_error() {
        Some(ERROR_ACCESS_DENIED) => UsnError::AccessDenied,
        Some(ERROR_INVALID_FUNCTION) => UsnError::NotNtfs,
        Some(ERROR_JOURNAL_NOT_ACTIVE | ERROR_JOURNAL_DELETE_IN_PROGRESS) => UsnError::NoJournal,
        Some(ERROR_JOURNAL_ENTRY_DELETED) => UsnError::Purged,
        _ => UsnError::Io { what, source: e },
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[allow(unsafe_code)]
fn open(path: &str, access: u32) -> Result<Handle, UsnError> {
    let path = wide(path);
    // SAFETY: `path` is NUL-terminated and outlives the call; the security
    // attributes and template are null, which the API allows.
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(map_error("open volume", last_error()));
    }
    Ok(Handle(h.expose_provenance()))
}

#[allow(unsafe_code)]
/// `DeviceIoControl` with an input struct (or none) and an output buffer;
/// returns the output length, clamped to the buffer.
fn ioctl(
    h: &Handle,
    code: u32,
    input: *const core::ffi::c_void,
    input_len: usize,
    out: &mut [u8],
) -> io::Result<usize> {
    let mut returned: u32 = 0;
    let input_len = u32::try_from(input_len).unwrap_or(0);
    let out_len = u32::try_from(out.len()).unwrap_or(u32::MAX);
    // SAFETY: `input` is null or points to `input_len` readable bytes owned by the
    // caller for the call; `out` is a live mutable buffer of `out_len` bytes;
    // `returned` is a local; no OVERLAPPED is passed, so the call is synchronous.
    let ok = unsafe {
        DeviceIoControl(
            h.raw(),
            code,
            input,
            input_len,
            out.as_mut_ptr().cast(),
            out_len,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(usize::try_from(returned).map_or(out.len(), |n| n.min(out.len())))
}

/// The 64-bit file reference number of an open file.
#[allow(unsafe_code)]
fn file_index(h: &Handle) -> io::Result<u128> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `h` is a valid open handle and `info` is a local struct of the size
    // the API writes.
    let ok = unsafe { GetFileInformationByHandle(h.raw(), &mut info) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok((u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow))
}

fn le_u64(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..)?
        .first_chunk::<8>()
        .map(|c| u64::from_le_bytes(*c))
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), UsnError> {
    if cancel.load(Ordering::Relaxed) {
        Err(UsnError::Cancelled)
    } else {
        Ok(())
    }
}

impl Volume {
    /// Opens `\\.\X:` for reading and learns the root folder's reference number.
    pub fn open(drive: char) -> Result<Self, UsnError> {
        if !drive.is_ascii_alphabetic() {
            return Err(UsnError::BadDrive);
        }
        let letter = drive.to_ascii_uppercase();
        let handle = open(&format!(r"\\.\{letter}:"), GENERIC_READ)?;
        // The root directory, opened for attributes only, gives the reference
        // number its children's records name as their parent.
        let root = open(&format!(r"{letter}:\"), 0)?;
        let root_frn = file_index(&root).map_err(|e| map_error("root file id", e))?;
        Ok(Self { handle, root_frn })
    }

    /// The root folder's reference number, the `root_frn` for [`UsnTree::scan`].
    pub fn root_frn(&self) -> u128 {
        self.root_frn
    }

    /// The NTFS security id of the folder `frn`: folders with the same id
    /// have the same security descriptor, so one of them is enough to read it.
    /// `None` when it has none or its record cannot be read. One call reads one
    /// MFT record; no file is opened.
    pub fn folder_security_id(&self, frn: u128) -> Option<u32> {
        // The output: the reference number (8 bytes), the record's length (4),
        // then a record of at most 4 KiB.
        const HEAD: usize = 12;
        let frn = u64::try_from(frn).ok()?;
        let number = frn & 0x0000_FFFF_FFFF_FFFF;
        let input = NTFS_FILE_RECORD_INPUT_BUFFER {
            FileReferenceNumber: i64::try_from(number).ok()?,
        };
        let mut out = [0u8; HEAD + 4096 + 4];
        let n = ioctl(
            &self.handle,
            FSCTL_GET_NTFS_FILE_RECORD,
            std::ptr::from_ref(&input).cast(),
            size_of::<NTFS_FILE_RECORD_INPUT_BUFFER>(),
            &mut out,
        )
        .ok()?;
        let got = out.get(..n)?;
        // A record that is not in use answers with an earlier one.
        if le_u64(got, 0)? & 0x0000_FFFF_FFFF_FFFF != number {
            return None;
        }
        let length = u32::from_le_bytes(*got.get(8..)?.first_chunk::<4>()?);
        let record = got.get(HEAD..)?;
        let record = record.get(..usize::try_from(length).ok()?.min(record.len()))?;
        folder_security_id(record, frn)
    }

    /// The journal's id and range.
    pub fn query(&self) -> Result<JournalInfo, UsnError> {
        // Room for the largest USN_JOURNAL_DATA the system may answer with.
        let mut out = [0u8; 256];
        let n = ioctl(&self.handle, FSCTL_QUERY_USN_JOURNAL, null(), 0, &mut out)
            .map_err(|e| map_error("query journal", e))?;
        let got = out.get(..n).unwrap_or(&[]);
        // USN_JOURNAL_DATA: UsnJournalID, FirstUsn, NextUsn (the V0 prefix of every version).
        let (Some(id), Some(first), Some(next)) = (le_u64(got, 0), le_u64(got, 8), le_u64(got, 16))
        else {
            return Err(UsnError::Stalled("short journal query answer"));
        };
        Ok(JournalInfo {
            journal_id: id,
            first_usn: i64::from_le_bytes(first.to_le_bytes()),
            next_usn: i64::from_le_bytes(next.to_le_bytes()),
        })
    }

    /// Reads the whole MFT into `tree` with `FSCTL_ENUM_USN_DATA`.
    ///
    /// Bounded by a call cap and by the start reference strictly increasing.
    pub fn enumerate(&self, cancel: &AtomicBool, tree: &mut UsnTree) -> Result<(), UsnError> {
        let mut buf = vec![0u8; BUF_LEN];
        let mut start: u64 = 0;
        for call in 0..MAX_CALLS {
            check_cancel(cancel)?;
            let input = MFT_ENUM_DATA_V1 {
                StartFileReferenceNumber: start,
                LowUsn: 0,
                HighUsn: i64::MAX,
                MinMajorVersion: 2,
                MaxMajorVersion: 3,
            };
            let n = match ioctl(
                &self.handle,
                FSCTL_ENUM_USN_DATA,
                std::ptr::from_ref(&input).cast(),
                size_of::<MFT_ENUM_DATA_V1>(),
                &mut buf,
            ) {
                Ok(n) => n,
                Err(e) if e.raw_os_error() == Some(ERROR_HANDLE_EOF) => return Ok(()),
                Err(e) => return Err(map_error("enumerate MFT", e)),
            };
            let (next, body) = parse_enum_head(buf.get(..n).unwrap_or(&[]))?;
            for rec in Records::new(body) {
                tree.insert(&rec?)?;
            }
            if (next <= start && call > 0) || next == 0 {
                return Err(UsnError::Stalled("start reference did not increase"));
            }
            start = next;
        }
        Err(UsnError::Stalled("too many enumeration calls"))
    }

    /// Calls `visit` with every journal record from `since_usn` to the end and
    /// returns the USN to continue from. Never blocks waiting for new records.
    ///
    /// Fails with `JournalChanged` when `journal_id` is not the journal's id and
    /// `Purged` when `since_usn` is older than its first entry.
    pub fn read_changes(
        &self,
        journal_id: u64,
        since_usn: i64,
        cancel: &AtomicBool,
        visit: &mut dyn FnMut(&Record<'_>) -> Result<(), UsnError>,
    ) -> Result<i64, UsnError> {
        let info = self.query()?;
        if info.journal_id != journal_id {
            return Err(UsnError::JournalChanged);
        }
        if since_usn < info.first_usn {
            return Err(UsnError::Purged);
        }
        let mut buf = vec![0u8; BUF_LEN];
        let mut next = since_usn;
        for _ in 0..MAX_CALLS {
            check_cancel(cancel)?;
            let input = READ_USN_JOURNAL_DATA_V1 {
                StartUsn: next,
                ReasonMask: u32::MAX,
                ReturnOnlyOnClose: 0,
                Timeout: 0,
                BytesToWaitFor: 0,
                UsnJournalID: journal_id,
                MinMajorVersion: 2,
                MaxMajorVersion: 3,
            };
            let n = ioctl(
                &self.handle,
                FSCTL_READ_USN_JOURNAL,
                std::ptr::from_ref(&input).cast(),
                size_of::<READ_USN_JOURNAL_DATA_V1>(),
                &mut buf,
            )
            .map_err(|e| map_error("read journal", e))?;
            let (new_next, body) = parse_journal_head(buf.get(..n).unwrap_or(&[]))?;
            for rec in Records::new(body) {
                visit(&rec?)?;
            }
            if new_next <= next {
                return Ok(next);
            }
            next = new_next;
        }
        Err(UsnError::Stalled("too many journal reads"))
    }
}
