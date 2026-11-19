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

//! A parsed Markdown document drawn as GPUI elements: the Rendered view of the preview, shared by
//! the Quick Look panel and any pane that shows a text preview. Parsing is in
//! `preview/markdown.rs`; this file only draws. Design: `x1-explorer-parity.md` §4.1.
//!
//! The document is bounded (`MAX_BLOCKS`), so it is built as one scrolling column rather than a
//! virtualized list. Links are drawn as links but not followed: opening one needs the confirm
//! that shows the URL, which is still to be built.

use gpui::{
    AnyElement, Div, FontStyle, FontWeight, HighlightStyle, IntoElement, Pixels, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px,
};

use crate::preview::ImagePreview;
use crate::preview::markdown::{Block, Doc, Inline, Item};
use crate::theme::{
    Colors, fonts,
    scale::{radius, space, text},
};

/// Hairline under links and through struck text.
const RULE: Pixels = px(1.);

/// Tallest a picture inside a document is drawn.
const IMAGE_MAX_HEIGHT: Pixels = px(480.);

/// Indent of a list item's content and of a block quote.
const INDENT: Pixels = space::S24;

/// The document as one column of blocks, sized to its parent. `id` must be unique in the window.
pub fn render(id: &'static str, doc: &Doc, colors: &Colors) -> impl IntoElement {
    render_with_images(id, doc, &[], colors)
}

/// [`render`] for a document that has pictures (`Block::Image` indexes `images`).
pub fn render_with_images(
    id: &'static str,
    doc: &Doc,
    images: &[ImagePreview],
    colors: &Colors,
) -> impl IntoElement {
    let body = div()
        .flex()
        .flex_col()
        .gap(space::S12)
        .p(space::S16)
        .text_size(text::BODY.size)
        .text_color(colors.ink)
        .children(
            doc.blocks
                .iter()
                .map(|block| block_element(block, colors, images)),
        )
        .when(doc.truncated, |column| {
            column.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child("The rest of this document is not shown. Switch to Source to read it."),
            )
        });
    div().id(id).size_full().overflow_y_scroll().child(body)
}

fn block_element(block: &Block, colors: &Colors, images: &[ImagePreview]) -> AnyElement {
    match block {
        Block::Heading(level, inline) => {
            let style = match level {
                1 => text::DISPLAY,
                2 => text::TITLE,
                3 => text::HEADING,
                _ => text::BODY,
            };
            div()
                .pt(space::S8)
                .text_size(style.size)
                .font_weight(FontWeight::BOLD)
                .child(inline_text(inline, colors))
                .into_any_element()
        }
        Block::Paragraph(inline) => div().child(inline_text(inline, colors)).into_any_element(),
        Block::Code(code) => div()
            .p(space::S12)
            .rounded(radius::row())
            .bg(colors.field)
            .font_family(fonts::mono_family())
            .text_size(text::MONO.size)
            .whitespace_nowrap()
            .overflow_hidden()
            .children(code.split('\n').map(|line| {
                div()
                    .min_h(text::MONO.size)
                    .child(SharedString::from(line.to_owned()))
            }))
            .into_any_element(),
        Block::Quote(blocks) => div()
            .flex()
            .flex_col()
            .gap(space::S8)
            .pl(space::S12)
            .border_l_2()
            .border_color(colors.line)
            .text_color(colors.ink2)
            .children(
                blocks
                    .iter()
                    .map(|block| block_element(block, colors, images)),
            )
            .into_any_element(),
        Block::List(first, items) => div()
            .flex()
            .flex_col()
            .gap(space::S4)
            .children(items.iter().enumerate().map(|(index, item)| {
                let marker = match first {
                    Some(start) => format!("{}.", start.saturating_add(index as u64)),
                    None => "\u{2022}".to_owned(),
                };
                list_item(marker, item, colors, images)
            }))
            .into_any_element(),
        Block::Table(header, rows) => table(header, rows, colors).into_any_element(),
        Block::Rule => div().h(RULE).w_full().bg(colors.line).into_any_element(),
        Block::Image(index) => match images.get(*index) {
            Some(picture) => div()
                .max_w_full()
                .child(
                    gpui::img(gpui::ImageSource::Render(picture.image.clone()))
                        .max_w_full()
                        .max_h(IMAGE_MAX_HEIGHT)
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .into_any_element(),
            None => div().into_any_element(),
        },
        Block::Card(blocks) => div()
            .flex()
            .flex_col()
            .gap(space::S8)
            .p(space::S16)
            .bg(colors.well)
            .border_1()
            .border_color(colors.line)
            .rounded(radius::row())
            .children(
                blocks
                    .iter()
                    .map(|block| block_element(block, colors, images)),
            )
            .into_any_element(),
    }
}

fn list_item(marker: String, item: &Item, colors: &Colors, images: &[ImagePreview]) -> Div {
    let marker = match item.task {
        Some(true) => "\u{2611}".to_owned(),
        Some(false) => "\u{2610}".to_owned(),
        None => marker,
    };
    div()
        .flex()
        .flex_row()
        .gap(space::S8)
        .child(
            div()
                .flex_none()
                .w(INDENT)
                .text_color(colors.ink2)
                .child(SharedString::from(marker)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(space::S4)
                .children(
                    item.blocks
                        .iter()
                        .map(|block| block_element(block, colors, images)),
                ),
        )
}

fn table(header: &[Inline], rows: &[Vec<Inline>], colors: &Colors) -> Div {
    let row = |cells: &[Inline], bold: bool| {
        div()
            .flex()
            .flex_row()
            .border_b_1()
            .border_color(colors.line)
            .when(bold, |row| row.font_weight(FontWeight::BOLD))
            .children(cells.iter().map(|cell| {
                div()
                    .flex_1()
                    .min_w_0()
                    .px(space::S8)
                    .py(space::S4)
                    .child(inline_text(cell, colors))
            }))
    };
    div()
        .flex()
        .flex_col()
        .border_1()
        .border_color(colors.line)
        .rounded(radius::row())
        .overflow_hidden()
        .child(row(header, true))
        .children(rows.iter().map(|cells| row(cells, false)))
}

/// A paragraph's runs as one wrapping text element.
fn inline_text(inline: &Inline, colors: &Colors) -> StyledText {
    let mut string = String::new();
    let mut highlights = Vec::with_capacity(inline.runs.len());
    for run in &inline.runs {
        let start = string.len();
        string.push_str(&run.text);
        let mut style = HighlightStyle::default();
        if run.flags.bold {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if run.flags.italic {
            style.font_style = Some(FontStyle::Italic);
        }
        if run.flags.strike {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: RULE,
                color: None,
            });
        }
        if run.flags.code {
            style.background_color = Some(colors.field);
        }
        if run.flags.underline {
            style.underline = Some(UnderlineStyle {
                thickness: RULE,
                color: None,
                wavy: false,
            });
        }
        if run.link.is_some() {
            style.color = Some(colors.ink);
            style.underline = Some(UnderlineStyle {
                thickness: RULE,
                color: Some(colors.ink2),
                wavy: false,
            });
        }
        if style != HighlightStyle::default() {
            highlights.push((start..string.len(), style));
        }
    }
    StyledText::new(SharedString::from(string)).with_highlights(highlights)
}
