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

//! The parts of the bytes view that are not about one row: how many bytes a row holds and how they
//! are grouped, the Find pattern and the scans behind Next, Previous and the match count, and the
//! minimap's byte classes. Pure and blocking; the view runs the scans on the background executor.
//! Design: `x1-explorer-parity.md` 4.6.
//!
//! Every read goes through a closure over the stream's windowed reader, one chunk at a time:
//! nothing loads a whole stream.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use super::bytes::hex_row_chars;

// -------------------------------------------------------------------------------------------
// Row layout
// -------------------------------------------------------------------------------------------

/// How many bytes a row holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerRow {
    /// The most of 32, 16 and 8 that fit the width.
    Auto,
    Fixed(u8),
}

impl PerRow {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Fixed(8), Self::Fixed(16), Self::Fixed(32)];

    pub fn label(self) -> String {
        match self {
            Self::Auto => "Auto".to_owned(),
            Self::Fixed(n) => n.to_string(),
        }
    }
}

/// Bytes grouped in the hex column.
pub const GROUPS: [u8; 4] = [1, 2, 4, 8];

/// Characters between the offset and the hex column and between the hex and the text column.
const GAP: usize = 2;

/// The bytes per row for `choice` in a grid `chars` characters wide.
pub fn per_row(choice: PerRow, chars: usize, digits: usize, group: usize) -> usize {
    match choice {
        PerRow::Fixed(n) => usize::from(n).clamp(8, 32),
        PerRow::Auto => [32, 16, 8]
            .into_iter()
            .find(|&n| digits + GAP + hex_row_chars(n, group) + GAP + n <= chars)
            .unwrap_or(8),
    }
}

// -------------------------------------------------------------------------------------------
// Find
// -------------------------------------------------------------------------------------------

/// What the Find field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindMode {
    /// The typed characters as UTF-8.
    Text,
    /// Hex digits, spaces allowed between them.
    Hex,
}

/// Longest pattern, in bytes.
pub const MAX_PATTERN: usize = 64;

/// Most characters the field holds.
pub const FIND_MAX_CHARS: usize = 160;

/// Why the field's text is not a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    Empty,
    NotHex,
    OddDigits,
    TooLong,
}

impl PatternError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Type something to find.",
            Self::NotHex => "Hex mode takes 0-9 and A-F.",
            Self::OddDigits => "Hex needs two digits for each byte.",
            Self::TooLong => "Find takes up to 64 bytes.",
        }
    }
}

/// The bytes `text` stands for in `mode`.
pub fn parse_pattern(text: &str, mode: FindMode) -> Result<Vec<u8>, PatternError> {
    let pattern = match mode {
        FindMode::Text => text.as_bytes().to_vec(),
        FindMode::Hex => {
            let mut digits = Vec::new();
            for c in text.chars().filter(|c| !c.is_whitespace() && *c != '_') {
                digits.push(c.to_digit(16).ok_or(PatternError::NotHex)? as u8);
            }
            if digits.len() % 2 != 0 {
                return Err(PatternError::OddDigits);
            }
            digits.chunks(2).map(|p| p[0] << 4 | p[1]).collect()
        }
    };
    if pattern.is_empty() {
        Err(PatternError::Empty)
    } else if pattern.len() > MAX_PATTERN {
        Err(PatternError::TooLong)
    } else {
        Ok(pattern)
    }
}

/// True for a character the field takes in `mode` (text mode takes any printable one).
pub fn find_accepts(c: char, mode: FindMode) -> bool {
    match mode {
        FindMode::Text => !c.is_control(),
        FindMode::Hex => c.is_ascii_hexdigit() || c == ' ',
    }
}

/// Bytes read at a time while scanning.
pub const CHUNK: u64 = 1024 * 1024;

/// The count stops here and reads "10,000+".
pub const COUNT_CAP: u64 = 10_000;

/// Why a scan ended without an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    Cancelled,
    Read(String),
}

/// The reader a scan uses: fills the buffer from the offset.
pub type Reader<'a> = &'a mut dyn FnMut(u64, &mut [u8]) -> Result<(), String>;

fn read_range(read: Reader, from: u64, to: u64) -> Result<Vec<u8>, ScanError> {
    // At most one chunk and a pattern's tail.
    let mut buf = vec![0u8; to.saturating_sub(from) as usize];
    read(from, &mut buf).map_err(ScanError::Read)?;
    Ok(buf)
}

/// The starts of `pattern` in `buf` (which begins at stream offset `base`) that lie in `own`.
fn hits_in(buf: &[u8], base: u64, pattern: &[u8], own: &Range<u64>) -> Vec<u64> {
    let n = pattern.len();
    let mut hits = Vec::new();
    if n == 0 || buf.len() < n {
        return hits;
    }
    let first = pattern[0];
    for i in 0..=buf.len() - n {
        let at = base + i as u64;
        if at >= own.end {
            break;
        }
        if at >= own.start && buf[i] == first && &buf[i..i + n] == pattern {
            hits.push(at);
        }
    }
    hits
}

/// The first match that starts in `range`.
pub fn find_first(
    read: Reader,
    len: u64,
    pattern: &[u8],
    range: Range<u64>,
    chunk: u64,
    cancel: &AtomicBool,
) -> Result<Option<u64>, ScanError> {
    let limit = range.end.min(len);
    let tail = pattern.len().saturating_sub(1) as u64;
    let mut at = range.start;
    while at < limit {
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        let own = at..at.saturating_add(chunk).min(limit);
        let buf = read_range(read, own.start, own.end.saturating_add(tail).min(len))?;
        if let Some(&hit) = hits_in(&buf, own.start, pattern, &own).first() {
            return Ok(Some(hit));
        }
        at = own.end;
    }
    Ok(None)
}

/// The last match that starts in `range`.
pub fn find_last(
    read: Reader,
    len: u64,
    pattern: &[u8],
    range: Range<u64>,
    chunk: u64,
    cancel: &AtomicBool,
) -> Result<Option<u64>, ScanError> {
    let start = range.start;
    let tail = pattern.len().saturating_sub(1) as u64;
    let mut hi = range.end.min(len);
    while hi > start {
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        let own = hi.saturating_sub(chunk).max(start)..hi;
        let buf = read_range(read, own.start, own.end.saturating_add(tail).min(len))?;
        if let Some(&hit) = hits_in(&buf, own.start, pattern, &own).last() {
            return Ok(Some(hit));
        }
        hi = own.start;
    }
    Ok(None)
}

/// Matches in the whole stream, up to `cap`: the count, and whether it stopped at the cap.
pub fn count(
    read: Reader,
    len: u64,
    pattern: &[u8],
    cap: u64,
    chunk: u64,
    cancel: &AtomicBool,
) -> Result<(u64, bool), ScanError> {
    let tail = pattern.len().saturating_sub(1) as u64;
    let mut found = 0u64;
    let mut at = 0u64;
    while at < len {
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        let own = at..at.saturating_add(chunk).min(len);
        let buf = read_range(read, own.start, own.end.saturating_add(tail).min(len))?;
        found += hits_in(&buf, own.start, pattern, &own).len() as u64;
        if found >= cap {
            return Ok((cap, true));
        }
        at = own.end;
    }
    Ok((found, false))
}

/// The next match after `from` (or before it, backwards), wrapping round the stream's ends.
/// `None` when the pattern is nowhere.
pub fn find_next(
    read: Reader,
    len: u64,
    pattern: &[u8],
    from: u64,
    forward: bool,
    chunk: u64,
    cancel: &AtomicBool,
) -> Result<Option<u64>, ScanError> {
    if forward {
        let after = from.saturating_add(1).min(len);
        if let Some(hit) = find_first(read, len, pattern, after..len, chunk, cancel)? {
            return Ok(Some(hit));
        }
        find_first(read, len, pattern, 0..after, chunk, cancel)
    } else {
        let before = from.min(len);
        if let Some(hit) = find_last(read, len, pattern, 0..before, chunk, cancel)? {
            return Ok(Some(hit));
        }
        find_last(read, len, pattern, before..len, chunk, cancel)
    }
}

// -------------------------------------------------------------------------------------------
// Minimap
// -------------------------------------------------------------------------------------------

/// Strips of the minimap.
pub const MINIMAP_STRIPS: usize = 160;

/// Bytes sampled at the start of each strip.
pub const MINIMAP_SAMPLE: usize = 64;

/// What a strip's sample mostly is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteClass {
    /// Not read (yet, or unreadable).
    Unknown,
    /// All zero bytes.
    Zero,
    /// Printable ASCII and white space.
    Text,
    /// Mostly 0xFF.
    Ones,
    /// Anything else.
    Binary,
}

/// The class of a sample.
pub fn classify(sample: &[u8]) -> ByteClass {
    if sample.is_empty() {
        return ByteClass::Unknown;
    }
    let n = sample.len();
    let zero = sample.iter().filter(|&&b| b == 0).count();
    let ones = sample.iter().filter(|&&b| b == 0xFF).count();
    let text = sample
        .iter()
        .filter(|&&b| matches!(b, 0x20..=0x7E | b'\t' | b'\n' | b'\r'))
        .count();
    if zero == n {
        ByteClass::Zero
    } else if ones * 10 >= n * 9 {
        ByteClass::Ones
    } else if text * 10 >= n * 9 {
        ByteClass::Text
    } else {
        ByteClass::Binary
    }
}

/// The offset a strip samples.
pub fn strip_offset(strip: usize, strips: usize, len: u64) -> u64 {
    if strips == 0 {
        return 0;
    }
    (u128::from(len) * strip as u128 / strips as u128) as u64
}

/// Where `offset` falls in a stream of `len` bytes, 0.0 to 1.0.
pub fn fraction(offset: u64, len: u64) -> f32 {
    if len == 0 {
        0.0
    } else {
        (offset as f64 / len as f64).clamp(0.0, 1.0) as f32
    }
}

/// The offset at `fraction` of the stream, kept inside it.
pub fn offset_at(fraction: f32, len: u64) -> u64 {
    if len == 0 || !fraction.is_finite() {
        return 0;
    }
    ((f64::from(fraction.clamp(0.0, 1.0)) * len as f64) as u64).min(len - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(data: &[u8], f: impl FnOnce(Reader, u64) -> T) -> T {
        let mut read = |at: u64, out: &mut [u8]| {
            let at = at as usize;
            out.copy_from_slice(data.get(at..at + out.len()).ok_or("past the end")?);
            Ok(())
        };
        f(&mut read, data.len() as u64)
    }

    #[test]
    fn patterns_parse_and_refuse() {
        assert_eq!(
            parse_pattern("de AD be ef", FindMode::Hex),
            Ok(vec![0xDE, 0xAD, 0xBE, 0xEF])
        );
        assert_eq!(
            parse_pattern("abc", FindMode::Hex),
            Err(PatternError::OddDigits)
        );
        assert_eq!(
            parse_pattern("zz", FindMode::Hex),
            Err(PatternError::NotHex)
        );
        assert_eq!(parse_pattern("", FindMode::Text), Err(PatternError::Empty));
        assert_eq!(parse_pattern("é", FindMode::Text), Ok(vec![0xC3, 0xA9]));
        assert_eq!(
            parse_pattern(&"a".repeat(65), FindMode::Text),
            Err(PatternError::TooLong)
        );
    }

    #[test]
    fn scans_find_matches_across_chunk_edges_and_wrap() {
        let mut data = vec![0u8; 100];
        data[14..18].copy_from_slice(b"NEED");
        data[60..64].copy_from_slice(b"NEED");
        let stop = AtomicBool::new(false);
        // Chunks of 16 put the first hit across an edge (14..18 spans 16).
        let next = |from, fwd| {
            run(&data, |r, len| {
                find_next(r, len, b"NEED", from, fwd, 16, &stop)
            })
        };
        assert_eq!(next(0, true), Ok(Some(14)));
        assert_eq!(next(14, true), Ok(Some(60)));
        assert_eq!(next(60, true), Ok(Some(14)), "wraps");
        assert_eq!(next(60, false), Ok(Some(14)));
        assert_eq!(next(14, false), Ok(Some(60)), "wraps backwards");
        assert_eq!(
            run(&data, |r, len| find_next(
                r, len, b"nope", 0, true, 16, &stop
            )),
            Ok(None)
        );
        // A pattern ending exactly at the end of the stream is found.
        data[96..100].copy_from_slice(b"TAIL");
        assert_eq!(
            run(&data, |r, len| find_next(
                r, len, b"TAIL", 0, true, 7, &stop
            )),
            Ok(Some(96))
        );
    }

    #[test]
    fn counts_cap_and_scans_cancel() {
        let data = b"ab".repeat(500);
        let stop = AtomicBool::new(false);
        assert_eq!(
            run(&data, |r, len| count(r, len, b"ab", COUNT_CAP, 33, &stop)),
            Ok((500, false))
        );
        assert_eq!(
            run(&data, |r, len| count(r, len, b"ab", 10, 33, &stop)),
            Ok((10, true))
        );
        stop.store(true, Ordering::Relaxed);
        assert_eq!(
            run(&data, |r, len| count(r, len, b"ab", 10, 33, &stop)),
            Err(ScanError::Cancelled)
        );
        // A failing read is an error, not a panic or a miss.
        let stop = AtomicBool::new(false);
        let mut bad = |_: u64, _: &mut [u8]| Err("bad sector".to_owned());
        assert_eq!(
            find_first(&mut bad, 10, b"a", 0..10, 4, &stop),
            Err(ScanError::Read("bad sector".into()))
        );
    }

    #[test]
    fn layout_and_classes() {
        assert_eq!(per_row(PerRow::Auto, 200, 8, 1), 32);
        assert_eq!(per_row(PerRow::Auto, 80, 8, 1), 16);
        assert_eq!(per_row(PerRow::Auto, 10, 8, 1), 8);
        assert_eq!(per_row(PerRow::Fixed(32), 10, 8, 1), 32);
        assert_eq!(classify(&[0; 64]), ByteClass::Zero);
        assert_eq!(classify(b"hello, world\n"), ByteClass::Text);
        assert_eq!(classify(&[0xFF; 8]), ByteClass::Ones);
        assert_eq!(classify(&[0x00, 0x9C, 0x12, 0xF0]), ByteClass::Binary);
        assert_eq!(classify(&[]), ByteClass::Unknown);
        assert_eq!(strip_offset(160, 160, u64::MAX), u64::MAX);
        assert_eq!(offset_at(1.0, 10), 9);
        assert_eq!(offset_at(f32::NAN, 10), 0);
    }
}
