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

//! The old and the plain formats (X3 P2, spec §4.2, Z8): Word 97 `.doc`, Excel 97 `.xls`,
//! PowerPoint 97 `.ppt` and RTF are read by `disk_atlas_lib::office`; Apple iWork packages
//! (`.pages`, `.numbers`, `.key`) show the preview picture stored inside them. This file turns
//! what the engine returns into the pieces the Office view draws: a [`Sink`] document, or a grid
//! per sheet.

use anyhow::{Result, anyhow};
use disk_atlas_lib::office::{self, DocBlock, OfficeError, Presentation, Workbook};

use super::package::Package;
use super::sheet;
use super::{Body, Sink, push_run};
use crate::preview::markdown::{Flags, Inline};

/// One reader's outcome: a body, or a password-protected file.
pub enum Read {
    Body(Body),
    Protected,
}

/// Turns the engine's error into the view's outcome: a password is a state, the rest is an error.
fn outcome(result: office::Result<Body>) -> Result<Read> {
    match result {
        Ok(body) => Ok(Read::Body(body)),
        Err(OfficeError::Encrypted(_)) => Ok(Read::Protected),
        Err(error) => Err(anyhow!("{error}")),
    }
}

fn finish(sink: Sink) -> Body {
    let (doc, images) = sink.finish();
    Body::Document {
        doc: std::sync::Arc::new(doc),
        images: images.into(),
    }
}

/// Word 97-2003.
pub fn doc(bytes: &[u8]) -> Result<Read> {
    outcome(office::doc::read(bytes).map(|document| {
        let mut sink = Sink::default();
        text_document(&document, &mut sink);
        finish(sink)
    }))
}

/// RTF.
pub fn rtf(bytes: &[u8]) -> Result<Read> {
    outcome(office::rtf::read(bytes).map(|document| {
        let mut sink = Sink::default();
        text_document(&document, &mut sink);
        finish(sink)
    }))
}

/// Excel 97-2003.
pub fn xls(bytes: &[u8]) -> Result<Read> {
    outcome(office::xls::read(bytes).map(workbook))
}

/// PowerPoint 97-2003.
pub fn ppt(bytes: &[u8]) -> Result<Read> {
    outcome(office::ppt::read(bytes).map(|presentation| {
        let mut sink = Sink::default();
        slides(&presentation, &mut sink);
        finish(sink)
    }))
}

fn text_document(document: &office::Document, sink: &mut Sink) {
    for block in &document.blocks {
        if sink.full() {
            sink.mark_truncated();
            break;
        }
        match block {
            DocBlock::Paragraph { heading, runs } => {
                let mut inline = Inline::default();
                for run in runs {
                    let flags = Flags {
                        bold: run.bold,
                        italic: run.italic,
                        ..Flags::default()
                    };
                    push_run(&mut inline, &run.text, flags);
                }
                sink.paragraph(inline, *heading, None, &[]);
            }
            DocBlock::Table(rows) => {
                sink.table_start();
                for row in rows {
                    sink.row_start();
                    for cell in row {
                        sink.cell_start();
                        let mut inline = Inline::default();
                        push_run(&mut inline, cell, Flags::default());
                        sink.paragraph(inline, None, None, &[]);
                        sink.cell_end();
                    }
                    sink.row_end();
                }
                sink.table_end();
            }
        }
    }
    if document.truncated {
        sink.mark_truncated();
    }
}

fn workbook(book: Workbook) -> Body {
    Body::Sheets(
        book.sheets
            .iter()
            .map(|data| sheet::from_rows(&data.name, &data.rows, data.truncated))
            .collect::<Vec<_>>()
            .into(),
    )
}

fn slides(presentation: &Presentation, sink: &mut Sink) {
    let bold = Flags {
        bold: true,
        ..Flags::default()
    };
    for (number, slide) in presentation.slides.iter().enumerate() {
        if sink.full() {
            sink.mark_truncated();
            break;
        }
        sink.card_start();
        let mut label = Inline::default();
        push_run(&mut label, &format!("Slide {}", number + 1), bold);
        sink.paragraph(label, Some(4), None, &[]);
        if let Some(title) = &slide.title {
            let mut inline = Inline::default();
            push_run(&mut inline, title, Flags::default());
            sink.paragraph(inline, Some(2), None, &[]);
        }
        for line in &slide.lines {
            let mut inline = Inline::default();
            push_run(&mut inline, line, Flags::default());
            sink.paragraph(inline, None, None, &[]);
        }
        sink.card_end();
    }
    if presentation.truncated {
        sink.mark_truncated();
    }
}

/// The picture Apple's apps keep inside a package, in the order they are worth showing.
fn preview_picture(names: &[String]) -> Option<&str> {
    const WANTED: [&str; 5] = [
        "preview.jpg",
        "quicklook/thumbnail.jpg",
        "preview-web.jpg",
        "quicklook/preview.jpg",
        "preview.png",
    ];
    WANTED.iter().find_map(|wanted| {
        names
            .iter()
            .find(|name| name.eq_ignore_ascii_case(wanted))
            .map(String::as_str)
    })
}

/// Pages, Numbers and Keynote: the preview image inside the package (the document itself is
/// Apple's private format).
pub fn iwork(bytes: Vec<u8>, kind: &str) -> Result<Body> {
    let mut package = Package::open(bytes)?;
    let names = package.names();
    let mut sink = Sink::default();
    let picture = preview_picture(&names).map(str::to_owned);
    let index = picture
        .as_deref()
        .and_then(|path| sink.picture(&mut package, path));
    let mut note = Inline::default();
    match index {
        Some(_) => push_run(
            &mut note,
            &format!("This is the preview picture saved inside the {kind}. The text is not read."),
            Flags::default(),
        ),
        None => push_run(
            &mut note,
            &format!("This {kind} has no preview picture saved inside it."),
            Flags::default(),
        ),
    }
    sink.paragraph(note, None, None, &[]);
    if let Some(index) = index {
        sink.paragraph(Inline::default(), None, None, &[index]);
    }
    Ok(finish(sink))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_preview_picture_wins() {
        let names = vec![
            "Index.zip".to_owned(),
            "QuickLook/Thumbnail.jpg".to_owned(),
            "preview.jpg".to_owned(),
        ];
        assert_eq!(preview_picture(&names), Some("preview.jpg"));
        assert_eq!(
            preview_picture(&names[..2]),
            Some("QuickLook/Thumbnail.jpg")
        );
        assert_eq!(preview_picture(&names[..1]), None);
    }

    #[test]
    fn rtf_and_tables_reach_the_document() {
        let Ok(Read::Body(Body::Document { doc, .. })) = rtf(br"{\rtf1 Hi {\b there}\par}") else {
            panic!("rtf should read");
        };
        assert_eq!(doc.blocks.len(), 1);
        assert!(rtf(b"not rtf").is_err());
    }
}
