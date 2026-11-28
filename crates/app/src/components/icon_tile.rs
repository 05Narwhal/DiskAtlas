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

//! One tile of the icon view (`r1-redesign.md` 1.7): a picture or the kind's glyph on its wash
//! tile, and the name under it in at most two lines.

use std::sync::Arc;

use disk_atlas_lib::fs::NodeKind;
use disk_atlas_lib::mac::SystemItem;
use disk_atlas_lib::search::kind::classify_entry;
use gpui::{
    AnimationExt, App, ElementId, ImageSource, IntoElement, MouseButton, MouseDownEvent, ObjectFit,
    Pixels, RenderImage, RenderOnce, SharedString, StyledImage, Window, div, img, prelude::*, px,
    svg,
};

use crate::components::thumb_spinner::thumb_spinner;
use crate::state::icon_grid::LABEL_HEIGHT;
use crate::state::listing::Row;
use crate::state::thumbnails::Wait;
use crate::theme::{
    Glyph, Theme, metrics,
    scale::{radius, space},
};

type Decorate = Box<dyn FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>>;
type MouseDownHandler = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

/// One entry of the folder, as a tile.
#[derive(IntoElement)]
pub struct IconTile {
    name: SharedString,
    glyph: Glyph,
    /// A known folder's own icon, drawn in place of the kind glyph.
    folder_icon: Option<crate::theme::Icon>,
    /// Decoded picture of the file, when the thumbnail pipeline has one.
    thumbnail: Option<Arc<RenderImage>>,
    /// The thumbnail just arrived: it fades in.
    fresh: bool,
    /// The thumbnail is still being made, or has just arrived after a spinner.
    wait: Wait,
    node: u64,
    link: bool,
    editing: Option<crate::state::rename::RenameEdit>,
    /// A press anywhere outside the name field while it is open (X9 item 3).
    on_rename_outside: Option<MouseDownHandler>,
    on_rename_pointer: Option<crate::components::text_line::PointerHandler>,
    /// Disk Atlas's colour label, 1 to 7; 0 for none.
    label: u8,
    selected: bool,
    cursor: bool,
    system: bool,
    dimmed: bool,
    /// Opacity while the dim animates after a filter change (overrides `dimmed`).
    dim_level: Option<f32>,
    position: usize,
    side: Pixels,
    on_mouse_down: Option<MouseDownHandler>,
    /// Last word on the element: the explorer hangs drag and drop on it.
    decorate: Option<Decorate>,
    on_context_menu: Option<MouseDownHandler>,
}

impl IconTile {
    /// The tile for `row` at list `position`, `side` pixels across.
    pub fn new(row: &Row<'_>, position: usize, side: Pixels) -> Self {
        let entry = &row.entry;
        Self {
            name: SharedString::from(entry.name.to_owned()),
            glyph: Glyph::from_class(classify_entry(entry.name, entry.is_browsable(), None)),
            folder_icon: None,
            thumbnail: None,
            fresh: false,
            wait: Wait::None,
            node: entry.node.0,
            link: entry.kind == NodeKind::Symlink,
            editing: None,
            on_rename_outside: None,
            on_rename_pointer: None,
            label: 0,
            selected: row.selected,
            cursor: row.cursor,
            system: false,
            dimmed: false,
            dim_level: None,
            position,
            side,
            on_mouse_down: None,
            decorate: None,
            on_context_menu: None,
        }
    }

    /// Draws `image` in place of the glyph.
    pub fn thumbnail(mut self, image: Option<Arc<RenderImage>>) -> Self {
        self.thumbnail = image;
        self
    }

    /// Draws a known folder's own icon in place of the kind glyph.
    pub fn folder_icon(mut self, icon: Option<crate::theme::Icon>) -> Self {
        self.folder_icon = icon;
        self
    }

    /// Fades the thumbnail in (it arrived a moment ago).
    pub fn fresh(mut self, fresh: bool) -> Self {
        self.fresh = fresh;
        self
    }

    /// Shows the spinner of a thumbnail on its way.
    pub fn wait(mut self, wait: Wait) -> Self {
        self.wait = wait;
        self
    }

    /// The colour label (1 to 7) drawn as a dot before the name; 0 draws none.
    pub fn label(mut self, colour: u8) -> Self {
        self.label = colour;
        self
    }

    /// Called on a press or drag inside the name field while the name is being edited.
    pub fn on_rename_pointer(
        mut self,
        handler: impl Fn(&crate::components::text_line::FieldPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_rename_pointer = Some(std::rc::Rc::new(handler));
        self
    }

    /// Called on a press outside the name field while the name is being edited.
    pub fn on_rename_outside(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_rename_outside = Some(Box::new(handler));
        self
    }

    /// Draws the name as an edit field.
    pub fn editing(mut self, edit: Option<crate::state::rename::RenameEdit>) -> Self {
        self.editing = edit;
        self
    }

    /// Drawn quieter without being a housekeeping item (the picker's filter).
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// An opacity that replaces the dimmed state's, for the fade after a filter change.
    pub fn dim_level(mut self, level: f32) -> Self {
        self.dim_level = Some(level);
        self
    }

    /// Marks a housekeeping item: drawn quieter.
    pub fn system(mut self, item: Option<SystemItem>) -> Self {
        self.system = item.is_some();
        self
    }

    /// Runs `decorate` on the finished element (drag source, drop target).
    pub fn decorate(
        mut self,
        decorate: impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> + 'static,
    ) -> Self {
        self.decorate = Some(Box::new(decorate));
        self
    }

    /// [`Self::decorate`] when there is something to hang.
    pub fn decorate_with(
        self,
        decorate: Option<
            impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> + 'static,
        >,
    ) -> Self {
        match decorate {
            Some(decorate) => self.decorate(decorate),
            None => self,
        }
    }

    /// Called on a left press on the tile.
    pub fn on_mouse_down(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mouse_down = Some(Box::new(handler));
        self
    }

    /// Called on a right press on the tile.
    pub fn on_context_menu(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for IconTile {
    fn render(mut self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let (name_color, icon_color) = if self.selected {
            (colors.on_mark, colors.on_mark)
        } else {
            (colors.ink, colors.tint(self.glyph))
        };
        let outlined = self.cursor && !self.selected;
        // The picture's box: the tile less the padding, square.
        let well = self.side - space::S16;
        let glyph_side = (well * 0.5).max(px(16.));
        let spinner = thumb_spinner(
            self.wait,
            self.node,
            crate::theme::motion::reduced(cx),
            &colors,
        );

        let picture = match self.thumbnail {
            Some(image) => div()
                .size(well)
                .flex()
                .items_center()
                .justify_center()
                .child({
                    let picture = img(ImageSource::Render(image))
                        .max_w(well)
                        .max_h(well)
                        .object_fit(ObjectFit::Contain)
                        .rounded(radius::mark());
                    if self.fresh {
                        let timing = crate::theme::motion::timing_for(
                            crate::theme::motion::QUICK,
                            crate::theme::motion::reduced(cx),
                        );
                        picture
                            .with_animation(
                                ElementId::from(("icon-thumb", self.position)),
                                timing.animation(),
                                |picture, delta| picture.opacity(delta),
                            )
                            .into_any_element()
                    } else {
                        picture.into_any_element()
                    }
                }),
            None => div()
                .size(well)
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius::well())
                .when(!self.selected, |tile| tile.bg(colors.wash(self.glyph)))
                .child(
                    svg()
                        .path(
                            self.folder_icon
                                .map_or_else(|| self.glyph.path(), crate::theme::Icon::path),
                        )
                        .size(glyph_side)
                        .text_color(icon_color),
                ),
        };
        let picture = picture.relative().children(spinner);

        let label_name = self.name.clone();
        let mut label = div()
            .w_full()
            .h(px(LABEL_HEIGHT))
            .overflow_hidden()
            .text_center()
            .line_clamp(2)
            .text_color(name_color)
            .child(label_name.clone());
        if self.link {
            label = label.italic();
        }
        let dot = (self.label != 0
            && cx
                .try_global::<crate::state::settings::Settings>()
                .is_none_or(|s| s.bool_of("label_dots")))
        .then(|| crate::theme::colors::label_colour(self.label))
        .flatten();
        if let Some(dot) = dot {
            // The dot sits before the name; the pair is centred as the name alone would be.
            label = div()
                .w_full()
                .h(px(LABEL_HEIGHT))
                .overflow_hidden()
                .flex()
                .flex_row()
                .justify_center()
                .items_start()
                .gap(space::S4)
                .child(
                    div()
                        .flex_none()
                        .mt(space::S4)
                        .size(crate::theme::metrics::LABEL_DOT)
                        .rounded_full()
                        .bg(dot)
                        .border_1()
                        .border_color(colors.line),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_center()
                        .line_clamp(2)
                        .text_color(name_color)
                        .when(self.link, |name| name.italic())
                        .child(label_name),
                );
        }
        if let Some(edit) = &self.editing {
            let outside = self.on_rename_outside.take();
            label = div()
                .w_full()
                .h(px(LABEL_HEIGHT))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id(("tile-name", self.position))
                        .max_w_full()
                        .when_some(outside, |name, handler| name.on_mouse_down_out(handler))
                        .child(crate::components::rename_text::rename_text(
                            ("tile-name-text", self.position),
                            edit,
                            &colors,
                            crate::theme::motion::reduced(cx),
                            self.selected,
                            false,
                            self.on_rename_pointer.take(),
                        )),
                );
        }

        let mut tile = div()
            .id(ElementId::from(("icon-tile", self.position)))
            .flex_none()
            .w(self.side)
            .h(self.side + px(LABEL_HEIGHT))
            .flex()
            .flex_col()
            .items_center()
            .gap(space::S4)
            .p(space::S8)
            .pb(space::S4)
            .rounded(radius::row())
            .child(picture)
            .child(label);
        tile = if self.selected {
            tile.bg(colors.mark)
        } else {
            tile.hover(|style| style.bg(colors.hover))
        };
        if outlined {
            tile = tile.border(metrics::HAIRLINE).border_color(colors.ink3);
        }
        if let Some(level) = self.dim_level {
            tile = tile.opacity(level);
        } else if self.system || self.dimmed {
            tile = tile.opacity(metrics::SYSTEM_ITEM_OPACITY);
        }
        if let Some(handler) = self.on_mouse_down {
            tile = tile.on_mouse_down(MouseButton::Left, handler);
        }
        if let Some(handler) = self.on_context_menu {
            tile = tile.on_mouse_down(MouseButton::Right, handler);
        }
        match self.decorate {
            Some(decorate) => decorate(tile),
            None => tile,
        }
    }
}
