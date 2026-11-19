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

//! 7z reader on `sevenz-rust2`: the header is validated here before the
//! crate sees it, the crate parses it with a memory limit, and every entry is
//! decoded from the start of its folder (block) through the output guard.
//!
//! What the crate (0.25.0) already bounds, so that this module does not repeat
//! it (audited 2026-11-19, `reader.rs` and `decoder.rs` of the crate):
//!
//! * `Archive::read_with_memory_limit` (reader.rs 464-505, 629-730) refuses a
//!   next header larger than the file or than the limit, checks the header
//!   offset with checked arithmetic (657-660), verifies the next-header CRC,
//!   and reads an encoded header through `take(limit + 1)` so the decoded
//!   header never exceeds the limit (687-703).
//! * Every count in the header (files 821, names 871, pack streams 1155,
//!   folders 1195, sub-streams 1263-1273, coders 1364, properties 1415) goes
//!   through `bounded_count` against the header length (1520). Coders per
//!   folder are at most 64 and input streams at most 64 (28, 32, 1369,
//!   1411). Bind pairs and packed-stream indexes are range checked
//!   (1455-1500); a cyclic coder graph is refused (2008).
//! * The decoders check their memory before allocating: LZMA dictionary
//!   (decoder.rs 129-137), LZMA2 (152-158), PPMd model (322-328), against the
//!   limit passed to `BlockDecoder::new_with_memory_limit`. AES key
//!   derivation is capped at 2^24 rounds (encryption/aes.rs 188).
//!
//! What the crate does not bound, and what this module does about it:
//!
//! * Tables are sized from header counts that are bounded by the header
//!   *length*, not by what the entries need: a header of N bytes can make the
//!   crate allocate about `N * size_of::<ArchiveEntry>()` (files, reader.rs
//!   826) or `N * size_of::<Block>()` (1203). [`Limits::max_header_bytes`]
//!   bounds N, and it is the only bound.
//! * Nothing limits the decoded output of a folder. Every byte read here,
//!   including entries discarded in a solid folder, counts against a [`Guard`].
//! * The crate's `MaxMemLimited` memory limit is one number for the header and
//!   for each decoder; the header gets `max_header_bytes`, the decoders
//!   `xz_memory_kib`.

use std::io::{self, Read, Write};
use std::sync::Arc;

use sevenz_rust2::{Archive, BlockDecoder, Error as SzError, NtTime, Password};

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::stream::{CHUNK, Guard, Input, SourceReader, from_io};
use super::{Backend, Opened, Rec, Shared};
use crate::error::{CorruptKind, Corruption, Error, Location, Result};
use crate::fs::{NodeKind, Owner, Timestamp};
use crate::io::block::BlockSource;

/// Size of the signature header that starts every 7z archive.
const SIGNATURE_HEADER: u64 = 32;

/// 7-Zip's marker for "the high 16 bits of the attributes hold a unix mode".
const ATTR_UNIX_EXTENSION: u32 = 0x8000;
const ATTR_DIRECTORY: u32 = 0x10;

/// Seconds from 1601-01-01 (the Windows epoch of 7z times) to 1970-01-01.
const WINDOWS_TO_UNIX_SECS: i64 = 11_644_473_600;
const TICKS_PER_SEC: u64 = 10_000_000;

pub(crate) struct SevenZBackend {
    archive: Archive,
}

fn corrupt(what: &'static str) -> Error {
    Corruption::new(
        "7z archive",
        Location::Unspecified,
        CorruptKind::Other(what),
    )
    .into()
}

fn limit_error(what: &'static str, limit: u64) -> Error {
    Corruption::new(
        "7z archive",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

fn le_u64(bytes: &[u8], at: usize) -> Option<u64> {
    let end = at.checked_add(8)?;
    <[u8; 8]>::try_from(bytes.get(at..end)?)
        .ok()
        .map(u64::from_le_bytes)
}

/// A wrong password shows up as damaged data; an encrypted folder reporting
/// plain damage is read as a wrong key (as the zip reader does).
fn wrong_key_if(error: Error, encrypted: bool) -> Error {
    match error {
        Error::Corrupt(c) if encrypted && matches!(c.kind, CorruptKind::Other(_)) => {
            Error::WrongPassword
        }
        other => other,
    }
}

/// An explicit mapping of the crate's errors; `encrypted` says the data was
/// behind a password.
fn map_sz(error: SzError, encrypted: bool) -> Error {
    match error {
        SzError::PasswordRequired => Error::PasswordRequired,
        SzError::MaybeBadPassword(_) => Error::WrongPassword,
        SzError::ChecksumVerificationFailed => wrong_key_if(
            corrupt("the 7z checksum does not match the data"),
            encrypted,
        ),
        SzError::NextHeaderCrcMismatch => corrupt("the 7z header checksum does not match"),
        SzError::UnsupportedVersion { .. }
        | SzError::UnsupportedCompressionMethod(_)
        | SzError::Unsupported(_)
        | SzError::ExternalUnsupported => {
            Error::unsupported("7z version, compression method or feature")
        }
        SzError::MaxMemLimited { max_kb, .. } => limit_error(
            "memory a 7z header or decoder needs (KiB)",
            u64::try_from(max_kb).unwrap_or(u64::MAX),
        ),
        SzError::Io(e, _) | SzError::FileOpen(e, _) => map_io(e, encrypted),
        SzError::BadSignature(_) => corrupt("not a 7z archive"),
        SzError::Other(_)
        | SzError::BadTerminatedStreamsInfo(_)
        | SzError::BadTerminatedUnpackInfo
        | SzError::BadTerminatedPackInfo(_)
        | SzError::BadTerminatedSubStreamsInfo
        | SzError::BadTerminatedHeader(_)
        | SzError::FileNotFound => wrong_key_if(corrupt("the 7z structure is invalid"), encrypted),
    }
}

/// Maps an `io::Error` from a reader stack: a crate error boxed inside it, an
/// engine error (a guard trip) or plain damage.
fn map_io(error: io::Error, encrypted: bool) -> Error {
    let inner = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<SzError>());
    match inner {
        Some(SzError::ChecksumVerificationFailed) => {
            return map_sz(SzError::ChecksumVerificationFailed, encrypted);
        }
        Some(SzError::MaybeBadPassword(_)) => return Error::WrongPassword,
        Some(SzError::PasswordRequired) => return Error::PasswordRequired,
        Some(SzError::MaxMemLimited { max_kb, .. }) => {
            return limit_error(
                "memory a 7z decoder needs (KiB)",
                u64::try_from(*max_kb).unwrap_or(u64::MAX),
            );
        }
        Some(SzError::Unsupported(_) | SzError::UnsupportedCompressionMethod(_)) => {
            return Error::unsupported("7z compression method or feature");
        }
        Some(_) => return wrong_key_if(corrupt("the 7z data is damaged"), encrypted),
        None => {}
    }
    wrong_key_if(from_io(error), encrypted)
}

/// Copies `reader` to `writer` through `buf`; returns the bytes copied.
fn pump(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    buf: &mut [u8],
    encrypted: bool,
) -> Result<u64> {
    let mut total: u64 = 0;
    loop {
        let n = reader.read(buf).map_err(|e| map_io(e, encrypted))?;
        if n == 0 {
            return Ok(total);
        }
        let Some(chunk) = buf.get(..n) else {
            return Ok(total);
        };
        writer.write_all(chunk).map_err(from_io)?;
        total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
}

/// Reads the signature header and refuses what the crate must never see.
/// `Ok(true)` is a valid archive with no entries at all.
fn check_start_header(shared: &Shared) -> Result<bool> {
    let limits = shared.opts.limits;
    let len = shared.source.len();
    if len < SIGNATURE_HEADER {
        return Err(Corruption::new(
            "7z archive",
            Location::Unspecified,
            CorruptKind::Truncated {
                needed: SIGNATURE_HEADER,
                available: len,
            },
        )
        .into());
    }
    let mut head = [0u8; 32];
    shared.source.read_at(0, &mut head)?;
    let crc_field = head.get(8..12).unwrap_or(&[]);
    let start = head.get(12..32).unwrap_or(&[]);
    if crc_field.iter().all(|&b| b == 0) && start.iter().all(|&b| b == 0) {
        // The crate would scan the last MiB for a header on its own; an
        // unfinished archive is refused instead.
        return Err(corrupt("the 7z archive was never finished"));
    }
    let offset = le_u64(&head, 12).ok_or_else(|| corrupt("the 7z start header is cut short"))?;
    let size = le_u64(&head, 20).ok_or_else(|| corrupt("the 7z start header is cut short"))?;
    if size > limits.max_header_bytes {
        return Err(limit_error(
            "size of the 7z header",
            limits.max_header_bytes,
        ));
    }
    SIGNATURE_HEADER
        .checked_add(offset)
        .and_then(|v| v.checked_add(size))
        .filter(|&end| end <= len)
        .ok_or_else(|| {
            Corruption::new(
                "7z start header",
                Location::Unspecified,
                CorruptKind::OutOfRange {
                    field: "next header offset",
                    value: offset,
                    limit_name: "archive length",
                    limit: len,
                },
            )
        })?;
    Ok(size == 0)
}

/// Parses the header, asking for the password when the header is encrypted.
fn read_archive(shared: &Shared) -> Result<Archive> {
    let kib = usize::try_from(shared.opts.limits.max_header_bytes.div_ceil(1024))
        .unwrap_or(usize::MAX)
        .max(1);
    let mut reader = SourceReader::new(Arc::clone(&shared.source));
    match Archive::read_with_memory_limit(&mut reader, &Password::empty(), kib) {
        Ok(archive) => Ok(archive),
        Err(SzError::PasswordRequired) => {
            let password = shared.password()?;
            let mut reader = SourceReader::new(Arc::clone(&shared.source));
            Archive::read_with_memory_limit(&mut reader, &Password::new(&password), kib)
                .map_err(|e| map_sz(e, true))
        }
        Err(e) => Err(map_sz(e, false)),
    }
}

/// A 7z time (100 ns ticks since 1601) as a timestamp.
fn timestamp(time: NtTime) -> Option<Timestamp> {
    let ticks = u64::from(time);
    if ticks == 0 {
        return None;
    }
    let secs = i64::try_from(ticks.checked_div(TICKS_PER_SEC)?).ok()?;
    let unix = secs.checked_sub(WINDOWS_TO_UNIX_SECS)?;
    let nanos = u32::try_from(ticks.checked_rem(TICKS_PER_SEC)?.saturating_mul(100)).ok()?;
    Some(Timestamp::from_unix(unix, nanos))
}

pub(crate) fn list(shared: &Shared) -> Result<Opened> {
    let limits = shared.opts.limits;
    let empty = check_start_header(shared)?;
    let mut builder = IndexBuilder::new(limits);
    if empty {
        let index = builder.finish(shared.source.len())?;
        return Ok(Opened {
            index,
            recs: Vec::new(),
            backend: Box::new(SevenZBackend {
                archive: Archive::default(),
            }),
        });
    }
    let archive = read_archive(shared)?;
    if u64::try_from(archive.files.len()).unwrap_or(u64::MAX) > limits.max_entries {
        return Err(limit_error("entries in the archive", limits.max_entries));
    }
    let mut recs: Vec<Rec> = Vec::new();
    for (i, entry) in archive.files.iter().enumerate() {
        if entry.is_anti_item() {
            continue;
        }
        let attributes = entry
            .has_windows_attributes
            .then_some(entry.windows_attributes);
        let mode = attributes
            .filter(|a| a & ATTR_UNIX_EXTENSION != 0)
            .and_then(|a| u16::try_from(a >> 16).ok());
        let is_dir = entry.is_directory()
            || (!entry.has_stream() && attributes.is_some_and(|a| a & ATTR_DIRECTORY != 0));
        let kind = if is_dir {
            NodeKind::Directory
        } else if entry.has_stream() && mode.is_some_and(|m| m & 0o170_000 == 0o120_000) {
            NodeKind::Symlink
        } else {
            NodeKind::File
        };
        let size = entry.size();
        let rec = if kind == NodeKind::File && entry.has_stream() {
            let index =
                u32::try_from(recs.len()).map_err(|_| Error::unsupported("too many entries"))?;
            recs.push(Rec {
                id: u64::try_from(i).unwrap_or(u64::MAX),
                size: Some(size),
                encrypted: archive.is_file_encrypted(i),
            });
            index
        } else {
            NO_REC
        };
        builder.add(EntryInfo {
            path: entry.name(),
            kind,
            size: (kind == NodeKind::File).then_some(size),
            modified: entry
                .has_last_modified_date
                .then(|| timestamp(entry.last_modified_date()))
                .flatten(),
            owner: mode.map(|m| Owner {
                user: 0,
                group: 0,
                mode: m & 0o7777,
            }),
            link: None,
            rec,
        })?;
    }
    let index = builder.finish(shared.source.len())?;
    Ok(Opened {
        index,
        recs,
        backend: Box::new(SevenZBackend { archive }),
    })
}

impl SevenZBackend {
    /// Packed bytes of a folder: its pack streams, up to the next folder's.
    fn packed_size(&self, block: usize) -> u64 {
        let firsts = self.archive.stream_map.block_first_pack_stream_index();
        let sizes = self.archive.pack_sizes();
        let start = firsts.get(block).copied().unwrap_or(0);
        let end = firsts
            .get(block.saturating_add(1))
            .copied()
            .unwrap_or(sizes.len());
        sizes
            .get(start..end.min(sizes.len()))
            .unwrap_or(&[])
            .iter()
            .fold(0u64, |acc, &s| acc.saturating_add(s))
    }
}

impl Backend for SevenZBackend {
    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        let archive = &self.archive;
        let file = usize::try_from(rec.id).map_err(|_| Error::NotFound { node: rec.id })?;
        let size = archive
            .files
            .get(file)
            .map(|f| f.size())
            .ok_or(Error::NotFound { node: rec.id })?;
        let no_content = || Error::unsupported("entry has no content");
        let block = archive
            .stream_map
            .file_block_index
            .get(file)
            .copied()
            .flatten()
            .ok_or_else(no_content)?;
        let first = archive
            .stream_map
            .block_first_file_index
            .get(block)
            .copied()
            .ok_or_else(no_content)?;
        let position = file.checked_sub(first).ok_or_else(no_content)?;
        let folder_out = archive
            .blocks
            .get(block)
            .map(sevenz_rust2::Block::get_unpack_size)
            .ok_or_else(no_content)?;
        let packed = self.packed_size(block);
        let encrypted = rec.encrypted;
        let password = if encrypted {
            Password::new(&shared.password()?)
        } else {
            Password::empty()
        };
        let limits = shared.opts.limits;
        let progress = shared.opts.progress.clone();
        let kib = usize::try_from(limits.xz_memory_kib).unwrap_or(usize::MAX);
        shared.materialize(rec.id, Some(size), &mut |out| {
            let mut source = SourceReader::new(Arc::clone(&shared.source));
            let decoder =
                BlockDecoder::new_with_memory_limit(1, kib, block, archive, &password, &mut source);
            let mut buf = vec![0u8; CHUNK];
            let mut produced: u64 = 0;
            let mut seen: usize = 0;
            let mut failure: Option<Error> = None;
            let mut done = false;
            let result = decoder.for_each_entries(&mut |_entry, reader| {
                let here = seen;
                seen = seen.saturating_add(1);
                if here > position {
                    return Ok(false);
                }
                let mut guard = Guard::new(
                    reader,
                    Input::Fixed(packed),
                    Some(folder_out),
                    limits,
                    progress.clone(),
                    Some(folder_out),
                )
                .resume(produced);
                let step = if here < position {
                    // Solid folder: bytes before the target are decoded and discarded.
                    pump(&mut guard, &mut io::sink(), &mut buf, encrypted).map(|_| true)
                } else {
                    pump(&mut guard, out, &mut buf, encrypted).and_then(|n| {
                        if n == size {
                            done = true;
                            Ok(false)
                        } else {
                            Err(corrupt("the 7z entry is shorter than it declares"))
                        }
                    })
                };
                produced = guard.produced();
                step.map_err(|e| {
                    failure = Some(e);
                    SzError::Other(std::borrow::Cow::Borrowed("stopped"))
                })
            });
            if let Some(e) = failure {
                return Err(e);
            }
            result.map_err(|e| map_sz(e, encrypted))?;
            if done {
                Ok(())
            } else {
                Err(corrupt("the 7z entry was not found in its folder"))
            }
        })
    }
}
