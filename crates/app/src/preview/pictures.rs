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

//! The pictures GPUI's own decoder does not take: ICO, TGA, DDS, HDR, EXR, QOI, PNM, animated
//! WebP, SVG (through resvg), icns and the JPEG inside a camera RAW file (`raw.rs`).
//!
//! These come back already decoded (`Content::Pixels`). Every decode checks the size the header
//! declares first (`MAX_IMAGE_PIXELS`, `MAX_DECODED_BYTES`), runs under `catch_unwind`, and a
//! picture past `VIEW_EDGE` on its long side is scaled down before it becomes a texture, so a
//! 64 MP file never holds a 256 MB texture. HEIC, HEIF and AVIF go through the ffmpeg sidecar (X9 item 6); the codecs the app does not
//! carry (JXL) are left to the shell fallback (`x2-look-reach-preview.md` 4.2).

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context as _, anyhow, ensure};
use disk_atlas_lib::io::block::BlockSource;
use gpui::RenderImage;
use image::{
    DynamicImage, Frame, ImageDecoder, ImageFormat, Limits, RgbaImage, imageops::FilterType,
};

use super::{
    Content, ImagePreview, MAX_DECODED_BYTES, MAX_IMAGE_FILE, MAX_IMAGE_PIXELS, PreviewProvider,
    Sniff, Subject, raw, read_prefix,
};

/// The longest side a decoded picture keeps.
pub const VIEW_EDGE: u32 = 4096;
/// The longest side an SVG is drawn at.
const SVG_EDGE: u32 = 2048;
/// An SVG or icns file past this is not read.
const MAX_VECTOR_FILE: u64 = 16 * 1024 * 1024;

/// What a file is, going by its signature and name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Raster(ImageFormat),
    AnimatedWebp,
    Svg,
    Icns,
    Raw,
    /// HEIC, HEIF or AVIF: decoded by the ffmpeg sidecar.
    Heif,
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn kind_of(name: &str, head: &[u8]) -> Option<Kind> {
    let ext = extension(name);
    if head.starts_with(&[0, 0, 1, 0]) && head.get(4).is_some_and(|&n| n > 0) {
        return Some(Kind::Raster(ImageFormat::Ico));
    }
    if head.starts_with(b"DDS ") {
        return Some(Kind::Raster(ImageFormat::Dds));
    }
    if head.starts_with(b"#?RADIANCE") || head.starts_with(b"#?RGBE") {
        return Some(Kind::Raster(ImageFormat::Hdr));
    }
    if head.starts_with(&[0x76, 0x2F, 0x31, 0x01]) {
        return Some(Kind::Raster(ImageFormat::OpenExr));
    }
    if head.starts_with(b"qoif") {
        return Some(Kind::Raster(ImageFormat::Qoi));
    }
    if head.len() > 2
        && head[0] == b'P'
        && (b'1'..=b'7').contains(&head[1])
        && head[2].is_ascii_whitespace()
        && matches!(ext.as_str(), "pbm" | "pgm" | "ppm" | "pnm" | "pam")
    {
        return Some(Kind::Raster(ImageFormat::Pnm));
    }
    if ext == "tga" {
        return Some(Kind::Raster(ImageFormat::Tga));
    }
    if super::heif::is_heif(head) && crate::media::ffmpeg::get().is_some() {
        return Some(Kind::Heif);
    }
    if head.starts_with(b"icns") {
        return Some(Kind::Icns);
    }
    if head.starts_with(b"RIFF")
        && head.get(8..12) == Some(b"WEBP".as_slice())
        && head.get(12..16) == Some(b"VP8X".as_slice())
        && head.get(20).is_some_and(|flags| flags & 0x02 != 0)
    {
        return Some(Kind::AnimatedWebp);
    }
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    if ext == "svg"
        || (text.starts_with(b"<?xml") || text.starts_with(b"<svg")) && contains(text, b"<svg")
    {
        return Some(Kind::Svg);
    }
    if raw::EXTENSIONS.contains(&ext.as_str())
        && (head.starts_with(b"II")
            || head.starts_with(b"MM")
            || head.starts_with(b"FUJIFILM")
            || head.get(4..12) == Some(b"ftypcrx ".as_slice()))
    {
        return Some(Kind::Raw);
    }
    None
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Previews the pictures GPUI cannot decode.
pub struct PictureProvider;

impl PreviewProvider for PictureProvider {
    fn name(&self) -> &'static str {
        "picture"
    }

    fn accepts(&self, subject: &Subject, sniff: &Sniff) -> bool {
        let Some(kind) = kind_of(&subject.name, &sniff.head) else {
            return false;
        };
        match kind {
            Kind::Svg | Kind::Icns => sniff.len <= MAX_VECTOR_FILE,
            _ => sniff.len <= MAX_IMAGE_FILE,
        }
    }

    fn load(
        &self,
        subject: &Subject,
        sniff: &Sniff,
        source: &dyn BlockSource,
        cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        let kind = kind_of(&subject.name, &sniff.head).ok_or_else(|| anyhow!("Not a picture."))?;
        if kind == Kind::Heif {
            // The sidecar turns it as the file says and shrinks it to the view edge.
            let jpeg = crate::media::ffmpeg::still_of(source, &subject.name, VIEW_EDGE, cancel)?
                .context("This picture could not be read.")?;
            let mut preview = catch_unwind(AssertUnwindSafe(|| still(&jpeg, ImageFormat::Jpeg, 0)))
                .map_err(|_| {
                    anyhow!("This picture could not be decoded (the decoder failed).")
                })??;
            // A picture that fills the view edge was likely shrunk to it: its size is unknown.
            if preview.width.max(preview.height) >= VIEW_EDGE {
                preview.stated = None;
            }
            return Ok(Some(Content::Pixels(preview)));
        }
        let limit = usize::try_from(sniff.len).unwrap_or(usize::MAX);
        let Some(bytes) = read_prefix(source, limit, cancel)? else {
            return Ok(None);
        };
        let preview = catch_unwind(AssertUnwindSafe(|| decode(kind, &bytes)))
            .map_err(|_| anyhow!("This picture could not be decoded (the decoder failed)."))??;
        Ok(Some(Content::Pixels(preview)))
    }
}

fn decode(kind: Kind, bytes: &[u8]) -> anyhow::Result<ImagePreview> {
    match kind {
        Kind::Raster(format) => still(bytes, format, 0),
        Kind::AnimatedWebp => animated_webp(bytes),
        Kind::Svg => {
            let (rgba, stated) = crate::state::thumbnails::rasterize_svg_sized(bytes, SVG_EDGE)
                .context("This SVG could not be drawn.")?;
            let mut preview = preview_of(vec![Frame::new(bgra(rgba))]);
            preview.stated = Some(stated);
            Ok(preview)
        }
        Kind::Icns => {
            let icns = disk_atlas_lib::mac::icns::Icns::parse(bytes)
                .map_err(|_| anyhow!("This icon file is damaged."))?;
            match icns
                .best(1024)
                .context("This icon file holds no picture.")?
            {
                disk_atlas_lib::mac::icns::IconImage::Png(png) => still(&png, ImageFormat::Png, 0),
                disk_atlas_lib::mac::icns::IconImage::Rgba(rgba) => {
                    let image = RgbaImage::from_raw(rgba.width, rgba.height, rgba.pixels)
                        .context("This icon is damaged.")?;
                    finish(DynamicImage::ImageRgba8(image), 0)
                }
            }
        }
        Kind::Heif => Err(anyhow!("This picture needs the video tools.")),
        Kind::Raw => {
            let found = raw::find(bytes);
            ensure!(
                !found.jpegs.is_empty(),
                "This RAW file has no embedded preview."
            );
            let mut last = anyhow!("This RAW file's preview could not be decoded.");
            for range in found.jpegs.iter().take(4) {
                match bytes
                    .get(range.clone())
                    .context("preview out of range")
                    .and_then(|jpeg| still(jpeg, ImageFormat::Jpeg, found.orientation))
                {
                    Ok(preview) => return Ok(preview),
                    Err(error) => last = error,
                }
            }
            Err(last)
        }
    }
}

/// The header's size and the limits, checked before any pixel exists.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    limits
}

fn check_size(width: u32, height: u32, frames: u64) -> anyhow::Result<()> {
    ensure!(width > 0 && height > 0, "This picture says it is empty.");
    let pixels = u64::from(width) * u64::from(height);
    ensure!(
        pixels <= MAX_IMAGE_PIXELS,
        "This picture is too large to preview ({width} × {height} pixels)."
    );
    ensure!(
        pixels * 4 * frames.max(1) <= MAX_DECODED_BYTES,
        "This animation is too large to preview."
    );
    Ok(())
}

pub(super) fn still(
    bytes: &[u8],
    format: ImageFormat,
    orientation: u16,
) -> anyhow::Result<ImagePreview> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    let mut decoder = reader
        .into_decoder()
        .context("This picture could not be read")?;
    let (width, height) = decoder.dimensions();
    check_size(width, height, 1)?;
    let _ = decoder.set_limits(limits());
    let image = DynamicImage::from_decoder(decoder).context("This picture could not be decoded")?;
    finish(image, orientation)
}

fn animated_webp(bytes: &[u8]) -> anyhow::Result<ImagePreview> {
    use image::AnimationDecoder;
    let mut decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
        .context("This picture could not be read")?;
    let (width, height) = decoder.dimensions();
    let _ = decoder.set_background_color(image::Rgba([0, 0, 0, 0]));
    // Frames are counted as they come, so the cap is on the total, not on a header claim.
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        let mut frame = frame.context("This animation could not be decoded")?;
        check_size(width, height, frames.len() as u64 + 1)?;
        for pixel in frame.buffer_mut().as_chunks_mut::<4>().0.iter_mut() {
            pixel.swap(0, 2);
        }
        frames.push(frame);
    }
    ensure!(!frames.is_empty(), "This picture has no frames.");
    Ok(preview_of(frames))
}

/// Orients, scales to `VIEW_EDGE` and turns one decoded picture into a preview.
pub(super) fn finish(image: DynamicImage, orientation: u16) -> anyhow::Result<ImagePreview> {
    let image = match orientation {
        2 => image.fliph(),
        3 => image.rotate180(),
        4 => image.flipv(),
        5 => image.rotate90().fliph(),
        6 => image.rotate90(),
        7 => image.rotate270().fliph(),
        8 => image.rotate270(),
        _ => image,
    };
    let stated = (image.width(), image.height());
    let image = if image.width().max(image.height()) > VIEW_EDGE {
        image.resize(VIEW_EDGE, VIEW_EDGE, FilterType::Triangle)
    } else {
        image
    };
    ensure!(
        image.width() > 0 && image.height() > 0,
        "This picture says it is empty."
    );
    let mut preview = preview_of(vec![Frame::new(bgra(image.into_rgba8()))]);
    preview.stated = Some(stated);
    Ok(preview)
}

/// The textures want blue first.
fn bgra(mut image: RgbaImage) -> RgbaImage {
    for pixel in image.as_chunks_mut::<4>().0.iter_mut() {
        pixel.swap(0, 2);
    }
    image
}

fn preview_of(frames: Vec<Frame>) -> ImagePreview {
    let (width, height) = frames
        .first()
        .map(|frame| frame.buffer().dimensions())
        .unwrap_or((0, 0));
    let count = frames.len();
    ImagePreview {
        image: Arc::new(RenderImage::new(frames)),
        width,
        height,
        frames: count,
        stated: Some((width, height)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scaled_picture_keeps_the_size_its_file_says() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"/>"#;
        let drawn = decode(Kind::Svg, svg).unwrap();
        assert_eq!(drawn.stated, Some((300, 200)));
        assert_eq!(drawn.width, SVG_EDGE);
        let wide = DynamicImage::new_rgba8(VIEW_EDGE + 904, 10);
        let shown = finish(wide, 6).unwrap();
        assert_eq!(
            shown.stated,
            Some((10, VIEW_EDGE + 904)),
            "turned, not scaled"
        );
        assert_eq!(shown.height, VIEW_EDGE);
    }

    fn encode(format: ImageFormat) -> Vec<u8> {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(5, 3, |x, y| {
            image::Rgba([x as u8 * 40, y as u8 * 80, 7, 255])
        }));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn qoi_tga_and_ico_decode_with_blue_first() {
        for (format, name) in [
            (ImageFormat::Qoi, "a.qoi"),
            (ImageFormat::Tga, "a.tga"),
            (ImageFormat::Ico, "a.ico"),
        ] {
            let bytes = encode(format);
            let Some(kind) = kind_of(name, &bytes) else {
                panic!("{name} not recognised");
            };
            let preview = decode(kind, &bytes).unwrap();
            assert_eq!((preview.width, preview.height, preview.frames), (5, 3, 1));
            // Pixel (1, 0) was (40, 0, 7): stored as B, G, R, A.
            let raw = preview.image.as_bytes(0).unwrap();
            assert_eq!(&raw[4..8], &[7, 0, 40, 255], "{name}");
        }
    }

    #[test]
    fn svg_is_drawn_and_junk_svg_is_an_error() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#f00"/></svg>"##;
        let kind = kind_of("a.svg", svg).unwrap();
        let preview = decode(kind, svg).unwrap();
        assert_eq!(preview.width.max(preview.height), SVG_EDGE);
        assert!(decode(Kind::Svg, b"<svg><").is_err());
    }

    #[test]
    fn raw_without_a_preview_says_so() {
        let mut b = vec![0u8; 64];
        b[..4].copy_from_slice(b"II*\0");
        assert!(decode(Kind::Raw, &b).is_err());
    }

    #[test]
    fn declared_size_past_the_limit_is_refused() {
        assert!(check_size(9000, 9000, 1).is_err());
        assert!(check_size(0, 5, 1).is_err());
        assert!(check_size(4000, 4000, 100).is_err());
    }

    #[test]
    fn animated_webp_is_told_by_its_flag() {
        let mut head = b"RIFF\0\0\0\0WEBPVP8X\x0A\0\0\0\x02".to_vec();
        head.extend_from_slice(&[0; 12]);
        assert_eq!(kind_of("x.webp", &head), Some(Kind::AnimatedWebp));
        head[20] = 0;
        assert_eq!(kind_of("x.webp", &head), None);
    }

    #[test]
    fn truncated_and_random_bytes_never_panic() {
        let mut state = 7u32;
        let mut noise = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect()
        };
        for format in [ImageFormat::Qoi, ImageFormat::Tga, ImageFormat::Ico] {
            let good = encode(format);
            for cut in 0..good.len() {
                let _ = decode(Kind::Raster(format), &good[..cut]);
            }
            let mut bad = good.clone();
            let tail = noise(bad.len().saturating_sub(8));
            bad[8.min(good.len())..].copy_from_slice(&tail);
            let _ = decode(Kind::Raster(format), &bad);
        }
        for kind in [Kind::AnimatedWebp, Kind::Icns, Kind::Svg, Kind::Raw] {
            for n in [0usize, 3, 40, 900] {
                let _ = decode(kind, &noise(n));
            }
        }
    }
}
