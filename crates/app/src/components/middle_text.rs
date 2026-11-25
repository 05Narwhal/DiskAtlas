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

//! One line of a file name, cut in the middle to the width it is given (X6 Z5), with the whole
//! name in a tooltip. GPUI's `truncate` only cuts the end.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, ShapedLine, SharedString, Stateful, Style, Window, div,
    prelude::*, px, size,
};

use crate::components::sidebar::tooltip;
use crate::format;

/// `name` on one line, in the parent's text style. `id` must be unique in the window.
pub fn file_name(id: &'static str, name: SharedString) -> Stateful<Div> {
    let full = name.clone();
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(MiddleText { name })
        .tooltip(move |_, cx| tooltip(full.clone(), cx))
}

struct MiddleText {
    name: SharedString,
}

impl IntoElement for MiddleText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for MiddleText {
    /// The line shaped by the last measurement, and its height.
    type RequestLayoutState = Rc<RefCell<Option<(ShapedLine, Pixels)>>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style
            .line_height
            .to_pixels(font_size.into(), window.rem_size());
        // A line break in a name would not shape as one line.
        let name = self.name.replace(['\n', '\r'], " ");
        let shaped = Self::RequestLayoutState::default();
        let measured = shaped.clone();
        let layout =
            window.request_measured_layout(Style::default(), move |known, space, window, _| {
                let available = known.width.or(match space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MinContent => Some(px(0.)),
                    AvailableSpace::MaxContent => None,
                });
                let shape = |text: &str| {
                    window.text_system().shape_line(
                        SharedString::from(text.to_owned()),
                        font_size,
                        &[style.to_run(text.len())],
                        None,
                    )
                };
                let text = match available {
                    Some(width) => {
                        format::elide_name_middle(&name, f32::from(width.ceil()), |text| {
                            f32::from(shape(text).width)
                        })
                    }
                    None => name.as_str().into(),
                };
                let line = shape(&text);
                let bounds = size(line.width.ceil(), line_height);
                measured.replace(Some((line, line_height)));
                bounds
            });
        (layout, shaped)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((line, line_height)) = shaped.borrow().as_ref() {
            // A paint failure drops this one line for a frame; there is nothing to recover.
            let _ = line.paint(bounds.origin, *line_height, window, cx);
        }
    }
}
