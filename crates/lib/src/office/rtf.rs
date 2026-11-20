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

//! Rich Text Format (X3 P2, spec §4.2): text, paragraphs, bold and italic, and tables.
//!
//! RTF is a stream of groups (`{...}`), control words (`\par`, `\b0`) and text. This reader keeps
//! a stack of character styles, drops destinations that are not body text (font and colour
//! tables, stylesheets, headers, pictures, `\*` extensions), decodes `\'hh` (Windows-1252) and
//! `\uN` escapes, and turns `\cell` / `\row` into a table.
//!
//! The input is hostile: group nesting is capped, every number is bounded, `\bin` skips at most
//! the bytes that exist, and the output obeys the caps in [`super`].

use super::{
    DocBlock, Document, MAX_BLOCKS, MAX_CELL_CHARS, MAX_COLUMNS, MAX_ROWS, MAX_TEXT_CHARS,
    OfficeError, Result, TextRun,
};

const FORMAT: &str = "RTF";
/// Deepest group nesting accepted.
const MAX_DEPTH: usize = 64;
/// Longest control word name read.
const MAX_WORD: usize = 32;
/// Most digits of a control word's number.
const MAX_DIGITS: usize = 10;

/// Groups whose first control word makes them something other than body text.
const DESTINATIONS: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "footnote",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "generator",
    "datastore",
    "themedata",
    "colorschememapping",
    "latentstyles",
    "xmlnstbl",
    "bkmkstart",
    "bkmkend",
    "nonshppict",
    "shpinst",
    "fldinst",
    "private",
    "pgptbl",
    "revtbl",
    "template",
    "mmathPr",
    "wgrffmtfilter",
    "protusertbl",
    "userprops",
    "falt",
    "panose",
];

/// The character style and what to do with text, per group.
#[derive(Clone, Copy)]
struct State {
    bold: bool,
    italic: bool,
    /// Text in this group is dropped.
    skip: bool,
    /// Characters that follow a `\uN` and are its fallback.
    uc: u8,
}

/// Reads an RTF document.
pub fn read(data: &[u8]) -> Result<Document> {
    let start = data
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(data.len());
    if !data
        .get(start..)
        .is_some_and(|rest| rest.starts_with(b"{\\rtf"))
    {
        return Err(OfficeError::Corrupt {
            format: FORMAT,
            why: "no {\\rtf header",
        });
    }
    let mut cursor = Cursor { data, at: start };
    let mut out = Builder::default();
    let mut stack: Vec<State> = Vec::new();
    let mut state = State {
        bold: false,
        italic: false,
        skip: false,
        uc: 1,
    };
    // Set right after `{`: the next control word may name a destination.
    let mut first = false;
    let mut skip_chars = 0usize;
    let mut high: Option<u16> = None;
    while let Some(byte) = cursor.peek() {
        if out.full {
            break;
        }
        cursor.bump();
        match byte {
            b'{' => {
                if stack.len() >= MAX_DEPTH {
                    return Err(OfficeError::Corrupt {
                        format: FORMAT,
                        why: "groups nested too deeply",
                    });
                }
                stack.push(state);
                first = true;
            }
            b'}' => {
                first = false;
                match stack.pop() {
                    Some(previous) => state = previous,
                    None => break,
                }
                if stack.is_empty() {
                    break;
                }
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let Some(next) = cursor.peek() else { break };
                if next.is_ascii_alphabetic() {
                    let word = cursor.word();
                    let param = cursor.param();
                    if cursor.peek() == Some(b' ') {
                        cursor.bump();
                    }
                    if first && DESTINATIONS.contains(&word.as_str()) {
                        state.skip = true;
                    }
                    first = false;
                    if word == "bin" {
                        let count = usize::try_from(param.unwrap_or(0)).unwrap_or(0);
                        cursor.at = cursor.at.saturating_add(count).min(data.len());
                        continue;
                    }
                    if !state.skip {
                        control(
                            &word,
                            param,
                            &mut state,
                            &mut out,
                            &mut skip_chars,
                            &mut high,
                        );
                    }
                } else {
                    cursor.bump();
                    let was_first = std::mem::take(&mut first);
                    match next {
                        b'*' => {
                            if was_first {
                                state.skip = true;
                            }
                        }
                        b'\'' => {
                            let value = cursor.hex_byte();
                            if !state.skip
                                && let Some(value) = value
                            {
                                out.char(cp1252(value), &state, &mut skip_chars);
                            }
                        }
                        b'\\' | b'{' | b'}' if !state.skip => {
                            out.char(char::from(next), &state, &mut skip_chars);
                        }
                        b'~' if !state.skip => out.char('\u{a0}', &state, &mut skip_chars),
                        b'_' if !state.skip => out.char('\u{2011}', &state, &mut skip_chars),
                        b'\r' | b'\n' if !state.skip => out.end_paragraph(),
                        _ => {}
                    }
                }
            }
            _ => {
                first = false;
                if !state.skip {
                    let ch = if byte < 0x80 {
                        char::from(byte)
                    } else {
                        cp1252(byte)
                    };
                    out.char(ch, &state, &mut skip_chars);
                }
            }
        }
    }
    Ok(out.finish())
}

/// Applies one control word outside a skipped group.
fn control(
    word: &str,
    param: Option<i64>,
    state: &mut State,
    out: &mut Builder,
    skip_chars: &mut usize,
    high: &mut Option<u16>,
) {
    let flag = param != Some(0);
    match word {
        "par" | "sect" | "page" => out.end_paragraph(),
        "line" => out.char('\n', state, skip_chars),
        "tab" => out.char('\t', state, skip_chars),
        "cell" => out.end_cell(),
        "row" => out.end_row(),
        "intbl" => out.in_table = true,
        "pard" => out.in_table = false,
        "b" => state.bold = flag,
        "i" => state.italic = flag,
        "plain" => {
            state.bold = false;
            state.italic = false;
        }
        "uc" => state.uc = u8::try_from(param.unwrap_or(1).clamp(0, 8)).unwrap_or(1),
        "u" => {
            let code = u16::try_from(param.unwrap_or(0).rem_euclid(65536)).unwrap_or(0xFFFD);
            let ch = match (high.take(), code) {
                (_, 0xD800..=0xDBFF) => {
                    *high = Some(code);
                    None
                }
                (Some(hi), 0xDC00..=0xDFFF) => char::decode_utf16([hi, code])
                    .next()
                    .and_then(std::result::Result::ok),
                _ => Some(char::from_u32(u32::from(code)).unwrap_or('\u{fffd}')),
            };
            if let Some(ch) = ch {
                out.raw_char(ch, state);
            }
            *skip_chars = usize::from(state.uc);
        }
        "emdash" => out.char('\u{2014}', state, skip_chars),
        "endash" => out.char('\u{2013}', state, skip_chars),
        "bullet" => out.char('\u{2022}', state, skip_chars),
        "lquote" => out.char('\u{2018}', state, skip_chars),
        "rquote" => out.char('\u{2019}', state, skip_chars),
        "ldblquote" => out.char('\u{201c}', state, skip_chars),
        "rdblquote" => out.char('\u{201d}', state, skip_chars),
        "emspace" | "enspace" | "qmspace" => out.char(' ', state, skip_chars),
        _ => {}
    }
}

/// A position in the input.
struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.data.get(self.at).copied()
    }

    fn bump(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    /// A control word's letters.
    fn word(&mut self) -> String {
        let mut word = String::new();
        while let Some(byte) = self.peek() {
            if !byte.is_ascii_alphabetic() || word.len() >= MAX_WORD {
                break;
            }
            word.push(char::from(byte));
            self.bump();
        }
        word
    }

    /// A control word's optional signed number.
    fn param(&mut self) -> Option<i64> {
        let negative = self.peek() == Some(b'-');
        let before = self.at;
        if negative {
            self.bump();
        }
        let mut value: i64 = 0;
        let mut digits = 0usize;
        while let Some(byte) = self.peek() {
            if !byte.is_ascii_digit() || digits >= MAX_DIGITS {
                break;
            }
            value = value
                .saturating_mul(10)
                .saturating_add(i64::from(byte.saturating_sub(b'0')));
            digits = digits.saturating_add(1);
            self.bump();
        }
        if digits == 0 {
            self.at = before;
            return None;
        }
        Some(if negative {
            value.saturating_neg()
        } else {
            value
        })
    }

    /// The two hex digits of `\'hh`.
    fn hex_byte(&mut self) -> Option<u8> {
        let hi = char::from(self.peek()?).to_digit(16)?;
        self.bump();
        let lo = char::from(self.peek()?).to_digit(16)?;
        self.bump();
        u8::try_from(hi.saturating_mul(16).saturating_add(lo)).ok()
    }
}

/// Windows-1252 to a character.
fn cp1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    match byte {
        0x80..=0x9f => HIGH
            .get(usize::from(byte.saturating_sub(0x80)))
            .copied()
            .unwrap_or('\u{fffd}'),
        _ => char::from(byte),
    }
}

/// Collects blocks within the caps.
#[derive(Default)]
struct Builder {
    doc: Document,
    chars: usize,
    runs: Vec<TextRun>,
    cell: String,
    cell_chars: usize,
    row: Vec<String>,
    rows: Vec<Vec<String>>,
    in_table: bool,
    /// A cap was reached: stop reading.
    full: bool,
}

impl Builder {
    /// A character of body text, unless it is the fallback of a `\uN`.
    fn char(&mut self, ch: char, state: &State, skip_chars: &mut usize) {
        if *skip_chars > 0 {
            *skip_chars = skip_chars.saturating_sub(1);
            return;
        }
        self.raw_char(ch, state);
    }

    fn raw_char(&mut self, ch: char, state: &State) {
        if ch.is_control() && ch != '\n' && ch != '\t' {
            return;
        }
        if self.chars >= MAX_TEXT_CHARS {
            self.doc.truncated = true;
            self.full = true;
            return;
        }
        self.chars = self.chars.saturating_add(1);
        if self.in_table {
            if self.cell_chars < MAX_CELL_CHARS {
                self.cell.push(ch);
                self.cell_chars = self.cell_chars.saturating_add(1);
            }
            return;
        }
        match self.runs.last_mut() {
            Some(run) if run.bold == state.bold && run.italic == state.italic => run.text.push(ch),
            _ => self.runs.push(TextRun {
                text: ch.to_string(),
                bold: state.bold,
                italic: state.italic,
            }),
        }
    }

    fn push(&mut self, block: DocBlock) {
        if self.doc.blocks.len() >= MAX_BLOCKS {
            self.doc.truncated = true;
            self.full = true;
            return;
        }
        self.doc.blocks.push(block);
    }

    fn flush_table(&mut self) {
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            self.push(DocBlock::Table(rows));
        }
    }

    /// Ends the paragraph in progress. Empty paragraphs are dropped.
    fn end_paragraph(&mut self) {
        if self.in_table {
            // A paragraph break inside a cell: a space keeps the words apart.
            if self.cell_chars > 0 && !self.cell.ends_with(' ') && self.cell_chars < MAX_CELL_CHARS
            {
                self.cell.push(' ');
                self.cell_chars = self.cell_chars.saturating_add(1);
            }
            return;
        }
        let runs = std::mem::take(&mut self.runs);
        if runs.iter().any(|run| !run.text.trim().is_empty()) {
            self.flush_table();
            self.push(DocBlock::Paragraph {
                heading: None,
                runs,
            });
        }
    }

    fn end_cell(&mut self) {
        // A cell whose paragraphs were not marked `\intbl`: take what was collected.
        for run in std::mem::take(&mut self.runs) {
            if self.cell_chars < MAX_CELL_CHARS {
                self.cell.push_str(&run.text);
                self.cell_chars = self.cell_chars.saturating_add(run.text.chars().count());
            }
        }
        let cell = std::mem::take(&mut self.cell);
        self.cell_chars = 0;
        if self.row.len() < MAX_COLUMNS {
            self.row.push(cell.trim().to_owned());
        }
    }

    fn end_row(&mut self) {
        let row = std::mem::take(&mut self.row);
        if self.rows.len() < MAX_ROWS {
            self.rows.push(row);
        } else {
            self.doc.truncated = true;
        }
    }

    fn finish(mut self) -> Document {
        self.in_table = false;
        if !self.row.is_empty() || !self.cell.is_empty() {
            self.end_cell();
            self.end_row();
        }
        self.end_paragraph();
        self.flush_table();
        self.doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(doc: &Document) -> Vec<String> {
        doc.blocks
            .iter()
            .map(|block| match block {
                DocBlock::Paragraph { runs, .. } => {
                    runs.iter().map(|run| run.text.as_str()).collect::<String>()
                }
                DocBlock::Table(rows) => format!("table {rows:?}"),
            })
            .collect()
    }

    #[test]
    fn text_styles_escapes_and_tables() {
        let rtf = br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\colortbl;\red0\green0\blue0;}
{\*\generator Word;}\pard Hello {\b bold\b0  text} {\i it}\par
Caf\'e9 \u8364?x \u-10179?\u-8704?y\par
\pard\intbl A\cell B\cell\row \pard\intbl C\cell D\cell\row \pard After\par}";
        let doc = read(rtf).unwrap();
        let text = lines(&doc);
        assert_eq!(text[0], "Hello bold text it");
        assert_eq!(text[1], "Café €x \u{1F600}y");
        assert_eq!(text[2], r#"table [["A", "B"], ["C", "D"]]"#);
        assert_eq!(text[3], "After");
        let DocBlock::Paragraph { runs, .. } = &doc.blocks[0] else {
            panic!("expected a paragraph")
        };
        assert!(runs.iter().any(|run| run.bold && run.text == "bold"));
        assert!(runs.iter().any(|run| run.italic && run.text == "it"));
    }

    #[test]
    fn hostile_input_is_an_error_or_bounded() {
        assert!(read(b"plain text").is_err());
        let deep = format!("{{\\rtf1{}", "{".repeat(1000));
        assert!(read(deep.as_bytes()).is_err());
        // \bin claims more bytes than exist; a huge number; an unterminated group.
        assert!(read(b"{\\rtf1 {\\pict\\bin99999999999 abc").is_ok());
        assert!(read(b"{\\rtf1 \\u99999999999999999999 \\b-").is_ok());
        let valid = br"{\rtf1 a\'4\u12 {\b x}\cell\row}";
        for cut in 0..=valid.len() {
            let _ = read(&valid[..cut]);
        }
    }
}
