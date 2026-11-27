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

//! Picture details from the first bytes of a file: image size, bit depth and resolution, EXIF,
//! GPS, IPTC and XMP (x1 §4.3). Pure: bytes in, rows out; no I/O, no decoder.
//!
//! The bytes are hostile. Every offset and count is checked with `get` and checked arithmetic,
//! every walk has a bound (segments, IFDs, entries, value length, text length) and nothing
//! panics. A file that does not parse yields what parsed before the fault, or `None`.

use std::collections::HashSet;

/// How much of a file is read for details: EXIF lives in the first 256 KiB in practice.
pub const MAX_BYTES: usize = 1 << 20;

const MAX_IFDS: usize = 16;
const MAX_ENTRIES: usize = 512;
const MAX_ROWS: usize = 400;
const MAX_TEXT: usize = 240;
const MAX_SEGMENTS: usize = 256;

/// The groups of the Details rows, in the order they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Camera,
    Lens,
    Exposure,
    Date,
    Location,
    Software,
    Other,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::Lens => "Lens",
            Self::Exposure => "Exposure",
            Self::Date => "Date",
            Self::Location => "Location",
            Self::Software => "Software",
            Self::Other => "Other",
        }
    }
}

/// One field: what to show, and the tag as the file names it (shown on hover).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: Group,
    pub label: String,
    pub value: String,
    /// "Exif.Photo.FNumber", "XMP dc:title", "IPTC 2:90".
    pub tag: String,
}

/// Everything found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bit_depth: Option<u32>,
    pub colour_space: Option<String>,
    /// Pixels per inch, horizontal then vertical.
    pub dpi: Option<(f64, f64)>,
    pub entries: Vec<Entry>,
    /// Latitude and longitude in degrees, south and west negative.
    pub gps: Option<(f64, f64)>,
}

impl Metadata {
    fn push(&mut self, group: Group, label: &str, value: String, tag: String) {
        let value = clip(value);
        if self.entries.len() >= MAX_ROWS || value.is_empty() {
            return;
        }
        self.entries.push(Entry {
            group,
            label: label.to_owned(),
            value,
            tag,
        });
    }

    /// True when nothing at all was found.
    pub fn is_empty(&self) -> bool {
        self.width.is_none()
            && self.bit_depth.is_none()
            && self.dpi.is_none()
            && self.colour_space.is_none()
            && self.entries.is_empty()
    }

    /// The first value of a label.
    #[cfg(test)]
    pub fn value_of(&self, label: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.label == label)
            .map(|entry| entry.value.as_str())
    }

    /// An OpenStreetMap address for the GPS position.
    pub fn maps_url(&self) -> Option<String> {
        let (lat, lon) = self.gps?;
        Some(format!(
            "https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=15/{lat:.6}/{lon:.6}"
        ))
    }
}

fn clip(text: String) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    let trimmed = text.trim();
    if trimmed.chars().count() > MAX_TEXT {
        let mut cut: String = trimmed.chars().take(MAX_TEXT).collect();
        cut.push('…');
        return cut;
    }
    trimmed.to_owned()
}

/// True when `head` (the first bytes of a file) opens a container `parse` reads.
pub fn is_picture(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0xD8])
        || head.starts_with(b"\x89PNG\r\n\x1a\n")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
        || head.starts_with(b"II*\0")
        || head.starts_with(b"MM\0*")
        || (head.starts_with(b"II") && matches!(head.get(2), Some(0x55 | b'R')))
        || super::heif::is_heif(head)
}

/// Reads whatever picture details `bytes` (the start of a file) hold. `None` for a file that is
/// no picture this reads or has none.
pub fn parse(bytes: &[u8]) -> Option<Metadata> {
    let bytes = bytes.get(..MAX_BYTES).unwrap_or(bytes);
    if !is_picture(bytes) {
        return None;
    }
    let mut md = Metadata::default();
    if super::heif::is_heif(bytes) {
        // HEIC, HEIF, AVIF: the size from the boxes (already as shown, so no turn below), the
        // fields from the Exif block when it lies in what was read.
        let info = super::heif::info(bytes)?;
        if let Some(range) = info.exif.and_then(|range| bytes.get(range)) {
            tiff(range, &mut md);
        }
        md.width = Some(info.width);
        md.height = Some(info.height);
        return Some(md);
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        jpeg(bytes, &mut md);
    } else if bytes.starts_with(b"\x89PNG") {
        png(bytes, &mut md);
    } else if bytes.starts_with(b"RIFF") {
        webp(bytes, &mut md);
    } else {
        // TIFF, and the RAW files built on it (RW2 and ORF have other magic numbers).
        tiff(bytes, &mut md);
    }
    // A picture turned a quarter by its orientation tag is shown, and measured, that way round.
    if orientation(bytes) >= 5
        && let (Some(width), Some(height)) = (md.width, md.height)
    {
        md.width = Some(height);
        md.height = Some(width);
    }
    (!md.is_empty()).then_some(md)
}

/// The JPEG a picture carries as its own thumbnail (EXIF IFD1, or a RAW file's sub-IFD), as a
/// slice of `bytes`. `None` when there is none, or it lies outside what was read.
pub fn embedded_thumbnail(bytes: &[u8]) -> Option<&[u8]> {
    let bytes = bytes.get(..MAX_BYTES).unwrap_or(bytes);
    let tiff_bytes = if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut at = 2usize;
        let mut found = None;
        for _ in 0..MAX_SEGMENTS {
            while bytes.get(at) == Some(&0xFF) && bytes.get(at + 1) == Some(&0xFF) {
                at += 1;
            }
            let (Some(0xFF), Some(&marker)) = (bytes.get(at), bytes.get(at + 1)) else {
                break;
            };
            at += 2;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            let len = usize::from(be16(bytes, at)?);
            if len < 2 {
                break;
            }
            let seg = body(bytes, at + 2, len - 2);
            if marker == 0xE1 && seg.starts_with(b"Exif\0\0") {
                found = Some(&seg[6..]);
                break;
            }
            at = at.checked_add(len)?;
        }
        found?
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        bytes
    } else {
        return None;
    };
    let le = tiff_bytes.starts_with(b"II");
    let t = Tiff { b: tiff_bytes, le };
    // IFD0's successor (IFD1) first, then the sub-IFDs of RAW files.
    let first = t.u32(4)? as usize;
    let mut queue: Vec<usize> = Vec::new();
    let count = usize::from(t.u16(first)?).min(MAX_ENTRIES);
    let next_at = first.checked_add(2)?.checked_add(count.checked_mul(12)?)?;
    if let Some(ifd1) = t.u32(next_at).filter(|&o| o != 0) {
        queue.push(ifd1 as usize);
    }
    for i in 0..count {
        let entry = first + 2 + i * 12;
        if t.u16(entry) == Some(0x014A) {
            let n = t.u32(entry + 4).unwrap_or(0).min(4) as usize;
            let base = if n == 1 {
                Some(entry + 8)
            } else {
                t.u32(entry + 8).map(|o| o as usize)
            };
            for k in 0..n {
                if let Some(p) = base.and_then(|base| t.u32(base.checked_add(k * 4)?)) {
                    queue.push(p as usize);
                }
            }
        }
    }
    for ifd in queue.into_iter().take(MAX_IFDS) {
        let Some(count) = t.u16(ifd).map(usize::from) else {
            continue;
        };
        let (mut offset, mut length) = (None, None);
        for i in 0..count.min(MAX_ENTRIES) {
            let entry = ifd + 2 + i * 12;
            match t.u16(entry) {
                Some(0x0201) => offset = t.u32(entry + 8),
                Some(0x0202) => length = t.u32(entry + 8),
                _ => {}
            }
        }
        if let (Some(offset), Some(length)) = (offset, length) {
            let start = offset as usize;
            let end = start.checked_add(length as usize)?;
            if length >= 4
                && let Some(jpeg) = tiff_bytes.get(start..end)
                && jpeg.starts_with(&[0xFF, 0xD8])
            {
                return Some(jpeg);
            }
        }
    }
    None
}

/// The EXIF orientation (1 to 8) of a JPEG or TIFF picture, from the start of the file. 1 when
/// there is none or it is out of range (so callers can compare with 1 to skip work).
pub fn orientation(bytes: &[u8]) -> u16 {
    let bytes = bytes.get(..MAX_BYTES).unwrap_or(bytes);
    let tiff_bytes = if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut at = 2usize;
        let mut found = None;
        for _ in 0..MAX_SEGMENTS {
            while bytes.get(at) == Some(&0xFF) && bytes.get(at + 1) == Some(&0xFF) {
                at += 1;
            }
            let (Some(0xFF), Some(&marker)) = (bytes.get(at), bytes.get(at + 1)) else {
                break;
            };
            at += 2;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            let Some(len) = be16(bytes, at).map(usize::from) else {
                break;
            };
            if len < 2 {
                break;
            }
            let seg = body(bytes, at + 2, len - 2);
            if marker == 0xE1 && seg.starts_with(b"Exif  ") {
                found = Some(&seg[6..]);
                break;
            }
            let Some(next) = at.checked_add(len) else {
                break;
            };
            at = next;
        }
        found
    } else if bytes.starts_with(b"II* ") || bytes.starts_with(b"MM *") {
        Some(bytes)
    } else {
        None
    };
    let Some(tiff_bytes) = tiff_bytes else {
        return 1;
    };
    let t = Tiff {
        b: tiff_bytes,
        le: tiff_bytes.starts_with(b"II"),
    };
    let Some(first) = t.u32(4).map(|o| o as usize) else {
        return 1;
    };
    let count = t.u16(first).map_or(0, usize::from).min(MAX_ENTRIES);
    for i in 0..count {
        let entry = first + 2 + i * 12;
        if t.u16(entry) == Some(0x0112) {
            return t
                .u16(entry + 8)
                .filter(|v| (1..=8).contains(v))
                .unwrap_or(1);
        }
    }
    1
}

// ---------------------------------------------------------------------------------------------
// Containers

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// The bytes `at..at + len`, clipped to the buffer (empty when `at` is past it).
fn body(b: &[u8], at: usize, len: usize) -> &[u8] {
    b.get(at..at.saturating_add(len).min(b.len()))
        .unwrap_or(&[])
}

fn jpeg(b: &[u8], md: &mut Metadata) {
    let mut at = 2usize;
    for _ in 0..MAX_SEGMENTS {
        // Markers may be padded with 0xFF.
        while b.get(at) == Some(&0xFF) && b.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let (Some(0xFF), Some(&marker)) = (b.get(at), b.get(at + 1)) else {
            return;
        };
        at += 2;
        if marker == 0xD9 || marker == 0xDA {
            return; // end of image, start of scan: no more headers
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue; // standalone
        }
        let Some(len) = be16(b, at).map(usize::from) else {
            return;
        };
        if len < 2 {
            return;
        }
        let seg = body(b, at + 2, len - 2);
        match marker {
            0xE1 if seg.starts_with(b"Exif\0\0") => tiff(&seg[6..], md),
            0xE1 if seg.starts_with(b"http://ns.adobe.com/xap/1.0/\0") => xmp(&seg[29..], md),
            0xED if seg.starts_with(b"Photoshop 3.0\0") => iptc(&seg[14..], md),
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                if let (Some(&p), Some(h), Some(w)) = (seg.first(), be16(seg, 1), be16(seg, 3)) {
                    md.height.get_or_insert(u32::from(h));
                    md.width.get_or_insert(u32::from(w));
                    let comps = u32::from(seg.get(5).copied().unwrap_or(1));
                    md.bit_depth.get_or_insert(u32::from(p) * comps);
                }
            }
            0xE0 if seg.starts_with(b"JFIF\0") => {
                // Units 1 is dots per inch, 2 per centimetre.
                if let (Some(&unit), Some(x), Some(y)) = (seg.get(7), be16(seg, 8), be16(seg, 10)) {
                    let scale = match unit {
                        1 => 1.0,
                        2 => 2.54,
                        _ => 0.0,
                    };
                    if scale > 0.0 && x > 0 && y > 0 {
                        md.dpi
                            .get_or_insert((f64::from(x) * scale, f64::from(y) * scale));
                    }
                }
            }
            _ => {}
        }
        at = match at.checked_add(len) {
            Some(next) => next,
            None => return,
        };
    }
}

fn png(b: &[u8], md: &mut Metadata) {
    let mut at = 8usize;
    for _ in 0..MAX_SEGMENTS {
        let (Some(len), Some(kind)) = (be32(b, at), b.get(at + 4..at + 8)) else {
            return;
        };
        let start = at + 8;
        let seg = body(b, start, len as usize);
        match kind {
            b"IHDR" => {
                md.width = be32(seg, 0);
                md.height = be32(seg, 4);
                let depth = u32::from(seg.get(8).copied().unwrap_or(0));
                let channels = match seg.get(9) {
                    Some(0 | 3) => 1,
                    Some(4) => 2,
                    Some(2) => 3,
                    Some(6) => 4,
                    _ => 0,
                };
                if depth > 0 && channels > 0 {
                    md.bit_depth = Some(depth * channels);
                }
            }
            b"pHYs" if seg.get(8) == Some(&1) => {
                // Pixels per metre.
                if let (Some(x), Some(y)) = (be32(seg, 0), be32(seg, 4)) {
                    md.dpi = Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254));
                }
            }
            b"eXIf" => tiff(seg, md),
            b"iTXt" if seg.starts_with(b"XML:com.adobe.xmp\0") => {
                // keyword NUL, compression flag, method, language NUL, translated NUL, text
                let mut parts = seg[18..].get(2..).unwrap_or(&[]).splitn(3, |&c| c == 0);
                parts.next();
                parts.next();
                if let Some(text) = parts.next() {
                    xmp(text, md);
                }
            }
            b"IDAT" | b"IEND" => return,
            _ => {}
        }
        at = match start
            .checked_add(len as usize)
            .and_then(|e| e.checked_add(4))
        {
            Some(next) => next,
            None => return,
        };
    }
}

fn webp(b: &[u8], md: &mut Metadata) {
    let mut at = 12usize;
    for _ in 0..MAX_SEGMENTS {
        let (Some(kind), Some(len)) = (b.get(at..at + 4), le32(b, at + 4)) else {
            return;
        };
        let start = at + 8;
        let seg = body(b, start, len as usize);
        match kind {
            b"VP8X" if seg.len() >= 10 => {
                let dim = |i: usize| {
                    u32::from(seg[i]) | u32::from(seg[i + 1]) << 8 | u32::from(seg[i + 2]) << 16
                };
                md.width = Some(dim(4) + 1);
                md.height = Some(dim(7) + 1);
            }
            b"EXIF" => tiff(seg.strip_prefix(b"Exif\0\0").unwrap_or(seg), md),
            b"XMP " => xmp(seg, md),
            _ => {}
        }
        // Chunks are padded to even length.
        at = match start
            .checked_add(len as usize)
            .and_then(|e| e.checked_add(len as usize & 1))
        {
            Some(next) => next,
            None => return,
        };
    }
}

// ---------------------------------------------------------------------------------------------
// TIFF and EXIF

#[derive(Clone, Copy)]
struct Tiff<'a> {
    b: &'a [u8],
    le: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let v: [u8; 2] = self.b.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.le {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let v: [u8; 4] = self.b.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.le {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        })
    }
}

/// A decoded value, kept as numbers until the tag's formatter turns it into words.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Text(String),
    Ints(Vec<i64>),
    Rationals(Vec<(i64, i64)>),
    Floats(Vec<f64>),
    Bytes(Vec<u8>),
}

impl Value {
    fn first_int(&self) -> Option<i64> {
        match self {
            Self::Ints(v) => v.first().copied(),
            Self::Rationals(v) => v.first().and_then(|&(n, d)| (d != 0).then(|| n / d)),
            Self::Floats(v) => v.first().map(|f| *f as i64),
            _ => None,
        }
    }
    fn first_f64(&self) -> Option<f64> {
        match self {
            Self::Ints(v) => v.first().map(|&i| i as f64),
            Self::Rationals(v) => v
                .first()
                .and_then(|&(n, d)| (d != 0).then(|| n as f64 / d as f64)),
            Self::Floats(v) => v.first().copied(),
            _ => None,
        }
    }
    fn first_rational(&self) -> Option<(i64, i64)> {
        match self {
            Self::Rationals(v) => v.first().copied(),
            Self::Ints(v) => v.first().map(|&i| (i, 1)),
            _ => None,
        }
    }
    fn text(&self) -> String {
        match self {
            Self::Text(t) => t.clone(),
            Self::Ints(v) => join(v.iter().map(i64::to_string)),
            Self::Rationals(v) => join(v.iter().map(|&(n, d)| {
                if d == 0 {
                    "—".to_owned()
                } else if n % d == 0 {
                    (n / d).to_string()
                } else {
                    trim_float(n as f64 / d as f64)
                }
            })),
            Self::Floats(v) => join(v.iter().map(|f| trim_float(*f))),
            Self::Bytes(v) => {
                // UserComment: an 8-byte charset code then text.
                let text = v.get(8..).unwrap_or(v);
                String::from_utf8_lossy(text)
                    .trim_end_matches('\0')
                    .to_owned()
            }
        }
    }
}

fn join(parts: impl Iterator<Item = String>) -> String {
    parts.take(8).collect::<Vec<_>>().join(", ")
}

fn trim_float(f: f64) -> String {
    if !f.is_finite() {
        return "—".into();
    }
    let s = format!("{f:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn tiff(b: &[u8], md: &mut Metadata) {
    let le = match b.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return,
    };
    let t = Tiff { b, le };
    // The offset to IFD0 follows the magic number, whatever the magic is.
    let Some(first) = t.u32(4) else { return };
    let mut queue: Vec<(u32, Ifd)> = vec![(first, Ifd::Image)];
    let mut seen = HashSet::new();
    let mut gps = GpsParts::default();
    let mut resolution = Resolution::default();
    while let Some((offset, kind)) = queue.pop() {
        if seen.len() >= MAX_IFDS || !seen.insert(offset) {
            continue;
        }
        let at = offset as usize;
        let Some(count) = t.u16(at).map(usize::from) else {
            continue;
        };
        for i in 0..count.min(MAX_ENTRIES) {
            let entry = at + 2 + i * 12;
            let (Some(tag), Some(ty), Some(n)) = (t.u16(entry), t.u16(entry + 2), t.u32(entry + 4))
            else {
                break;
            };
            // Sub-IFD pointers are followed, not shown.
            match (kind, tag) {
                (Ifd::Image, 0x8769) => {
                    if let Some(p) = t.u32(entry + 8) {
                        queue.push((p, Ifd::Exif));
                    }
                    continue;
                }
                (Ifd::Image, 0x8825) => {
                    if let Some(p) = t.u32(entry + 8) {
                        queue.push((p, Ifd::Gps));
                    }
                    continue;
                }
                (_, 0x014A) => {
                    // SubIFDs: RAW files keep the full-size image's tags here.
                    let base = if n == 1 {
                        Some(entry + 8)
                    } else {
                        t.u32(entry + 8).map(|o| o as usize)
                    };
                    for k in 0..n.min(4) as usize {
                        if let Some(p) = base.and_then(|base| t.u32(base.checked_add(k * 4)?)) {
                            queue.push((p, Ifd::Image));
                        }
                    }
                    continue;
                }
                (_, 0x927C | 0x02BC) => continue, // maker note, embedded XMP: not rows
                _ => {}
            }
            let Some(value) = read_value(&t, entry, ty, n) else {
                continue;
            };
            record(md, kind, tag, &value, &mut gps, &mut resolution);
        }
        // IFD1 (the thumbnail) is not read: it repeats IFD0's tag names with other values.
    }
    if let Some((x, y)) = resolution.dpi() {
        md.dpi.get_or_insert((x, y));
    }
    if let Some(pos) = gps.position() {
        md.gps = Some(pos);
        md.push(
            Group::Location,
            "Position",
            format!("{:.6}, {:.6}", pos.0, pos.1),
            "Exif.GPSInfo".into(),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ifd {
    Image,
    Exif,
    Gps,
}

fn type_size(ty: u16) -> Option<usize> {
    Some(match ty {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    })
}

fn read_value(t: &Tiff, entry: usize, ty: u16, n: u32) -> Option<Value> {
    let size = type_size(ty)?;
    let n = n as usize;
    let total = n.checked_mul(size)?;
    // Values of 4 bytes or fewer sit in the entry; the others at an offset.
    let at = if total <= 4 {
        entry.checked_add(8)?
    } else {
        t.u32(entry.checked_add(8)?)? as usize
    };
    // Bound the work: nothing long is worth reading.
    let keep = n.min(if ty == 2 || ty == 7 { 4096 } else { 16 });
    let data = t.b.get(at..at.checked_add(keep.checked_mul(size)?)?)?;
    let u16s = || (0..keep).filter_map(|i| t.u16(at + i * 2));
    let u32s = || (0..keep).filter_map(|i| t.u32(at + i * 4));
    Some(match ty {
        2 => {
            let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
            Value::Text(String::from_utf8_lossy(&data[..end]).into_owned())
        }
        7 => Value::Bytes(data.to_vec()),
        1 => Value::Ints(data.iter().map(|&c| i64::from(c)).collect()),
        6 => Value::Ints(data.iter().map(|&c| i64::from(c as i8)).collect()),
        3 => Value::Ints(u16s().map(i64::from).collect()),
        8 => Value::Ints(u16s().map(|v| i64::from(v as i16)).collect()),
        4 => Value::Ints(u32s().map(i64::from).collect()),
        9 => Value::Ints(u32s().map(|v| i64::from(v as i32)).collect()),
        5 => Value::Rationals(
            (0..keep)
                .filter_map(|i| {
                    Some((
                        i64::from(t.u32(at + i * 8)?),
                        i64::from(t.u32(at + i * 8 + 4)?),
                    ))
                })
                .collect(),
        ),
        10 => Value::Rationals(
            (0..keep)
                .filter_map(|i| {
                    Some((
                        i64::from(t.u32(at + i * 8)? as i32),
                        i64::from(t.u32(at + i * 8 + 4)? as i32),
                    ))
                })
                .collect(),
        ),
        11 => Value::Floats(u32s().map(|v| f64::from(f32::from_bits(v))).collect()),
        12 => Value::Floats(
            (0..keep)
                .filter_map(|i| {
                    let lo = u64::from(t.u32(at + i * 8)?);
                    let hi = u64::from(t.u32(at + i * 8 + 4)?);
                    let bits = if t.le { hi << 32 | lo } else { lo << 32 | hi };
                    Some(f64::from_bits(bits))
                })
                .collect(),
        ),
        _ => return None,
    })
}

#[derive(Default)]
struct Resolution {
    x: Option<f64>,
    y: Option<f64>,
    unit: Option<i64>,
}

impl Resolution {
    fn dpi(&self) -> Option<(f64, f64)> {
        let scale = match self.unit.unwrap_or(2) {
            2 => 1.0,
            3 => 2.54,
            _ => return None,
        };
        let (x, y) = (self.x? * scale, self.y? * scale);
        (x > 0.0 && y > 0.0 && x.is_finite() && y.is_finite()).then_some((x, y))
    }
}

#[derive(Default)]
struct GpsParts {
    lat_ref: Option<String>,
    lat: Option<f64>,
    lon_ref: Option<String>,
    lon: Option<f64>,
}

impl GpsParts {
    fn position(&self) -> Option<(f64, f64)> {
        let (mut lat, mut lon) = (self.lat?, self.lon?);
        if self.lat_ref.as_deref() == Some("S") {
            lat = -lat;
        }
        if self.lon_ref.as_deref() == Some("W") {
            lon = -lon;
        }
        ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
    }
}

fn dms(value: &Value) -> Option<f64> {
    let Value::Rationals(v) = value else {
        return None;
    };
    let part = |i: usize| {
        v.get(i)
            .and_then(|&(n, d)| (d != 0).then(|| n as f64 / d as f64))
    };
    let degrees = part(0)? + part(1).unwrap_or(0.0) / 60.0 + part(2).unwrap_or(0.0) / 3600.0;
    degrees.is_finite().then_some(degrees)
}

/// Applies one tag: dimensions, resolution and GPS go to their holders, the rest become rows.
fn record(
    md: &mut Metadata,
    ifd: Ifd,
    tag: u16,
    value: &Value,
    gps: &mut GpsParts,
    res: &mut Resolution,
) {
    if ifd == Ifd::Gps {
        match tag {
            1 => gps.lat_ref = Some(value.text()),
            2 => gps.lat = dms(value),
            3 => gps.lon_ref = Some(value.text()),
            4 => gps.lon = dms(value),
            6 => {
                if let Some(m) = value.first_f64() {
                    md.push(
                        Group::Location,
                        "Altitude",
                        format!("{} m", trim_float(m)),
                        "Exif.GPSInfo.GPSAltitude".into(),
                    );
                }
            }
            0x1D => md.push(
                Group::Location,
                "GPS date",
                value.text(),
                "Exif.GPSInfo.GPSDateStamp".into(),
            ),
            _ => {}
        }
        return;
    }
    let prefix = if ifd == Ifd::Image {
        "Exif.Image"
    } else {
        "Exif.Photo"
    };
    let mut row = |group: Group, label: &str, name: &str, text: String| {
        md.push(group, label, text, format!("{prefix}.{name}"));
    };
    let int = value.first_int();
    match tag {
        0x0100 | 0xA002 => {
            if let Some(w) = int.and_then(|v| u32::try_from(v).ok()) {
                md.width.get_or_insert(w);
            }
        }
        0x0101 | 0xA003 => {
            if let Some(h) = int.and_then(|v| u32::try_from(v).ok()) {
                md.height.get_or_insert(h);
            }
        }
        0x011A => res.x = value.first_f64(),
        0x011B => res.y = value.first_f64(),
        0x0128 => res.unit = int,
        0x0102 => {
            if let Value::Ints(v) = value {
                let total: i64 = v.iter().sum();
                if let Ok(total) = u32::try_from(total)
                    && total > 0
                {
                    md.bit_depth.get_or_insert(total);
                }
            }
        }
        0xA001 => {
            let name = match int {
                Some(1) => "sRGB",
                Some(2) => "Adobe RGB",
                Some(0xFFFF) => "Uncalibrated",
                _ => return,
            };
            md.colour_space = Some(name.to_owned());
        }
        0x010F => row(Group::Camera, "Make", "Make", value.text()),
        0x0110 => row(Group::Camera, "Model", "Model", value.text()),
        0xA431 => row(
            Group::Camera,
            "Serial number",
            "BodySerialNumber",
            value.text(),
        ),
        0xA434 => row(Group::Lens, "Lens", "LensModel", value.text()),
        0xA433 => row(Group::Lens, "Lens make", "LensMake", value.text()),
        0x920A => {
            if let Some(f) = value.first_f64() {
                row(
                    Group::Lens,
                    "Focal length",
                    "FocalLength",
                    format!("{} mm", trim_float(f)),
                );
            }
        }
        0xA405 => row(
            Group::Lens,
            "Focal length (35 mm)",
            "FocalLengthIn35mmFilm",
            format!("{} mm", value.text()),
        ),
        0xA432 => row(
            Group::Lens,
            "Lens specification",
            "LensSpecification",
            value.text(),
        ),
        0x829A => {
            if let Some((n, d)) = value.first_rational() {
                row(
                    Group::Exposure,
                    "Exposure time",
                    "ExposureTime",
                    shutter(n, d),
                );
            }
        }
        0x829D => {
            if let Some(f) = value.first_f64() {
                row(
                    Group::Exposure,
                    "Aperture",
                    "FNumber",
                    format!("f/{}", trim_float(f)),
                );
            }
        }
        0x8822 => row(
            Group::Exposure,
            "Exposure program",
            "ExposureProgram",
            pick(
                int,
                &[
                    "Not defined",
                    "Manual",
                    "Normal",
                    "Aperture priority",
                    "Shutter priority",
                    "Creative",
                    "Action",
                    "Portrait",
                    "Landscape",
                ],
            ),
        ),
        0x8827 => row(Group::Exposure, "ISO", "ISOSpeedRatings", value.text()),
        0x9204 => {
            if let Some(f) = value.first_f64() {
                row(
                    Group::Exposure,
                    "Exposure bias",
                    "ExposureBiasValue",
                    format!("{f:+.1} EV"),
                );
            }
        }
        0x9207 => row(
            Group::Exposure,
            "Metering",
            "MeteringMode",
            pick(
                int,
                &[
                    "Unknown",
                    "Average",
                    "Center-weighted",
                    "Spot",
                    "Multi-spot",
                    "Pattern",
                    "Partial",
                ],
            ),
        ),
        0x9209 => {
            let text = match int {
                Some(v) if v & 1 == 1 => "Fired",
                Some(_) => "Did not fire",
                None => return,
            };
            row(Group::Exposure, "Flash", "Flash", text.to_owned());
        }
        0xA402 => row(
            Group::Exposure,
            "Exposure mode",
            "ExposureMode",
            pick(int, &["Auto", "Manual", "Auto bracket"]),
        ),
        0xA403 => row(
            Group::Exposure,
            "White balance",
            "WhiteBalance",
            pick(int, &["Auto", "Manual"]),
        ),
        0xA406 => row(
            Group::Exposure,
            "Scene",
            "SceneCaptureType",
            pick(int, &["Standard", "Landscape", "Portrait", "Night"]),
        ),
        0x0132 => row(
            Group::Date,
            "Modified",
            "DateTime",
            exif_date(&value.text()),
        ),
        0x9003 => row(
            Group::Date,
            "Taken",
            "DateTimeOriginal",
            exif_date(&value.text()),
        ),
        0x9004 => row(
            Group::Date,
            "Digitized",
            "DateTimeDigitized",
            exif_date(&value.text()),
        ),
        0x0131 => row(Group::Software, "Software", "Software", value.text()),
        0x0112 => row(
            Group::Other,
            "Orientation",
            "Orientation",
            pick(
                int.map(|v| v - 1),
                &[
                    "Normal",
                    "Mirrored",
                    "Rotated 180°",
                    "Flipped",
                    "Mirrored, rotated 270°",
                    "Rotated 90°",
                    "Mirrored, rotated 90°",
                    "Rotated 270°",
                ],
            ),
        ),
        0x010E => row(
            Group::Other,
            "Description",
            "ImageDescription",
            value.text(),
        ),
        0x013B => row(Group::Other, "Artist", "Artist", value.text()),
        0x8298 => row(Group::Other, "Copyright", "Copyright", value.text()),
        0x9286 => row(Group::Other, "Comment", "UserComment", value.text()),
        // Pointers, thumbnails, strip layout and compression numbers say nothing a person reads.
        0x0103 | 0x0106 | 0x0111 | 0x0115 | 0x0116 | 0x0117 | 0x011C | 0x0201 | 0x0202 | 0x0213
        | 0x8769 | 0x8825 | 0xA005 | 0x9000 | 0xA000 | 0x9101 | 0x927C | 0x0129 | 0x0152 => {}
        _ => {
            // Everything else shows under its number, for the file that has more than this table.
            if matches!(value, Value::Bytes(_)) {
                return;
            }
            let text = value.text();
            if !text.is_empty() {
                row(
                    Group::Other,
                    &format!("Tag 0x{tag:04X}"),
                    &format!("0x{tag:04X}"),
                    text,
                );
            }
        }
    }
}

fn pick(index: Option<i64>, names: &[&str]) -> String {
    index
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| names.get(i))
        .map_or_else(|| "Unknown".to_owned(), |s| (*s).to_owned())
}

fn shutter(n: i64, d: i64) -> String {
    if n <= 0 || d <= 0 {
        return "—".into();
    }
    if n >= d {
        return format!("{} s", trim_float(n as f64 / d as f64));
    }
    // 1/250 for 10/2500.
    format!("1/{} s", trim_float((d as f64 / n as f64).round()))
}

/// "2024:05:17 14:03:09" to "2024-05-17 14:03:09"; text that is not that shape is kept.
fn exif_date(text: &str) -> String {
    let b = text.as_bytes();
    if b.len() >= 19 && b[4] == b':' && b[7] == b':' {
        let mut out = text.to_owned();
        out.replace_range(4..5, "-");
        out.replace_range(7..8, "-");
        return out;
    }
    text.to_owned()
}

// ---------------------------------------------------------------------------------------------
// IPTC

fn iptc(b: &[u8], md: &mut Metadata) {
    let mut at = 0usize;
    for _ in 0..MAX_SEGMENTS {
        if b.get(at..at.saturating_add(4)) != Some(b"8BIM") {
            return;
        }
        let (Some(id), Some(&name_len)) = (be16(b, at + 4), b.get(at + 6)) else {
            return;
        };
        // The name is a Pascal string padded to an even total.
        let name_total = (usize::from(name_len) + 2) & !1;
        let Some(size) = be32(b, at + 6 + name_total) else {
            return;
        };
        let start = at + 6 + name_total + 4;
        let Some(end) = start.checked_add(size as usize) else {
            return;
        };
        if id == 0x0404 {
            iptc_records(b.get(start..end.min(b.len())).unwrap_or(&[]), md);
        }
        at = end.saturating_add(end & 1);
    }
}

fn iptc_records(b: &[u8], md: &mut Metadata) {
    let mut at = 0usize;
    let mut keywords: Vec<String> = Vec::new();
    for _ in 0..MAX_ROWS {
        let (Some(0x1C), Some(&record), Some(&set), Some(len)) =
            (b.get(at), b.get(at + 1), b.get(at + 2), be16(b, at + 3))
        else {
            break;
        };
        if len & 0x8000 != 0 {
            break; // extended length: not used by these fields
        }
        let start = at + 5;
        let Some(data) = b.get(start..start + usize::from(len)) else {
            break;
        };
        let text = String::from_utf8_lossy(data).into_owned();
        let tag = format!("IPTC {record}:{set}");
        if record == 2 {
            match set {
                5 => md.push(Group::Other, "Title", text, tag),
                25 => keywords.push(text),
                80 => md.push(Group::Other, "Photographer", text, tag),
                90 => md.push(Group::Location, "City", text, tag),
                92 => md.push(Group::Location, "Sublocation", text, tag),
                95 => md.push(Group::Location, "State", text, tag),
                101 => md.push(Group::Location, "Country", text, tag),
                116 => md.push(Group::Other, "Copyright", text, tag),
                120 => md.push(Group::Other, "Caption", text, tag),
                _ => {}
            }
        }
        at = start + usize::from(len);
    }
    if !keywords.is_empty() {
        keywords.truncate(24);
        md.push(
            Group::Other,
            "Keywords",
            keywords.join(", "),
            "IPTC 2:25".into(),
        );
    }
}

// ---------------------------------------------------------------------------------------------
// XMP

/// The named properties of an XMP packet, found by text search: attributes (`xmp:Rating="4"`) and
/// simple elements, the first `rdf:li` for the language alternatives. No XML parser runs.
fn xmp(packet: &[u8], md: &mut Metadata) {
    let packet = packet.get(..packet.len().min(MAX_BYTES)).unwrap_or(packet);
    let text = String::from_utf8_lossy(packet);
    const WANTED: [(&str, &str, Group); 9] = [
        ("dc:title", "Title", Group::Other),
        ("dc:creator", "Creator", Group::Other),
        ("dc:description", "Description", Group::Other),
        ("dc:rights", "Rights", Group::Other),
        ("xmp:Rating", "Rating", Group::Other),
        ("xmp:Label", "Label", Group::Other),
        ("xmp:CreatorTool", "Software", Group::Software),
        ("photoshop:City", "City", Group::Location),
        ("photoshop:Country", "Country", Group::Location),
    ];
    for (name, label, group) in WANTED {
        if let Some(value) = xmp_value(&text, name) {
            // A value an earlier container gave already stays.
            if !md
                .entries
                .iter()
                .any(|e| e.label == label && e.group == group)
            {
                md.push(group, label, unescape(&value), format!("XMP {name}"));
            }
        }
    }
}

fn xmp_value(text: &str, name: &str) -> Option<String> {
    // Attribute form: name="value".
    let attr = format!("{name}=\"");
    if let Some(i) = text.find(&attr) {
        let rest = &text[i + attr.len()..];
        return rest.find('"').map(|e| rest[..e].to_owned());
    }
    // Element form: <name ...>value</name>, or the first rdf:li inside it.
    let open = format!("<{name}");
    let i = text.find(&open)?;
    let after = &text[i + open.len()..];
    // Reject a longer name that merely starts the same.
    if !matches!(after.chars().next()?, '>' | ' ' | '/' | '\n' | '\r' | '\t') {
        return None;
    }
    let close = format!("</{name}>");
    let inner = &after[after.find('>')? + 1..];
    let inner = &inner[..inner.find(&close)?];
    let inner = match inner.find("<rdf:li") {
        Some(li) => {
            let li_body = &inner[li..];
            let start = li_body.find('>')? + 1;
            let end = li_body[start..].find("</rdf:li>")?;
            &li_body[start..start + end]
        }
        None => inner,
    };
    Some(inner.to_owned())
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let table = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&apos;", '\''),
        ];
        match table.iter().find(|(entity, _)| rest.starts_with(entity)) {
            Some((entity, c)) => {
                out.push(*c);
                rest = &rest[entity.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// "72 dpi", or "300 × 600 dpi" when the two differ.
pub fn dpi_text(dpi: (f64, f64)) -> String {
    let (x, y) = (dpi.0.round() as i64, dpi.1.round() as i64);
    if x == y {
        format!("{x} dpi")
    } else {
        format!("{x} × {y} dpi")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(tag: u16, ty: u16, n: u32, v: u32) -> Vec<u8> {
        let mut e = Vec::new();
        e.extend_from_slice(&tag.to_le_bytes());
        e.extend_from_slice(&ty.to_le_bytes());
        e.extend_from_slice(&n.to_le_bytes());
        e.extend_from_slice(&v.to_le_bytes());
        e
    }

    /// A little-endian TIFF with Make, an Exif IFD (FNumber, ISO) and a GPS IFD.
    /// Layout: header 0..8, IFD0 at 8 (50 bytes), "FUJI" at 0x32, Exif IFD at 0x38 (30 bytes),
    /// FNumber at 0x56, GPS IFD at 0x5E (54 bytes), its two coordinates after it.
    fn tiff_bytes() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"II*\0");
        b.extend_from_slice(&8u32.to_le_bytes());
        b.extend_from_slice(&3u16.to_le_bytes());
        b.extend(entry(0x010F, 2, 5, 0x32));
        b.extend(entry(0x8769, 4, 1, 0x38));
        b.extend(entry(0x8825, 4, 1, 0x5E));
        b.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(b.len(), 0x32);
        b.extend_from_slice(b"FUJI\0");
        b.resize(0x38, 0);
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend(entry(0x829D, 5, 1, 0x56));
        b.extend(entry(0x8827, 3, 1, 400));
        b.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(b.len(), 0x56);
        b.extend_from_slice(&28u32.to_le_bytes());
        b.extend_from_slice(&10u32.to_le_bytes());
        assert_eq!(b.len(), 0x5E);
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend(entry(1, 2, 2, u32::from(b'S')));
        b.extend(entry(2, 5, 3, 0x5E + 2 + 48 + 4));
        b.extend(entry(3, 2, 2, u32::from(b'E')));
        b.extend(entry(4, 5, 3, 0x5E + 2 + 48 + 4 + 24));
        b.extend_from_slice(&0u32.to_le_bytes());
        for (d, m) in [(33u32, 52u32), (151, 12)] {
            for v in [d, 1, m, 1, 0, 1] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn tiff_exif_and_gps_are_read() {
        let md = parse(&tiff_bytes()).expect("parsed");
        assert_eq!(md.value_of("Make"), Some("FUJI"));
        assert_eq!(md.value_of("Aperture"), Some("f/2.8"));
        assert_eq!(md.value_of("ISO"), Some("400"));
        let (lat, lon) = md.gps.expect("gps");
        assert!((lat + 33.866_666).abs() < 1e-4 && (lon - 151.2).abs() < 1e-4);
        assert!(md.maps_url().unwrap().contains("mlat=-33.866667"));
    }

    #[test]
    fn jpeg_carries_exif_and_size() {
        let tiff = tiff_bytes();
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1];
        j.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
        j.extend_from_slice(b"Exif\0\0");
        j.extend_from_slice(&tiff);
        // SOF0: 8 bits, 480 x 640, 3 components.
        j.extend_from_slice(&[
            0xFF, 0xC0, 0, 17, 8, 0x01, 0xE0, 0x02, 0x80, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1,
        ]);
        j.extend_from_slice(&[0xFF, 0xDA]);
        let md = parse(&j).expect("parsed");
        assert_eq!(
            (md.width, md.height, md.bit_depth),
            (Some(640), Some(480), Some(24))
        );
        assert_eq!(md.value_of("Make"), Some("FUJI"));
    }

    #[test]
    fn orientation_is_read_and_swaps_the_size() {
        let mut jpeg = vec![0xFF, 0xD8];
        // APP1 "Exif" big-endian TIFF, one entry: Orientation = 6.
        let mut tiff = b"MM *    ".to_vec();
        tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        let mut seg = b"Exif  ".to_vec();
        seg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xFF, 0xE1]);
        jpeg.extend_from_slice(&((seg.len() + 2) as u16).to_be_bytes());
        jpeg.extend_from_slice(&seg);
        // SOF0: 8 bit, height 20, width 30, one component.
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8, 0, 20, 0, 30, 1, 1, 0x11, 0]);
        assert_eq!(orientation(&jpeg), 6);
        let md = parse(&jpeg).expect("details");
        assert_eq!((md.width, md.height), (Some(20), Some(30)));
        assert_eq!(orientation(&jpeg[..3]), 1);
        assert_eq!(orientation(b"not a picture"), 1);
    }

    #[test]
    fn hostile_bytes_never_panic() {
        // Truncations of a valid file at every length.
        let tiff = tiff_bytes();
        for n in 0..tiff.len() {
            let _ = parse(&tiff[..n]);
        }
        // A pointer loop and a huge count.
        let looped = b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x08\0\0\0\0";
        let _ = parse(looped);
        let huge = b"II*\0\x08\0\0\0\x01\0\x0F\x01\x02\0\xFF\xFF\xFF\xFF\xF0\xFF\xFF\xFF\0\0\0\0";
        let _ = parse(huge);
        // Segment lengths past the end, in every container.
        let _ = parse(&[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF, b'E', b'x']);
        let _ = parse(b"\x89PNG\r\n\x1a\n\xFF\xFF\xFF\xFFeXIf");
        let _ = parse(b"RIFF\0\0\0\0WEBPEXIF\xFF\xFF\xFF\xFF");
        // Pseudo-random garbage behind each magic.
        let mut seed = 0x1234_5678u32;
        for magic in [&b"\xFF\xD8"[..], b"II*\0", b"MM\0*", b"\x89PNG\r\n\x1a\n"] {
            for _ in 0..200 {
                let mut v = magic.to_vec();
                for _ in 0..96 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    v.push((seed >> 24) as u8);
                }
                let _ = parse(&v);
            }
        }
    }

    #[test]
    fn xmp_and_iptc_fields() {
        let packet = br#"<x:xmpmeta><rdf:Description xmp:Rating="4" xmp:CreatorTool="Lightroom &amp; Co"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Harbour</rdf:li></rdf:Alt></dc:title></rdf:Description></x:xmpmeta>"#;
        let mut md = Metadata::default();
        xmp(packet, &mut md);
        assert_eq!(md.value_of("Rating"), Some("4"));
        assert_eq!(md.value_of("Software"), Some("Lightroom & Co"));
        assert_eq!(md.value_of("Title"), Some("Harbour"));

        let mut block = Vec::new();
        block.extend_from_slice(&[0x1C, 2, 90, 0, 6]);
        block.extend_from_slice(b"Sydney");
        let mut app13 = b"8BIM\x04\x04\0\0".to_vec();
        app13.extend_from_slice(&(block.len() as u32).to_be_bytes());
        app13.extend_from_slice(&block);
        let mut md = Metadata::default();
        iptc(&app13, &mut md);
        assert_eq!(md.value_of("City"), Some("Sydney"));
    }

    /// A JPEG whose EXIF block carries a (fake) thumbnail in IFD1.
    fn jpeg_with_thumbnail(thumb: &[u8]) -> Vec<u8> {
        let mut tiff = b"II* ".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&0u16.to_le_bytes()); // IFD0: no entries
        tiff.extend_from_slice(&14u32.to_le_bytes()); // IFD1 follows
        tiff.extend_from_slice(&2u16.to_le_bytes());
        let data_at = 14 + 2 + 2 * 12 + 4;
        for (tag, value) in [(0x0201u16, data_at as u32), (0x0202, thumb.len() as u32)] {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&4u16.to_le_bytes());
            tiff.extend_from_slice(&1u32.to_le_bytes());
            tiff.extend_from_slice(&value.to_le_bytes());
        }
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(thumb);
        let mut seg = b"Exif  ".to_vec();
        seg.extend_from_slice(&tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&(seg.len() as u16 + 2).to_be_bytes());
        out.extend_from_slice(&seg);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    #[test]
    fn the_embedded_thumbnail_is_found_and_hostile_files_give_nothing() {
        let thumb = [0xFF, 0xD8, 1, 2, 3, 4, 0xFF, 0xD9];
        let file = jpeg_with_thumbnail(&thumb);
        assert_eq!(embedded_thumbnail(&file), Some(&thumb[..]));
        // Every truncation is handled, none panics.
        for cut in 0..file.len() {
            let _ = embedded_thumbnail(&file[..cut]);
        }
        // A length that runs past the file, and an offset into nowhere.
        let mut long = file.clone();
        let at = long.windows(2).position(|w| w == [0x02, 0x02]).unwrap_or(0);
        if at > 0 {
            long[at + 8..at + 12].copy_from_slice(&u32::MAX.to_le_bytes());
            assert_eq!(embedded_thumbnail(&long), None);
        }
        assert_eq!(embedded_thumbnail(b"not a picture"), None);
        assert_eq!(embedded_thumbnail(&[]), None);
        assert_eq!(
            embedded_thumbnail(&[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF]),
            None
        );
    }

    #[test]
    fn small_formats() {
        assert_eq!(shutter(1, 250), "1/250 s");
        assert_eq!(shutter(10, 2500), "1/250 s");
        assert_eq!(shutter(2, 1), "2 s");
        assert_eq!(exif_date("2024:05:17 14:03:09"), "2024-05-17 14:03:09");
        assert_eq!(dpi_text((72.0, 72.0)), "72 dpi");
        assert!(parse(b"not a picture").is_none());
    }
}
