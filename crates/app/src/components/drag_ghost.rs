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

//! What the path field accepts (`x1-explorer-parity.md` 3.4), as pure functions: text in, a

//! The ghost that follows the pointer while rows are dragged (`x1-explorer-parity.md` 3.7): the
//! first item's icon and name, with a count badge when more than one travels.

use gpui::{Context, IntoElement, Render, SharedString, Window, div, prelude::*, svg};

use crate::theme::scale::{elevation, radius, space};
use crate::theme::{Glyph, Theme, metrics};

pub struct DragGhost {
    pub name: SharedString,
    pub glyph: Glyph,
    pub count: usize,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        div()
            .flex()
            .items_center()
            .gap(space::S8)
            .px(space::S8)
            .py(space::S4)
            .max_w(gpui::px(260.))
            .rounded(radius::row())
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .shadow(elevation::popover(theme.appearance, &colors))
            .opacity(0.92)
            .child(
                svg()
                    .path(self.glyph.path())
                    .flex_none()
                    .size(metrics::ICON)
                    .text_color(colors.tint(self.glyph)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.ink)
                    .child(self.name.clone()),
            )
            .when(self.count > 1, |ghost| {
                ghost.child(
                    div()
                        .flex_none()
                        .px(space::S4)
                        .rounded_full()
                        .bg(colors.mark)
                        .text_color(colors.on_mark)
                        .child(self.count.to_string()),
                )
            })
    }
}
