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

//! The small spinner in the corner of an icon whose thumbnail is being made (X6 Z7). It shows
//! only after a moment, so a cache hit never flashes, and fades out as the picture fades in.

use std::f32::consts::TAU;

use gpui::{
    Animation, AnimationExt as _, AnyElement, ElementId, IntoElement, Transformation, div,
    prelude::*, radians, svg,
};

use crate::assets::icon;
use crate::state::thumbnails::Wait;
use crate::theme::{Colors, metrics, motion};

/// The spinner for the icon of `node`, to be put in a `relative` box: it sits in its bottom
/// right corner. `None` when there is nothing to show. With reduced motion it does not turn.
pub fn thumb_spinner(wait: Wait, node: u64, reduced: bool, colors: &Colors) -> Option<AnyElement> {
    if wait == Wait::None {
        return None;
    }
    let ring = svg()
        .path(icon::SPINNER)
        .size(metrics::THUMB_SPINNER)
        .text_color(colors.ink2);
    let ring = if reduced {
        ring.into_any_element()
    } else {
        ring.with_animation(
            ElementId::from(("thumb-turn", node)),
            Animation::new(motion::SPINNER_TURN).repeat(),
            |ring, t| ring.with_transformation(Transformation::rotate(radians(t * TAU))),
        )
        .into_any_element()
    };
    let disc = div()
        .absolute()
        .right_0()
        .bottom_0()
        .p(metrics::THUMB_SPINNER_PAD)
        .rounded_full()
        .bg(colors.raised)
        .child(ring);
    let fade = motion::QUICK.duration;
    Some(if wait == Wait::Arrived {
        disc.with_animation(
            ElementId::from(("thumb-wait-out", node)),
            Animation::new(fade),
            |disc, t| disc.opacity(1.0 - t),
        )
        .into_any_element()
    } else {
        // Unseen for the delay, then faded in.
        let delay = motion::THUMB_SPINNER_DELAY;
        let total = delay + fade;
        let hidden = delay.as_secs_f32() / total.as_secs_f32();
        disc.with_animation(
            ElementId::from(("thumb-wait", node)),
            Animation::new(total),
            move |disc, t| disc.opacity(((t - hidden) / (1.0 - hidden)).clamp(0.0, 1.0)),
        )
        .into_any_element()
    })
}
