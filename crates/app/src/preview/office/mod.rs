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

//! Office documents (X2 P5, spec §4.5): the built-in renderer used wherever the host has no
//! preview handler (other systems, no Office installed, files inside disks, a handler that
//! fails).
//!
//! Word (docx) and OpenDocument text (odt) become a [`markdown::Doc`], so the Quick Look
//! document column draws them; PowerPoint (pptx) becomes the same with one card per slide; Excel
//! (xlsx) and OpenDocument spreadsheets (ods) become one P4 grid per sheet. Legacy doc, xls,
//! ppt and RTF are read by the engine (`disk_atlas_lib::office`, X3 P2) and drawn the same way;
//! iWork packages show the preview picture stored inside them (`legacy.rs`). A legacy file the
//! engine cannot read opens on a notice, or on the system's handler.
//!
//! The package is hostile: `package.rs` caps entries, part sizes, the total read, the inflate
//! ratio and the XML depth; this file caps blocks, pictures and what the pictures cost.

use std::collections::HashMap;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{anyhow, bail};
use disk_atlas_lib::io::block::BlockSource;
use gpui::RenderImage;
use image::ImageFormat;

use super::markdown::{Block, Doc, Flags, Inline, Item, MAX_BLOCKS, Run};
use super::{Content, ImagePreview, PreviewProvider, Sniff, Subject, TablePreview, read_prefix};
use package::{MAX_PICTURE, Package};

mod legacy;
pub mod package;
pub mod props;
mod sheet;
mod slides;
mod word;

/// Largest Office file read.
pub const MAX_FILE: usize = 64 * 1024 * 1024;
/// Most blocks of a document column (every list item and table counts as one).
const MAX_DOC_BLOCKS: usize = MAX_BLOCKS / 4;
/// Most pictures one document keeps.
const MAX_PICTURES: usize = 24;
/// Most pixels of one picture inside a document.
const MAX_PICTURE_PIXELS: u64 = 12_000_000;
/// Most bytes all the pictures of one document may take once decoded.
const MAX_PICTURE_BYTES: u64 = 96 * 1024 * 1024;

/// One sheet of a workbook.
#[derive(Clone)]
pub struct Sheet {
    pub name: String,
    pub table: TablePreview,
}

/// What an Office file turned into.
#[derive(Clone)]
pub enum Body {
    /// Text, tables and pictures in one column (also slides, as cards).
    Document {
        doc: Arc<Doc>,
        images: Arc<[ImagePreview]>,
    },
    /// One grid per sheet.
    Sheets(Arc<[Sheet]>),
    /// A format the built-in readers could not read (damaged, or too large).
    Legacy,
    /// A file that asks for a password.
    Protected,
}

/// An Office file ready to show.
#[derive(Clone)]
pub struct OfficePreview {
    pub body: Body,
    /// "Word document", "Excel workbook" and so on.
    pub kind: &'static str,
    /// The file on this computer, when it is one: the system's preview handler wants it.
    pub host_path: Option<PathBuf>,
}

impl OfficePreview {
    /// Whether `other` is this very preview.
    pub fn is_same(&self, other: &Self) -> bool {
        match (&self.body, &other.body) {
            (Body::Document { doc: a, .. }, Body::Document { doc: b, .. }) => Arc::ptr_eq(a, b),
            (Body::Sheets(a), Body::Sheets(b)) => Arc::ptr_eq(a, b),
            (Body::Legacy, Body::Legacy) | (Body::Protected, Body::Protected) => {
                self.host_path == other.host_path
            }
            _ => false,
        }
    }

    /// The pictures whose textures the cache must release with the preview.
    pub fn pictures(&self) -> Vec<&Arc<RenderImage>> {
        match &self.body {
            Body::Document { images, .. } => images.iter().map(|picture| &picture.image).collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn cost(&self) -> u64 {
        match &self.body {
            Body::Document { doc, images } => {
                text_cost(&doc.blocks) + images.iter().map(ImagePreview::cost).sum::<u64>()
            }
            Body::Sheets(sheets) => sheets.iter().map(|sheet| sheet.table.cost()).sum(),
            Body::Legacy | Body::Protected => 0,
        }
    }
}

fn text_cost(blocks: &[Block]) -> u64 {
    let inline = |inline: &Inline| {
        inline
            .runs
            .iter()
            .map(|run| run.text.len() as u64 + 32)
            .sum()
    };
    blocks
        .iter()
        .map(|block| match block {
            Block::Heading(_, text) | Block::Paragraph(text) => inline(text),
            Block::Code(text) => text.len() as u64,
            Block::Quote(blocks) | Block::Card(blocks) => text_cost(blocks),
            Block::List(_, items) => items.iter().map(|item| text_cost(&item.blocks)).sum(),
            Block::Table(head, rows) => {
                head.iter().map(inline).sum::<u64>()
                    + rows.iter().flatten().map(inline).sum::<u64>()
            }
            Block::Rule | Block::Image(_) => 16,
        })
        .sum()
}

/// What a name says about the file: its kind label and whether it is a zip package or an old
/// binary format.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Docx,
    Xlsx,
    Pptx,
    Odt,
    Ods,
    Doc97,
    Xls97,
    Ppt97,
    Rtf,
    IWork,
}

fn format_of(name: &str, head: &[u8]) -> Option<(Format, &'static str)> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    let zip = head.starts_with(b"PK\x03\x04");
    let ole = head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]);
    match ext.as_str() {
        "docx" | "docm" | "dotx" if zip => Some((Format::Docx, "Word document")),
        "xlsx" | "xlsm" | "xltx" if zip => Some((Format::Xlsx, "Excel workbook")),
        "pptx" | "pptm" | "ppsx" | "potx" if zip => Some((Format::Pptx, "PowerPoint presentation")),
        "odt" | "ott" if zip => Some((Format::Odt, "OpenDocument text")),
        "ods" | "ots" if zip => Some((Format::Ods, "OpenDocument spreadsheet")),
        "doc" | "dot" if ole => Some((Format::Doc97, "Word 97-2003 document")),
        "xls" | "xlt" if ole => Some((Format::Xls97, "Excel 97-2003 workbook")),
        "ppt" | "pps" | "pot" if ole => Some((Format::Ppt97, "PowerPoint 97-2003 presentation")),
        "rtf" if head.starts_with(b"{\\rtf") => Some((Format::Rtf, "Rich Text document")),
        "pages" if zip => Some((Format::IWork, "Pages document")),
        "numbers" if zip => Some((Format::IWork, "Numbers spreadsheet")),
        "key" if zip => Some((Format::IWork, "Keynote presentation")),
        _ => None,
    }
}

/// Word, Excel, PowerPoint and OpenDocument files, drawn by the built-in renderer.
pub struct OfficeProvider;

impl PreviewProvider for OfficeProvider {
    fn name(&self) -> &'static str {
        "office"
    }

    fn accepts(&self, subject: &Subject, sniff: &Sniff) -> bool {
        format_of(&subject.name, &sniff.head).is_some()
    }

    fn load(
        &self,
        subject: &Subject,
        sniff: &Sniff,
        source: &dyn BlockSource,
        cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        let Some((format, kind)) = format_of(&subject.name, &sniff.head) else {
            return Ok(None);
        };
        let host_path = subject.host_path.clone();
        let old = matches!(
            format,
            Format::Doc97 | Format::Xls97 | Format::Ppt97 | Format::Rtf
        );
        let office = |body| {
            Ok(Some(Content::Office(OfficePreview {
                body,
                kind,
                host_path: host_path.clone(),
            })))
        };
        if sniff.len > MAX_FILE as u64 {
            if old {
                return office(Body::Legacy);
            }
            bail!("This file is too large to preview here.");
        }
        let Some(bytes) = read_prefix(source, MAX_FILE, cancel)? else {
            return Ok(None);
        };
        // The parsers are fed hostile bytes: a panic is an error, not a crash.
        let parsed = catch_unwind(AssertUnwindSafe(|| parse(format, bytes, kind)))
            .map_err(|_| anyhow!("This Office document could not be read."));
        let body = match parsed {
            Ok(Ok(body)) => body,
            // An old binary file the engine cannot read still has the system's handler.
            Ok(Err(_)) | Err(_) if old => Body::Legacy,
            Ok(Err(error)) | Err(error) => return Err(error),
        };
        Ok(Some(Content::Office(OfficePreview {
            body,
            kind,
            host_path,
        })))
    }
}

fn parse(format: Format, bytes: Vec<u8>, kind: &str) -> anyhow::Result<Body> {
    let read = match format {
        Format::Doc97 => Some(legacy::doc(&bytes)?),
        Format::Xls97 => Some(legacy::xls(&bytes)?),
        Format::Ppt97 => Some(legacy::ppt(&bytes)?),
        Format::Rtf => Some(legacy::rtf(&bytes)?),
        _ => None,
    };
    match read {
        Some(legacy::Read::Body(body)) => return Ok(body),
        Some(legacy::Read::Protected) => return Ok(Body::Protected),
        None => {}
    }
    if format == Format::IWork {
        return legacy::iwork(bytes, kind);
    }
    let mut package = Package::open(bytes)?;
    let mut sink = Sink::default();
    match format {
        Format::Docx => word::docx(&mut package, &mut sink)?,
        Format::Odt => word::odt(&mut package, &mut sink)?,
        Format::Pptx => slides::pptx(&mut package, &mut sink)?,
        Format::Xlsx => return Ok(Body::Sheets(sheet::xlsx(&mut package)?.into())),
        Format::Ods => return Ok(Body::Sheets(sheet::ods(&mut package)?.into())),
        Format::Doc97 | Format::Xls97 | Format::Ppt97 | Format::Rtf | Format::IWork => {
            return Ok(Body::Legacy);
        }
    }
    let (doc, images) = sink.finish();
    Ok(Body::Document {
        doc: Arc::new(doc),
        images: images.into(),
    })
}

/// Adds `text` to `inline`, merging with the last run when the style is the same.
fn push_run(inline: &mut Inline, text: &str, flags: Flags) {
    if text.is_empty() {
        return;
    }
    match inline.runs.last_mut() {
        Some(last) if last.flags == flags => last.text.push_str(text),
        _ => inline.runs.push(Run {
            text: text.to_owned(),
            flags,
            link: None,
        }),
    }
}

/// Collects what the format parsers find, enforcing the block and picture caps.
#[derive(Default)]
pub struct Sink {
    blocks: Vec<Block>,
    count: usize,
    truncated: bool,
    list: Option<(bool, Vec<Item>)>,
    /// Table nesting; 0 when outside a table. Only the outermost table is drawn as one.
    table_depth: usize,
    rows: Vec<Vec<Inline>>,
    row: Vec<Inline>,
    cell: Inline,
    images: Vec<ImagePreview>,
    by_path: HashMap<String, usize>,
    picture_bytes: u64,
    /// Where finished blocks go while a slide is open.
    card: Option<Vec<Block>>,
}

impl Sink {
    /// True once the block cap is reached: the parser may stop.
    pub fn full(&self) -> bool {
        self.count >= MAX_DOC_BLOCKS
    }

    fn push(&mut self, block: Block) {
        if self.full() {
            self.truncated = true;
            return;
        }
        self.count += 1;
        match &mut self.card {
            Some(card) => card.push(block),
            None => self.blocks.push(block),
        }
    }

    fn flush_list(&mut self) {
        if let Some((ordered, items)) = self.list.take() {
            self.push(Block::List(ordered.then_some(1), items));
        }
    }

    /// One paragraph. `heading` is a level; `list` is `Some(ordered)` for a list item; `pictures`
    /// are image indexes that follow it. Inside a table cell it goes to the cell.
    pub fn paragraph(
        &mut self,
        inline: Inline,
        heading: Option<u8>,
        list: Option<bool>,
        pictures: &[usize],
    ) {
        if self.table_depth > 0 {
            if !inline.runs.is_empty() {
                if !self.cell.runs.is_empty() {
                    push_run(&mut self.cell, " ", Flags::default());
                }
                for run in inline.runs {
                    push_run(&mut self.cell, &run.text, run.flags);
                }
            }
            return;
        }
        match list {
            Some(ordered) if !inline.runs.is_empty() => {
                if self.list.as_ref().is_some_and(|(was, _)| *was != ordered) {
                    self.flush_list();
                }
                let item = Item {
                    task: None,
                    blocks: vec![Block::Paragraph(inline)],
                };
                self.list.get_or_insert((ordered, Vec::new())).1.push(item);
            }
            _ => {
                self.flush_list();
                if !inline.runs.is_empty() {
                    self.push(match heading {
                        Some(level) => Block::Heading(level.clamp(1, 6), inline),
                        None => Block::Paragraph(inline),
                    });
                }
            }
        }
        if self.table_depth == 0 {
            for &index in pictures {
                self.flush_list();
                self.push(Block::Image(index));
            }
        }
    }

    pub fn table_start(&mut self) {
        if self.table_depth == 0 {
            self.flush_list();
            self.rows.clear();
        }
        self.table_depth += 1;
    }

    pub fn row_start(&mut self) {
        if self.table_depth == 1 {
            self.row = Vec::new();
        }
    }

    pub fn cell_start(&mut self) {
        if self.table_depth == 1 {
            self.cell = Inline::default();
        }
    }

    pub fn cell_end(&mut self) {
        if self.table_depth == 1 && self.row.len() < 64 {
            self.row.push(std::mem::take(&mut self.cell));
        }
    }

    pub fn row_end(&mut self) {
        if self.table_depth == 1 && self.rows.len() < 5_000 {
            self.rows.push(std::mem::take(&mut self.row));
        }
    }

    pub fn table_end(&mut self) {
        self.table_depth = self.table_depth.saturating_sub(1);
        if self.table_depth == 0 && !self.rows.is_empty() {
            let mut rows = std::mem::take(&mut self.rows);
            let head = rows.remove(0);
            self.push(Block::Table(head, rows));
        }
    }

    /// Opens a card (one slide); blocks go into it until [`Sink::card_end`].
    pub fn card_start(&mut self) {
        self.flush_list();
        self.card = Some(Vec::new());
    }

    pub fn card_end(&mut self) {
        self.flush_list();
        if let Some(card) = self.card.take() {
            self.count += 1;
            self.blocks.push(Block::Card(card));
        }
    }

    /// Decodes the picture at part `path` once and returns its index.
    pub fn picture(&mut self, package: &mut Package, path: &str) -> Option<usize> {
        if let Some(&index) = self.by_path.get(path) {
            return Some(index);
        }
        if self.images.len() >= MAX_PICTURES {
            return None;
        }
        let (bytes, truncated) = package.read(path, MAX_PICTURE).ok()??;
        if truncated {
            return None;
        }
        let format = match image::guess_format(&bytes).ok()? {
            format @ (ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::Bmp
            | ImageFormat::WebP
            | ImageFormat::Tiff) => format,
            _ => return None,
        };
        let (width, height) = image::ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .ok()?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > MAX_PICTURE_PIXELS {
            return None;
        }
        if self.picture_bytes + pixels * 4 > MAX_PICTURE_BYTES {
            return None;
        }
        let picture = catch_unwind(AssertUnwindSafe(|| {
            super::pictures::still(&bytes, format, 1)
        }))
        .ok()?
        .ok()?;
        self.picture_bytes += picture.cost();
        self.images.push(picture);
        let index = self.images.len() - 1;
        self.by_path.insert(path.to_owned(), index);
        Some(index)
    }

    /// Whether a cap stopped the document early.
    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    fn finish(mut self) -> (Doc, Vec<ImagePreview>) {
        self.flush_list();
        if self.table_depth > 0 {
            self.table_depth = 1;
            self.table_end();
        }
        self.card_end();
        (
            Doc {
                blocks: self.blocks,
                truncated: self.truncated,
            },
            self.images,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use zip::write::SimpleFileOptions;

    use super::*;

    /// A zip with the given parts, stored.
    pub(super) fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in parts {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn names_and_signatures_pick_the_format() {
        assert!(format_of("a.DOCX", b"PK\x03\x04").is_some());
        assert!(format_of("a.docx", b"not a zip").is_none());
        assert!(
            format_of("a.xls", &[0xD0, 0xCF, 0x11, 0xE0]).is_some_and(|f| f.0 == Format::Xls97)
        );
        assert!(format_of("a.txt", b"PK\x03\x04").is_none());
    }

    #[test]
    fn junk_and_bombs_are_errors_not_panics() {
        assert!(parse(Format::Docx, b"PK\x03\x04 junk junk junk".to_vec(), "").is_err());
        assert!(parse(Format::Xlsx, Vec::new(), "").is_err());
        // A package with no main part.
        let empty = package(&[("hello.txt", b"hi")]);
        assert!(parse(Format::Docx, empty.clone(), "").is_err());
        assert!(parse(Format::Pptx, empty, "").is_ok_and(|b| matches!(b, Body::Document { .. })));
        // XML nested past the cap is refused.
        let deep = format!("<w:document>{}", "<w:p>".repeat(300));
        let bomb = package(&[("word/document.xml", deep.as_bytes())]);
        assert!(parse(Format::Docx, bomb, "").is_err());
    }
}
