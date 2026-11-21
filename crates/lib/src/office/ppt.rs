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

//! PowerPoint 97-2003 (`.ppt`) reader ([MS-PPT]): the text of each slide, title first.
//!
//! The "PowerPoint Document" stream is a tree of records with an 8-byte header. Slide text is
//! read from the SlideListWithText of the last DocumentContainer; when that holds no slides,
//! the Slide containers are searched for text atoms instead. Notes and masters are skipped.

use super::cfb::{Cfb, le_u32};
use super::doc::cp1252;
use super::{
    MAX_CELL_CHARS, MAX_SLIDES, MAX_TEXT_CHARS, OfficeError, Presentation, Result, SlideText, clip,
};

const R_DOCUMENT: u16 = 0x03E8;
const R_SLIDE: u16 = 0x03EE;
const R_SLWT: u16 = 0x0FF0;
const R_SLIDE_PERSIST: u16 = 0x03F3;
const R_TEXT_HEADER: u16 = 0x0F9F;
const R_TEXT_CHARS: u16 = 0x0FA0;
const R_TEXT_BYTES: u16 = 0x0FA8;
const ENCRYPTED_TOKEN: u32 = 0xF3D1_C4DF;
const MAX_DEPTH: usize = 16;
/// Most records visited in one file.
const MAX_RECORDS: usize = 2_000_000;
/// Most characters kept for one line.
const MAX_LINE_CHARS: usize = 4 * MAX_CELL_CHARS;

fn corrupt(why: &'static str) -> OfficeError {
    OfficeError::Corrupt {
        format: "PowerPoint",
        why,
    }
}

struct Rec<'a> {
    ver: u8,
    inst: u16,
    ty: u16,
    body: &'a [u8],
}

/// Iterates the records packed in `data`. A record whose length runs past the end is clipped
/// to what is left; a truncated header ends the iteration.
struct Records<'a> {
    data: &'a [u8],
}

impl<'a> Iterator for Records<'a> {
    type Item = Rec<'a>;

    fn next(&mut self) -> Option<Rec<'a>> {
        let head = self.data.get(..8)?;
        let ver_inst = u16::from_le_bytes([*head.first()?, *head.get(1)?]);
        let ty = u16::from_le_bytes([*head.get(2)?, *head.get(3)?]);
        let len = usize::try_from(le_u32(head, 4)?).unwrap_or(usize::MAX);
        let rest = self.data.get(8..)?;
        let take = len.min(rest.len());
        let (body, after) = rest.split_at(take);
        self.data = after;
        Some(Rec {
            ver: u8::try_from(ver_inst & 0x000F).unwrap_or(0),
            inst: ver_inst >> 4,
            ty,
            body,
        })
    }
}

/// Accumulates the text of one slide.
#[derive(Default)]
struct SlideBuilder {
    title: Option<String>,
    lines: Vec<String>,
    /// TextHeaderAtom type waiting for its text atom.
    kind: Option<u32>,
}

struct Budget {
    chars: usize,
    records: usize,
    truncated: bool,
}

impl SlideBuilder {
    fn header(&mut self, body: &[u8]) {
        self.kind = le_u32(body, 0);
    }

    /// Adds the text of one text atom. Paragraphs split on `\r` and on the vertical-tab line
    /// break; empty ones are dropped.
    fn text(&mut self, text: &str, budget: &mut Budget) {
        let is_title = matches!(self.kind.take(), Some(0 | 6));
        let mut title_parts: Vec<String> = Vec::new();
        for part in text.split(['\r', '\u{0B}', '\n']) {
            let cleaned: String = part
                .chars()
                .filter(|&c| c == '\t' || !c.is_control())
                .collect();
            let cleaned = cleaned.trim();
            if cleaned.is_empty() {
                continue;
            }
            let count = cleaned.chars().count().min(MAX_LINE_CHARS);
            if budget.chars < count {
                budget.truncated = true;
                return;
            }
            budget.chars = budget.chars.saturating_sub(count);
            let line = clip(cleaned, MAX_LINE_CHARS).to_string();
            if is_title && self.title.is_none() {
                title_parts.push(line);
            } else {
                self.lines.push(line);
            }
        }
        if !title_parts.is_empty() {
            self.title = Some(title_parts.join(" "));
        }
    }

    fn finish(self) -> SlideText {
        SlideText {
            title: self.title,
            lines: self.lines,
        }
    }
}

/// Handles one text-bearing atom for `slide`. Returns true when it was one.
fn text_atom(rec: &Rec<'_>, slide: &mut SlideBuilder, budget: &mut Budget) -> bool {
    match rec.ty {
        R_TEXT_HEADER => slide.header(rec.body),
        R_TEXT_CHARS => {
            let units = rec
                .body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c));
            let text: String = char::decode_utf16(units)
                .map(|r| r.unwrap_or('\u{FFFD}'))
                .collect();
            slide.text(&text, budget);
        }
        R_TEXT_BYTES => {
            let text: String = rec.body.iter().map(|&b| cp1252(b)).collect();
            slide.text(&text, budget);
        }
        _ => return false,
    }
    true
}

/// The slides of a SlideListWithText: each SlidePersistAtom starts a new slide.
fn slide_list(body: &[u8], budget: &mut Budget) -> Vec<SlideText> {
    let mut slides = Vec::new();
    let mut cur: Option<SlideBuilder> = None;
    for rec in (Records { data: body }) {
        budget.records = budget.records.saturating_add(1);
        if budget.records > MAX_RECORDS {
            budget.truncated = true;
            break;
        }
        if rec.ty == R_SLIDE_PERSIST {
            if let Some(done) = cur.take() {
                slides.push(done.finish());
            }
            if slides.len() >= MAX_SLIDES {
                budget.truncated = true;
                return slides;
            }
            cur = Some(SlideBuilder::default());
        } else {
            let slide = cur.get_or_insert_with(SlideBuilder::default);
            text_atom(&rec, slide, budget);
        }
        if budget.truncated {
            break;
        }
    }
    if let Some(done) = cur {
        slides.push(done.finish());
    }
    slides
}

/// Collects the text atoms below `body` (a Slide container) into `slide`.
fn collect_text(body: &[u8], depth: usize, slide: &mut SlideBuilder, budget: &mut Budget) {
    if depth > MAX_DEPTH {
        return;
    }
    for rec in (Records { data: body }) {
        budget.records = budget.records.saturating_add(1);
        if budget.records > MAX_RECORDS || budget.truncated {
            budget.truncated = true;
            return;
        }
        if rec.ver == 0x0F {
            collect_text(rec.body, depth.saturating_add(1), slide, budget);
        } else {
            text_atom(&rec, slide, budget);
        }
    }
}

/// Reads a PowerPoint 97-2003 presentation.
pub fn read(data: &[u8]) -> Result<Presentation> {
    let cfb = Cfb::open(data)?;
    if cfb.stream("EncryptedSummary")?.is_some() {
        return Err(OfficeError::Encrypted("PowerPoint"));
    }
    for name in ["Current User", "CurrentUser"] {
        if let Some(cu) = cfb.stream(name)?
            && le_u32(&cu, 4) == Some(ENCRYPTED_TOKEN)
        {
            return Err(OfficeError::Encrypted("PowerPoint"));
        }
    }
    let stream = cfb
        .stream("PowerPoint Document")?
        .ok_or(corrupt("no PowerPoint Document stream"))?;

    let mut budget = Budget {
        chars: MAX_TEXT_CHARS,
        records: 0,
        truncated: false,
    };
    // The last DocumentContainer is the newest when a file was saved incrementally.
    let mut document: Option<&[u8]> = None;
    let mut slide_containers: Vec<&[u8]> = Vec::new();
    for rec in (Records { data: &stream }) {
        budget.records = budget.records.saturating_add(1);
        if budget.records > MAX_RECORDS {
            budget.truncated = true;
            break;
        }
        match rec.ty {
            R_DOCUMENT => document = Some(rec.body),
            R_SLIDE => slide_containers.push(rec.body),
            _ => {}
        }
    }
    let mut slides = Vec::new();
    if let Some(doc) = document {
        for rec in (Records { data: doc }) {
            if rec.ty == R_SLWT && rec.inst == 0 {
                slides = slide_list(rec.body, &mut budget);
                break;
            }
        }
    }
    if slides.is_empty() {
        for body in slide_containers {
            if slides.len() >= MAX_SLIDES {
                budget.truncated = true;
                break;
            }
            let mut slide = SlideBuilder::default();
            collect_text(body, 0, &mut slide, &mut budget);
            slides.push(slide.finish());
            if budget.truncated {
                break;
            }
        }
    }
    Ok(Presentation {
        slides,
        truncated: budget.truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::super::cfb::testutil::{build, hostile};
    use super::*;

    fn rec(out: &mut Vec<u8>, ver: u8, inst: u16, ty: u16, body: &[u8]) {
        let vi = u16::from(ver) | (inst << 4);
        out.extend_from_slice(&vi.to_le_bytes());
        out.extend_from_slice(&ty.to_le_bytes());
        out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        out.extend_from_slice(body);
    }

    fn make_ppt(encrypted: bool) -> Vec<u8> {
        let mut slwt = Vec::new();
        for (title, body) in [
            ("First slide", "Point one\rPoint two"),
            ("Second", "Only point"),
        ] {
            rec(&mut slwt, 0, 0, R_SLIDE_PERSIST, &[0; 20]);
            rec(&mut slwt, 0, 0, R_TEXT_HEADER, &0u32.to_le_bytes());
            let u: Vec<u8> = title.encode_utf16().flat_map(|x| x.to_le_bytes()).collect();
            rec(&mut slwt, 0, 0, R_TEXT_CHARS, &u);
            rec(&mut slwt, 0, 0, R_TEXT_HEADER, &1u32.to_le_bytes());
            rec(&mut slwt, 0, 0, R_TEXT_BYTES, body.as_bytes());
        }
        let mut doc = Vec::new();
        rec(&mut doc, 0xF, 0, R_SLWT, &slwt);
        let mut stream = Vec::new();
        rec(&mut stream, 0xF, 0, R_DOCUMENT, &doc);
        let mut cu = vec![0u8; 20];
        let token = if encrypted {
            ENCRYPTED_TOKEN
        } else {
            0xE391_C05F
        };
        cu[4..8].copy_from_slice(&token.to_le_bytes());
        build(&[("PowerPoint Document", &stream), ("Current User", &cu)])
    }

    #[test]
    fn reads_titles_and_lines() {
        let p = read(&make_ppt(false)).unwrap();
        assert!(!p.truncated);
        assert_eq!(p.slides.len(), 2);
        assert_eq!(p.slides[0].title.as_deref(), Some("First slide"));
        assert_eq!(p.slides[0].lines, ["Point one", "Point two"]);
        assert_eq!(p.slides[1].title.as_deref(), Some("Second"));
        assert_eq!(
            read(&make_ppt(true)),
            Err(OfficeError::Encrypted("PowerPoint"))
        );
    }

    #[test]
    fn falls_back_to_slide_containers() {
        let mut slide = Vec::new();
        let mut tb = Vec::new();
        rec(&mut tb, 0, 0, R_TEXT_BYTES, b"Loose text");
        rec(&mut slide, 0xF, 0, 0xF00D, &tb);
        let mut stream = Vec::new();
        rec(&mut stream, 0xF, 0, R_SLIDE, &slide);
        let file = build(&[("PowerPoint Document", &stream)]);
        let p = read(&file).unwrap();
        assert_eq!(p.slides.len(), 1);
        assert_eq!(p.slides[0].lines, ["Loose text"]);
    }

    /// Writes a sample file for a manual look in Quick Look: `DISK_ATLAS_SAMPLE_DIR=<dir> cargo test -p disk-atlas-lib write_sample -- --ignored`.
    #[test]
    #[ignore]
    fn write_sample() {
        if let Some(dir) = std::env::var_os("DISK_ATLAS_SAMPLE_DIR") {
            std::fs::write(
                std::path::Path::new(&dir).join("sample.ppt"),
                make_ppt(false),
            )
            .unwrap();
        }
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let file = make_ppt(false);
        hostile(&file, |d| {
            let _ = read(d);
        });
        let cfb = Cfb::open(&file).unwrap();
        let ps = cfb.stream("PowerPoint Document").unwrap().unwrap();
        hostile(&ps, |d| {
            let _ = read(&build(&[("PowerPoint Document", d)]));
        });
    }
}
