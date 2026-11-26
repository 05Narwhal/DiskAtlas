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

//! The name being edited in place, drawn where the name was: its text, the selected part on the
//! selection colour, and a caret when nothing is selected.

use gpui::{AnimationExt, Context, Div, Hsla, InteractiveElement, div, prelude::*, relative};

use crate::keymap::host_ops;
use crate::state::rename::RenameEdit;
use crate::theme::{Colors, metrics, motion};

/// `edit` as a field: the text where the name was, on the row's own background, with a line
/// under it that grows in from the left (X9 item 21). `full_width` stretches it (list rows);
/// tiles keep it to the width of the label. `reduced` draws the line at once. `on_fill` says the
/// field sits on the selection's `mark` fill (the row or tile being renamed), where the line and
/// the selected text take the `on_mark` color: `mark` on `mark` does not show.
pub fn rename_text(edit: &RenameEdit, colors: &Colors, reduced: bool, on_fill: bool) -> Div {
    let (ink, accent, on_accent) = field_colors(colors, on_fill);
    let text = edit.text();
    let selection = edit.selection();
    let before = &text[..selection.start];
    let selected = &text[selection.clone()];
    let after = &text[selection.end..];
    let mut field = div()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .max_w_full()
        .overflow_hidden()
        .px(metrics::HAIRLINE * 2.0)
        .text_color(ink)
        .child(div().flex_none().child(before.to_owned()));
    if selected.is_empty() {
        field = field.child(div().flex_none().w(metrics::HAIRLINE).h_4().bg(ink));
    } else {
        field = field.child(
            div()
                .flex_none()
                .bg(accent)
                .text_color(on_accent)
                .child(selected.to_owned()),
        );
    }
    let timing = motion::timing_for(motion::QUICK, reduced);
    let line = div()
        .id("rename-line")
        .absolute()
        .left_0()
        .bottom_0()
        .h(metrics::HAIRLINE * 2.0)
        .bg(accent);
    let line = if reduced || timing.duration.is_zero() {
        line.w_full().into_any_element()
    } else {
        line.with_animation("rename-line-grow", timing.animation(), |line, t| {
            line.w(relative(t))
        })
        .into_any_element()
    };
    field
        .child(div().flex_none().child(after.to_owned()))
        .child(line)
}

/// The field's text, its line and selection fill, and the text inside that fill.
fn field_colors(colors: &Colors, on_fill: bool) -> (Hsla, Hsla, Hsla) {
    if on_fill {
        (colors.on_mark, colors.on_mark, colors.mark)
    } else {
        (colors.ink, colors.mark, colors.on_mark)
    }
}

/// The word-jump actions of a text field (X9 item 5), registered on `element` for the edit that
/// `edit_of` finds in the view. Every field with the `Renaming` key context calls this once, so
/// they all jump, select and delete by word the same way.
pub fn word_actions<V: 'static, E: InteractiveElement>(
    element: E,
    cx: &Context<V>,
    edit_of: fn(&mut V) -> Option<&mut RenameEdit>,
) -> E {
    macro_rules! on {
        ($element:expr, $action:ident, |$edit:ident| $change:expr) => {
            $element.on_action(
                cx.listener(move |view: &mut V, _: &host_ops::$action, _, cx| {
                    if let Some($edit) = edit_of(view) {
                        $change;
                        cx.notify();
                    }
                }),
            )
        };
    }
    let element = on!(element, EditWordLeft, |e| e.word_left(false));
    let element = on!(element, EditWordRight, |e| e.word_right(false));
    let element = on!(element, EditSelectWordLeft, |e| e.word_left(true));
    let element = on!(element, EditSelectWordRight, |e| e.word_right(true));
    let element = on!(element, EditDeleteWordBack, |e| e.delete_word_back());
    on!(element, EditDeleteWordForward, |e| e.delete_word_forward())
}
