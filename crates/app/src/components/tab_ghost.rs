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

//! The tab that follows the pointer outside its window (Y2 item 6): the tab's plate and a small
//! card for the folder it shows, in a borderless transparent pop-up that `platform::tab_ghost`
//! makes non-activating and moves. It is a plain view; the strip owns the window.
//!
//! The card is a drawing of a window, not a picture of the folder's view: GPUI 0.2.2 cannot
//! capture a window's pixels on Windows, and the dragged tab's folder is usually not on screen.

use std::time::Instant;

use gpui::{
    Bounds, Context, Div, Entity, IntoElement, Pixels, Point, Render, SharedString, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, prelude::*, px, size,
    svg,
};

use crate::assets::icon;
use crate::theme::{
    Icon, Theme, metrics,
    motion::{self, Tween},
    scale::{elevation, radius, size as sizes, space, text},
};

/// Room around the plate and card for the card's shadow (logical pixels).
pub fn margin() -> f32 {
    f32::from(sizes::TAB_GHOST_MARGIN)
}

fn card_width() -> f32 {
    f32::from(sizes::TAB_GHOST_CARD_WIDTH)
}

fn card_height() -> f32 {
    f32::from(sizes::TAB_GHOST_CARD_HEIGHT)
}

/// The gap between the plate and the card.
fn gap() -> f32 {
    f32::from(space::S4)
}

/// How much smaller than its full size the ghost starts.
const FROM_SCALE: f32 = 0.92;

/// What the ghost shows.
pub struct TabGhost {
    title: SharedString,
    icon: Option<Icon>,
    /// The plate's width: the tab's own.
    width: f32,
    /// When it was last shown, for the scale-and-fade.
    shown: Option<Instant>,
}

impl TabGhost {
    fn new(title: SharedString, icon: Option<Icon>, width: f32) -> Self {
        Self {
            title,
            icon,
            width,
            shown: None,
        }
    }

    /// The window's size for a plate `width` wide.
    pub fn window_size(width: f32) -> gpui::Size<Pixels> {
        let inner = width.max(card_width());
        size(
            px(inner + 2.0 * margin()),
            px(f32::from(sizes::CONTROL) + gap() + card_height() + 2.0 * margin()),
        )
    }

    /// The window is about to be shown (again): play the entrance from the start.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.shown = Some(Instant::now());
        cx.notify();
    }

    /// Opens the ghost's window, hidden, with its top left near `at` (screen, logical). `None`
    /// when the window cannot be made. The caller makes it non-activating and shows it.
    pub fn open(
        cx: &mut gpui::App,
        at: Point<Pixels>,
        title: SharedString,
        icon: Option<Icon>,
        width: f32,
    ) -> Option<(gpui::WindowHandle<Self>, Entity<Self>)> {
        let bounds = Bounds::new(at, Self::window_size(width));
        let options = WindowOptions {
            titlebar: None,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let handle = cx
            .open_window(options, |_, cx| cx.new(|_| Self::new(title, icon, width)))
            .map_err(|error| tracing::warn!(%error, "cannot make the dragged tab's window"))
            .ok()?;
        let entity = handle.entity(cx).ok()?;
        Some((handle, entity))
    }
}

impl Render for TabGhost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let reduced = motion::reduced(cx);
        // 0 to 1 over the quick timing; reduced motion is simply there.
        let timing = motion::timing_for(motion::QUICK, reduced);
        let t = match self.shown {
            Some(since) if !reduced => Tween::new(since, timing).at(Instant::now()),
            _ => None,
        };
        let progress = match (self.shown, t) {
            (None, _) => 0.0,
            (Some(_), Some(t)) => t,
            (Some(_), None) => 1.0,
        };
        if t.is_some() {
            window.request_animation_frame();
        }
        let scale = motion::lerp(FROM_SCALE, 1.0, progress);
        let plate_w = self.width * scale;
        let card_w = card_width() * scale;
        let ink = colors.ink;

        let plate = div()
            .flex()
            .flex_row()
            .items_center()
            .w(px(plate_w))
            .h(px(f32::from(sizes::CONTROL) * scale))
            .pl(space::S12)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .bg(colors.raised)
            .border_1()
            .border_color(theme.edge())
            .shadow(elevation::popover(theme.appearance, &colors))
            .overflow_hidden()
            .child(
                svg()
                    .path(self.icon.map_or(icon::FOLDER, Icon::path))
                    .size(metrics::ICON_SMALL)
                    .flex_none()
                    .text_color(ink),
            )
            .child(
                crate::components::middle_text::end_line(self.title.clone())
                    .flex_1()
                    .text_color(ink),
            );

        // A window in miniature: a bar, then the folder's icon and name on the body.
        let card = div()
            .flex()
            .flex_col()
            .w(px(card_w))
            .h(px(card_height() * scale))
            .mt(px(gap()))
            .rounded(theme.shape.radius_large)
            .bg(colors.chrome)
            .border_1()
            .border_color(theme.edge())
            .shadow(elevation::popover(theme.appearance, &colors))
            .overflow_hidden()
            .child(
                div()
                    .h(px(f32::from(sizes::TAB_GHOST_CARD_BAR) * scale))
                    .w_full()
                    .bg(colors.tab_inactive),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(space::S8)
                    .child(
                        svg()
                            .path(self.icon.map_or(icon::FOLDER, Icon::path))
                            .size(sizes::TAB_GHOST_ICON)
                            .text_color(colors.ink3),
                    )
                    .child(
                        crate::components::middle_text::end_line(self.title.clone())
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink3)
                            .max_w(px(card_w) - space::S24),
                    ),
            );

        let body: Div = div().flex().flex_col().child(plate).child(card);
        div()
            .size_full()
            .p(px(margin()))
            .opacity(progress)
            .child(body)
    }
}
