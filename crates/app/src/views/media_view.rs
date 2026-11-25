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
//! [`MediaView`] owns one `media::player::Player`. While a video plays (or its controls fade),
//! GPUI's frame clock drives it: each vblank it takes the frame due for that vblank ([`Cadence`]),
//! turns it into a GPUI picture (the previous one's texture is dropped), watches for the end and
//! steps the controls' fade. Otherwise a timer task does the same, more slowly. The player's
//! children die when the view is dropped.
//!
//! Controls: play/pause (click the picture, or `K`), a scrub bar with hover time, `Left` and
//! `Right` for 5 seconds (the panel forwards them), volume, mute (`M`), loop, elapsed and total.
//! They fade out after two idle seconds over a playing video and back in on pointer movement.

use std::cell::Cell;
use std::io::Read as _;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnimationExt, Bounds, ClickEvent, Context, CursorStyle, DispatchPhase, FontWeight, ImageSource,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels,
    Point, Render, RenderImage, ScrollWheelEvent, SharedString, Stateful, StyledImage,
    Transformation, Window, canvas, div, img, prelude::*, px, radians, relative, svg,
};

use crate::assets::icon;
use crate::media::{
    ffmpeg,
    player::{self, Player},
    subtitles::{self, Background, Cue, Source, Style, Track},
};
use crate::preview::media::{MediaKind, MediaPreview, clock_text};
use crate::state::settings::{SettingValue, Settings};
use crate::theme::{
    Colors, Theme, fonts, metrics, motion,
    scale::{elevation, radius, space, text},
};
use crate::views::zoom_pan::ZoomPan;

/// Seconds the arrow keys move.
pub const SEEK_STEP: f64 = 5.0;

/// How often it runs otherwise.
const TICK_IDLE: Duration = Duration::from_millis(60);

/// How often it runs while the controls fade.
const TICK_FADE: Duration = Duration::from_millis(16);

/// Picks the frames on GPUI's frame clock so each one starts on the same side of a vblank
/// (X7 item 4). A frame is due when the clock plus `lead` has reached it; `lead` moves so a new
/// frame becomes due half a vblank past its time, as far as can be from the vblank on either
/// side, so clock and wake jitter no longer move pictures a vblank early or late.
#[derive(Clone, Copy, Debug)]
struct Cadence {
    /// The last frame callback.
    last: Option<Instant>,
    /// The vblank period, smoothed, in seconds.
    period: f64,
    /// Seconds added to the clock when choosing, within half a period either way.
    lead: f64,
}

impl Default for Cadence {
    fn default() -> Self {
        Self {
            last: None,
            period: 1.0 / 60.0,
            lead: 0.0,
        }
    }
}

impl Cadence {
    /// A frame callback at `now`.
    fn beat(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            let interval = now.saturating_duration_since(last).as_secs_f64();
            // A missed or doubled vblank says nothing about the period.
            if (0.004..0.05).contains(&interval) && interval < self.period * 1.5 {
                self.period += (interval - self.period) * 0.05;
            }
        }
    }

    /// A frame was taken this vblank, `margin` seconds after it became due (clock plus lead
    /// minus its time). Only a frame new this vblank says where the phase is.
    fn settle(&mut self, margin: f64) {
        if (0.0..self.period).contains(&margin) {
            let half = self.period / 2.0;
            self.lead = (self.lead + (half - margin) * 0.1).clamp(-half, half);
        }
    }

    /// The frame clock stopped (paused, hidden): the next beat starts a new interval.
    fn rest(&mut self) {
        self.last = None;
    }
}

/// How lit a skip chevron is when it is not its turn.
const CHEVRON_DIM: f32 = 0.35;

/// The skip chevrons' opacity `elapsed` after the last skip: full while they hold, then fading.
fn skip_opacity(elapsed: Duration) -> f32 {
    let fading = elapsed.saturating_sub(motion::MEDIA_SKIP_HOLD);
    (1.0 - fading.as_secs_f32() / motion::MEDIA_SKIP_FADE.as_secs_f32()).max(0.0)
}

/// The skip chevrons since the last skip (X7 item 1).
#[derive(Clone, Copy)]
struct Skip {
    /// When the last skip was.
    at: Instant,
    forward: bool,
    /// The seconds skipped so far in this run.
    total: f64,
    /// When the run before it started, when it went the same way while the chevrons were up:
    /// its chevrons dim out under the new run instead of dropping.
    before: Option<Instant>,
    /// The chevrons' opacity at the press, which rises from there.
    from: f32,
}

impl Skip {
    /// The skip after a press of `seconds` (negative is back) at `now`, following `last`.
    fn press(last: Option<Skip>, seconds: f64, now: Instant, reduced: bool) -> Skip {
        let forward = seconds >= 0.0;
        let up = last
            .filter(|l| l.forward == forward)
            .map(|l| (l, l.opacity(now, reduced)))
            .filter(|(_, o)| *o > 0.0);
        match up {
            Some((l, opacity)) => Skip {
                at: now,
                forward,
                total: l.total + seconds.abs(),
                before: Some(l.at),
                from: opacity,
            },
            None => Skip {
                at: now,
                forward,
                total: seconds.abs(),
                before: None,
                from: if reduced { 1.0 } else { 0.0 },
            },
        }
    }

    /// The chevrons' opacity at `now`: rising from `from`, holding, then fading.
    fn opacity(&self, now: Instant, reduced: bool) -> f32 {
        let elapsed = now.saturating_duration_since(self.at);
        let rise = if reduced {
            1.0
        } else {
            (elapsed.as_secs_f32() / motion::MEDIA_SKIP_RISE.as_secs_f32()).min(1.0)
        };
        motion::lerp(self.from, 1.0, rise).min(skip_opacity(elapsed))
    }

    /// How lit chevron `index` (0 is the first in the skip direction) is at `now`, from
    /// `CHEVRON_DIM` to 1: the brighter of this run and the one before.
    fn light(&self, index: usize, now: Instant, reduced: bool) -> f32 {
        let run = |at: Instant| chevron_light(index, now.saturating_duration_since(at), reduced);
        let before = self.before.map(run).unwrap_or(CHEVRON_DIM);
        run(self.at).max(before)
    }
}

/// How far in pixels a chevron lit at `light` has travelled in the skip direction.
fn chevron_travel(light: f32, reduced: bool) -> f32 {
    if reduced {
        return 0.0;
    }
    metrics::MEDIA_SKIP_TRAVEL * ((light - CHEVRON_DIM) / (1.0 - CHEVRON_DIM)).clamp(0.0, 1.0)
}

/// How lit chevron `index` (0 is the first in the skip direction) is `elapsed` after a skip.
/// Each lights quickly and dims slowly, one stagger after the one before. With reduced motion
/// all three stand still.
fn chevron_light(index: usize, elapsed: Duration, reduced: bool) -> f32 {
    if reduced {
        return 1.0;
    }
    let Some(since) = elapsed.checked_sub(motion::MEDIA_SKIP_STAGGER * index as u32) else {
        return CHEVRON_DIM;
    };
    let t = since.as_secs_f32() / motion::MEDIA_SKIP_PULSE.as_secs_f32();
    if t >= 1.0 {
        return CHEVRON_DIM;
    }
    let level = if t < 1.0 / 3.0 {
        t * 3.0
    } else {
        (1.0 - t) * 1.5
    };
    motion::lerp(CHEVRON_DIM, 1.0, level)
}

/// The subtitles of one video (W13).
#[derive(Default)]
struct Subs {
    /// The CC menu's entries: the video's own tracks, then the files next to it.
    tracks: Vec<Track>,
    /// The track shown, by index in `tracks`; `None` is off.
    choice: Option<usize>,
    /// The chosen track's cues, when it is text. Drawn by us.
    cues: Arc<Vec<Cue>>,
    /// Bumped at each choice: a result for an older one is dropped.
    generation: u64,
    /// The chosen track's text is being extracted.
    loading: bool,
    /// The chosen track could not be read.
    failed: bool,
    /// The CC menu is open.
    open: bool,
    /// How many times it has opened: the key of its fade-in.
    opened: usize,
    /// What the last render drew of the cues showing, to repaint when it changes.
    key: u64,
    /// The stage size the cues were last sized for.
    stage: (f32, f32),
    /// The user chose (or the remembered language was applied): the sidecar scan does not
    /// choose again.
    settled: bool,
}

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
    /// The skip chevrons, while they are up.
    skip: Option<Skip>,
    /// The frame number chip after a frame step: when it was set and the number.
    stepped: Option<(Instant, u64)>,
    subs: Subs,
    /// A picture subtitle stream is burned into the frames now.
    burned: bool,
    /// GPUI's frame clock drives [`Self::tick`] (a callback chain on the window is running).
    on_frames: bool,
    cadence: Cadence,
    /// The controls or a glyph are fading.
    fading: bool,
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
                            Ok(player) => {
                                let player = Arc::new(player);
                                // A track chosen before the file opened burns in from the start.
                                if let Some(Source::Bitmap(stream)) = this
                                    .subs
                                    .choice
                                    .and_then(|n| this.subs.tracks.get(n))
                                    .map(|track| track.source.clone())
                                {
                                    player.set_burn_in(Some(stream));
                                    player.seek(0.0);
                                }
                                // Video and audio always play on open (Y10).
                                player.play();
                                this.player = Some(player);
                            }
                            Err(message) => this.error = Some(message.into()),
                        }
                        cx.notify();
                    })
                    .ok();
                    // The timer: ends when the view is dropped.
                    while let Ok(next) = this.update(cx, |this, cx| this.tick(None, cx)) {
                        cx.background_executor().timer(next).await;
                    }
                })
                .detach();
            }
            _ => error = Some("ffmpeg could not read this file.".into()),
        }
        let now = Instant::now();
        // A video fills the stage, however small its pixels.
        let mut view = Self {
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
            skip: None,
            stepped: None,
            subs: Subs::default(),
            burned: false,
            on_frames: false,
            cadence: Cadence::default(),
            fading: false,
        };
        view.start_subtitles(cx);
        view
    }

    /// Lists the subtitle tracks (the video's own at once, the files next to it from a thread)
    /// and picks the one in the remembered language.
    fn start_subtitles(&mut self, cx: &mut Context<Self>) {
        if !self.is_video() {
            return;
        }
        if let Some(probe) = &self.media.probe {
            self.subs.tracks = subtitles::embedded_tracks(&probe.subtitles);
        }
        self.pick_remembered(cx);
        // Files next to the video: only a file on the host has a folder to look in.
        let Some(path) = self.media.path.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { sidecars_of(&path) })
                .await;
            this.update(cx, |this, cx| {
                if !found.is_empty() {
                    this.subs.tracks.extend(subtitles::file_tracks(&found));
                    this.pick_remembered(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Chooses the track in the language remembered from the last video, unless one was
    /// chosen already.
    fn pick_remembered(&mut self, cx: &mut Context<Self>) {
        if self.subs.settled {
            return;
        }
        let remembered = Settings::get(cx)
            .text_of("ql_subtitle_lang")
            .unwrap_or("off")
            .to_owned();
        if let Some(track) = subtitles::preferred(&self.subs.tracks, &remembered) {
            self.subs.settled = true;
            self.choose_track(Some(track), false, cx);
        }
    }

    /// Shows track `track` (an index of the menu), or none. `remember` stores its language for
    /// the next video.
    fn choose_track(&mut self, track: Option<usize>, remember: bool, cx: &mut Context<Self>) {
        let track = track.filter(|n| *n < self.subs.tracks.len());
        self.subs.generation += 1;
        self.subs.choice = track;
        self.subs.cues = Arc::new(Vec::new());
        self.subs.loading = false;
        self.subs.failed = false;
        self.subs.open = false;
        if remember {
            self.subs.settled = true;
            let language = track
                .and_then(|n| self.subs.tracks[n].language.as_deref())
                .map_or_else(|| "off".to_owned(), subtitles::language_name);
            Settings::set(cx, "ql_subtitle_lang", SettingValue::Text(language));
        }
        let source = track.map(|n| self.subs.tracks[n].source.clone());
        let burn = match &source {
            Some(Source::Bitmap(stream)) => Some(*stream),
            _ => None,
        };
        if let Some(player) = &self.player {
            // The burn-in changes the frames: go on from where it is.
            let changed = burn.is_some() || self.burned;
            player.set_burn_in(burn);
            if changed {
                player.seek(player.position());
            }
        }
        self.burned = burn.is_some();
        let generation = self.subs.generation;
        let (Some(source), Some(path)) = (source, self.media.path.clone()) else {
            cx.notify();
            return;
        };
        if matches!(source, Source::Bitmap(_)) {
            cx.notify();
            return;
        }
        self.subs.loading = true;
        cx.spawn(async move |this, cx| {
            let cues = cx
                .background_executor()
                .spawn(async move { load_cues(&source, &path) })
                .await;
            this.update(cx, |this, cx| {
                if this.subs.generation != generation {
                    return;
                }
                this.subs.loading = false;
                match cues {
                    Some(cues) => this.subs.cues = Arc::new(cues),
                    None => this.subs.failed = true,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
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

    /// A zoom key: around the pointer when it is over the picture (`pointer` in window
    /// coordinates), else around the centre (Y11, item 15).
    pub fn zoom_by_at(&mut self, factor: f32, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        if self.is_video() {
            let at = if self.zoom.bounds.get().contains(&pointer) {
                self.zoom_focus(pointer)
            } else {
                (0.0, 0.0)
            };
            self.zoom.zoom_at(factor, at, self.frame_size);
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
            // A skip in the same direction while the chevrons are up adds to their count.
            self.skip = Some(Skip::press(
                self.skip,
                seconds,
                Instant::now(),
                self.reduced_motion,
            ));
            self.stepped = None;
            self.wake();
            cx.notify();
        }
    }

    /// Pauses and moves one picture forward (`direction` 1) or back (-1), and shows the number
    /// of the picture for a moment.
    pub fn step_frame(&mut self, direction: i32, cx: &mut Context<Self>) {
        let (Some(player), true) = (self.player.clone(), self.is_video()) else {
            return;
        };
        let Some(period) = player.frame_period() else {
            return;
        };
        if player.is_playing() {
            player.pause();
        }
        // An accurate seek shows the first picture at or after the target, so aim a quarter of a
        // period early: the target picture, never its neighbour. Rounding the position back
        // gives the same number for the next step.
        let now = (player.position() / period).round();
        let number = (now + f64::from(direction.signum())).max(0.0);
        player.seek((number - 0.25).max(0.0) * period);
        self.ended = false;
        self.skip = None;
        self.stepped = Some((Instant::now(), number as u64));
        self.wake();
        cx.notify();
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
            || self.subs.open
            || self.last_activity.elapsed() < motion::MEDIA_CONTROLS_IDLE;
        if up { 1.0 } else { 0.0 }
    }

    /// GPUI's frame clock is wanted: a video playing, or something fading over one.
    fn wants_frames(&self) -> bool {
        self.is_video()
            && (self.fading
                || self
                    .player
                    .as_ref()
                    .is_some_and(|player| player.is_playing()))
    }

    /// Runs [`Self::tick`] at each of `window`'s frames, before it draws, until the view no
    /// longer wants frames or is dropped.
    fn on_frame(window: &mut Window, view: gpui::WeakEntity<Self>) {
        window.on_next_frame(move |window, cx| {
            let again = view
                .update(cx, |this, cx| {
                    this.tick(Some(Instant::now()), cx);
                    this.on_frames
                })
                .unwrap_or(false);
            if again {
                Self::on_frame(window, view);
            }
        });
    }

    /// One turn: of the frame clock (`frame` is when its callback ran) or of the timer (`None`).
    /// Returns how long the timer waits for the next.
    fn tick(&mut self, frame: Option<Instant>, cx: &mut Context<Self>) -> Duration {
        if frame.is_none() && self.on_frames {
            return TICK_IDLE;
        }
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
        let picked = match frame {
            Some(at) => {
                let interval = self
                    .cadence
                    .last
                    .map(|last| at.saturating_duration_since(last).as_micros() as u64);
                self.cadence.beat(at);
                let lead = self.cadence.lead;
                let picked = player.take_frame_for(lead);
                let position = player.position();
                if let Some(frame) = &picked {
                    self.cadence.settle(position + lead - frame.pts);
                }
                tracing::trace!(
                    target: "media_cadence",
                    interval_us = interval.unwrap_or(0),
                    new = picked.is_some(),
                    margin_us = picked
                        .as_ref()
                        .map_or(0, |f| ((position + lead - f.pts) * 1e6) as i64),
                    lead_us = (lead * 1e6) as i64,
                    pos_us = (position * 1e6) as i64,
                    "beat"
                );
                picked
            }
            None => player.take_frame(),
        };
        if let Some(frame) = picked {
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
        // The skip chevrons and the frame number move by repainting, then are dropped.
        let mut badge = false;
        if let Some(skip) = self.skip {
            if skip_opacity(skip.at.elapsed()) > 0.0 {
                badge = true;
            } else {
                self.skip = None;
            }
            changed = true;
        }
        if let Some((at, _)) = self.stepped {
            if at.elapsed() < motion::MEDIA_SKIP {
                badge = true;
            } else {
                self.stepped = None;
            }
            changed = true;
        }
        let flashing = flashing || badge;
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
        // A cue comes and goes between two seconds: repaint when the set showing changes.
        let key = subtitles::active(&self.subs.cues, at)
            .iter()
            .fold(0u64, |key, cue| key.rotate_left(7) ^ cue.start.to_bits());
        if key != self.subs.key {
            self.subs.key = key;
            changed = true;
        }
        // Subtitles are sized from the stage: a resize or fullscreen draws them again.
        let stage = self.zoom.stage();
        if stage != self.subs.stage {
            self.subs.stage = stage;
            changed = true;
        }
        self.fading = fading;
        let wanted = self.wants_frames();
        if frame.is_some() {
            if !wanted {
                self.on_frames = false;
                self.cadence.rest();
            }
        } else if wanted {
            // The next render starts the frame clock.
            changed = true;
        }
        if changed {
            cx.notify();
        }
        if fading { TICK_FADE } else { TICK_IDLE }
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
            .when(self.is_video() && !self.subs.tracks.is_empty(), |bar| {
                bar.child(
                    Self::button(
                        "media-cc",
                        icon::MEDIA_CC,
                        self.subs.choice.is_some() || self.subs.open,
                        colors,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.subs.open = !this.subs.open;
                        this.subs.opened += 1;
                        this.wake();
                        cx.notify();
                    })),
                )
            })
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
    /// In full screen the bands round the video are black, not the theme's well (Y11, item 18).
    fn picture(&self, colors: &Colors, fullscreen: bool) -> gpui::Div {
        let backdrop = if fullscreen {
            colors.stage()
        } else {
            colors.well
        };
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
            .when(self.is_video(), |stage| stage.bg(backdrop))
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

    /// The skip chevrons (X7 item 1): on the third of the picture skipped toward, three
    /// chevrons with no shape behind that light one after another and step a few pixels the
    /// way of the skip, and the seconds of the run small under them. A soft shadow of offset
    /// copies keeps them readable on any picture. Not hit-tested.
    fn skip_ripple(&self, colors: &Colors) -> Option<gpui::Div> {
        let skip = self.skip?;
        let now = Instant::now();
        let reduced = self.reduced_motion;
        let turn = if skip.forward {
            0.0
        } else {
            std::f32::consts::PI
        };
        let sign = if skip.forward { 1.0 } else { -1.0 };
        let shadow = colors.media_shadow();
        // Offsets of the shadow copies: below, a little to each side.
        const SHADOW: [(f32, f32); 4] = [(0.0, 1.0), (0.0, 2.0), (-1.0, 1.5), (1.0, 1.5)];
        let mark = |color: gpui::Hsla| {
            svg()
                .path(icon::CHEVRON)
                .absolute()
                .w(metrics::MEDIA_SKIP_CHEVRON_WIDTH)
                .h(metrics::MEDIA_SKIP_CHEVRON_HEIGHT)
                .text_color(color)
                .with_transformation(Transformation::rotate(radians(turn)))
        };
        let chevrons = (0..3).map(|place| {
            // Back runs right to left, so its first chevron is the rightmost.
            let index = if skip.forward { place } else { 2 - place };
            let light = skip.light(index, now, reduced);
            div()
                .relative()
                .flex_none()
                .w(metrics::MEDIA_SKIP_CHEVRON_WIDTH)
                .h(metrics::MEDIA_SKIP_CHEVRON_HEIGHT)
                .left(px(sign * chevron_travel(light, reduced)))
                .children(
                    SHADOW
                        .map(|(x, y)| mark(shadow.alpha(shadow.a * light)).left(px(x)).top(px(y))),
                )
                .child(mark(colors.on_mark.alpha(light)).left_0().top_0())
        });
        let seconds = SharedString::from(format!("{} s", skip.total.round() as u64));
        let label = |color: gpui::Hsla| {
            div()
                .text_size(text::SMALL.size)
                .text_color(color)
                .child(seconds.clone())
        };
        let count = div()
            .relative()
            .children(SHADOW.map(|(x, y)| label(shadow).absolute().left(px(x)).top(px(y))))
            .child(label(colors.on_mark.alpha(0.8)));
        let group = div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(relative(1.0 / 3.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(space::S8)
            .opacity(skip.opacity(now, reduced))
            .child(div().flex().flex_row().gap(space::S4).children(chevrons))
            .child(count);
        Some(if skip.forward {
            group.right_0()
        } else {
            group.left_0()
        })
    }

    /// The number of the picture after a frame step: a glass chip in the centre that fades out.
    /// Not hit-tested.
    fn frame_chip(&self, colors: &Colors) -> Option<gpui::Div> {
        let (at, number) = self.stepped?;
        let t = (at.elapsed().as_secs_f32() / motion::MEDIA_SKIP.as_secs_f32()).min(1.0);
        Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .opacity(1.0 - t)
                .child(
                    div()
                        .h(metrics::MEDIA_BADGE_HEIGHT)
                        .px(space::S16)
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(colors.well.opacity(0.78))
                        .text_color(colors.ink)
                        .text_size(text::HEADING.size)
                        .font_weight(FontWeight::BOLD)
                        .child(SharedString::from(format!("Frame {}", number + 1))),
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
                .child(div().text_color(colors.ink3).child(if ffmpeg::is_outdated() {
                    "The ffmpeg on this PC is too old and plays H.264 only. Install a current one (winget install Gyan.FFmpeg) and reopen the file."
                } else {
                    "The ffmpeg in use may be too old for this codec."
                })),
        )
    }

    /// The cues showing now, drawn over the picture in the Quick Look › Subtitles style: sized
    /// from the stage's height, placed by each cue's alignment (an ASS `\pos` picks the nearest
    /// of the nine) unless the style overrides styled subtitles. Bottom lines rise above the
    /// control bar while it shows.
    fn subtitle_layers(&self, colors: &Colors, style: &Style) -> Vec<gpui::Div> {
        let Some(player) = self.player.as_ref().filter(|_| !self.subs.cues.is_empty()) else {
            return Vec::new();
        };
        let (_, stage_height) = self.zoom.stage();
        let active = subtitles::active(&self.subs.cues, player.position());
        if active.is_empty() || stage_height <= 0.0 {
            return Vec::new();
        }
        let size = px(stage_height * metrics::MEDIA_SUBTITLE_HEIGHT * style.scale)
            .max(metrics::MEDIA_SUBTITLE_MIN);
        let lift = (metrics::MEDIA_CONTROLS_HEIGHT + space::S12 * 2.0 + space::S8) * self.shown
            + px(stage_height * style.lift);
        let mut layers = Vec::new();
        for align in 1..=9u8 {
            let cues: Vec<&&Cue> = active
                .iter()
                .filter(|cue| placed(cue, style) == align)
                .collect();
            if cues.is_empty() {
                continue;
            }
            let (col, row) = ((align - 1) % 3, (align - 1) / 3); // row 0 is the bottom
            let layer = div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .gap(space::S4)
                .px(metrics::MEDIA_SUBTITLE_MARGIN)
                .pt(metrics::MEDIA_SUBTITLE_MARGIN)
                .pb(metrics::MEDIA_SUBTITLE_MARGIN + if row == 0 { lift } else { px(0.) });
            let layer = match row {
                0 => layer.justify_end(),
                1 => layer.justify_center(),
                _ => layer.justify_start(),
            };
            let layer = match col {
                0 => layer.items_start(),
                1 => layer.items_center(),
                _ => layer.items_end(),
            };
            layers.push(layer.children(cues.into_iter().map(|cue| {
                let (bold, italic) = if style.override_ass {
                    (false, false)
                } else {
                    (cue.bold, cue.italic)
                };
                cue_block(&cue.text, bold, italic, col, size, style, colors)
            })));
        }
        layers
    }

    /// The CC menu above the control bar: Off, then each track.
    fn cc_menu(&self, colors: &Colors, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = Theme::get(cx);
        let (edge, appearance) = (theme.edge(), theme.appearance);
        let row = |id: usize, label: SharedString, note: Option<&'static str>, selected: bool| {
            let hover = colors.hover;
            div()
                .id(("cc-row", id))
                .flex()
                .flex_row()
                .items_center()
                .gap(space::S8)
                .px(space::S12)
                .py(space::S8)
                .rounded(radius::row())
                .cursor_pointer()
                .text_size(text::SMALL.size)
                .text_color(if selected { colors.ink } else { colors.ink2 })
                .when(selected, |row| row.bg(hover))
                .hover(move |style| style.bg(hover))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(note.map(|note| div().text_color(colors.ink3).child(note)))
        };
        let mut rows = vec![
            row(0, "Off".into(), None, self.subs.choice.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.choose_track(None, true, cx)))
                .into_any_element(),
        ];
        for (n, track) in self.subs.tracks.iter().enumerate() {
            let selected = self.subs.choice == Some(n);
            let note = if !selected {
                None
            } else if self.subs.loading {
                Some("Loading…")
            } else if self.subs.failed {
                Some("Could not be read")
            } else {
                None
            };
            rows.push(
                row(n + 1, track.label.clone().into(), note, selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_track(Some(n), true, cx);
                    }))
                    .into_any_element(),
            );
        }
        let menu = div()
            .id("media-cc-menu")
            .occlude()
            .absolute()
            .right(space::S12)
            .bottom(metrics::MEDIA_CONTROLS_HEIGHT + space::S12 * 2.0 + space::S8)
            .w(metrics::MEDIA_SUBTITLE_MENU_WIDTH)
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(space::S4)
            .rounded(radius::field())
            .border_1()
            .border_color(edge)
            // Opaque: it lies over the picture, which would show through the bar's tint.
            .bg(colors.sheet)
            .shadow(elevation::popover(appearance, colors))
            .children(rows);
        if self.reduced_motion {
            menu.into_any_element()
        } else {
            menu.with_animation(
                ("media-cc-open", self.subs.opened),
                motion::QUICK.animation(),
                |menu, delta| menu.opacity(delta),
            )
            .into_any_element()
        }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.on_frames && self.wants_frames() {
            self.on_frames = true;
            Self::on_frame(window, cx.weak_entity());
        }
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
        // In full screen the pointer goes with the controls and comes back on a real move (Y10).
        let hide_cursor = video
            && window.is_fullscreen()
            && self.hidden
            && player.as_ref().is_some_and(|player| player.is_playing());
        let surface = div()
            .id("media-surface")
            .absolute()
            .size_full()
            .cursor_pointer()
            .when(zoomed, |surface| surface.cursor_grab())
            .when(self.zoom.dragging(), |surface| surface.cursor_grabbing())
            .when(hide_cursor, |surface| surface.cursor(CursorStyle::None))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if std::mem::take(&mut this.subs.open) {
                    // A click outside the CC menu closes it and does nothing more.
                    cx.notify();
                } else if std::mem::take(&mut this.panned) {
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
            .child(self.picture(&colors, window.is_fullscreen()))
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
            .when(video, |stage| stage.children(self.skip_ripple(&colors)))
            .when(video, |stage| stage.children(self.frame_chip(&colors)))
            .when(video, |stage| stage.children(self.zoom_chip(&colors)))
            .when(video, |stage| stage.children(self.failure(&colors)))
            .when(video, |stage| {
                stage.children(self.subtitle_layers(&colors, &subtitle_style(Settings::get(cx))))
            })
            .when(video && self.subs.open, |stage| {
                stage.child(self.cc_menu(&colors, cx))
            })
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

/// The Quick Look › Subtitles settings as a [`Style`].
pub fn subtitle_style(settings: &Settings) -> Style {
    Style::from_settings(
        settings.choice_of("ql_sub_size"),
        settings.choice_of("ql_sub_color"),
        settings.choice_of("ql_sub_background"),
        settings.int_of("ql_sub_box_opacity"),
        settings.choice_of("ql_sub_outline"),
        settings.choice_of("ql_sub_font"),
        settings.int_of("ql_sub_position"),
        settings.bool_of("ql_sub_override_ass"),
    )
}

/// The numpad cell a cue is drawn in: the bottom centre when the style overrides the file.
fn placed(cue: &Cue, style: &Style) -> u8 {
    if style.override_ass {
        2
    } else {
        cue_alignment(cue)
    }
}

/// The typeface for "System" in Settings.
const SYSTEM_FONT: &str = if cfg!(windows) {
    "Segoe UI"
} else if cfg!(target_os = "macos") {
    "Helvetica Neue"
} else {
    "sans-serif"
};

/// One cue (or the settings page's preview line): the letters in the style's colour, over their
/// background (none, a shadow, a box) and an outline of copies in the stage's dark.
pub fn cue_block(
    text: &str,
    bold: bool,
    italic: bool,
    col: u8,
    size: Pixels,
    style: &Style,
    colors: &Colors,
) -> gpui::Div {
    let lines = |color: gpui::Hsla| {
        let block = div()
            .flex()
            .flex_col()
            .text_size(size)
            .line_height(size * 1.25)
            .text_color(color)
            .when(style.system_font, |d| d.font_family(SYSTEM_FONT))
            .when(bold, |d| d.font_weight(FontWeight::BOLD))
            .when(italic, |d| d.italic());
        let block = match col {
            0 => block.items_start().text_left(),
            1 => block.items_center().text_center(),
            _ => block.items_end().text_right(),
        };
        block.children(
            text.lines()
                .map(|line| div().child(SharedString::from(line.to_owned()))),
        )
    };
    let dark = colors.stage();
    let mut copies = Vec::new();
    if let Background::Shadow = style.background {
        for dx in [-1.0, 0.0, 1.0] {
            copies.push(
                lines(dark.opacity(0.45))
                    .absolute()
                    .left(px(dx * 1.5))
                    .top(px(3.0))
                    .w_full(),
            );
        }
    }
    if style.outline > 0.0 {
        let d = px(style.outline);
        for (dx, dy) in [
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (-1.0, 0.0),
            (1.0, 0.0),
            (-1.0, 1.0),
            (0.0, 1.0),
            (1.0, 1.0),
        ] {
            copies.push(lines(dark).absolute().left(d * dx).top(d * dy).w_full());
        }
    }
    let letters: gpui::Hsla = gpui::rgb(style.color).into();
    let inner = div()
        .relative()
        .flex_none()
        .children(copies)
        .child(lines(letters));
    match style.background {
        Background::Boxed(opacity) => div()
            .flex_none()
            .px(space::S8)
            .py(space::S4)
            .rounded(radius::row())
            .bg(dark.opacity(opacity))
            .child(inner),
        _ => inner,
    }
}

/// The numpad alignment (1 to 9) a cue is drawn at: its own, or for an exact ASS position the
/// nearest of the nine places.
fn cue_alignment(cue: &Cue) -> u8 {
    if let Some((x, y)) = cue.pos {
        let third = |v: f32| {
            if v < 0.34 {
                0u8
            } else if v > 0.66 {
                2
            } else {
                1
            }
        };
        // Rows count from the bottom, as the numpad does.
        return (2 - third(y)) * 3 + third(x) + 1;
    }
    if (1..=9).contains(&cue.align) {
        cue.align
    } else {
        2
    }
}

/// The subtitle files next to `video` (none when its folder cannot be listed).
fn sidecars_of(video: &Path) -> Vec<subtitles::Sidecar> {
    let (Some(dir), Some(name)) = (
        video.parent(),
        video.file_name().and_then(|name| name.to_str()),
    ) else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let names: Vec<String> = read
        .filter_map(Result::ok)
        .take(50_000)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    let mut found = subtitles::sidecars(dir, name, &names);
    found.truncate(16);
    found
}

/// The cues of `source`, read off the UI thread; `None` when it cannot be read.
fn load_cues(source: &Source, video: &Path) -> Option<Vec<Cue>> {
    let bytes = match source {
        Source::Text { stream, ass } => ffmpeg::get()?
            .extract_subtitle(video, *stream, *ass, None)
            .ok()?,
        Source::File(path) => {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .ok()?
                .take(subtitles::MAX_INPUT as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            bytes
        }
        Source::Bitmap(_) => return None,
    };
    Some(subtitles::parse(&bytes))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skip_chevrons_hold_then_fade() {
        let ms = Duration::from_millis;
        assert_eq!(skip_opacity(ms(0)), 1.0);
        assert_eq!(skip_opacity(motion::MEDIA_SKIP_HOLD), 1.0);
        let half = motion::MEDIA_SKIP_HOLD + motion::MEDIA_SKIP_FADE / 2;
        assert!((skip_opacity(half) - 0.5).abs() < 0.01);
        assert_eq!(
            skip_opacity(motion::MEDIA_SKIP_HOLD + motion::MEDIA_SKIP_FADE),
            0.0
        );
        assert_eq!(skip_opacity(ms(60_000)), 0.0);
        // About half a second after the last press they are going.
        assert!(motion::MEDIA_SKIP_HOLD + motion::MEDIA_SKIP_FADE <= ms(700));
    }

    #[test]
    fn the_chevrons_light_one_after_another() {
        // About 120 ms each, the next starting before the last ends.
        let ms = Duration::from_millis;
        assert!(motion::MEDIA_SKIP_PULSE.abs_diff(ms(120)) <= ms(20));
        assert!(motion::MEDIA_SKIP_STAGGER < motion::MEDIA_SKIP_PULSE);
        let peak =
            |index: usize| motion::MEDIA_SKIP_STAGGER * index as u32 + motion::MEDIA_SKIP_PULSE / 3;
        for lit in 0..3 {
            for other in 0..3 {
                let level = chevron_light(other, peak(lit), false);
                assert!((CHEVRON_DIM..=1.0).contains(&level));
                if other == lit {
                    assert!(
                        (level - 1.0).abs() < 0.01,
                        "chevron {lit} at its peak: {level}"
                    );
                    let travel = chevron_travel(level, false);
                    assert!((travel - metrics::MEDIA_SKIP_TRAVEL).abs() < 0.1);
                } else {
                    assert!(level < 0.99, "chevron {other} while {lit} peaks: {level}");
                }
            }
        }
        // Before its turn and after the run, a chevron is dim and has not moved.
        assert_eq!(chevron_light(2, Duration::ZERO, false), CHEVRON_DIM);
        assert_eq!(chevron_light(0, Duration::from_secs(1), false), CHEVRON_DIM);
        assert_eq!(chevron_travel(CHEVRON_DIM, false), 0.0);
        // Reduced motion: all three at full strength together, no travel.
        for index in 0..3 {
            assert_eq!(chevron_light(index, Duration::ZERO, true), 1.0);
        }
        assert_eq!(chevron_travel(1.0, true), 0.0);
    }

    /// 30 fps on 60 Hz: frames first due just past a vblank (the jittery place) end up due half
    /// a vblank past it, and a frame that came late does not move the phase.
    #[test]
    fn the_cadence_moves_new_frames_to_mid_vblank() {
        let mut cadence = Cadence::default();
        let period = cadence.period;
        let start = Instant::now();
        for n in 0..240u32 {
            cadence.beat(start + Duration::from_secs_f64(f64::from(n) * period));
        }
        assert!((cadence.period - period).abs() < 1e-6);
        // The clock at frame k's first due vblank is its time plus 0.5 ms, before any lead.
        for _ in 0..120 {
            cadence.settle(0.0005 + cadence.lead);
        }
        let margin = 0.0005 + cadence.lead;
        assert!((margin - period / 2.0).abs() < 0.001, "margin {margin}");
        let settled = cadence.lead;
        cadence.settle(period * 1.2);
        cadence.settle(-0.002);
        assert_eq!(cadence.lead, settled);
        assert!(cadence.lead.abs() <= period / 2.0);
    }

    #[test]
    fn a_missed_vblank_does_not_stretch_the_period() {
        let mut cadence = Cadence::default();
        let period = cadence.period;
        let start = Instant::now();
        cadence.beat(start);
        cadence.beat(start + Duration::from_secs_f64(period * 2.0));
        cadence.rest();
        cadence.beat(start + Duration::from_secs(5));
        assert_eq!(cadence.period, period);
    }

    #[test]
    fn a_repeated_skip_adds_up_and_restarts_without_a_jump() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let first = Skip::press(None, 10.0, t0, false);
        assert_eq!(first.total, 10.0);
        // A fresh run rises from nothing.
        assert_eq!(first.opacity(t0, false), 0.0);
        assert_eq!(first.opacity(t0 + motion::MEDIA_SKIP_RISE, false), 1.0);
        // A second press mid-run, the third chevron lit: it stays as lit, and the count adds.
        let t1 = t0 + motion::MEDIA_SKIP_STAGGER * 2 + motion::MEDIA_SKIP_PULSE / 3;
        let lit = first.light(2, t1, false);
        let second = Skip::press(Some(first), 10.0, t1, false);
        assert_eq!(second.total, 20.0);
        assert!((second.light(2, t1, false) - lit).abs() < 1e-6);
        assert_eq!(second.opacity(t1, false), 1.0);
        // A press while they fade comes up from where they were.
        let t2 = t1 + motion::MEDIA_SKIP_HOLD + motion::MEDIA_SKIP_FADE / 2;
        let fading = second.opacity(t2, false);
        let third = Skip::press(Some(second), 10.0, t2, false);
        assert_eq!(third.total, 30.0);
        assert!((third.opacity(t2, false) - fading).abs() < 1e-6);
        // The other way starts a new count; so does a press after they have gone.
        assert_eq!(Skip::press(Some(third), -10.0, t2, false).total, 10.0);
        assert_eq!(
            Skip::press(Some(third), 10.0, t2 + ms(5_000), false).total,
            10.0
        );
        // Reduced motion: no rise.
        assert_eq!(Skip::press(None, 10.0, t0, true).opacity(t0, true), 1.0);
    }

    fn cue(align: u8, pos: Option<(f32, f32)>) -> Cue {
        Cue {
            start: 0.0,
            end: 1.0,
            text: "x".into(),
            align,
            pos,
            bold: false,
            italic: false,
        }
    }

    #[test]
    fn a_cue_lands_in_one_of_nine_places() {
        assert_eq!(cue_alignment(&cue(2, None)), 2);
        assert_eq!(cue_alignment(&cue(8, None)), 8);
        // Nonsense falls back to the bottom centre.
        assert_eq!(cue_alignment(&cue(0, None)), 2);
        assert_eq!(cue_alignment(&cue(200, None)), 2);
        // An exact position picks the nearest place; y counts from the top.
        assert_eq!(cue_alignment(&cue(2, Some((0.5, 0.1)))), 8);
        assert_eq!(cue_alignment(&cue(2, Some((0.1, 0.9)))), 1);
        assert_eq!(cue_alignment(&cue(2, Some((0.9, 0.5)))), 6);
    }
}
