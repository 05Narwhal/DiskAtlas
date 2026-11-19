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

//! The metadata cache behind the picture tags (Taken, Camera, Lens, ISO,
//! Focal length, Dimensions, Has GPS) and the Created tag.
//!
//! The name index holds neither a creation time nor anything about a
//! picture, and reading either for every entry of a volume would break the
//! build budget. So they are read on first use, for the entries a query
//! already left (see [`refine`]), and kept in a [`MetaCache`]: one
//! [`FileMeta`] per file, valid while the file's size and modified time are
//! the ones it was read with. The cache is saved to a file in the cache folder
//! (`<cache>/meta`, the app picks the name) and loaded again with [`MetaCache::load`].
//!
//! Reading a file is the app's job (the EXIF reader lives there); this
//! module sees it through [`MetaSource`].
//!
//! # File format (little-endian)
//!
//! | offset | size | field |
//! |--------|------|-------|
//! | 0      | 8    | magic [`MAGIC`] |
//! | 8      | 4    | version [`VERSION`] |
//! | 12     | 4    | record count n, at most [`MAX_RECORDS`] |
//! | 16     |      | n records, ascending by `path_hash`, no two equal |
//!
//! A record is [`RECORD_FIXED`] bytes, then the camera text, then the lens
//! text:
//!
//! | offset | size | field |
//! |--------|------|-------|
//! | 0      | 8    | `path_hash` ([`path_hash`]) |
//! | 8      | 8    | size (i.e. the size the file had; `u64::MAX` for none) |
//! | 16     | 8    | modified, Unix nanoseconds (`i64::MIN` for none) |
//! | 24     | 8    | created, Unix nanoseconds (`i64::MIN` for none) |
//! | 32     | 8    | taken, Unix nanoseconds (`i64::MIN` for none) |
//! | 40     | 4    | ISO (0 for none) |
//! | 44     | 4    | focal length in hundredths of a millimetre (0 for none) |
//! | 48     | 4    | width in pixels (0 for none) |
//! | 52     | 4    | height in pixels (0 for none) |
//! | 56     | 1    | flags: bit 0 has GPS; no other bit is set |
//! | 57     | 1    | camera text length in bytes |
//! | 58     | 1    | lens text length in bytes |
//! | 59     | 1    | reserved, 0 |
//!
//! # Loading a hostile file
//!
//! `Ok(None)` means "not ours or not current" (fewer than 8 bytes, another
//! magic, another version); the caller starts an empty cache. Any other
//! defect is `Err(Error::Corrupt)` naming the byte offset: a count over the
//! limit or over what the file can hold, a record that runs past the end,
//! text that is not UTF-8, a reserved bit set, hashes that are not strictly
//! ascending, bytes after the last record. Nothing is allocated from a
//! claimed count before the file length has been checked against it, and
//! the file is read record by record.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rayon::prelude::*;

use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::search::fold::fold;
use crate::search::index::{Index, NO_SIZE, NO_TIME};
use crate::search::kind::KindClass;

/// First eight bytes of a saved metadata cache.
pub const MAGIC: [u8; 8] = *b"DATLSMET";
/// Current format version.
pub const VERSION: u32 = 1;
/// Most records a cache holds (and a file may claim). About 200 bytes each in
/// memory with typical texts, so the cap holds the cache near 100 MB (X2 S1,
/// `performance.md` › "Memory"). A full cache stores no new paths; their
/// metadata is read again on the next refine. An older file with more records
/// fails to load and the cache starts empty.
pub const MAX_RECORDS: usize = 500_000;
/// Bytes of a record before its texts.
pub const RECORD_FIXED: usize = 60;
/// Longest camera or lens text, in bytes.
pub const MAX_TEXT: usize = 255;
/// What the errors call this file.
pub const STRUCTURE: &str = "saved picture metadata";

const HEADER_LEN: u64 = 16;
/// Entries per parallel piece of [`refine`].
const REFINE_CHUNK: usize = 64;

/// What is known about one file. Zero in a count field and `None` in a time
/// mean unknown; the texts are empty when unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileMeta {
    /// Creation time, Unix nanoseconds.
    pub created: Option<i64>,
    /// When a picture was taken, Unix nanoseconds (a camera clock has no
    /// time zone: the reader says which it assumed).
    pub taken: Option<i64>,
    /// Make and model, as shown.
    pub camera: String,
    /// Lens model, as shown.
    pub lens: String,
    /// ISO speed.
    pub iso: Option<u32>,
    /// Focal length in hundredths of a millimetre (35 mm is 3500).
    pub focal_x100: Option<u32>,
    /// Width in pixels.
    pub width: Option<u32>,
    /// Height in pixels.
    pub height: Option<u32>,
    /// The picture carries a GPS position.
    pub has_gps: bool,
}

/// How a cached record is found, and when it stops being valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetaKey {
    /// [`path_hash`] of the file's path.
    pub path_hash: u64,
    /// The size the file has now ([`u64::MAX`] when unknown).
    pub size: u64,
    /// The modified time the file has now, Unix nanoseconds ([`i64::MIN`]
    /// when unknown).
    pub modified: i64,
}

/// A 64-bit FNV-1a hash of a path, for [`MetaKey`]. Put a volume identifier
/// in front of the path so equal paths on two volumes differ.
pub fn path_hash(path: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in path.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    size: u64,
    modified: i64,
    meta: FileMeta,
}

/// Every file read so far, keyed by path; see the module docs.
#[derive(Debug, Clone, Default)]
pub struct MetaCache {
    map: HashMap<u64, Stored>,
}

impl MetaCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of records.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// True when there is no record.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The record of `key`, when it was read from a file with this size and
    /// modified time.
    pub fn get(&self, key: &MetaKey) -> Option<&FileMeta> {
        let s = self.map.get(&key.path_hash)?;
        (s.size == key.size && s.modified == key.modified).then_some(&s.meta)
    }

    /// Stores `meta` for `key`, replacing an older record of the same path.
    /// Texts longer than [`MAX_TEXT`] bytes are cut at a character boundary.
    /// False (nothing stored) when the cache is full and the path is new.
    pub fn insert(&mut self, key: MetaKey, mut meta: FileMeta) -> bool {
        if self.map.len() >= MAX_RECORDS && !self.map.contains_key(&key.path_hash) {
            return false;
        }
        clip(&mut meta.camera);
        clip(&mut meta.lens);
        meta.iso = meta.iso.filter(|&v| v != 0);
        meta.focal_x100 = meta.focal_x100.filter(|&v| v != 0);
        meta.width = meta.width.filter(|&v| v != 0);
        meta.height = meta.height.filter(|&v| v != 0);
        self.map.insert(
            key.path_hash,
            Stored {
                size: key.size,
                modified: key.modified,
                meta,
            },
        );
        true
    }

    /// Calls `f` with every record's metadata, in no particular order.
    pub fn for_each(&self, mut f: impl FnMut(&FileMeta)) {
        for stored in self.map.values() {
            f(&stored.meta);
        }
    }

    /// Writes the cache, records ascending by path hash.
    pub fn save(&self, out: &mut dyn Write) -> Result<()> {
        let mut hashes: Vec<u64> = self.map.keys().copied().collect();
        hashes.sort_unstable();
        let count = u32::try_from(hashes.len()).unwrap_or(u32::MAX);
        let mut head = Vec::with_capacity(16);
        head.extend_from_slice(&MAGIC);
        head.extend_from_slice(&VERSION.to_le_bytes());
        head.extend_from_slice(&count.to_le_bytes());
        write_all(out, &head)?;
        let mut buf = Vec::with_capacity(RECORD_FIXED + 2 * MAX_TEXT);
        for hash in hashes {
            let Some(s) = self.map.get(&hash) else {
                continue;
            };
            buf.clear();
            let m = &s.meta;
            buf.extend_from_slice(&hash.to_le_bytes());
            buf.extend_from_slice(&s.size.to_le_bytes());
            buf.extend_from_slice(&s.modified.to_le_bytes());
            buf.extend_from_slice(&m.created.unwrap_or(NO_TIME).to_le_bytes());
            buf.extend_from_slice(&m.taken.unwrap_or(NO_TIME).to_le_bytes());
            for v in [m.iso, m.focal_x100, m.width, m.height] {
                buf.extend_from_slice(&v.unwrap_or(0).to_le_bytes());
            }
            // Texts were clipped on insert; `min` keeps a hand-built one safe.
            let camera = m
                .camera
                .as_bytes()
                .get(..MAX_TEXT)
                .unwrap_or(m.camera.as_bytes());
            let lens = m
                .lens
                .as_bytes()
                .get(..MAX_TEXT)
                .unwrap_or(m.lens.as_bytes());
            buf.push(u8::from(m.has_gps));
            buf.push(u8::try_from(camera.len()).unwrap_or(u8::MAX));
            buf.push(u8::try_from(lens.len()).unwrap_or(u8::MAX));
            buf.push(0);
            buf.extend_from_slice(camera);
            buf.extend_from_slice(lens);
            write_all(out, &buf)?;
        }
        out.flush()
            .map_err(|e| io_error("saving the picture metadata", e))
    }

    /// Reads a cache saved by [`save`](Self::save). `file_len` is the real
    /// length of the file behind `input`. See the module docs for what is
    /// `Ok(None)` and what is an error.
    pub fn load(input: &mut dyn Read, file_len: u64) -> Result<Option<MetaCache>> {
        if file_len < 8 {
            return Ok(None);
        }
        let mut r = Reader {
            input,
            at: 0,
            len: file_len,
        };
        let magic: [u8; 8] = r.array()?;
        if magic != MAGIC {
            return Ok(None);
        }
        if file_len < HEADER_LEN {
            return Err(truncated(file_len, HEADER_LEN));
        }
        let version = u32::from_le_bytes(r.array()?);
        if version != VERSION {
            return Ok(None);
        }
        let count_at = r.at;
        let count = u32::from_le_bytes(r.array()?);
        let n = count as usize;
        if n > MAX_RECORDS {
            return Err(corrupt(
                count_at,
                CorruptKind::OutOfRange {
                    field: "record count",
                    value: u64::from(count),
                    limit_name: "MAX_RECORDS",
                    limit: MAX_RECORDS as u64,
                },
            ));
        }
        let needed = HEADER_LEN.saturating_add((n as u64).saturating_mul(RECORD_FIXED as u64));
        if needed > file_len {
            return Err(truncated(file_len, needed));
        }

        let mut map = HashMap::with_capacity(n.min(1 << 16));
        let mut last: Option<u64> = None;
        for _ in 0..n {
            let at = r.at;
            let fixed: [u8; RECORD_FIXED] = r.array()?;
            let rec = Fixed(&fixed);
            let hash = rec.u64(0);
            if last.is_some_and(|l| l >= hash) {
                return Err(corrupt(
                    at,
                    CorruptKind::InvalidValue {
                        field: "path hash order",
                        value: hash,
                    },
                ));
            }
            last = Some(hash);
            let flags = rec.byte(56);
            if flags > 1 || rec.byte(59) != 0 {
                return Err(corrupt(
                    at.saturating_add(56),
                    CorruptKind::InvalidValue {
                        field: "flags",
                        value: u64::from(flags),
                    },
                ));
            }
            let camera = r.text(usize::from(rec.byte(57)))?;
            let lens = r.text(usize::from(rec.byte(58)))?;
            let time = |off: usize| Some(rec.i64(off)).filter(|&t| t != NO_TIME);
            let count = |off: usize| Some(rec.u32(off)).filter(|&v| v != 0);
            map.insert(
                hash,
                Stored {
                    size: rec.u64(8),
                    modified: rec.i64(16),
                    meta: FileMeta {
                        created: time(24),
                        taken: time(32),
                        camera,
                        lens,
                        iso: count(40),
                        focal_x100: count(44),
                        width: count(48),
                        height: count(52),
                        has_gps: flags == 1,
                    },
                },
            );
        }
        if r.at != file_len {
            return Err(corrupt(
                r.at,
                CorruptKind::InvalidValue {
                    field: "bytes after the last record",
                    value: file_len.saturating_sub(r.at),
                },
            ));
        }
        Ok(Some(MetaCache { map }))
    }
}

/// Cuts `text` to at most [`MAX_TEXT`] bytes at a character boundary.
fn clip(text: &mut String) {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        text.truncate(end);
    }
}

/// A bounded reader: never reads past the file length it was given.
struct Reader<'a> {
    input: &'a mut dyn Read,
    at: u64,
    len: u64,
}

impl Reader<'_> {
    fn fill(&mut self, buf: &mut [u8]) -> Result<()> {
        let end = self.at.saturating_add(buf.len() as u64);
        if end > self.len {
            return Err(truncated(self.len, end));
        }
        self.input
            .read_exact(buf)
            .map_err(|e| io_error("reading the saved picture metadata", e))?;
        self.at = end;
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut buf = [0u8; N];
        self.fill(&mut buf)?;
        Ok(buf)
    }

    /// `len` bytes (at most 255) as UTF-8.
    fn text(&mut self, len: usize) -> Result<String> {
        let at = self.at;
        let mut buf = [0u8; MAX_TEXT];
        let Some(slot) = buf.get_mut(..len) else {
            return Ok(String::new());
        };
        self.fill(slot)?;
        std::str::from_utf8(slot).map(str::to_owned).map_err(|_| {
            corrupt(
                at,
                CorruptKind::InvalidValue {
                    field: "text is not UTF-8",
                    value: len as u64,
                },
            )
        })
    }
}

/// Little-endian fields of a fixed record; `off` is a constant inside it.
struct Fixed<'a>(&'a [u8; RECORD_FIXED]);

impl Fixed<'_> {
    fn bytes<const N: usize>(&self, off: usize) -> [u8; N] {
        self.0
            .get(off..off.saturating_add(N))
            .and_then(|s| s.try_into().ok())
            .unwrap_or([0; N])
    }
    fn byte(&self, off: usize) -> u8 {
        self.0.get(off).copied().unwrap_or(0)
    }
    fn u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.bytes(off))
    }
    fn u64(&self, off: usize) -> u64 {
        u64::from_le_bytes(self.bytes(off))
    }
    fn i64(&self, off: usize) -> i64 {
        i64::from_le_bytes(self.bytes(off))
    }
}

fn write_all(out: &mut dyn Write, bytes: &[u8]) -> Result<()> {
    out.write_all(bytes)
        .map_err(|e| io_error("saving the picture metadata", e))
}

fn io_error(op: &'static str, source: std::io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op,
            path: PathBuf::new(),
        },
        source,
    )
}

fn corrupt(at: u64, kind: CorruptKind) -> Error {
    Error::Corrupt(Corruption::new(STRUCTURE, Location::Byte(at), kind))
}

fn truncated(available: u64, needed: u64) -> Error {
    corrupt(available, CorruptKind::Truncated { needed, available })
}

/// What a query asks of the metadata. Ranges and texts of one kind are
/// alternatives (OR); different kinds must all hold (AND). Empty means no
/// restriction. Any tag but `created` admits pictures only, and only those
/// whose reader found the value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetaQuery {
    /// Creation time ranges, Unix nanoseconds.
    pub created: Vec<RangeInclusive<i64>>,
    /// Date-taken ranges, Unix nanoseconds.
    pub taken: Vec<RangeInclusive<i64>>,
    /// Camera texts: a picture passes when its camera holds one of them
    /// (case and accents ignored).
    pub camera: Vec<String>,
    /// Lens texts, matched as `camera` is.
    pub lens: Vec<String>,
    /// ISO ranges.
    pub iso: Vec<RangeInclusive<u32>>,
    /// Focal length ranges in hundredths of a millimetre.
    pub focal_x100: Vec<RangeInclusive<u32>>,
    /// Width ranges in pixels.
    pub width: Vec<RangeInclusive<u32>>,
    /// Height ranges in pixels.
    pub height: Vec<RangeInclusive<u32>>,
    /// `Some(true)` for pictures with a GPS position, `Some(false)` without.
    pub has_gps: Option<bool>,
}

impl MetaQuery {
    /// True when nothing is asked.
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && !self.needs_picture()
    }

    /// True when a picture tag is set, so only pictures can pass.
    pub fn needs_picture(&self) -> bool {
        !(self.taken.is_empty()
            && self.camera.is_empty()
            && self.lens.is_empty()
            && self.iso.is_empty()
            && self.focal_x100.is_empty()
            && self.width.is_empty()
            && self.height.is_empty()
            && self.has_gps.is_none())
    }

    /// True when `m` satisfies every kind that is set.
    pub fn admits(&self, m: &FileMeta) -> bool {
        in_ranges(&self.created, m.created)
            && in_ranges(&self.taken, m.taken)
            && holds_any(&self.camera, &m.camera)
            && holds_any(&self.lens, &m.lens)
            && in_ranges(&self.iso, m.iso)
            && in_ranges(&self.focal_x100, m.focal_x100)
            && in_ranges(&self.width, m.width)
            && in_ranges(&self.height, m.height)
            && self.has_gps.is_none_or(|want| want == m.has_gps)
    }
}

fn in_ranges<T: PartialOrd + Copy>(ranges: &[RangeInclusive<T>], value: Option<T>) -> bool {
    ranges.is_empty() || value.is_some_and(|v| ranges.iter().any(|r| r.contains(&v)))
}

fn holds_any(wanted: &[String], text: &str) -> bool {
    if wanted.is_empty() {
        return true;
    }
    if text.is_empty() {
        return false;
    }
    let folded = fold(text);
    wanted.iter().any(|w| folded.contains(&fold(w)))
}

/// Reads files for [`refine`].
pub trait MetaSource: Sync {
    /// The path to hash for `entry`, including whatever tells volumes apart;
    /// `None` when the entry cannot be read.
    fn path(&self, entry: u32) -> Option<String>;
    /// Reads `entry`'s metadata from its file. `Some` with empty fields for
    /// a file that is readable but holds none (so it is not read again);
    /// `None` for a failure, which is not cached.
    fn read(&self, entry: u32) -> Option<FileMeta>;
}

/// Progress of a [`refine`], for the field to show and poll.
#[derive(Debug, Default)]
pub struct MetaProgress {
    /// Entries that need a decision.
    pub total: AtomicUsize,
    /// Entries decided so far.
    pub done: AtomicUsize,
}

/// What one parallel piece of [`refine`] found.
struct Piece {
    admitted: Vec<u32>,
    fresh: Vec<(MetaKey, FileMeta)>,
}

/// Keeps the `entries` (in the order given) whose metadata satisfies
/// `query`. Records missing from `cache` are read through `source` in
/// parallel and added to it. With a picture tag set only files of the image
/// kind are looked at; otherwise (Created only) every entry is.
///
/// `None` when `cancel` was set; what was read before that is already in the
/// cache. Entries the source could not read are left out.
pub fn refine(
    index: &Index,
    entries: &[u32],
    query: &MetaQuery,
    cache: &mut MetaCache,
    source: &dyn MetaSource,
    cancel: &AtomicBool,
    progress: &MetaProgress,
) -> Option<Vec<u32>> {
    progress.done.store(0, Ordering::Relaxed);
    if query.is_empty() {
        progress.total.store(0, Ordering::Relaxed);
        return Some(entries.to_vec());
    }
    let pictures_only = query.needs_picture();
    let candidates: Vec<u32> = entries
        .iter()
        .copied()
        .filter(|&e| {
            !pictures_only || (!index.is_folder(e) && index.kind_class(e) == KindClass::Image)
        })
        .collect();
    progress.total.store(candidates.len(), Ordering::Relaxed);

    let known: &MetaCache = cache;
    let sizes = index.sizes();
    let times = index.modified_times();
    let pieces: Vec<Piece> = candidates
        .par_chunks(REFINE_CHUNK)
        .map(|chunk| {
            let mut piece = Piece {
                admitted: Vec::new(),
                fresh: Vec::new(),
            };
            for &e in chunk {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                progress.done.fetch_add(1, Ordering::Relaxed);
                let Some(path) = source.path(e) else {
                    continue;
                };
                let slot = e as usize;
                let key = MetaKey {
                    path_hash: path_hash(&path),
                    size: sizes.get(slot).copied().unwrap_or(NO_SIZE),
                    modified: times.get(slot).copied().unwrap_or(NO_TIME),
                };
                if let Some(meta) = known.get(&key) {
                    if query.admits(meta) {
                        piece.admitted.push(e);
                    }
                    continue;
                }
                let Some(meta) = source.read(e) else {
                    continue;
                };
                if query.admits(&meta) {
                    piece.admitted.push(e);
                }
                piece.fresh.push((key, meta));
            }
            piece
        })
        .collect();

    let mut out = Vec::new();
    for piece in pieces {
        for (key, meta) in piece.fresh {
            cache.insert(key, meta);
        }
        out.extend(piece.admitted);
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default, clippy::single_range_in_vec_init)]
mod tests {
    use std::io::Cursor;
    use std::sync::Mutex;

    use super::*;
    use crate::search::query::fixtures::{dir, file, index, root};

    fn key(hash: u64) -> MetaKey {
        MetaKey {
            path_hash: hash,
            size: 10,
            modified: 5,
        }
    }

    fn photo(camera: &str, iso: u32) -> FileMeta {
        FileMeta {
            taken: Some(1_000),
            camera: camera.to_owned(),
            iso: Some(iso),
            width: Some(4000),
            height: Some(3000),
            ..FileMeta::default()
        }
    }

    fn saved(cache: &MetaCache) -> Vec<u8> {
        let mut out = Vec::new();
        cache.save(&mut out).unwrap();
        out
    }

    fn load(bytes: &[u8]) -> Result<Option<MetaCache>> {
        MetaCache::load(&mut Cursor::new(bytes), bytes.len() as u64)
    }

    #[test]
    fn saved_cache_round_trips_and_checks_validity() {
        let mut cache = MetaCache::new();
        cache.insert(key(9), photo("Fujifilm X-T5", 400));
        cache.insert(key(3), FileMeta::default());
        let mut gps = photo("Canon Ünïcode", 100);
        gps.has_gps = true;
        gps.created = Some(-7);
        cache.insert(key(77), gps.clone());
        let back = load(&saved(&cache)).unwrap().unwrap();
        assert_eq!(back.len(), 3);
        assert_eq!(back.get(&key(77)), Some(&gps));
        assert_eq!(back.get(&key(3)), Some(&FileMeta::default()));
        // A file that changed (size or time) no longer matches.
        assert_eq!(back.get(&MetaKey { size: 11, ..key(9) }), None);
        assert_eq!(
            back.get(&MetaKey {
                modified: 6,
                ..key(9)
            }),
            None
        );
        // Over-long text is cut on a character boundary, not rejected.
        let mut long = FileMeta::default();
        long.camera = "é".repeat(300);
        cache.insert(key(1), long);
        let back = load(&saved(&cache)).unwrap().unwrap();
        let cut = &back.get(&key(1)).unwrap().camera;
        assert!(cut.len() <= MAX_TEXT && cut.chars().all(|c| c == 'é'));
    }

    #[test]
    fn hostile_files_are_errors_never_panics() {
        let mut cache = MetaCache::new();
        cache.insert(key(2), photo("A", 1));
        cache.insert(key(4), photo("B", 2));
        let good = saved(&cache);
        // Every truncation: not ours (shorter than the magic) or an error.
        for cut in 0..good.len() {
            let r = load(&good[..cut]);
            assert!(matches!(r, Ok(None) | Err(_)), "cut {cut}");
        }
        // A file longer than it claims.
        let mut long = good.clone();
        long.push(0);
        assert!(load(&long).is_err());
        // Wrong magic and wrong version are "not ours".
        let mut b = good.clone();
        b[0] ^= 1;
        assert!(matches!(load(&b), Ok(None)));
        let mut b = good.clone();
        b[8] = 9;
        assert!(matches!(load(&b), Ok(None)));
        // A count far past the file, and past the limit, allocates nothing.
        for count in [3u32, 1_000_000, u32::MAX] {
            let mut b = good.clone();
            b[12..16].copy_from_slice(&count.to_le_bytes());
            assert!(load(&b).is_err(), "count {count}");
        }
        // Hashes out of order, equal, a reserved bit, bad UTF-8.
        let rec = RECORD_FIXED + 1; // each record holds one text byte (camera)
        let mut b = good.clone();
        let (first, second) = (16, 16 + rec);
        let swap: Vec<u8> = b[first..first + 8].to_vec();
        let other: Vec<u8> = b[second..second + 8].to_vec();
        b[first..first + 8].copy_from_slice(&other);
        b[second..second + 8].copy_from_slice(&swap);
        assert!(load(&b).is_err());
        let mut b = good.clone();
        let equal: Vec<u8> = b[first..first + 8].to_vec();
        b[second..second + 8].copy_from_slice(&equal);
        assert!(load(&b).is_err());
        let mut b = good.clone();
        b[first + 56] = 2;
        assert!(load(&b).is_err());
        let mut b = good.clone();
        b[first + RECORD_FIXED] = 0xFF;
        assert!(load(&b).is_err());
        // Garbage behind a good header never panics.
        let mut seed = 0x1234_5678_9abc_def1u64;
        for len in [16usize, 17, 100, 500, 2000] {
            let mut b = good[..16].to_vec();
            while b.len() < len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                b.push(seed as u8);
            }
            let _ = load(&b);
        }
    }

    #[test]
    fn tags_or_within_a_kind_and_across_kinds() {
        let m = photo("Fujifilm X-T5", 400);
        let q = |f: fn(&mut MetaQuery)| {
            let mut q = MetaQuery::default();
            f(&mut q);
            q.admits(&m)
        };
        assert!(q(|_| {}));
        assert!(q(|q| q.camera = vec!["x-t5".into(), "nikon".into()]));
        assert!(!q(|q| q.camera = vec!["nikon".into()]));
        assert!(q(|q| q.iso = vec![50..=100, 200..=800]));
        assert!(!q(|q| q.iso = vec![50..=100, 1600..=3200]));
        // Kinds combine as AND.
        assert!(!q(|q| {
            q.iso = vec![200..=800];
            q.has_gps = Some(true);
        }));
        // A missing value fails a set range, and a set text.
        assert!(!q(|q| q.created = vec![0..=10]));
        assert!(!q(|q| q.lens = vec!["50".into()]));
    }

    /// Reads from a table by entry number and counts the reads.
    struct Table {
        metas: Vec<(u32, Option<FileMeta>)>,
        reads: Mutex<Vec<u32>>,
        stop_after: Option<(usize, &'static AtomicBool)>,
    }

    impl MetaSource for Table {
        fn path(&self, entry: u32) -> Option<String> {
            Some(format!("vol/{entry}"))
        }
        fn read(&self, entry: u32) -> Option<FileMeta> {
            let mut reads = self.reads.lock().unwrap();
            reads.push(entry);
            if let Some((n, flag)) = self.stop_after
                && reads.len() >= n
            {
                flag.store(true, Ordering::Relaxed);
            }
            self.metas.iter().find(|m| m.0 == entry)?.1.clone()
        }
    }

    #[test]
    fn refine_reads_once_and_follows_file_changes() {
        let idx = index(&[
            root("r"),
            dir("d", 0),
            file("a.jpg", 1).size(10).time(5),
            file("b.jpg", 1).size(10).time(5),
            file("c.txt", 1).size(10).time(5),
            file("d.jpg", 1).size(10).time(5),
        ]);
        let all: Vec<u32> = (1..idx.len()).collect();
        let metas = vec![
            (2, Some(photo("Fujifilm X-T5", 400))),
            (3, Some(photo("Nikon Z6", 100))),
            (5, None), // unreadable
        ];
        let table = Table {
            metas,
            reads: Mutex::new(Vec::new()),
            stop_after: None,
        };
        let never = AtomicBool::new(false);
        let progress = MetaProgress::default();
        let mut cache = MetaCache::new();
        let mut q = MetaQuery::default();
        q.camera = vec!["fujifilm".into()];
        let got = refine(&idx, &all, &q, &mut cache, &table, &never, &progress).unwrap();
        assert_eq!(got, vec![2]);
        // The folder and the text file were never looked at; the unreadable
        // picture is not cached.
        let mut reads = table.reads.lock().unwrap().clone();
        reads.sort_unstable();
        assert_eq!(reads, vec![2, 3, 5]);
        assert_eq!(cache.len(), 2);
        assert_eq!(progress.total.load(Ordering::Relaxed), 3);

        // A second query is answered from the cache, except the unreadable one.
        table.reads.lock().unwrap().clear();
        q.camera = vec!["nikon".into()];
        let got = refine(&idx, &all, &q, &mut cache, &table, &never, &progress).unwrap();
        assert_eq!(got, vec![3]);
        assert_eq!(*table.reads.lock().unwrap(), vec![5]);

        // A changed modified time forces a read again.
        let idx2 = index(&[
            root("r"),
            dir("d", 0),
            file("a.jpg", 1).size(10).time(99),
            file("b.jpg", 1).size(10).time(5),
            file("c.txt", 1).size(10).time(5),
            file("d.jpg", 1).size(10).time(5),
        ]);
        table.reads.lock().unwrap().clear();
        refine(&idx2, &all, &q, &mut cache, &table, &never, &progress).unwrap();
        let mut reads = table.reads.lock().unwrap().clone();
        reads.sort_unstable();
        assert_eq!(reads, vec![2, 5]);

        // An empty query changes nothing and reads nothing.
        table.reads.lock().unwrap().clear();
        let got = refine(
            &idx,
            &all,
            &MetaQuery::default(),
            &mut cache,
            &table,
            &never,
            &progress,
        );
        assert_eq!(got, Some(all.clone()));
        assert!(table.reads.lock().unwrap().is_empty());
    }

    #[test]
    fn refine_cancelled_keeps_what_it_read() {
        static STOP: AtomicBool = AtomicBool::new(false);
        let mut specs = vec![root("r")];
        for i in 0..40 {
            specs.push(file(&format!("p{i}.jpg"), 0).size(1).time(1));
        }
        let idx = index(&specs);
        let all: Vec<u32> = (1..idx.len()).collect();
        let metas = all.iter().map(|&e| (e, Some(photo("Cam", 100)))).collect();
        let table = Table {
            metas,
            reads: Mutex::new(Vec::new()),
            stop_after: Some((3, &STOP)),
        };
        let mut cache = MetaCache::new();
        let mut q = MetaQuery::default();
        q.iso = vec![100..=100];
        let got = refine(
            &idx,
            &all,
            &q,
            &mut cache,
            &table,
            &STOP,
            &MetaProgress::default(),
        );
        assert_eq!(got, None);
        assert!(cache.len() >= 3 && cache.len() < 40);
    }
}
