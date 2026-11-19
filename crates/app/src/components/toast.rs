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

//! The toast: one line at the bottom of the content, with an optional action ("Moved to
//! Recycle Bin · Undo"). It slides up 12 px with a fade, stays [`LIFETIME`], and leaves the same
//! way (`x1-explorer-parity.md` §9). Reduced motion drops the slide and keeps the fade.
//!
//! The state and its frame are pure; the owner draws [`Toast::view`] and asks for another frame
//! while [`Frame::moving`].

use std::time::{Duration, Instant};

use gpui::{AnyElement, App, ClickEvent, IntoElement, SharedString, Window, div, prelude::*, px};

use crate::theme::scale::{elevation, radius, size, space, text};
use crate::theme::{Theme, motion};

/// How long a toast stays before it leaves.
pub const LIFETIME: Duration = Duration::from_secs(5);

/// How far a toast rises as it arrives, and falls as it leaves.
pub const RISE: f32 = 12.0;

/// One toast.
#[derive(Debug, Clone)]
pub struct Toast {
    /// What happened.
    pub text: SharedString,
    /// The label of the action, when there is one.
    pub action: Option<SharedString>,
    born: Instant,
    dismissed: Option<Instant>,
    reduced: bool,
}

/// How a toast is drawn in one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Pixels below its resting place.
    pub offset: f32,
    /// `0.0..=1.0`.
    pub opacity: f32,
    /// Arriving or leaving: the next frame is wanted.
    pub moving: bool,
}

impl Toast {
    /// A toast shown at `now`.
    pub fn new(
        text: impl Into<SharedString>,
        action: Option<&str>,
        now: Instant,
        reduced: bool,
    ) -> Self {
        Self {
            text: text.into(),
            action: action.map(|label| SharedString::from(label.to_owned())),
            born: now,
            dismissed: None,
            reduced,
        }
    }

    /// Starts leaving at `now` (the action was used, or something else took its place).
    pub fn dismiss(&mut self, now: Instant) {
        self.dismissed.get_or_insert(now);
    }

    /// When it starts leaving.
    fn leaves_at(&self) -> Instant {
        let expires = self.born + LIFETIME;
        self.dismissed.map_or(expires, |at| at.min(expires))
    }

    /// The moment it is gone, for scheduling a last redraw.
    pub fn gone_at(&self) -> Instant {
        self.leaves_at()
            + motion::timing_for(motion::STANDARD, self.reduced)
                .exit()
                .duration
    }

    /// The frame at `now`, or `None` once it has left.
    pub fn frame(&self, now: Instant) -> Option<Frame> {
        let rise = if self.reduced { 0.0 } else { RISE };
        let leaves = self.leaves_at();
        if now < leaves {
            let tween = motion::Tween::new(
                self.born,
                motion::timing_for(motion::STANDARD, self.reduced),
            );
            return Some(match tween.at(now) {
                Some(t) => Frame {
                    offset: rise * (1.0 - t),
                    opacity: t,
                    moving: true,
                },
                None => Frame {
                    offset: 0.0,
                    opacity: 1.0,
                    moving: false,
                },
            });
        }
        let exit = motion::timing_for(motion::STANDARD, self.reduced).exit();
        let t = motion::Tween::new(leaves, exit).at(now)?;
        Some(Frame {
            offset: rise * t,
            opacity: 1.0 - t,
            moving: true,
        })
    }

    /// The toast drawn for `frame`; `on_action` runs when its action is pressed.
    pub fn view(
        &self,
        frame: Frame,
        on_action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(space::S16)
            .flex()
            .justify_center()
            .child(
                div()
                    // A press on the pill must not reach the list under it (whose empty area
                    // clears the selection "Show" is about to make).
                    .occlude()
                    .relative()
                    .top(px(frame.offset))
                    .opacity(frame.opacity)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S12)
                    .h(size::CONTROL + space::S8)
                    .pl(space::S16)
                    .pr(space::S8)
                    .rounded(theme.shape.radius_large)
                    .border_1()
                    .border_color(theme.edge())
                    .bg(colors.raised)
                    .shadow(elevation::popover(theme.appearance, &colors))
                    .text_size(text::BODY.size)
                    .text_color(colors.ink)
                    .child(self.text.clone())
                    .children(self.action.clone().map(|label| {
                        div()
                            .id("toast-action")
                            .flex()
                            .items_center()
                            .h(size::CONTROL)
                            .px(space::S12)
                            .rounded(radius::row())
                            .cursor_pointer()
                            .font_weight(text::SMALL_BOLD.weight)
                            .text_color(colors.ink)
                            .hover(move |style| style.bg(colors.hover))
                            .on_click(on_action)
                            .child(label)
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn arrives_rests_then_leaves() {
        let start = Instant::now();
        let toast = Toast::new("Moved", Some("Undo"), start, false);
        let first = toast.frame(start).unwrap();
        assert!(first.moving && first.offset > 11.0 && first.opacity < 0.1);
        let rest = toast.frame(at(start, 2_000)).unwrap();
        assert_eq!((rest.offset, rest.opacity, rest.moving), (0.0, 1.0, false));
        let leaving = toast.frame(at(start, 5_050)).unwrap();
        assert!(leaving.moving && leaving.opacity < 1.0 && leaving.offset > 0.0);
        assert!(toast.frame(at(start, 5_200)).is_none());
    }

    #[test]
    fn dismissing_leaves_at_once_and_only_once() {
        let start = Instant::now();
        let mut toast = Toast::new("Moved", Some("Undo"), start, false);
        toast.dismiss(at(start, 1_000));
        toast.dismiss(at(start, 1_050));
        assert!(toast.frame(at(start, 1_300)).is_none());
        assert_eq!(
            toast.gone_at(),
            at(start, 1_000) + motion::STANDARD.exit().duration
        );
    }

    #[test]
    fn reduced_motion_fades_without_moving() {
        let start = Instant::now();
        let toast = Toast::new("Moved", None, start, true);
        for ms in [0, 30, 5_030] {
            assert_eq!(toast.frame(at(start, ms)).map(|f| f.offset), Some(0.0));
        }
    }
}
