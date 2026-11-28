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

//! One line of editable text, shaped once per frame and painted as quads (Y1 items 20, 4, 18).
//!
//! The caret and the selection are quads drawn over the shaped line, never boxes in the layout,
//! so moving the caret cannot move a single glyph (the old field split the text around a 1 px
//! caret box, which shifted the text after it by a pixel every time the caret crossed a char).
//! The line scrolls to keep the caret `FIELD_CARET_MARGIN` inside the field and is clipped to the
//! field's bounds, so nothing is drawn behind the next column.
//!
//! The element holds no text of its own: it takes the text, the selection and the caret, and
//! reports presses and drags as [`FieldPointer`]s to a handler that edits the owner's state. It
//! keeps only its scroll offset, in per-element window state under its id.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ShapedLine, SharedString, Style, TextRun,
    Window, fill, point, px, relative, size,
};

use crate::theme::metrics;

/// A press or drag in the field, in the owner's byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldPointer {
    /// The char boundary nearest the pointer.
    pub offset: usize,
    /// 1 for a click, 2 for a double-click, 3 for a triple.
    pub clicks: usize,
    pub shift: bool,
    /// The button is held and the pointer moved: extend the selection to `offset`.
    pub drag: bool,
}

impl FieldPointer {
    /// The edit this press or drag makes to a [`RenameEdit`].
    pub fn apply(&self, edit: &mut crate::state::rename::RenameEdit) {
        if self.drag {
            edit.drag_to(self.offset);
        } else {
            edit.press(self.offset, self.clicks, self.shift);
        }
    }
}

/// What the owner does with a [`FieldPointer`].
pub type PointerHandler = Rc<dyn Fn(&FieldPointer, &mut Window, &mut App)>;

/// The scroll offset that keeps a caret `margin` inside a field `view_w` wide, from `scroll`.
/// All in pixels as `f32`. Text that fits never scrolls; the offset never passes the end of the
/// text; a field too narrow for two margins shrinks them.
pub fn scroll_for_caret(
    scroll: f32,
    caret_x: f32,
    caret_w: f32,
    view_w: f32,
    text_w: f32,
    margin: f32,
) -> f32 {
    let max_scroll = (text_w + caret_w - view_w).max(0.0);
    if max_scroll == 0.0 {
        return 0.0;
    }
    let margin = margin.min(((view_w - caret_w) / 2.0).max(0.0));
    let mut scroll = scroll;
    if caret_x - scroll < margin {
        scroll = caret_x - margin;
    } else if caret_x + caret_w - scroll > view_w - margin {
        scroll = caret_x + caret_w + margin - view_w;
    }
    scroll.clamp(0.0, max_scroll)
}

/// The colors a field paints with.
#[derive(Clone, Copy)]
pub struct LineColors {
    pub ink: Hsla,
    /// The selection's fill, already translucent.
    pub selection: Hsla,
    pub caret: Hsla,
}

/// The line: build it, give it a stable id, and it paints and reports pointer edits.
pub struct TextLine {
    id: ElementId,
    text: SharedString,
    selection: Range<usize>,
    caret: usize,
    colors: LineColors,
    /// Fill the parent's width (rows) instead of sizing to the text (tiles).
    full_width: bool,
    on_pointer: Option<PointerHandler>,
}

impl TextLine {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        selection: Range<usize>,
        caret: usize,
        colors: LineColors,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            selection,
            caret,
            colors,
            full_width: true,
            on_pointer: None,
        }
    }

    pub fn fit_text(mut self) -> Self {
        self.full_width = false;
        self
    }

    pub fn on_pointer(mut self, handler: Option<PointerHandler>) -> Self {
        self.on_pointer = handler;
        self
    }
}

impl IntoElement for TextLine {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// What the line remembers between frames.
#[derive(Clone, Default)]
struct LineState {
    scroll: Pixels,
    /// A press started in the field and the button is still down.
    dragging: Rc<Cell<bool>>,
}

pub struct Prepaint {
    line: ShapedLine,
    hitbox: Hitbox,
    state: LineState,
    scroll: Pixels,
}

fn shape(text: &SharedString, ink: Hsla, window: &Window) -> ShapedLine {
    let style = window.text_style();
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: ink,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let font_size = style.font_size.to_pixels(window.rem_size());
    window
        .text_system()
        .shape_line(text.clone(), font_size, &[run], None)
}

/// The char boundary at or before `index` in `text`.
fn floor_boundary(text: &str, index: usize) -> usize {
    let mut at = index.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl Element for TextLine {
    type RequestLayoutState = ShapedLine;
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let line = shape(&self.text, self.colors.ink, window);
        let mut style = Style::default();
        style.size.height = window.line_height().into();
        if self.full_width {
            style.size.width = relative(1.).into();
        } else {
            style.size.width = (line.width + metrics::CARET_WIDTH).into();
            style.max_size.width = relative(1.).into();
        }
        (window.request_layout(style, [], cx), line)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        line: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let caret_x = line.x_for_index(floor_boundary(&self.text, self.caret));
        let line = line.clone();
        let id = id.expect("TextLine::id returns Some");
        window.with_element_state::<LineState, _>(id, |state, _| {
            let state = state.unwrap_or_default();
            let scroll = px(scroll_for_caret(
                f32::from(state.scroll),
                f32::from(caret_x),
                f32::from(metrics::CARET_WIDTH),
                f32::from(bounds.size.width),
                f32::from(line.width),
                f32::from(metrics::FIELD_CARET_MARGIN),
            ));
            let state = LineState { scroll, ..state };
            (
                Prepaint {
                    line,
                    hitbox,
                    state: state.clone(),
                    scroll,
                },
                state,
            )
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _line: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let left = bounds.left() - prepaint.scroll;
        let line = &prepaint.line;
        let selection = self.selection.clone();
        let paint_selection = !selection.is_empty() && selection.end <= self.text.len();
        let caret_x = left + line.x_for_index(floor_boundary(&self.text, self.caret));
        let colors = self.colors;
        // Everything is clipped to the field: nothing draws behind the next column.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if paint_selection {
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(left + line.x_for_index(selection.start), bounds.top()),
                        point(left + line.x_for_index(selection.end), bounds.bottom()),
                    ),
                    colors.selection,
                ));
            }
            if let Err(error) =
                line.paint(point(left, bounds.top()), window.line_height(), window, cx)
            {
                tracing::warn!(%error, "a text field could not paint its text");
            }
            if !paint_selection {
                window.paint_quad(fill(
                    Bounds::new(
                        point(caret_x, bounds.top()),
                        size(metrics::CARET_WIDTH, bounds.size.height),
                    ),
                    colors.caret,
                ));
            }
        });
        window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);

        let Some(handler) = self.on_pointer.clone() else {
            return;
        };
        let text = self.text.clone();
        let scroll = prepaint.scroll;
        let line = prepaint.line.clone();
        let offset_at = Rc::new(move |x: Pixels| {
            floor_boundary(&text, line.closest_index_for_x(x - bounds.left() + scroll))
        });
        // The press goes to the field alone: the row under it must not open, drag or select.
        {
            let hitbox = prepaint.hitbox.clone();
            let dragging = prepaint.state.dragging.clone();
            let handler = handler.clone();
            let offset_at = offset_at.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                {
                    dragging.set(true);
                    handler(
                        &FieldPointer {
                            offset: offset_at(event.position.x),
                            clicks: event.click_count,
                            shift: event.modifiers.shift,
                            drag: false,
                        },
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }
            });
        }
        // A drag that started in the field follows the pointer anywhere in the window.
        if prepaint.state.dragging.get() {
            let dragging = prepaint.state.dragging.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    dragging.set(false);
                    return;
                }
                handler(
                    &FieldPointer {
                        offset: offset_at(event.position.x),
                        clicks: 1,
                        shift: true,
                        drag: true,
                    },
                    window,
                    cx,
                );
            });
            let dragging = prepaint.state.dragging.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                if phase == DispatchPhase::Bubble {
                    dragging.set(false);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_fits_never_scrolls() {
        assert_eq!(scroll_for_caret(5.0, 10.0, 2.0, 200.0, 100.0, 12.0), 0.0);
    }

    #[test]
    fn the_caret_keeps_its_margin_at_both_edges() {
        // 400 px of text in a 100 px field.
        let right = scroll_for_caret(0.0, 150.0, 2.0, 100.0, 400.0, 12.0);
        assert_eq!(right, 150.0 + 2.0 + 12.0 - 100.0);
        let left = scroll_for_caret(right, 60.0, 2.0, 100.0, 400.0, 12.0);
        assert_eq!(left, 60.0 - 12.0);
        // The end of the text stops at the end, not past it.
        assert_eq!(scroll_for_caret(0.0, 400.0, 2.0, 100.0, 400.0, 12.0), 302.0);
    }

    #[test]
    fn a_narrow_field_shrinks_the_margins_instead_of_fighting() {
        let scroll = scroll_for_caret(0.0, 50.0, 2.0, 20.0, 400.0, 12.0);
        // Margin 9 px each side: the caret stays inside the 20 px view.
        let at = 50.0 - scroll;
        assert!((0.0..=18.0).contains(&at), "caret at {at}");
    }
}
