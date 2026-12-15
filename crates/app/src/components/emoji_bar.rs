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

//! The emoji row shown while a name is being typed in Rename or New folder (Y5 Q4): a short,
//! fixed choice of everyday emoji for a click, so a name can hold one without leaving the field.
//! The system picker (Win+. on Windows, Ctrl+Cmd+Space on macOS) keeps working: its characters
//! arrive as key text like any other. The bar only draws; the explorer inserts what is picked.
//! It fades in; reduced motion shows it at once.

use gpui::{
    AnimationExt as _, AnyElement, App, IntoElement, MouseButton, MouseDownEvent, SharedString,
    Window, div, prelude::*,
};

use crate::theme::scale::{size, space, text};
use crate::theme::{Theme, metrics, motion};

/// The choice: faces, hands, signs, things people name folders after.
pub const EMOJI: &[&str] = &[
    "\u{1F600}",
    "\u{1F602}",
    "\u{1F60A}",
    "\u{1F60D}",
    "\u{1F60E}",
    "\u{1F914}",
    "\u{1F622}",
    "\u{1F621}",
    "\u{1F44D}",
    "\u{1F44E}",
    "\u{1F44F}",
    "\u{1F64F}",
    "\u{1F4AA}",
    "\u{2764}\u{FE0F}",
    "\u{1F525}",
    "\u{2B50}",
    "\u{2728}",
    "\u{1F389}",
    "\u{1F3B5}",
    "\u{1F4C1}",
    "\u{1F4C2}",
    "\u{1F4C4}",
    "\u{1F4F7}",
    "\u{1F3AC}",
    "\u{1F3AE}",
    "\u{1F4BC}",
    "\u{1F4DA}",
    "\u{1F3E0}",
    "\u{2708}\u{FE0F}",
    "\u{1F697}",
    "\u{1F30D}",
    "\u{1F31E}",
    "\u{1F319}",
    "\u{1F308}",
    "\u{1F355}",
    "\u{2615}",
    "\u{1F431}",
    "\u{1F436}",
    "\u{2705}",
    "\u{274C}",
    "\u{26A0}\u{FE0F}",
];

/// The row; `on_pick` gets the emoji clicked and `on_hover` hears when the pointer enters or
/// leaves the bar (a press inside it must not end the rename it serves).
pub fn view(
    on_pick: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
    on_hover: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = Theme::get(cx);
    let colors = theme.colors;
    let radius = theme.shape.radius_large;
    let buttons = EMOJI.iter().enumerate().map(|(index, emoji)| {
        let pick = on_pick.clone();
        let emoji: SharedString = (*emoji).into();
        let sent = emoji.clone();
        div()
            .id(("emoji", index))
            .flex_none()
            .size(size::CONTROL_SEGMENT)
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius)
            .cursor_pointer()
            .text_size(gpui::px(18.))
            .hover(|style| style.bg(colors.hover))
            // Mouse down, not click: the field keeps its focus and its text while this is used.
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                pick(&sent, window, cx);
            })
            .child(emoji)
    });
    let row = div()
        .id("emoji-bar")
        .flex_none()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(space::S4)
        .px(metrics::ROW_INSET + metrics::ROW_PADDING)
        .py(space::S4)
        .border_b_1()
        .border_color(colors.line)
        .bg(colors.sheet)
        .overflow_hidden()
        .on_hover(move |over, window, cx| on_hover(*over, window, cx))
        .child(
            div()
                .flex_none()
                .mr(space::S8)
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child("Emoji"),
        )
        .children(buttons);
    if motion::reduced(cx) {
        row.into_any_element()
    } else {
        row.with_animation("emoji-bar-in", motion::QUICK.animation(), |row, t| {
            row.opacity(t)
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    #[test]
    fn every_choice_is_one_grapheme_and_none_repeats() {
        let mut seen = std::collections::HashSet::new();
        for emoji in EMOJI {
            assert_eq!(emoji.graphemes(true).count(), 1, "{emoji:?}");
            assert!(seen.insert(*emoji), "{emoji:?} twice");
        }
    }
}
