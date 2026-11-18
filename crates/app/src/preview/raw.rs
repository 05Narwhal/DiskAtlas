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

//! The picture inside a camera RAW file: the largest embedded JPEG, found
//! by walking the TIFF directories (CR2, NEF, ARW, DNG, ORF, RW2, PEF,
//! SRW), the Fuji header (RAF) or the boxes (CR3). Nothing is demosaiced.
//!
//! The bytes are hostile: every read is a `get`, every sum is checked, and
//! every walk is bounded (`MAX_IFDS`, `MAX_ENTRIES`, `MAX_BOXES`).

use std::ops::Range;

/// Most directories walked (IFD0, its SubIFDs, the next-directory chain).
const MAX_IFDS: usize = 32;
/// Most entries read from one directory.
const MAX_ENTRIES: usize = 4096;
/// Most top-level boxes read in a CR3.
const MAX_BOXES: usize = 64;
/// The JPEG candidates handed back, biggest first.
const MAX_CANDIDATES: usize = 6;

/// The extensions that are camera RAW, lower case.
pub const EXTENSIONS: [&str; 10] = [
    "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "pef", "srw",
];

/// What the walk found: the embedded JPEGs, biggest first, and the
/// orientation of the main image (EXIF 1 to 8, 0 when unknown).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub jpegs: Vec<Range<usize>>,
    pub orientation: u16,
}

/// Looks for embedded JPEGs in `bytes`. Empty when there is none.
pub fn find(bytes: &[u8]) -> Found {
    let mut found = if bytes.starts_with(b"FUJIFILMCCD-RAW") {
        fuji(bytes)
    } else if bytes.get(4..12) == Some(b"ftypcrx ".as_slice()) {
        cr3(bytes)
    } else {
        tiff(bytes)
    };
    found
        .jpegs
        .sort_by_key(|range| std::cmp::Reverse(range.len()));
    found.jpegs.dedup();
    found.jpegs.truncate(MAX_CANDIDATES);
    found
}

/// The range if it lies inside `bytes` and starts a JPEG.
fn jpeg_at(bytes: &[u8], offset: usize, len: usize) -> Option<Range<usize>> {
    let end = offset.checked_add(len)?;
    (len >= 4
        && bytes.get(offset..offset.checked_add(3)?)? == [0xFF, 0xD8, 0xFF]
        && end <= bytes.len())
    .then_some(offset..end)
}

fn be32(bytes: &[u8], at: usize) -> Option<usize> {
    let raw: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(raw)).ok()
}

fn fuji(bytes: &[u8]) -> Found {
    let jpegs = be32(bytes, 84)
        .zip(be32(bytes, 88))
        .and_then(|(offset, len)| jpeg_at(bytes, offset, len))
        .into_iter()
        .collect();
    Found {
        jpegs,
        orientation: 0,
    }
}

/// CR3 is ISO base media: the preview is a `PRVW` box inside `moov`. Its inner layout is not
/// relied on: the JPEG is the first SOI within the box's first 64 bytes, to the box's end.
fn cr3(bytes: &[u8]) -> Found {
    let mut jpegs = Vec::new();
    let mut at = 0usize;
    for _ in 0..MAX_BOXES {
        let Some(size) = be32(bytes, at) else { break };
        let kind = bytes.get(at + 4..at + 8);
        let size = if size == 0 { bytes.len() - at } else { size };
        if size < 8 {
            break;
        }
        let end = at.saturating_add(size).min(bytes.len());
        if kind == Some(b"moov".as_slice()) {
            let base = at + 8;
            let body = &bytes[base..end];
            let mut from = 0usize;
            while let Some(hit) = body
                .get(from..)
                .and_then(|rest| rest.windows(4).position(|w| w == b"PRVW"))
            {
                let tag = from + hit;
                from = tag + 4;
                let Some(start) = tag.checked_sub(4) else {
                    continue;
                };
                let Some(size) = be32(body, start) else {
                    continue;
                };
                let box_end = start.saturating_add(size).min(body.len());
                let window = body.get(tag + 4..box_end.min(tag + 64)).unwrap_or(&[]);
                if let Some(soi) = window.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) {
                    let first = base + tag + 4 + soi;
                    jpegs.extend(jpeg_at(bytes, first, base + box_end - first));
                }
            }
        }
        at = end;
        if at >= bytes.len() {
            break;
        }
    }
    Found {
        jpegs,
        orientation: 0,
    }
}

/// A TIFF-style reader over `bytes` in one byte order.
struct Tiff<'a> {
    bytes: &'a [u8],
    big: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let raw: [u8; 2] = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.big {
            u16::from_be_bytes(raw)
        } else {
            u16::from_le_bytes(raw)
        })
    }

    fn u32(&self, at: usize) -> Option<usize> {
        let raw: [u8; 4] = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        usize::try_from(if self.big {
            u32::from_be_bytes(raw)
        } else {
            u32::from_le_bytes(raw)
        })
        .ok()
    }

    /// The value of the entry at `entry` when it is one SHORT or LONG.
    fn single(&self, entry: usize) -> Option<usize> {
        match self.u16(entry + 2)? {
            3 => self.u16(entry + 8).map(usize::from),
            4 => self.u32(entry + 8),
            _ => None,
        }
    }
}

fn tiff(bytes: &[u8]) -> Found {
    let big = match bytes.get(0..2) {
        Some(b"II") => false,
        Some(b"MM") => true,
        _ => return Found::default(),
    };
    let reader = Tiff { bytes, big };
    let mut found = Found::default();
    let mut queue = vec![reader.u32(4).unwrap_or(0)];
    let mut seen: Vec<usize> = Vec::new();
    while let Some(ifd) = queue.pop() {
        if seen.len() >= MAX_IFDS || ifd < 8 || seen.contains(&ifd) {
            continue;
        }
        seen.push(ifd);
        let first = seen.len() == 1;
        let Some(count) = reader.u16(ifd).map(usize::from) else {
            continue;
        };
        let count = count.min(MAX_ENTRIES);
        let (mut jif, mut jlen, mut strip, mut strip_len) = (None, None, None, None);
        let mut compression = 0;
        for index in 0..count {
            let entry = ifd + 2 + index * 12;
            let Some(tag) = reader.u16(entry) else { break };
            match tag {
                0x0103 => compression = reader.single(entry).unwrap_or(0),
                0x0111 => strip = reader.single(entry),
                0x0117 => strip_len = reader.single(entry),
                0x0112 if first => {
                    found.orientation = reader.single(entry).unwrap_or(0).min(8) as u16;
                }
                0x0201 => jif = reader.single(entry),
                0x0202 => jlen = reader.single(entry),
                // SubIFDs: one inline offset, or an array of them.
                0x014A => {
                    let n = reader.u32(entry + 4).unwrap_or(0).min(MAX_IFDS);
                    if n == 1 {
                        queue.extend(reader.u32(entry + 8));
                    } else if let Some(list) = reader.u32(entry + 8) {
                        queue.extend((0..n).filter_map(|i| reader.u32(list.checked_add(i * 4)?)));
                    }
                }
                // RW2's JpgFromRaw: UNDEFINED, count = length, value = offset.
                0x002E => {
                    if let (Some(len), Some(offset)) =
                        (reader.u32(entry + 4), reader.u32(entry + 8))
                    {
                        found.jpegs.extend(jpeg_at(bytes, offset, len));
                    }
                }
                _ => {}
            }
        }
        if let (Some(offset), Some(len)) = (jif, jlen) {
            found.jpegs.extend(jpeg_at(bytes, offset, len));
        }
        if matches!(compression, 6 | 7)
            && let (Some(offset), Some(len)) = (strip, strip_len)
        {
            found.jpegs.extend(jpeg_at(bytes, offset, len));
        }
        // The next directory in the chain.
        queue.extend(reader.u32(ifd + 2 + count * 12));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const JPEG: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xD9];

    fn entry(b: &mut [u8], at: usize, tag: u16, ty: u16, count: u32, value: u32) {
        b[at..at + 2].copy_from_slice(&tag.to_le_bytes());
        b[at + 2..at + 4].copy_from_slice(&ty.to_le_bytes());
        b[at + 4..at + 8].copy_from_slice(&count.to_le_bytes());
        b[at + 8..at + 12].copy_from_slice(&value.to_le_bytes());
    }

    /// A little-endian TIFF: IFD0 at 8 with a 6-byte thumbnail (tags 201, 202) and a SubIFD at
    /// 100 holding a 20-byte JPEG as a strip.
    fn sample() -> Vec<u8> {
        let mut b = vec![0u8; 300];
        b[0..4].copy_from_slice(b"II*\0");
        b[4..8].copy_from_slice(&8u32.to_le_bytes());
        b[8..10].copy_from_slice(&4u16.to_le_bytes());
        entry(&mut b, 10, 0x0112, 3, 1, 6);
        entry(&mut b, 22, 0x0201, 4, 1, 200);
        entry(&mut b, 34, 0x0202, 4, 1, 6);
        entry(&mut b, 46, 0x014A, 4, 1, 100);
        b[100..102].copy_from_slice(&3u16.to_le_bytes());
        entry(&mut b, 102, 0x0103, 3, 1, 7);
        entry(&mut b, 114, 0x0111, 4, 1, 220);
        entry(&mut b, 126, 0x0117, 4, 1, 20);
        b[200..206].copy_from_slice(&JPEG);
        b[220..226].copy_from_slice(&JPEG);
        b
    }

    #[test]
    fn finds_both_and_the_bigger_first() {
        let found = find(&sample());
        assert_eq!(found.jpegs, vec![220..240, 200..206]);
        assert_eq!(found.orientation, 6);
    }

    #[test]
    fn directory_loops_and_wild_offsets_end() {
        let mut b = sample();
        // IFD0's next pointer points at itself.
        b[58..62].copy_from_slice(&8u32.to_le_bytes());
        let _ = find(&b);
        // A JPEG offset far past the end.
        b[30..34].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(find(&b).jpegs.iter().all(|r| r.end <= b.len()));
    }

    #[test]
    fn fuji_header_points_at_its_jpeg() {
        let mut b = vec![0u8; 120];
        b[..15].copy_from_slice(b"FUJIFILMCCD-RAW");
        b[84..88].copy_from_slice(&100u32.to_be_bytes());
        b[88..92].copy_from_slice(&6u32.to_be_bytes());
        b[100..106].copy_from_slice(&JPEG);
        assert_eq!(find(&b).jpegs, vec![100..106]);
        b[88..92].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(find(&b).jpegs.is_empty());
    }

    #[test]
    fn cr3_preview_box_is_found() {
        let mut b = Vec::new();
        b.extend_from_slice(&16u32.to_be_bytes());
        b.extend_from_slice(b"ftypcrx \0\0\0\0");
        let mut prvw = Vec::new();
        prvw.extend_from_slice(&(8u32 + 12 + 6).to_be_bytes());
        prvw.extend_from_slice(b"PRVW");
        prvw.extend_from_slice(&[0u8; 12]);
        prvw.extend_from_slice(&JPEG);
        b.extend_from_slice(&((8 + prvw.len()) as u32).to_be_bytes());
        b.extend_from_slice(b"moov");
        b.extend_from_slice(&prvw);
        let found = find(&b);
        assert_eq!(found.jpegs.len(), 1);
        assert_eq!(&b[found.jpegs[0].clone()], &JPEG);
    }

    #[test]
    fn junk_never_panics() {
        let mut state = 0x9E37_79B9u32;
        for len in [0usize, 1, 7, 8, 64, 500, 4096] {
            let mut b: Vec<u8> = (0..len)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect();
            let _ = find(&b);
            for head in [
                &b"II*\0"[..],
                b"MM\0*",
                b"FUJIFILMCCD-RAW",
                b"\0\0\0\x10ftypcrx ",
            ] {
                let n = head.len().min(b.len());
                b[..n].copy_from_slice(&head[..n]);
                let _ = find(&b);
            }
        }
    }
}
