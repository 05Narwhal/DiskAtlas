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

//! The 3D viewport of the Quick Look Preview tab (Q8).
//!
//! The model is drawn by the 3D helper process (`viewport::client`), never by the app: a frame
//! is asked for when the camera, the size or the draw mode changes, one at a time, and the
//! newest wish wins. While the camera moves the coarse level of detail is drawn, and the
//! detailed one once it rests. If the helper stops (a crash, a hang, a lost device) the view
//! says "Preview stopped" and offers to try again. The finished frame is a picture GPUI shows.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use gpui::{
    Bounds, Context, Entity, ImageSource, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage, ScrollWheelEvent, StyledImage,
    Task, Window, canvas, div, img, prelude::*, px,
};

use crate::platform::guarded::SpawnCaught;
use crate::preview::ModelPreview;
use crate::theme::{
    Theme,
    scale::{radius, space},
};
use crate::viewport::client::{FrameParams, Prepared, SLOW_FRAME_MS, Session, ViewError};
use crate::viewport::{self, Camera};

/// What a mouse drag does.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Orbit,
    Pan,
}

/// The viewport: owns the camera and the latest frame.
pub struct ModelView {
    model: ModelPreview,
    /// The helper process this view talks to.
    session: Arc<Session>,
    /// "Try again" after "Preview stopped", reachable by keyboard.
    retry_focus: gpui::FocusHandle,
    /// The levels of detail, built on the first frame on the background executor.
    prepared: Arc<OnceLock<Prepared>>,
    /// The camera moved a moment ago: draw the coarse level.
    moving: bool,
    /// Draws the detailed level once the camera has rested.
    settle: Option<Task<()>>,
    /// Detailed frames that took the card too long; two make the coarse level the only one.
    slow_frames: u8,
    camera: Camera,
    wireframe: bool,
    /// The viewport's last painted bounds.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Device pixels of the frame being shown or drawn.
    drawn_size: (u32, u32),
    image: Option<Arc<RenderImage>>,
    /// A frame is being drawn; a newer wish waits in `again`.
    busy: bool,
    again: bool,
    error: Option<ViewError>,
    drag: Option<(Drag, Point<Pixels>)>,
    /// The window scale factor at the last render.
    scale: f32,
    /// A still for the details pane: fixed view, no input, redrawn [`STILL_DEBOUNCE`] after the
    /// pane stops changing size (X2 P6).
    still: bool,
    debounce: Option<Task<()>>,
}

/// How long the pane's size must hold before its still is drawn again.
const STILL_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);
/// How long the camera must rest before the detailed level is drawn.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(180);

impl ModelView {
    /// A viewport for `model`.
    pub fn new(model: ModelPreview, wireframe: bool, cx: &mut Context<Self>) -> Self {
        Self {
            model,
            session: Arc::new(Session::viewer()),
            retry_focus: cx.focus_handle(),
            prepared: Arc::new(OnceLock::new()),
            moving: false,
            settle: None,
            slow_frames: 0,
            camera: Camera::default(),
            wireframe,
            bounds: Rc::new(Cell::new(Bounds::default())),
            drawn_size: (0, 0),
            image: None,
            busy: false,
            again: false,
            error: None,
            drag: None,
            scale: 1.0,
            still: false,
            debounce: None,
        }
    }

    /// A fixed three-quarter still, shaded, that takes no input.
    pub fn new_still(model: ModelPreview, cx: &mut Context<Self>) -> Self {
        Self {
            still: true,
            ..Self::new(model, false, cx)
        }
    }

    /// Whether this viewport shows `model`'s mesh.
    pub fn is_for(&self, model: &ModelPreview) -> bool {
        Arc::ptr_eq(&self.model.mesh, &model.mesh)
    }

    /// Whether wireframe is on.
    pub fn wireframe(&self) -> bool {
        self.wireframe
    }

    /// Switches between shaded and wireframe.
    pub fn set_wireframe(&mut self, wireframe: bool, cx: &mut Context<Self>) {
        if self.wireframe != wireframe {
            self.wireframe = wireframe;
            self.want_frame(cx);
        }
    }

    /// Back to the first view.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.camera = Camera::default();
        self.moved(cx);
    }

    /// Releases the frame's texture; call before dropping the view.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = self.image.take() {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    fn pixel_size(&self) -> (u32, u32) {
        let b = self.bounds.get();
        let side = |v: Pixels| {
            ((f32::from(v) * self.scale).round().max(0.0) as u32).min(viewport::MAX_SIDE)
        };
        (side(b.size.width), side(b.size.height))
    }

    /// Asks for a frame; draws now unless one is already being drawn.
    fn want_frame(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.again = true;
            return;
        }
        let (w, h) = self.pixel_size();
        if w < 8 || h < 8 || self.error.is_some() {
            return;
        }
        self.busy = true;
        self.drawn_size = (w, h);
        let session = Arc::clone(&self.session);
        let prepared = Arc::clone(&self.prepared);
        let mesh = Arc::clone(&self.model.mesh);
        let textures = Arc::clone(&self.model.textures);
        let (camera, wireframe) = (self.camera, self.wireframe);
        let (moving, degraded) = (self.moving && !self.still, self.slow_frames >= 2);
        let rgb = {
            let c = Theme::get(cx).colors.ink2.to_rgb();
            [c.r, c.g, c.b]
        };
        cx.spawn(async move |this, cx| {
            let frame = cx
                .background_executor()
                .spawn_caught("3D preview", async move {
                    let prepared = prepared.get_or_init(|| Prepared::viewer(&mesh, &textures));
                    let level = prepared.level(moving, wireframe, degraded);
                    session
                        .render(
                            prepared,
                            &FrameParams {
                                level,
                                camera,
                                width: w,
                                height: h,
                                wireframe,
                                color: rgb,
                            },
                        )
                        .map(|frame| (frame, level))
                })
                .await
                .unwrap_or_else(|| {
                    Err(ViewError::Stopped(
                        "The 3D view stopped unexpectedly.".to_string(),
                    ))
                });
            this.update(cx, |this, cx| {
                this.busy = false;
                match frame {
                    Ok((frame, level)) => {
                        tracing::debug!(
                            level,
                            gpu_ms = frame.gpu_ms,
                            width = frame.width,
                            height = frame.height,
                            "3D frame"
                        );
                        if level == 0 && frame.gpu_ms > SLOW_FRAME_MS {
                            this.slow_frames = this.slow_frames.saturating_add(1);
                        }
                        if let Some(buffer) =
                            image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)
                        {
                            let new = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                            if let Some(old) = this.image.replace(new) {
                                cx.defer(move |cx| cx.drop_image(old, None));
                            }
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
                if std::mem::take(&mut this.again) {
                    this.want_frame(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The camera moved: draw the coarse level now, the detailed one when it rests.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.moving = true;
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| {
                this.moving = false;
                this.want_frame(cx);
            })
            .ok();
        }));
        self.want_frame(cx);
    }

    /// Starts the helper again after "Preview stopped".
    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.session.retry();
        self.error = None;
        self.slow_frames = 0;
        self.want_frame(cx);
    }
}

impl Render for ModelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        self.scale = window.scale_factor();
        // A change of size (or the first paint) asks for a frame.
        if self.pixel_size() != self.drawn_size && !self.busy {
            if self.still && self.image.is_some() {
                // Resizing: keep the old picture, draw the new size once the size has settled.
                self.debounce = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(STILL_DEBOUNCE).await;
                    this.update(cx, |this, cx| this.want_frame(cx)).ok();
                }));
            } else {
                self.want_frame(cx);
            }
        }
        let cell = Rc::clone(&self.bounds);
        let this = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                if cell.get().size != bounds.size {
                    cell.set(bounds);
                    let this = this.clone();
                    cx.defer(move |cx| this.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        let body = div()
            .id("model-viewport")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(colors.well);
        if self.still {
            return match (&self.image, &self.error) {
                (Some(image), None) => body.child(measure).child(
                    img(ImageSource::Render(Arc::clone(image)))
                        .absolute()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
                _ => body.child(measure),
            };
        }
        let body = body
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        this.reset(cx);
                        return;
                    }
                    let kind = if event.modifiers.shift {
                        Drag::Pan
                    } else {
                        Drag::Orbit
                    };
                    this.drag = Some((kind, event.position));
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.drag = Some((Drag::Pan, event.position));
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some((kind, from)) = this.drag else {
                    return;
                };
                if event.pressed_button.is_none() {
                    this.drag = None;
                    return;
                }
                let dx = f32::from(event.position.x - from.x);
                let dy = f32::from(event.position.y - from.y);
                match kind {
                    Drag::Orbit => this.camera.orbit(dx, dy),
                    Drag::Pan => {
                        let height = f32::from(this.bounds.get().size.height);
                        this.camera.pan_by(dx, dy, height);
                    }
                }
                this.drag = Some((kind, event.position));
                this.moved(cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(20.0));
                this.camera.zoom_by(f32::from(delta.y) / 20.0);
                this.moved(cx);
                cx.stop_propagation();
            }))
            .child(measure);
        match (&self.image, &self.error) {
            (_, Some(error)) => {
                let stopped = matches!(error, ViewError::Stopped(_));
                let mut column = div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(space::S12)
                    .px(space::S16)
                    .child(div().text_color(colors.ink).child(if stopped {
                        "Preview stopped".to_string()
                    } else {
                        error.to_string()
                    }));
                if stopped {
                    column = column
                        .child(div().text_color(colors.ink3).child(
                            "The 3D view hit a problem with the graphics driver. Disk Atlas is fine."
                                .to_string(),
                        ))
                        .child(
                            div()
                                .id("model-try-again")
                                .key_context(crate::keymap::QUICK_LOOK_BUTTON)
                                .track_focus(&self.retry_focus)
                                .on_action(cx.listener(
                                    |this, _: &crate::keymap::controls::Press, _, cx| {
                                        this.try_again(cx);
                                    },
                                ))
                                .focus(|style| {
                                    crate::theme::keyboard_only(style, |style| {
                                        style.border_color(colors.ink)
                                    })
                                })
                                .px(space::S12)
                                .h(crate::theme::scale::size::CONTROL)
                                .flex()
                                .items_center()
                                .rounded(radius::row())
                                .border_1()
                                .border_color(colors.line)
                                .text_color(colors.ink)
                                .cursor_pointer()
                                .hover(|style| style.bg(colors.hover))
                                .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                                    // Enter arrives as `Press`; Space is the panel's.
                                    if !event.is_keyboard() {
                                        this.try_again(cx);
                                    }
                                }))
                                .child("Try again"),
                        );
                }
                body.flex().items_center().justify_center().child(column)
            }
            (Some(image), None) => body.child(
                img(ImageSource::Render(Arc::clone(image)))
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            ),
            (None, None) => body,
        }
    }
}

/// A still-picture entity for `model`, for the details pane.
pub fn make_still(model: ModelPreview, cx: &mut gpui::App) -> Entity<ModelView> {
    cx.new(|cx| ModelView::new_still(model, cx))
}

/// A viewport entity for `model`.
pub fn make(model: ModelPreview, wireframe: bool, cx: &mut gpui::App) -> Entity<ModelView> {
    cx.new(|cx| ModelView::new(model, wireframe, cx))
}
