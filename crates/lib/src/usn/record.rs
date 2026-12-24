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

//! `USN_RECORD_V2` and `USN_RECORD_V3`, read in place (little-endian).
//!
//! ```text
//! common  0 RecordLength u32   4 MajorVersion u16   6 MinorVersion u16
//! v2      8 FRN u64   16 ParentFRN u64   24 Usn i64   32 TimeStamp i64
//!         40 Reason u32   44 SourceInfo u32   48 SecurityId u32
//!         52 FileAttributes u32   56 FileNameLength u16   58 FileNameOffset u16   (60 bytes)
//! v3      8 FRN 16 bytes   24 ParentFRN 16 bytes   40 Usn i64   48 TimeStamp i64
//!         56 Reason u32   60 SourceInfo u32   64 SecurityId u32
//!         68 FileAttributes u32   72 FileNameLength u16   74 FileNameOffset u16  (76 bytes)
//! ```
//!
//! A 128-bit id is read as a little-endian `u128`; a v2 id widens to the
//! same value, so one type serves both versions.

use atlas_ntfs::attr::{Attrs, Body, StdInfo};
use atlas_ntfs::record::{FILE_MAGIC, IN_USE, IS_DIR, REF_MASK};

/// The attribute type of `$STANDARD_INFORMATION`.
const STANDARD_INFORMATION: u32 = 0x10;

/// `FILE_ATTRIBUTE_DIRECTORY`.
pub const ATTR_DIRECTORY: u32 = 0x10;
/// `USN_REASON_FILE_DELETE`.
pub const REASON_FILE_DELETE: u32 = 0x0000_0200;
/// `USN_REASON_SECURITY_CHANGE`: the entry's security descriptor changed.
pub const REASON_SECURITY_CHANGE: u32 = 0x0000_0800;
/// `USN_REASON_RENAME_OLD_NAME`.
pub const REASON_RENAME_OLD_NAME: u32 = 0x0000_1000;
/// `USN_REASON_CLOSE`: the last handle was closed, and the reasons start anew.
pub const REASON_CLOSE: u32 = 0x8000_0000;

const V2_HEADER: usize = 60;
const V3_HEADER: usize = 76;
/// Smallest `RecordLength` that still holds the length and version fields.
const MIN_LEN: usize = 8;

/// A record that cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    /// Fewer bytes than a length field, or than the record's own length.
    #[error("truncated record at byte {offset}")]
    Truncated {
        /// Offset of the record in the buffer.
        offset: usize,
    },
    /// `RecordLength` below the version's header (zero included).
    #[error("record length {len} at byte {offset} is too small")]
    BadLength {
        /// Offset of the record in the buffer.
        offset: usize,
        /// The length field.
        len: u32,
    },
    /// The name is empty, odd in length, or outside the record.
    #[error("bad file name in the record at byte {offset}")]
    BadName {
        /// Offset of the record in the buffer.
        offset: usize,
    },
    /// A buffer head (next start FRN or next USN) is missing.
    #[error("buffer shorter than its 8-byte head")]
    NoHead,
}

fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..)?
        .first_chunk::<2>()
        .map(|c| u16::from_le_bytes(*c))
}

fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..)?
        .first_chunk::<4>()
        .map(|c| u32::from_le_bytes(*c))
}

fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    b.get(off..)?
        .first_chunk::<8>()
        .map(|c| u64::from_le_bytes(*c))
}

fn u128_at(b: &[u8], off: usize) -> Option<u128> {
    b.get(off..)?
        .first_chunk::<16>()
        .map(|c| u128::from_le_bytes(*c))
}

/// The security id of the folder `frn` in its raw MFT record, as
/// `FSCTL_GET_NTFS_FILE_RECORD` returns it. Folders with the same id have the
/// same security descriptor. `None` unless the record is that very folder (in
/// use, a directory, the same sequence number) and its `$STANDARD_INFORMATION`
/// is the NTFS 3.0 form with an id.
pub fn folder_security_id(record: &[u8], frn: u64) -> Option<u32> {
    let flags = u16_at(record, 0x16)?;
    let folder = IN_USE | IS_DIR;
    if u32_at(record, 0)? != FILE_MAGIC
        || flags & folder != folder
        || u64::from(u16_at(record, 0x10)?) != frn >> 48
    {
        return None;
    }
    let first = usize::from(u16_at(record, 0x14)?);
    let used = usize::try_from(u32_at(record, 0x18)?).ok()?;
    // `$STANDARD_INFORMATION` is the first attribute: it ends inside the first
    // sector, so the update sequence does not matter here.
    let attr = Attrs::new(record, first, used, frn & REF_MASK)
        .next()?
        .ok()?;
    match attr.body {
        Body::Resident(value) if attr.ty == STANDARD_INFORMATION => StdInfo::parse(value)
            .ok()?
            .security_id
            .filter(|&id| id != 0),
        _ => None,
    }
}

/// The next start FRN at the head of an `FSCTL_ENUM_USN_DATA` output, and the records after it.
pub fn parse_enum_head(buf: &[u8]) -> Result<(u64, &[u8]), RecordError> {
    let next = u64_at(buf, 0).ok_or(RecordError::NoHead)?;
    Ok((next, buf.get(8..).unwrap_or(&[])))
}

/// The next USN at the head of an `FSCTL_READ_USN_JOURNAL` output, and the records after it.
pub fn parse_journal_head(buf: &[u8]) -> Result<(i64, &[u8]), RecordError> {
    let next = u64_at(buf, 0).ok_or(RecordError::NoHead)?;
    // Same eight bytes, read as a signed USN.
    Ok((
        i64::from_le_bytes(next.to_le_bytes()),
        buf.get(8..).unwrap_or(&[]),
    ))
}

/// One parsed record, borrowing its name from the buffer.
#[derive(Debug, Clone, Copy)]
pub struct Record<'a> {
    /// File reference number.
    pub frn: u128,
    /// The folder's reference number.
    pub parent: u128,
    /// Position of this record in the journal.
    pub usn: i64,
    /// `USN_REASON_*` bits.
    pub reason: u32,
    /// `FILE_ATTRIBUTE_*` bits.
    pub attributes: u32,
    name: &'a [u8],
}

impl Record<'_> {
    /// True for a folder.
    pub fn is_dir(&self) -> bool {
        self.attributes & ATTR_DIRECTORY != 0
    }

    /// True when the record reports the file's deletion.
    pub fn is_delete(&self) -> bool {
        self.reason & REASON_FILE_DELETE != 0
    }

    /// True for the record that names the file before a rename.
    pub fn is_rename_old(&self) -> bool {
        self.reason & REASON_RENAME_OLD_NAME != 0
    }

    /// Length of the name in UTF-16 units (at least 1).
    pub fn name_units(&self) -> usize {
        self.name.len() / 2
    }

    /// The name's UTF-16 units.
    pub fn units(&self) -> impl Iterator<Item = u16> + '_ {
        self.name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
    }

    /// Replaces `out` with the name; unpaired surrogates become U+FFFD.
    pub fn write_name(&self, out: &mut String) {
        out.clear();
        out.extend(
            char::decode_utf16(self.units()).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)),
        );
    }

    /// The name as a new string.
    pub fn name(&self) -> String {
        let mut s = String::with_capacity(self.name.len() / 2);
        self.write_name(&mut s);
        s
    }
}

/// Iterator over the records in a buffer.
///
/// Records of an unknown version are skipped by their length. The first
/// error ends the iteration: nothing after a bad length can be trusted.
#[derive(Debug, Clone)]
pub struct Records<'a> {
    rest: &'a [u8],
    offset: usize,
    failed: bool,
}

impl<'a> Records<'a> {
    /// Starts at the first record of `buf`.
    pub fn new(buf: &'a [u8]) -> Self {
        Self {
            rest: buf,
            offset: 0,
            failed: false,
        }
    }

    fn fail(&mut self, e: RecordError) -> Option<Result<Record<'a>, RecordError>> {
        self.failed = true;
        Some(Err(e))
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = Result<Record<'a>, RecordError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.failed || self.rest.is_empty() {
                return None;
            }
            let offset = self.offset;
            let Some(len32) = u32_at(self.rest, 0) else {
                return self.fail(RecordError::Truncated { offset });
            };
            let len = usize::try_from(len32).unwrap_or(usize::MAX);
            if len < MIN_LEN {
                return self.fail(RecordError::BadLength { offset, len: len32 });
            }
            if len > self.rest.len() {
                return self.fail(RecordError::Truncated { offset });
            }
            let (rec, tail) = self.rest.split_at(len);
            self.rest = tail;
            self.offset = offset.saturating_add(len);
            let parsed = match u16_at(rec, 4) {
                Some(2) => parse_v2(rec, offset, len32),
                Some(3) => parse_v3(rec, offset, len32),
                // An unknown version (v4 range records, say): skipped by length.
                _ => continue,
            };
            return match parsed {
                Ok(r) => Some(Ok(r)),
                Err(e) => self.fail(e),
            };
        }
    }
}

fn parse_v2(rec: &[u8], offset: usize, len32: u32) -> Result<Record<'_>, RecordError> {
    if rec.len() < V2_HEADER {
        return Err(RecordError::BadLength { offset, len: len32 });
    }
    let bad = RecordError::Truncated { offset };
    let name = name_of(rec, 56, 58, V2_HEADER, offset)?;
    Ok(Record {
        frn: u128::from(u64_at(rec, 8).ok_or(bad)?),
        parent: u128::from(u64_at(rec, 16).ok_or(bad)?),
        usn: i64::from_le_bytes(u64_at(rec, 24).ok_or(bad)?.to_le_bytes()),
        reason: u32_at(rec, 40).ok_or(bad)?,
        attributes: u32_at(rec, 52).ok_or(bad)?,
        name,
    })
}

fn parse_v3(rec: &[u8], offset: usize, len32: u32) -> Result<Record<'_>, RecordError> {
    if rec.len() < V3_HEADER {
        return Err(RecordError::BadLength { offset, len: len32 });
    }
    let bad = RecordError::Truncated { offset };
    let name = name_of(rec, 72, 74, V3_HEADER, offset)?;
    Ok(Record {
        frn: u128_at(rec, 8).ok_or(bad)?,
        parent: u128_at(rec, 24).ok_or(bad)?,
        usn: i64::from_le_bytes(u64_at(rec, 40).ok_or(bad)?.to_le_bytes()),
        reason: u32_at(rec, 56).ok_or(bad)?,
        attributes: u32_at(rec, 68).ok_or(bad)?,
        name,
    })
}

/// The name bytes: non-empty, even in length, at or after the header, inside the record.
fn name_of(
    rec: &[u8],
    len_at: usize,
    off_at: usize,
    header: usize,
    offset: usize,
) -> Result<&[u8], RecordError> {
    let bad = RecordError::BadName { offset };
    let n = usize::from(u16_at(rec, len_at).ok_or(bad)?);
    let o = usize::from(u16_at(rec, off_at).ok_or(bad)?);
    if n == 0 || n % 2 != 0 || o < header {
        return Err(bad);
    }
    let end = o.checked_add(n).ok_or(bad)?;
    rec.get(o..end).ok_or(bad)
}
