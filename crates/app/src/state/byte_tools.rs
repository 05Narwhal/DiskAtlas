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

//! Byte viewer additions with no GPUI in them (`x1-explorer-parity.md` 4.6): the data inspector's
//! further readings (floats, FILETIME, FAT dates, GUID, text), relative and percent "Go to byte",
//! and "Copy as". The base rules stay in `state/bytes.rs`.

use disk_atlas_lib::fs::Timestamp;
use disk_atlas_lib::fs::hfs::encoding::Encoding;

use super::bytes::{GoToError, parse_offset};
use crate::format;

/// Most bytes the data inspector reads: enough for a GUID.
pub const INSPECT_MAX: u64 = 16;

/// Most bytes of text the inspector decodes.
const TEXT_MAX: usize = 16;

/// Seconds from 1601-01-01 (Windows FILETIME) to 1970-01-01.
const FILETIME_TO_UNIX: i64 = 11_644_473_600;

/// Unix seconds from 1980 to 2100: dates outside are likely not dates.
const PLAUSIBLE_SECONDS: std::ops::Range<i64> = 315_532_800..4_102_444_800;

fn utc(seconds: i64) -> Option<String> {
    PLAUSIBLE_SECONDS.contains(&seconds).then(|| {
        format!(
            "{} UTC",
            format::date_time_at_offset(Timestamp::from_unix(seconds, 0), 0)
        )
    })
}

/// A FAT date and time: two little-endian words, time first. `None` for an impossible one.
pub fn fat_date(bytes: [u8; 4]) -> Option<String> {
    let time = u16::from_le_bytes([bytes[0], bytes[1]]);
    let date = u16::from_le_bytes([bytes[2], bytes[3]]);
    let (year, month, day) = (1980 + (date >> 9), (date >> 5) & 0xF, date & 0x1F);
    let (hour, minute, second) = (time >> 11, (time >> 5) & 0x3F, (time & 0x1F) * 2);
    ((1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60)
        .then(|| format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"))
}

/// A Windows FILETIME (100 ns ticks since 1601) as a date, when plausible.
pub fn filetime_date(ticks: u64) -> Option<String> {
    let seconds = i64::try_from(ticks / 10_000_000).ok()? - FILETIME_TO_UNIX;
    utc(seconds)
}

/// A GUID in its mixed-endian disk form, upper case.
pub fn guid(b: [u8; 16]) -> String {
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

/// Text for a fact line: control characters become `·`, so a selection of zeros stays one line.
fn visible(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '·' } else { c })
        .collect()
}

fn float_text(value: f64) -> String {
    if value.is_finite() && value != 0.0 && (value.abs() < 1e-4 || value.abs() >= 1e15) {
        format!("{value:e}")
    } else {
        format!("{value}")
    }
}

/// The readings [`super::bytes::value_facts`] does not give: floats, dates, GUID and text.
pub fn extra_facts(bytes: &[u8]) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    match *bytes {
        [a, b, c, d] => {
            let raw = [a, b, c, d];
            facts.push(("Float BE", float_text(f64::from(f32::from_be_bytes(raw)))));
            facts.push(("Float LE", float_text(f64::from(f32::from_le_bytes(raw)))));
            if let Some(date) = fat_date(raw) {
                facts.push(("FAT date", date));
            }
            if let Some(date) = utc(i64::from(u32::from_be_bytes(raw))) {
                facts.push(("Unix time BE", date));
            }
            if let Some(date) = utc(i64::from(u32::from_le_bytes(raw))) {
                facts.push(("Unix time LE", date));
            }
        }
        [a, b, c, d, e, f, g, h] => {
            let raw = [a, b, c, d, e, f, g, h];
            facts.push(("Float BE", float_text(f64::from_be_bytes(raw))));
            facts.push(("Float LE", float_text(f64::from_le_bytes(raw))));
            if let Some(date) = filetime_date(u64::from_le_bytes(raw)) {
                facts.push(("FILETIME", date));
            }
        }
        [..] if bytes.len() == 16 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(bytes);
            facts.push(("GUID", guid(raw)));
        }
        _ => {}
    }
    if !bytes.is_empty() {
        let shown = &bytes[..bytes.len().min(TEXT_MAX)];
        facts.push(("UTF-8", visible(&String::from_utf8_lossy(shown))));
        if shown.len() >= 2 {
            let units = |f: fn([u8; 2]) -> u16| -> Vec<u16> {
                shown.as_chunks::<2>().0.iter().map(|&p| f(p)).collect()
            };
            facts.push((
                "UTF-16 BE",
                visible(&String::from_utf16_lossy(&units(u16::from_be_bytes))),
            ));
            facts.push((
                "UTF-16 LE",
                visible(&String::from_utf16_lossy(&units(u16::from_le_bytes))),
            ));
        }
        let mut roman = String::new();
        Encoding::Roman.decode_into(shown, &mut roman);
        facts.push(("Mac OS Roman", visible(&roman)));
    }
    facts
}

// -------------------------------------------------------------------------------------------
// Go to byte: relative and percent
// -------------------------------------------------------------------------------------------

/// True for a character the "Go to byte" field accepts: those of an offset, `+`, `-` and `%`.
pub fn go_to_accepts(c: char) -> bool {
    super::bytes::go_to_accepts(c) || matches!(c, '+' | '-' | '%')
}

/// Where "Go to byte" goes in a stream of `len` bytes with the caret at `current`:
/// `1234`, `0x4D2`, `+16` / `-0x10` (from the caret), or `50%` (of the length).
pub fn go_to_from(text: &str, len: u64, current: u64) -> Result<u64, GoToError> {
    let text = text.trim();
    let last = len.checked_sub(1).ok_or(GoToError::PastEnd(0))?;
    if let Some(percent) = text.strip_suffix('%') {
        let percent = parse_offset(percent)?;
        if percent > 100 {
            return Err(GoToError::PastEnd(len));
        }
        // 128-bit: `len * percent` can pass u64 for a stream near 2^64 bytes.
        let at = u128::from(len) * u128::from(percent) / 100;
        return Ok(u64::try_from(at).unwrap_or(last).min(last));
    }
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'+') => (1i8, &text[1..]),
        Some(b'-') => (-1i8, &text[1..]),
        _ => (0i8, text),
    };
    let n = parse_offset(rest)?;
    let target = match sign {
        0 => Some(n),
        1 => current.checked_add(n),
        _ => current.checked_sub(n),
    };
    match target {
        Some(t) if t <= last => Ok(t),
        Some(_) | None if sign < 0 => Ok(0),
        _ => Err(GoToError::PastEnd(len)),
    }
}

// -------------------------------------------------------------------------------------------
// Copy as
// -------------------------------------------------------------------------------------------

/// A form the selection can be copied in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyAs {
    /// Plain pairs, no spaces.
    Hex,
    /// Pairs separated by spaces, 16 to a line.
    SpacedHex,
    /// `unsigned char data[] = { 0x41, ... };`
    CArray,
    Base64,
    /// The bytes as UTF-8, invalid sequences replaced.
    Text,
}

impl CopyAs {
    pub const ALL: [CopyAs; 5] = [
        CopyAs::Hex,
        CopyAs::SpacedHex,
        CopyAs::CArray,
        CopyAs::Base64,
        CopyAs::Text,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CopyAs::Hex => "Hex",
            CopyAs::SpacedHex => "Spaced",
            CopyAs::CArray => "C array",
            CopyAs::Base64 => "Base64",
            CopyAs::Text => "Text",
        }
    }
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The bytes written in `form`.
pub fn copy_as(bytes: &[u8], form: CopyAs) -> String {
    match form {
        CopyAs::Hex => {
            let mut out = String::with_capacity(bytes.len() * 2);
            for &b in bytes {
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 0xF)]));
            }
            out
        }
        CopyAs::SpacedHex => super::bytes::hex_text(bytes),
        CopyAs::CArray => {
            let mut out = String::from("unsigned char data[] = {");
            for (i, &b) in bytes.iter().enumerate() {
                out.push_str(if i == 0 {
                    "\n    "
                } else if i % 12 == 0 {
                    ",\n    "
                } else {
                    ", "
                });
                out.push_str("0x");
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 0xF)]));
            }
            out.push_str(if bytes.is_empty() { "};" } else { "\n};" });
            out
        }
        CopyAs::Base64 => {
            let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
            for chunk in bytes.chunks(3) {
                let n = chunk
                    .iter()
                    .enumerate()
                    .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
                for i in 0..4 {
                    if i <= chunk.len() {
                        out.push(char::from(B64[(n >> (18 - 6 * i) & 0x3F) as usize]));
                    } else {
                        out.push('=');
                    }
                }
            }
            out
        }
        CopyAs::Text => String::from_utf8_lossy(bytes).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_and_floats_read_in_disk_order() {
        let raw = [
            0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E,
            0xC9, 0x3B,
        ];
        let facts = extra_facts(&raw);
        assert!(facts.contains(&("GUID", "C12A7328-F81F-11D2-BA4B-00A0C93EC93B".to_owned())));
        let one = extra_facts(&1.5f32.to_be_bytes());
        assert!(one.contains(&("Float BE", "1.5".to_owned())));
        // Every length up to the limit, and a NaN, never panic.
        for len in 0..=40 {
            extra_facts(&vec![0xFFu8; len]);
        }
    }

    #[test]
    fn fat_dates_reject_impossible_fields() {
        // 2024-05-17 13:45:20 -> date = (44<<9)|(5<<5)|17, time = (13<<11)|(45<<5)|10.
        let date: u16 = (44 << 9) | (5 << 5) | 17;
        let time: u16 = (13 << 11) | (45 << 5) | 10;
        let t = time.to_le_bytes();
        let d = date.to_le_bytes();
        assert_eq!(
            fat_date([t[0], t[1], d[0], d[1]]).as_deref(),
            Some("2024-05-17 13:45:20")
        );
        assert_eq!(fat_date([0xFF; 4]), None);
        assert_eq!(fat_date([0; 4]), None);
        assert_eq!(filetime_date(u64::MAX), None);
    }

    #[test]
    fn go_to_forms() {
        assert_eq!(go_to_from("0x10", 100, 5), Ok(16));
        assert_eq!(go_to_from("+10", 100, 5), Ok(15));
        assert_eq!(go_to_from("-10", 100, 5), Ok(0));
        assert_eq!(go_to_from("+99", 100, 5), Err(GoToError::PastEnd(100)));
        assert_eq!(go_to_from("50%", 100, 0), Ok(50));
        assert_eq!(go_to_from("100%", 100, 0), Ok(99));
        assert_eq!(go_to_from("101%", 100, 0), Err(GoToError::PastEnd(100)));
        assert_eq!(go_to_from("50%", u64::MAX, 0), Ok(u64::MAX / 2));
        assert_eq!(go_to_from("1", 0, 0), Err(GoToError::PastEnd(0)));
        assert_eq!(go_to_from("+", 10, 0), Err(GoToError::Empty));
        assert_eq!(
            go_to_from("+0xFFFFFFFFFFFFFFFF", 10, 5),
            Err(GoToError::PastEnd(10))
        );
    }

    #[test]
    fn copy_forms() {
        assert_eq!(copy_as(b"Ma", CopyAs::Hex), "4D61");
        assert_eq!(copy_as(b"Man", CopyAs::Base64), "TWFu");
        assert_eq!(copy_as(b"Ma", CopyAs::Base64), "TWE=");
        assert_eq!(copy_as(b"M", CopyAs::Base64), "TQ==");
        assert_eq!(copy_as(b"", CopyAs::Base64), "");
        assert_eq!(
            copy_as(&[1, 2], CopyAs::CArray),
            "unsigned char data[] = {\n    0x01, 0x02\n};"
        );
        assert_eq!(copy_as(&[], CopyAs::CArray), "unsigned char data[] = {};");
    }
}
