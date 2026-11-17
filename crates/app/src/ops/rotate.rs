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

//! Rotating a picture a quarter turn (`x1-explorer-parity.md` 3.3).
//!
//! A JPEG is never re-compressed: its EXIF orientation tag is rewritten (a minimal EXIF segment
//! is inserted when there is none). Other formats are decoded, turned and encoded again in the
//! same format. The picture is hostile input: every segment length is checked and the walk over
//! the segments is bounded.

use std::io;
use std::path::Path;

/// The largest picture rotated (a re-encode holds it decoded).
const MAX_FILE: u64 = 256 * 1024 * 1024;

/// The EXIF orientation after one more quarter turn clockwise (`quarters` > 0) or counter-
/// clockwise (`quarters` < 0). Orientations are the EXIF 1 to 8; anything else counts as 1.
pub fn turned(orientation: u16, quarters: i8) -> u16 {
    // Rotations 1, 6, 3, 8 clockwise; the mirrored family 2, 7, 4, 5 clockwise.
    const PLAIN: [u16; 4] = [1, 6, 3, 8];
    const MIRRORED: [u16; 4] = [2, 7, 4, 5];
    let step = i32::from(quarters.rem_euclid(4));
    for ring in [PLAIN, MIRRORED] {
        if let Some(at) = ring.iter().position(|&o| o == orientation) {
            return ring[(at + step as usize) % 4];
        }
    }
    PLAIN[step as usize % 4]
}

/// Why a JPEG could not be rotated losslessly.
#[derive(Debug, PartialEq, Eq)]
pub enum JpegError {
    NotJpeg,
    Truncated,
    /// An EXIF segment exists but holds no orientation tag, or is malformed: rewriting it would
    /// need a bigger change than this edit makes.
    NoRoom,
}

impl JpegError {
    fn message(&self) -> &'static str {
        match self {
            Self::NotJpeg => "This is not a JPEG picture.",
            Self::Truncated => "The picture is damaged.",
            Self::NoRoom => {
                "This picture's EXIF data has no orientation tag to change, and Disk Atlas \
                 will not re-compress a JPEG."
            }
        }
    }
}

fn u16_at(bytes: &[u8], at: usize, big: bool) -> Option<u16> {
    let two: [u8; 2] = bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(if big {
        u16::from_be_bytes(two)
    } else {
        u16::from_le_bytes(two)
    })
}

fn u32_at(bytes: &[u8], at: usize, big: bool) -> Option<u32> {
    let four: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(if big {
        u32::from_be_bytes(four)
    } else {
        u32::from_le_bytes(four)
    })
}

/// The segment list's walk is bounded by the file, and by this many segments.
const MAX_SEGMENTS: usize = 4096;

/// Where the orientation value sits in a TIFF block: `(offset of the 2-byte value, big endian)`.
fn orientation_slot(tiff: &[u8]) -> Result<(usize, bool), JpegError> {
    let big = match tiff.get(..2) {
        Some(b"MM") => true,
        Some(b"II") => false,
        _ => return Err(JpegError::NoRoom),
    };
    let ifd = u32_at(tiff, 4, big).ok_or(JpegError::NoRoom)? as usize;
    let count = u16_at(tiff, ifd, big).ok_or(JpegError::NoRoom)? as usize;
    for i in 0..count.min(512) {
        let entry = ifd.checked_add(2 + i * 12).ok_or(JpegError::NoRoom)?;
        if u16_at(tiff, entry, big) == Some(0x0112) {
            // Type SHORT (3), count 1, the value in the first two bytes of the value field.
            if u16_at(tiff, entry + 2, big) != Some(3) || u32_at(tiff, entry + 4, big) != Some(1) {
                return Err(JpegError::NoRoom);
            }
            let at = entry + 8;
            tiff.get(at..at + 2).ok_or(JpegError::NoRoom)?;
            return Ok((at, big));
        }
    }
    Err(JpegError::NoRoom)
}

/// A new EXIF segment holding only the orientation.
fn minimal_exif(orientation: u16) -> Vec<u8> {
    let mut seg = vec![0xFF, 0xE1, 0, 34];
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(b"MM\0*\0\0\0\x08");
    seg.extend_from_slice(&[0, 1]); // one entry
    seg.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1]);
    seg.extend_from_slice(&orientation.to_be_bytes());
    seg.extend_from_slice(&[0, 0]);
    seg.extend_from_slice(&[0, 0, 0, 0]); // no next IFD
    seg
}

/// The JPEG with its orientation turned by `quarters`. Only the 2-byte tag value changes, or one
/// small segment is inserted: the compressed data is copied untouched.
pub fn rotate_jpeg(bytes: &[u8], quarters: i8) -> Result<Vec<u8>, JpegError> {
    if bytes.get(..2) != Some(&[0xFF, 0xD8]) {
        return Err(JpegError::NotJpeg);
    }
    let mut at = 2;
    // Where a new EXIF segment goes: after a leading JFIF segment, else right after SOI.
    let mut insert_at = 2;
    for index in 0..MAX_SEGMENTS {
        if bytes.get(at) != Some(&0xFF) {
            break;
        }
        let marker = *bytes.get(at + 1).ok_or(JpegError::Truncated)?;
        // Start of scan, end of image, or a marker without a length: no more headers to read.
        if marker == 0xDA || marker == 0xD9 || (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            break;
        }
        let len = usize::from(u16_at(bytes, at + 2, true).ok_or(JpegError::Truncated)?);
        if len < 2 {
            return Err(JpegError::Truncated);
        }
        let end = at + 2 + len;
        let body = bytes.get(at + 4..end).ok_or(JpegError::Truncated)?;
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            let tiff = &body[6..];
            let (slot, big) = orientation_slot(tiff)?;
            let old = u16_at(tiff, slot, big).ok_or(JpegError::NoRoom)?;
            let new = turned(old, quarters);
            let mut out = bytes.to_vec();
            let abs = at + 4 + 6 + slot;
            let encoded = if big {
                new.to_be_bytes()
            } else {
                new.to_le_bytes()
            };
            out[abs..abs + 2].copy_from_slice(&encoded);
            return Ok(out);
        }
        if marker == 0xE0 && index == 0 {
            insert_at = end;
        }
        at = end;
    }
    let mut out = Vec::with_capacity(bytes.len() + 36);
    out.extend_from_slice(&bytes[..insert_at]);
    out.extend_from_slice(&minimal_exif(turned(1, quarters)));
    out.extend_from_slice(&bytes[insert_at..]);
    Ok(out)
}

/// Rotates the picture file at `path`: `quarters` is 1 for a quarter turn clockwise, -1 for
/// counter-clockwise. Writes a temporary file beside it, then renames over it.
pub fn rotate_file(path: &Path, quarters: i8) -> io::Result<()> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_FILE {
        return Err(io::Error::other("The picture is too large to rotate."));
    }
    let bytes = std::fs::read(path)?;
    let tmp = path.with_extension(format!(
        "{}.rotating",
        path.extension().and_then(|e| e.to_str()).unwrap_or("img")
    ));
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8]);
    if is_jpeg {
        let out = rotate_jpeg(&bytes, quarters).map_err(|e| io::Error::other(e.message()))?;
        std::fs::write(&tmp, out)?;
    } else {
        let format = image::guess_format(&bytes)
            .map_err(|_| io::Error::other("Disk Atlas cannot rotate this kind of picture."))?;
        let img = image::load_from_memory_with_format(&bytes, format)
            .map_err(|e| io::Error::other(format!("The picture could not be read: {e}")))?;
        let turned = if quarters > 0 {
            img.rotate90()
        } else {
            img.rotate270()
        };
        turned
            .save_with_format(&tmp, format)
            .map_err(|e| io::Error::other(format!("The picture could not be saved: {e}")))?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SOI, an optional JFIF segment, one scan marker: enough for the segment walk.
    fn bare(jfif: bool) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        if jfif {
            v.extend_from_slice(&[0xFF, 0xE0, 0, 4, 1, 2]);
        }
        v.extend_from_slice(&[0xFF, 0xDA, 0, 2, 9, 9, 9, 0xFF, 0xD9]);
        v
    }

    fn orientation_of(jpeg: &[u8]) -> Option<u16> {
        let at = jpeg.windows(6).position(|w| w == b"Exif\0\0")? + 6;
        let (slot, big) = orientation_slot(&jpeg[at..]).ok()?;
        u16_at(&jpeg[at..], slot, big)
    }

    #[test]
    fn orientation_cycles() {
        assert_eq!(turned(1, 1), 6);
        assert_eq!(turned(6, 1), 3);
        assert_eq!(turned(1, -1), 8);
        assert_eq!(turned(8, 1), 1);
        assert_eq!(turned(2, 1), 7);
        assert_eq!(turned(99, 1), 6, "an unknown value counts as 1");
        for o in 1..=8u16 {
            assert_eq!(turned(turned(o, 1), -1), o);
        }
    }

    #[test]
    fn inserts_exif_and_then_edits_it_in_place_without_touching_the_scan() {
        let plain = bare(true);
        let once = rotate_jpeg(&plain, 1).unwrap();
        assert_eq!(orientation_of(&once), Some(6));
        assert_eq!(once.len(), plain.len() + 36);
        assert!(once.ends_with(&plain[plain.len() - 9..]), "scan untouched");
        let twice = rotate_jpeg(&once, 1).unwrap();
        assert_eq!(orientation_of(&twice), Some(3));
        assert_eq!(twice.len(), once.len(), "edited in place");
        let back = rotate_jpeg(&rotate_jpeg(&twice, -1).unwrap(), -1).unwrap();
        assert_eq!(orientation_of(&back), Some(1));
        assert_eq!(
            orientation_of(&rotate_jpeg(&bare(false), -1).unwrap()),
            Some(8)
        );
    }

    #[test]
    fn hostile_jpegs_are_errors_not_panics() {
        assert_eq!(rotate_jpeg(b"GIF89a", 1), Err(JpegError::NotJpeg));
        assert_eq!(
            rotate_jpeg(&[0xFF, 0xD8, 0xFF], 1),
            Err(JpegError::Truncated)
        );
        // A segment that claims more than the file holds.
        assert_eq!(
            rotate_jpeg(&[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF, 1], 1),
            Err(JpegError::Truncated)
        );
        // An EXIF segment with a forged IFD offset and no orientation tag.
        let mut seg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, 16];
        seg.extend_from_slice(b"Exif\0\0MM\0*\xFF\xFF\xFF\xFF");
        assert_eq!(rotate_jpeg(&seg, 1), Err(JpegError::NoRoom));
        // Every truncation of a good file survives.
        let good = rotate_jpeg(&bare(true), 1).unwrap();
        for n in 0..good.len() {
            let _ = rotate_jpeg(&good[..n], 1);
        }
    }

    #[test]
    fn png_is_turned_and_keeps_its_format() {
        let dir = std::env::temp_dir().join(format!("da-rot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.png");
        image::RgbaImage::new(4, 2).save(&path).unwrap();
        rotate_file(&path, 1).unwrap();
        let after = image::open(&path).unwrap();
        assert_eq!((after.width(), after.height()), (2, 4));
        assert!(!dir.join("p.png.rotating").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
