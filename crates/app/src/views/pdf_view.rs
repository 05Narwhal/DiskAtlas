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

//! The scrolling PDF viewer in the Quick Look Preview tab (X2 P4, spec §4.4).
//!
//! A `gpui::list` of pages whose heights come from the page sizes in points and the zoom, so
//! the scroll bar is right before any page is drawn. Pages are rendered on demand on the
//! background executor at the size they are shown, kept in a small cache (by bytes, farthest
//! from the view out first) and drawn with the search hits over them. Find searches every page
//! in batches and jumps between matches; an encrypted file asks for its password.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnimationExt, Bounds, Context, DispatchPhase, FocusHandle, Hsla, ImageSource, KeyDownEvent,
    ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage, ScrollHandle, ScrollWheelEvent,
    SharedString, Size, Stateful, Window, canvas, div, img, list, point, prelude::*, px, size, svg,
};

use crate::assets::icon;

use crate::format::grouped;
use crate::keymap::{PDF_INPUT, pdf as actions};
use crate::preview::PdfPreview;
use crate::preview::pdf::{
    HitRect, OpenError, PageSize, PdfInfo, PdfSession, PdfStatus, facts_of, render_image,
};
use crate::theme::{
    Colors, Theme, metrics, motion,
    scale::{radius, space, text},
};

/// Pixels per point at 100 % (96 dpi over 72).
const PX_PER_POINT: f32 = 96.0 / 72.0;
/// The zoom range, as multiples of 100 %.
const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 5.0;
/// One zoom step.
const ZOOM_STEP: f32 = 1.25;
/// A shown page is never larger than this many pixels on a side.
const PAGE_PX_MAX: f32 = 16_000.0;
/// Rendered pages kept, as bytes of pixels.
const CACHE_BYTES: u64 = 192 * 1024 * 1024;
/// Pages kept at least, whatever their size.
const CACHE_MIN_PAGES: usize = 3;
/// A cached picture is redrawn when the size asked for is this far from the one it was drawn at.
const RERENDER_RATIO: f32 = 0.2;
/// Pages searched per background step.
const FIND_BATCH: usize = 8;
/// Matches kept.
const FIND_MAX_MATCHES: usize = 5000;
/// Typing pause before a search starts.
const FIND_DEBOUNCE: Duration = Duration::from_millis(200);
/// Longest Find or password text.
const INPUT_MAX_CHARS: usize = 200;
/// In "Page" fit, how far the wheel must turn (in pixels) to move one page.
const WHEEL_STEP: f32 = 30.0;
/// A turn of the wheel ends when it pauses this long.
const WHEEL_GAP: Duration = Duration::from_millis(200);
/// After a page turn the wheel is ignored this long, so a trackpad's coasting is one page.
const WHEEL_LOCK: Duration = Duration::from_millis(320);
/// Thumbnails kept.
const THUMB_CACHE_MAX: usize = 150;

/// How the pages are sized.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    /// Each page as wide as the view.
    Width,
    /// Each page whole inside the view.
    Page,
    /// A multiple of 100 %.
    Zoom(f32),
}

enum State {
    Opening,
    /// Encrypted; `wrong` after a failed try.
    Locked {
        wrong: bool,
        trying: bool,
    },
    Ready,
    Failed(SharedString),
}

/// One rendered page.
struct Cached {
    image: Arc<RenderImage>,
    /// The width in device pixels it was asked for (not the bitmap's, which may be capped).
    asked: u32,
    bytes: u64,
    at: Instant,
}

/// A scroll to a page in progress: document positions in pixels.
struct Glide {
    tween: motion::Tween,
    from: f32,
    to: f32,
}

/// Find: the text, its matches and where the view is among them.
#[derive(Default)]
struct Find {
    text: String,
    searching: bool,
    hits: HashMap<usize, Vec<HitRect>>,
    /// `(page, index in hits[page])`, in page order.
    matches: Vec<(usize, usize)>,
    current: Option<usize>,
}

/// One PDF on screen.
pub struct PdfView {
    bytes: Arc<Vec<u8>>,
    state: State,
    session: Option<Arc<PdfSession>>,
    pages: Arc<[PageSize]>,
    total_pages: usize,
    list: ListState,
    fit: Fit,
    /// The viewport the heights were laid out for, and the one the canvas last measured.
    laid: Size<Pixels>,
    measured: Rc<Cell<Bounds<Pixels>>>,
    /// The horizontal pan of a zoomed page.
    pan: ScrollHandle,
    glide: Option<Glide>,
    /// "Page" fit: the wheel turned since the last page, when it last turned, and until when
    /// it is ignored.
    wheel_sum: f32,
    wheel_at: Instant,
    wheel_locked: Instant,
    /// The page sidebar: open, its width, its open/close movement, the grip drag (pointer x
    /// and width when it began), the page marked in it, and the thumbnails.
    side_open: bool,
    side_width: f32,
    side_anim: Option<motion::Tween>,
    grip: Option<(f32, f32)>,
    marked: usize,
    thumbs: ListState,
    thumb_cache: HashMap<usize, Cached>,
    thumb_pending: std::collections::HashSet<usize>,
    /// Width of the widest page plus margins, for the horizontal pan.
    content_width: Pixels,
    cache: HashMap<usize, Cached>,
    cache_bytes: u64,
    pending: std::collections::HashSet<usize>,
    find: Option<Find>,
    /// Bumped whenever a search starts or ends; a running search stops when it moves on.
    find_epoch: u64,
    /// The password box has been given focus.
    asked_focus: bool,
    password: String,
    /// Where focus goes back to when a box closes.
    restore: FocusHandle,
    input_focus: FocusHandle,
    reduced_motion: bool,
    /// Title, author, pages and page size, one line.
    facts: SharedString,
}

impl PdfView {
    /// A viewer for `pdf` (Ready or Locked). `restore` is the panel's focus handle.
    pub fn new(pdf: &PdfPreview, restore: FocusHandle, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            bytes: pdf.bytes.clone(),
            state: State::Opening,
            session: None,
            pages: Arc::from([]),
            total_pages: 0,
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            fit: Fit::Width,
            laid: size(px(600.), px(600.)),
            measured: Rc::new(Cell::new(Bounds::default())),
            pan: ScrollHandle::new(),
            glide: None,
            wheel_sum: 0.0,
            wheel_at: Instant::now(),
            wheel_locked: Instant::now(),
            side_open: false,
            side_width: f32::from(metrics::PDF_SIDEBAR_WIDTH),
            side_anim: None,
            grip: None,
            marked: usize::MAX,
            thumbs: ListState::new(0, ListAlignment::Top, px(300.)),
            thumb_cache: HashMap::new(),
            thumb_pending: Default::default(),
            content_width: px(0.),
            cache: HashMap::new(),
            cache_bytes: 0,
            pending: Default::default(),
            find: None,
            find_epoch: 0,
            asked_focus: false,
            password: String::new(),
            restore,
            input_focus: cx.focus_handle(),
            reduced_motion: motion::reduced(cx),
            facts: facts_line(&pdf.info, &pdf.pages, pdf.total_pages),
        };
        // The page counter follows the scroll.
        let weak = cx.entity().downgrade();
        this.list.set_scroll_handler(move |_, _, cx| {
            weak.update(cx, |_, cx| cx.notify()).ok();
        });
        if pdf.status == PdfStatus::Locked {
            this.state = State::Locked {
                wrong: false,
                trying: false,
            };
        } else {
            this.open(None, cx);
        }
        this
    }

    /// Whether this view shows `pdf`.
    pub fn is_for(&self, pdf: &PdfPreview) -> bool {
        Arc::ptr_eq(&self.bytes, &pdf.bytes)
    }

    /// Frees the page pictures. The view is dropped after.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        for (_, cached) in self.cache.drain() {
            let image = cached.image;
            cx.defer(move |cx| cx.drop_image(image, None));
        }
        self.cache_bytes = 0;
        for (_, cached) in self.thumb_cache.drain() {
            let image = cached.image;
            cx.defer(move |cx| cx.drop_image(image, None));
        }
        self.session = None;
        self.find_epoch += 1;
    }

    /// Opens the document on the background executor.
    fn open(&mut self, password: Option<String>, cx: &mut Context<Self>) {
        let bytes = self.bytes.clone();
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move { PdfSession::open(&bytes, password.as_deref()) })
                .await;
            this.update(cx, |this, cx| {
                match opened {
                    Ok(session) => {
                        this.pages = session.pages.clone();
                        this.total_pages = session.total_pages;
                        this.facts = facts_line(&session.info, &session.pages, session.total_pages);
                        this.session = Some(Arc::new(session));
                        this.state = State::Ready;
                        this.password.clear();
                        this.relayout(this.fit, this.laid);
                        this.relayout_thumbs();
                    }
                    Err(OpenError::Password) => {
                        this.state = State::Locked {
                            wrong: !this.password.is_empty(),
                            trying: false,
                        };
                    }
                    Err(OpenError::NoLibrary) => {
                        this.state = State::Failed("The PDF library is not installed.".into());
                    }
                    Err(OpenError::Bad(message)) => this.state = State::Failed(message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- layout --------------------------------------------------------------------------

    /// Pixels per point for page `index` under the current fit and viewport.
    fn scale(&self, size: PageSize, fit: Fit, viewport: Size<Pixels>) -> f32 {
        let gap = f32::from(metrics::PDF_PAGE_GAP);
        let avail_w = (f32::from(viewport.width) - 2.0 * gap).max(64.0);
        let avail_h = (f32::from(viewport.height) - 2.0 * gap).max(64.0);
        let scale = match fit {
            Fit::Width => avail_w / size.width,
            Fit::Page => (avail_w / size.width).min(avail_h / size.height),
            Fit::Zoom(zoom) => zoom * PX_PER_POINT,
        };
        scale
            .min(PAGE_PX_MAX / size.width)
            .min(PAGE_PX_MAX / size.height)
    }

    /// Page `index` as shown, in pixels.
    fn page_px(&self, index: usize) -> (Pixels, Pixels) {
        let Some(&size) = self.pages.get(index) else {
            return (px(0.), px(0.));
        };
        let scale = self.scale(size, self.fit, self.laid);
        (px(size.width * scale), px(size.height * scale))
    }

    /// The zoom (multiple of 100 %) of the page at the top of the view.
    fn zoom_now(&self) -> f32 {
        let top = self.list.logical_scroll_top().item_ix;
        self.pages
            .get(top)
            .or(self.pages.first())
            .map_or(1.0, |&size| {
                self.scale(size, self.fit, self.laid) / PX_PER_POINT
            })
    }

    /// The height of list item `index` under the current fit, in pixels. In "Page" fit every
    /// item is as tall as the view, so one page fills it and the next is entirely out of sight.
    fn item_height(&self, index: usize) -> f32 {
        if self.fit == Fit::Page {
            f32::from(self.laid.height).max(64.0)
        } else {
            f32::from(self.page_px(index).1 + metrics::PDF_PAGE_GAP)
        }
    }

    /// The distance from the top of the document to `offset` pixels into item `index`.
    fn abs_of(&self, index: usize, offset: f32) -> f32 {
        (0..index.min(self.pages.len()))
            .map(|ix| self.item_height(ix))
            .sum::<f32>()
            + offset
    }

    /// The item and the offset into it at `abs` pixels from the top of the document.
    fn pos_of(&self, abs: f32) -> (usize, f32) {
        let mut left = abs.max(0.0);
        let last = self.pages.len().saturating_sub(1);
        for ix in 0..self.pages.len() {
            let height = self.item_height(ix);
            if left < height || ix == last {
                return (ix, left.min(height));
            }
            left -= height;
        }
        (0, 0.0)
    }

    fn scroll_abs(&self, abs: f32) {
        let (item_ix, offset) = self.pos_of(abs);
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(offset),
        });
    }

    /// The page the view is on: the one at the top, or the next when more than half of the top
    /// one has scrolled away.
    fn current_page(&self) -> usize {
        let top = self.list.logical_scroll_top();
        let half = self.item_height(top.item_ix) / 2.0;
        let page = top.item_ix + usize::from(f32::from(top.offset_in_item) > half);
        page.min(self.pages.len().saturating_sub(1))
    }

    /// Lays the list out again for `fit` and `viewport`, keeping the place in the page at the
    /// top of the view; "Page" fit instead lands exactly on the page the view was on.
    fn relayout(&mut self, fit: Fit, viewport: Size<Pixels>) {
        let top = self.list.logical_scroll_top();
        let page = self.current_page();
        let old_height = self.item_height(top.item_ix);
        self.fit = fit;
        self.laid = viewport;
        self.glide = None;
        let new_height = self.item_height(top.item_ix);
        let gap = metrics::PDF_PAGE_GAP;
        self.content_width = (0..self.pages.len())
            .map(|index| self.page_px(index).0)
            .fold(px(0.), Pixels::max)
            + gap * 2.0;
        self.list.reset(self.pages.len());
        if fit == Fit::Page {
            self.list.scroll_to(ListOffset {
                item_ix: page,
                offset_in_item: px(0.),
            });
            return;
        }
        let kept = if old_height > 0.0 {
            f32::from(top.offset_in_item) / old_height * new_height
        } else {
            0.0
        };
        self.list.scroll_to(ListOffset {
            item_ix: top.item_ix,
            offset_in_item: px(kept),
        });
    }

    fn set_fit(&mut self, fit: Fit, cx: &mut Context<Self>) {
        if matches!(self.state, State::Ready) && fit != self.fit {
            self.relayout(fit, self.laid);
            cx.notify();
        }
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.zoom_at(factor, None, cx);
    }

    /// A zoom key: around the pointer when it is over the pages (`pointer` in window
    /// coordinates), else around the middle (Y11, item 15).
    pub fn zoom_by_at(&mut self, factor: f32, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let bounds = self.measured.get();
        let focus = bounds
            .contains(&pointer)
            .then(|| point(pointer.x - bounds.origin.x, pointer.y - bounds.origin.y));
        self.zoom_at(factor, focus, cx);
    }

    /// Zooms by `factor`, keeping the spot of the page under `focus` (a point in the view; its
    /// middle when none) where it is.
    fn zoom_at(&mut self, factor: f32, focus: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            return;
        }
        let now = self.zoom_now();
        let next = (now * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        if (next - now).abs() < 1e-4 {
            return;
        }
        let viewport = self.laid;
        let focus = focus.unwrap_or_else(|| point(viewport.width / 2.0, viewport.height / 2.0));
        let top = self.list.logical_scroll_top();
        let under = self.abs_of(top.item_ix, f32::from(top.offset_in_item)) + f32::from(focus.y);
        let (item, offset) = self.pos_of(under);
        let item_height = self.item_height(item);
        let through = if item_height > 0.0 {
            offset / item_height
        } else {
            0.0
        };
        let across = (f32::from(focus.x) - f32::from(self.pan.offset().x))
            / f32::from(self.content_width.max(viewport.width)).max(1.0);
        self.relayout(Fit::Zoom(next), viewport);
        let wanted = self.abs_of(item, 0.0) + through * self.item_height(item) - f32::from(focus.y);
        self.scroll_abs(wanted);
        let wide = f32::from(self.content_width.max(viewport.width));
        let furthest = (wide - f32::from(viewport.width)).max(0.0);
        let x = (f32::from(focus.x) - across * wide).clamp(-furthest, 0.0);
        self.pan.set_offset(point(px(x), px(0.)));
        cx.notify();
    }

    pub fn fit_width(&mut self, cx: &mut Context<Self>) {
        self.set_fit(Fit::Width, cx);
    }

    pub fn fit_page(&mut self, cx: &mut Context<Self>) {
        self.set_fit(Fit::Page, cx);
    }

    /// Scrolls a page of the view up (negative) or down; in "Page" fit, to the page before or
    /// after.
    pub fn scroll_page(&mut self, direction: i32, cx: &mut Context<Self>) {
        if self.fit == Fit::Page {
            self.step_page(direction as isize, cx);
            return;
        }
        let step = self.laid.height * 0.9 * direction as f32;
        self.list.scroll_by(step);
        cx.notify();
    }

    /// Moves the view to the top of page `index`, gliding there.
    pub fn goto_page(&mut self, index: usize, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) || self.pages.is_empty() {
            return;
        }
        let index = index.min(self.pages.len() - 1);
        let top = self.list.logical_scroll_top();
        let from = self.abs_of(top.item_ix, f32::from(top.offset_in_item));
        let to = self.abs_of(index, 0.0);
        if self.reduced_motion || (from - to).abs() < 0.5 {
            self.glide = None;
            self.scroll_abs(to);
        } else {
            let tween = motion::Tween::new(Instant::now(), motion::STANDARD);
            self.glide = Some(Glide { tween, from, to });
        }
        cx.notify();
    }

    fn step_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let last = self.pages.len().saturating_sub(1) as isize;
        let target = (self.current_page() as isize + delta).clamp(0, last);
        self.goto_page(target as usize, cx);
    }

    /// One frame of a glide to a page.
    fn advance_glide(&mut self, window: &mut Window) {
        let Some(glide) = &self.glide else {
            return;
        };
        match glide.tween.at(Instant::now()) {
            Some(progress) => {
                let abs = motion::lerp(glide.from, glide.to, progress);
                window.request_animation_frame();
                self.scroll_abs(abs);
            }
            None => {
                let to = glide.to;
                self.glide = None;
                self.scroll_abs(to);
            }
        }
    }

    /// The wheel over the pages, before the list sees it. Ctrl and the wheel (a pinch arrives
    /// that way too) zoom at the pointer; in "Page" fit a turn of the wheel is one page.
    /// True when it was used.
    fn wheel(
        &mut self,
        event: &ScrollWheelEvent,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(self.state, State::Ready) {
            return false;
        }
        let dy = f32::from(event.delta.pixel_delta(px(20.0)).y);
        if event.modifiers.control || event.modifiers.platform {
            let at = point(
                event.position.x - bounds.origin.x,
                event.position.y - bounds.origin.y,
            );
            self.zoom_at(1.0015_f32.powf(dy), Some(at), cx);
            return true;
        }
        if self.fit != Fit::Page || dy == 0.0 {
            return false;
        }
        let now = Instant::now();
        if now < self.wheel_locked {
            return true;
        }
        if now.saturating_duration_since(self.wheel_at) > WHEEL_GAP
            || self.wheel_sum.signum() != dy.signum()
        {
            self.wheel_sum = 0.0;
        }
        self.wheel_at = now;
        self.wheel_sum += dy;
        if self.wheel_sum.abs() >= WHEEL_STEP {
            let forward = self.wheel_sum < 0.0;
            self.wheel_sum = 0.0;
            self.wheel_locked = now + WHEEL_LOCK;
            self.step_page(if forward { 1 } else { -1 }, cx);
        }
        true
    }

    // ---- page sidebar --------------------------------------------------------------------

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            return;
        }
        self.side_open = !self.side_open;
        let timing = motion::timing_for(motion::STANDARD, self.reduced_motion);
        let timing = if self.side_open {
            timing
        } else {
            timing.exit()
        };
        self.side_anim = Some(motion::Tween::new(Instant::now(), timing));
        if self.side_open {
            self.marked = usize::MAX;
        }
        cx.notify();
    }

    /// How much of the sidebar shows now: its width as a fraction and its opacity; `None` when
    /// it is closed. Reduced motion fades it at full width.
    fn side_shown(&mut self) -> Option<(f32, f32)> {
        let amount = match self.side_anim.map(|tween| tween.at(Instant::now())) {
            Some(Some(progress)) => {
                if self.side_open {
                    progress
                } else {
                    1.0 - progress
                }
            }
            Some(None) => {
                self.side_anim = None;
                f32::from(self.side_open)
            }
            None => f32::from(self.side_open),
        };
        if amount <= 0.0 && self.side_anim.is_none() {
            return None;
        }
        Some((if self.reduced_motion { 1.0 } else { amount }, amount))
    }

    /// Width of a thumbnail picture for the sidebar's width.
    fn thumb_width(&self) -> f32 {
        (self.side_width - 2.0 * f32::from(space::S12)).max(48.0)
    }

    /// Lays the thumbnail list out again, keeping the place.
    fn relayout_thumbs(&mut self) {
        let top = self.thumbs.logical_scroll_top();
        self.thumbs.reset(self.pages.len());
        self.thumbs.scroll_to(top);
    }

    /// Starts rendering page `index` as a thumbnail unless a good one is there or on its way.
    fn want_thumb(&mut self, index: usize, scale_factor: f32, cx: &mut Context<Self>) {
        let wanted = (self.thumb_width() * scale_factor).round().max(16.0) as u32;
        if let Some(cached) = self.thumb_cache.get(&index) {
            let off = (cached.asked as f32 - wanted as f32).abs() / wanted as f32;
            if off <= RERENDER_RATIO {
                return;
            }
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if !self.thumb_pending.insert(index) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    session.render(index, wanted).ok().and_then(|bitmap| {
                        render_image(bitmap).map(|image| {
                            let bytes = bitmap_len(&image);
                            (image, bytes)
                        })
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                this.thumb_pending.remove(&index);
                if let Some((image, bytes)) = rendered {
                    let old = this.thumb_cache.insert(
                        index,
                        Cached {
                            image,
                            asked: wanted,
                            bytes,
                            at: Instant::now(),
                        },
                    );
                    if let Some(old) = old {
                        let image = old.image;
                        cx.defer(move |cx| cx.drop_image(image, None));
                    }
                    let near = this.thumbs.logical_scroll_top().item_ix;
                    while this.thumb_cache.len() > THUMB_CACHE_MAX {
                        let Some(&far) = this
                            .thumb_cache
                            .keys()
                            .max_by_key(|&&page| page.abs_diff(near))
                        else {
                            break;
                        };
                        if let Some(old) = this.thumb_cache.remove(&far) {
                            let image = old.image;
                            cx.defer(move |cx| cx.drop_image(image, None));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- page pictures -------------------------------------------------------------------

    /// What a cached picture of `index` should be asked for, in device pixels.
    fn wanted_width(&self, index: usize, scale_factor: f32) -> u32 {
        let (width, _) = self.page_px(index);
        (f32::from(width) * scale_factor).round().max(16.0) as u32
    }

    /// Starts rendering page `index` unless a good picture is there or on its way.
    fn want(&mut self, index: usize, scale_factor: f32, cx: &mut Context<Self>) {
        let wanted = self.wanted_width(index, scale_factor);
        if let Some(cached) = self.cache.get(&index) {
            let off = (cached.asked as f32 - wanted as f32).abs() / wanted as f32;
            if off <= RERENDER_RATIO {
                return;
            }
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if !self.pending.insert(index) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    session.render(index, wanted).ok().and_then(|bitmap| {
                        render_image(bitmap).map(|image| {
                            let bytes = bitmap_len(&image);
                            (image, bytes)
                        })
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                this.pending.remove(&index);
                if let Some((image, bytes)) = rendered {
                    let old = this.cache.insert(
                        index,
                        Cached {
                            image,
                            asked: wanted,
                            bytes,
                            at: Instant::now(),
                        },
                    );
                    this.cache_bytes += bytes;
                    if let Some(old) = old {
                        this.cache_bytes = this.cache_bytes.saturating_sub(old.bytes);
                        let image = old.image;
                        cx.defer(move |cx| cx.drop_image(image, None));
                    }
                    this.evict(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Drops the pictures farthest from the top of the view until the cache fits.
    fn evict(&mut self, cx: &mut Context<Self>) {
        let near = self.list.logical_scroll_top().item_ix;
        while self.cache_bytes > CACHE_BYTES && self.cache.len() > CACHE_MIN_PAGES {
            let Some(&far) = self.cache.keys().max_by_key(|&&page| page.abs_diff(near)) else {
                break;
            };
            if let Some(old) = self.cache.remove(&far) {
                self.cache_bytes = self.cache_bytes.saturating_sub(old.bytes);
                let image = old.image;
                cx.defer(move |cx| cx.drop_image(image, None));
            }
        }
    }

    // ---- Find ----------------------------------------------------------------------------

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            return;
        }
        self.find.get_or_insert_with(Find::default);
        window.focus(&self.input_focus);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing ends a running search: its epoch no longer matches.
        self.find = None;
        self.find_epoch += 1;
        window.focus(&self.restore);
        cx.notify();
    }

    /// The text changed: search again after a short pause.
    fn restart_find(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        self.find_epoch += 1;
        let epoch = self.find_epoch;
        find.hits.clear();
        find.matches.clear();
        find.current = None;
        let query = find.text.trim().to_owned();
        find.searching = !query.is_empty();
        cx.notify();
        let (Some(session), false) = (self.session.clone(), query.is_empty()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIND_DEBOUNCE).await;
            let pages = session.pages.len();
            let mut start = 0;
            while start < pages {
                let live = this
                    .update(cx, |this, _| this.find_epoch == epoch)
                    .unwrap_or(false);
                if !live {
                    return;
                }
                let end = (start + FIND_BATCH).min(pages);
                let (session, query) = (session.clone(), query.clone());
                let batch = cx
                    .background_executor()
                    .spawn(async move {
                        (start..end)
                            .filter_map(|page| {
                                let hits = session.find(page, &query, false);
                                (!hits.is_empty()).then_some((page, hits))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let live = this
                    .update(cx, |this, cx| {
                        if this.find_epoch != epoch {
                            return false;
                        }
                        this.add_hits(batch, cx);
                        true
                    })
                    .unwrap_or(false);
                if !live {
                    return;
                }
                start = end;
            }
            this.update(cx, |this, cx| {
                if this.find_epoch == epoch
                    && let Some(find) = &mut this.find
                {
                    find.searching = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn add_hits(&mut self, batch: Vec<(usize, Vec<HitRect>)>, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        for (page, hits) in batch {
            for index in 0..hits.len() {
                if find.matches.len() < FIND_MAX_MATCHES {
                    find.matches.push((page, index));
                }
            }
            find.hits.insert(page, hits);
        }
        if find.current.is_none() && !find.matches.is_empty() {
            find.current = Some(0);
            self.show_match(cx);
        }
        cx.notify();
    }

    /// Moves to the next (`1`) or previous (`-1`) match.
    fn step_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        let count = find.matches.len();
        if count == 0 {
            return;
        }
        let at = find.current.unwrap_or(0) as isize;
        find.current = Some((at + delta).rem_euclid(count as isize) as usize);
        self.show_match(cx);
    }

    /// Scrolls the current match into view.
    fn show_match(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let Some(&(page, index)) = find.current.and_then(|at| find.matches.get(at)) else {
            return;
        };
        let Some(hit) = find.hits.get(&page).and_then(|hits| hits.get(index)) else {
            return;
        };
        let (_, height) = self.page_px(page);
        let inside = f32::from(height) * hit.top - 96.0;
        self.list.scroll_to(ListOffset {
            item_ix: page,
            offset_in_item: px(inside.max(0.0)) + metrics::PDF_PAGE_GAP / 2.0,
        });
        cx.notify();
    }

    // ---- typing --------------------------------------------------------------------------

    fn locked(&self) -> bool {
        matches!(self.state, State::Locked { .. })
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let locked = self.locked();
        let target = if locked {
            Some(&mut self.password)
        } else {
            self.find.as_mut().map(|find| &mut find.text)
        };
        let Some(target) = target else {
            return;
        };
        if modifiers.secondary() && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                for c in pasted.chars().filter(|c| !c.is_control()) {
                    if target.chars().count() < INPUT_MAX_CHARS {
                        target.push(c);
                    }
                }
            }
        } else if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        } else if keystroke.key == "backspace" {
            target.pop();
        } else if let Some(typed) = &keystroke.key_char {
            for c in typed.chars().filter(|c| !c.is_control()) {
                if target.chars().count() < INPUT_MAX_CHARS {
                    target.push(c);
                }
            }
        } else {
            return;
        }
        if locked {
            if let State::Locked { wrong, .. } = &mut self.state {
                *wrong = false;
            }
        } else {
            self.restart_find(cx);
        }
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if let State::Locked { trying, .. } = &mut self.state {
            if *trying || self.password.is_empty() {
                return;
            }
            *trying = true;
            let password = self.password.clone();
            self.open(Some(password), cx);
            cx.notify();
        } else {
            self.step_match(1, cx);
        }
    }

    // ---- drawing -------------------------------------------------------------------------

    fn button(
        id: &'static str,
        label: &'static str,
        active: bool,
        colors: &Colors,
    ) -> Stateful<gpui::Div> {
        let (hover, pressed) = (colors.hover, colors.field);
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(metrics::PDF_BUTTON)
            .min_w(metrics::PDF_BUTTON)
            .px(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_size(text::SMALL.size)
            .text_color(if active { colors.ink } else { colors.ink2 })
            .when(active, |button| button.bg(hover))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .child(label)
    }

    /// A one-line text box that takes the typing.
    fn field(
        &self,
        id: &'static str,
        shown: String,
        placeholder: &'static str,
        window: &Window,
        colors: &Colors,
    ) -> Stateful<gpui::Div> {
        let focused = self.input_focus.is_focused(window);
        let ink = colors.ink;
        let empty = shown.is_empty();
        div()
            .id(id)
            .key_context(PDF_INPUT)
            .track_focus(&self.input_focus)
            .flex_none()
            .w(metrics::PDF_FIELD_WIDTH)
            .h(metrics::PDF_BUTTON)
            .px(space::S8)
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus(move |style| style.border_color(ink))
            .text_size(text::SMALL.size)
            .text_color(colors.ink)
            .child(if empty {
                div()
                    .text_color(colors.ink3)
                    .child(placeholder)
                    .into_any_element()
            } else {
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(shown))
                    .into_any_element()
            })
            .when(focused, |field| {
                field.child(div().flex_none().w(px(1.)).h(px(14.)).ml(px(1.)).bg(ink))
            })
    }

    /// Whether the Find row is up, so the full screen bar must stay while it is typed in.
    pub fn find_open(&self) -> bool {
        self.find.is_some()
    }

    /// The toolbar's controls (and Find's, while it is open) for the full screen top bar, which
    /// takes the toolbar's place there. `None` until the document is open. The bar is outside
    /// this view's element, so the Find box's keys are handled on the row itself.
    pub fn bar_controls(
        &mut self,
        window: &Window,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !matches!(self.state, State::Ready) {
            return None;
        }
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S4)
            .text_size(text::SMALL.size)
            .whitespace_nowrap()
            .children(self.page_controls(colors, cx))
            .child(div().w(space::S8).flex_none())
            .children(self.zoom_controls(colors, cx));
        if self.find.is_some() {
            let (field, status, steps) = self.find_controls(window, colors, cx);
            row = row
                .child(div().w(space::S8).flex_none())
                .child(field)
                .child(status)
                .children(steps);
        }
        Some(Self::input_handlers(row, cx))
    }

    /// The keys of the Find and password boxes, on an ancestor of the box.
    fn input_handlers(element: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        element
            .on_action(cx.listener(|this, _: &actions::Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &actions::Previous, _, cx| {
                this.step_match(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::Close, window, cx| {
                if this.locked() {
                    window.focus(&this.restore);
                } else {
                    this.close_find(window, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &actions::Ignore, _, _| {}))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.key_down(event, cx);
            }))
    }

    fn toolbar(&self, colors: &Colors, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex_none()
            .h(metrics::PDF_TOOLBAR_HEIGHT)
            .px(space::S12)
            .flex()
            .items_center()
            .gap(space::S4)
            .border_b_1()
            .border_color(colors.line)
            .text_size(text::SMALL.size)
            .children(self.page_controls(colors, cx))
            .child(div().flex_1())
            .children(self.zoom_controls(colors, cx))
    }

    /// The sidebar button and "Page N of M".
    fn page_controls(&self, colors: &Colors, cx: &mut Context<Self>) -> [gpui::AnyElement; 2] {
        let page = (self.current_page() + 1).min(self.pages.len().max(1));
        [
            Self::glyph_button("pdf-sidebar", icon::PDF_SIDEBAR, self.side_open, colors)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                .into_any_element(),
            div()
                .flex_none()
                .text_color(colors.ink2)
                .child(SharedString::from(format!(
                    "Page {} of {}",
                    grouped(page as u64),
                    grouped(self.total_pages.max(self.pages.len()) as u64)
                )))
                .into_any_element(),
        ]
    }

    /// Zoom out, the zoom, zoom in, Width, Page and Find.
    fn zoom_controls(&self, colors: &Colors, cx: &mut Context<Self>) -> [gpui::AnyElement; 6] {
        let zoom = format!("{:.0}%", self.zoom_now() * 100.0);
        let find_open = self.find.is_some();
        [
            Self::button("pdf-zoom-out", "\u{2212}", false, colors)
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / ZOOM_STEP, cx)))
                .into_any_element(),
            div()
                .flex_none()
                .w(px(44.))
                .text_center()
                .text_color(colors.ink2)
                .child(SharedString::from(zoom))
                .into_any_element(),
            Self::button("pdf-zoom-in", "+", false, colors)
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, cx)))
                .into_any_element(),
            Self::button("pdf-fit-width", "Width", self.fit == Fit::Width, colors)
                .on_click(cx.listener(|this, _, _, cx| this.fit_width(cx)))
                .into_any_element(),
            Self::button("pdf-fit-page", "Page", self.fit == Fit::Page, colors)
                .on_click(cx.listener(|this, _, _, cx| this.fit_page(cx)))
                .into_any_element(),
            Self::button("pdf-find", "Find", find_open, colors)
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.find.is_some() {
                        this.close_find(window, cx);
                    } else {
                        this.open_find(window, cx);
                    }
                }))
                .into_any_element(),
        ]
    }

    fn find_bar(&self, window: &Window, colors: &Colors, cx: &mut Context<Self>) -> gpui::Div {
        let (field, status, steps) = self.find_controls(window, colors, cx);
        div()
            .flex_none()
            .h(metrics::PDF_TOOLBAR_HEIGHT)
            .px(space::S12)
            .flex()
            .items_center()
            .gap(space::S8)
            .border_b_1()
            .border_color(colors.line)
            .text_size(text::SMALL.size)
            .child(field)
            .child(status)
            .child(div().flex_1())
            .children(steps)
    }

    /// Find's box, its "N of M", and Previous and Next.
    fn find_controls(
        &self,
        window: &Window,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> (gpui::AnyElement, gpui::AnyElement, [gpui::AnyElement; 2]) {
        let find = self.find.as_ref();
        let text = find.map(|find| find.text.clone()).unwrap_or_default();
        let count = find.map_or(0, |find| find.matches.len());
        let status = match find {
            Some(find) if find.text.trim().is_empty() => String::new(),
            Some(find) if count == 0 && find.searching => "Searching\u{2026}".into(),
            Some(_) if count == 0 => "No matches".into(),
            Some(find) => format!(
                "{} of {}{}",
                grouped(find.current.map_or(0, |at| at as u64 + 1)),
                grouped(count as u64),
                if find.searching { "\u{2026}" } else { "" }
            ),
            None => String::new(),
        };
        (
            self.field("pdf-find-field", text, "Find in this PDF", window, colors)
                .into_any_element(),
            div()
                .flex_none()
                .text_color(colors.ink3)
                .child(SharedString::from(status))
                .into_any_element(),
            [
                Self::button("pdf-find-prev", "Previous", false, colors)
                    .on_click(cx.listener(|this, _, _, cx| this.step_match(-1, cx)))
                    .into_any_element(),
                Self::button("pdf-find-next", "Next", false, colors)
                    .on_click(cx.listener(|this, _, _, cx| this.step_match(1, cx)))
                    .into_any_element(),
            ],
        )
    }

    fn password_form(
        &self,
        wrong: bool,
        trying: bool,
        window: &Window,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // Focus the box the first time the form shows.
        let masked = "\u{2022}".repeat(self.password.chars().count());
        let note = if wrong {
            "That password is not right."
        } else if trying {
            "Checking\u{2026}"
        } else {
            "Type the password, then press Enter."
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(space::S8)
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink2)
                    .child("This PDF is password protected."),
            )
            .child(self.field("pdf-password", masked, "Password", window, colors))
            .child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(if wrong { colors.ink } else { colors.ink3 })
                    .child(note),
            )
            .child(
                Self::button("pdf-unlock", "Open", false, colors)
                    .bg(colors.field)
                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
            )
    }

    /// A small button with a glyph.
    fn glyph_button(
        id: &'static str,
        path: &'static str,
        active: bool,
        colors: &Colors,
    ) -> Stateful<gpui::Div> {
        let (hover, pressed) = (colors.hover, colors.field);
        let ink = if active { colors.ink } else { colors.ink2 };
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(metrics::PDF_BUTTON)
            .rounded(radius::row())
            .cursor_pointer()
            .when(active, |button| button.bg(hover))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .child(
                svg()
                    .path(path)
                    .flex_none()
                    .size(metrics::MEDIA_ICON)
                    .text_color(ink),
            )
    }

    /// One thumbnail in the sidebar: the page's picture (or its outline while it renders) over
    /// its number; the page the view is on is ringed.
    fn thumb_item(
        &mut self,
        index: usize,
        window: &mut Window,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let width = self.thumb_width();
        let aspect = self
            .pages
            .get(index)
            .map_or(1.4, |size| size.height / size.width);
        let height = (width * aspect).clamp(8.0, width * 3.0);
        self.want_thumb(index, window.scale_factor(), cx);
        let current = self.current_page() == index;
        let mut frame = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .bg(colors.sheet)
            .border_color(if current { colors.mark } else { colors.line })
            .overflow_hidden();
        frame = if current {
            frame.border_2()
        } else {
            frame.border_1()
        };
        if let Some(cached) = self.thumb_cache.get(&index) {
            let picture = div().absolute().size_full().child(
                img(ImageSource::Render(cached.image.clone()))
                    .object_fit(ObjectFit::Fill)
                    .size_full(),
            );
            let fresh = cached.at.elapsed() < motion::QUICK.duration * 2;
            frame = if fresh && !self.reduced_motion {
                frame.child(picture.with_animation(
                    ("pdf-thumb-fade", index),
                    motion::QUICK.animation(),
                    |picture, delta| picture.opacity(delta),
                ))
            } else {
                frame.child(picture)
            };
        }
        div()
            .id(("pdf-thumb", index))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(space::S4)
            .py(space::S8)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.goto_page(index, cx)))
            .child(frame)
            .child(
                div()
                    .h(metrics::PDF_THUMB_LABEL)
                    .text_size(text::SMALL.size)
                    .text_color(if current { colors.ink } else { colors.ink3 })
                    .child(SharedString::from(grouped(index as u64 + 1))),
            )
            .into_any_element()
    }

    /// The page sidebar at `extent` (0 to 1) of its width and `opacity`: the thumbnails and the
    /// grip on its edge that resizes it.
    fn sidebar(
        &mut self,
        extent: f32,
        opacity: f32,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let thumbs = list(
            self.thumbs.clone(),
            cx.processor(move |this, index, window, cx| {
                let colors: Colors = Theme::get(cx).colors;
                this.thumb_item(index, window, &colors, cx)
            }),
        )
        .w_full()
        .h_full();
        let grip_hover = colors.hover;
        div()
            .relative()
            .flex_none()
            .h_full()
            .w(px(self.side_width * extent))
            .overflow_hidden()
            .opacity(opacity)
            .border_r_1()
            .border_color(colors.line)
            .child(div().w(px(self.side_width)).h_full().child(thumbs))
            .child(
                div()
                    .id("pdf-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(metrics::PDF_SIDEBAR_GRIP)
                    .cursor_col_resize()
                    .hover(move |style| style.bg(grip_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.grip = Some((f32::from(event.position.x), this.side_width));
                            cx.notify();
                        }),
                    ),
            )
    }

    /// A drag of the sidebar's grip reached pointer position `x`.
    fn drag_grip(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some((start, width)) = self.grip else {
            return;
        };
        let wide = (width + x - start).clamp(
            f32::from(metrics::PDF_SIDEBAR_MIN),
            f32::from(metrics::PDF_SIDEBAR_MAX),
        );
        if (wide - self.side_width).abs() >= 0.5 {
            self.side_width = wide;
            self.relayout_thumbs();
            cx.notify();
        }
    }

    /// One page's box: its picture or a placeholder, and the hits over it.
    fn page_item(
        &mut self,
        index: usize,
        window: &mut Window,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let gap = metrics::PDF_PAGE_GAP;
        let (width, height) = self.page_px(index);
        self.want(index, window.scale_factor(), cx);
        let mut page = div()
            .relative()
            .flex_none()
            .w(width)
            .h(height)
            .bg(colors.sheet)
            .border_1()
            .border_color(colors.line)
            .overflow_hidden();
        match self.cache.get(&index) {
            Some(cached) => {
                let picture = div().absolute().size_full().child(
                    img(ImageSource::Render(cached.image.clone()))
                        .object_fit(ObjectFit::Fill)
                        .size_full(),
                );
                let fresh = cached.at.elapsed() < motion::QUICK.duration * 2;
                page = if fresh && !self.reduced_motion {
                    page.child(picture.with_animation(
                        ("pdf-page-fade", index),
                        motion::QUICK.animation(),
                        |picture, delta| picture.opacity(delta),
                    ))
                } else {
                    page.child(picture)
                };
            }
            None => {
                page = page.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink3)
                        .child(SharedString::from(format!(
                            "Page {}",
                            grouped(index as u64 + 1)
                        ))),
                );
            }
        }
        if let Some(find) = &self.find
            && let Some(hits) = find.hits.get(&index)
        {
            let current = find
                .current
                .and_then(|at| find.matches.get(at))
                .copied()
                .filter(|&(page, _)| page == index)
                .map(|(_, hit)| hit);
            for (at, hit) in hits.iter().enumerate() {
                let tint: Hsla = if Some(at) == current {
                    colors.mark.opacity(0.8)
                } else {
                    colors.mark.opacity(0.4)
                };
                page = page.child(
                    div()
                        .absolute()
                        .left(width * hit.left)
                        .top(height * hit.top)
                        .w(width * (hit.right - hit.left))
                        .h(height * (hit.bottom - hit.top))
                        .rounded(radius::mark())
                        .bg(tint),
                );
            }
        }
        let row = div()
            .w(self.content_width.max(self.laid.width))
            .flex()
            .justify_center();
        if self.fit == Fit::Page {
            // As tall as the view, the page in the middle: one page and nothing of the next.
            row.h(self.laid.height.max(px(64.)))
                .items_center()
                .child(page)
                .into_any_element()
        } else {
            row.pt(gap / 2.0)
                .pb(gap / 2.0)
                .child(page)
                .into_any_element()
        }
    }
}

/// The facts on one line for the footer.
fn facts_line(info: &PdfInfo, pages: &[PageSize], total: usize) -> SharedString {
    facts_of(info, pages, total)
        .into_iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join("  \u{b7}  ")
        .into()
}

/// The bytes a picture holds, for the cache.
fn bitmap_len(image: &Arc<RenderImage>) -> u64 {
    let size = image.size(0);
    u64::from(size.width.0 as u32) * u64::from(size.height.0 as u32) * 4
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors: Colors = Theme::get(cx).colors;
        self.advance_glide(window);
        let measured = self.measured.get().size;
        if matches!(self.state, State::Ready)
            && measured.width > px(0.)
            && ((measured.width - self.laid.width).abs() > px(0.5)
                || (measured.height - self.laid.height).abs() > px(0.5))
        {
            self.relayout(self.fit, measured);
        }
        let center = |label: &str| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(colors.ink3)
                .child(SharedString::from(label.to_owned()))
        };
        let (wrong, trying) = match self.state {
            State::Locked { wrong, trying } => (wrong, trying),
            _ => (false, false),
        };
        // The password box takes focus once, so Escape can hand it back to the panel.
        if self.locked() && !self.asked_focus {
            self.asked_focus = true;
            window.focus(&self.input_focus);
        }
        let body = match &self.state {
            State::Opening => {
                crate::components::busy::loading("Opening\u{2026}", self.reduced_motion, &colors)
                    .into_any_element()
            }
            State::Failed(message) => center(message).into_any_element(),
            State::Locked { .. } => self
                .password_form(wrong, trying, window, &colors, cx)
                .into_any_element(),
            State::Ready => {
                let weak = cx.entity().downgrade();
                let sink = self.measured.clone();
                let view = cx.entity();
                let measure = canvas(
                    move |bounds: Bounds<Pixels>, _, cx| {
                        let resized = sink.get().size != bounds.size;
                        sink.set(bounds);
                        if resized {
                            // The next frame lays the pages out for the new size.
                            cx.defer(move |cx| {
                                weak.update(cx, |_, cx| cx.notify()).ok();
                            });
                        }
                    },
                    move |bounds, (), window, _| {
                        // The wheel is taken before the list scrolls with it.
                        let view = view.clone();
                        window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && bounds.contains(&event.position)
                                && view.update(cx, |this, cx| this.wheel(event, bounds, cx))
                            {
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .size_full();
                let pages = list(
                    self.list.clone(),
                    cx.processor(move |this, index, window, cx| {
                        let colors: Colors = Theme::get(cx).colors;
                        this.page_item(index, window, &colors, cx)
                    }),
                )
                .w_full()
                .h_full();
                let pan = div()
                    .id("pdf-pan")
                    .relative()
                    .size_full()
                    .overflow_x_scroll()
                    .track_scroll(&self.pan)
                    .child(measure)
                    .child(
                        div()
                            .w(self.content_width.max(self.laid.width))
                            .h_full()
                            .child(pages),
                    );
                let shown = self.side_shown();
                if self.side_anim.is_some() {
                    window.request_animation_frame();
                }
                if self.side_open {
                    let page = self.current_page();
                    if page != self.marked {
                        self.marked = page;
                        self.thumbs.scroll_to_reveal_item(page);
                    }
                }
                let sidebar =
                    shown.map(|(extent, opacity)| self.sidebar(extent, opacity, &colors, cx));
                div()
                    .size_full()
                    .flex()
                    .children(sidebar)
                    .child(div().relative().flex_1().min_w_0().h_full().child(pan))
                    .into_any_element()
            }
        };
        let ready = matches!(self.state, State::Ready);
        // A drag of the sidebar's grip follows the pointer over the whole window.
        let view = cx.entity();
        let dragging = self.grip.is_some();
        let follow = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if !dragging {
                    return;
                }
                let moving = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moving.update(cx, |this, cx| {
                            this.drag_grip(f32::from(event.position.x), cx)
                        });
                    }
                });
                let ending = view.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        ending.update(cx, |this, cx| {
                            this.grip = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        // In full screen the top bar holds the toolbar ([`Self::bar_controls`]).
        let rows = ready && !window.is_fullscreen();
        Self::input_handlers(div(), cx)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(follow)
            .when(rows, |view| view.child(self.toolbar(&colors, cx)))
            .when(rows && self.find.is_some(), |view| {
                view.child(self.find_bar(window, &colors, cx))
            })
            .child(div().flex_1().min_h_0().child(body))
            .when(ready && !self.facts.is_empty(), |view| {
                view.child(
                    div()
                        .flex_none()
                        .px(space::S16)
                        .py(space::S4)
                        .border_t_1()
                        .border_color(colors.line)
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink3)
                        .truncate()
                        .child(self.facts.clone()),
                )
            })
    }
}
