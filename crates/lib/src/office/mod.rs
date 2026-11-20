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

//! Legacy and plain-text Office readers (X3 P2, spec §4.2, decision Z8).
//!
//! The zip-based formats (docx, xlsx, pptx, odt, ods) are read by the app's preview pipeline.
//! This module holds the readers for the formats that are not zip packages: the OLE2 compound
//! file ([`cfb`]) and the Word 97 ([`doc`]), Excel BIFF8 ([`xls`]) and PowerPoint 97 ([`ppt`])
//! documents inside it, and RTF ([`rtf`]). They give text, tables and basic formatting, not
//! exact layout.
//!
//! The input is hostile. Every length, offset and count is checked, every loop is bounded, and
//! every output is capped by the constants below; a cap that cuts a document short sets its
//! `truncated` flag. Readers take the whole file as a byte slice (the caller caps its size) and
//! never panic.

pub mod cfb;
pub mod doc;
pub mod ppt;
pub mod rtf;
pub mod xls;

/// Most characters of text one document may produce.
pub const MAX_TEXT_CHARS: usize = 4 * 1024 * 1024;
/// Most blocks (paragraphs and tables) one document may produce.
pub const MAX_BLOCKS: usize = 50_000;
/// Most rows of one table or sheet.
pub const MAX_ROWS: usize = 100_000;
/// Most columns of one row.
pub const MAX_COLUMNS: usize = 256;
/// Most characters of one cell.
pub const MAX_CELL_CHARS: usize = 512;
/// Most sheets of a workbook.
pub const MAX_SHEETS: usize = 64;
/// Most slides of a presentation.
pub const MAX_SLIDES: usize = 500;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OfficeError {
    /// The bytes are not the format they claim to be, or are damaged past use.
    #[error("not a valid {format} file: {why}")]
    Corrupt {
        format: &'static str,
        why: &'static str,
    },
    /// The file is encrypted or password protected.
    #[error("this {0} file is password protected")]
    Encrypted(&'static str),
}

pub type Result<T> = std::result::Result<T, OfficeError>;

/// A stretch of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
}

impl TextRun {
    /// An unstyled run.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// One block of a text document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocBlock {
    /// A paragraph; `heading` is a level 1 to 6 when the source marks it as a heading.
    Paragraph {
        heading: Option<u8>,
        runs: Vec<TextRun>,
    },
    /// A table: rows of cells of plain text. The first row is the head.
    Table(Vec<Vec<String>>),
}

/// A text document (Word 97, RTF).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    pub blocks: Vec<DocBlock>,
    /// A cap cut the document short.
    pub truncated: bool,
}

/// One sheet of a workbook: rows of already formatted cell text, trailing empty cells and rows
/// dropped.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}

/// A workbook (Excel 97).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Workbook {
    pub sheets: Vec<SheetData>,
}

/// The text of one slide: the title, then the other text in reading order, one entry per
/// paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SlideText {
    pub title: Option<String>,
    pub lines: Vec<String>,
}

/// A presentation (PowerPoint 97).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Presentation {
    pub slides: Vec<SlideText>,
    pub truncated: bool,
}

/// Cuts `text` to at most `max` characters.
pub(crate) fn clip(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((end, _)) => text.get(..end).unwrap_or_default(),
        None => text,
    }
}
