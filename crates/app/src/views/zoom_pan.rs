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

//! Zoom and pan for the Quick Look picture (X3 P1, spec §4.1 item 22).
//!
//! [`ZoomPan`] holds the state and the arithmetic; the panel draws with it. The texture is decoded
//! once: zooming only changes the size and offset it is drawn at, so the GPU scales it and nothing
//! is decoded again per frame.
//!
//! Zoom 1.0 is the fitted size (the old, unzoomed look, never past 2x the picture's own size).
//! The wheel zooms around the pointer, a drag pans, a double click toggles fit and 100 %.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Bounds, Pixels};

use crate::theme::{metrics, motion};

/// The smallest and largest zoom, as a multiple of the fitted size.
pub const MIN_ZOOM: f32 = 1.0;
pub const MAX_ZOOM: f32 = 32.0;

/// How much of the picture must stay on screen when panning, in pixels.
const KEEP_VISIBLE: f32 = 48.0;

/// How long the zoom percentage chip stays up after the last change.
pub const CHIP_HOLD: Duration = Duration::from_millis(900);

/// The state of one picture's zoom.
pub struct ZoomPan {
    zoom: f32,
    /// Offset of the picture's centre from the centre of the stage, in pixels.
    pan: (f32, f32),
    /// Where the pan drag began: pointer position and the pan then.
    drag: Option<((f32, f32), (f32, f32))>,
    /// The last zoom change, for the chip.
    changed: Option<Instant>,
    /// The picture it belongs to (an address), so a new picture starts fitted.
    key: usize,
    /// The stage's bounds, written while painting.
    pub bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The largest scale of zoom 1.0: a still is not drawn past 2x its pixels, a video fills
    /// the stage.
    pub cap: f32,
}

impl Default for ZoomPan {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: (0.0, 0.0),
            drag: None,
            changed: None,
            key: 0,
            bounds: Rc::new(Cell::new(Bounds::default())),
            cap: metrics::QUICK_LOOK_IMAGE_MAX_SCALE,
        }
    }
}

impl ZoomPan {
    /// A zoom whose fitted picture fills the stage however small its pixels (a video).
    pub fn filling() -> Self {
        Self {
            cap: f32::MAX,
            ..Self::default()
        }
    }

    /// Starts fitted when `key` is not the picture it held.
    pub fn follow(&mut self, key: usize) {
        if self.key != key {
            self.key = key;
            self.zoom = 1.0;
            self.pan = (0.0, 0.0);
            self.drag = None;
            self.changed = None;
        }
    }

    #[cfg(test)]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn pan(&self) -> (f32, f32) {
        self.pan
    }

    pub fn is_fitted(&self) -> bool {
        self.zoom <= MIN_ZOOM && self.pan == (0.0, 0.0)
    }

    /// The stage size in pixels.
    pub fn stage(&self) -> (f32, f32) {
        let b = self.bounds.get();
        (f32::from(b.size.width), f32::from(b.size.height))
    }

    /// The scale of zoom 1.0: the picture fitted in the stage, never past its cap. 0 when the
    /// stage or the picture has no size.
    pub fn base_scale(&self, picture: (u32, u32)) -> f32 {
        let (sw, sh) = self.stage();
        if picture.0 == 0 || picture.1 == 0 || sw <= 0.0 || sh <= 0.0 {
            return 0.0;
        }
        (sw / picture.0 as f32)
            .min(sh / picture.1 as f32)
            .min(self.cap)
    }

    /// The picture's size on screen.
    pub fn display_size(&self, picture: (u32, u32)) -> (f32, f32) {
        let s = self.base_scale(picture) * self.zoom;
        (picture.0 as f32 * s, picture.1 as f32 * s)
    }

    /// Zooms by `factor` keeping the point `focus` (pixels from the stage centre) still.
    pub fn zoom_at(&mut self, factor: f32, focus: (f32, f32), picture: (u32, u32)) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let next = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = next / self.zoom;
        self.pan = (
            focus.0 - (focus.0 - self.pan.0) * ratio,
            focus.1 - (focus.1 - self.pan.1) * ratio,
        );
        self.zoom = next;
        self.settle(picture);
    }

    /// Back to fitted.
    pub fn fit(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.drag = None;
        self.changed = Some(Instant::now());
    }

    /// Toggles fitted and 100 % (one picture pixel per screen pixel), around `focus`.
    pub fn toggle_actual(&mut self, focus: (f32, f32), picture: (u32, u32)) {
        let base = self.base_scale(picture);
        if base <= 0.0 {
            return;
        }
        if self.zoom > MIN_ZOOM + 0.01 {
            self.fit();
        } else {
            self.zoom_at(1.0 / base, focus, picture);
        }
    }

    /// Keeps a piece of the picture on screen and snaps a fitted zoom back to the origin.
    fn settle(&mut self, picture: (u32, u32)) {
        self.changed = Some(Instant::now());
        if self.zoom <= MIN_ZOOM {
            self.pan = (0.0, 0.0);
            return;
        }
        let (dw, dh) = self.display_size(picture);
        let (sw, sh) = self.stage();
        let limit = |disp: f32, stage: f32| (disp / 2.0 + stage / 2.0 - KEEP_VISIBLE).max(0.0);
        let (lx, ly) = (limit(dw, sw), limit(dh, sh));
        self.pan = (self.pan.0.clamp(-lx, lx), self.pan.1.clamp(-ly, ly));
    }

    pub fn begin_drag(&mut self, pointer: (f32, f32)) {
        if self.zoom > MIN_ZOOM {
            self.drag = Some((pointer, self.pan));
        }
    }

    pub fn drag_to(&mut self, pointer: (f32, f32), picture: (u32, u32)) -> bool {
        let Some((from, pan)) = self.drag else {
            return false;
        };
        self.pan = (pan.0 + pointer.0 - from.0, pan.1 + pointer.1 - from.1);
        self.settle(picture);
        true
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The chip's opacity now: 1 while held, then fading out; 0 when gone. With reduced motion it
    /// simply disappears at the end of the hold.
    pub fn chip_opacity(&self, reduced: bool) -> f32 {
        let Some(at) = self.changed else { return 0.0 };
        let age = at.elapsed();
        if age < CHIP_HOLD {
            return 1.0;
        }
        if reduced {
            return 0.0;
        }
        let t = (age - CHIP_HOLD).as_secs_f32() / motion::MEDIA_CONTROLS_FADE.as_secs_f32();
        (1.0 - t).max(0.0)
    }

    /// The text of the chip: the picture's scale on screen as a percentage.
    pub fn chip_text(&self, picture: (u32, u32)) -> String {
        let percent = self.base_scale(picture) * self.zoom * 100.0;
        format!("{} %", percent.round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, point, px, size};

    use super::*;

    fn staged(w: f32, h: f32) -> ZoomPan {
        let z = ZoomPan::default();
        z.bounds
            .set(Bounds::new(point(px(0.), px(0.)), size(px(w), px(h))));
        z
    }

    #[test]
    fn a_filling_zoom_fits_a_small_picture_to_the_stage() {
        let still = staged(800.0, 600.0);
        let video = ZoomPan::filling();
        video.bounds.set(still.bounds.get());
        // 160 x 120: a still stops at 2x, a video fills the stage (5x).
        assert!((still.base_scale((160, 120)) - 2.0).abs() < 1e-4);
        assert!((video.base_scale((160, 120)) - 5.0).abs() < 1e-4);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let picture = (1000, 500);
        let mut z = staged(400.0, 400.0);
        let focus = (100.0, 40.0);
        // The picture point under `focus`, in picture pixels, before and after.
        let under = |z: &ZoomPan| {
            let s = z.base_scale(picture) * z.zoom();
            ((focus.0 - z.pan().0) / s, (focus.1 - z.pan().1) / s)
        };
        let before = under(&z);
        z.zoom_at(3.0, focus, picture);
        let after = under(&z);
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
        assert!((z.zoom() - 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn zoom_and_pan_are_bounded() {
        let picture = (100, 100);
        let mut z = staged(400.0, 400.0);
        z.zoom_at(1e9, (0.0, 0.0), picture);
        assert_eq!(z.zoom(), MAX_ZOOM);
        z.zoom_at(f32::NAN, (0.0, 0.0), picture);
        assert_eq!(z.zoom(), MAX_ZOOM);
        z.begin_drag((0.0, 0.0));
        z.drag_to((1e9, -1e9), picture);
        let (dw, dh) = z.display_size(picture);
        assert!(z.pan().0.abs() <= dw / 2.0 + 200.0);
        assert!(z.pan().1.abs() <= dh / 2.0 + 200.0);
        // Zooming back out to fit also recentres.
        z.zoom_at(1e-9, (0.0, 0.0), picture);
        assert!(z.is_fitted());
    }

    #[test]
    fn double_click_toggles_fit_and_actual_size() {
        let picture = (2000, 1000);
        let mut z = staged(500.0, 500.0);
        z.toggle_actual((0.0, 0.0), picture);
        let (w, _) = z.display_size(picture);
        assert!(
            (w - 2000.0).abs() < 0.5,
            "100 % is one pixel per pixel: {w}"
        );
        z.toggle_actual((0.0, 0.0), picture);
        assert!(z.is_fitted());
        // No stage yet: nothing happens.
        let mut empty = ZoomPan::default();
        empty.toggle_actual((0.0, 0.0), picture);
        assert!(empty.is_fitted());
    }
}
