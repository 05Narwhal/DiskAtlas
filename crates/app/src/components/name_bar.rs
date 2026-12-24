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

//! The name bar (Y5 Q2): one slim row above the list that takes typed text for the live filter
//! ("narrow this folder as I type") or for "Select by pattern". The explorer owns the text and
//! the keys; this only draws it. It fades in; reduced motion shows it at once.

use gpui::{AnimationExt as _, AnyElement, App, IntoElement, SharedString, div, prelude::*, px};

use crate::theme::scale::{size, space, text};
use crate::theme::{Theme, metrics, motion};

/// What the bar is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Narrows the folder as you type.
    Filter,
    /// Selects the names a pattern matches when Enter is pressed.
    Select,
}

impl Mode {
    /// The word on the bar's chip.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Filter => "Filter",
            Self::Select => "Select",
        }
    }

    /// What an empty bar says.
    pub const fn placeholder(self) -> &'static str {
        match self {
            Self::Filter => "Type to narrow this folder",
            Self::Select => "Name or pattern, such as *.png or IMG_??",
        }
    }

    /// The keys that end it.
    pub const fn hint(self) -> &'static str {
        match self {
            Self::Filter => "Esc to clear",
            Self::Select => "Enter to select \u{b7} Esc to cancel",
        }
    }
}

/// The bar, with `typed` in it and `note` (a count) at the right. `field`, when given, draws the
/// text with its caret and selection in place of the plain line (the pattern bar).
pub fn view(
    mode: Mode,
    typed: &str,
    field: Option<AnyElement>,
    note: SharedString,
    cx: &App,
) -> AnyElement {
    let theme = Theme::get(cx);
    let colors = theme.colors;
    let empty = typed.is_empty();
    let shown: SharedString = if empty {
        mode.placeholder().into()
    } else {
        typed.to_owned().into()
    };
    let row = div()
        .id("name-bar")
        .flex_none()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::S12)
        .px(metrics::ROW_INSET + metrics::ROW_PADDING)
        .py(space::S8)
        .border_b_1()
        .border_color(colors.line)
        .bg(colors.sheet)
        .text_size(text::BODY.size)
        .child(
            div()
                .flex_none()
                .px(space::S8)
                .h(size::CONTROL - space::S8)
                .flex()
                .items_center()
                .rounded(theme.shape.radius_large)
                .bg(colors.mark)
                .text_color(colors.on_mark)
                .text_size(text::SMALL.size)
                .font_weight(text::SMALL_BOLD.weight)
                .child(mode.label()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(size::CONTROL)
                .px(space::S12)
                .flex()
                .flex_row()
                .items_center()
                .rounded(theme.shape.radius_large)
                .bg(colors.field)
                .overflow_hidden()
                .text_color(if empty { colors.ink3 } else { colors.ink })
                .map(|line| match field.filter(|_| !empty) {
                    Some(field) => line.child(div().flex_1().min_w_0().child(field)),
                    None => {
                        line.child(div().min_w_0().truncate().child(shown))
                            .when(!empty, |line| {
                                line.child(
                                    div()
                                        .flex_none()
                                        .ml(px(1.))
                                        .w(px(1.5))
                                        .h(px(16.))
                                        .bg(colors.ink),
                                )
                            })
                    }
                }),
        )
        .child(
            div()
                .flex_none()
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(note),
        )
        .child(
            div()
                .flex_none()
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(mode.hint()),
        );
    if motion::reduced(cx) {
        row.into_any_element()
    } else {
        row.with_animation("name-bar-in", motion::QUICK.animation(), |row, t| {
            row.opacity(t)
        })
        .into_any_element()
    }
}

/// The count shown at the right of a filter: "12 of 340", or "No match".
pub fn filter_note(shown: usize, total: usize) -> String {
    if shown == 0 {
        "No match".to_owned()
    } else {
        format!("{shown} of {total}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_reads_plainly() {
        assert_eq!(filter_note(0, 40), "No match");
        assert_eq!(filter_note(12, 340), "12 of 340");
    }
}
