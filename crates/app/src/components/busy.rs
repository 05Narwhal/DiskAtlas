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

//! The loading state of a preview: the sentence and a thin indeterminate bar under it, so a file
//! that takes a while shows that something is happening (X4 item 19).

use gpui::{
    Animation, AnimationExt as _, Div, IntoElement, SharedString, div, prelude::*, relative,
};

use crate::theme::{
    Colors, metrics, motion,
    scale::{radius, space},
};

/// `text` with the bar under it, centred in its parent. With reduced motion the bar is still,
/// half filled.
pub fn loading(text: &str, reduced: bool, colors: &Colors) -> Div {
    let band = div()
        .absolute()
        .top_0()
        .h_full()
        .w(relative(metrics::BUSY_BAR_BAND))
        .rounded(radius::mark())
        .bg(colors.ink3);
    let band = if reduced {
        band.left(relative((1.0 - metrics::BUSY_BAR_BAND) / 2.0))
            .into_any_element()
    } else {
        band.with_animation(
            "busy-bar",
            Animation::new(motion::BUSY_PASS).repeat(),
            |band, t| {
                let travel = 1.0 + metrics::BUSY_BAR_BAND;
                band.left(relative(-metrics::BUSY_BAR_BAND + t * travel))
            },
        )
        .into_any_element()
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap(space::S12)
        .items_center()
        .justify_center()
        .px(space::S16)
        .text_color(colors.ink3)
        .child(SharedString::from(text.to_owned()))
        .child(
            div()
                .relative()
                .overflow_hidden()
                .w(metrics::BUSY_BAR_WIDTH)
                .h(metrics::BUSY_BAR_HEIGHT)
                .rounded(radius::mark())
                .bg(colors.track)
                .child(band),
        )
}
