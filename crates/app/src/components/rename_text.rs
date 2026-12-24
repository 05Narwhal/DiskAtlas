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

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnimationExt, App, ClipboardItem, Context, Div, ElementId, Hsla, InteractiveElement, div,
    prelude::*, relative,
};

use crate::components::text_line::{LineColors, PointerHandler, TextLine};
use crate::keymap::host_ops;
use crate::state::rename::{FieldKey, RenameEdit, Rules};
use crate::theme::{Colors, metrics, motion};

/// `edit` as a field: the text where the name was, one shaped line with the caret and selection
/// painted over it ([`TextLine`]), on a soft accent tint with a line under it that grows in from
/// the left. `id` must be stable across frames (it keys the scroll offset). `full_width` fills the
/// parent (list rows, form fields); tiles keep the field to the width of the name. `reduced`
/// draws the line at once. `on_fill` says the field sits on the selection's `mark` fill (the row
/// or tile being renamed), where the tint, line and selection take the `on_mark` color: `mark` on
/// `mark` does not show. `on_pointer` receives presses and drags (click, drag, word, all).
pub fn rename_text(
    id: impl Into<ElementId>,
    edit: &RenameEdit,
    colors: &Colors,
    reduced: bool,
    on_fill: bool,
    full_width: bool,
    on_pointer: Option<PointerHandler>,
) -> Div {
    let (ink, accent) = field_colors(colors, on_fill);
    let line_colors = LineColors {
        ink,
        selection: accent.opacity(metrics::FIELD_SELECTION_ALPHA),
        caret: ink,
    };
    let text = TextLine::new(
        id,
        edit.text().to_owned(),
        edit.selection(),
        edit.caret(),
        line_colors,
    )
    .on_pointer(on_pointer);
    let text = if full_width { text } else { text.fit_text() };
    let field = div()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .max_w_full()
        .px(metrics::HAIRLINE * 2.0)
        .rounded(metrics::FIELD_RADIUS)
        .bg(accent.opacity(metrics::FIELD_TINT_ALPHA))
        .text_color(ink)
        .when(full_width, |field| field.w_full())
        .child(text);
    let timing = motion::timing_for(motion::QUICK, reduced);
    let line = div()
        .id("rename-line")
        .absolute()
        .left_0()
        .bottom_0()
        .h(metrics::HAIRLINE)
        .bg(accent);
    let line = if reduced || timing.duration.is_zero() {
        line.w_full().into_any_element()
    } else {
        line.with_animation("rename-line-grow", timing.animation(), |line, t| {
            line.w(relative(t))
        })
        .into_any_element()
    };
    field.child(line)
}

/// The field's text and its accent: the line, the tint and the selection.
fn field_colors(colors: &Colors, on_fill: bool) -> (Hsla, Hsla) {
    if on_fill {
        (colors.on_mark, colors.on_mark)
    } else {
        (colors.ink, colors.mark)
    }
}

/// [`RenameEdit::key`] with the system clipboard: the key handling of every text field.
pub fn field_key(
    edit: &mut RenameEdit,
    keystroke: &gpui::Keystroke,
    rules: Rules<'_>,
    cx: &mut App,
) -> FieldKey {
    // The clipboard is read only for a paste; the copy is written after the edit.
    let mut copied = None;
    let outcome = edit.key(
        keystroke,
        rules,
        || cx.read_from_clipboard().and_then(|item| item.text()),
        |text| copied = Some(text),
    );
    if let Some(text) = copied {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    outcome
}

/// A field's line inside its own box: the text with the caret (while focused) and the selection,
/// and the mouse selects in it. A `secret` field shows a dot per character. `edit_of` finds the
/// edit in the view; `id` must be stable across frames.
pub fn field_line<V: 'static>(
    id: &'static str,
    edit: &RenameEdit,
    secret: bool,
    focused: bool,
    colors: &Colors,
    cx: &Context<V>,
    edit_of: fn(&mut V) -> Option<&mut RenameEdit>,
) -> TextLine {
    let line_colors = LineColors {
        ink: colors.ink,
        selection: colors.mark.opacity(metrics::FIELD_SELECTION_ALPHA),
        caret: if focused {
            colors.ink
        } else {
            colors.ink.opacity(0.0)
        },
    };
    let (text, selection, caret) = if secret {
        masked(edit)
    } else {
        (edit.text().to_owned(), edit.selection(), edit.caret())
    };
    let entity = cx.entity();
    TextLine::new(id, text, selection, caret, line_colors).on_pointer(Some(Rc::new(
        move |pointer, _, cx| {
            let mut pointer = *pointer;
            entity.update(cx, |view, cx| {
                let Some(edit) = edit_of(view) else {
                    return;
                };
                if secret {
                    // From an offset among the dots to the same character of the secret.
                    pointer.offset = edit
                        .text()
                        .char_indices()
                        .nth(pointer.offset / DOT.len())
                        .map_or(edit.text().len(), |(at, _)| at);
                }
                pointer.apply(edit);
                cx.notify();
            });
        },
    )))
}

const DOT: &str = "\u{2022}";

/// `edit` as dots: the text, the selection and the caret, one dot per character.
fn masked(edit: &RenameEdit) -> (String, Range<usize>, usize) {
    let at = |offset: usize| edit.text()[..offset].chars().count() * DOT.len();
    let selection = edit.selection();
    (
        DOT.repeat(edit.text().chars().count()),
        at(selection.start)..at(selection.end),
        at(edit.caret()),
    )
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
