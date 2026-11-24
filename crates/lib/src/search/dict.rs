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

//! Dictionaries of the values a volume really holds, for search suggestions (X2 §4.7).
//!
//! One [`Dict`] per [`Field`]: extension, kind, year, folder name, camera, lens and colour
//! label. Each value is interned once (one string arena and a span table, no `String` per
//! value) with the number of entries that carry it, ranked by that count. [`Dictionaries::of`]
//! reads them off an [`Index`] in one pass; [`Dictionaries::with_meta`] adds the camera and lens
//! values of the picture metadata read so far. [`Dict::suggest`] answers a typed prefix at a
//! word start, most common first, from a folded copy of the values (so a keystroke does no
//! allocation per value).
//!
//! The dictionaries are saved next to the saved index ([`Dictionaries::save`] and
//! [`Dictionaries::load`]) in the format below, and a hostile file is an error, never a panic.
//!
//! # File format (little-endian)
//!
//! | offset | size | field |
//! |--------|------|-------|
//! | 0      | 8    | magic [`MAGIC`] |
//! | 8      | 4    | version [`VERSION`] |
//! | 12     | 4    | field count, always [`Field::COUNT`] |
//! | 16     |      | one block per field in [`Field::ALL`] order |
//!
//! A block is a `u32` value count n (at most [`MAX_VALUES`]) and n records: `u32` count (at
//! least 1, never more than the record before it), `u8` length (1 to [`MAX_VALUE_BYTES`]), the
//! UTF-8 text. No bytes follow the last block.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;

use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::search::fold::fold;
use crate::search::index::{Index, NO_SIZE, NO_TIME};
use crate::search::kind::KindClass;
use crate::search::meta::{MetaCache, MetaKey, MetaSource, path_hash};

/// First eight bytes of a saved dictionary file.
pub const MAGIC: [u8; 8] = *b"DATLDICT";
/// Current format version.
pub const VERSION: u32 = 1;
/// Most values one dictionary keeps (and a file may claim): the commonest by count.
pub const MAX_VALUES: usize = 64 * 1024;
/// Longest value, in bytes. A longer one is cut at a character boundary.
pub const MAX_VALUE_BYTES: usize = 96;
/// What the errors call this file.
pub const STRUCTURE: &str = "saved search dictionaries";
/// Longest extension kept, in bytes.
const MAX_EXTENSION: usize = 16;
/// Years kept.
const YEARS: std::ops::RangeInclusive<i64> = 1970..=2100;
const HEADER_LEN: u64 = 16;

/// A kind of value that is suggested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// File extension without the dot, folded.
    Extension,
    /// The kind class's label (`KindClass::label`).
    Kind,
    /// Year of the modified time, as digits.
    Year,
    /// Folder names.
    Folder,
    /// Camera make and model.
    Camera,
    /// Lens model.
    Lens,
    /// Colour label number 1 to 7, as a digit.
    Label,
}

impl Field {
    /// Every field, in file order.
    pub const ALL: [Field; 7] = [
        Field::Extension,
        Field::Kind,
        Field::Year,
        Field::Folder,
        Field::Camera,
        Field::Lens,
        Field::Label,
    ];
    /// Number of fields.
    pub const COUNT: usize = Self::ALL.len();

    const fn slot(self) -> usize {
        self as usize
    }
}

/// A suggested value and how many entries carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match<'a> {
    /// The value as first seen (original case).
    pub text: &'a str,
    /// Entries with the value.
    pub count: u32,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: u32,
    len: u8,
    count: u32,
}

/// The values of one field: counted, ranked, interned.
#[derive(Debug, Clone, Default)]
pub struct Dict {
    /// The values as first seen, back to back.
    arena: String,
    /// The same, folded; every value has the same length and offset as in `arena`.
    folded: String,
    /// Most common first; equal counts by folded text.
    spans: Vec<Span>,
}

impl Dict {
    fn from_counts(counts: HashMap<String, (u32, String)>) -> Dict {
        let mut rows: Vec<(String, u32, String)> = counts
            .into_iter()
            .map(|(folded, (count, shown))| (folded, count, shown))
            .collect();
        rows.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rows.truncate(MAX_VALUES);
        let mut dict = Dict::default();
        for (_, count, shown) in rows {
            dict.push(&shown, count);
        }
        dict
    }

    fn push(&mut self, shown: &str, count: u32) {
        let shown = clip(shown);
        let (Ok(start), Ok(len)) = (u32::try_from(self.arena.len()), u8::try_from(shown.len()))
        else {
            return;
        };
        if shown.is_empty() {
            return;
        }
        self.arena.push_str(shown);
        self.folded.push_str(&fold(shown));
        self.spans.push(Span { start, len, count });
    }

    /// Byte range of a span in `arena` and `folded`.
    fn range(s: &Span) -> Option<std::ops::Range<usize>> {
        let start = s.start as usize;
        Some(start..start.checked_add(usize::from(s.len))?)
    }

    fn text(&self, s: &Span) -> &str {
        Self::range(s).and_then(|r| self.arena.get(r)).unwrap_or("")
    }

    /// Number of distinct values.
    pub fn len(&self) -> usize {
        self.spans.len()
    }

    /// True when there is no value.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The values in rank order, most common first.
    pub fn values(&self) -> impl Iterator<Item = Match<'_>> {
        self.spans.iter().map(|s| Match {
            text: self.text(s),
            count: s.count,
        })
    }

    /// Bytes held.
    pub fn heap_bytes(&self) -> usize {
        self.arena
            .len()
            .saturating_add(self.folded.len())
            .saturating_add(self.spans.len().saturating_mul(size_of::<Span>()))
    }

    /// At most `limit` values in which every word of `typed` begins some word of the value
    /// (case folded), most common first. Empty `typed` matches nothing.
    pub fn suggest(&self, typed: &str, limit: usize) -> Vec<Match<'_>> {
        let typed = fold(typed);
        let words: Vec<&str> = words(&typed).collect();
        if words.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for span in &self.spans {
            let Some(folded) = Self::range(span).and_then(|r| self.folded.get(r)) else {
                continue;
            };
            if words
                .iter()
                .all(|t| crate::search::dict::words(folded).any(|h| h.starts_with(t)))
            {
                out.push(Match {
                    text: self.text(span),
                    count: span.count,
                });
                if out.len() == limit {
                    break;
                }
            }
        }
        out
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

/// `text` cut to [`MAX_VALUE_BYTES`] at a character boundary.
fn clip(text: &str) -> &str {
    if text.len() <= MAX_VALUE_BYTES {
        return text;
    }
    let mut end = MAX_VALUE_BYTES;
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or("")
}

/// Counts values of one field while a pass runs.
#[derive(Default)]
struct Counter(HashMap<String, (u32, String)>);

impl Counter {
    fn add(&mut self, shown: &str) {
        let shown = clip(shown.trim());
        if shown.is_empty() {
            return;
        }
        let key = fold(shown);
        match self.0.get_mut(&key) {
            Some((count, _)) => *count = count.saturating_add(1),
            None => {
                self.0.insert(key, (1, shown.to_owned()));
            }
        }
    }
}

/// The dictionaries of one volume or place.
#[derive(Debug, Clone, Default)]
pub struct Dictionaries {
    dicts: [Dict; Field::COUNT],
}

impl Dictionaries {
    /// The dictionary of `field`.
    pub fn get(&self, field: Field) -> &Dict {
        static EMPTY: Dict = Dict {
            arena: String::new(),
            folded: String::new(),
            spans: Vec::new(),
        };
        self.dicts.get(field.slot()).unwrap_or(&EMPTY)
    }

    fn set(&mut self, field: Field, dict: Dict) {
        if let Some(slot) = self.dicts.get_mut(field.slot()) {
            *slot = dict;
        }
    }

    /// Dictionaries from `(field, value, count)` rows given in rank order for each field.
    /// For callers that have the values from elsewhere, and for tests.
    pub fn from_values(rows: &[(Field, &str, u32)]) -> Dictionaries {
        let mut out = Dictionaries::default();
        for &(field, text, count) in rows {
            if let Some(dict) = out.dicts.get_mut(field.slot()) {
                dict.push(text, count);
            }
        }
        out
    }

    /// Reads extension, kind, year, folder and label values off `index`. Camera and lens stay
    /// empty until [`with_meta`](Self::with_meta). Hidden and system entries are left out: they
    /// are not what a person searches for first.
    pub fn of(index: &Index) -> Dictionaries {
        let mut ext = Counter::default();
        let mut kind = Counter::default();
        let mut year = Counter::default();
        let mut folder = Counter::default();
        let mut label = Counter::default();
        for i in 1..index.len() {
            let Some(flags) = index.flags(i) else {
                continue;
            };
            if flags.is_hidden() || flags.is_system_item() {
                continue;
            }
            let name = index.name(i);
            if flags.is_folder() {
                folder.add(name);
            } else {
                if let Some(e) = extension_of(name) {
                    ext.add(e);
                }
                let class = flags.kind_class();
                if class != KindClass::Other {
                    kind.add(class.label());
                }
            }
            if let Some(t) = index.modified_nanos(i).filter(|&t| t != NO_TIME)
                && let Some(y) = year_of(t)
            {
                year.add(&y.to_string());
            }
            let colour = flags.label();
            if colour != 0 {
                label.add(&colour.to_string());
            }
        }
        let mut out = Dictionaries::default();
        out.set(Field::Extension, Dict::from_counts(ext.0));
        out.set(Field::Kind, Dict::from_counts(kind.0));
        out.set(Field::Year, Dict::from_counts(year.0));
        out.set(Field::Folder, Dict::from_counts(folder.0));
        out.set(Field::Label, Dict::from_counts(label.0));
        out
    }

    /// A copy whose camera and lens dictionaries are the values in `cache`.
    #[must_use]
    pub fn with_meta(&self, cache: &MetaCache) -> Dictionaries {
        let mut camera = Counter::default();
        let mut lens = Counter::default();
        cache.for_each(|meta| {
            camera.add(&meta.camera);
            lens.add(&meta.lens);
        });
        let mut out = self.clone();
        out.set(Field::Camera, Dict::from_counts(camera.0));
        out.set(Field::Lens, Dict::from_counts(lens.0));
        out
    }

    /// Dictionaries holding only the camera and lens values of the picture files of `index`
    /// that `cache` has a record for. A file is looked up exactly as `refine` keys it
    /// (`source.path` hashed, with the index's size and modified time), so a record of another
    /// volume, or of a file that changed since it was read, never counts. One pass over the
    /// entries.
    pub fn pictures_of(index: &Index, cache: &MetaCache, source: &dyn MetaSource) -> Dictionaries {
        let mut camera = Counter::default();
        let mut lens = Counter::default();
        if !cache.is_empty() {
            let sizes = index.sizes();
            let times = index.modified_times();
            for entry in 1..index.len() {
                if index.is_folder(entry) || index.kind_class(entry) != KindClass::Image {
                    continue;
                }
                let Some(path) = source.path(entry) else {
                    continue;
                };
                let slot = entry as usize;
                let key = MetaKey {
                    path_hash: path_hash(&path),
                    size: sizes.get(slot).copied().unwrap_or(NO_SIZE),
                    modified: times.get(slot).copied().unwrap_or(NO_TIME),
                };
                if let Some(meta) = cache.get(&key) {
                    camera.add(&meta.camera);
                    lens.add(&meta.lens);
                }
            }
        }
        let mut out = Dictionaries::default();
        out.set(Field::Camera, Dict::from_counts(camera.0));
        out.set(Field::Lens, Dict::from_counts(lens.0));
        out
    }

    /// These dictionaries without any camera or lens value: a volume's own values never carry
    /// pictures read elsewhere (those come from [`pictures_of`](Self::pictures_of) per index).
    #[must_use]
    pub fn without_pictures(mut self) -> Dictionaries {
        self.set(Field::Camera, Dict::default());
        self.set(Field::Lens, Dict::default());
        self
    }

    /// Bytes held by every dictionary.
    pub fn heap_bytes(&self) -> usize {
        self.dicts.iter().map(Dict::heap_bytes).sum()
    }

    /// Writes the dictionaries in the format of the module docs.
    pub fn save(&self, out: &mut dyn Write) -> Result<()> {
        let mut buf = Vec::with_capacity(64 * 1024);
        buf.extend_from_slice(&MAGIC);
        buf.extend_from_slice(&VERSION.to_le_bytes());
        buf.extend_from_slice(
            &u32::try_from(Field::COUNT)
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        );
        for dict in &self.dicts {
            let n = u32::try_from(dict.spans.len()).unwrap_or(u32::MAX);
            buf.extend_from_slice(&n.to_le_bytes());
            for span in &dict.spans {
                buf.extend_from_slice(&span.count.to_le_bytes());
                buf.push(span.len);
                buf.extend_from_slice(dict.text(span).as_bytes());
                if buf.len() >= 64 * 1024 {
                    write_all(out, &buf)?;
                    buf.clear();
                }
            }
        }
        write_all(out, &buf)?;
        out.flush()
            .map_err(|e| io_error("saving the dictionaries", e))
    }

    /// Reads dictionaries saved by [`save`](Self::save). `file_len` is the real length of the
    /// file behind `input`. `Ok(None)`: not ours or another version. Anything else wrong is
    /// `Err(Error::Corrupt)` with the byte offset.
    pub fn load(input: &mut dyn Read, file_len: u64) -> Result<Option<Dictionaries>> {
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
        if u32::from_le_bytes(r.array()?) != VERSION {
            return Ok(None);
        }
        let fields_at = r.at;
        let fields = u32::from_le_bytes(r.array()?);
        if fields as usize != Field::COUNT {
            return Err(corrupt(
                fields_at,
                CorruptKind::InvalidValue {
                    field: "field count",
                    value: u64::from(fields),
                },
            ));
        }
        let mut out = Dictionaries::default();
        for dict in &mut out.dicts {
            let n_at = r.at;
            let n = u32::from_le_bytes(r.array()?) as usize;
            if n > MAX_VALUES {
                return Err(corrupt(
                    n_at,
                    CorruptKind::OutOfRange {
                        field: "value count",
                        value: n as u64,
                        limit_name: "MAX_VALUES",
                        limit: MAX_VALUES as u64,
                    },
                ));
            }
            // Every record is at least 6 bytes: refuse a count the file cannot hold before
            // reserving anything for it.
            let needed = r.at.saturating_add((n as u64).saturating_mul(6));
            if needed > file_len {
                return Err(truncated(file_len, needed));
            }
            let mut last = u32::MAX;
            for _ in 0..n {
                let at = r.at;
                let head: [u8; 5] = r.array()?;
                let count = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
                let len = usize::from(head[4]);
                if count == 0 || count > last || len == 0 || len > MAX_VALUE_BYTES {
                    return Err(corrupt(
                        at,
                        CorruptKind::InvalidValue {
                            field: "dictionary record",
                            value: u64::from(count),
                        },
                    ));
                }
                last = count;
                let text_at = r.at;
                let mut text = [0u8; MAX_VALUE_BYTES];
                let Some(slot) = text.get_mut(..len) else {
                    continue;
                };
                r.fill(slot)?;
                let Ok(shown) = std::str::from_utf8(slot) else {
                    return Err(corrupt(
                        text_at,
                        CorruptKind::InvalidValue {
                            field: "text is not UTF-8",
                            value: len as u64,
                        },
                    ));
                };
                dict.push(shown, count);
            }
        }
        if r.at != file_len {
            return Err(corrupt(
                r.at,
                CorruptKind::InvalidValue {
                    field: "bytes after the last block",
                    value: file_len.saturating_sub(r.at),
                },
            ));
        }
        Ok(Some(out))
    }
}

/// The extension of a file name: after the last dot, not a leading one, short, letters and
/// digits only.
fn extension_of(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= MAX_EXTENSION
        && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some(ext)
}

/// The calendar year of a Unix time in nanoseconds, if it is one of [`YEARS`].
// The day count of an `i64` of nanoseconds is under 110,000,000, so none of this overflows.
#[allow(clippy::arithmetic_side_effects)]
fn year_of(nanos: i64) -> Option<i64> {
    let days = nanos.div_euclid(1_000_000_000).div_euclid(86_400);
    // Civil-from-days (H. Hinnant): the year of a day count since 1970-01-01.
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    if mp >= 10 {
        year += 1;
    }
    YEARS.contains(&year).then_some(year)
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
            .map_err(|e| io_error("reading the saved dictionaries", e))?;
        self.at = end;
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut buf = [0u8; N];
        self.fill(&mut buf)?;
        Ok(buf)
    }
}

fn write_all(out: &mut dyn Write, bytes: &[u8]) -> Result<()> {
    out.write_all(bytes)
        .map_err(|e| io_error("saving the dictionaries", e))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dict_of(values: &[(&str, u32)]) -> Dict {
        let mut d = Dict::default();
        for (v, c) in values {
            d.push(v, *c);
        }
        d
    }

    fn sample() -> Dictionaries {
        let mut d = Dictionaries::default();
        d.dicts[Field::Camera.slot()] = dict_of(&[
            ("Canon EOS R6", 1204),
            ("Canon EOS 5D Mark IV", 300),
            ("FUJIFILM X-T5", 20),
        ]);
        d.dicts[Field::Extension.slot()] = dict_of(&[("jpg", 9), ("jpeg", 2), ("rs", 1)]);
        d
    }

    #[test]
    fn suggestions_match_word_starts_ranked_by_count() {
        let d = sample();
        let cams = d.get(Field::Camera);
        let got: Vec<_> = cams.suggest("canon", 8).iter().map(|m| m.count).collect();
        assert_eq!(got, [1204, 300]);
        // Each typed word must begin some word; order does not matter, case does not either.
        let got = cams.suggest("R6 EOS", 8);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "Canon EOS R6");
        // A middle of a word is no match; nothing typed is no match; the limit holds.
        assert!(cams.suggest("anon", 8).is_empty());
        assert!(cams.suggest("  ", 8).is_empty());
        assert_eq!(cams.suggest("e", 1).len(), 1);
        assert!(d.get(Field::Lens).suggest("x", 8).is_empty());
    }

    #[test]
    fn years_come_from_unix_time() {
        let day = 86_400i64 * 1_000_000_000;
        assert_eq!(year_of(0), Some(1970));
        assert_eq!(year_of(365 * day - 1), Some(1970));
        assert_eq!(year_of(365 * day), Some(1971));
        // 2024-02-29 is day 19782; 2024-12-31 is day 20088; 2025-01-01 is day 20089.
        assert_eq!(year_of(19_782 * day), Some(2024));
        assert_eq!(year_of(20_088 * day), Some(2024));
        assert_eq!(year_of(20_089 * day), Some(2025));
        assert_eq!(year_of(-day), None);
        assert_eq!(year_of(i64::MAX), None);
    }

    #[test]
    fn extensions_need_a_stem_and_plain_letters() {
        assert_eq!(extension_of("a.JPG"), Some("JPG"));
        assert_eq!(extension_of("archive.tar.gz"), Some("gz"));
        assert_eq!(extension_of(".gitignore"), None);
        assert_eq!(extension_of("noext"), None);
        assert_eq!(extension_of("trailing."), None);
        assert_eq!(extension_of("x.a b"), None);
    }

    #[test]
    fn long_values_are_cut_at_a_character_boundary() {
        let long = "é".repeat(MAX_VALUE_BYTES);
        let d = dict_of(&[(&long, 1)]);
        let text = d.values().next().map(|m| m.text.len());
        assert_eq!(text, Some(MAX_VALUE_BYTES));
    }

    #[test]
    fn saved_dictionaries_load_back() {
        let d = sample();
        let mut bytes = Vec::new();
        d.save(&mut bytes).expect("save");
        let back = Dictionaries::load(&mut bytes.as_slice(), bytes.len() as u64)
            .expect("load")
            .expect("ours");
        for field in Field::ALL {
            let a: Vec<_> = d.get(field).values().collect();
            let b: Vec<_> = back.get(field).values().collect();
            assert_eq!(a, b);
        }
    }

    #[test]
    fn hostile_files_are_errors_not_panics() {
        let d = sample();
        let mut good = Vec::new();
        d.save(&mut good).expect("save");
        let load = |bytes: &[u8]| Dictionaries::load(&mut &*bytes, bytes.len() as u64);

        // Not ours, or another version: Ok(None).
        assert!(load(b"short").expect("short").is_none());
        assert!(load(&[0u8; 64]).expect("zeros").is_none());
        let mut other = good.clone();
        other[8] = 9;
        assert!(load(&other).expect("version").is_none());

        // Every cut-off prefix past the magic is an error.
        for cut in 8..good.len() {
            assert!(load(&good[..cut]).is_err(), "prefix of {cut} bytes");
        }
        // A claimed count the file cannot hold.
        let mut huge = good.clone();
        huge[16..20].copy_from_slice(&(MAX_VALUES as u32).to_le_bytes());
        assert!(load(&huge).is_err());
        huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(load(&huge).is_err());
        // Trailing bytes, a wrong field count.
        let mut tail = good.clone();
        tail.push(0);
        assert!(load(&tail).is_err());
        let mut fields = good.clone();
        fields[12] = 3;
        assert!(load(&fields).is_err());
        // A first record with count 0, a count that rises, a zero length, bad UTF-8.
        let mut zero = good.clone();
        zero[20..24].copy_from_slice(&0u32.to_le_bytes());
        assert!(load(&zero).is_err());
        let mut bad = good.clone();
        let last = bad.len() - 1;
        bad[last] = 0xFF;
        assert!(load(&bad).is_err());
    }

    /// Paths as "volume/name", so two volumes with equal names hash apart.
    struct Named(&'static str, Index);

    impl MetaSource for Named {
        fn path(&self, entry: u32) -> Option<String> {
            Some(format!("{}/{}", self.0, self.1.name(entry)))
        }

        fn read(&self, _entry: u32) -> Option<crate::search::meta::FileMeta> {
            None
        }
    }

    #[test]
    fn pictures_come_from_the_images_of_one_index_only() {
        use crate::search::meta::FileMeta;
        use crate::search::query::fixtures::{file, index, root};

        let specs = [root("r"), file("a.jpg", 0), file("b.txt", 0)];
        let key = |path: &str, size| MetaKey {
            path_hash: path_hash(path),
            size,
            modified: NO_TIME,
        };
        let cam = |camera: &str| FileMeta {
            camera: camera.to_owned(),
            lens: "Lens A".to_owned(),
            ..FileMeta::default()
        };
        let mut cache = MetaCache::new();
        cache.insert(key("one/a.jpg", 10), cam("Canon"));
        // The same file name on another volume, a text file with a camera, and a record of a
        // file that changed size since it was read.
        cache.insert(key("two/a.jpg", 10), cam("Nikon"));
        cache.insert(key("one/b.txt", 10), cam("Leica"));
        let one = Named("one", index(&specs));
        let d = Dictionaries::pictures_of(&one.1, &cache, &one);
        let cams: Vec<_> = d
            .get(Field::Camera)
            .values()
            .map(|m| (m.text, m.count))
            .collect();
        assert_eq!(cams, [("Canon", 1)]);
        assert_eq!(d.get(Field::Lens).len(), 1);
        assert!(d.get(Field::Extension).is_empty());

        let mut stale = MetaCache::new();
        stale.insert(key("one/a.jpg", 99), cam("Canon"));
        assert!(
            Dictionaries::pictures_of(&one.1, &stale, &one)
                .get(Field::Camera)
                .is_empty()
        );

        // A volume with no record, and an empty cache, offer nothing.
        let three = Named("three", index(&specs));
        assert!(
            Dictionaries::pictures_of(&three.1, &cache, &three)
                .get(Field::Camera)
                .is_empty()
        );
        assert!(
            Dictionaries::pictures_of(&one.1, &MetaCache::new(), &one)
                .get(Field::Camera)
                .is_empty()
        );
        assert!(d.without_pictures().get(Field::Camera).is_empty());
    }
}
