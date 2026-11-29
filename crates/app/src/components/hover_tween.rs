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


//! A tweened hover (y2 U2). GPUI's `.hover()` switches at once; [`hover_tween`] cross-fades the
//! background between its resting and hovered colour over `motion::QUICK` (at once with reduced
//! motion). Use it for buttons, rows and tabs.
//!
//! The hover state lives in keyed element state, so the caller keeps no field. Nothing animates
//! until the pointer has first crossed the element, so a freshly drawn element never flashes.

use gpui::{
    Animation, AnimationExt, AnyElement, App, Hsla, InteractiveElement, IntoElement,
    Stateful, StatefulInteractiveElement, Styled, Window,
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

/// `element` with `rest` as its background, fading to `over` while the pointer is on it. The
/// element needs its own id (it is a `Stateful`); `name` and `index` name the state and the animation:
/// unique per element (the name for the kind, the index for the sibling).
pub fn hover_tween<E>(
    element: Stateful<E>,
    name: &'static str,
    index: usize,
    rest: Hsla,
    over: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement
where
    E: gpui::Element + InteractiveElement + gpui::Styled + IntoElement + 'static,
    Stateful<E>: StatefulInteractiveElement + gpui::Styled + IntoElement,
{
    let state = window.use_keyed_state((name, index), cx, |_, _| HoverState::default());
    let now = *state.read(cx);
    let writer = state.clone();
    let element = element.on_hover(move |over, _, cx| {
        writer.update(cx, |s, cx| {
            if s.over != *over {
                *s = HoverState {
                    over: *over,
                    touched: true,
                };
                cx.notify();
            }
        });
    });
    let (from, to) = if now.over { (rest, over) } else { (over, rest) };
    if !now.touched {
        return element.bg(rest).into_any_element();
    }
    let reduced = motion::reduced(cx);
    if reduced {
        return element.bg(to).into_any_element();
    }
    let animation: Animation = motion::QUICK.animation();
    element
        .with_animation(
            (name, index * 2 + usize::from(now.over)),
            animation,
            move |element, t| element.bg(tween_colour(from, to, t)),
        )
        .into_any_element()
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
