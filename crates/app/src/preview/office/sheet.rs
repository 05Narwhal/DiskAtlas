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

//! Excel (xlsx) and OpenDocument (ods) spreadsheets into one P4 grid per sheet, with basic
//! number, percent and date formats.

use std::collections::HashMap;

use anyhow::{Result, bail};

use super::Sheet;
use super::package::{Ev, MAX_PART, Package, walk};
use crate::preview::table::{Limits, TableBuilder};

/// Most sheets shown.
const MAX_SHEETS: usize = 64;
/// Most shared strings kept.
const MAX_STRINGS: usize = 1_000_000;
/// Longest cell text kept while reading (the grid cuts it again).
const CELL_KEEP: usize = 512;
/// Most empty rows kept between two rows with content.
const MAX_GAP: usize = 10_000;

fn limits() -> Limits {
    Limits {
        rows: 200_000,
        columns: 256,
        cell_bytes: CELL_KEEP,
        cells: 4_000_000,
    }
}

fn keep(text: &str) -> String {
    let mut end = text.len().min(CELL_KEEP);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Rows in, a grid out. Empty rows wait until a row with content follows, so a sheet's
/// trailing blank rows (ODF repeats them a million times) never reach the grid.
struct Grid {
    builder: TableBuilder,
    pending: usize,
}

impl Grid {
    fn new() -> Self {
        Self {
            builder: TableBuilder::new(limits()),
            pending: 0,
        }
    }

    fn blank_rows(&mut self, count: usize) {
        self.pending = (self.pending + count).min(MAX_GAP);
    }

    /// Adds a row; false when the grid is full.
    fn row(&mut self, cells: &[String]) -> bool {
        let used = cells
            .iter()
            .rposition(|cell| !cell.is_empty())
            .map_or(0, |i| i + 1);
        if used == 0 {
            self.blank_rows(1);
            return true;
        }
        while self.pending > 0 {
            self.pending -= 1;
            if !self.builder.push_row(std::iter::empty()) {
                return false;
            }
        }
        self.builder
            .push_row(cells[..used].iter().map(String::as_str))
    }

    fn finish(self, name: String, truncated: bool) -> Sheet {
        Sheet {
            name,
            table: self.builder.finish(0, "", truncated),
        }
    }
}

/// A sheet from rows the engine already formatted (Excel 97): the same grid as xlsx, with the
/// same caps and the same handling of empty rows.
pub fn from_rows(name: &str, rows: &[Vec<String>], truncated: bool) -> Sheet {
    let mut grid = Grid::new();
    let mut full = false;
    for row in rows {
        if !grid.row(row) {
            full = true;
            break;
        }
    }
    grid.finish(name.to_owned(), truncated || full)
}

/// How a number cell is written.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    General,
    Fixed { decimals: usize, group: bool },
    Percent,
    Date,
    Time,
    DateTime,
}

fn builtin(id: u32) -> Format {
    match id {
        1 => Format::Fixed {
            decimals: 0,
            group: false,
        },
        2 => Format::Fixed {
            decimals: 2,
            group: false,
        },
        3 => Format::Fixed {
            decimals: 0,
            group: true,
        },
        4 => Format::Fixed {
            decimals: 2,
            group: true,
        },
        9 | 10 => Format::Percent,
        14..=17 => Format::Date,
        18..=21 | 45..=47 => Format::Time,
        22 => Format::DateTime,
        _ => Format::General,
    }
}

/// What a custom format code means, read loosely: quoted text, brackets and escapes are
/// skipped, then letters decide between date, time and number.
fn custom(code: &str) -> Format {
    let section = code.split(';').next().unwrap_or_default();
    let (mut plain, mut quoted, mut bracket) = (String::new(), false, false);
    let mut escaped = false;
    for c in section.chars() {
        match (c, quoted, bracket, escaped) {
            (_, _, _, true) => escaped = false,
            ('\\' | '_' | '*', false, false, _) => escaped = true,
            ('"', _, _, _) => quoted = !quoted,
            ('[', false, _, _) => bracket = true,
            (']', false, _, _) => bracket = false,
            (c, false, false, _) => plain.push(c.to_ascii_lowercase()),
            _ => {}
        }
    }
    let has = |set: &str| plain.chars().any(|c| set.contains(c));
    if has("yd") || (has("m") && !has("hs")) {
        return if has("hs") {
            Format::DateTime
        } else {
            Format::Date
        };
    }
    if has("hs") {
        return Format::Time;
    }
    if plain.contains('%') {
        return Format::Percent;
    }
    if plain.chars().all(|c| "0#?,. ".contains(c)) && plain.contains(['0', '#']) {
        let decimals = plain.split_once('.').map_or(0, |(_, after)| {
            after.chars().filter(|c| matches!(c, '0' | '#')).count()
        });
        return Format::Fixed {
            decimals: decimals.min(10),
            group: plain.contains(','),
        };
    }
    Format::General
}

/// A number the way Excel shows it with no format: up to 10 decimals, no trailing zeros.
fn general(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{value:.0}");
    }
    if value != 0.0 && (value.abs() >= 1e15 || value.abs() < 1e-9) {
        return format!("{value:e}");
    }
    let text = format!("{value:.10}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn grouped(text: &str) -> String {
    let (sign, digits) = text.strip_prefix('-').map_or(("", text), |d| ("-", d));
    let (whole, fraction) = digits.split_once('.').map_or((digits, ""), |(w, f)| (w, f));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// A year, month and day from days since 1970-01-01 (Hinnant's civil-from-days).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn format_number(value: f64, format: Format, date1904: bool) -> String {
    if !value.is_finite() {
        return String::new();
    }
    match format {
        Format::General => general(value),
        Format::Fixed { decimals, group } => {
            let text = format!("{value:.decimals$}");
            if group { grouped(&text) } else { text }
        }
        Format::Percent => {
            let text = format!("{:.2}", value * 100.0);
            format!("{}%", text.trim_end_matches('0').trim_end_matches('.'))
        }
        Format::Date | Format::Time | Format::DateTime => {
            let serial = if date1904 { value + 1462.0 } else { value };
            if !(0.0..2_958_466.0).contains(&serial) {
                return general(value);
            }
            let days = serial.floor();
            let seconds = ((serial - days) * 86_400.0).round() as i64;
            let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
            let (y, mo, d) = civil(days as i64 - 25_569);
            let time = format!("{h:02}:{m:02}:{s:02}");
            match format {
                Format::Time => time,
                Format::DateTime => format!("{y:04}-{mo:02}-{d:02} {time}"),
                _ if seconds != 0 && format != Format::Date => {
                    format!("{y:04}-{mo:02}-{d:02} {time}")
                }
                _ => format!("{y:04}-{mo:02}-{d:02}"),
            }
        }
    }
}

/// `B3` as a zero-based column (1), or `None` past the grid.
fn column_of(reference: &str) -> Option<usize> {
    let mut column = 0usize;
    let mut letters = 0;
    for c in reference.chars().take_while(char::is_ascii_alphabetic) {
        column = column * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1);
        letters += 1;
        if letters > 3 {
            return None;
        }
    }
    column.checked_sub(1).filter(|column| *column < 256)
}

fn set_cell(row: &mut Vec<String>, column: usize, text: String) {
    if row.len() <= column {
        row.resize(column + 1, String::new());
    }
    row[column] = text;
}

fn shared_strings(package: &mut Package) -> Vec<String> {
    let mut strings = Vec::new();
    let Ok(Some((bytes, _))) = package.read("xl/sharedStrings.xml", MAX_PART) else {
        return strings;
    };
    let (mut current, mut in_text, mut phonetic) = (String::new(), false, 0usize);
    let _ = walk(&bytes, |event| {
        match event {
            Ev::Start("si", _) => current.clear(),
            Ev::Start("rPh", _) => phonetic += 1,
            Ev::End("rPh") => phonetic = phonetic.saturating_sub(1),
            Ev::Start("t", _) => in_text = true,
            Ev::End("t") => in_text = false,
            Ev::Text(text) if in_text && phonetic == 0 && current.len() < CELL_KEEP => {
                current.push_str(text);
            }
            Ev::End("si") => strings.push(keep(&current)),
            _ => {}
        }
        Ok(strings.len() < MAX_STRINGS)
    });
    strings
}

/// The format of each cell style (`s="3"` is `result[3]`).
fn styles(package: &mut Package) -> Vec<Format> {
    let Ok(Some((bytes, _))) = package.read("xl/styles.xml", 4 * 1024 * 1024) else {
        return Vec::new();
    };
    let mut codes: HashMap<u32, Format> = HashMap::new();
    let (mut in_xfs, mut xfs) = (false, Vec::new());
    let _ = walk(&bytes, |event| {
        match event {
            Ev::Start("numFmt", attrs) => {
                if let (Some(id), Some(code)) = (
                    attrs.get("numFmtId").and_then(|id| id.parse().ok()),
                    attrs.get("formatCode"),
                ) && codes.len() < 1000
                {
                    codes.insert(id, custom(code));
                }
            }
            Ev::Start("cellXfs", _) => in_xfs = true,
            Ev::End("cellXfs") => in_xfs = false,
            Ev::Start("xf", attrs) if in_xfs && xfs.len() < 100_000 => {
                let id = attrs
                    .get("numFmtId")
                    .and_then(|id| id.parse().ok())
                    .unwrap_or(0);
                xfs.push(codes.get(&id).copied().unwrap_or_else(|| builtin(id)));
            }
            _ => {}
        }
        Ok(true)
    });
    xfs
}

pub fn xlsx(package: &mut Package) -> Result<Vec<Sheet>> {
    let (workbook, _) = package.xml("xl/workbook.xml")?;
    let rels = package.relationships("xl/workbook.xml");
    let (mut sheets, mut date1904) = (Vec::new(), false);
    walk(&workbook, |event| {
        match event {
            Ev::Start("workbookPr", attrs) => {
                date1904 = matches!(attrs.get("date1904"), Some("1" | "true"));
            }
            Ev::Start("sheet", attrs) if sheets.len() < MAX_SHEETS => {
                if let Some(part) = attrs.get("r:id").and_then(|id| rels.get(id)) {
                    sheets.push((
                        attrs.get("name").unwrap_or("Sheet").to_owned(),
                        part.clone(),
                    ));
                }
            }
            _ => {}
        }
        Ok(true)
    })?;
    if sheets.is_empty() {
        bail!("This workbook has no sheets.");
    }
    let strings = shared_strings(package);
    let formats = styles(package);

    let mut out = Vec::new();
    for (name, part) in sheets {
        let Some((bytes, truncated)) = package.read(&part, MAX_PART)? else {
            continue;
        };
        let mut grid = Grid::new();
        let (mut row, mut row_number) = (Vec::<String>::new(), 0usize);
        let (mut column, mut kind, mut style) = (0usize, String::new(), 0usize);
        let (mut value, mut in_value, mut full) = (String::new(), false, false);
        let result = walk(&bytes, |event| {
            match event {
                Ev::Start("row", attrs) => {
                    row.clear();
                    let number = attrs.get("r").and_then(|n| n.parse::<usize>().ok());
                    if let Some(number) = number.filter(|n| *n > row_number + 1) {
                        grid.blank_rows(number - row_number - 1);
                    }
                    row_number = number.unwrap_or(row_number + 1);
                }
                Ev::Start("c", attrs) => {
                    column = attrs.get("r").and_then(column_of).unwrap_or(row.len());
                    kind = attrs.get("t").unwrap_or("n").to_owned();
                    style = attrs.get("s").and_then(|s| s.parse().ok()).unwrap_or(0);
                    value.clear();
                }
                Ev::Start("v" | "t", _) => in_value = true,
                Ev::End("v" | "t") => in_value = false,
                Ev::Text(text) if in_value && value.len() < CELL_KEEP => value.push_str(text),
                Ev::End("c") if column < 256 && !value.is_empty() => {
                    let text = match kind.as_str() {
                        "s" => value
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| strings.get(i))
                            .cloned()
                            .unwrap_or_default(),
                        "b" => if value.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
                        "n" => value.trim().parse::<f64>().map_or_else(
                            |_| keep(&value),
                            |number| {
                                let format = formats.get(style).copied().unwrap_or(Format::General);
                                format_number(number, format, date1904)
                            },
                        ),
                        _ => keep(&value),
                    };
                    set_cell(&mut row, column, text);
                }
                Ev::End("row") => full = !grid.row(&row),
                _ => {}
            }
            Ok(!full)
        });
        if !truncated {
            result?;
        }
        out.push(grid.finish(name, truncated || full));
    }
    Ok(out)
}

pub fn ods(package: &mut Package) -> Result<Vec<Sheet>> {
    let (bytes, truncated) = package.xml("content.xml")?;
    let mut out: Vec<Sheet> = Vec::new();
    let mut grid: Option<(Grid, String)> = None;
    let (mut row, mut row_repeat) = (Vec::<String>::new(), 1usize);
    let (mut cell, mut cell_repeat, mut in_cell, mut in_text) =
        (String::new(), 1usize, false, false);
    let mut depth = 0usize;
    let mut full = false;
    let result = walk(&bytes, |event| {
        match event {
            Ev::Start("table", attrs) => {
                depth += 1;
                if depth == 1 && out.len() < MAX_SHEETS {
                    grid = Some((Grid::new(), attrs.get("name").unwrap_or("Sheet").to_owned()));
                }
            }
            Ev::End("table") => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some((grid, name)) = grid.take()
                {
                    out.push(grid.finish(name, false));
                }
            }
            Ev::Start("table-row", attrs) if depth == 1 => {
                row.clear();
                row_repeat = attrs
                    .get("number-rows-repeated")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
            }
            Ev::Start("table-cell" | "covered-table-cell", attrs) if depth == 1 => {
                in_cell = true;
                cell.clear();
                cell_repeat = attrs
                    .get("number-columns-repeated")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
                // A number or date whose paragraph is empty still has its value.
                if let Some(value) = attrs.get("value").or(attrs.get("date-value")) {
                    cell = keep(value);
                }
            }
            Ev::Start("p", _) if in_cell => {
                if in_text {
                    cell.push(' ');
                }
                in_text = true;
            }
            Ev::Text(text) if in_cell && in_text && cell.len() < CELL_KEEP => {
                if !cell.is_empty() && cell == text {
                    // The value attribute repeated by the paragraph.
                }
                cell.push_str(text);
            }
            Ev::End("table-cell" | "covered-table-cell") if depth == 1 => {
                in_cell = false;
                in_text = false;
                // Repeats of an empty cell only ever pad; those of content are capped.
                let repeat = if cell.is_empty() {
                    1
                } else {
                    cell_repeat.min(256)
                };
                for _ in 0..repeat {
                    if row.len() < 256 {
                        row.push(cell.clone());
                    }
                }
                if cell.is_empty() && cell_repeat > 1 {
                    let target = (row.len() + cell_repeat - 1).min(256);
                    row.resize(target, String::new());
                }
            }
            Ev::End("table-row") if depth == 1 => {
                if let Some((grid, _)) = &mut grid {
                    let repeat = row_repeat.min(if row.iter().all(String::is_empty) {
                        1
                    } else {
                        100
                    });
                    for _ in 0..repeat {
                        if !grid.row(&row) {
                            full = true;
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(!full)
    });
    if !truncated {
        result?;
    }
    if out.is_empty() {
        bail!("This spreadsheet has no sheets.");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::tests::package;
    use super::*;

    #[test]
    fn numbers_and_dates_read_like_a_spreadsheet() {
        assert_eq!(format_number(3.0, Format::General, false), "3");
        assert_eq!(format_number(0.1 + 0.2, Format::General, false), "0.3");
        assert_eq!(
            format_number(1234567.891, builtin(4), false),
            "1,234,567.89"
        );
        assert_eq!(format_number(0.256, Format::Percent, false), "25.6%");
        // 2024-02-29 is serial 45351; the half day is noon.
        assert_eq!(format_number(45351.0, Format::Date, false), "2024-02-29");
        assert_eq!(
            format_number(45351.5, Format::DateTime, false),
            "2024-02-29 12:00:00"
        );
        assert_eq!(custom("yyyy\\-mm\\-dd"), Format::Date);
        assert_eq!(
            custom("\"day\" 0.0"),
            Format::Fixed {
                decimals: 1,
                group: false
            }
        );
        assert_eq!(custom("[$-409]h:mm AM/PM"), Format::Time);
        assert_eq!(column_of("AB7"), Some(27));
        assert_eq!(column_of("ZZZZ1"), None);
    }

    #[test]
    fn xlsx_reads_strings_numbers_and_gaps() {
        let workbook = br#"<workbook><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let rels = br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let strings =
            br#"<sst><si><t>Name</t></si><si><r><t>Al</t></r><r><t>ice</t></r></si></sst>"#;
        let styles =
            br#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#;
        let sheet = br#"<worksheet><sheetData>
          <row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><v>2.5</v></c></row>
          <row r="4"><c r="A4" t="s"><v>1</v></c><c r="B4" s="1"><v>45351</v></c></row>
          </sheetData></worksheet>"#;
        let mut pkg = Package::open(package(&[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/sharedStrings.xml", strings),
            ("xl/styles.xml", styles),
            ("xl/worksheets/sheet1.xml", sheet),
        ]))
        .unwrap();
        let sheets = xlsx(&mut pkg).unwrap();
        let table = &sheets[0].table;
        assert_eq!(sheets[0].name, "Data");
        assert_eq!(table.rows(), 4, "two blank rows between the two rows");
        assert_eq!((table.cell(0, 0), table.cell(0, 2)), ("Name", "2.5"));
        assert_eq!(
            (table.cell(3, 0), table.cell(3, 1)),
            ("Alice", "2024-02-29")
        );
        assert_eq!(table.cell(1, 0), "");
    }

    #[test]
    fn ods_repeats_are_capped_and_trailing_blanks_dropped() {
        let content = br#"<office:document-content><office:body><office:spreadsheet>
          <table:table table:name="S1">
            <table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell table:number-columns-repeated="1000"/></table:table-row>
            <table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="1000"/></table:table-row>
          </table:table></office:spreadsheet></office:body></office:document-content>"#;
        let mut pkg = Package::open(package(&[("content.xml", content)])).unwrap();
        let sheets = ods(&mut pkg).unwrap();
        assert_eq!(sheets[0].table.rows(), 1);
        assert_eq!(sheets[0].table.cell(0, 0), "a");
    }
}
