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

//! CSV, TSV and similar delimited files as a grid (X2 P4, spec 4.4).
//!
//! The file is hostile input: it can be any size, have a million columns, one cell that is the
//! whole file (an unterminated quote) or no delimiter at all. Everything is capped, and the
//! caps are in [`Limits`] so a test can use small ones:
//!
//! - at most [`MAX_TABLE_BYTES`] are read, [`MAX_ROWS`] rows and [`MAX_COLUMNS`] columns kept;
//! - a cell longer than [`MAX_CELL_BYTES`] is cut at a character boundary;
//! - the text of every cell lives in one string with offset tables, so a million rows are a few
//!   allocations, not millions.
//!
//! The grid is a component the spreadsheet preview (P5) reuses: any source of rows can build a
//! [`TablePreview`] through [`TableBuilder`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use disk_atlas_lib::io::block::BlockSource;

use super::text::{decode, fallback};
use super::{Content, PreviewProvider, Sniff, Subject, read_prefix};

/// Most bytes of the file that are read.
pub const MAX_TABLE_BYTES: usize = 32 * 1024 * 1024;
/// Most rows kept (the spec's "showing first 1,000,000").
pub const MAX_ROWS: usize = 1_000_000;
/// Most columns kept in a row; more are dropped.
pub const MAX_COLUMNS: usize = 256;
/// Longest cell in bytes of UTF-8.
pub const MAX_CELL_BYTES: usize = 512;
/// Most cells in a whole table.
pub const MAX_CELLS: usize = 16_000_000;
/// How much of the text the delimiter is sniffed from.
const SNIFF_TEXT_BYTES: usize = 64 * 1024;
/// Records the delimiter sniff looks at.
const SNIFF_RECORDS: usize = 50;
/// Rows the column widths are taken from.
const WIDTH_ROWS: usize = 200;
/// Narrowest and widest column, in characters.
pub const MIN_COLUMN_CHARS: u16 = 4;
pub const MAX_COLUMN_CHARS: u16 = 60;

/// The caps, so tests can shrink them.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub rows: usize,
    pub columns: usize,
    pub cell_bytes: usize,
    pub cells: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            rows: MAX_ROWS,
            columns: MAX_COLUMNS,
            cell_bytes: MAX_CELL_BYTES,
            cells: MAX_CELLS,
        }
    }
}

/// Builds a [`TablePreview`] row by row within [`Limits`].
pub struct TableBuilder {
    limits: Limits,
    data: String,
    cell_ends: Vec<u32>,
    row_starts: Vec<u32>,
    widths: Vec<u16>,
    columns: usize,
    /// Set when a cap stopped the table early.
    pub capped: bool,
}

impl TableBuilder {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            data: String::new(),
            cell_ends: Vec::new(),
            row_starts: vec![0],
            widths: Vec::new(),
            columns: 0,
            capped: false,
        }
    }

    /// Whether another row still fits.
    pub fn has_room(&self) -> bool {
        self.rows() < self.limits.rows
            && self.cell_ends.len() < self.limits.cells
            && self.data.len() < u32::MAX as usize / 2
    }

    pub fn rows(&self) -> usize {
        self.row_starts.len() - 1
    }

    /// Adds a row. Returns false (and adds nothing) when a cap is reached.
    pub fn push_row<'a>(&mut self, cells: impl IntoIterator<Item = &'a str>) -> bool {
        if !self.has_room() {
            self.capped = true;
            return false;
        }
        let row = self.rows();
        let mut count = 0;
        for cell in cells.into_iter().take(self.limits.columns) {
            let cell = cut(cell, self.limits.cell_bytes);
            self.data.push_str(cell);
            // `has_room` kept `data` under half of `u32::MAX`, and one row adds at most
            // `columns * cell_bytes`, so this cannot overflow; saturate anyway.
            self.cell_ends
                .push(u32::try_from(self.data.len()).unwrap_or(u32::MAX));
            if row < WIDTH_ROWS {
                let chars = u16::try_from(cell.chars().count()).unwrap_or(u16::MAX);
                match self.widths.get_mut(count) {
                    Some(width) => *width = (*width).max(chars),
                    None => self.widths.push(chars),
                }
            }
            count += 1;
        }
        self.columns = self.columns.max(count);
        self.row_starts
            .push(u32::try_from(self.cell_ends.len()).unwrap_or(u32::MAX));
        true
    }

    pub fn finish(
        mut self,
        delimiter: u8,
        encoding: &'static str,
        truncated: bool,
    ) -> TablePreview {
        self.widths.resize(self.columns, MIN_COLUMN_CHARS);
        for width in &mut self.widths {
            *width = (*width).clamp(MIN_COLUMN_CHARS, MAX_COLUMN_CHARS);
        }
        self.data.shrink_to_fit();
        TablePreview {
            data: self.data.into(),
            cell_ends: self.cell_ends.into(),
            row_starts: self.row_starts.into(),
            widths: self.widths.into(),
            columns: self.columns,
            delimiter,
            encoding,
            truncated: truncated || self.capped,
        }
    }
}

/// The longest prefix of `text` that is at most `max` bytes and ends on a character boundary.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

/// A delimited file ready to draw.
#[derive(Debug, Clone)]
pub struct TablePreview {
    data: Arc<str>,
    cell_ends: Arc<[u32]>,
    /// For each row, the index in `cell_ends` of its first cell; one more at the end.
    row_starts: Arc<[u32]>,
    /// Column widths in characters, from the first rows, clamped.
    pub widths: Arc<[u16]>,
    /// The widest row.
    pub columns: usize,
    /// The delimiter the file was read with (`,` `;` tab `|`).
    pub delimiter: u8,
    /// The text encoding it was read as.
    pub encoding: &'static str,
    /// True when the file is longer than what is shown.
    pub truncated: bool,
}

impl TablePreview {
    pub fn rows(&self) -> usize {
        self.row_starts.len().saturating_sub(1)
    }

    /// The text of one cell; "" when the row is shorter or the index is out of range.
    pub fn cell(&self, row: usize, column: usize) -> &str {
        let (Some(&first), Some(&end)) = (self.row_starts.get(row), self.row_starts.get(row + 1))
        else {
            return "";
        };
        let index = first as usize + column;
        if index >= end as usize {
            return "";
        }
        let stop = self.cell_ends.get(index).copied().unwrap_or_default() as usize;
        let start = index
            .checked_sub(1)
            .and_then(|before| self.cell_ends.get(before))
            .copied()
            .unwrap_or_default() as usize;
        self.data.get(start..stop).unwrap_or_default()
    }

    /// Whether `other` is this very table (the view keeps its scroll position for it).
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data) && Arc::ptr_eq(&self.cell_ends, &other.cell_ends)
    }

    /// Bytes this table keeps alive, for the cache's budget.
    pub(super) fn cost(&self) -> u64 {
        (self.data.len() + (self.cell_ends.len() + self.row_starts.len()) * 4) as u64
    }
}

/// Names the delimiter `delimiter` for the user.
pub fn delimiter_name(delimiter: u8) -> &'static str {
    match delimiter {
        b',' => "comma",
        b';' => "semicolon",
        b'\t' => "tab",
        b'|' => "pipe",
        _ => "delimiter",
    }
}

/// The delimiter that splits the first records of `text` into the same number (above one) of
/// fields most often. Comma when nothing does.
pub fn sniff_delimiter(text: &str) -> u8 {
    let head = cut(text, SNIFF_TEXT_BYTES);
    let mut best = (0usize, 0usize, b',');
    for delimiter in [b',', b';', b'\t', b'|'] {
        let mut counts = Vec::new();
        let mut reader = reader(head.as_bytes(), delimiter);
        let mut record = csv::StringRecord::new();
        while counts.len() < SNIFF_RECORDS && matches!(reader.read_record(&mut record), Ok(true)) {
            counts.push(record.len());
        }
        // The most common field count above one, and how many records have it.
        let mut modal = (0usize, 0usize);
        for &count in counts.iter().filter(|&&count| count > 1) {
            let seen = counts.iter().filter(|&&other| other == count).count();
            if (seen, count) > modal {
                modal = (seen, count);
            }
        }
        if (modal.0, modal.1) > (best.0, best.1) {
            best = (modal.0, modal.1, delimiter);
        }
    }
    best.2
}

fn reader(bytes: &[u8], delimiter: u8) -> csv::Reader<&[u8]> {
    csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes)
}

/// Parses decoded text into a table within `limits`. `truncated` says the file is longer than
/// the text.
pub fn parse(
    text: &str,
    encoding: &'static str,
    truncated: bool,
    limits: Limits,
    cancel: &AtomicBool,
) -> Option<TablePreview> {
    let delimiter = sniff_delimiter(text);
    let mut builder = TableBuilder::new(limits);
    let mut reader = reader(text.as_bytes(), delimiter);
    let mut record = csv::StringRecord::new();
    let mut ended = true;
    loop {
        if builder.rows() % 4096 == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        match reader.read_record(&mut record) {
            Ok(true) => {
                if !builder.push_row(record.iter()) {
                    ended = false;
                    break;
                }
            }
            // The end, or something the reader cannot go on past.
            Ok(false) | Err(_) => break,
        }
    }
    Some(builder.finish(delimiter, encoding, truncated || !ended))
}

/// Delimited text files by extension.
const EXTENSIONS: &[&str] = &["csv", "tsv", "tab", "psv"];

/// Whether `name` is a delimited-text file by its extension.
pub fn is_table_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        EXTENSIONS
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}

/// Shows `.csv`, `.tsv` and friends as a grid.
pub struct TableProvider;

impl PreviewProvider for TableProvider {
    fn name(&self) -> &'static str {
        "table"
    }

    fn accepts(&self, subject: &Subject, sniff: &Sniff) -> bool {
        // By extension, and only when the bytes are not binary: a "csv" that is a zip falls to
        // the other providers. UTF-16 has NULs, and says so with its byte-order mark.
        let utf16 = sniff.head.starts_with(&[0xFF, 0xFE]) || sniff.head.starts_with(&[0xFE, 0xFF]);
        is_table_name(&subject.name) && (utf16 || !sniff.head.contains(&0))
    }

    fn load(
        &self,
        subject: &Subject,
        sniff: &Sniff,
        source: &dyn BlockSource,
        cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        let Some(bytes) = read_prefix(source, MAX_TABLE_BYTES, cancel)? else {
            return Ok(None);
        };
        let truncated = sniff.len > bytes.len() as u64;
        let (text, encoding) = decode(&bytes, truncated, fallback(subject));
        drop(bytes);
        Ok(parse(&text, encoding, truncated, Limits::default(), cancel).map(Content::Table))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> TablePreview {
        parse(
            text,
            "UTF-8",
            false,
            Limits::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn delimiters_are_sniffed() {
        assert_eq!(table("a,b,c\n1,2,3\n").delimiter, b',');
        assert_eq!(table("a;b;c\n1,5;2,5;3\n").delimiter, b';');
        assert_eq!(table("a\tb\n1\t2\n").delimiter, b'\t');
        assert_eq!(table("a|b|c\n1|2|3\n").delimiter, b'|');
        // No delimiter at all: one column, comma.
        let one = table("alpha\nbeta\n");
        assert_eq!((one.delimiter, one.columns, one.rows()), (b',', 1, 2));
    }

    #[test]
    fn quotes_and_ragged_rows() {
        let t = table("name,note\n\"Smith, J\",\"say \"\"hi\"\"\"\nshort\n");
        assert_eq!(t.rows(), 3);
        assert_eq!(t.cell(1, 0), "Smith, J");
        assert_eq!(t.cell(1, 1), "say \"hi\"");
        assert_eq!(t.cell(2, 0), "short");
        // A short row and an out-of-range cell are empty, never a panic.
        assert_eq!(t.cell(2, 1), "");
        assert_eq!(t.cell(99, 99), "");
    }

    #[test]
    fn hostile_input_stays_within_the_caps() {
        let cancel = AtomicBool::new(false);
        let small = Limits {
            rows: 5,
            columns: 3,
            cell_bytes: 4,
            cells: 100,
        };
        // Too many rows, columns and a long multi-byte cell (cut on a boundary, not inside "é").
        let text = "aé,éééé,c,d,e\n".repeat(20);
        let t = parse(&text, "UTF-8", false, small, &cancel).unwrap();
        assert_eq!((t.rows(), t.columns), (5, 3));
        assert!(t.truncated);
        assert_eq!(t.cell(0, 1), "éé");
        // An unterminated quote makes one cell of the rest of the file: cut, and no panic.
        let unterminated = format!("a,b\n\"{}", "x".repeat(100_000));
        let t = table(&unterminated);
        assert!(t.cell(1, 0).len() <= MAX_CELL_BYTES);
        // A row of ten thousand columns, NULs, and nothing at all.
        let wide = vec!["x"; 10_000].join(",");
        assert_eq!(table(&wide).columns, MAX_COLUMNS);
        assert_eq!(table("a\0b,c\n").cell(0, 0), "a\0b");
        let empty = table("");
        assert_eq!((empty.rows(), empty.columns), (0, 0));
    }

    #[test]
    fn cancel_stops_the_parse() {
        let text = "a,b\n".repeat(10);
        assert!(
            parse(
                &text,
                "UTF-8",
                false,
                Limits::default(),
                &AtomicBool::new(true)
            )
            .is_none()
        );
    }

    #[test]
    fn widths_come_from_the_first_rows_and_are_clamped() {
        let long = "w".repeat(200);
        let t = table(&format!("a,{long}\nbbbbbbbb,c\n"));
        assert_eq!(&*t.widths, &[8, MAX_COLUMN_CHARS]);
    }

    #[test]
    fn only_delimited_names_are_accepted() {
        assert!(is_table_name("Data.CSV") && is_table_name("a.tsv"));
        assert!(!is_table_name("csv") && !is_table_name("a.txt"));
    }
}
