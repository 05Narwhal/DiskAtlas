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

//! Word (docx) and OpenDocument text (odt) into the document column: headings, paragraphs,
//! bold, italic, underline, lists, tables and inline pictures.

use std::collections::{HashMap, HashSet};

use anyhow::Result;

use super::package::{Attrs, Ev, Package, walk};
use super::{Sink, push_run};
use crate::preview::markdown::{Flags, Inline};

/// A Word on/off property (`<w:b/>`, `<w:b w:val="0"/>`).
fn on(attrs: &Attrs) -> bool {
    !matches!(attrs.get("val"), Some("0" | "false" | "off" | "none"))
}

/// The heading level a Word paragraph style id stands for.
fn heading_level(style: &str) -> Option<u8> {
    let style = style.to_ascii_lowercase();
    match style.as_str() {
        "title" => Some(1),
        "subtitle" => Some(2),
        _ => style
            .strip_prefix("heading")
            .and_then(|rest| rest.trim().parse::<u8>().ok())
            .filter(|level| (1..=9).contains(level))
            .map(|level| level.min(6)),
    }
}

/// Which list ids of `word/numbering.xml` are numbered (the rest are bullets).
fn numbered_lists(package: &mut Package) -> HashSet<String> {
    let mut ordered_abstract = HashSet::new();
    let mut num_to_abstract: HashMap<String, String> = HashMap::new();
    let Ok(Some((bytes, _))) = package.read("word/numbering.xml", 2 * 1024 * 1024) else {
        return HashSet::new();
    };
    let (mut abstract_id, mut num_id, mut first_level) = (None::<String>, None::<String>, false);
    let _ = walk(&bytes, |event| {
        match event {
            Ev::Start("abstractNum", attrs) => {
                abstract_id = attrs.get("abstractNumId").map(str::to_owned);
            }
            Ev::Start("lvl", attrs) => first_level = attrs.get("ilvl") == Some("0"),
            Ev::Start("numFmt", attrs) if first_level => {
                if let (Some(id), Some(fmt)) = (&abstract_id, attrs.get("val"))
                    && fmt != "bullet"
                    && fmt != "none"
                {
                    ordered_abstract.insert(id.clone());
                }
            }
            Ev::Start("num", attrs) => num_id = attrs.get("numId").map(str::to_owned),
            Ev::Start("abstractNumId", attrs) => {
                if let (Some(num), Some(abs)) = (&num_id, attrs.get("val"))
                    && num_to_abstract.len() < 10_000
                {
                    num_to_abstract.insert(num.clone(), abs.to_owned());
                }
            }
            Ev::End("lvl") => first_level = false,
            Ev::End("abstractNum") => abstract_id = None,
            Ev::End("num") => num_id = None,
            _ => {}
        }
        Ok(true)
    });
    num_to_abstract
        .into_iter()
        .filter(|(_, abs)| ordered_abstract.contains(abs))
        .map(|(num, _)| num)
        .collect()
}

pub fn docx(package: &mut Package, sink: &mut Sink) -> Result<()> {
    let (bytes, truncated) = package.xml("word/document.xml")?;
    let rels = package.relationships("word/document.xml");
    let ordered = numbered_lists(package);

    let mut inline = Inline::default();
    let mut flags = Flags::default();
    let (mut heading, mut list, mut in_numpr, mut in_text) = (None, None::<bool>, false, false);
    let mut pictures: Vec<usize> = Vec::new();
    let result = walk(&bytes, |event| {
        match event {
            Ev::Start("p", _) => {
                inline = Inline::default();
                (heading, list, in_numpr) = (None, None, false);
                pictures.clear();
            }
            Ev::Start("pStyle", attrs) => heading = attrs.get("val").and_then(heading_level),
            Ev::Start("numPr", _) => in_numpr = true,
            Ev::End("numPr") => in_numpr = false,
            Ev::Start("numId", attrs) if in_numpr => {
                if let Some(id) = attrs.get("val").filter(|id| *id != "0") {
                    list = Some(ordered.contains(id));
                }
            }
            Ev::Start("r", _) => flags = Flags::default(),
            Ev::Start("b", attrs) => flags.bold = on(attrs),
            Ev::Start("i", attrs) => flags.italic = on(attrs),
            Ev::Start("u", attrs) => flags.underline = on(attrs),
            Ev::Start("strike", attrs) => flags.strike = on(attrs),
            Ev::Start("t", _) => in_text = true,
            Ev::End("t") => in_text = false,
            Ev::Text(text) if in_text => push_run(&mut inline, text, flags),
            Ev::Start("tab", _) => push_run(&mut inline, "\t", flags),
            Ev::Start("br" | "cr", _) => push_run(&mut inline, "\n", flags),
            Ev::Start("blip", attrs) => {
                if let Some(target) = attrs.get("r:embed").and_then(|id| rels.get(id))
                    && let Some(index) = sink.picture(package, target)
                {
                    pictures.push(index);
                }
            }
            Ev::End("p") => sink.paragraph(
                std::mem::take(&mut inline),
                heading,
                list,
                &std::mem::take(&mut pictures),
            ),
            Ev::Start("tbl", _) => sink.table_start(),
            Ev::Start("tr", _) => sink.row_start(),
            Ev::Start("tc", _) => sink.cell_start(),
            Ev::End("tc") => sink.cell_end(),
            Ev::End("tr") => sink.row_end(),
            Ev::End("tbl") => sink.table_end(),
            _ => {}
        }
        Ok(!sink.full())
    });
    // A part the 20 MB cap cut ends mid-element: that is a long document, not a broken one.
    if truncated {
        sink.mark_truncated();
    } else {
        result?;
    }
    if sink.full() {
        sink.mark_truncated();
    }
    Ok(())
}

/// Style names of `content.xml`'s automatic styles that change the look of a span.
fn odf_styles(bytes: &[u8]) -> (HashMap<String, Flags>, HashSet<String>) {
    let mut spans: HashMap<String, Flags> = HashMap::new();
    let mut ordered = HashSet::new();
    let (mut style, mut list_style) = (None::<String>, None::<String>);
    let mut level_seen = false;
    let _ = walk(bytes, |event| {
        match event {
            Ev::Start("style", attrs) => style = attrs.get("name").map(str::to_owned),
            Ev::Start("text-properties", attrs) => {
                if let Some(name) = &style
                    && spans.len() < 10_000
                {
                    let flags = spans.entry(name.clone()).or_default();
                    flags.bold |= attrs.get("font-weight") == Some("bold");
                    flags.italic |= attrs.get("font-style") == Some("italic");
                    flags.underline |= attrs
                        .get("text-underline-style")
                        .is_some_and(|value| value != "none");
                }
            }
            Ev::End("style") => style = None,
            Ev::Start("list-style", attrs) => {
                list_style = attrs.get("name").map(str::to_owned);
                level_seen = false;
            }
            Ev::Start("list-level-style-number", _) if !level_seen => {
                level_seen = true;
                if let Some(name) = &list_style {
                    ordered.insert(name.clone());
                }
            }
            Ev::Start("list-level-style-bullet" | "list-level-style-image", _) => {
                level_seen = true;
            }
            Ev::End("list-style") => list_style = None,
            _ => {}
        }
        Ok(true)
    });
    (spans, ordered)
}

pub fn odt(package: &mut Package, sink: &mut Sink) -> Result<()> {
    let (bytes, truncated) = package.xml("content.xml")?;
    let (spans, ordered) = odf_styles(&bytes);

    let mut inline = Inline::default();
    let mut stack: Vec<Flags> = vec![Flags::default()];
    let mut heading = None::<u8>;
    let mut in_paragraph = false;
    let mut lists: Vec<bool> = Vec::new();
    let mut pictures: Vec<usize> = Vec::new();
    let result = walk(&bytes, |event| {
        let flags = stack.last().copied().unwrap_or_default();
        match event {
            Ev::Start("h", attrs) => {
                in_paragraph = true;
                heading = Some(
                    attrs
                        .get("outline-level")
                        .and_then(|level| level.parse().ok())
                        .unwrap_or(1),
                );
            }
            Ev::Start("p", _) => in_paragraph = true,
            Ev::Start("list", attrs) => {
                let is_ordered = match attrs.get("style-name") {
                    Some(name) => ordered.contains(name),
                    None => lists.last() == Some(&true),
                };
                lists.push(is_ordered);
            }
            Ev::End("list") => {
                lists.pop();
            }
            Ev::Start("span", attrs) => {
                let mut next = flags;
                if let Some(style) = attrs.get("style-name").and_then(|name| spans.get(name)) {
                    next.bold |= style.bold;
                    next.italic |= style.italic;
                    next.underline |= style.underline;
                }
                stack.push(next);
            }
            Ev::End("span") if stack.len() > 1 => {
                stack.pop();
            }
            Ev::Text(text) if in_paragraph => push_run(&mut inline, text, flags),
            Ev::Start("s", attrs) => {
                let count = attrs
                    .get("c")
                    .and_then(|count| count.parse::<usize>().ok())
                    .unwrap_or(1)
                    .min(64);
                push_run(&mut inline, &" ".repeat(count), flags);
            }
            Ev::Start("tab", _) => push_run(&mut inline, "\t", flags),
            Ev::Start("line-break", _) => push_run(&mut inline, "\n", flags),
            Ev::Start("image", attrs) => {
                if let Some(href) = attrs.get("href")
                    && !href.contains("://")
                    && let Some(index) = sink.picture(package, href.trim_start_matches("./"))
                {
                    pictures.push(index);
                }
            }
            Ev::End("h" | "p") => {
                in_paragraph = false;
                sink.paragraph(
                    std::mem::take(&mut inline),
                    heading.take(),
                    lists.last().copied(),
                    &std::mem::take(&mut pictures),
                );
            }
            Ev::Start("table", _) => sink.table_start(),
            Ev::Start("table-row", _) => sink.row_start(),
            Ev::Start("table-cell", _) => sink.cell_start(),
            Ev::End("table-cell") => sink.cell_end(),
            Ev::End("table-row") => sink.row_end(),
            Ev::End("table") => sink.table_end(),
            _ => {}
        }
        Ok(!sink.full())
    });
    if truncated {
        sink.mark_truncated();
    } else {
        result?;
    }
    if sink.full() {
        sink.mark_truncated();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::package;
    use super::*;
    use crate::preview::markdown::Block;

    fn blocks(sink: Sink) -> Vec<Block> {
        sink.finish().0.blocks
    }

    #[test]
    fn docx_headings_runs_lists_and_tables() {
        let document = br#"<w:document xmlns:w="w"><w:body>
          <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title &amp; more</w:t></w:r></w:p>
          <w:p><w:r><w:t>plain </w:t></w:r><w:r><w:rPr><w:b/><w:u w:val="single"/></w:rPr><w:t>bold</w:t></w:r></w:p>
          <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
          <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>two</w:t></w:r></w:p>
          <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
                 <w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#;
        let numbering = br#"<w:numbering><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
        let mut pkg = Package::open(package(&[
            ("word/document.xml", document),
            ("word/numbering.xml", numbering),
        ]))
        .unwrap();
        let mut sink = Sink::default();
        docx(&mut pkg, &mut sink).unwrap();
        let blocks = blocks(sink);
        assert!(matches!(&blocks[0], Block::Heading(1, h) if h.plain() == "Title & more"));
        let Block::Paragraph(p) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert!(p.runs[1].flags.bold && p.runs[1].flags.underline && !p.runs[0].flags.bold);
        assert!(matches!(&blocks[2], Block::List(Some(1), items) if items.len() == 2));
        let Block::Table(head, rows) = &blocks[3] else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            (head.len(), rows.len(), rows[0][1].plain()),
            (2, 1, "2".to_owned())
        );
    }

    #[test]
    fn odt_spans_and_bullets() {
        let content = br#"<office:document-content><office:automatic-styles>
          <style:style style:name="T1"><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles>
          <office:body><office:text><text:h text:outline-level="2">Head</text:h>
          <text:p>a <text:span text:style-name="T1">b</text:span><text:s text:c="2"/>c</text:p>
          <text:list><text:list-item><text:p>item</text:p></text:list-item></text:list>
          </office:text></office:body></office:document-content>"#;
        let mut pkg = Package::open(package(&[("content.xml", content)])).unwrap();
        let mut sink = Sink::default();
        odt(&mut pkg, &mut sink).unwrap();
        let blocks = blocks(sink);
        assert!(matches!(&blocks[0], Block::Heading(2, h) if h.plain() == "Head"));
        let Block::Paragraph(p) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert!(p.runs[1].flags.bold && p.plain() == "a b  c");
        assert!(matches!(&blocks[2], Block::List(None, items) if items.len() == 1));
    }
}
