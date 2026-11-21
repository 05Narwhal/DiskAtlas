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
//! width being dragged lives in a global until the button goes up.

use gpui::{
    App, AppContext, Context, CursorStyle, Div, DragMoveEvent, Global, InteractiveElement,
    IntoElement, Pixels, Render, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::state::settings::{SettingValue, Settings};
use crate::theme::Colors;
use crate::theme::scale::size;

/// The narrowest the pane is dragged to.
pub const MIN_WIDTH: f32 = 240.;
/// How wide the drag handle's hit area is.
const HANDLE: f32 = 8.;

const KEY: &str = "details.width";

#[derive(Clone, Copy)]
struct LiveWidth(f32);

impl Global for LiveWidth {}

/// The default width, before anything is saved and after a double click on the handle.
fn default_width() -> f32 {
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

/// The width of the pane now in a window `window` wide: the dragged one, else the saved one.
pub fn width(window: Pixels, cx: &App) -> Pixels {
    let live = cx.try_global::<LiveWidth>().map(|live| live.0);
    let width = live.unwrap_or_else(|| saved_width(Settings::get(cx).text_of(KEY)));
    px(clamp(width, f32::from(window)))
}

fn set_live(width: f32, window: f32, cx: &mut App) {
    cx.set_global(LiveWidth(clamp(width, window)));
}

/// Writes the dragged width to the settings once the drag is over.
pub fn persist(cx: &mut App) {
    let Some(live) = cx.try_global::<LiveWidth>().map(|live| live.0) else {
        return;
    };
    cx.remove_global::<LiveWidth>();
    let saved = saved_width(Settings::get(cx).text_of(KEY));
    if (live - saved).abs() >= 0.5 {
        let text = if (live - default_width()).abs() < 0.5 {
            String::new()
        } else {
            format!("{live:.0}")
        };
        Settings::set(cx, KEY, SettingValue::Text(text));
    }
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
pub fn handle(colors: &Colors) -> Stateful<Div> {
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
        .on_click(|event, window, cx| {
            if event.click_count() == 2 {
                set_live(default_width(), f32::from(window.viewport_size().width), cx);
                persist(cx);
            }
        })
}

/// Follows the pointer while the handle is dragged; the pane ends at the window's right edge.
pub fn follow_drag(event: &DragMoveEvent<ResizePane>, window: &mut Window, cx: &mut App) {
    let window_width = f32::from(window.viewport_size().width);
    set_live(
        window_width - f32::from(event.event.position.x),
        window_width,
        cx,
    );
    window.refresh();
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
