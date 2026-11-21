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

//! Excel 97-2003 (`.xls`, BIFF8) reader ([MS-XLS]): the cell values of every worksheet as
//! formatted text. Formulas show their cached result; no formulas are evaluated.

use std::collections::HashMap;

use super::cfb::{Cfb, le_u16, le_u32};
use super::{
    MAX_CELL_CHARS, MAX_COLUMNS, MAX_ROWS, MAX_SHEETS, OfficeError, Result, SheetData, Workbook,
    clip,
};

/// Most cells collected, and most grid slots laid out, for one workbook.
const MAX_CELLS: usize = 4_000_000;
/// Most shared strings kept.
const MAX_SST_STRINGS: usize = 2_000_000;
/// Most XF and FORMAT records kept.
const MAX_FORMATS: usize = 65_536;

const R_BOF: u16 = 0x0809;
const R_EOF: u16 = 0x000A;
const R_BOUNDSHEET: u16 = 0x0085;
const R_SST: u16 = 0x00FC;
const R_CONTINUE: u16 = 0x003C;
const R_XF: u16 = 0x00E0;
const R_FORMAT: u16 = 0x041E;
const R_DATEMODE: u16 = 0x0022;
const R_FILEPASS: u16 = 0x002F;
const R_LABELSST: u16 = 0x00FD;
const R_LABEL: u16 = 0x0204;
const R_NUMBER: u16 = 0x0203;
const R_RK: u16 = 0x027E;
const R_MULRK: u16 = 0x00BD;
const R_BOOLERR: u16 = 0x0205;
const R_FORMULA: u16 = 0x0006;
const R_STRING: u16 = 0x0207;

fn corrupt(why: &'static str) -> OfficeError {
    OfficeError::Corrupt {
        format: "Excel",
        why,
    }
}

/// Iterates BIFF records: `(type, body)`. Stops at a truncated record.
struct Records<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Records<'a> {
    type Item = (u16, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let ty = le_u16(self.data, self.pos)?;
        let len = usize::from(le_u16(self.data, self.pos.checked_add(2)?)?);
        let start = self.pos.checked_add(4)?;
        let end = start.checked_add(len)?;
        let body = self.data.get(start..end)?;
        self.pos = end;
        Some((ty, body))
    }
}

/// A read position over one or more record bodies; strings continue into the next body.
struct Cursor<'s, 'a> {
    segs: &'s [&'a [u8]],
    seg: usize,
    pos: usize,
}

impl<'s, 'a> Cursor<'s, 'a> {
    fn new(segs: &'s [&'a [u8]]) -> Self {
        Self {
            segs,
            seg: 0,
            pos: 0,
        }
    }

    /// Moves past exhausted segments; false when no byte is left.
    fn normalize(&mut self) -> bool {
        while let Some(s) = self.segs.get(self.seg) {
            if self.pos < s.len() {
                return true;
            }
            self.seg = self.seg.saturating_add(1);
            self.pos = 0;
        }
        false
    }

    fn u8(&mut self) -> Option<u8> {
        if !self.normalize() {
            return None;
        }
        let b = self.segs.get(self.seg)?.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        Some(b)
    }

    fn u16(&mut self) -> Option<u16> {
        let lo = self.u8()?;
        let hi = self.u8()?;
        Some(u16::from_le_bytes([lo, hi]))
    }

    fn u32(&mut self) -> Option<u32> {
        let lo = self.u16()?;
        let hi = self.u16()?;
        Some(u32::from(lo) | (u32::from(hi) << 16))
    }

    /// Skips `n` bytes across segments (no flag bytes). False when the data ran out.
    fn skip(&mut self, mut n: usize) -> bool {
        while n > 0 {
            let Some(s) = self.segs.get(self.seg) else {
                return false;
            };
            let avail = s.len().saturating_sub(self.pos);
            let take = n.min(avail);
            self.pos = self.pos.saturating_add(take);
            n = n.saturating_sub(take);
            if n > 0 {
                self.seg = self.seg.saturating_add(1);
                self.pos = 0;
            }
        }
        true
    }
}

/// Reads an XLUnicodeString (`short` false, u16 length) or ShortXLUnicodeString (u8 length)
/// from the cursor, following the continuation rule of the SST: when the characters run past
/// the end of a segment, the next segment starts with a fresh flags byte. The text is cut to
/// `MAX_CELL_CHARS` characters; the rest is skipped. `None` when the data ran out before the
/// header was read.
fn read_string(cur: &mut Cursor<'_, '_>, short: bool, units: &mut Vec<u16>) -> Option<String> {
    let cch = if short {
        usize::from(cur.u8()?)
    } else {
        usize::from(cur.u16()?)
    };
    let flags = cur.u8()?;
    let crun = if flags & 0x08 != 0 {
        usize::from(cur.u16()?)
    } else {
        0
    };
    let cb_ext = if flags & 0x04 != 0 {
        usize::try_from(cur.u32()?).unwrap_or(usize::MAX)
    } else {
        0
    };
    let mut wide = flags & 0x01 != 0;
    let mut left = cch;
    let unit_cap = MAX_CELL_CHARS.saturating_mul(2);
    units.clear();
    while left > 0 {
        if !cur.normalize() {
            break;
        }
        let Some(s) = cur.segs.get(cur.seg) else {
            break;
        };
        let width = if wide { 2 } else { 1 };
        let avail = s.len().saturating_sub(cur.pos);
        let can = left.min(avail.checked_div(width).unwrap_or(0));
        if can > 0 {
            let take = can.saturating_mul(width);
            let chunk = s
                .get(cur.pos..cur.pos.saturating_add(take))
                .unwrap_or_default();
            if units.len() < unit_cap {
                if wide {
                    units.extend(
                        chunk
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_le_bytes(*c))
                            .take(unit_cap.saturating_sub(units.len())),
                    );
                } else {
                    units.extend(
                        chunk
                            .iter()
                            .map(|&b| u16::from(b))
                            .take(unit_cap.saturating_sub(units.len())),
                    );
                }
            }
            cur.pos = cur.pos.saturating_add(take);
            left = left.saturating_sub(can);
        }
        if left > 0 {
            // The segment ended mid-string: the next one begins with a new flags byte.
            cur.seg = cur.seg.saturating_add(1);
            cur.pos = 0;
            let Some(f) = cur.u8() else { break };
            wide = f & 0x01 != 0;
        }
    }
    cur.skip(crun.saturating_mul(4).saturating_add(cb_ext));
    let text: String = char::decode_utf16(units.iter().copied())
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .take(MAX_CELL_CHARS)
        .collect();
    Some(text)
}

/// Reads one single-record string (LABEL, STRING, FORMAT, BoundSheet).
fn record_string(body: &[u8], offset: usize, short: bool) -> Option<String> {
    let seg = body.get(offset..)?;
    let segs = [seg];
    let mut cur = Cursor::new(&segs);
    read_string(&mut cur, short, &mut Vec::new())
}

/// Parses the SST (its first record's body after the 8-byte counts, and the CONTINUEs).
fn read_sst(segs: &[&[u8]], claimed: u32) -> Vec<String> {
    let max = usize::try_from(claimed)
        .unwrap_or(usize::MAX)
        .min(MAX_SST_STRINGS);
    let mut out = Vec::new();
    let mut cur = Cursor::new(segs);
    let mut units = Vec::new();
    while out.len() < max {
        match read_string(&mut cur, false, &mut units) {
            Some(s) => out.push(s),
            None => break,
        }
    }
    out
}

/// Whether a custom number format string shows a date or time.
fn format_is_date(fmt: &str) -> bool {
    let mut chars = fmt.chars();
    let mut in_quote = false;
    let mut in_bracket = false;
    while let Some(c) = chars.next() {
        if in_quote {
            in_quote = c != '"';
            continue;
        }
        if in_bracket {
            in_bracket = c != ']';
            continue;
        }
        match c {
            '"' => in_quote = true,
            '[' => in_bracket = true,
            '\\' | '_' | '*' => {
                chars.next();
            }
            'y' | 'Y' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' | 'm' | 'M' => return true,
            _ => {}
        }
    }
    false
}

fn builtin_is_date(id: u16) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

/// Days from 1970-01-01 to a civil date count helper: converts days since 1970-01-01 to
/// (year, month, day).
#[allow(clippy::arithmetic_side_effects)] // the day count comes from a range-checked serial
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[allow(clippy::cast_possible_truncation)]
fn f64_to_i64(v: f64) -> i64 {
    v as i64
}

/// Renders a date serial as `YYYY-MM-DD`, `YYYY-MM-DD HH:MM:SS`, or `HH:MM:SS` for a time of
/// day alone. `None` for serials outside year 1900 to 9999.
#[allow(clippy::arithmetic_side_effects)] // the serial is range-checked below: bounded calendar math
fn format_date(serial: f64, date1904: bool) -> Option<String> {
    if !serial.is_finite() || !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let mut days = f64_to_i64(serial.floor());
    let mut secs = f64_to_i64(((serial - serial.floor()) * 86_400.0).round());
    if secs >= 86_400 {
        secs -= 86_400;
        days += 1;
    }
    let (h, mi, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    // Days since 1970-01-01.
    let unix_days = if date1904 {
        // Serial 0 is 1904-01-01.
        days - 24_107
    } else if days < 61 {
        // Serials 1 to 59 are 1900-01-01 to 1900-02-28; 60 is Excel's fictitious 1900-02-29.
        days - 25_568
    } else {
        days - 25_569
    };
    if days == 0 && secs > 0 {
        return Some(format!("{h:02}:{mi:02}:{s:02}"));
    }
    let (y, m, d) = civil_from_days(unix_days);
    if secs == 0 {
        Some(format!("{y:04}-{m:02}-{d:02}"))
    } else {
        Some(format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}"))
    }
}

/// Excel's "General" format: integers without decimals, otherwise up to 15 significant digits
/// without trailing zeros.
fn format_general(v: f64) -> String {
    if !v.is_finite() {
        return "#NUM!".to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    let sci = format!("{:.14e}", v.abs());
    let Some((mant, exp)) = sci.split_once('e') else {
        return sci;
    };
    let exp: i32 = exp.parse().unwrap_or(0);
    let mut digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let sign = if v < 0.0 { "-" } else { "" };
    if !(-10..15).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let sign_e = if exp < 0 { '-' } else { '+' };
        return if rest.is_empty() {
            format!("{sign}{first}E{sign_e}{:02}", exp.abs())
        } else {
            format!("{sign}{first}.{rest}E{sign_e}{:02}", exp.abs())
        };
    }
    if exp >= 0 {
        let int_len = usize::try_from(exp).unwrap_or(0).saturating_add(1);
        if digits.len() <= int_len {
            let zeros = int_len.saturating_sub(digits.len());
            format!("{sign}{digits}{}", "0".repeat(zeros))
        } else {
            let (int, frac) = digits.split_at(int_len);
            format!("{sign}{int}.{frac}")
        }
    } else {
        let zeros = usize::try_from(exp.saturating_neg().saturating_sub(1)).unwrap_or(0);
        format!("{sign}0.{}{digits}", "0".repeat(zeros))
    }
}

fn error_text(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        0x2B => "#GETTING_DATA",
        _ => "#ERR",
    }
}

fn rk_value(rk: u32) -> f64 {
    let v = if rk & 0x02 != 0 {
        // Reinterpret as signed, then arithmetic shift.
        f64::from(i32::from_le_bytes(rk.to_le_bytes()) >> 2)
    } else {
        f64::from_bits(u64::from(rk & 0xFFFF_FFFC) << 32)
    };
    if rk & 0x01 != 0 { v / 100.0 } else { v }
}

struct Sheet {
    name: String,
    offset: usize,
}

struct Globals {
    date1904: bool,
    sheets: Vec<Sheet>,
    sst: Vec<String>,
    xf_date: Vec<bool>,
}

fn read_globals(data: &[u8]) -> Result<Globals> {
    let mut it = Records { data, pos: 0 }.peekable();
    match it.next() {
        Some((R_BOF, body)) => {
            if le_u16(body, 0) != Some(0x0600) {
                return Err(corrupt("older than Excel 97"));
            }
        }
        _ => return Err(corrupt("not a BIFF workbook")),
    }
    let mut g = Globals {
        date1904: false,
        sheets: Vec::new(),
        sst: Vec::new(),
        xf_date: Vec::new(),
    };
    let mut formats: HashMap<u16, bool> = HashMap::new();
    let mut xf_ids: Vec<u16> = Vec::new();
    while let Some((ty, body)) = it.next() {
        match ty {
            R_EOF => break,
            R_FILEPASS => return Err(OfficeError::Encrypted("Excel")),
            R_DATEMODE => g.date1904 = le_u16(body, 0) == Some(1),
            R_FORMAT => {
                if formats.len() < MAX_FORMATS
                    && let (Some(id), Some(s)) = (le_u16(body, 0), record_string(body, 2, false))
                {
                    formats.insert(id, format_is_date(&s));
                }
            }
            R_XF => {
                if xf_ids.len() < MAX_FORMATS {
                    xf_ids.push(le_u16(body, 2).unwrap_or(0));
                }
            }
            R_BOUNDSHEET => {
                let (Some(off), Some(kind)) = (le_u32(body, 0), body.get(5).copied()) else {
                    continue;
                };
                if kind == 0 && g.sheets.len() < MAX_SHEETS {
                    let name = record_string(body, 6, true).unwrap_or_default();
                    g.sheets.push(Sheet {
                        name,
                        offset: usize::try_from(off).unwrap_or(usize::MAX),
                    });
                }
            }
            R_SST => {
                let claimed = le_u32(body, 4).unwrap_or(0);
                let mut segs: Vec<&[u8]> = vec![body.get(8..).unwrap_or_default()];
                while let Some(&(R_CONTINUE, cont)) = it.peek() {
                    segs.push(cont);
                    it.next();
                }
                g.sst = read_sst(&segs, claimed);
            }
            _ => {}
        }
    }
    g.xf_date = xf_ids
        .iter()
        .map(|id| {
            formats
                .get(id)
                .copied()
                .unwrap_or_else(|| builtin_is_date(*id))
        })
        .collect();
    Ok(g)
}

/// Cells of one sheet before layout.
struct Cells {
    cells: Vec<(u32, u16, String)>,
    truncated: bool,
}

struct Collector<'g> {
    g: &'g Globals,
    out: Cells,
    budget: &'g mut usize,
}

impl Collector<'_> {
    fn put(&mut self, row: u16, col: u16, text: String) {
        if text.is_empty() {
            return;
        }
        if usize::from(col) >= MAX_COLUMNS || usize::from(row) >= MAX_ROWS {
            self.out.truncated = true;
            return;
        }
        if *self.budget == 0 {
            self.out.truncated = true;
            return;
        }
        *self.budget = self.budget.saturating_sub(1);
        let text = if text.chars().count() > MAX_CELL_CHARS {
            clip(&text, MAX_CELL_CHARS).to_string()
        } else {
            text
        };
        self.out.cells.push((u32::from(row), col, text));
    }

    fn number(&self, ixfe: u16, v: f64) -> String {
        let is_date = self
            .g
            .xf_date
            .get(usize::from(ixfe))
            .copied()
            .unwrap_or(false);
        if is_date && let Some(s) = format_date(v, self.g.date1904) {
            return s;
        }
        format_general(v)
    }
}

fn read_sheet(data: &[u8], offset: usize, g: &Globals, budget: &mut usize) -> Cells {
    let mut col = Collector {
        g,
        out: Cells {
            cells: Vec::new(),
            truncated: false,
        },
        budget,
    };
    let Some(rest) = data.get(offset..) else {
        return col.out;
    };
    let mut depth = 0usize;
    let mut pending: Option<(u16, u16)> = None;
    let mut units = Vec::new();
    for (ty, body) in (Records { data: rest, pos: 0 }) {
        match ty {
            R_BOF => depth = depth.saturating_add(1),
            R_EOF => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            _ if depth != 1 => {}
            R_LABELSST => {
                if let (Some(r), Some(c), Some(i)) =
                    (le_u16(body, 0), le_u16(body, 2), le_u32(body, 6))
                {
                    let s = usize::try_from(i).ok().and_then(|i| g.sst.get(i)).cloned();
                    if let Some(s) = s {
                        col.put(r, c, s);
                    }
                }
            }
            R_LABEL => {
                if let (Some(r), Some(c)) = (le_u16(body, 0), le_u16(body, 2)) {
                    let segs = [body.get(6..).unwrap_or_default()];
                    if let Some(s) = read_string(&mut Cursor::new(&segs), false, &mut units) {
                        col.put(r, c, s);
                    }
                }
            }
            R_NUMBER => {
                if let (Some(r), Some(c), Some(x), Some(b)) = (
                    le_u16(body, 0),
                    le_u16(body, 2),
                    le_u16(body, 4),
                    body.get(6..14),
                ) {
                    let v = f64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
                    let s = col.number(x, v);
                    col.put(r, c, s);
                }
            }
            R_RK => {
                if let (Some(r), Some(c), Some(x), Some(rk)) = (
                    le_u16(body, 0),
                    le_u16(body, 2),
                    le_u16(body, 4),
                    le_u32(body, 6),
                ) {
                    let s = col.number(x, rk_value(rk));
                    col.put(r, c, s);
                }
            }
            R_MULRK => {
                if let (Some(r), Some(first)) = (le_u16(body, 0), le_u16(body, 2)) {
                    let n = body.len().saturating_sub(6) / 6;
                    for i in 0..n {
                        let at = 4usize.saturating_add(i.saturating_mul(6));
                        let (Some(x), Some(rk)) =
                            (le_u16(body, at), le_u32(body, at.saturating_add(2)))
                        else {
                            break;
                        };
                        let Some(c) = u16::try_from(i).ok().and_then(|i| first.checked_add(i))
                        else {
                            break;
                        };
                        let s = col.number(x, rk_value(rk));
                        col.put(r, c, s);
                    }
                }
            }
            R_BOOLERR => {
                if let (Some(r), Some(c), Some(v), Some(e)) =
                    (le_u16(body, 0), le_u16(body, 2), body.get(6), body.get(7))
                {
                    let s = if *e == 0 {
                        if *v == 0 { "FALSE" } else { "TRUE" }.to_string()
                    } else {
                        error_text(*v).to_string()
                    };
                    col.put(r, c, s);
                }
            }
            R_FORMULA => {
                pending = None;
                if let (Some(r), Some(c), Some(x), Some(res)) = (
                    le_u16(body, 0),
                    le_u16(body, 2),
                    le_u16(body, 4),
                    body.get(6..14),
                ) {
                    if le_u16(res, 6) == Some(0xFFFF) {
                        match res.first().copied() {
                            Some(0) => pending = Some((r, c)),
                            Some(1) => {
                                let s = if res.get(2).copied().unwrap_or(0) == 0 {
                                    "FALSE"
                                } else {
                                    "TRUE"
                                };
                                col.put(r, c, s.to_string());
                            }
                            Some(2) => col.put(
                                r,
                                c,
                                error_text(res.get(2).copied().unwrap_or(0xFF)).to_string(),
                            ),
                            _ => {}
                        }
                    } else {
                        let v = f64::from_le_bytes(res.try_into().unwrap_or([0; 8]));
                        let s = col.number(x, v);
                        col.put(r, c, s);
                    }
                }
            }
            R_STRING => {
                if let Some((r, c)) = pending.take() {
                    let segs = [body];
                    if let Some(s) = read_string(&mut Cursor::new(&segs), false, &mut units) {
                        col.put(r, c, s);
                    }
                }
            }
            _ => {}
        }
    }
    col.out
}

/// Lays sorted cells out as rows, dropping trailing empties by construction.
fn layout(
    mut cells: Vec<(u32, u16, String)>,
    slots: &mut usize,
    truncated: &mut bool,
) -> Vec<Vec<String>> {
    cells.sort_by_key(|&(r, c, _)| (r, c));
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut iter = cells.into_iter().peekable();
    while let Some((r, c, text)) = iter.next() {
        if matches!(iter.peek(), Some((r2, c2, _)) if *r2 == r && *c2 == c) {
            continue; // a later record for the same cell wins
        }
        let (Ok(r), c) = (usize::try_from(r), usize::from(c)) else {
            continue;
        };
        if r >= MAX_ROWS || c >= MAX_COLUMNS {
            *truncated = true;
            continue;
        }
        if rows.len() <= r {
            rows.resize_with(r.saturating_add(1), Vec::new);
        }
        let Some(row) = rows.get_mut(r) else { continue };
        let need = c.saturating_add(1).saturating_sub(row.len());
        if need > *slots {
            *truncated = true;
            break;
        }
        *slots = slots.saturating_sub(need);
        if need > 0 {
            row.resize(c.saturating_add(1), String::new());
        }
        if let Some(slot) = row.get_mut(c) {
            *slot = text;
        }
    }
    rows
}

/// Reads an Excel 97-2003 workbook.
pub fn read(data: &[u8]) -> Result<Workbook> {
    let cfb = Cfb::open(data)?;
    let stream = match cfb.stream("Workbook")? {
        Some(s) => s,
        None => cfb.stream("Book")?.ok_or(corrupt("no workbook stream"))?,
    };
    let g = read_globals(&stream)?;
    let mut budget = MAX_CELLS;
    let mut slots = MAX_CELLS;
    let mut sheets = Vec::with_capacity(g.sheets.len());
    for s in &g.sheets {
        let mut cells = read_sheet(&stream, s.offset, &g, &mut budget);
        let rows = layout(
            std::mem::take(&mut cells.cells),
            &mut slots,
            &mut cells.truncated,
        );
        sheets.push(SheetData {
            name: clip(&s.name, MAX_CELL_CHARS).to_string(),
            rows,
            truncated: cells.truncated,
        });
    }
    Ok(Workbook { sheets })
}

#[cfg(test)]
mod tests {
    use super::super::cfb::testutil::{build, hostile};
    use super::*;

    fn rec(out: &mut Vec<u8>, ty: u16, body: &[u8]) {
        out.extend_from_slice(&ty.to_le_bytes());
        out.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
        out.extend_from_slice(body);
    }

    fn bof(out: &mut Vec<u8>, dt: u16) {
        let mut b = vec![0u8; 16];
        b[0..2].copy_from_slice(&0x0600u16.to_le_bytes());
        b[2..4].copy_from_slice(&dt.to_le_bytes());
        rec(out, R_BOF, &b);
    }

    fn cell_hdr(r: u16, c: u16, x: u16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&r.to_le_bytes());
        b.extend_from_slice(&c.to_le_bytes());
        b.extend_from_slice(&x.to_le_bytes());
        b
    }

    fn make_xls() -> Vec<u8> {
        // Globals: BOF, XF 0 (general), XF 1 (date, builtin 14), SST with a split string, one
        // sheet, EOF.
        let mut globals = Vec::new();
        bof(&mut globals, 0x0005);
        let mut xf0 = vec![0u8; 20];
        xf0[2..4].copy_from_slice(&0u16.to_le_bytes());
        rec(&mut globals, R_XF, &xf0);
        let mut xf1 = vec![0u8; 20];
        xf1[2..4].copy_from_slice(&14u16.to_le_bytes());
        rec(&mut globals, R_XF, &xf1);
        // SST: "Hello" then "Wor" + CONTINUE "ld" (wide in continuation) then "Z".
        let mut sst = Vec::new();
        sst.extend_from_slice(&3u32.to_le_bytes());
        sst.extend_from_slice(&3u32.to_le_bytes());
        sst.extend_from_slice(&5u16.to_le_bytes());
        sst.push(0);
        sst.extend_from_slice(b"Hello");
        sst.extend_from_slice(&5u16.to_le_bytes());
        sst.push(0);
        sst.extend_from_slice(b"Wor");
        rec(&mut globals, R_SST, &sst);
        let mut cont = vec![1u8]; // new flags byte: UTF-16
        cont.extend_from_slice(&u16::from(b'l').to_le_bytes());
        cont.extend_from_slice(&u16::from(b'd').to_le_bytes());
        // Third string: rich text with one run, then 'Z'.
        cont.extend_from_slice(&1u16.to_le_bytes());
        cont.push(0x08);
        cont.extend_from_slice(&1u16.to_le_bytes());
        cont.push(b'Z');
        cont.extend_from_slice(&[0, 0, 0, 0]);
        rec(&mut globals, R_CONTINUE, &cont);
        // BoundSheet8: lbPlyPos(4) hsState(1) dt(1) cch(1) flags(1) chars
        let mut bs2 = Vec::new();
        bs2.extend_from_slice(&0u32.to_le_bytes());
        bs2.push(0);
        bs2.push(0);
        bs2.push(5);
        bs2.push(0);
        bs2.extend_from_slice(b"Sheet");
        rec(&mut globals, R_BOUNDSHEET, &bs2);
        rec(&mut globals, R_EOF, &[]);
        let sheet_offset = globals.len();
        // Patch lbPlyPos: find the boundsheet body (last record before EOF = 4 header bytes).
        let at = globals.len() - 4 - bs2.len();
        globals[at..at + 4].copy_from_slice(&u32::try_from(sheet_offset).unwrap().to_le_bytes());

        let mut sheet = Vec::new();
        bof(&mut sheet, 0x0010);
        let mut lab = cell_hdr(0, 0, 0);
        lab.extend_from_slice(&0u32.to_le_bytes());
        rec(&mut sheet, R_LABELSST, &lab);
        let mut lab = cell_hdr(0, 1, 0);
        lab.extend_from_slice(&1u32.to_le_bytes());
        rec(&mut sheet, R_LABELSST, &lab);
        let mut num = cell_hdr(1, 0, 0);
        num.extend_from_slice(&1234.5f64.to_le_bytes());
        rec(&mut sheet, R_NUMBER, &num);
        let mut dt = cell_hdr(1, 2, 1);
        dt.extend_from_slice(&45000.0f64.to_le_bytes()); // 2023-03-15
        rec(&mut sheet, R_NUMBER, &dt);
        let mut rk = cell_hdr(3, 1, 0);
        rk.extend_from_slice(&((7u32 << 2) | 0x02).to_le_bytes());
        rec(&mut sheet, R_RK, &rk);
        let mut be = cell_hdr(4, 0, 0);
        be.extend_from_slice(&[0x07, 1]);
        rec(&mut sheet, R_BOOLERR, &be);
        let mut fm = cell_hdr(5, 0, 0);
        fm.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0xFF, 0xFF]);
        fm.extend_from_slice(&[0; 6]);
        rec(&mut sheet, R_FORMULA, &fm);
        let mut st = Vec::new();
        st.extend_from_slice(&2u16.to_le_bytes());
        st.push(0);
        st.extend_from_slice(b"ok");
        rec(&mut sheet, R_STRING, &st);
        rec(&mut sheet, R_EOF, &[]);

        let mut wb = globals;
        wb.extend_from_slice(&sheet);
        build(&[("Workbook", &wb)])
    }

    #[test]
    fn reads_cells_formats_and_split_strings() {
        let book = read(&make_xls()).unwrap();
        assert_eq!(book.sheets.len(), 1);
        let s = &book.sheets[0];
        assert_eq!(s.name, "Sheet");
        assert!(!s.truncated);
        assert_eq!(
            s.rows,
            vec![
                vec!["Hello".to_string(), "World".to_string()],
                vec![
                    "1234.5".to_string(),
                    String::new(),
                    "2023-03-15".to_string()
                ],
                vec![],
                vec![String::new(), "7".to_string()],
                vec!["#DIV/0!".to_string()],
                vec!["ok".to_string()],
            ]
        );
    }

    #[test]
    fn number_and_date_formatting() {
        assert_eq!(format_general(0.1 + 0.2), "0.3");
        assert_eq!(format_general(-12.0), "-12");
        assert_eq!(format_general(1e20), "1E+20");
        assert_eq!(format_general(0.000_001_5), "0.0000015");
        assert_eq!(
            format_date(45000.5, false).as_deref(),
            Some("2023-03-15 12:00:00")
        );
        assert_eq!(format_date(1.0, false).as_deref(), Some("1900-01-01"));
        assert_eq!(format_date(0.0, true).as_deref(), Some("1904-01-01"));
        assert!(format_is_date("yyyy-mm-dd") && !format_is_date("0.00 \"m\""));
    }

    /// Writes a sample file for a manual look in Quick Look: `DISK_ATLAS_SAMPLE_DIR=<dir> cargo test -p disk-atlas-lib write_sample -- --ignored`.
    #[test]
    #[ignore]
    fn write_sample() {
        if let Some(dir) = std::env::var_os("DISK_ATLAS_SAMPLE_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("sample.xls"), make_xls()).unwrap();
        }
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let file = make_xls();
        hostile(&file, |d| {
            let _ = read(d);
        });
        // Also corrupt the inner stream (the container hides most of it from the loop above).
        let cfb = Cfb::open(&file).unwrap();
        let wb = cfb.stream("Workbook").unwrap().unwrap();
        hostile(&wb, |d| {
            let _ = read(&build(&[("Workbook", d)]));
        });
    }
}
