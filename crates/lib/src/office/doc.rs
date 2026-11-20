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

//! Word 97-2003 (`.doc`) reader ([MS-DOC]): text and simple tables, no layout.
//!
//! The text of the main story is found through the FIB and the piece table in the CLX, then
//! split into paragraphs and table rows. Field instructions, picture anchors and other control
//! characters are dropped.

use super::cfb::{Cfb, le_u16, le_u32};
use super::{
    DocBlock, Document, MAX_BLOCKS, MAX_CELL_CHARS, MAX_COLUMNS, MAX_ROWS, MAX_TEXT_CHARS,
    OfficeError, Result, TextRun, clip,
};

const W_IDENT: u16 = 0xA5EC;
/// First nFib of Word 97.
const NFIB_WORD97: u16 = 0x00C1;
/// Index of the (fcClx, lcbClx) pair in FibRgFcLcb97.
const CLX_PAIR: usize = 33;

fn corrupt(why: &'static str) -> OfficeError {
    OfficeError::Corrupt {
        format: "Word",
        why,
    }
}

/// The Windows-1252 character for byte `b`.
pub(crate) fn cp1252(b: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022,
        0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&b) {
        let u = HIGH
            .get(usize::from(b.saturating_sub(0x80)))
            .copied()
            .unwrap_or(0xFFFD);
        char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}')
    } else {
        char::from(b)
    }
}

/// One piece of the piece table: where its characters live in the WordDocument stream.
struct Piece {
    cp_start: u32,
    cp_end: u32,
    /// Byte offset in the WordDocument stream.
    offset: usize,
    compressed: bool,
}

/// Turns the text characters into blocks.
struct Builder {
    doc: Document,
    chars: usize,
    cur: String,
    row: Vec<String>,
    rows: Vec<Vec<String>>,
    /// The previous significant character was a cell mark with no text since.
    after_cell: bool,
    /// Field nesting: true while in the instruction part.
    fields: Vec<bool>,
    in_instruction: usize,
    done: bool,
}

impl Builder {
    fn new() -> Self {
        Self {
            doc: Document::default(),
            chars: 0,
            cur: String::new(),
            row: Vec::new(),
            rows: Vec::new(),
            after_cell: false,
            fields: Vec::new(),
            in_instruction: 0,
            done: false,
        }
    }

    fn push_block(&mut self, block: DocBlock) {
        if self.doc.blocks.len() >= MAX_BLOCKS {
            self.doc.truncated = true;
            self.done = true;
        } else {
            self.doc.blocks.push(block);
        }
    }

    fn flush_table(&mut self) {
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            self.push_block(DocBlock::Table(rows));
        }
    }

    fn flush_paragraph(&mut self) {
        let text = std::mem::take(&mut self.cur);
        if !text.trim().is_empty() {
            self.push_block(DocBlock::Paragraph {
                heading: None,
                runs: vec![TextRun::plain(text)],
            });
        }
    }

    fn end_row(&mut self) {
        let row = std::mem::take(&mut self.row);
        if self.rows.len() >= MAX_ROWS {
            self.doc.truncated = true;
        } else {
            self.rows.push(row);
        }
    }

    fn cell_end(&mut self) {
        if self.cur.trim().is_empty() && self.after_cell && !self.row.is_empty() {
            // An empty cell paragraph right after a cell is the row-end mark.
            self.cur.clear();
            self.end_row();
            self.after_cell = false;
            return;
        }
        if self.cur.trim().is_empty() && self.after_cell {
            // Row end with nothing in the row: a stray mark.
            self.cur.clear();
            self.after_cell = false;
            return;
        }
        let text = std::mem::take(&mut self.cur);
        let text = clip(text.trim(), MAX_CELL_CHARS).to_string();
        if self.row.len() >= MAX_COLUMNS {
            self.doc.truncated = true;
        } else {
            self.row.push(text);
        }
        self.after_cell = true;
    }

    /// Feeds one character of the main story. Returns false when output is full.
    fn feed(&mut self, c: char) -> bool {
        if self.done {
            return false;
        }
        match c {
            '\u{13}' => {
                self.fields.push(true);
                self.in_instruction = self.in_instruction.saturating_add(1);
            }
            '\u{14}' => {
                if let Some(top) = self.fields.last_mut()
                    && *top
                {
                    *top = false;
                    self.in_instruction = self.in_instruction.saturating_sub(1);
                }
            }
            '\u{15}' => {
                if self.fields.pop() == Some(true) {
                    self.in_instruction = self.in_instruction.saturating_sub(1);
                }
            }
            '\r' => {
                if self.row.is_empty() {
                    self.flush_table();
                    self.flush_paragraph();
                } else {
                    // A further paragraph inside a table cell.
                    self.cur.push('\n');
                }
            }
            '\u{0C}' => {
                if self.row.is_empty() {
                    self.flush_table();
                    self.flush_paragraph();
                }
            }
            '\u{07}' => self.cell_end(),
            _ => {
                if self.in_instruction > 0 {
                    return true;
                }
                let out = match c {
                    '\t' => '\t',
                    '\u{0B}' => '\n',
                    '\u{1E}' => '-',
                    c if c < ' ' || c == '\u{FFFF}' || c == '\u{FFFE}' => return true,
                    c => c,
                };
                if self.chars >= MAX_TEXT_CHARS {
                    self.doc.truncated = true;
                    self.done = true;
                    return false;
                }
                self.chars = self.chars.saturating_add(1);
                self.cur.push(out);
                self.after_cell = false;
            }
        }
        !self.done
    }

    fn finish(mut self) -> Document {
        if !self.row.is_empty() {
            if !self.cur.trim().is_empty() {
                self.cell_end();
            }
            self.end_row();
        }
        self.flush_table();
        self.flush_paragraph();
        self.doc
    }
}

/// Parses the PlcPcd inside the CLX into pieces, clipped to the first `ccp_text` characters.
fn pieces(clx: &[u8], ccp_text: u32) -> Result<Vec<Piece>> {
    let mut pos = 0usize;
    let plc = loop {
        let kind = *clx.get(pos).ok_or(corrupt("no piece table"))?;
        match kind {
            1 => {
                let cb = usize::from(
                    le_u16(clx, pos.saturating_add(1)).ok_or(corrupt("truncated CLX"))?,
                );
                pos = pos
                    .checked_add(3)
                    .and_then(|p| p.checked_add(cb))
                    .ok_or(corrupt("bad CLX"))?;
            }
            2 => {
                let lcb = usize::try_from(
                    le_u32(clx, pos.saturating_add(1)).ok_or(corrupt("truncated CLX"))?,
                )
                .map_err(|_| corrupt("bad piece table size"))?;
                let start = pos.saturating_add(5);
                let end = start
                    .checked_add(lcb)
                    .ok_or(corrupt("bad piece table size"))?;
                break clx
                    .get(start..end)
                    .ok_or(corrupt("piece table past the CLX"))?;
            }
            _ => return Err(corrupt("bad CLX entry")),
        }
    };
    let n = plc
        .len()
        .checked_sub(4)
        .map(|v| v / 12)
        .ok_or(corrupt("piece table too short"))?;
    let mut out = Vec::with_capacity(n.min(1 << 16));
    for i in 0..n {
        let cp_start = le_u32(plc, i.saturating_mul(4)).ok_or(corrupt("truncated piece table"))?;
        let cp_end = le_u32(plc, i.saturating_add(1).saturating_mul(4))
            .ok_or(corrupt("truncated piece table"))?;
        if cp_end < cp_start {
            return Err(corrupt("piece table out of order"));
        }
        if cp_start >= ccp_text {
            break;
        }
        let pcd = n
            .saturating_add(1)
            .saturating_mul(4)
            .saturating_add(i.saturating_mul(8));
        let fc = le_u32(plc, pcd.saturating_add(2)).ok_or(corrupt("truncated piece table"))?;
        let compressed = fc & 0x4000_0000 != 0;
        let raw = usize::try_from(fc & 0x3FFF_FFFF).map_err(|_| corrupt("bad piece offset"))?;
        out.push(Piece {
            cp_start,
            cp_end: cp_end.min(ccp_text),
            offset: if compressed { raw >> 1 } else { raw },
            compressed,
        });
    }
    Ok(out)
}

/// Reads a Word 97-2003 document.
pub fn read(data: &[u8]) -> Result<Document> {
    let cfb = Cfb::open(data)?;
    let wd = cfb
        .stream("WordDocument")?
        .ok_or(corrupt("no WordDocument stream"))?;
    if le_u16(&wd, 0) != Some(W_IDENT) {
        return Err(corrupt("bad FIB signature"));
    }
    let n_fib = le_u16(&wd, 2).ok_or(corrupt("truncated FIB"))?;
    if n_fib < NFIB_WORD97 {
        return Err(corrupt("older than Word 97"));
    }
    let flags = le_u16(&wd, 0x0A).ok_or(corrupt("truncated FIB"))?;
    if flags & 0x0100 != 0 {
        return Err(OfficeError::Encrypted("Word"));
    }
    let table_name = if flags & 0x0200 != 0 {
        "1Table"
    } else {
        "0Table"
    };

    let csw = usize::from(le_u16(&wd, 32).ok_or(corrupt("truncated FIB"))?);
    let cslw_at = csw.saturating_mul(2).saturating_add(34);
    let cslw = usize::from(le_u16(&wd, cslw_at).ok_or(corrupt("truncated FIB"))?);
    let lw = cslw_at.saturating_add(2);
    let ccp_text = le_u32(&wd, lw.saturating_add(12)).ok_or(corrupt("truncated FIB"))?;
    let cb_at = lw.saturating_add(cslw.saturating_mul(4));
    let cb_rg = usize::from(le_u16(&wd, cb_at).ok_or(corrupt("truncated FIB"))?);
    if cb_rg <= CLX_PAIR {
        return Err(corrupt("FIB has no piece table"));
    }
    let pair = cb_at.saturating_add(2 + CLX_PAIR * 8);
    let fc_clx = usize::try_from(le_u32(&wd, pair).ok_or(corrupt("truncated FIB"))?)
        .map_err(|_| corrupt("bad CLX offset"))?;
    let lcb_clx =
        usize::try_from(le_u32(&wd, pair.saturating_add(4)).ok_or(corrupt("truncated FIB"))?)
            .map_err(|_| corrupt("bad CLX size"))?;

    let table = cfb.stream(table_name)?.ok_or(corrupt("no table stream"))?;
    let clx_end = fc_clx.checked_add(lcb_clx).ok_or(corrupt("bad CLX"))?;
    let clx = table
        .get(fc_clx..clx_end)
        .ok_or(corrupt("CLX past the table stream"))?;
    let pieces = pieces(clx, ccp_text)?;

    let mut b = Builder::new();
    'outer: for p in &pieces {
        let count = usize::try_from(p.cp_end.saturating_sub(p.cp_start)).unwrap_or(0);
        let width = if p.compressed { 1 } else { 2 };
        let end = p.offset.saturating_add(count.saturating_mul(width));
        let Some(bytes) = wd.get(p.offset..end) else {
            // Damaged: the text runs past the stream. Keep what we have.
            break;
        };
        if p.compressed {
            for &byte in bytes {
                if !b.feed(cp1252(byte)) {
                    break 'outer;
                }
            }
        } else {
            let units = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c));
            for r in char::decode_utf16(units) {
                if !b.feed(r.unwrap_or('\u{FFFD}')) {
                    break 'outer;
                }
            }
        }
    }
    Ok(b.finish())
}

#[cfg(test)]
mod tests {
    use super::super::cfb::testutil::{build, hostile};
    use super::*;

    /// Builds a minimal Word file whose main story is `text` as one UTF-16 piece, or as one
    /// compressed piece when `compressed`.
    pub(crate) fn make_doc(text: &str, compressed: bool) -> Vec<u8> {
        let (body, n_chars): (Vec<u8>, u32) = if compressed {
            let b: Vec<u8> = text
                .chars()
                .map(|c| u8::try_from(u32::from(c)).unwrap())
                .collect();
            let n = u32::try_from(b.len()).unwrap();
            (b, n)
        } else {
            let u: Vec<u16> = text.encode_utf16().collect();
            let n = u32::try_from(u.len()).unwrap();
            (u.iter().flat_map(|x| x.to_le_bytes()).collect(), n)
        };
        let text_at = 0x400usize;
        let mut wd = vec![0u8; text_at];
        wd[0..2].copy_from_slice(&W_IDENT.to_le_bytes());
        wd[2..4].copy_from_slice(&0x00C1u16.to_le_bytes());
        wd[0x0A..0x0C].copy_from_slice(&0x0200u16.to_le_bytes()); // 1Table
        wd[32..34].copy_from_slice(&14u16.to_le_bytes());
        // cslw = 22 at 34 + 28 = 62
        wd[62..64].copy_from_slice(&22u16.to_le_bytes());
        // ccpText at 64 + 12
        wd[76..80].copy_from_slice(&n_chars.to_le_bytes());
        let cb_at = 64 + 22 * 4;
        wd[cb_at..cb_at + 2].copy_from_slice(&93u16.to_le_bytes());
        let pair = cb_at + 2 + 33 * 8;
        // CLX: Pcdt with one piece.
        let fc = if compressed {
            (u32::try_from(text_at).unwrap() * 2) | 0x4000_0000
        } else {
            u32::try_from(text_at).unwrap()
        };
        let mut plc = Vec::new();
        plc.extend_from_slice(&0u32.to_le_bytes());
        plc.extend_from_slice(&n_chars.to_le_bytes());
        plc.extend_from_slice(&[0, 0]);
        plc.extend_from_slice(&fc.to_le_bytes());
        plc.extend_from_slice(&[0, 0]);
        let mut clx = vec![2u8];
        clx.extend_from_slice(&u32::try_from(plc.len()).unwrap().to_le_bytes());
        clx.extend_from_slice(&plc);
        wd[pair..pair + 4].copy_from_slice(&0u32.to_le_bytes());
        wd[pair + 4..pair + 8].copy_from_slice(&u32::try_from(clx.len()).unwrap().to_le_bytes());
        wd.extend_from_slice(&body);
        build(&[("WordDocument", &wd), ("1Table", &clx)])
    }

    #[test]
    fn reads_paragraphs_fields_and_tables() {
        let text = "Title\rHello \u{13} HYPERLINK \"x\" \u{14}world\u{15}!\u{1}\rA\u{7}B\u{7}\u{7}C\u{7}D\u{7}\u{7}After\r";
        for compressed in [false, true] {
            let file = make_doc(text, compressed);
            let doc = read(&file).unwrap();
            assert!(!doc.truncated);
            let p = |s: &str| DocBlock::Paragraph {
                heading: None,
                runs: vec![TextRun::plain(s)],
            };
            assert_eq!(
                doc.blocks,
                vec![
                    p("Title"),
                    p("Hello world!"),
                    DocBlock::Table(vec![
                        vec!["A".into(), "B".into()],
                        vec!["C".into(), "D".into()]
                    ]),
                    p("After"),
                ]
            );
        }
    }

    #[test]
    fn encrypted_and_wrong_files_are_errors() {
        let mut file = make_doc("x\r", true);
        // The WordDocument stream is small, so it lives in the mini stream; find the flags by
        // rebuilding with the encrypted bit set instead.
        file.truncate(100);
        assert!(read(&file).is_err());
        assert!(read(b"not an office file at all").is_err());
        let src = make_doc("x\r", true);
        let cfb = Cfb::open(&src).unwrap();
        let mut wd = cfb.stream("WordDocument").unwrap().unwrap();
        wd[0x0A] |= 0x01;
        wd[0x0B] |= 0x01;
        let tbl = cfb.stream("1Table").unwrap().unwrap();
        let enc = build(&[("WordDocument", &wd), ("1Table", &tbl)]);
        assert_eq!(read(&enc), Err(OfficeError::Encrypted("Word")));
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let file = make_doc("Hello\u{13}x\u{14}y\u{15}\rA\u{7}\u{7}Z\r", false);
        hostile(&file, |d| {
            let _ = read(d);
        });
    }
}
