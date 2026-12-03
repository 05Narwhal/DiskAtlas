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

//! A tweened hover (y2 U2). GPUI's `.hover()` switches at once; [`hover_fill`] cross-fades a
//! background layer between its resting and hovered colour over `motion::QUICK` (at once with reduced
//! motion). Use it for buttons, rows and tabs.
//!
//! The hover state lives in keyed element state, so the caller keeps no field. Nothing animates
//! until the pointer has first crossed the element, so a freshly drawn element never flashes.

use gpui::{
    Animation, AnimationExt, AnyElement, App, Hsla, InteractiveElement, IntoElement, Pixels,
    Styled, Window, div,
};

use crate::theme::colors::mix;
use crate::theme::motion;

/// What the helper remembers about one element.
#[derive(Clone, Copy, Default)]
struct HoverState {
    over: bool,
    /// The pointer has crossed the element at least once.
    touched: bool,
}

/// The background colour for `t` of the way through a hover change: `from` when it starts, `to`
/// when it ends. Pure, so the end points are testable.
pub fn tween_colour(from: Hsla, to: Hsla, t: f32) -> Hsla {
    mix(from, to, t)
}

/// A hover fill as a layer of its own: the listener to put on the element (which needs a stable id
/// and `.relative()`) and the layer to add as its first child, behind the content. The layer
/// fades between `rest` and `over`; `radius` is the element's corner radius. The fade must not
/// wrap the element itself: an animation wrapper's key is part of the ids under it, so wrapping
/// the element gave it fresh state at every hover change and a pointer that left before moving
/// again never got `on_hover(false)` (X6 Z2, Y4 U3 item 15). `name` and `index` name the state and
/// the animation: unique per element.
pub fn hover_fill(
    name: &'static str,
    index: usize,
    rest: Hsla,
    over: Hsla,
    radius: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> (impl Fn(&bool, &mut Window, &mut App) + 'static, AnyElement) {
    let state = window.use_keyed_state((name, index), cx, |_, _| HoverState::default());
    let now = *state.read(cx);
    let writer = state.clone();
    let listener = move |over: &bool, _: &mut Window, cx: &mut App| {
        writer.update(cx, |s, cx| {
            if s.over != *over {
                *s = HoverState {
                    over: *over,
                    touched: true,
                };
                cx.notify();
            }
        });
    };
    let layer = div()
        .id("hover-fill")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(radius);
    let (from, to) = if now.over { (rest, over) } else { (over, rest) };
    let layer = if !now.touched {
        layer.bg(rest).into_any_element()
    } else if motion::reduced(cx) {
        layer.bg(to).into_any_element()
    } else {
        let animation: Animation = motion::QUICK.animation();
        layer
            .with_animation(
                (name, index * 2 + usize::from(now.over)),
                animation,
                move |layer, t| layer.bg(tween_colour(from, to, t)),
            )
            .into_any_element()
    };
    (listener, layer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tween_runs_from_one_colour_to_the_other() {
        let (a, b) = (gpui::hsla(0., 0., 0., 1.), gpui::hsla(0., 0., 1., 1.));
        assert_eq!(tween_colour(a, b, 0.), a);
        assert!((tween_colour(a, b, 1.).l - b.l).abs() < 1e-3);
        assert!(tween_colour(a, b, 0.5).l > 0.2);
    }
}
