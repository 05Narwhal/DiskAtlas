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

//! Picture details for the search tags: [`FileMeta`] from what `preview::exif` read.
//!
//! The engine's metadata cache (`disk_atlas_lib::search::meta`) holds typed values; the EXIF
//! reader produces display rows. This maps the rows the tags need. A camera clock has no time
//! zone, so "Taken" is read as UTC: tags compare dates, and a few hours of shift only matters at
//! midnight.

// Q7 wires the tag chips to this; until then only the tests call it.
#![allow(dead_code)]

use disk_atlas_lib::search::FileMeta;

use crate::preview::exif::Metadata;

/// The typed details of `md`. Creation time is not in the file: the caller fills `created` from
/// the filesystem.
pub fn from_exif(md: &Metadata) -> FileMeta {
    let value = |label: &str| {
        md.entries
            .iter()
            .find(|e| e.label == label)
            .map(|e| e.value.as_str())
    };
    let make = value("Make").unwrap_or_default();
    let model = value("Model").unwrap_or_default();
    // Many cameras repeat the maker in the model ("Canon" + "Canon EOS R5").
    let camera = if !make.is_empty() && model.to_lowercase().starts_with(&make.to_lowercase()) {
        model.to_owned()
    } else {
        format!("{make} {model}").trim().to_owned()
    };
    FileMeta {
        created: None,
        taken: value("Taken").and_then(parse_taken),
        camera,
        lens: value("Lens").unwrap_or_default().to_owned(),
        iso: value("ISO")
            .and_then(first_number)
            .and_then(|n| u32::try_from(n).ok()),
        focal_x100: value("Focal length").and_then(focal_x100),
        width: md.width,
        height: md.height,
        has_gps: md.gps.is_some(),
    }
}

/// "2023-05-01 12:30:45" (the form the reader shows) as Unix nanoseconds, read as UTC. `None` for
/// anything else, including a zero date or an impossible one.
pub fn parse_taken(text: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let b = text.as_bytes();
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || b.get(10) != Some(&b' ') {
        return None;
    }
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days_in = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if y < 1 || d < 1 || d > days_in || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's civil-from-days, inverted).
    let y_adj = if mo <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + h * 3_600 + mi * 60 + s;
    seconds.checked_mul(1_000_000_000)
}

/// The first run of digits in `text`.
fn first_number(text: &str) -> Option<u64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let rest = text.get(start..)?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest.get(..end)?.parse().ok()
}

/// "35 mm" or "23.5 mm" as hundredths of a millimetre.
fn focal_x100(text: &str) -> Option<u32> {
    let number: String = text
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let mm: f64 = number.parse().ok()?;
    let x100 = (mm * 100.0).round();
    (x100 > 0.0 && x100 < f64::from(u32::MAX)).then_some(x100 as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::exif::{Entry, Group};

    fn entry(label: &str, value: &str) -> Entry {
        Entry {
            group: Group::Other,
            label: label.to_owned(),
            value: value.to_owned(),
            tag: String::new(),
        }
    }

    #[test]
    fn taken_is_read_as_utc_and_garbage_is_refused() {
        assert_eq!(parse_taken("1970-01-01 00:00:00"), Some(0));
        assert_eq!(
            parse_taken("2000-03-01 00:00:01"),
            Some(951_868_801_000_000_000)
        );
        assert_eq!(parse_taken("1969-12-31 23:59:59"), Some(-1_000_000_000));
        for bad in [
            "",
            "0000-00-00 00:00:00",
            "2023-02-29 10:00:00",
            "2023-13-01 10:00:00",
            "2023-05-01T10:00:00",
            "2023-05-01 25:00:00",
            "2023-0x-01 10:00:00",
            "2023-05-01 10:0",
            "日本語日本語日本語日本語日本語日本語",
        ] {
            assert_eq!(parse_taken(bad), None, "{bad:?}");
        }
        assert!(parse_taken("2024-02-29 12:00:00").is_some());
    }

    #[test]
    fn exif_rows_become_typed_details() {
        let md = Metadata {
            width: Some(6000),
            height: Some(4000),
            gps: Some((1.0, 2.0)),
            entries: vec![
                entry("Make", "Canon"),
                entry("Model", "Canon EOS R5"),
                entry("Lens", "RF24-70mm F2.8"),
                entry("ISO", "400, 400"),
                entry("Focal length", "23.5 mm"),
                entry("Taken", "2023-05-01 12:30:45"),
            ],
            ..Metadata::default()
        };
        let m = from_exif(&md);
        assert_eq!(m.camera, "Canon EOS R5");
        assert_eq!((m.iso, m.focal_x100), (Some(400), Some(2350)));
        assert_eq!(
            (m.width, m.height, m.has_gps),
            (Some(6000), Some(4000), true)
        );
        assert!(m.taken.is_some() && m.created.is_none());
        // Missing rows stay unknown; a maker without a model keeps the maker.
        let md = Metadata {
            entries: vec![entry("Make", "Fujifilm"), entry("ISO", "high")],
            ..Metadata::default()
        };
        let m = from_exif(&md);
        assert_eq!(
            (m.camera.as_str(), m.iso, m.taken),
            ("Fujifilm", None, None)
        );
    }
}
