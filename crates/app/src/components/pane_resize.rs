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

//! The width of the right preview pane, dragged by its left edge like the sidebar (X4 item 13).
//!
//! Saved as `details.width`. The pane is at least [`MIN_WIDTH`] and at most half the window; the
//! width is this window's own ([`crate::state::window_layout::WindowLayout`]) and is saved as the default for new windows.

use gpui::{
    AppContext, Context, CursorStyle, Div, Entity, InteractiveElement, IntoElement, Render,
    Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::state::window_layout::WindowLayout;
use crate::theme::Colors;
use crate::theme::scale::size;

/// The narrowest the pane is dragged to.
pub const MIN_WIDTH: f32 = 240.;
/// How wide the drag handle's hit area is.
const HANDLE: f32 = 8.;

/// The default width, before anything is saved and after a double click on the handle.
pub fn default_width() -> f32 {
    f32::from(size::DETAILS)
}

/// `width` kept between the minimum and half of a window `window` pixels wide (never below the
/// minimum, so a very narrow window still gets a usable pane).
pub fn clamp(width: f32, window: f32) -> f32 {
    let widest = (window / 2.).max(MIN_WIDTH);
    if width.is_finite() {
        width.clamp(MIN_WIDTH, widest)
    } else {
        default_width().clamp(MIN_WIDTH, widest)
    }
}

/// The saved width text as a number; the default when absent or not a number.
pub fn saved_width(text: Option<&str>) -> f32 {
    text.and_then(|text| text.trim().parse::<f32>().ok())
        .filter(|width| width.is_finite())
        .unwrap_or_else(default_width)
}

/// What a drag of the handle carries.
pub struct ResizePane;

/// The drag shows nothing of its own: the pane itself follows the pointer.
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The handle on the pane's left edge. It sits inside the edge and takes no layout.
pub fn handle(colors: &Colors, layout: Entity<WindowLayout>) -> Stateful<Div> {
    let line = colors.line;
    div()
        .id("details-resize")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(HANDLE))
        .cursor(CursorStyle::ResizeLeftRight)
        .hover(move |style| style.bg(line.opacity(0.5)))
        .on_drag(ResizePane, |_, _, _, cx| cx.new(|_| NoGhost))
        .on_click(move |event, window, cx| {
            if event.click_count() == 2 {
                let window_width = f32::from(window.viewport_size().width);
                layout.update(cx, |layout, cx| {
                    layout.follow_details(default_width(), window_width, cx);
                    layout.finish_drags(cx);
                });
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_stays_between_the_minimum_and_half_the_window() {
        assert_eq!(clamp(300., 1200.), 300.);
        assert_eq!(clamp(100., 1200.), MIN_WIDTH);
        assert_eq!(clamp(5000., 1200.), 600.);
        // A window narrower than twice the minimum still gets the minimum.
        assert_eq!(clamp(400., 300.), MIN_WIDTH);
        assert_eq!(clamp(f32::NAN, 1200.), 300.);
        assert_eq!(saved_width(Some("wide")), 300.);
        assert_eq!(saved_width(Some("inf")), 300.);
        assert_eq!(saved_width(Some("410")), 410.);
    }
}
