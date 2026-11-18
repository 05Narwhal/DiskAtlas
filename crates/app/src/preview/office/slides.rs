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

//! PowerPoint (pptx) as one card per slide: its title, its text and its pictures, in the order
//! the shapes are stored.

use anyhow::Result;

use super::package::{Ev, Package, walk};
use super::{Sink, push_run};
use crate::preview::markdown::{Flags, Inline};

/// Most slides shown.
const MAX_SLIDES: usize = 500;

/// Slide part names in presentation order.
fn slide_parts(package: &mut Package) -> Vec<String> {
    let rels = package.relationships("ppt/presentation.xml");
    let mut parts = Vec::new();
    if let Ok(Some((bytes, _))) = package.read("ppt/presentation.xml", 2 * 1024 * 1024) {
        let _ = walk(&bytes, |event| {
            if let Ev::Start("sldId", attrs) = event
                && let Some(part) = attrs.get("r:id").and_then(|id| rels.get(id))
                && parts.len() < MAX_SLIDES
            {
                parts.push(part.clone());
            }
            Ok(true)
        });
    }
    if parts.is_empty() {
        // No usable list: the slides by their numbers.
        let mut numbered: Vec<(u32, String)> = package
            .names()
            .into_iter()
            .filter_map(|name| {
                let number = name
                    .strip_prefix("ppt/slides/slide")?
                    .strip_suffix(".xml")?
                    .parse()
                    .ok()?;
                Some((number, name.clone()))
            })
            .collect();
        numbered.sort();
        parts = numbered
            .into_iter()
            .map(|(_, name)| name)
            .take(MAX_SLIDES)
            .collect();
    }
    parts
}

pub fn pptx(package: &mut Package, sink: &mut Sink) -> Result<()> {
    for (number, part) in slide_parts(package).into_iter().enumerate() {
        if sink.full() {
            sink.mark_truncated();
            break;
        }
        let Some((bytes, _)) = package.read(&part, super::package::MAX_PART)? else {
            continue;
        };
        let rels = package.relationships(&part);
        sink.card_start();
        sink.paragraph(
            {
                let mut label = Inline::default();
                push_run(
                    &mut label,
                    &format!("Slide {}", number + 1),
                    Flags {
                        bold: true,
                        ..Flags::default()
                    },
                );
                label
            },
            Some(4),
            None,
            &[],
        );
        let mut paragraph = Inline::default();
        let (mut in_text, mut title) = (false, false);
        let mut title_text = Inline::default();
        // A damaged slide is skipped, not fatal: the others still show.
        let _ = walk(&bytes, |event| {
            match event {
                Ev::Start("sp", _) => (title, title_text) = (false, Inline::default()),
                Ev::Start("ph", attrs) => {
                    title |= matches!(attrs.get("type"), Some("title" | "ctrTitle"));
                }
                Ev::Start("p", _) => paragraph = Inline::default(),
                Ev::Start("t", _) => in_text = true,
                Ev::End("t") => in_text = false,
                Ev::Text(text) if in_text => push_run(&mut paragraph, text, Flags::default()),
                Ev::Start("br", _) => push_run(&mut paragraph, "\n", Flags::default()),
                Ev::End("p") if title => {
                    for run in std::mem::take(&mut paragraph).runs {
                        push_run(&mut title_text, &run.text, run.flags);
                    }
                }
                Ev::End("p") => sink.paragraph(std::mem::take(&mut paragraph), None, None, &[]),
                Ev::End("sp") if title => {
                    sink.paragraph(std::mem::take(&mut title_text), Some(2), None, &[]);
                }
                Ev::Start("blip", attrs) => {
                    if let Some(target) = attrs.get("r:embed").and_then(|id| rels.get(id))
                        && let Some(index) = sink.picture(package, target)
                    {
                        sink.paragraph(Inline::default(), None, None, &[index]);
                    }
                }
                _ => {}
            }
            Ok(!sink.full())
        });
        sink.card_end();
    }
    Ok(())
}

/// Blocks of the first card, for tests.
#[cfg(test)]
fn first_card(
    blocks: Vec<crate::preview::markdown::Block>,
) -> Vec<crate::preview::markdown::Block> {
    match blocks.into_iter().next() {
        Some(crate::preview::markdown::Block::Card(inner)) => inner,
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::package;
    use super::*;
    use crate::preview::markdown::Block;

    #[test]
    fn slides_become_cards_in_presentation_order() {
        let slide = |title: &str, body: &str| {
            format!(
                r#"<p:sld><p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p></p:txBody></p:sp>
                </p:spTree></p:cSld></p:sld>"#
            )
        };
        let (one, two) = (slide("First", "alpha"), slide("Second", "beta"));
        let presentation = br#"<p:presentation><p:sldIdLst><p:sldId id="1" r:id="rB"/><p:sldId id="2" r:id="rA"/></p:sldIdLst></p:presentation>"#;
        let rels = br#"<Relationships><Relationship Id="rA" Target="slides/slide1.xml"/><Relationship Id="rB" Target="slides/slide2.xml"/></Relationships>"#;
        let mut pkg = Package::open(package(&[
            ("ppt/presentation.xml", presentation),
            ("ppt/_rels/presentation.xml.rels", rels),
            ("ppt/slides/slide1.xml", one.as_bytes()),
            ("ppt/slides/slide2.xml", two.as_bytes()),
        ]))
        .unwrap();
        let mut sink = Sink::default();
        pptx(&mut pkg, &mut sink).unwrap();
        let (doc, _) = sink.finish();
        assert_eq!(doc.blocks.len(), 2);
        let first = first_card(doc.blocks);
        // "Slide 1" label, the title, then the text.
        assert!(matches!(&first[1], Block::Heading(2, h) if h.plain() == "Second"));
        assert!(matches!(&first[2], Block::Paragraph(p) if p.plain() == "beta"));
    }
}
