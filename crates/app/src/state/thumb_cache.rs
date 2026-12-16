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

//! The thumbnails kept on disk (`x1` 4.4, decision X11) and the freedesktop thumbnail folder.
//!
//! Our own cache is `<cache>/thumbs`, one PNG per picture, named by a hash of the path, the edge,
//! the modification time and the size, so a changed file misses. It is capped at [`CAP`] bytes and
//! the oldest files go first. Everything read back is a file somebody could have planted: it is
//! size-limited, decoded with limits and checked against the edge before it is used. Blocking;
//! callers run on the background executor.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use image::{ImageFormat, ImageReader, Limits, RgbaImage};

/// Most bytes the cache folder may hold (256 MB).
pub const CAP: u64 = 256 * 1024 * 1024;
/// A cached or freedesktop thumbnail bigger than this is not read.
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Most pixel memory a cached thumbnail may decode into.
const MAX_ALLOC: u64 = 32 * 1024 * 1024;
/// The folder is swept once per this many stores.
pub const SWEEP_EVERY: u32 = 64;

/// The cache folder, `<cache>/thumbs`. `None` when the cache location is unknown.
pub fn dir() -> Option<PathBuf> {
    super::search::cache_sibling("thumbs")
}

fn fnv(bytes: &[u8], seed: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325 ^ seed;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The cache file name for a picture: 128 bits of hash, in hex, then `.png`.
pub fn name(path: &Path, edge: u32, modified: Option<i64>, size: u64) -> String {
    let mut text = path.as_os_str().as_encoded_bytes().to_vec();
    text.push(0);
    // Version 2 (X9 A4): thumbnails are turned by their EXIF orientation; version 1 ones were not.
    text.push(2);
    text.extend_from_slice(&edge.to_le_bytes());
    text.extend_from_slice(&modified.unwrap_or(i64::MIN).to_le_bytes());
    text.extend_from_slice(&size.to_le_bytes());
    format!("{:016x}{:016x}.png", fnv(&text, 0), fnv(&text, 0x9e37_79b9))
}

/// Decodes a thumbnail file's bytes. `None` unless it is a PNG of at most `edge` on its long
/// side, with no side zero.
pub fn decode(bytes: &[u8], edge: u32) -> Option<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(edge);
    limits.max_image_height = Some(edge);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    (image.width() > 0 && image.height() > 0).then_some(image)
}

fn read_limited(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    fs::read(path).ok()
}

/// A saved thumbnail of the picture, when there is one.
pub fn load(dir: &Path, name: &str, edge: u32) -> Option<RgbaImage> {
    decode(&read_limited(&dir.join(name))?, edge)
}

/// Saves a thumbnail; a failure is ignored, the cache is only a speed-up.
pub fn store(dir: &Path, name: &str, image: &RgbaImage) {
    let mut out = Cursor::new(Vec::new());
    if image.write_to(&mut out, ImageFormat::Png).is_err() || fs::create_dir_all(dir).is_err() {
        return;
    }
    // Two jobs can make the same picture at once; each writes its own temporary file.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = dir.join(format!("{name}.{}.{unique}.tmp", std::process::id()));
    if fs::write(&temp, out.into_inner()).is_ok() && fs::rename(&temp, dir.join(name)).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// Which of `files` (path, size, last modified) to delete so the rest fit in `cap`: oldest first.
pub fn eviction_plan(mut files: Vec<(PathBuf, u64, SystemTime)>, cap: u64) -> Vec<PathBuf> {
    let mut total: u64 = files.iter().fold(0, |sum, f| sum.saturating_add(f.1));
    files.sort_by_key(|f| f.2);
    let mut doomed = Vec::new();
    for (path, size, _) in files {
        if total <= cap {
            break;
        }
        total = total.saturating_sub(size);
        doomed.push(path);
    }
    doomed
}

/// Deletes the oldest thumbnails until the folder is inside [`CAP`].
pub fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let files = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file()
                .then(|| (entry.path(), meta.len(), meta.modified().ok()))
        })
        .map(|(path, len, time)| (path, len, time.unwrap_or(SystemTime::UNIX_EPOCH)))
        .collect();
    for path in eviction_plan(files, CAP) {
        let _ = fs::remove_file(path);
    }
}

// ---------------------------------------------------------------------------------------------
// freedesktop thumbnails: `~/.cache/thumbnails/{normal,large}/<md5 of the file URI>.png`

/// The `file://` URI of an absolute path, percent-encoded as the specification says.
pub fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut uri = String::from("file://");
    for &byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                uri.push(char::from(byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

/// The freedesktop thumbnail file for `path` under `root` (the `thumbnails` folder).
pub fn freedesktop_file(root: &Path, path: &Path, edge: u32) -> PathBuf {
    let size = if edge > 128 { "large" } else { "normal" };
    let digest: String = md5(file_uri(path).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    root.join(size).join(format!("{digest}.png"))
}

/// The text of the PNG `tEXt` chunk `key`, reading at most the first 64 KiB.
pub fn png_text(bytes: &[u8], key: &str) -> Option<String> {
    let mut at = 8usize;
    for _ in 0..64 {
        let len = u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize;
        let kind = bytes.get(at.checked_add(4)?..at.checked_add(8)?)?;
        let start = at.checked_add(8)?;
        let end = start.checked_add(len)?;
        if kind == b"tEXt" {
            let data = bytes.get(start..end)?;
            let split = data.iter().position(|&b| b == 0)?;
            if &data[..split] == key.as_bytes() {
                return Some(String::from_utf8_lossy(&data[split + 1..]).into_owned());
            }
        } else if kind == b"IDAT" {
            return None;
        }
        at = end.checked_add(4)?; // the CRC
    }
    None
}

/// A freedesktop thumbnail for `path`, when one exists, is not bigger than `edge` and was made
/// for the file as it is now (`Thumb::MTime` equals `modified_secs`).
pub fn load_freedesktop(
    root: &Path,
    path: &Path,
    edge: u32,
    modified_secs: i64,
) -> Option<RgbaImage> {
    let bytes = read_limited(&freedesktop_file(root, path, edge))?;
    let stamp: i64 = png_text(bytes.get(..65_536).unwrap_or(&bytes), "Thumb::MTime")?
        .trim()
        .parse()
        .ok()?;
    if stamp != modified_secs {
        return None;
    }
    decode(&bytes, edge.clamp(128, 256))
}

/// MD5 (RFC 1321), only to name freedesktop thumbnail files.
pub fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((f64::from(i + 1)).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) = (
        0x6745_2301u32,
        0xefcd_ab89u32,
        0x98ba_dcfeu32,
        0x1032_5476u32,
    );
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((input.len() as u64).wrapping_mul(8)).to_le_bytes());
    for chunk in message.as_chunks::<64>().0.iter() {
        let m: Vec<u32> = chunk
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(k[i])
                .wrapping_add(m[g])
                .rotate_left(S[i]);
            (a, d, c) = (d, c, b);
            b = b.wrapping_add(rotated);
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, word) in [a0, b0, c0, d0].into_iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: [u8; 16]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn md5_matches_the_standard_vectors() {
        assert_eq!(hex(md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(md5(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            )),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn a_uri_is_percent_encoded() {
        assert_eq!(
            file_uri(Path::new("/home/a b/é.png")),
            "file:///home/a%20b/%C3%A9.png"
        );
    }

    #[test]
    fn a_changed_file_gets_another_name() {
        let path = Path::new("C:/pics/a.jpg");
        let base = name(path, 128, Some(5), 10);
        assert_eq!(base, name(path, 128, Some(5), 10));
        assert_ne!(base, name(path, 256, Some(5), 10));
        assert_ne!(base, name(path, 128, Some(6), 10));
        assert_ne!(base, name(path, 128, Some(5), 11));
        assert_eq!(base.len(), 36);
    }

    #[test]
    fn eviction_drops_the_oldest_until_the_rest_fit() {
        let at = |s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let files = vec![
            (PathBuf::from("new"), 40, at(30)),
            (PathBuf::from("old"), 40, at(10)),
            (PathBuf::from("mid"), 40, at(20)),
        ];
        assert_eq!(eviction_plan(files.clone(), 80), vec![PathBuf::from("old")]);
        assert_eq!(eviction_plan(files.clone(), 40).len(), 2);
        assert!(eviction_plan(files, 120).is_empty());
    }

    #[test]
    fn a_hostile_cache_file_is_refused() {
        let mut png = Cursor::new(Vec::new());
        RgbaImage::from_pixel(200, 10, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut png, ImageFormat::Png)
            .expect("encodes");
        let png = png.into_inner();
        // Bigger than the edge asked for.
        assert!(decode(&png, 128).is_none());
        assert!(decode(&png, 256).is_some());
        // Truncated, empty, wrong format.
        assert!(decode(&png[..png.len() / 2], 256).is_none());
        assert!(decode(&[], 256).is_none());
        assert!(decode(b"GIF89a....", 256).is_none());
        // Chunk lengths past the end of the buffer.
        let mut bad = b"\x89PNG\r\n\x1a\n".to_vec();
        bad.extend_from_slice(&u32::MAX.to_be_bytes());
        bad.extend_from_slice(b"tEXt");
        assert_eq!(png_text(&bad, "Thumb::MTime"), None);
    }

    #[test]
    fn the_modification_stamp_is_read_from_the_text_chunk() {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        let data = b"Thumb::MTime\x001700000000";
        bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(b"tEXt");
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(&[0; 4]);
        assert_eq!(
            png_text(&bytes, "Thumb::MTime").as_deref(),
            Some("1700000000")
        );
        assert_eq!(png_text(&bytes, "Thumb::URI"), None);
    }

    #[test]
    fn store_then_load_round_trips() {
        let dir = std::env::temp_dir().join(format!("da-thumbs-test-{}", std::process::id()));
        let image = RgbaImage::from_pixel(8, 4, image::Rgba([9, 8, 7, 255]));
        store(&dir, "x.png", &image);
        assert_eq!(load(&dir, "x.png", 64), Some(image));
        assert_eq!(load(&dir, "missing.png", 64), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
