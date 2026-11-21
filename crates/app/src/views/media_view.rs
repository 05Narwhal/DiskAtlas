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

//! The player in the Quick Look Preview tab (X2 P3, spec §4.3).
//!
//! [`MediaView`] owns one `media::player::Player`. A timer task polls it: it takes the newest due
//! frame, turns it into a GPUI picture (the previous one's texture is dropped), watches for the
//! end and steps the controls' fade. The player's children die when the view is dropped.
//!
//! Controls: play/pause (click the picture, or `K`), a scrub bar with hover time, `Left` and
//! `Right` for 5 seconds (the panel forwards them), volume, mute (`M`), loop, elapsed and total.
//! They fade out after two idle seconds over a playing video and back in on pointer movement.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, ClickEvent, Context, DispatchPhase, ImageSource, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage,
    ScrollWheelEvent, SharedString, Stateful, StyledImage, Window, canvas, div, img, prelude::*,
    px, relative, svg,
};

use crate::assets::icon;
use crate::media::{
    ffmpeg,
    player::{self, Player},
};
use crate::preview::media::{MediaKind, MediaPreview, clock_text};
use crate::theme::{
    Colors, Theme, fonts, metrics, motion,
    scale::{elevation, radius, space, text},
};
use crate::views::zoom_pan::ZoomPan;

/// Seconds the arrow keys move.
pub const SEEK_STEP: f64 = 5.0;

/// How often the timer runs while a video plays: faster than any frame rate played.
const TICK_PLAYING: Duration = Duration::from_millis(8);

/// How often it runs otherwise.
const TICK_IDLE: Duration = Duration::from_millis(60);

/// How often it runs while the controls fade.
const TICK_FADE: Duration = Duration::from_millis(16);

/// The player of one file.
pub struct MediaView {
    media: MediaPreview,
    player: Option<Arc<Player>>,
    error: Option<SharedString>,
    /// The picture on screen: the newest decoded frame.
    image: Option<Arc<RenderImage>>,
    /// Playback reached the end and stopped (so play starts again from 0).
    ended: bool,
    looping: bool,
    reduced_motion: bool,
    /// The last pointer movement over the player.
    last_activity: Instant,
    /// The pointer is over the control bar.
    over_controls: bool,
    /// Where the pointer was at its last move event over the player.
    pointer: Option<Point<Pixels>>,
    /// The controls have hidden after a pause in movement (W11)...
    hidden: bool,
    /// ...with the pointer here: they come back only after it moves a few pixels from this.
    hide_anchor: Option<Point<Pixels>>,
    /// How visible the controls are, 0 to 1.
    shown: f32,
    last_tick: Instant,
    /// Dragging the scrub knob: the fraction it is at.
    scrub: Option<f32>,
    /// The pointer over the scrub bar: the fraction under it.
    hover: Option<f32>,
    /// Dragging the volume knob.
    volume_drag: bool,
    scrub_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Zoom and pan of the video picture.
    zoom: ZoomPan,
    /// The size of the picture on screen, from the newest frame.
    frame_size: (u32, u32),
    /// The pan drag moved the picture, so the click that ends it is not a play or pause.
    panned: bool,
    /// The failure notice was last drawn (or not): the decoder says so from its own thread.
    failed: bool,
    /// What the last render drew, to skip notifications that change nothing visible.
    drawn: (u32, u64),
    /// Frames shown and time spent preparing them since the last log line.
    shown_frames: u32,
    prep: Duration,
    since_log: Instant,
    /// The centre glyph after a play or pause: when it started and whether it shows play.
    flash: Option<(Instant, bool)>,
}

impl MediaView {
    /// A player for `media`. The file is opened on a background thread; until then the poster
    /// shows. `media.sidecar` must be true.
    pub fn new(media: MediaPreview, cx: &mut Context<Self>) -> Self {
        let reduced_motion = motion::reduced(cx);
        let mut error = None;
        match (ffmpeg::get(), media.path.clone(), media.probe.clone()) {
            (Some(tools), Some(path), Some(probe)) => {
                cx.spawn(async move |this, cx| {
                    let player = cx
                        .background_executor()
                        .spawn(async move { Player::new(tools, &path, &probe) })
                        .await;
                    this.update(cx, |this, cx| {
                        match player {
                            Ok(player) => this.player = Some(Arc::new(player)),
                            Err(message) => this.error = Some(message.into()),
                        }
                        cx.notify();
                    })
                    .ok();
                    // The timer: ends when the view is dropped.
                    while let Ok(next) = this.update(cx, |this, cx| this.tick(cx)) {
                        cx.background_executor().timer(next).await;
                    }
                })
                .detach();
            }
            _ => error = Some("ffmpeg could not read this file.".into()),
        }
        let now = Instant::now();
        // A video fills the stage, however small its pixels.
        Self {
            media,
            player: None,
            error,
            image: None,
            ended: false,
            looping: false,
            reduced_motion,
            last_activity: now,
            over_controls: false,
            pointer: None,
            hidden: false,
            hide_anchor: None,
            shown: 1.0,
            last_tick: now,
            scrub: None,
            hover: None,
            volume_drag: false,
            scrub_bounds: Rc::new(Cell::new(Bounds::default())),
            volume_bounds: Rc::new(Cell::new(Bounds::default())),
            zoom: ZoomPan::filling(),
            frame_size: (0, 0),
            panned: false,
            failed: false,
            drawn: (0, 0),
            shown_frames: 0,
            prep: Duration::ZERO,
            since_log: now,
            flash: None,
        }
    }

    /// Whether this view plays `media`'s file.
    pub fn is_for(&self, media: &MediaPreview) -> bool {
        match (&self.media.path, &media.path) {
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            _ => false,
        }
    }

    /// Stops playing and releases the picture's texture; call before dropping the view.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player.take() {
            player.pause();
        }
        if let Some(image) = self.image.take() {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    /// Play or pause (a finished file starts again).
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player.clone() else {
            return;
        };
        if self.ended {
            player.seek(0.0);
            player.play();
            self.ended = false;
        } else {
            player.toggle();
        }
        let playing = self.ended || player.is_playing();
        self.flash = Some((Instant::now(), playing));
        self.wake();
        cx.notify();
    }

    /// A click or key: the controls come back whatever the pointer did.
    fn wake(&mut self) {
        self.last_activity = Instant::now();
        self.hidden = false;
        self.hide_anchor = None;
    }

    /// The pointer moved to `at`. Controls that are up stay up as long as it moves at all; ones
    /// that have hidden wait for a move of [`metrics::MEDIA_WAKE_DISTANCE`] from where the pointer
    /// was when they hid. Windows sends a move event when a window appears under a resting
    /// pointer; that one has no movement and means nothing (W11).
    fn pointer_moved(&mut self, at: Point<Pixels>) {
        let moved = self.pointer != Some(at);
        self.pointer = Some(at);
        if !moved {
            return;
        }
        if self.hidden
            && let Some(anchor) = self.hide_anchor
            && (f32::from(at.x - anchor.x).hypot(f32::from(at.y - anchor.y)))
                < metrics::MEDIA_WAKE_DISTANCE
        {
            return;
        }
        self.wake();
    }

    /// Zooms the picture by `factor` around its centre (the `+` and `-` keys).
    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        if self.is_video() {
            self.zoom.zoom_at(factor, (0.0, 0.0), self.frame_size);
            cx.notify();
        }
    }

    /// Back to fitted (the `0` key).
    pub fn zoom_fit(&mut self, cx: &mut Context<Self>) {
        if self.is_video() {
            self.zoom.fit();
            cx.notify();
        }
    }

    /// `position` as pixels from the picture stage's centre.
    fn zoom_focus(&self, position: Point<Pixels>) -> (f32, f32) {
        let b = self.zoom.bounds.get();
        (
            f32::from(position.x - b.origin.x) - f32::from(b.size.width) / 2.0,
            f32::from(position.y - b.origin.y) - f32::from(b.size.height) / 2.0,
        )
    }

    /// Moves by `seconds` from the current position.
    pub fn seek_by(&mut self, seconds: f64, cx: &mut Context<Self>) {
        if let Some(player) = &self.player {
            player.seek_by(seconds);
            self.ended = false;
            self.wake();
            cx.notify();
        }
    }

    /// Mutes or unmutes.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        player::set_muted(!player::muted());
        cx.notify();
    }

    fn is_video(&self) -> bool {
        self.media.kind == MediaKind::Video
    }

    /// Where the controls want to be: 1 shown, 0 hidden.
    fn fade_target(&self, playing: bool) -> f32 {
        let up = !self.is_video()
            || !playing
            || self.ended
            || self.scrub.is_some()
            || self.volume_drag
            || self.over_controls
            || self.last_activity.elapsed() < motion::MEDIA_CONTROLS_IDLE;
        if up { 1.0 } else { 0.0 }
    }

    /// One turn of the timer. Returns how long to wait for the next.
    fn tick(&mut self, cx: &mut Context<Self>) -> Duration {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick);
        self.last_tick = now;
        let Some(player) = self.player.clone() else {
            return TICK_IDLE;
        };
        let mut changed = false;
        let failed = player.video_failed();
        if failed != self.failed {
            self.failed = failed;
            changed = true;
        }
        if let Some(frame) = player.take_frame() {
            let started = Instant::now();
            let (w, h) = (frame.width, frame.height);
            self.frame_size = (w, h);
            if let Some(buffer) = image::RgbaImage::from_raw(w, h, frame.bgra) {
                let new = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                if let Some(old) = self.image.replace(new) {
                    cx.defer(move |cx| cx.drop_image(old, None));
                }
                changed = true;
            }
            self.prep += started.elapsed();
            self.shown_frames += 1;
        }
        if self.since_log.elapsed() >= Duration::from_secs(2) {
            if self.shown_frames > 0 {
                tracing::debug!(
                    frames = self.shown_frames,
                    fps = self.shown_frames as f32 / self.since_log.elapsed().as_secs_f32(),
                    prep_us = (self.prep / self.shown_frames).as_micros() as u64,
                    "media: frames shown"
                );
            }
            self.shown_frames = 0;
            self.prep = Duration::ZERO;
            self.since_log = Instant::now();
        }
        let playing = player.is_playing();
        if playing && player.finished() {
            if self.looping {
                player.seek(0.0);
            } else {
                player.pause();
                self.ended = true;
                changed = true;
            }
        }
        // The controls' fade.
        let target = self.fade_target(player.is_playing());
        if target == 0.0 && !self.hidden {
            self.hidden = true;
            self.hide_anchor = self.pointer;
        } else if target > 0.0 && self.hidden {
            self.hidden = false;
            self.hide_anchor = None;
        }
        let before = self.shown;
        if self.reduced_motion {
            self.shown = target;
        } else {
            let step = dt.as_secs_f32() / motion::MEDIA_CONTROLS_FADE.as_secs_f32();
            self.shown = if target > self.shown {
                (self.shown + step).min(target)
            } else {
                (self.shown - step).max(target)
            };
        }
        let flashing = match self.flash {
            Some((at, _)) if at.elapsed() < motion::MEDIA_FLASH => {
                changed = true;
                true
            }
            Some(_) => {
                self.flash = None;
                changed = true;
                false
            }
            None => false,
        };
        // The zoom chip fades by repainting.
        let chip = self.zoom.chip_opacity(self.reduced_motion) > 0.0;
        changed |= chip;
        let fading = flashing || chip || (self.shown - target).abs() > f32::EPSILON;
        changed |= (self.shown - before).abs() > f32::EPSILON;
        // The bar and the clock move only when a pixel or a second does.
        let at = player.position();
        let total = player.duration().unwrap_or(0.0);
        let frac = if total > 0.0 {
            (at / total) as f32
        } else {
            0.0
        };
        let mark = ((frac * 1000.0) as u32, at as u64);
        if mark != self.drawn {
            self.drawn = mark;
            changed = true;
        }
        if changed {
            cx.notify();
        }
        if fading {
            TICK_FADE
        } else if playing && self.is_video() {
            TICK_PLAYING
        } else {
            TICK_IDLE
        }
    }

    /// The fraction of `bounds` that `x` is across.
    fn fraction(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
        let width = f32::from(bounds.size.width);
        if width <= 0.0 {
            return 0.0;
        }
        (f32::from(x - bounds.origin.x) / width).clamp(0.0, 1.0)
    }

    fn set_volume_at(&mut self, x: Pixels) {
        Self::apply_volume(Self::fraction(self.volume_bounds.get(), x));
    }

    fn apply_volume(volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        player::set_volume(volume);
        player::set_muted(volume <= 0.0);
    }

    /// A wheel notch over the volume track: up raises the volume, down lowers it.
    fn wheel_volume(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let notches = f32::from(event.delta.pixel_delta(px(20.0)).y) / 20.0;
        let now = if player::muted() {
            0.0
        } else {
            player::volume()
        };
        Self::apply_volume(now + notches * metrics::MEDIA_VOLUME_WHEEL_STEP);
        self.wake();
        cx.notify();
    }

    /// Whether a drag that follows the pointer anywhere in the window is under way.
    fn dragging(&self) -> bool {
        self.volume_drag || self.scrub.is_some() || self.zoom.dragging()
    }

    /// The pointer moved during a drag: the knob or the picture follows it.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.scrub.is_some() {
            self.scrub = Some(Self::fraction(self.scrub_bounds.get(), position.x));
        }
        if self.volume_drag {
            self.set_volume_at(position.x);
        }
        if self.zoom.dragging() {
            let pointer = (f32::from(position.x), f32::from(position.y));
            if self.zoom.drag_to(pointer, self.frame_size) {
                self.panned = true;
            }
        }
        self.wake();
        cx.notify();
    }

    /// A control-bar button.
    fn button(
        id: &'static str,
        path: &'static str,
        active: bool,
        colors: &Colors,
    ) -> Stateful<gpui::Div> {
        let hover = colors.hover;
        let pressed = colors.field;
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(metrics::MEDIA_BUTTON)
            .rounded(radius::row())
            .cursor_pointer()
            .text_color(if active { colors.ink } else { colors.ink2 })
            .when(active, |button| button.bg(hover))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .child(
                svg()
                    .path(path)
                    .flex_none()
                    .size(metrics::MEDIA_ICON)
                    .text_color(if active { colors.ink } else { colors.ink2 }),
            )
    }

    /// A horizontal track with a filled part and a knob. `frac` is how far it is filled.
    fn track(
        id: &'static str,
        frac: f32,
        bounds: Rc<Cell<Bounds<Pixels>>>,
        colors: &Colors,
    ) -> Stateful<gpui::Div> {
        let measure = canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {})
            .absolute()
            .size_full();
        div()
            .id(id)
            .relative()
            .h(metrics::MEDIA_BUTTON)
            .flex()
            .items_center()
            .cursor_pointer()
            .child(measure)
            .child(
                div()
                    .w_full()
                    .h(metrics::MEDIA_TRACK)
                    .rounded_full()
                    .overflow_hidden()
                    .bg(colors.track)
                    .child(div().h_full().w(relative(frac)).bg(colors.ink2)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(frac))
                    .ml(-(metrics::MEDIA_KNOB / 2.0))
                    .size(metrics::MEDIA_KNOB)
                    .rounded_full()
                    .bg(colors.ink),
            )
    }

    fn clock(label: String, colors: &Colors, align_end: bool) -> gpui::Div {
        let cell = div()
            .flex_none()
            .w(metrics::MEDIA_CLOCK_WIDTH)
            .text_size(text::SMALL.size)
            .text_color(colors.ink2)
            .font(fonts::ui_font())
            .child(SharedString::from(label));
        if align_end {
            cell.flex().justify_end()
        } else {
            cell
        }
    }

    /// The control bar.
    fn controls(
        &self,
        player: &Player,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = Theme::get(cx);
        let (edge, appearance) = (theme.edge(), theme.appearance);
        let total = player.duration().unwrap_or(0.0);
        let at = self
            .scrub
            .map_or_else(|| player.position(), |frac| f64::from(frac) * total);
        let frac = if total > 0.0 {
            (at / total).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let playing = player.is_playing();
        let muted = player::muted();
        let volume = if muted { 0.0 } else { player::volume() };
        let hover_tip = self.hover.filter(|_| total > 0.0).map(|f| {
            div()
                .absolute()
                .bottom(metrics::MEDIA_BUTTON)
                .left(relative(f))
                .ml(-(metrics::MEDIA_CLOCK_WIDTH / 2.0))
                .w(metrics::MEDIA_CLOCK_WIDTH)
                .flex()
                .justify_center()
                .py(space::S2)
                .rounded(radius::mark())
                .bg(colors.raised)
                .border_1()
                .border_color(edge)
                .text_size(text::SMALL.size)
                .text_color(colors.ink)
                .font(fonts::ui_font())
                .child(SharedString::from(clock_text(f64::from(f) * total)))
        });
        let scrub = Self::track("media-scrub", frac, Rc::clone(&self.scrub_bounds), colors)
            .flex_1()
            .min_w_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.scrub = Some(Self::fraction(this.scrub_bounds.get(), event.position.x));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.hover = Some(Self::fraction(this.scrub_bounds.get(), event.position.x));
                cx.notify();
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered && this.hover.take().is_some() {
                    cx.notify();
                }
            }))
            .children(hover_tip);
        let volume_track = Self::track(
            "media-volume",
            volume,
            Rc::clone(&self.volume_bounds),
            colors,
        )
        .flex_none()
        .w(metrics::MEDIA_VOLUME_WIDTH)
        .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
            this.wheel_volume(event, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.volume_drag = true;
                this.set_volume_at(event.position.x);
                cx.notify();
            }),
        );
        let mute_icon = if muted || volume <= 0.0 {
            icon::MEDIA_MUTE
        } else {
            icon::MEDIA_VOLUME
        };
        div()
            .id("media-controls")
            .occlude()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .h(metrics::MEDIA_CONTROLS_HEIGHT)
            .px(space::S12)
            .rounded(radius::field())
            .border_1()
            .border_color(edge)
            .bg(colors.raised)
            .shadow(elevation::popover(appearance, colors))
            .opacity(self.shown)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.over_controls = *hovered;
                cx.notify();
            }))
            .child(
                Self::button(
                    "media-play",
                    if playing {
                        icon::MEDIA_PAUSE
                    } else {
                        icon::MEDIA_PLAY
                    },
                    false,
                    colors,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
            )
            .child(Self::clock(clock_text(at), colors, false))
            .child(scrub)
            .child(Self::clock(clock_text(total), colors, true))
            .child(
                Self::button("media-loop", icon::MEDIA_REPEAT, self.looping, colors).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.looping = !this.looping;
                        cx.notify();
                    }),
                ),
            )
            .when(player.has_sound(), |bar| {
                bar.child(
                    Self::button("media-mute", mute_icon, false, colors)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
                )
                .child(volume_track)
            })
    }

    /// The picture: the newest frame, else the poster, else nothing.
    fn picture(&self, colors: &Colors) -> gpui::Div {
        let source = self
            .image
            .clone()
            .or_else(|| self.media.poster.as_ref().map(|p| Arc::clone(&p.image)));
        let source_missing = source.is_none();
        let zoomed = self.is_video() && self.image.is_some() && !self.zoom.is_fitted();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .when(self.is_video(), |stage| stage.bg(colors.well))
            .when(!self.is_video(), |stage| {
                stage.p(metrics::QUICK_LOOK_IMAGE_INSET)
            })
            .when_some(source, |stage, image| {
                if zoomed {
                    // Zoomed: the picture is placed by hand, the GPU scales the texture.
                    let (w, h) = self.zoom.display_size(self.frame_size);
                    let (pan_x, pan_y) = self.zoom.pan();
                    let (sw, sh) = self.zoom.stage();
                    stage.relative().overflow_hidden().child(
                        img(ImageSource::Render(image))
                            .absolute()
                            .left(px((sw - w) / 2.0 + pan_x))
                            .top(px((sh - h) / 2.0 + pan_y))
                            .w(px(w))
                            .h(px(h)),
                    )
                } else {
                    stage.child(
                        img(ImageSource::Render(image))
                            .object_fit(ObjectFit::Contain)
                            .size_full(),
                    )
                }
            })
            // Sound with no cover: the kind's own icon, big, in place of a picture.
            .when(source_missing && !self.is_video(), |stage| {
                stage.child(
                    svg()
                        .path("icons/kind_audio.svg")
                        .size(metrics::MEDIA_COVER_ICON)
                        .text_color(colors.ink3),
                )
            })
    }

    /// The large play or pause glyph that scales in and fades out after a click. Not hit-tested.
    fn flash_glyph(&self, colors: &Colors) -> Option<gpui::Div> {
        let (at, playing) = self.flash?;
        let t = (at.elapsed().as_secs_f32() / motion::MEDIA_FLASH.as_secs_f32()).min(1.0);
        let opacity = 1.0 - t;
        let scale = if self.reduced_motion {
            1.0
        } else {
            motion::lerp(0.7, 1.15, t)
        };
        let diameter = metrics::MEDIA_FLASH_SIZE * scale;
        Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .opacity(opacity)
                .child(
                    div()
                        .size(diameter)
                        .rounded_full()
                        .bg(colors.well)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path(if playing {
                                    icon::MEDIA_PLAY
                                } else {
                                    icon::MEDIA_PAUSE
                                })
                                .size(diameter * 0.5)
                                .text_color(colors.ink),
                        ),
                ),
        )
    }

    /// The zoom percentage, top right of the picture, while it is up.
    fn zoom_chip(&self, colors: &Colors) -> Option<gpui::Div> {
        let opacity = self.zoom.chip_opacity(self.reduced_motion);
        (opacity > 0.0 && self.frame_size.0 > 0).then(|| {
            div()
                .absolute()
                .top(space::S12)
                .right(space::S12)
                .px(space::S8)
                .py(space::S4)
                .rounded(radius::mark())
                .bg(colors.well)
                .text_color(colors.ink2)
                .text_size(text::SMALL.size)
                .opacity(opacity)
                .child(self.zoom.chip_text(self.frame_size))
        })
    }

    /// The notice over the poster when ffmpeg gave no picture at all: it says what is wrong
    /// instead of leaving a still image that looks like a hung player.
    fn failure(&self, colors: &Colors) -> Option<gpui::Div> {
        let player = self.player.as_ref()?;
        if !player.video_failed() {
            return None;
        }
        let codec = self
            .media
            .probe
            .as_ref()
            .and_then(|probe| probe.video.as_ref())
            .map(|video| video.codec.to_uppercase())
            .filter(|codec| !codec.is_empty());
        let what = match codec {
            Some(codec) => format!("The {codec} picture of this video could not be decoded."),
            None => "The picture of this video could not be decoded.".to_owned(),
        };
        Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .gap(space::S4)
                .items_center()
                .justify_center()
                .bg(colors.well.opacity(0.82))
                .text_color(colors.ink2)
                .text_size(text::SMALL.size)
                .child(SharedString::from(what))
                .child(
                    div()
                        .text_color(colors.ink3)
                        .child("The ffmpeg in use may be too old for this codec."),
                ),
        )
    }

    /// Title, artist, album, codec lines under an audio file's cover.
    fn facts(&self, colors: &Colors) -> gpui::Div {
        let rows = self.media.facts().into_iter().map(|(label, value)| {
            div()
                .flex()
                .gap(space::S8)
                .child(
                    div()
                        .w(metrics::QUICK_LOOK_MEDIA_LABEL)
                        .flex_none()
                        .text_color(colors.ink3)
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.ink2)
                        .child(SharedString::from(value)),
                )
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(space::S4)
            .px(space::S16)
            .pb(space::S8)
            .text_size(text::SMALL.size)
            .children(rows)
    }
}

impl Render for MediaView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors: Colors = Theme::get(cx).colors;
        let root = div()
            .id("media-view")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                this.pointer_moved(event.position);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release_drag));
        if let Some(error) = self.error.clone() {
            return root
                .items_center()
                .justify_center()
                .text_color(colors.ink3)
                .child(error)
                .into_any_element();
        }
        let player = self.player.clone();
        let video = self.is_video();
        let zoom_bounds = self.zoom.bounds.clone();
        let zoomed = self.is_video() && !self.zoom.is_fitted();
        let surface = div()
            .id("media-surface")
            .absolute()
            .size_full()
            .cursor_pointer()
            .when(zoomed, |surface| surface.cursor_grab())
            .when(self.zoom.dragging(), |surface| surface.cursor_grabbing())
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if std::mem::take(&mut this.panned) {
                    // The end of a pan, not a click.
                } else if event.click_count() >= 2 && this.is_video() {
                    // The second click of a double click: take back the play or pause of the
                    // first and toggle fit and 100 % under the pointer.
                    this.toggle(cx);
                    this.flash = None;
                    let at = this.zoom_focus(event.position());
                    this.zoom.toggle_actual(at, this.frame_size);
                    cx.notify();
                } else {
                    this.toggle(cx);
                }
            }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                // Ctrl and the wheel, or a pinch (Windows sends that as Ctrl and the wheel).
                if this.is_video() && event.modifiers.control {
                    let dy = f32::from(event.delta.pixel_delta(px(20.0)).y);
                    let at = this.zoom_focus(event.position);
                    this.zoom.zoom_at(1.0015_f32.powf(dy), at, this.frame_size);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.panned = false;
                    if event.click_count < 2 {
                        this.zoom
                            .begin_drag((f32::from(event.position.x), f32::from(event.position.y)));
                    }
                }),
            )
            .child(self.picture(&colors))
            .child(
                canvas(
                    move |bounds, _, _| zoom_bounds.set(bounds),
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            );
        // A drag follows the pointer over the control bar and out of the window.
        let view = cx.entity();
        let following = self.dragging();
        let follow = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if !following {
                    return;
                }
                let moving = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moving.update(cx, |this, cx| this.drag_to(event.position, cx));
                    }
                });
                let ending = view.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        ending.update(cx, |this, cx| this.end_drag(cx));
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let stage = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(surface)
            .when(video, |stage| stage.children(self.flash_glyph(&colors)))
            .when(video, |stage| stage.children(self.zoom_chip(&colors)))
            .when(video, |stage| stage.children(self.failure(&colors)))
            .when(video, |stage| {
                stage.children(player.as_ref().map(|player| {
                    div()
                        .absolute()
                        .left(space::S12)
                        .right(space::S12)
                        .bottom(space::S12)
                        .child(self.controls(player, &colors, cx))
                }))
            });
        let root = root.child(follow);
        if video {
            root.child(stage).into_any_element()
        } else {
            root.child(stage)
                .child(self.facts(&colors))
                .children(player.as_ref().map(|player| {
                    div()
                        .flex_none()
                        .px(space::S12)
                        .pb(space::S12)
                        .child(self.controls(player, &colors, cx))
                }))
                .into_any_element()
        }
    }
}

impl MediaView {
    /// The mouse button went up: a scrub ends with a seek, a volume drag just ends.
    fn release_drag(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.end_drag(cx);
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.zoom.end_drag();
        if let Some(frac) = self.scrub.take()
            && let Some(player) = &self.player
        {
            let total = player.duration().unwrap_or(0.0);
            player.seek(f64::from(frac) * total);
            self.ended = false;
        }
        self.volume_drag = false;
        cx.notify();
    }
}
