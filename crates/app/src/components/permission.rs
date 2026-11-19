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

//! The two ways to give permission to read disks, drawn for the sidebar notice and the
//! explorer's state: **Allow once** and **Always allow**, with the error line under them.
//!
//! A button disabled by a prompt that is up cross-fades to its waiting look and back, like the
//! chips of the log console, and the fade is instant under reduced motion.

use gpui::{
    AnimationExt, App, Div, FocusHandle, IntoElement, ParentElement, SharedString, Stateful,
    Styled, div, prelude::*,
};

use crate::keymap::{BUTTON, controls};
use crate::state::device_access::{DeviceAccess, Offer};
use crate::theme::{
    Colors, motion,
    scale::{radius, size, space, text},
};
use crate::views::log_console::mix;

/// What a button does.
#[derive(Clone, Copy)]
enum Which {
    Once,
    Always,
}

impl Which {
    fn run(self, cx: &mut App) {
        match self {
            Self::Once => DeviceAccess::allow_once(cx),
            Self::Always => DeviceAccess::always_allow(cx),
        }
    }
}

/// One button. `filled` draws the main choice dark.
#[allow(clippy::too_many_arguments)]
fn button(
    id: &'static str,
    label: &'static str,
    which: Which,
    busy: bool,
    filled: bool,
    focus: Option<&FocusHandle>,
    colors: Colors,
    reduced: bool,
) -> impl IntoElement {
    let look = |busy: bool| {
        if busy {
            (colors.field, colors.ink3)
        } else if filled {
            (colors.ink, colors.sheet)
        } else {
            (colors.field, colors.ink)
        }
    };
    let (from, to) = (look(!busy), look(busy));
    let animation = motion::timing_for(motion::QUICK, reduced).animation();
    let mut element: Stateful<Div> = div()
        .id(id)
        .key_context(BUTTON)
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .h(size::CONTROL)
        .px(space::S12)
        .rounded(radius::field())
        .border_1()
        .border_color(colors.line)
        .text_size(text::BODY.size)
        .whitespace_nowrap()
        .when(!busy, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.opacity(0.85))
                .focus(move |style| {
                    crate::theme::keyboard_only(style, |style| style.border_color(colors.ink))
                })
                .on_action(move |_: &controls::Press, _, cx| which.run(cx))
                .on_click(move |event, _, cx| {
                    // Enter and Space arrive as `Press`; a keyboard "click" would run twice.
                    if !event.is_keyboard() {
                        which.run(cx);
                    }
                })
        })
        .child(if busy { "Waiting\u{2026}" } else { label });
    if let Some(focus) = focus {
        element = element.track_focus(focus);
    }
    element.with_animation((id, usize::from(busy)), animation, move |button, t| {
        button
            .bg(mix(from.0, to.0, t))
            .text_color(mix(from.1, to.1, t))
    })
}

/// The buttons the platform offers, side by side, with the error line under them. Empty when the
/// platform offers none. `focus` are the tab stops of Allow once and Always allow.
pub fn actions(
    prefix: &'static str,
    offer: &Offer,
    colors: Colors,
    reduced: bool,
    focus: Option<&[FocusHandle; 2]>,
) -> Div {
    let ids = match prefix {
        "explorer" => ("explorer-allow-once", "explorer-allow-always"),
        _ => ("sidebar-allow-once", "sidebar-allow-always"),
    };
    let mut column = div().flex().flex_col().gap(space::S8).w_full();
    if !offer.any_button() {
        return column;
    }
    let mut row = div().flex().flex_row().gap(space::S8).w_full();
    if offer.allow_once {
        row = row.child(button(
            ids.0,
            "Allow once",
            Which::Once,
            offer.busy,
            !offer.always,
            focus.map(|f| &f[0]),
            colors,
            reduced,
        ));
    }
    if offer.always {
        row = row.child(button(
            ids.1,
            "Always allow",
            Which::Always,
            offer.busy,
            true,
            focus.map(|f| &f[1]),
            colors,
            reduced,
        ));
    }
    column = column.child(row);
    if let Some(error) = offer.error.clone() {
        column = column.child(error_line(error, colors));
    }
    column
}

fn error_line(error: SharedString, colors: Colors) -> Div {
    div()
        .text_size(text::SMALL.size)
        .text_color(colors.ink2)
        .child(error)
}
