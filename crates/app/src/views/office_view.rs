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

//! An Office file in the Quick Look Preview tab (X2 P5, spec §4.5): the built-in renderer's
//! document column, or the P4 grid with a tab per sheet.

use gpui::{
    AnyElement, Context, Entity, IntoElement, Render, SharedString, Stateful, Window, div,
    prelude::*,
};

use crate::components::handler_pane::{HandlerPane, Shown, handler_view};
use crate::components::markdown as markdown_view;
use crate::preview::OfficePreview;
use crate::preview::office::Body;
use crate::theme::{
    Colors, Theme,
    scale::{radius, space, text},
};
use crate::views::table_view::TableView;

/// One Office file on screen.
pub struct OfficeView {
    preview: OfficePreview,
    /// The sheet shown.
    sheet: usize,
    table: Option<Entity<TableView>>,
    /// The system's preview handler, laid over the built-in view when it works (host files).
    handler: Entity<HandlerPane>,
}

impl OfficeView {
    pub fn new(preview: OfficePreview, cx: &mut Context<Self>) -> Self {
        let handler = cx.new(|_| HandlerPane::new(preview.host_path.as_deref()));
        Self {
            preview,
            sheet: 0,
            table: None,
            handler,
        }
    }

    /// The Preview tab is not on screen: take the handler's window off the body.
    pub fn hide(&self, cx: &mut Context<Self>) {
        self.handler.update(cx, |pane, _| pane.hide());
    }

    /// Whether this view shows `preview`.
    pub fn is_for(&self, preview: &OfficePreview) -> bool {
        self.preview.is_same(preview)
    }

    fn pick(&mut self, sheet: usize, cx: &mut Context<Self>) {
        if sheet != self.sheet {
            self.sheet = sheet;
            self.table = None;
            cx.notify();
        }
    }

    /// Whether the system's preview handler has, or is about to have, its window over the body.
    pub fn covered(&self, cx: &gpui::App) -> bool {
        self.handler.read(cx).shown() != Shown::Builtin
    }

    /// The sheet tabs for the full screen top bar, which holds them there. `None` when the file
    /// has one sheet or none, or the preview handler shows it.
    pub fn bar_controls(
        &mut self,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<gpui::Div>> {
        if self.handler.read(cx).shown() == Shown::Handler {
            return None;
        }
        let Body::Sheets(sheets) = &self.preview.body else {
            return None;
        };
        if sheets.len() < 2 {
            return None;
        }
        Some(
            div()
                .id("office-bar-sheets")
                .flex()
                .flex_row()
                .gap(space::S4)
                .min_w_0()
                .overflow_x_scroll()
                .children(self.sheet_tabs(colors, cx)),
        )
    }

    /// One button per sheet, the shown one filled.
    fn sheet_tabs(&self, colors: &Colors, cx: &mut Context<Self>) -> Vec<Stateful<gpui::Div>> {
        let Body::Sheets(sheets) = &self.preview.body else {
            return Vec::new();
        };
        let current = self.sheet.min(sheets.len().saturating_sub(1));
        let (ink, ink3, field, hover) = (colors.ink, colors.ink3, colors.field, colors.hover);
        sheets
            .iter()
            .enumerate()
            .map(|(index, sheet)| {
                let selected = index == current;
                div()
                    .id(("office-sheet", index))
                    .flex_none()
                    .px(space::S8)
                    .py(space::S4)
                    .rounded(radius::row())
                    .text_size(text::SMALL.size)
                    .text_color(if selected { ink } else { ink3 })
                    .when(selected, |tab| tab.bg(field))
                    .when(!selected, |tab| tab.hover(move |tab| tab.bg(hover)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx)))
                    .child(SharedString::from(sheet.name.clone()))
            })
            .collect()
    }

    fn sheets(&mut self, fullscreen: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors: Colors = Theme::get(cx).colors;
        let Body::Sheets(sheets) = &self.preview.body else {
            return div().into_any_element();
        };
        let sheets = sheets.clone();
        let current = self.sheet.min(sheets.len().saturating_sub(1));
        if self.table.is_none()
            && let Some(sheet) = sheets.get(current)
        {
            let table = sheet.table.clone();
            self.table = Some(cx.new(|_| TableView::new(table)));
        }
        let tabs = div()
            .flex()
            .flex_none()
            .flex_row()
            .gap(space::S4)
            .px(space::S8)
            .py(space::S4)
            .overflow_x_hidden()
            .bg(colors.well)
            .border_b_1()
            .border_color(colors.line)
            .children(self.sheet_tabs(&colors, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(sheets.len() > 1 && !fullscreen, |column| column.child(tabs))
            .child(div().flex_1().min_h_0().children(self.table.clone()))
            .into_any_element()
    }
}

impl Render for OfficeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let builtin = self.builtin(window.is_fullscreen(), cx);
        if self.handler.read(cx).shown() == Shown::Builtin {
            return builtin;
        }
        // The built-in view is drawn at once; the handler's window covers it when it is ready.
        div()
            .size_full()
            .relative()
            .child(builtin)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(handler_view(&self.handler)),
            )
            .into_any_element()
    }
}

impl OfficeView {
    /// The built-in renderer's view of the file.
    fn builtin(&mut self, fullscreen: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors: Colors = Theme::get(cx).colors;
        match &self.preview.body {
            Body::Document { doc, images } => {
                markdown_view::render_with_images("quick-look-office", doc, images, &colors)
                    .into_any_element()
            }
            Body::Sheets(_) => self.sheets(fullscreen, cx),
            Body::Legacy | Body::Protected => {
                let (headline, detail) = if matches!(self.preview.body, Body::Protected) {
                    (
                        "This file is password protected.",
                        format!(
                            "This is a {}. Open it in its own app to enter the password.",
                            self.preview.kind
                        ),
                    )
                } else {
                    (
                        "No preview for this file.",
                        format!("This is a {}. Open it in its own app.", self.preview.kind),
                    )
                };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(space::S4)
                    .text_color(colors.ink3)
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink2)
                            .child(headline),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL.size)
                            .child(SharedString::from(detail)),
                    )
                    .into_any_element()
            }
        }
    }
}
