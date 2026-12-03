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

//! A horizontal overlay scrollbar for a list that scrolls sideways (Y4 U3, app design §8). It
//! sits over the bottom edge of the list, takes no room and no clicks while hidden, fades in when
//! the pointer comes near the edge or the list scrolls, and fades out a moment later. The thumb
//! drags; a click on the track pages. It reads and writes the list's own `ScrollHandle`, so the
//! wheel and the touchpad keep working and the header, which follows the same handle, scrolls
//! with it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Render, ScrollHandle, Window, canvas, div, point, prelude::*, px,
};

use crate::theme::{Theme, motion};

/// How tall the strip is in which the pointer wakes the bar.
const WAKE: f32 = 28.0;
/// The bar's thickness at rest, and under the pointer.
const THIN: f32 = 6.0;
const THICK: f32 = 10.0;
/// The gap to the list's edges.
const INSET: f32 = 4.0;
/// The least thumb length.
const MIN_THUMB: f32 = 32.0;
/// How long the bar stays after the last scroll.
const LINGER: Duration = Duration::from_millis(900);

/// Where the thumb sits and how long it is, for a view `view` wide over `content - view = max`.
/// Pure, so it is tested.
pub fn thumb(view: f32, max: f32, offset: f32) -> (f32, f32) {
    let track = (view - 2.0 * INSET).max(1.0);
    let length = (track * view / (view + max)).clamp(MIN_THUMB.min(track), track);
    let along = if max > 0.0 {
        (offset / max).clamp(0.0, 1.0) * (track - length)
    } else {
        0.0
    };
    (INSET + along, length)
}

/// The scroll offset for a thumb whose left edge is at `left`: the inverse of [`thumb`].
pub fn offset_for(view: f32, max: f32, left: f32) -> f32 {
    let track = (view - 2.0 * INSET).max(1.0);
    let (_, length) = thumb(view, max, 0.0);
    let room = (track - length).max(1.0);
    ((left - INSET) / room).clamp(0.0, 1.0) * max
}

pub struct HScrollbar {
    handle: ScrollHandle,
    /// Where the strip was last drawn, for the window-level listeners.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    near: bool,
    last_offset: f32,
    scrolled_at: Option<Instant>,
    /// The pointer's distance from the thumb's left edge while it is dragged.
    grab: Option<f32>,
    /// The fade: opacity `from` at `since`, heading for `on`.
    on: bool,
    from: f32,
    since: Instant,
}

impl HScrollbar {
    pub fn new(handle: ScrollHandle) -> Self {
        Self {
            handle,
            bounds: Rc::new(Cell::new(Bounds::default())),
            near: false,
            last_offset: 0.0,
            scrolled_at: None,
            grab: None,
            on: false,
            from: 0.0,
            since: Instant::now(),
        }
    }

    fn opacity(&self, now: Instant, reduced: bool) -> f32 {
        let to = if self.on { 1.0 } else { 0.0 };
        let length = motion::STANDARD.duration.as_secs_f32();
        let t = if reduced || length <= 0.0 {
            1.0
        } else {
            (now.saturating_duration_since(self.since).as_secs_f32() / length).clamp(0.0, 1.0)
        };
        motion::lerp(self.from, to, t)
    }

    fn set_offset(&self, offset: f32, window: &mut Window) {
        let now = self.handle.offset();
        self.handle.set_offset(point(px(-offset), now.y));
        window.refresh();
    }
}

impl Render for HScrollbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let reduced = motion::reduced(cx);
        let now = Instant::now();
        let view = f32::from(self.handle.bounds().size.width);
        let max = f32::from(self.handle.max_offset().width);
        let offset = -f32::from(self.handle.offset().x);
        let fits = max <= 0.5 || view <= 0.0;

        if (offset - self.last_offset).abs() > 0.01 {
            self.last_offset = offset;
            self.scrolled_at = Some(now);
        }
        let lingering = self
            .scrolled_at
            .is_some_and(|at| now.saturating_duration_since(at) < LINGER);
        let wanted = !fits && (self.near || self.grab.is_some() || lingering);
        if wanted != self.on {
            self.from = self.opacity(now, reduced);
            self.on = wanted;
            self.since = now;
        }
        let opacity = self.opacity(now, reduced);
        let target = if self.on { 1.0 } else { 0.0 };
        if lingering || (opacity - target).abs() > 0.001 {
            window.request_animation_frame();
        }

        let strip = self.bounds.clone();
        let listeners = {
            let this = cx.entity();
            let dragging = self.grab.is_some();
            move |bounds: Bounds<Pixels>, window: &mut Window| {
                strip.set(bounds);
                let near = this.clone();
                let area = strip.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.capture() {
                        return;
                    }
                    near.update(cx, |bar, cx| {
                        let bounds = area.get();
                        let inside = bounds.contains(&event.position);
                        if inside != bar.near {
                            bar.near = inside;
                            cx.notify();
                        }
                        if let Some(grab) = bar.grab {
                            let view = f32::from(bar.handle.bounds().size.width);
                            let max = f32::from(bar.handle.max_offset().width);
                            let left = f32::from(event.position.x - bounds.origin.x) - grab;
                            bar.set_offset(offset_for(view, max, left), window);
                            cx.notify();
                        }
                    });
                });
                if dragging {
                    let ended = this.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase.capture() && event.button == MouseButton::Left {
                            ended.update(cx, |bar, cx| {
                                bar.grab = None;
                                cx.notify();
                            });
                        }
                    });
                }
            }
        };
        let measure = canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, _| listeners(bounds, window),
        )
        .absolute()
        .size_full();

        let root = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(WAKE))
            .child(measure);
        if fits || opacity < 0.01 {
            return root;
        }
        let (left, length) = thumb(view, max, offset);
        let thick = self.near || self.grab.is_some();
        let height = if thick { THICK } else { THIN };
        let this = cx.entity();
        let paging = cx.entity();
        root.child(
            div()
                .id("h-scrollbar-track")
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(THICK + 2.0 * 3.0))
                .opacity(opacity)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    move |event: &MouseDownEvent, window, cx| {
                        paging.update(cx, |bar, cx| {
                            let bounds = bar.bounds.get();
                            let view = f32::from(bar.handle.bounds().size.width);
                            let max = f32::from(bar.handle.max_offset().width);
                            let offset = -f32::from(bar.handle.offset().x);
                            let (left, _) = thumb(view, max, offset);
                            let x = f32::from(event.position.x - bounds.origin.x);
                            let to = if x < left {
                                offset - view
                            } else {
                                offset + view
                            };
                            bar.set_offset(to.clamp(0.0, max), window);
                            cx.notify();
                        });
                        cx.stop_propagation();
                    },
                )
                .child(
                    div()
                        .id("h-scrollbar-thumb")
                        .absolute()
                        .left(px(left))
                        .bottom(px(3.0))
                        .w(px(length))
                        .h(px(height))
                        .rounded(px(height / 2.0))
                        .bg(colors.ink3.opacity(if thick { 0.85 } else { 0.6 }))
                        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                            this.update(cx, |bar, cx| {
                                let origin = bar.bounds.get().origin.x;
                                let view = f32::from(bar.handle.bounds().size.width);
                                let max = f32::from(bar.handle.max_offset().width);
                                let offset = -f32::from(bar.handle.offset().x);
                                let (left, _) = thumb(view, max, offset);
                                bar.grab = Some(f32::from(event.position.x - origin) - left);
                                cx.notify();
                            });
                            cx.stop_propagation();
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_spans_the_track_at_the_ends() {
        let (view, max) = (400.0, 300.0);
        let (left0, length) = thumb(view, max, 0.0);
        assert_eq!(left0, INSET);
        let (left1, _) = thumb(view, max, max);
        assert!((left1 + length - (view - INSET)).abs() < 0.01);
    }

    #[test]
    fn dragging_inverts_the_thumb() {
        let (view, max) = (500.0, 800.0);
        for offset in [0.0, 120.0, 400.0, 800.0] {
            let (left, _) = thumb(view, max, offset);
            assert!((offset_for(view, max, left) - offset).abs() < 0.5);
        }
    }

    #[test]
    fn the_thumb_is_never_shorter_than_the_least() {
        let (_, length) = thumb(300.0, 100_000.0, 0.0);
        assert!(length >= MIN_THUMB);
    }
}
