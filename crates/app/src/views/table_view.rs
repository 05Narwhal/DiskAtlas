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

//! The CSV / TSV grid in the Quick Look Preview tab (X2 P4, spec §4.4).
//!
//! A virtual list of rows (only the visible ones are built) under a sticky header row that
//! follows the list's horizontal scroll. Column widths come from the first rows
//! (`TablePreview::widths`). The same component draws spreadsheets when P5 builds tables from
//! xlsx.

use std::ops::Range;

use gpui::{
    Context, Div, IntoElement, ListHorizontalSizingBehavior, Pixels, Render, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, uniform_list,
};

use crate::preview::TablePreview;
use crate::preview::table::delimiter_name;
use crate::theme::{
    Colors, Theme, metrics,
    scale::{space, text},
};

/// One table on screen.
pub struct TableView {
    table: TablePreview,
    scroll: UniformListScrollHandle,
}

impl TableView {
    pub fn new(table: TablePreview) -> Self {
        Self {
            table,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Whether this view shows `table`.
    pub fn is_for(&self, table: &TablePreview) -> bool {
        self.table.is_same(table)
    }

    /// Width of one column in pixels.
    fn column_width(&self, column: usize) -> Pixels {
        let chars = self.table.widths.get(column).copied().unwrap_or(4);
        metrics::TABLE_CHAR_WIDTH * f32::from(chars) + space::S8 * 2.0
    }

    /// The whole grid's width: the number column and every column.
    fn total_width(&self) -> Pixels {
        (0..self.table.columns).fold(metrics::TABLE_NUMBER_WIDTH, |sum, column| {
            sum + self.column_width(column)
        })
    }

    /// One row: its number (blank for the header) and cells.
    fn row(&self, row: usize, number: Option<usize>, colors: &Colors) -> Div {
        let mut line = div()
            .flex()
            .flex_none()
            .w(self.total_width())
            .h(metrics::TABLE_ROW_HEIGHT)
            .items_center()
            .border_b_1()
            .border_color(colors.line)
            .child(
                div()
                    .flex_none()
                    .w(metrics::TABLE_NUMBER_WIDTH)
                    .px(space::S8)
                    .text_right()
                    .text_color(colors.ink3)
                    .child(SharedString::from(
                        number.map(|n| n.to_string()).unwrap_or_default(),
                    )),
            );
        for column in 0..self.table.columns {
            line = line.child(
                div()
                    .flex_none()
                    .w(self.column_width(column))
                    .px(space::S8)
                    .truncate()
                    .whitespace_nowrap()
                    .child(SharedString::from(one_line(self.table.cell(row, column)))),
            );
        }
        line
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let colors = Theme::get(cx).colors;
        // Row 0 is the header, so list item `i` is table row `i + 1`.
        range
            .map(|index| {
                self.row(index + 1, Some(index + 1), &colors)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink)
            })
            .collect()
    }
}

/// A cell as its one-row box draws it: a quoted field may hold line breaks, which would draw
/// over the rows around it.
fn one_line(cell: &str) -> String {
    cell.replace("\r\n", " ").replace(char::is_control, " ")
}

/// `1234567` as "1,234,567".
fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Render for TableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors: Colors = Theme::get(cx).colors;
        let rows = self.table.rows();
        if rows == 0 {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(colors.ink3)
                .child("This file is empty.")
                .into_any_element();
        }
        let scrolled = self.scroll.0.borrow().base_handle.offset().x;
        let note = |label: String| {
            div()
                .flex_none()
                .px(space::S16)
                .py(space::S4)
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(SharedString::from(label))
        };
        // The header holds row 0 and is shifted by the list's horizontal scroll.
        let header = div()
            .flex_none()
            .h(metrics::TABLE_ROW_HEIGHT)
            .overflow_hidden()
            .bg(colors.well)
            .child(
                div().ml(scrolled).child(
                    self.row(0, None, &colors)
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink)
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                ),
            );
        let list = uniform_list(
            "quick-look-table",
            rows - 1,
            cx.processor(Self::render_rows),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(0))
        .track_scroll(self.scroll.clone())
        .size_full();
        // A worksheet has no delimiter and no text encoding (delimiter 0, encoding empty).
        let mut facts = format!(
            "{} rows, {} columns",
            grouped(rows),
            grouped(self.table.columns)
        );
        if self.table.delimiter != 0 {
            facts.push_str(&format!(
                " · {}-separated",
                delimiter_name(self.table.delimiter)
            ));
        }
        if !self.table.encoding.is_empty() {
            facts.push_str(&format!(" · {}", self.table.encoding));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().child(list))
            .when(self.table.truncated, |view| {
                view.child(note(format!(
                    "Showing the first {} rows. The file has more.",
                    grouped(rows)
                )))
            })
            .child(note(facts).border_t_1().border_color(colors.line))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{grouped, one_line};

    #[test]
    fn a_cell_is_drawn_on_one_line() {
        assert_eq!(one_line("line\r\nbreak\nand\ttab\0"), "line break and tab ");
        assert_eq!(one_line("a, b é"), "a, b é");
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}
