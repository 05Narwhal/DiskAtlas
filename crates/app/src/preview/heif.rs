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

//! HEIC, HEIF and AVIF containers (ISO base media, X9 item 6): the file's brand, the size of its
//! main image and where its Exif block lies. The pixels are decoded by the ffmpeg sidecar
//! (`media::ffmpeg::Ffmpeg::still`); this reads only the boxes, so Properties can show the size
//! and the Exif fields without a decoder.
//!
//! Every size and offset comes from the file: each read is bounds-checked, each loop is capped.

use std::ops::Range;

/// Brands that mark a still-image file of this family.
const BRANDS: [&[u8; 4]; 12] = [
    b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs", b"mif1", b"msf1",
    b"avif", b"avis",
];
/// Boxes looked at in one list (the file's top level, `meta`, `ipco`, ...).
const MAX_BOXES: usize = 4096;
/// Items looked at in `iinf`, `iloc` and `ipma`.
const MAX_ITEMS: usize = 65_536;

/// True when `head` opens with an `ftyp` box naming a HEIF-family brand.
pub fn is_heif(head: &[u8]) -> bool {
    if head.get(4..8) != Some(b"ftyp".as_slice()) {
        return false;
    }
    let size = be32(head, 0).map_or(0, |n| n as usize).clamp(16, 64);
    let end = size.min(head.len());
    let is_brand = |at: usize| {
        head.get(at..at + 4)
            .is_some_and(|brand| BRANDS.iter().any(|b| b.as_slice() == brand))
    };
    // The major brand, then the compatible ones (the minor version at 12..16 is skipped).
    is_brand(8) || (16..end.saturating_sub(3)).step_by(4).any(is_brand)
}

/// What the boxes say about the main image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// The size as shown: the stored size, swapped when `irot` turns it a quarter.
    pub width: u32,
    pub height: u32,
    /// Where the Exif block (its TIFF header onward) lies in the bytes read, when it does.
    pub exif: Option<Range<usize>>,
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// A big-endian number of `size` bytes (0, 4 or 8 in an `iloc`; 0 reads as 0).
fn be_n(bytes: &[u8], at: usize, size: usize) -> Option<u64> {
    match size {
        0 => Some(0),
        4 => be32(bytes, at).map(u64::from),
        8 => Some(u64::from_be_bytes(
            bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
        )),
        _ => None,
    }
}

/// One box: its type, its body and the offset of its body in the bytes it was found in.
struct BoxRef<'a> {
    kind: [u8; 4],
    body: &'a [u8],
    body_at: usize,
}

/// The boxes laid end to end in `bytes` (which start at `base` in the file). A box that runs past
/// the end is cut there, since only the start of a file is read; one that is too small to hold
/// its own header ends the list.
fn boxes(bytes: &[u8], base: usize) -> Vec<BoxRef<'_>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while out.len() < MAX_BOXES && at + 8 <= bytes.len() {
        let Some(size32) = be32(bytes, at) else { break };
        let Some(kind) = bytes
            .get(at + 4..at + 8)
            .and_then(|k| <[u8; 4]>::try_from(k).ok())
        else {
            break;
        };
        let (header, size) = match size32 {
            0 => (8, bytes.len() - at),
            1 => match be_n(bytes, at + 8, 8).and_then(|n| usize::try_from(n).ok()) {
                Some(n) => (16, n),
                None => break,
            },
            n => (8, n as usize),
        };
        if size < header {
            break;
        }
        let end = at.saturating_add(size).min(bytes.len());
        out.push(BoxRef {
            kind,
            body: bytes.get(at + header..end).unwrap_or_default(),
            body_at: base + at + header,
        });
        if end == bytes.len() {
            break;
        }
        at = end;
    }
    out
}

fn find<'a, 'b>(list: &'b [BoxRef<'a>], kind: &[u8; 4]) -> Option<&'b BoxRef<'a>> {
    list.iter().find(|b| &b.kind == kind)
}

/// Reads the boxes of `bytes` (the start of the file). `None` when it is no HEIF file or has no
/// main image size.
pub fn info(bytes: &[u8]) -> Option<Info> {
    if !is_heif(bytes) {
        return None;
    }
    let top = boxes(bytes, 0);
    let meta = find(&top, b"meta")?;
    // `meta` is a full box: four bytes of version and flags, then its children.
    let inner = meta.body.get(4..)?;
    let kids = boxes(inner, meta.body_at + 4);
    let primary = find(&kids, b"pitm").and_then(|b| match *b.body.first()? {
        0 => be16(b.body, 4).map(u32::from),
        _ => be32(b.body, 4),
    });
    let (width, height, turn) = main_size(&kids, primary)?;
    let (width, height) = if turn {
        (height, width)
    } else {
        (width, height)
    };
    let exif = find(&kids, b"iinf")
        .zip(find(&kids, b"iloc"))
        .and_then(|(iinf, iloc)| {
            let id = exif_item(iinf)?;
            let at = item_extent(iloc, id)?;
            // The Exif item starts with the offset of its TIFF header, counted from after itself.
            let skip = usize::try_from(be32(bytes, at.start)?).ok()?;
            let start = at.start.checked_add(4)?.checked_add(skip)?;
            (start < at.end && at.end <= bytes.len()).then_some(start..at.end)
        });
    Some(Info {
        width,
        height,
        exif,
    })
}

/// The stored size of the main image from its `ispe` and whether its `irot` turns it a quarter.
fn main_size(kids: &[BoxRef<'_>], primary: Option<u32>) -> Option<(u32, u32, bool)> {
    let iprp = find(kids, b"iprp")?;
    let parts = boxes(iprp.body, iprp.body_at);
    let props = boxes(find(&parts, b"ipco")?.body, 0);
    let mut chosen: Vec<usize> = Vec::new();
    if let (Some(primary), Some(ipma)) = (primary, find(&parts, b"ipma")) {
        chosen = associations(ipma.body, primary).unwrap_or_default();
    }
    // The properties of the main image when the association table gives them, else any.
    let pick = |kind: &[u8; 4]| {
        if chosen.is_empty() {
            props.iter().find(|p| &p.kind == kind)
        } else {
            chosen
                .iter()
                .filter_map(|&n| n.checked_sub(1).and_then(|i| props.get(i)))
                .find(|p| &p.kind == kind)
        }
    };
    let ispe = pick(b"ispe")?;
    let width = be32(ispe.body, 4)?;
    let height = be32(ispe.body, 8)?;
    if width == 0 || height == 0 {
        return None;
    }
    let turn = pick(b"irot").is_some_and(|rot| rot.body.first().is_some_and(|a| a & 1 == 1));
    Some((width, height, turn))
}

/// The property indexes (1-based into `ipco`) `ipma` gives item `item`.
fn associations(ipma: &[u8], item: u32) -> Option<Vec<usize>> {
    let version = *ipma.first()?;
    let flags = ipma.get(3).copied()?;
    let count = be32(ipma, 4)? as usize;
    let mut at = 8usize;
    for _ in 0..count.min(MAX_ITEMS) {
        let id = if version == 0 {
            let id = u32::from(be16(ipma, at)?);
            at += 2;
            id
        } else {
            let id = be32(ipma, at)?;
            at += 4;
            id
        };
        let n = usize::from(*ipma.get(at)?);
        at += 1;
        let mut list = Vec::with_capacity(n);
        for _ in 0..n {
            if flags & 1 == 1 {
                list.push(usize::from(be16(ipma, at)? & 0x7FFF));
                at += 2;
            } else {
                list.push(usize::from(*ipma.get(at)? & 0x7F));
                at += 1;
            }
        }
        if id == item {
            return Some(list);
        }
    }
    None
}

/// The id of the item whose type is `Exif`.
fn exif_item(iinf: &BoxRef<'_>) -> Option<u32> {
    let version = *iinf.body.first()?;
    let (count, first) = if version == 0 {
        (usize::from(be16(iinf.body, 4)?), 6)
    } else {
        (be32(iinf.body, 4)? as usize, 8)
    };
    let entries = boxes(iinf.body.get(first..)?, 0);
    entries
        .iter()
        .filter(|b| &b.kind == b"infe")
        .take(count.min(MAX_ITEMS))
        .find_map(|infe| {
            let body = infe.body;
            match *body.first()? {
                2 if body.get(8..12)? == b"Exif" => be16(body, 4).map(u32::from),
                3 if body.get(10..14)? == b"Exif" => be32(body, 4),
                _ => None,
            }
        })
}

/// The first extent of item `item` in `iloc`, as a range of the file.
fn item_extent(iloc: &BoxRef<'_>, item: u32) -> Option<Range<usize>> {
    let body = iloc.body;
    let version = *body.first()?;
    let sizes = *body.get(4)?;
    let more = *body.get(5)?;
    let (offset_size, length_size) = (usize::from(sizes >> 4), usize::from(sizes & 15));
    let base_size = usize::from(more >> 4);
    let index_size = if version == 1 || version == 2 {
        usize::from(more & 15)
    } else {
        0
    };
    let (count, mut at) = if version < 2 {
        (usize::from(be16(body, 6)?), 8)
    } else {
        (be32(body, 6)? as usize, 10)
    };
    for _ in 0..count.min(MAX_ITEMS) {
        let id = if version < 2 {
            let id = u32::from(be16(body, at)?);
            at += 2;
            id
        } else {
            let id = be32(body, at)?;
            at += 4;
            id
        };
        let method = if version == 1 || version == 2 {
            let m = be16(body, at)? & 15;
            at += 2;
            m
        } else {
            0
        };
        at += 2; // data reference index
        let base = be_n(body, at, base_size)?;
        at += base_size;
        let extents = usize::from(be16(body, at)?);
        at += 2;
        let mut first = None;
        for i in 0..extents.min(MAX_ITEMS) {
            if index_size > 0 {
                at += index_size;
            }
            let offset = be_n(body, at, offset_size)?;
            at += offset_size;
            let length = be_n(body, at, length_size)?;
            at += length_size;
            if i == 0 {
                first = Some((offset, length));
            }
        }
        if id == item {
            // Only data in the file itself (method 0) is read.
            if method != 0 {
                return None;
            }
            let (offset, length) = first?;
            let start = usize::try_from(base.checked_add(offset)?).ok()?;
            let end = start.checked_add(usize::try_from(length).ok()?)?;
            return Some(start..end);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// A minimal file: 4032x3024 stored, turned a quarter, with an Exif item at the end.
    fn sample() -> Vec<u8> {
        let ftyp = bx(b"ftyp", b"heic\0\0\0\0mif1heic");
        let pitm = bx(b"pitm", &[0, 0, 0, 0, 0, 1]);
        let infe = |id: u16, kind: &[u8; 4]| {
            let mut b = vec![2, 0, 0, 0];
            b.extend_from_slice(&id.to_be_bytes());
            b.extend_from_slice(&[0, 0]);
            b.extend_from_slice(kind);
            b.push(0);
            bx(b"infe", &b)
        };
        let mut iinf_body = vec![0, 0, 0, 0, 0, 2];
        iinf_body.extend(infe(1, b"hvc1"));
        iinf_body.extend(infe(2, b"Exif"));
        let iinf = bx(b"iinf", &iinf_body);
        let ispe = bx(
            b"ispe",
            &[
                &[0u8; 4][..],
                &4032u32.to_be_bytes(),
                &3024u32.to_be_bytes(),
            ]
            .concat(),
        );
        let irot = bx(b"irot", &[1]);
        let ipco = bx(b"ipco", &[ispe, irot].concat());
        let ipma = bx(b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 1, 2]);
        let iprp = bx(b"iprp", &[ipco, ipma].concat());
        // iloc v0: offset 4, length 4, base 0; one item (id 2) with one extent.
        let exif_at = 0x1000u32;
        let mut iloc_body = vec![0, 0, 0, 0, 0x44, 0, 0, 1, 0, 2, 0, 0, 0, 1];
        iloc_body.extend_from_slice(&exif_at.to_be_bytes());
        iloc_body.extend_from_slice(&12u32.to_be_bytes());
        let iloc = bx(b"iloc", &iloc_body);
        let meta_body = [vec![0u8; 4], pitm, iinf, iprp, iloc].concat();
        let mut file = [ftyp, bx(b"meta", &meta_body)].concat();
        file.resize(exif_at as usize, 0);
        // The Exif item: header offset 2 (two filler bytes), then the TIFF header.
        file.extend_from_slice(&[0, 0, 0, 2, 9, 9, b'M', b'M']);
        file.extend_from_slice(&[0, 0, 0, 0]);
        file
    }

    #[test]
    fn the_brand_marks_a_heif_file() {
        assert!(is_heif(&sample()));
        assert!(is_heif(b"\0\0\0\x18ftypavif\0\0\0\0mif1avif"));
        assert!(!is_heif(b"\0\0\0\x14ftypM4A \0\0\0\0M4A mp42"));
        assert!(!is_heif(b"\xFF\xD8\xFF\xE0"));
        assert!(!is_heif(b""));
    }

    #[test]
    fn the_size_the_turn_and_the_exif_block_are_read() {
        let file = sample();
        let info = info(&file).expect("a HEIC file");
        // 4032 x 3024 stored, `irot` a quarter: shown as 3024 x 4032.
        assert_eq!((info.width, info.height), (3024, 4032));
        let exif = info.exif.expect("an exif block");
        assert_eq!(&file[exif], b"MM\0\0\0\0");
    }

    #[test]
    fn damaged_boxes_give_nothing_and_never_panic() {
        let file = sample();
        for cut in 0..file.len().min(400) {
            let _ = info(&file[..cut]);
        }
        let mut hostile = file.clone();
        // Sizes that point far past the end, and a box of size 1 with a huge largesize.
        for at in (0..400).step_by(4) {
            let mut bad = hostile.clone();
            bad[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
            let _ = info(&bad);
            bad[at..at + 4].copy_from_slice(&1u32.to_be_bytes());
            let _ = info(&bad);
        }
        hostile.truncate(30);
        assert!(info(&hostile).is_none());
    }
}
