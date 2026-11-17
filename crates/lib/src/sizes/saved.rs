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

//! The saved folder-size tree of a host drive (`x1-explorer-parity.md` §3.11, decision X8).
//!
//! [`HostSizes::snapshot`](crate::sizes::HostSizes::snapshot) copies a tree into a
//! [`SavedTree`]; [`SavedTree::write`] frames it as one flat little-endian file and
//! [`SavedTree::read`] reads it back. The file lives in a user-writable cache folder, so
//! `read` treats it as hostile: truncated, stale, from another drive, or crafted.
//!
//! Only what was measured is stored: per folder its parent, name, the bytes and files directly
//! inside, the bytes per kind, and two flags. Totals are never stored: they are summed again
//! when the tree is seeded, so a file cannot make a folder claim a total its contents do not
//! add up to.
//!
//! # Format
//!
//! One 64-byte header, then the sections in this order, no padding. `n` is the number of
//! folders (the root first), `k` the number of stored class values.
//!
//! | offset | bytes | field |
//! |-------:|------:|-------|
//! | 0      | 8     | magic `"DATLFSIZ"` ([`MAGIC`]) |
//! | 8      | 4     | version, [`VERSION`] |
//! | 12     | 4     | `n` (u32) |
//! | 16     | 8     | `names_len` (u64) |
//! | 24     | 8     | `k` (u64) |
//! | 32     | 16    | the drive's identity, opaque to this module |
//! | 48     | 8     | `saved_at`, seconds since the Unix epoch |
//! | 56     | 8     | `file_len`, the length of the whole file |
//! | 64     | `names_len` | names, back to back, no separators |
//! |        | n × 4 | end offset of each name in `names` (u32) |
//! |        | n × 4 | parent (u32) |
//! |        | n × 8 | own bytes (u64) |
//! |        | n × 4 | own files (u32) |
//! |        | n × 1 | flags ([`BAD`], [`UNREAD`]) |
//! |        | n × 2 | class mask (u16): bit `c` set when class `c` holds bytes |
//! |        | k × 8 | class bytes (u64), folder by folder, lowest class first |
//! |        | 8     | checksum (FNV-1a 64 of everything before it) |
//!
//! So `file_len = 64 + names_len + 23 n + 8 k + 8`.
//!
//! # Reading a hostile file
//!
//! `Ok(None)` means "not ours or not current": fewer than 8 bytes, another magic, another
//! version, another drive identity, a file older than [`MAX_AGE_SECS`] or one saved in the
//! future. The caller measures from scratch. Every other defect of a file that claims to match
//! is `Err(Error::Corrupt)` with structure [`STRUCTURE`] and the byte offset of the offending
//! field. In order:
//!
//! - The header is complete, `1 <= n <= MAX_HOST_FOLDERS`, `names_len <= n * MAX_NAME_BYTES`,
//!   `k <= n * 16`, and `file_len` equals the real length the caller passes.
//! - The real length equals the formula above, computed with checked arithmetic, before
//!   anything is allocated. Allocation is therefore bounded by the real file size, which the
//!   caller must take from the file system, not from the file.
//! - Name ends ascend, end at `names_len`, and no name is longer than [`MAX_NAME_BYTES`]; only
//!   the root's name is empty, and no name holds a NUL or a `/`.
//! - `parent[0] == 0`; every other `parent[i] < i`; no folder is deeper than
//!   [`MAX_DEPTH`]; the children of one folder come in strictly ascending name order (the
//!   tree's merge depends on it).
//! - Flags use only [`BAD`] and [`UNREAD`]; an unread folder holds no bytes, files or classes.
//! - The class values of a folder add up to its own bytes (checked), and the section holds
//!   exactly `k` values.
//! - The checksum matches.
//!
//! Memory while reading is the tree itself plus one section's bytes.
//!
//! # Replacing a saved file
//!
//! This module writes to any [`Write`] and never touches paths. The app writes to
//! `<name>.tmp` and renames it over `<name>`, so a crash never leaves a half-written file
//! under the real name.

use std::io::{Read, Write};
use std::path::PathBuf;

use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::search::index::MAX_DEPTH;
use crate::sizes::host::MAX_HOST_FOLDERS;

/// The first 8 bytes of a saved tree.
pub const MAGIC: [u8; 8] = *b"DATLFSIZ";
/// The format version this module writes and reads.
pub const VERSION: u32 = 1;
/// Length of the header in bytes.
pub const HEADER_LEN: u64 = 64;
/// The `structure` of every [`Corruption`] this module returns.
pub const STRUCTURE: &str = "saved folder sizes";
/// A file saved longer ago than this is not read (30 days).
pub const MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60;
/// A file saved up to this far in the future is accepted (clocks differ).
pub const FUTURE_SLACK_SECS: u64 = 24 * 60 * 60;
/// Longest folder name stored, in bytes.
pub const MAX_NAME_BYTES: usize = 4096;
/// Class slots per folder.
pub const CLASS_SLOTS: usize = 16;

/// Flag: some entry inside the folder could not be read; its totals are lower bounds.
pub const BAD: u8 = 1;
/// Flag: the folder is known but was never read. It holds no bytes, files or classes.
pub const UNREAD: u8 = 2;

/// Bytes per folder outside the names and class values: ends 4, parent 4, bytes 8, files 4,
/// flags 1, mask 2.
const BYTES_PER_FOLDER: u64 = 23;
/// Bytes of the trailing checksum.
const CHECKSUM_LEN: u64 = 8;
/// Bytes per write while saving.
const WRITE_CHUNK: usize = 64 * 1024;

// Header field offsets, for messages.
const AT_FOLDERS: u64 = 12;
const AT_NAMES_LEN: u64 = 16;
const AT_VALUES: u64 = 24;
const AT_FILE_LEN: u64 = 56;

/// A folder tree as saved: parallel arrays, the root first, every parent before its children.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedTree {
    names: Vec<u8>,
    ends: Vec<u32>,
    parent: Vec<u32>,
    own_bytes: Vec<u64>,
    own_files: Vec<u32>,
    flags: Vec<u8>,
    masks: Vec<u16>,
    values: Vec<u64>,
}

/// One folder of a [`SavedTree`], borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedFolder<'a> {
    /// Index of the parent folder; 0 for the root itself.
    pub parent: u32,
    /// The folder's name as the tree stores it (`OsStr::as_encoded_bytes`).
    pub name: &'a [u8],
    /// Bytes of the files directly inside.
    pub own_bytes: u64,
    /// Files directly inside.
    pub own_files: u32,
    /// [`BAD`] and [`UNREAD`].
    pub flags: u8,
    /// Class bit `c` is set when class `c` holds bytes.
    pub mask: u16,
}

impl SavedTree {
    /// An empty tree.
    pub fn new() -> Self {
        Self::default()
    }

    /// Folders held.
    pub fn len(&self) -> usize {
        self.parent.len()
    }

    /// True when no folder was added.
    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }

    /// Adds a folder. `parent` is the index of an earlier folder (ignored for the first).
    /// `classes` holds the bytes per kind. Returns false, adding nothing, when the folder
    /// would break a limit of the format (count, name length, parent not earlier).
    pub fn push(
        &mut self,
        parent: u32,
        name: &[u8],
        own_bytes: u64,
        own_files: u32,
        flags: u8,
        classes: &[u64; CLASS_SLOTS],
    ) -> bool {
        let Ok(index) = u32::try_from(self.parent.len()) else {
            return false;
        };
        if index >= MAX_HOST_FOLDERS || name.len() > MAX_NAME_BYTES {
            return false;
        }
        let parent = if index == 0 { 0 } else { parent };
        if index > 0 && parent >= index {
            return false;
        }
        let Some(end) = self
            .names
            .len()
            .checked_add(name.len())
            .and_then(|end| u32::try_from(end).ok())
        else {
            return false;
        };
        let mut mask = 0u16;
        for (c, &v) in classes.iter().enumerate() {
            if v != 0 {
                mask |= 1u16
                    .checked_shl(u32::try_from(c).unwrap_or(16))
                    .unwrap_or(0);
            }
        }
        self.names.extend_from_slice(name);
        self.ends.push(end);
        self.parent.push(parent);
        self.own_bytes.push(own_bytes);
        self.own_files.push(own_files);
        self.flags.push(flags);
        self.masks.push(mask);
        self.values
            .extend(classes.iter().copied().filter(|&v| v != 0));
        true
    }

    /// Folder `i`, or `None` past the end.
    pub fn folder(&self, i: usize) -> Option<SavedFolder<'_>> {
        let end = usize::try_from(*self.ends.get(i)?).ok()?;
        let start = match i.checked_sub(1) {
            Some(p) => usize::try_from(*self.ends.get(p)?).ok()?,
            None => 0,
        };
        Some(SavedFolder {
            parent: *self.parent.get(i)?,
            name: self.names.get(start..end)?,
            own_bytes: *self.own_bytes.get(i)?,
            own_files: *self.own_files.get(i)?,
            flags: *self.flags.get(i)?,
            mask: *self.masks.get(i)?,
        })
    }

    /// The bytes per class of every folder, in order: `out[i]` is folder `i`'s array. Built in
    /// one pass; empty when the value section is shorter than the masks say.
    pub fn class_arrays(&self) -> Vec<[u64; CLASS_SLOTS]> {
        let mut out = Vec::with_capacity(self.masks.len());
        let mut next = self.values.iter().copied();
        for &mask in &self.masks {
            let mut by = [0u64; CLASS_SLOTS];
            for (c, slot) in by.iter_mut().enumerate() {
                let bit = 1u16
                    .checked_shl(u32::try_from(c).unwrap_or(16))
                    .unwrap_or(0);
                if mask & bit != 0 {
                    match next.next() {
                        Some(v) => *slot = v,
                        None => return Vec::new(),
                    }
                }
            }
            out.push(by);
        }
        out
    }

    /// Bytes held, for sizing and tests.
    pub fn heap_bytes(&self) -> usize {
        self.names
            .capacity()
            .saturating_add(self.ends.capacity().saturating_mul(4))
            .saturating_add(self.parent.capacity().saturating_mul(4))
            .saturating_add(self.own_bytes.capacity().saturating_mul(8))
            .saturating_add(self.own_files.capacity().saturating_mul(4))
            .saturating_add(self.flags.capacity())
            .saturating_add(self.masks.capacity().saturating_mul(2))
            .saturating_add(self.values.capacity().saturating_mul(8))
    }

    /// Writes the tree: the header, the sections and the checksum. `identity` names the drive;
    /// `saved_at` is now, in seconds since the Unix epoch.
    pub fn write(&self, out: &mut dyn Write, identity: [u8; 16], saved_at: u64) -> Result<()> {
        let n = u64::try_from(self.len()).unwrap_or(u64::MAX);
        let names_len = u64::try_from(self.names.len()).unwrap_or(u64::MAX);
        let k = u64::try_from(self.values.len()).unwrap_or(u64::MAX);
        let total = file_len_of(n, names_len, k).ok_or_else(|| {
            corrupt(
                AT_FILE_LEN,
                CorruptKind::Overflow {
                    field: "file length",
                },
            )
        })?;
        let mut header = Vec::with_capacity(64);
        header.extend_from_slice(&MAGIC);
        header.extend_from_slice(&VERSION.to_le_bytes());
        header.extend_from_slice(&u32::try_from(self.len()).unwrap_or(u32::MAX).to_le_bytes());
        header.extend_from_slice(&names_len.to_le_bytes());
        header.extend_from_slice(&k.to_le_bytes());
        header.extend_from_slice(&identity);
        header.extend_from_slice(&saved_at.to_le_bytes());
        header.extend_from_slice(&total.to_le_bytes());

        let mut sink = Sink {
            out,
            hash: Fnv::new(),
            buf: Vec::with_capacity(WRITE_CHUNK),
        };
        sink.put(&header)?;
        sink.put(&self.names)?;
        sink.section(&self.ends, u32::to_le_bytes)?;
        sink.section(&self.parent, u32::to_le_bytes)?;
        sink.section(&self.own_bytes, u64::to_le_bytes)?;
        sink.section(&self.own_files, u32::to_le_bytes)?;
        sink.put(&self.flags)?;
        sink.section(&self.masks, u16::to_le_bytes)?;
        sink.section(&self.values, u64::to_le_bytes)?;
        let checksum = sink.hash.finish();
        sink.out
            .write_all(&checksum.to_le_bytes())
            .map_err(write_error)
    }

    /// Reads a saved tree of a file `file_len` bytes long (taken from the file system).
    /// `Ok(None)`: not ours or not current (see the module docs). `now` is seconds since the
    /// Unix epoch.
    pub fn read(
        input: &mut dyn Read,
        file_len: u64,
        identity: [u8; 16],
        now: u64,
    ) -> Result<Option<SavedTree>> {
        let mut reader = Source {
            input,
            hash: Fnv::new(),
            at: 0,
        };
        let Some(head) = reader.try_take(HEADER_LEN)? else {
            return Ok(None);
        };
        let word = |at: usize, len: usize| head.get(at..at.saturating_add(len)).unwrap_or(&[]);
        let u32_at = |at: usize| u32::from_le_bytes(word(at, 4).try_into().unwrap_or([0; 4]));
        let u64_at = |at: usize| u64::from_le_bytes(word(at, 8).try_into().unwrap_or([0; 8]));
        if word(0, 8) != MAGIC || u32_at(8) != VERSION {
            return Ok(None);
        }
        if word(32, 16) != identity {
            return Ok(None);
        }
        let saved_at = u64_at(48);
        if now.saturating_sub(saved_at) > MAX_AGE_SECS
            || saved_at.saturating_sub(now) > FUTURE_SLACK_SECS
        {
            return Ok(None);
        }

        let n = u64::from(u32_at(12));
        let names_len = u64_at(16);
        let k = u64_at(24);
        if n == 0 || n > u64::from(MAX_HOST_FOLDERS) {
            return Err(corrupt(
                AT_FOLDERS,
                CorruptKind::OutOfRange {
                    field: "folder count",
                    value: n,
                    limit_name: "the folder limit",
                    limit: u64::from(MAX_HOST_FOLDERS),
                },
            ));
        }
        let max_names = n.saturating_mul(u64::try_from(MAX_NAME_BYTES).unwrap_or(u64::MAX));
        if names_len > max_names {
            return Err(corrupt(
                AT_NAMES_LEN,
                CorruptKind::OutOfRange {
                    field: "names length",
                    value: names_len,
                    limit_name: "the longest names",
                    limit: max_names,
                },
            ));
        }
        let max_values = n.saturating_mul(u64::try_from(CLASS_SLOTS).unwrap_or(u64::MAX));
        if k > max_values {
            return Err(corrupt(
                AT_VALUES,
                CorruptKind::OutOfRange {
                    field: "class values",
                    value: k,
                    limit_name: "16 per folder",
                    limit: max_values,
                },
            ));
        }
        let claimed = u64_at(56);
        let formula = file_len_of(n, names_len, k).ok_or_else(|| {
            corrupt(
                AT_FILE_LEN,
                CorruptKind::Overflow {
                    field: "file length",
                },
            )
        })?;
        if claimed != file_len || formula != file_len {
            let (value, limit) = if claimed != file_len {
                (claimed, file_len)
            } else {
                (formula, file_len)
            };
            return Err(corrupt(
                AT_FILE_LEN,
                CorruptKind::OutOfRange {
                    field: "file length",
                    value,
                    limit_name: "the real file length",
                    limit,
                },
            ));
        }

        let count = usize::try_from(n).unwrap_or(usize::MAX);
        let names = reader.take(names_len)?;
        let at_ends = reader.at;
        let ends = reader.array(n, u32::from_le_bytes)?;
        let at_parent = reader.at;
        let parent = reader.array(n, u32::from_le_bytes)?;
        let own_bytes = reader.array(n, u64::from_le_bytes)?;
        let own_files = reader.array(n, u32::from_le_bytes)?;
        let at_flags = reader.at;
        let flags = reader.take(n)?;
        let at_masks = reader.at;
        let masks = reader.array(n, u16::from_le_bytes)?;
        let at_values = reader.at;
        let values = reader.array(k, u64::from_le_bytes)?;
        let expected = reader.hash.finish();
        let at_sum = reader.at;
        let stored = reader.take(CHECKSUM_LEN)?;
        let stored = u64::from_le_bytes(stored.as_slice().try_into().unwrap_or([0; 8]));
        if stored != expected {
            return Err(corrupt(
                at_sum,
                CorruptKind::Other("checksum does not match"),
            ));
        }

        let tree = SavedTree {
            names,
            ends,
            parent,
            own_bytes,
            own_files,
            flags,
            masks,
            values,
        };
        tree.validate(
            count,
            Positions {
                ends: at_ends,
                parent: at_parent,
                flags: at_flags,
                masks: at_masks,
                values: at_values,
            },
        )?;
        Ok(Some(tree))
    }

    /// Checks everything the module docs promise beyond the lengths.
    fn validate(&self, n: usize, at: Positions) -> Result<()> {
        // Names.
        let mut start = 0usize;
        for (i, &end) in self.ends.iter().enumerate() {
            let here = |width: u64| at_index(at.ends, i, width);
            let end = usize::try_from(end).unwrap_or(usize::MAX);
            let len = end
                .checked_sub(start)
                .ok_or_else(|| corrupt(here(4), CorruptKind::Other("name ends do not ascend")))?;
            if len > MAX_NAME_BYTES {
                return Err(corrupt(
                    here(4),
                    CorruptKind::LimitExceeded {
                        what: "name length",
                        limit: u64::try_from(MAX_NAME_BYTES).unwrap_or(u64::MAX),
                    },
                ));
            }
            let name = self
                .names
                .get(start..end)
                .ok_or_else(|| corrupt(here(4), CorruptKind::Other("name ends past the names")))?;
            if (i == 0) != name.is_empty() {
                return Err(corrupt(
                    here(4),
                    CorruptKind::Other("only the root has an empty name"),
                ));
            }
            if name.iter().any(|&b| b == 0 || b == b'/') {
                return Err(corrupt(
                    here(4),
                    CorruptKind::Other("a name holds a NUL or a slash"),
                ));
            }
            start = end;
        }
        if start != self.names.len() {
            return Err(corrupt(at.ends, CorruptKind::Other("names left over")));
        }

        // Parents, depth and sibling order.
        let mut depth = vec![0u16; n];
        let mut last_child = vec![u32::MAX; n];
        for i in 0..n {
            let here = at_index(at.parent, i, 4);
            let parent = self.parent.get(i).copied().unwrap_or(0);
            if i == 0 {
                if parent != 0 {
                    return Err(corrupt(here, CorruptKind::Other("the root has a parent")));
                }
                continue;
            }
            let p = usize::try_from(parent).unwrap_or(usize::MAX);
            if p >= i {
                return Err(corrupt(
                    here,
                    CorruptKind::InvalidValue {
                        field: "parent",
                        value: u64::from(parent),
                    },
                ));
            }
            let d = depth
                .get(p)
                .copied()
                .unwrap_or(0)
                .checked_add(1)
                .filter(|&d| usize::from(d) <= MAX_DEPTH)
                .ok_or_else(|| {
                    corrupt(
                        here,
                        CorruptKind::LimitExceeded {
                            what: "folder depth",
                            limit: u64::try_from(MAX_DEPTH).unwrap_or(u64::MAX),
                        },
                    )
                })?;
            if let Some(slot) = depth.get_mut(i) {
                *slot = d;
            }
            if let Some(&prev) = last_child.get(p)
                && prev != u32::MAX
            {
                let prev = usize::try_from(prev).unwrap_or(usize::MAX);
                let before = self.folder(prev).map(|f| f.name);
                let this = self.folder(i).map(|f| f.name);
                if before >= this {
                    return Err(corrupt(
                        here,
                        CorruptKind::Other("siblings are not in ascending name order"),
                    ));
                }
            }
            if let Some(slot) = last_child.get_mut(p) {
                *slot = u32::try_from(i).unwrap_or(u32::MAX);
            }
        }

        // Flags, and class values against own bytes.
        let mut next = 0usize;
        for i in 0..n {
            let flags = self.flags.get(i).copied().unwrap_or(0);
            if flags & !(BAD | UNREAD) != 0 {
                return Err(corrupt(
                    at_index(at.flags, i, 1),
                    CorruptKind::InvalidValue {
                        field: "flags",
                        value: u64::from(flags),
                    },
                ));
            }
            let mask = self.masks.get(i).copied().unwrap_or(0);
            let bytes = self.own_bytes.get(i).copied().unwrap_or(0);
            let files = self.own_files.get(i).copied().unwrap_or(0);
            if flags & UNREAD != 0 && (bytes != 0 || files != 0 || mask != 0) {
                return Err(corrupt(
                    at_index(at.flags, i, 1),
                    CorruptKind::Other("an unread folder holds bytes"),
                ));
            }
            let words = usize::try_from(mask.count_ones()).unwrap_or(usize::MAX);
            let end = next.checked_add(words).ok_or_else(|| {
                corrupt(
                    at_index(at.masks, i, 2),
                    CorruptKind::Overflow {
                        field: "class values",
                    },
                )
            })?;
            let mine = self.values.get(next..end).ok_or_else(|| {
                corrupt(
                    at_index(at.masks, i, 2),
                    CorruptKind::Other("fewer class values than the masks need"),
                )
            })?;
            let mut sum = 0u64;
            for &v in mine {
                sum = sum.checked_add(v).ok_or_else(|| {
                    corrupt(
                        at_index(at.values, next, 8),
                        CorruptKind::Overflow {
                            field: "class bytes",
                        },
                    )
                })?;
            }
            if sum != bytes {
                return Err(corrupt(
                    at_index(at.values, next, 8),
                    CorruptKind::Other("class bytes do not add up to the folder's bytes"),
                ));
            }
            next = end;
        }
        if next != self.values.len() {
            return Err(corrupt(
                at.values,
                CorruptKind::Other("class values left over"),
            ));
        }
        Ok(())
    }
}

/// Where each section starts in the file, for messages.
#[derive(Clone, Copy)]
struct Positions {
    ends: u64,
    parent: u64,
    flags: u64,
    masks: u64,
    values: u64,
}

/// The file length from the three counts; `None` on overflow.
fn file_len_of(n: u64, names_len: u64, k: u64) -> Option<u64> {
    HEADER_LEN
        .checked_add(names_len)?
        .checked_add(n.checked_mul(BYTES_PER_FOLDER)?)?
        .checked_add(k.checked_mul(8)?)?
        .checked_add(CHECKSUM_LEN)
}

/// FNV-1a, 64 bit.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// Writes sections, hashing what it writes.
struct Sink<'a> {
    out: &'a mut dyn Write,
    hash: Fnv,
    buf: Vec<u8>,
}

impl Sink<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.hash.update(bytes);
        self.out.write_all(bytes).map_err(write_error)
    }

    fn section<T: Copy, const N: usize>(
        &mut self,
        values: &[T],
        to: fn(T) -> [u8; N],
    ) -> Result<()> {
        let per_chunk = WRITE_CHUNK.checked_div(N).unwrap_or(WRITE_CHUNK).max(1);
        for chunk in values.chunks(per_chunk) {
            self.buf.clear();
            for &value in chunk {
                self.buf.extend_from_slice(&to(value));
            }
            self.hash.update(&self.buf);
            self.out.write_all(&self.buf).map_err(write_error)?;
        }
        Ok(())
    }
}

/// Reads sections, hashing what it reads and tracking the file offset.
struct Source<'a> {
    input: &'a mut dyn Read,
    hash: Fnv,
    at: u64,
}

impl Source<'_> {
    /// Reads exactly `len` bytes; `None` when the input ends first.
    fn try_take(&mut self, len: u64) -> Result<Option<Vec<u8>>> {
        let Ok(capacity) = usize::try_from(len) else {
            return Err(corrupt(
                self.at,
                CorruptKind::Overflow {
                    field: "section length",
                },
            ));
        };
        let mut buf = Vec::with_capacity(capacity);
        let got = Read::take(&mut *self.input, len)
            .read_to_end(&mut buf)
            .map_err(|source| {
                Error::io(
                    IoContext::Path {
                        op: "reading the saved folder sizes",
                        path: PathBuf::new(),
                    },
                    source,
                )
            })?;
        if got != capacity {
            return Ok(None);
        }
        self.hash.update(&buf);
        self.at = self.at.saturating_add(len);
        Ok(Some(buf))
    }

    /// Reads exactly `len` bytes; a short input is `Truncated`.
    fn take(&mut self, len: u64) -> Result<Vec<u8>> {
        let start = self.at;
        self.try_take(len)?.ok_or_else(|| {
            corrupt(
                start,
                CorruptKind::Truncated {
                    needed: start.saturating_add(len),
                    available: start,
                },
            )
        })
    }

    /// Reads `count` little-endian values of `N` bytes.
    fn array<T, const N: usize>(&mut self, count: u64, from: fn([u8; N]) -> T) -> Result<Vec<T>> {
        let start = self.at;
        let width = u64::try_from(N).unwrap_or(u64::MAX);
        let len = count.checked_mul(width).ok_or_else(|| {
            corrupt(
                start,
                CorruptKind::Overflow {
                    field: "section length",
                },
            )
        })?;
        let bytes = self.take(len)?;
        let (values, rest) = bytes.as_chunks::<N>();
        if !rest.is_empty() {
            return Err(corrupt(start, CorruptKind::Other("section length")));
        }
        Ok(values.iter().map(|&b| from(b)).collect())
    }
}

fn write_error(source: std::io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op: "writing the saved folder sizes",
            path: PathBuf::new(),
        },
        source,
    )
}

/// File offset of element `i` of `width` bytes in a section at `at`; for messages only, so it
/// saturates.
fn at_index(at: u64, i: usize, width: u64) -> u64 {
    at.saturating_add(u64::try_from(i).unwrap_or(u64::MAX).saturating_mul(width))
}

fn corrupt(at: u64, kind: CorruptKind) -> Error {
    Error::Corrupt(Corruption::new(STRUCTURE, Location::Byte(at), kind))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const ID: [u8; 16] = [7; 16];
    const NOW: u64 = 1_800_000_000;

    fn classes(pairs: &[(usize, u64)]) -> [u64; CLASS_SLOTS] {
        let mut by = [0u64; CLASS_SLOTS];
        for &(c, v) in pairs {
            by[c] = v;
        }
        by
    }

    /// root; a (3 files, two classes); b (bad); a/x (unread)
    fn sample() -> SavedTree {
        let mut t = SavedTree::new();
        assert!(t.push(0, b"", 10, 1, 0, &classes(&[(2, 10)])));
        assert!(t.push(0, b"a", 300, 3, 0, &classes(&[(0, 100), (5, 200)])));
        assert!(t.push(0, b"b", 0, 0, BAD, &classes(&[])));
        assert!(t.push(1, b"x", 0, 0, UNREAD, &classes(&[])));
        t
    }

    fn bytes(t: &SavedTree) -> Vec<u8> {
        let mut out = Vec::new();
        t.write(&mut out, ID, NOW).unwrap();
        out
    }

    fn read(file: &[u8], now: u64) -> Result<Option<SavedTree>> {
        let len = u64::try_from(file.len()).unwrap();
        SavedTree::read(&mut Cursor::new(file), len, ID, now)
    }

    #[test]
    fn a_tree_round_trips() {
        let t = sample();
        let file = bytes(&t);
        assert_eq!(
            u64::try_from(file.len()).unwrap(),
            file_len_of(4, 3, 3).unwrap()
        );
        let back = read(&file, NOW).unwrap().unwrap();
        assert_eq!(back, t);
        assert_eq!(back.folder(1).unwrap().name, b"a");
        assert_eq!(back.folder(3).unwrap().parent, 1);
        assert_eq!(back.class_arrays()[1], classes(&[(0, 100), (5, 200)]));
    }

    #[test]
    fn another_drive_version_age_or_magic_is_not_an_error() {
        let file = bytes(&sample());
        let len = u64::try_from(file.len()).unwrap();
        assert!(
            SavedTree::read(&mut Cursor::new(&file), len, [9; 16], NOW)
                .unwrap()
                .is_none()
        );
        // Older than 30 days, and saved in the far future.
        assert!(read(&file, NOW + MAX_AGE_SECS + 1).unwrap().is_none());
        assert!(read(&file, NOW - FUTURE_SLACK_SECS - 1).unwrap().is_none());
        assert!(read(&file, NOW + MAX_AGE_SECS).unwrap().is_some());
        let mut other = file.clone();
        other[8] = 2;
        assert!(read(&other, NOW).unwrap().is_none());
        other = file.clone();
        other[0] = b'X';
        assert!(read(&other, NOW).unwrap().is_none());
        assert!(read(&file[..5], NOW).unwrap().is_none());
        assert!(read(&[], NOW).unwrap().is_none());
    }

    #[test]
    fn a_truncated_file_is_corrupt_at_every_length() {
        let file = bytes(&sample());
        for cut in 8..file.len() {
            let result = read(&file[..cut], NOW);
            assert!(
                matches!(result, Ok(None) | Err(_)),
                "cut {cut} was accepted"
            );
            if cut >= usize::try_from(HEADER_LEN).unwrap() {
                assert!(result.is_err(), "cut {cut} was not an error");
            }
        }
    }

    #[test]
    fn a_flipped_byte_is_caught_by_the_checksum_or_a_check() {
        let file = bytes(&sample());
        for i in 0..file.len() {
            let mut bad = file.clone();
            bad[i] ^= 0x40;
            // Only a flip in the identity, version, magic or age fields may read as "not
            // current"; none may read as the original tree.
            if let Ok(Some(tree)) = read(&bad, NOW) {
                panic!("flip at {i} was accepted: {} folders", tree.len());
            }
        }
    }

    /// Rebuilds a file from raw sections with a correct checksum, so a test can break one rule
    /// the checksum would not catch.
    fn forge(edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut file = bytes(&sample());
        file.truncate(file.len() - 8);
        edit(&mut file);
        let mut hash = Fnv::new();
        hash.update(&file);
        file.extend_from_slice(&hash.finish().to_le_bytes());
        let len = u64::try_from(file.len()).unwrap();
        file[56..64].copy_from_slice(&len.to_le_bytes());
        file
    }

    #[test]
    fn broken_structure_with_a_good_checksum_is_refused() {
        // Section starts for the sample (4 folders, 3 name bytes, 3 class values).
        let (names, ends, parent, own_bytes, flags) =
            (64usize, 67usize, 83usize, 99usize, 147usize);
        let put32 =
            |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
        assert!(read(&forge(|_| {}), NOW).unwrap().is_some());
        // A parent that is not earlier, and a root with a parent.
        assert!(read(&forge(|f| put32(f, parent + 4, 5)), NOW).is_err());
        assert!(read(&forge(|f| put32(f, parent, 1)), NOW).is_err());
        // A slash in a name.
        assert!(read(&forge(|f| f[names] = b'/'), NOW).is_err());
        // Siblings out of order: a, b becomes b, a.
        assert!(
            read(
                &forge(|f| {
                    f[names] = b'b';
                    f[names + 1] = b'a';
                }),
                NOW
            )
            .is_err()
        );
        // A root with a name, and name ends that descend.
        assert!(read(&forge(|f| put32(f, ends, 1)), NOW).is_err());
        assert!(read(&forge(|f| put32(f, ends + 8, 0)), NOW).is_err());
        // Class bytes that do not add up to folder 1's own bytes.
        assert!(
            read(
                &forge(|f| f[own_bytes + 8..own_bytes + 16].copy_from_slice(&1u64.to_le_bytes())),
                NOW
            )
            .is_err()
        );
        // An unknown flag bit; an unread folder that holds bytes (the root has some).
        assert!(read(&forge(|f| f[flags] = 4), NOW).is_err());
        assert!(read(&forge(|f| f[flags] = UNREAD), NOW).is_err());
        // Both flags on a folder that holds nothing are fine.
        assert!(
            read(&forge(|f| f[flags + 3] = BAD | UNREAD), NOW)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn hostile_counts_are_refused_before_anything_is_allocated() {
        let file = bytes(&sample());
        for (at, value) in [
            (12usize, u64::from(u32::MAX)),
            (12, 0),
            (16, u64::MAX),
            (24, u64::MAX),
            (56, u64::MAX),
        ] {
            let mut bad = file.clone();
            if at == 12 {
                bad[at..at + 4].copy_from_slice(&u32::try_from(value).unwrap().to_le_bytes());
            } else {
                bad[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
            assert!(read(&bad, NOW).is_err(), "field at {at} = {value}");
        }
        // A count that fits the limits but not the file: the length check refuses it.
        let mut bad = file;
        bad[12..16].copy_from_slice(&1_000_000u32.to_le_bytes());
        assert!(read(&bad, NOW).is_err());
    }

    #[test]
    fn push_refuses_what_the_format_cannot_hold() {
        let mut t = SavedTree::new();
        assert!(t.push(0, b"", 0, 0, 0, &classes(&[])));
        assert!(
            !t.push(1, b"a", 0, 0, 0, &classes(&[])),
            "parent not earlier"
        );
        let long = vec![b'a'; MAX_NAME_BYTES + 1];
        assert!(!t.push(0, &long, 0, 0, 0, &classes(&[])));
        assert_eq!(t.len(), 1);
    }
}
