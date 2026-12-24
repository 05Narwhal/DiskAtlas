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

//! PDF through pdfium (X2 P4, spec §4.4). No UI types: the Quick Look view and the pane call
//! this blocking engine from background tasks.
//!
//! pdfium is a native library bound at run time from `DISK_ATLAS_PDFIUM_DIR`, beside the exe,
//! or the system. It is not in the build, so a missing library is a normal state
//! ([`PdfStatus::NoLibrary`]): the caller shows a notice and the shell thumbnail.
//!
//! The file is hostile input. pdfium parses it; what we bound is what we ask of it: the file is
//! read up to [`MAX_PDF_BYTES`], at most [`MAX_PAGES`] pages are listed, a rendered bitmap is at
//! most [`MAX_EDGE`] pixels on a side and [`MAX_BITMAP_PIXELS`] in all, a search returns at most
//! [`MAX_HITS_PER_PAGE`] hits per page, and a panic from the binding is caught and becomes an
//! error. pdfium itself is serialised by the `thread_safe` feature.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context as _, anyhow, bail};
use disk_atlas_lib::io::block::BlockSource;
use gpui::RenderImage;
use pdfium_render::prelude::*;

use super::{Content, ImagePreview, PreviewProvider, Sniff, Subject, read_prefix};

/// Largest PDF read into memory.
pub const MAX_PDF_BYTES: usize = 128 * 1024 * 1024;
/// Most pages listed with their sizes (the page index in pdfium is 16 bits).
pub const MAX_PAGES: usize = 20_000;
/// Longest side of a rendered page bitmap, in pixels.
pub const MAX_EDGE: u32 = 8192;
/// Most pixels of one rendered page bitmap.
pub const MAX_BITMAP_PIXELS: u64 = 40_000_000;
#[allow(dead_code)] // Used by the scrolling viewer (P4 part 2).
/// Most search hits kept per page.
pub const MAX_HITS_PER_PAGE: usize = 200;
/// Width of the poster (the pane's and the cache's first page), in pixels.
const POSTER_WIDTH: u32 = 900;
/// Smallest and largest page size accepted from the file, in points (1/72 inch).
const MIN_POINTS: f32 = 1.0;
const MAX_POINTS: f32 = 14_400.0;

/// Where pdfium is looked for.
pub const ENV_DIR: &str = "DISK_ATLAS_PDFIUM_DIR";

static LIBRARY: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// The bound library, loaded once; the error text says where it was looked for.
pub fn library() -> Result<&'static Pdfium, &'static str> {
    LIBRARY.get_or_init(bind).as_ref().map_err(String::as_str)
}

fn bind() -> Result<Pdfium, String> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os(ENV_DIR) {
        dirs.push(dir.into());
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    {
        dirs.push(dir);
    }
    #[cfg(unix)]
    if let Some(dir) = crate::media::ffmpeg::packaged_lib_dir() {
        dirs.push(dir);
    }
    for dir in &dirs {
        let path = Pdfium::pdfium_platform_library_name_at_path(dir);
        if path.is_file()
            && let Ok(bindings) = Pdfium::bind_to_library(&path)
        {
            return Ok(Pdfium::new(bindings));
        }
    }
    match Pdfium::bind_to_system_library() {
        Ok(bindings) => Ok(Pdfium::new(bindings)),
        Err(_) => Err("pdfium was not found next to Disk Atlas or on this system.".to_owned()),
    }
}

#[allow(dead_code)] // Used by the scrolling viewer (P4 part 2).
/// Whether pdfium is available.
pub fn available() -> bool {
    library().is_ok()
}

/// One page's size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// Document information from the Info dictionary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub producer: Option<String>,
}

/// A rendered page: BGRA, premultiplied (opaque).
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[allow(dead_code)] // Used by the scrolling viewer (P4 part 2).
/// A search hit as fractions of the page (0..1, from the top left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Why a document did not open.
#[derive(Debug)]
pub enum OpenError {
    /// The file is encrypted and the password was missing or wrong.
    Password,
    /// pdfium is not installed.
    NoLibrary,
    /// Anything else, in words for the user.
    Bad(String),
}

/// An open document. Cheap to share; pdfium calls are serialised inside.
pub struct PdfSession {
    document: Mutex<PdfDocument<'static>>,
    pub pages: Arc<[PageSize]>,
    pub info: PdfInfo,
    /// The page count of the file (may exceed `pages.len()` past [`MAX_PAGES`]).
    pub total_pages: usize,
}

/// A page size from the file, made sane.
fn sane(points: f32) -> f32 {
    if points.is_finite() {
        points.clamp(MIN_POINTS, MAX_POINTS)
    } else {
        612.0
    }
}

impl PdfSession {
    /// Opens a document. The bytes are copied into pdfium's own buffer.
    pub fn open(bytes: &[u8], password: Option<&str>) -> Result<Self, OpenError> {
        let lib = library().map_err(|_| OpenError::NoLibrary)?;
        let opened = catch_unwind(AssertUnwindSafe(|| {
            lib.load_pdf_from_byte_vec(bytes.to_vec(), password)
        }))
        .map_err(|_| OpenError::Bad("This PDF made the PDF library fail.".into()))?;
        let document = opened.map_err(|error| match error {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                OpenError::Password
            }
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
                OpenError::Bad("This file is not a readable PDF.".into())
            }
            other => OpenError::Bad(format!("The PDF could not be opened ({other}).")),
        })?;
        let total_pages = usize::try_from(document.pages().len()).unwrap_or(0);
        let mut pages = Vec::with_capacity(total_pages.min(MAX_PAGES));
        for page in document.pages().iter().take(MAX_PAGES) {
            pages.push(PageSize {
                width: sane(page.width().value),
                height: sane(page.height().value),
            });
        }
        let tag = |tag| {
            document
                .metadata()
                .get(tag)
                .map(|tag| tag.value().trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let info = PdfInfo {
            title: tag(PdfDocumentMetadataTagType::Title),
            author: tag(PdfDocumentMetadataTagType::Author),
            subject: tag(PdfDocumentMetadataTagType::Subject),
            producer: tag(PdfDocumentMetadataTagType::Producer),
        };
        if pages.is_empty() {
            return Err(OpenError::Bad("This PDF has no pages.".into()));
        }
        Ok(Self {
            document: Mutex::new(document),
            pages: pages.into(),
            info,
            total_pages,
        })
    }

    /// Renders page `index` (from 0) `width` pixels wide.
    pub fn render(&self, index: usize, width: u32) -> anyhow::Result<Bitmap> {
        let size = *self.pages.get(index).context("No such page.")?;
        let (width, height) = fit_bitmap(size, width);
        let document = self
            .document
            .lock()
            .map_err(|_| anyhow!("The PDF library was left in a bad state."))?;
        let rendered = catch_unwind(AssertUnwindSafe(|| -> anyhow::Result<Bitmap> {
            let page = document
                .pages()
                .get(i32::try_from(index).context("No such page.")?)
                .map_err(|error| anyhow!("Page {} failed ({error}).", index + 1))?;
            let config = PdfRenderConfig::new()
                .set_target_size(i32::try_from(width)?, i32::try_from(height)?)
                .set_format(PdfBitmapFormat::BGRA)
                .render_form_data(true);
            let bitmap = page
                .render_with_config(&config)
                .map_err(|error| anyhow!("Page {} failed ({error}).", index + 1))?;
            Ok(Bitmap {
                width: u32::try_from(bitmap.width())?,
                height: u32::try_from(bitmap.height())?,
                bgra: bitmap.as_raw_bytes(),
            })
        }))
        .map_err(|_| anyhow!("Page {} made the PDF library fail.", index + 1))??;
        // Bytes must match the size they claim: the picture constructor would refuse otherwise.
        let expect = u64::from(rendered.width) * u64::from(rendered.height) * 4;
        if rendered.bgra.len() as u64 != expect {
            bail!("Page {} came back in an unexpected shape.", index + 1);
        }
        Ok(rendered)
    }

    #[allow(dead_code)] // Used by the scrolling viewer (P4 part 2).
    /// Text hits for `query` on page `index`, as fractions of the page.
    pub fn find(&self, index: usize, query: &str, match_case: bool) -> Vec<HitRect> {
        let Some(size) = self.pages.get(index).copied() else {
            return Vec::new();
        };
        if query.is_empty() {
            return Vec::new();
        }
        let Ok(document) = self.document.lock() else {
            return Vec::new();
        };
        catch_unwind(AssertUnwindSafe(|| {
            let mut hits = Vec::new();
            let Ok(page) = document
                .pages()
                .get(i32::try_from(index).unwrap_or(i32::MAX))
            else {
                return hits;
            };
            let Ok(text) = page.text() else {
                return hits;
            };
            let options = PdfSearchOptions::new().match_case(match_case);
            let Ok(search) = text.search(query, &options) else {
                return hits;
            };
            for segments in search.iter(PdfSearchDirection::SearchForward) {
                for segment in segments.iter() {
                    let rect = segment.bounds();
                    // pdfium's origin is the bottom left; ours is the top left.
                    let (l, r) = (rect.left().value, rect.right().value);
                    let (t, b) = (rect.top().value, rect.bottom().value);
                    let hit = HitRect {
                        left: (l / size.width).clamp(0.0, 1.0),
                        right: (r / size.width).clamp(0.0, 1.0),
                        top: (1.0 - t / size.height).clamp(0.0, 1.0),
                        bottom: (1.0 - b / size.height).clamp(0.0, 1.0),
                    };
                    if hit.right > hit.left && hit.bottom > hit.top {
                        hits.push(hit);
                    }
                }
                if hits.len() >= MAX_HITS_PER_PAGE {
                    break;
                }
            }
            hits
        }))
        .unwrap_or_default()
    }
}

/// The bitmap size for a page shown `width` pixels wide, within the caps (the aspect ratio is
/// kept; a page too tall for the caps is scaled down to fit them).
pub fn fit_bitmap(size: PageSize, width: u32) -> (u32, u32) {
    let aspect = f64::from(size.height) / f64::from(size.width);
    let mut width = f64::from(width.clamp(16, MAX_EDGE));
    let mut height = width * aspect;
    let over = (height / f64::from(MAX_EDGE))
        .max((width * height / MAX_BITMAP_PIXELS as f64).sqrt())
        .max(1.0);
    width /= over;
    height /= over;
    (
        (width.round() as u32).max(1),
        (height.round() as u32).max(1),
    )
}

/// A bitmap as the picture type the views draw.
pub fn render_image(bitmap: Bitmap) -> Option<Arc<RenderImage>> {
    let buffer = ::image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.bgra)?;
    Some(Arc::new(RenderImage::new(vec![::image::Frame::new(
        buffer,
    )])))
}

/// What the file looked like when opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PdfStatus {
    /// Opened: pages, facts and a poster are filled in.
    Ready,
    /// Encrypted; the viewer asks for the password.
    Locked,
    /// pdfium is not installed.
    NoLibrary,
}

/// A PDF as the provider hands it over.
#[derive(Clone)]
pub struct PdfPreview {
    /// The whole file, for the viewer to open its own session.
    pub bytes: Arc<Vec<u8>>,
    pub status: PdfStatus,
    pub pages: Arc<[PageSize]>,
    pub total_pages: usize,
    pub info: PdfInfo,
    /// The first page.
    pub poster: Option<ImagePreview>,
}

impl PdfPreview {
    pub(super) fn cost(&self) -> u64 {
        self.bytes.len() as u64 + self.poster.as_ref().map_or(0, ImagePreview::cost)
    }

    /// The facts for Properties' PDF section and the Quick Look caption: label and value.
    /// This is the provider function X2 asks L5's `MetaProvider` to call.
    #[allow(dead_code)] // The viewer reads `facts_of`; L5's MetaProvider calls this.
    pub fn facts(&self) -> Vec<(&'static str, String)> {
        facts_of(&self.info, &self.pages, self.total_pages)
    }
}

/// Label and value pairs for a document's information, page count and first page's size.
pub fn facts_of(
    info: &PdfInfo,
    pages: &[PageSize],
    total_pages: usize,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (label, value) in [
        ("Title", info.title.clone()),
        ("Author", info.author.clone()),
        ("Subject", info.subject.clone()),
        ("Producer", info.producer.clone()),
    ] {
        out.extend(value.map(|value| (label, value)));
    }
    if total_pages > 0 {
        out.push(("Pages", total_pages.to_string()));
    }
    if let Some(first) = pages.first() {
        out.push(("Page size", page_size_text(*first)));
    }
    out
}

/// "A4 (210 × 297 mm)" or "8.5 × 11 in" for a size in points.
pub fn page_size_text(size: PageSize) -> String {
    let (w, h) = (size.width / 72.0 * 25.4, size.height / 72.0 * 25.4);
    let (short, long) = (w.min(h), w.max(h));
    let near = |a: f32, b: f32| (a - b).abs() < 2.0;
    let name = if near(short, 210.0) && near(long, 297.0) {
        Some("A4")
    } else if near(short, 148.0) && near(long, 210.0) {
        Some("A5")
    } else if near(short, 297.0) && near(long, 420.0) {
        Some("A3")
    } else if near(short, 215.9) && near(long, 279.4) {
        Some("Letter")
    } else if near(short, 215.9) && near(long, 355.6) {
        Some("Legal")
    } else {
        None
    };
    match name {
        Some(name) => format!("{name} ({:.0} × {:.0} mm)", w.round(), h.round()),
        None => format!("{:.0} × {:.0} mm", w.round(), h.round()),
    }
}

/// Whether `head` is the start of a PDF: the header may follow up to 1024 bytes of junk.
pub fn looks_like_pdf(head: &[u8]) -> bool {
    head.windows(5).take(1024).any(|window| window == b"%PDF-")
}

/// Shows `.pdf` files.
pub struct PdfProvider;

impl PreviewProvider for PdfProvider {
    fn name(&self) -> &'static str {
        "pdf"
    }

    fn accepts(&self, _: &Subject, sniff: &Sniff) -> bool {
        looks_like_pdf(&sniff.head)
    }

    fn load(
        &self,
        _: &Subject,
        sniff: &Sniff,
        source: &dyn BlockSource,
        cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        if sniff.len > MAX_PDF_BYTES as u64 {
            bail!("This PDF is too large to preview (over 128 MB).");
        }
        let Some(bytes) = read_prefix(source, MAX_PDF_BYTES, cancel)? else {
            return Ok(None);
        };
        let bytes = Arc::new(bytes);
        let empty = |status| PdfPreview {
            bytes: bytes.clone(),
            status,
            pages: Arc::from([]),
            total_pages: 0,
            info: PdfInfo::default(),
            poster: None,
        };
        let session = match PdfSession::open(&bytes, None) {
            Ok(session) => session,
            Err(OpenError::Password) => return Ok(Some(Content::Pdf(empty(PdfStatus::Locked)))),
            Err(OpenError::NoLibrary) => {
                return Ok(Some(Content::Pdf(empty(PdfStatus::NoLibrary))));
            }
            Err(OpenError::Bad(message)) => bail!(message),
        };
        let poster = session.render(0, POSTER_WIDTH).ok().and_then(|bitmap| {
            let (width, height) = (bitmap.width, bitmap.height);
            render_image(bitmap).map(|image| ImagePreview {
                image,
                width,
                height,
                frames: 1,
                stated: Some((width, height)),
            })
        });
        Ok(Some(Content::Pdf(PdfPreview {
            bytes: bytes.clone(),
            status: PdfStatus::Ready,
            pages: session.pages.clone(),
            total_pages: session.total_pages,
            info: session.info.clone(),
            poster,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a4() -> PageSize {
        PageSize {
            width: 595.0,
            height: 842.0,
        }
    }

    #[test]
    fn bitmaps_stay_inside_the_caps() {
        assert_eq!(fit_bitmap(a4(), 595), (595, 842));
        let (w, h) = fit_bitmap(a4(), 1_000_000);
        assert!(w <= MAX_EDGE && h <= MAX_EDGE);
        assert!(u64::from(w) * u64::from(h) <= MAX_BITMAP_PIXELS + u64::from(w));
        // A page a thousand times taller than wide is scaled down to fit, not refused.
        let strip = PageSize {
            width: 1.0,
            height: 14_400.0,
        };
        let (w, h) = fit_bitmap(strip, 4096);
        assert!(h <= MAX_EDGE && w >= 1);
        // Hostile page sizes are clamped to something drawable.
        assert_eq!(sane(f32::NAN), 612.0);
        assert_eq!(sane(-5.0), MIN_POINTS);
        assert_eq!(sane(f32::INFINITY), 612.0);
    }

    #[test]
    fn the_header_may_follow_junk() {
        assert!(looks_like_pdf(b"%PDF-1.7\n"));
        assert!(looks_like_pdf(b"\xEF\xBB\xBF  %PDF-1.4"));
        assert!(!looks_like_pdf(b"PK\x03\x04 not a pdf"));
        assert!(!looks_like_pdf(&[]));
    }

    #[test]
    fn page_sizes_are_named() {
        assert!(page_size_text(a4()).starts_with("A4"));
        assert!(
            page_size_text(PageSize {
                width: 612.0,
                height: 792.0
            })
            .starts_with("Letter")
        );
        assert!(
            !page_size_text(PageSize {
                width: 300.0,
                height: 300.0
            })
            .contains('(')
        );
    }

    /// Needs pdfium: skipped (passes) where the library is not installed.
    #[test]
    fn hostile_files_are_errors_not_crashes() {
        if !available() {
            return;
        }
        for junk in [
            &b"%PDF-1.7\n"[..],
            b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 1 0 R >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF",
            &[0u8; 4096][..],
            &b"%PDF-1.4\n/Encrypt <</Filter /Standard>>"[..],
        ] {
            let _ = PdfSession::open(junk, None).err();
        }
    }

    /// A one-page PDF, written by hand (the xref is rebuilt by pdfium when it is wrong).
    fn one_page() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
            "STREAM",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ];
        let content = "BT /F1 24 Tf 72 700 Td (Hello Atlas) Tj ET";
        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            let body = if *body == "STREAM" {
                format!(
                    "<< /Length {} >>\nstream\n{content}\nendstream",
                    content.len()
                )
            } else {
                (*body).to_owned()
            };
            out.push_str(&format!("{} 0 obj\n{body}\nendobj\n", index + 1));
        }
        let xref = out.len();
        out.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            out.push_str(&format!("{offset:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        out.into_bytes()
    }

    #[test]
    fn a_real_page_renders_and_is_searched() {
        if !available() {
            return;
        }
        let session = PdfSession::open(&one_page(), None).expect("opens");
        assert_eq!(session.total_pages, 1);
        assert_eq!(session.pages[0], a4());
        let bitmap = session.render(0, 300).expect("renders");
        assert_eq!(bitmap.width, 300);
        assert_eq!(bitmap.bgra.len() as u32, bitmap.width * bitmap.height * 4);
        // Black text on white: not all one colour.
        assert!(bitmap.bgra.chunks(4).any(|px| px[0] < 100));
        assert!(bitmap.bgra.chunks(4).any(|px| px[0] > 200));
        let hits = session.find(0, "atlas", false);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].left > 0.0 && hits[0].top > 0.0 && hits[0].bottom < 1.0);
        assert!(session.find(0, "atlas", true).is_empty());
        assert!(session.find(7, "atlas", false).is_empty());
        assert!(session.render(7, 300).is_err());
    }
}
