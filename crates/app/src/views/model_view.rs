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
//! The model is drawn by `viewport` on the GPU, off the UI thread: a frame
//! is asked for when the camera, the size or the draw mode changes, one at a
//! time, and the newest wish wins. The finished frame is a picture GPUI shows.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Context, Entity, ImageSource, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage, ScrollWheelEvent, StyledImage,
    Task, Window, canvas, div, img, prelude::*, px,
};

use crate::preview::ModelPreview;
use crate::theme::{Theme, scale::space};
use crate::viewport::{self, Camera, Scene};

/// What a mouse drag does.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Orbit,
    Pan,
}

/// The viewport: owns the camera and the latest frame.
pub struct ModelView {
    model: ModelPreview,
    /// Built on the first frame, on the background executor.
    scene: Arc<Mutex<Option<Scene>>>,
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
    error: Option<String>,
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

impl ModelView {
    /// A viewport for `model`.
    pub fn new(model: ModelPreview, wireframe: bool) -> Self {
        Self {
            model,
            scene: Arc::new(Mutex::new(None)),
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
    pub fn new_still(model: ModelPreview) -> Self {
        Self {
            still: true,
            ..Self::new(model, false)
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
        self.want_frame(cx);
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
        let scene = Arc::clone(&self.scene);
        let mesh = Arc::clone(&self.model.mesh);
        let textures = Arc::clone(&self.model.textures);
        let (camera, wire) = (self.camera, self.wireframe);
        let rgb = {
            let c = Theme::get(cx).colors.ink2.to_rgb();
            [c.r, c.g, c.b]
        };
        cx.spawn(async move |this, cx| {
            let frame = cx
                .background_executor()
                .spawn(async move {
                    let mut slot = scene.lock().map_err(|_| "The viewer failed.".to_string())?;
                    if slot.is_none() {
                        *slot = Some(Scene::upload(mesh, &textures)?);
                    }
                    let scene = slot
                        .as_mut()
                        .ok_or_else(|| "The viewer failed.".to_string())?;
                    viewport::render(scene, &camera, w, h, wire, rgb)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match frame {
                    Ok(pixels) => {
                        if let Some(buffer) = image::RgbaImage::from_raw(w, h, pixels) {
                            let new = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                            if let Some(old) = this.image.replace(new) {
                                cx.defer(move |cx| cx.drop_image(old, None));
                            }
                        }
                    }
                    Err(message) => this.error = Some(message),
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
                this.want_frame(cx);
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
                this.want_frame(cx);
                cx.stop_propagation();
            }))
            .child(measure);
        match (&self.image, &self.error) {
            (_, Some(message)) => body.flex().items_center().justify_center().child(
                div()
                    .text_color(colors.ink3)
                    .px(space::S16)
                    .child(message.clone()),
            ),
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
    cx.new(|_| ModelView::new_still(model))
}

/// A viewport entity for `model`.
pub fn make(model: ModelPreview, wireframe: bool, cx: &mut gpui::App) -> Entity<ModelView> {
    cx.new(|_| ModelView::new(model, wireframe))
}
