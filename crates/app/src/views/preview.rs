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

//! The Quick Look panel: the body of Quick Look's own window (`views/aux_window.rs`) with the
//! Preview, Bytes and Details tabs.
//!
//! The view holds no data of its own beyond focus, scroll positions and two small caches of
//! what it derived from `QuickLook` (the widest text row, the Details rows). Everything that
//! reads a disk lives in `state/quick_look.rs` and runs on the background executor; this file
//! only draws what has arrived. Design: `m5-quicklook-copy.md` §4 and
//! `r1-redesign.md` 6.
//!
//! Keys: the window has no workspace, so the panel's root holds focus and handles every
//! Quick Look action itself: the arrow keys move the selection of the main window's list and
//! the panel follows it, Tab cycles inside the panel ([`QuickLookPanel::cycle_focus`]), and
//! Escape or Space closes the window. The actions are in `keymap.rs`.
//! [`QuickLookWindow`] is how a workspace opens that window and notices it closing.

use std::ops::Range;
use std::sync::Arc;

use disk_atlas_lib::fs::{NodeKind, Stream};
use disk_atlas_lib::search::kind::classify_entry;
use gpui::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, App, ClickEvent, Context, DispatchPhase,
    Div, ElementId, Empty, Entity, FocusHandle, Focusable, FontWeight, Hsla, ImageSource,
    IntoElement, ListAlignment, ListHorizontalSizingBehavior, ListState, MouseButton,
    MouseMoveEvent, ObjectFit, Pixels, Render, SharedString, Stateful, StyledImage, Subscription,
    UniformListScrollHandle, Window, canvas, div, ease_out_quint, img, linear_color_stop,
    linear_gradient, list, point, prelude::*, px, size, svg, transparent_black, uniform_list,
};

use crate::assets::icon;

use crate::components::html_pane::{HtmlPane, html_view};
use crate::components::markdown as markdown_view;
use crate::components::menu::{MenuItem, MenuSlot};
use crate::components::middle_text::file_name;
use crate::components::selectable_text::TextSelect;
use crate::format;
use crate::keymap::{self, QUICK_LOOK, QUICK_LOOK_BUTTON, controls, quick_look as actions};
use crate::platform::keep_on_top;
use crate::preview::html as html_rules;
use crate::preview::markdown::{self, Doc};
use crate::preview::media::MediaKind;
use crate::preview::{
    ImagePreview, MAX_TEXT_BYTES, MediaPreview, ModelPreview, OfficePreview, PdfPreview, Preview,
    TablePreview, TextPreview,
};
use crate::state::facts::{DetailRow, kind_text, tab_rows};
use crate::state::listing::Motion;
use crate::state::quick_look::{LoadState, QuickLook, Tab, tab_after_fork_switch};
use crate::state::settings::{SettingValue, Settings};
use crate::theme::{
    Colors, Glyph, Theme, fonts, metrics, motion,
    scale::{radius, space, text},
};
use crate::views::aux_window::{self, AuxOptions};
use crate::views::bytes::BytesView;
use crate::views::media_view::{MediaView, SEEK_STEP};
use crate::views::model_view::{self, ModelView};
use crate::views::office_view::OfficeView;
use crate::views::pdf_view::PdfView;
use crate::views::table_view::TableView;
use crate::views::zoom_pan::ZoomPan;

/// A horizontal key press scrolls the text by this fraction of its width.
const HORIZONTAL_STEP_DIVISOR: f32 = 4.0;

/// The stop after `current` in a ring of `len` focus stops, or before it. `current` is `None`
/// when focus is outside the ring: forward enters at the first stop, backward at the last.
fn cycle(current: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (current, forward) {
        (None, true) => 0,
        (None, false) => len - 1,
        (Some(at), true) => (at + 1) % len,
        (Some(at), false) => (at + len - 1) % len,
    })
}

/// "1,024 × 768 pixels", "800 × 600 pixels, 12 frames"
fn pixels_text(width: u32, height: u32, frames: usize) -> String {
    let mut text = format!(
        "{} \u{d7} {} pixels",
        format::grouped(u64::from(width)),
        format::grouped(u64::from(height))
    );
    if frames > 1 {
        text.push_str(&format!(", {} frames", format::grouped(frames as u64)));
    }
    text
}

/// The header's second line: "PNG image \u{b7} 1,024 \u{d7} 768 pixels \u{b7} 2.1 MB". Parts that
/// are not known yet are left out.
fn meta_line(kind: &str, pixels: Option<String>, size: Option<u64>) -> String {
    let mut parts = vec![kind.to_owned()];
    parts.extend(pixels);
    parts.extend(size.map(format::size));
    parts.join(" \u{b7} ")
}

/// The line under the header when the text is cut: "Showing the first 256 KB".
fn truncated_note() -> String {
    format!("Showing the first {}", format::size(MAX_TEXT_BYTES as u64))
}

/// The row of `text` with the most characters, tabs counted as the four spaces they are drawn
/// as. Its width sizes the list, so horizontal scrolling reaches the end of the longest line.
fn widest_row(text: &TextPreview) -> usize {
    let mut best = (0, 0);
    for index in 0..text.row_count() {
        let Some(row) = text.row(index) else { continue };
        let tabs = row.bytes().filter(|&byte| byte == b'\t').count();
        let width = row.chars().count() + tabs * 3;
        if width > best.1 {
            best = (index, width);
        }
    }
    best.0
}

/// A centred sentence, with an optional line of advice under it.
fn message(text: &str, hint: Option<&str>, colors: &Colors) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap(space::S8)
        .items_center()
        .justify_center()
        .px(space::S16)
        .text_color(colors.ink3)
        .child(SharedString::from(text.to_owned()))
        .children(hint.map(|hint| SharedString::from(hint.to_owned())))
}

/// Whether HTML files get the webview page view. On Windows the webview sits in an owned popup /// window over the body (GPUI draws through DirectComposition, which hides child windows; see /// `components/html_pane.rs`). Where no backend exists the pane reports a failure and the panel /// shows the source with a notice. Kept as a switch to turn the feature off in one place.
const HTML_WEBVIEW: bool = true;

/// The full screen top bar (W10): it slides down while the pointer is in the top zone and goes
/// 1.5 s after the pointer leaves it.
#[derive(Default)]
struct FullBar {
    /// Showing (or about to).
    shown: bool,
    /// Sliding away: still drawn until the slide ends.
    exiting: bool,
    /// The pointer is below the bar and the hide timer runs.
    leaving: bool,
    /// Counts every change of state; a timer acts only when nothing changed since it began.
    generation: u64,
    /// Counts each slide, so each plays its animation once.
    cycle: u64,
    /// The Details panel at the right is open.
    details: bool,
    /// Counts each opening of the Details panel, so each slide-in plays once.
    details_cycle: usize,
    /// The Details rows are drawn in the narrow glass panel (full screen): shorter labels.
    narrow_rows: bool,
}

/// The colours of text and controls on a dark glass over the picture (the full screen bar and
/// Details panel): light whatever the theme.
fn on_scrim(colors: Colors) -> Colors {
    let mut glass = colors;
    glass.ink = colors.on_mark;
    glass.ink2 = colors.on_mark.alpha(0.78);
    glass.ink3 = colors.on_mark.alpha(0.6);
    glass.sheet = colors.stage();
    glass.well = colors.on_mark.alpha(0.14);
    glass.field = colors.on_mark.alpha(0.16);
    glass.hover = colors.on_mark.alpha(0.16);
    glass.line = colors.on_mark.alpha(0.14);
    glass
}

/// The Quick Look panel.
pub struct QuickLookPanel {
    /// The top bar of the full screen view.
    bar: FullBar,
    quick_look: Entity<QuickLook>,
    /// The Bytes tab: it reads the stream and draws the grid itself.
    bytes: Entity<BytesView>,
    /// Tab stops of the header, in order: the three tabs, then the fork switch's two buttons
    /// (while it shows), then the close button.
    tab_focus: [FocusHandle; 3],
    fork_focus: [FocusHandle; 2],
    /// The Rendered / Source control of a Markdown file.
    view_focus: [FocusHandle; 2],
    /// The "Load remote content" button of an HTML file.
    remote_focus: FocusHandle,
    /// The webview behind the rendered view of an HTML file.
    html: Entity<HtmlPane>,
    /// The 3D viewport of the model on screen.
    model: Option<Entity<ModelView>>,
    /// The player of the video or audio file on screen.
    media: Option<Entity<MediaView>>,
    /// The grid of the CSV file on screen.
    table: Option<Entity<TableView>>,
    office: Option<Entity<OfficeView>>,
    /// The viewer of the PDF on screen.
    pdf: Option<Entity<PdfView>>,
    /// Rendered (true) or Source for Markdown files; kept while the window lives.
    rendered: bool,
    /// The parsed Markdown, with the generation it was parsed for.
    markdown: Option<(u64, Arc<Doc>)>,
    /// The keep-on-top state last given to the window.
    on_top: bool,
    text_scroll: UniformListScrollHandle,
    /// The selection in the text preview, and the menu of its right click (Y4 U4).
    select: TextSelect,
    menu: MenuSlot,
    /// The Details tab's list: rows of their own heights, as a value wraps (X7 item 2).
    details_list: ListState,
    /// The text list's widest row, with the generation it was found for.
    widest: Option<(u64, usize)>,
    /// The generation whose text the scroll position belongs to.
    scrolled_for: u64,
    /// The Details tab's rows, with the generation they were built for.
    detail_rows: Option<(u64, Arc<[DetailRow]>)>,
    /// Zoom and pan of the picture on screen.
    zoom: ZoomPan,
    /// The window was full screen at the last render: the viewers' own toolbars are in the
    /// top bar then.
    fullscreen: bool,
    /// Read once: the fade is not played.
    reduced_motion: bool,
    /// Held by the panel's root, so the `QuickLook` key context is on the focus path while the
    /// window is open (a context on an ancestor that is not focused is not in the stack).
    focus: FocusHandle,
    _subscription: Subscription,
}

impl QuickLookPanel {
    /// The panel over `quick_look`. It draws nothing while that is closed.
    pub fn new(quick_look: Entity<QuickLook>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&quick_look, |_, _, cx| cx.notify());
        // A change of the keep-on-top setting reaches the window at its next frame.
        cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
        let reduced_motion = motion::reduced(cx);
        let bytes = cx.new(|cx| BytesView::new(quick_look.clone(), cx));
        Self {
            bar: FullBar::default(),
            quick_look,
            bytes,
            tab_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            fork_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            view_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            remote_focus: cx.focus_handle().tab_stop(true),
            html: cx.new(|_| HtmlPane::default()),
            model: None,
            table: None,
            office: None,
            pdf: None,
            media: None,
            rendered: true,
            markdown: None,
            on_top: false,
            text_scroll: UniformListScrollHandle::new(),
            select: TextSelect::default(),
            menu: MenuSlot::default(),
            details_list: ListState::new(
                0,
                ListAlignment::Top,
                metrics::QUICK_LOOK_DETAILS_OVERDRAW,
            ),
            widest: None,
            scrolled_for: 0,
            detail_rows: None,
            zoom: ZoomPan::default(),
            fullscreen: false,
            reduced_motion,
            focus: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    /// The panel's focus stops in Tab order: the header's buttons, the Bytes grid while that tab
    /// shows, then the close button.
    fn focus_order(&self, cx: &Context<Self>) -> Vec<FocusHandle> {
        let mut order: Vec<FocusHandle> = self.tab_focus.to_vec();
        if self.quick_look.read(cx).has_resource_fork() {
            order.extend(self.fork_focus.iter().cloned());
        }
        if self.shows_markdown(cx) {
            order.extend(self.view_focus.iter().cloned());
            if self.shows_html(cx) {
                order.push(self.remote_focus.clone());
            }
        }
        if self.shows_model(cx) {
            order.extend(self.view_focus.iter().cloned());
            order.push(self.remote_focus.clone());
        }
        if self.quick_look.read(cx).tab() == Tab::Bytes {
            order.push(self.bytes.read(cx).focus_stop());
        }
        order
    }

    /// Whether the Preview tab shows a Markdown file's text, so the Rendered / Source control
    /// is on screen.
    fn shows_markdown(&self, cx: &Context<Self>) -> bool {
        let quick_look = self.quick_look.read(cx);
        quick_look.tab() == Tab::Preview
            && matches!(quick_look.state(), LoadState::Ready(Preview::Text(text)) if !text.text().is_empty())
            && quick_look.subject().is_some_and(|subject| {
                markdown::is_markdown_name(&subject.name)
                    || (HTML_WEBVIEW && html_rules::is_html_name(&subject.name))
            })
    }

    /// Whether the Preview tab shows a 3D model, so Shaded / Wireframe / Reset are on screen.
    fn shows_model(&self, cx: &Context<Self>) -> bool {
        let quick_look = self.quick_look.read(cx);
        quick_look.tab() == Tab::Preview
            && matches!(quick_look.state(), LoadState::Ready(Preview::Model(_)))
    }

    /// Whether the Preview tab shows a video or audio player.
    fn shows_media(&self, cx: &Context<Self>) -> bool {
        let quick_look = self.quick_look.read(cx);
        quick_look.tab() == Tab::Preview
            && matches!(quick_look.state(), LoadState::Ready(Preview::Media(media)) if media.sidecar)
    }

    /// Whether an Office file's Preview tab is on screen, so a preview handler's window may show.
    fn shows_office(&self, cx: &Context<Self>) -> bool {
        let quick_look = self.quick_look.read(cx);
        quick_look.is_open()
            && quick_look.tab() == Tab::Preview
            && matches!(quick_look.state(), LoadState::Ready(Preview::Office(_)))
    }

    /// Runs `act` on the player when one is on screen; false when none is, so the key can mean
    /// something else.
    fn with_player(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut MediaView, &mut Context<MediaView>),
    ) -> bool {
        match (&self.media, self.shows_media(cx)) {
            (Some(view), true) => {
                view.update(cx, act);
                true
            }
            _ => false,
        }
    }

    /// Whether the Rendered view of an HTML file is on screen, so the webview is shown.
    fn shows_html(&self, cx: &Context<Self>) -> bool {
        self.rendered
            && self.html.read(cx).failure().is_none()
            && self.shows_markdown(cx)
            && self
                .quick_look
                .read(cx)
                .subject()
                .is_some_and(|subject| html_rules::is_html_name(&subject.name))
    }

    /// Tab (or Shift+Tab) in the window: moves focus to the next stop of the panel and wraps, so
    /// focus stays inside until Escape.
    pub fn cycle_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.focus_order(cx);
        let current = order
            .iter()
            .position(|handle| handle.contains_focused(window, cx));
        if let Some(next) = cycle(current, order.len(), forward) {
            window.focus(&order[next]);
        }
    }

    /// Scrolls the text preview by `pages_x` and `pages_y` of its size (a page vertically, a
    /// fraction of the width horizontally; negative is up or left).
    fn scroll_text(&mut self, columns: i32, pages: i32, cx: &mut Context<Self>) {
        let handle = self.text_scroll.0.borrow().base_handle.clone();
        let (offset, max, bounds) = (handle.offset(), handle.max_offset(), handle.bounds());
        let x = offset.x - bounds.size.width / HORIZONTAL_STEP_DIVISOR * columns as f32;
        let y = offset.y - bounds.size.height * pages as f32;
        handle.set_offset(point(
            x.max(-max.width).min(Pixels::ZERO),
            y.max(-max.height).min(Pixels::ZERO),
        ));
        cx.notify();
    }

    /// A Markdown or HTML file's rendered view is on screen, not its source.
    fn shows_rendered_page(&self, cx: &Context<Self>) -> bool {
        self.shows_markdown(cx)
            && self.rendered
            && !(self.subject_is_html(cx) && self.html.read(cx).failure().is_some())
    }

    /// The text on screen, when the Preview tab shows text that can be selected.
    fn selectable_text(&self, cx: &Context<Self>) -> Option<TextPreview> {
        let quick_look = self.quick_look.read(cx);
        match quick_look.state() {
            LoadState::Ready(Preview::Text(text))
                if quick_look.tab() == Tab::Preview
                    && !text.text().is_empty()
                    && !self.shows_rendered_page(cx) =>
            {
                Some(text.clone())
            }
            _ => None,
        }
    }

    /// Copies the selected text. False when there is no text selection to copy.
    fn copy_text(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selectable_text(cx) else {
            return false;
        };
        self.select.copy(&text, cx)
    }

    fn select_all_text(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selectable_text(cx) {
            self.select.select_all(&text);
            cx.notify();
        }
    }

    /// The right click on text: Copy (while something is selected) and Select all.
    fn open_text_menu(
        &mut self,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selectable_text(cx).is_none() {
            return;
        }
        cx.stop_propagation();
        let copy = MenuItem::action("Copy", actions::CopyText);
        let copy = if self.select.has_selection() {
            copy
        } else {
            copy.disabled("Select some text first")
        };
        let items = vec![copy, MenuItem::action("Select all", actions::SelectAllText)];
        let focus = self.focus.clone();
        self.menu
            .show(items, at, Some(focus), window, cx, |this, _, _, cx| {
                this.menu.clear();
                cx.notify();
            });
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.quick_look
            .update(cx, |quick_look, cx| quick_look.set_tab(tab, cx));
    }

    /// The fork switch: reloads with the stream, and a resource fork opens on Bytes.
    fn show_fork(&mut self, stream: Stream, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_look.update(cx, |quick_look, cx| {
            quick_look.set_stream(stream, window, cx);
            let tab = tab_after_fork_switch(stream, quick_look.tab());
            quick_look.set_tab(tab, cx);
        });
    }

    /// Closes the window, as Ctrl+W and the frame's close button do. The workspace sees it go,
    /// closes `QuickLook` and gives the keyboard back to the list: one route for every way out.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        aux_window::close_window(window, cx);
    }

    /// Escape: leaves full screen when it is on, else closes the window.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_fullscreen() {
            crate::platform::fullscreen::toggle(window, cx);
        } else {
            self.close(window, cx);
        }
    }

    /// Space: plays or pauses while full screen (nothing when no video or audio is on screen),
    /// and closes the window otherwise (W10).
    fn space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_fullscreen() {
            self.with_player(cx, MediaView::toggle);
        } else {
            self.close(window, cx);
        }
    }

    /// The pointer is at height `y` in the full screen window: the top zone shows the bar and
    /// keeps it; anywhere else starts the hide timer, once.
    fn pointer_at(&mut self, y: Pixels, cx: &mut Context<Self>) {
        // The bar holds the PDF's Find box: it stays while that is open.
        let held = self.pdf_find_open(cx);
        let bar = &mut self.bar;
        if y < metrics::QUICK_LOOK_BAR_HEIGHT {
            bar.generation += 1;
            bar.leaving = false;
            if !bar.shown {
                bar.cycle += 1;
                bar.shown = true;
                bar.exiting = false;
                cx.notify();
            }
        } else if bar.shown && !bar.leaving && !held {
            bar.leaving = true;
            bar.generation += 1;
            let generation = bar.generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(motion::QUICK_LOOK_BAR_HIDE)
                    .await;
                this.update(cx, |this, cx| this.hide_bar(generation, cx))
                    .ok();
            })
            .detach();
        }
    }

    /// The hide timer ran out with the pointer still away: the bar slides up (or just goes
    /// when motion is reduced).
    fn hide_bar(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self.bar.generation != generation || !self.bar.leaving {
            return;
        }
        if self.pdf_find_open(cx) {
            self.bar.leaving = false;
            return;
        }
        self.bar.shown = false;
        self.bar.cycle += 1;
        self.bar.leaving = false;
        self.bar.generation += 1;
        self.bar.exiting = !self.reduced_motion;
        if self.bar.exiting {
            let generation = self.bar.generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(motion::QUICK_LOOK_BAR_SLIDE)
                    .await;
                this.update(cx, |this, cx| {
                    if this.bar.generation == generation && !this.bar.shown {
                        this.bar.exiting = false;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Whether the PDF on screen has its Find row up.
    fn pdf_find_open(&self, cx: &Context<Self>) -> bool {
        self.shows_pdf(cx)
            && self
                .pdf
                .as_ref()
                .is_some_and(|view| view.read(cx).find_open())
    }

    /// The current format's own controls, which in full screen live in the top bar (X6 Z4):
    /// the PDF toolbar, the 3D view modes, Rendered / Source, or the sheet tabs.
    fn format_controls(
        &mut self,
        colors: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.quick_look.read(cx).tab() != Tab::Preview {
            return None;
        }
        if self.shows_pdf(cx) {
            let view = self.pdf.clone()?;
            return view
                .update(cx, |view, cx| view.bar_controls(window, colors, cx))
                .map(IntoElement::into_any_element);
        }
        if self.shows_office(cx) {
            let view = self.office.clone()?;
            return view
                .update(cx, |view, cx| view.bar_controls(colors, cx))
                .map(IntoElement::into_any_element);
        }
        let buttons = if self.shows_model(cx) {
            let viewport = self.model.clone()?;
            self.model_buttons(&viewport, colors, cx)
        } else if self.shows_markdown(cx) {
            self.markdown_buttons(colors, cx)
        } else {
            return None;
        };
        Some(
            div()
                .flex()
                .flex_row()
                .gap(space::S4)
                .children(buttons)
                .into_any_element(),
        )
    }

    /// Reset view, Shaded and Wireframe.
    fn model_buttons(
        &self,
        viewport: &Entity<ModelView>,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let wireframe = viewport.read(cx).wireframe();
        let target = viewport.clone();
        let mut buttons = vec![
            Self::button(
                "quick-look-model-reset",
                &self.remote_focus,
                false,
                colors.hover,
                colors,
                move |_, _, cx| target.update(cx, |view, cx| view.reset(cx)),
                cx,
            )
            .h(metrics::QUICK_LOOK_FORK_HEIGHT)
            .px(space::S8)
            .text_size(text::SMALL.size)
            .child("Reset view"),
        ];
        let modes = [(false, "Shaded"), (true, "Wireframe")];
        for (index, (wire, label)) in modes.into_iter().enumerate() {
            let target = viewport.clone();
            buttons.push(
                Self::button(
                    ("quick-look-model-mode", index),
                    &self.view_focus[index],
                    wireframe == wire,
                    colors.hover,
                    colors,
                    move |_, _, cx| target.update(cx, |view, cx| view.set_wireframe(wire, cx)),
                    cx,
                )
                .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                .px(space::S8)
                .text_size(text::SMALL.size)
                .child(label),
            );
        }
        buttons
    }

    /// Whether the file shown is HTML (its rendered view is the webview).
    fn subject_is_html(&self, cx: &Context<Self>) -> bool {
        self.quick_look
            .read(cx)
            .subject()
            .is_some_and(|subject| html_rules::is_html_name(&subject.name))
    }

    /// Rendered and Source, after "Load remote content" for a rendered HTML page.
    fn markdown_buttons(&self, colors: &Colors, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let is_html = self.subject_is_html(cx);
        let broken = is_html && self.html.read(cx).failure().is_some();
        let mut buttons = Vec::new();
        if is_html && self.rendered && !broken {
            let loaded = self.html.read(cx).remote();
            let label = if loaded {
                "Remote content loaded"
            } else {
                "Load remote content"
            };
            buttons.push(
                Self::button(
                    "quick-look-remote",
                    &self.remote_focus,
                    loaded,
                    colors.hover,
                    colors,
                    |this, _, cx| {
                        this.html.update(cx, |pane, _| pane.load_remote());
                        cx.notify();
                    },
                    cx,
                )
                .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                .px(space::S8)
                .text_size(text::SMALL.size)
                .child(label),
            );
        }
        let views = [(true, "Rendered"), (false, "Source")];
        for (index, (rendered, label)) in views.into_iter().enumerate() {
            buttons.push(
                Self::button(
                    ("quick-look-view", index),
                    &self.view_focus[index],
                    self.rendered == rendered,
                    colors.hover,
                    colors,
                    move |this, _, cx| {
                        this.rendered = rendered;
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(|| format!("quick-look-view-{index}"))
                .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                .px(space::S8)
                .text_size(text::SMALL.size)
                .child(label),
            );
        }
        buttons
    }

    /// The Details button of the full screen bar (and the `I` key).
    fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.bar.details = !self.bar.details;
        self.bar.details_cycle += 1;
        cx.notify();
    }

    /// One button of the full screen top bar: light on the scrim whatever the theme. `glyph`
    /// is an icon, or `None` for the text `label`.
    fn bar_button(
        id: &'static str,
        face: (Option<&'static str>, &'static str),
        on: bool,
        colors: &Colors,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = colors.on_mark.alpha(0.16);
        let fill = if on {
            colors.on_mark.alpha(0.24)
        } else {
            transparent_black()
        };
        let button = div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(metrics::QUICK_LOOK_KIND_TILE)
            .min_w(metrics::QUICK_LOOK_KIND_TILE)
            .px(space::S8)
            .rounded(radius::row())
            .bg(fill)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| act(this, window, cx)));
        match face {
            (Some(glyph), _) => button.child(
                svg()
                    .path(glyph)
                    .flex_none()
                    .size(metrics::QUICK_LOOK_KIND_ICON)
                    .text_color(colors.on_mark),
            ),
            (None, label) => button.text_size(text::SMALL.size).child(label),
        }
    }

    /// The full screen top bar: file icon, name, kind and size in bytes at the left; Details,
    /// always on top, leave full screen and close at the right, over a dark gradient that fades
    /// into the content.
    fn full_bar(
        &mut self,
        name: SharedString,
        colors: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let glass = on_scrim(*colors);
        let controls = self.format_controls(&glass, window, cx);
        let kind = self
            .quick_look
            .read(cx)
            .subject()
            .map(|subject| kind_text(&subject.name, NodeKind::File, subject.finder_codes))
            .unwrap_or_default();
        let bytes = match self.quick_look.read(cx).details() {
            LoadState::Ready(details) => details.metadata.size,
            _ => None,
        };
        let line = match bytes {
            Some(bytes) => format!("{kind} \u{b7} {} bytes", format::grouped(bytes)),
            None => kind.to_string(),
        };
        let glyph = Glyph::from_class(classify_entry(&name, false, None));
        let pinned = Settings::get(cx).bool_of("ql_keep_on_top");
        let tile = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(metrics::QUICK_LOOK_KIND_TILE)
            .rounded(radius::row())
            .bg(colors.on_mark.alpha(0.16))
            .child(
                svg()
                    .path(glyph.path())
                    .flex_none()
                    .size(metrics::QUICK_LOOK_KIND_ICON)
                    .text_color(colors.on_mark),
            );
        // `occlude`: a click on the bar or its empty parts never reaches the video (item 6).
        let bar = div()
            .id("ql-full-bar")
            .occlude()
            .absolute()
            .left_0()
            .right_0()
            .h(metrics::QUICK_LOOK_BAR_HEIGHT)
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .px(space::S16)
            .text_color(colors.on_mark)
            .bg(linear_gradient(
                180.,
                linear_color_stop(
                    colors.scrim(metrics::QUICK_LOOK_BAR_SCRIM),
                    metrics::QUICK_LOOK_BAR_SOLID,
                ),
                linear_color_stop(colors.scrim(0.), 1.),
            ))
            .child(tile)
            // The title takes the room left over, so it gives way before the controls do.
            .child(
                div()
                    .flex_1()
                    .min_w(metrics::QUICK_LOOK_FULL_TITLE_MIN)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::HEADING.size)
                            .font_weight(FontWeight::BOLD)
                            .child(file_name("ql-full-name", name)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SMALL.size)
                            .text_color(colors.on_mark.alpha(0.72))
                            .child(line),
                    ),
            )
            .children(controls.map(|controls| {
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .mr(space::S8)
                    .text_color(glass.ink)
                    .child(controls)
            }))
            .child(Self::bar_button(
                "ql-bar-details",
                (None, "Details"),
                self.bar.details,
                colors,
                |this, _, cx| this.toggle_details(cx),
                cx,
            ))
            .child(Self::bar_button(
                "ql-bar-pin",
                (Some(if pinned { icon::PIN_FILLED } else { icon::PIN }), ""),
                pinned,
                colors,
                move |_, _, cx| {
                    Settings::set(cx, "ql_keep_on_top", SettingValue::Bool(!pinned));
                },
                cx,
            ))
            .child(Self::bar_button(
                "ql-bar-leave",
                (Some(icon::CONTRACT), ""),
                false,
                colors,
                |_, window, cx| crate::platform::fullscreen::toggle(window, cx),
                cx,
            ))
            .child(Self::bar_button(
                "ql-bar-close",
                (Some(icon::CLOSE), ""),
                false,
                colors,
                |this, window, cx| this.close(window, cx),
                cx,
            ));
        if self.reduced_motion {
            return bar.top_0().into_any_element();
        }
        // Slides down on showing and up on going; the key changes with each so each plays once.
        let height = f32::from(metrics::QUICK_LOOK_BAR_HEIGHT);
        let entering = self.bar.shown;
        bar.with_animation(
            (
                "ql-bar",
                usize::from(entering) + 2 * self.bar.cycle as usize,
            ),
            Animation::new(motion::QUICK_LOOK_BAR_SLIDE).with_easing(ease_out_quint()),
            move |bar, delta| {
                let hidden = if entering { 1. - delta } else { delta };
                bar.top(px(-height * hidden))
            },
        )
        .into_any_element()
    }

    /// An arrow key pressed in the window moves the selection of the main window's list.
    fn move_selection(&mut self, motion: Motion, cx: &mut Context<Self>) {
        self.quick_look
            .update(cx, |quick_look, cx| quick_look.move_selection(motion, cx));
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab: the next and previous tab.
    fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.quick_look.update(cx, |quick_look, cx| {
            let tab = quick_look.tab().cycle(forward);
            quick_look.set_tab(tab, cx);
        });
    }

    /// A header button: a tab, a fork choice or the close button. `active` fills it with `ink`,
    /// the way an active filter is filled; focus lightens the edge so it shows on the fill.
    /// Clicking it never takes keyboard focus (`prevent_default` stops the automatic focus on
    /// mouse-down), so Space and Escape keep reaching whatever had focus.
    fn button<F>(
        id: impl Into<ElementId>,
        focus: &FocusHandle,
        active: bool,
        hover_fill: Hsla,
        colors: &Colors,
        on_press: F,
        cx: &mut Context<Self>,
    ) -> Stateful<Div>
    where
        F: Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
    {
        let (fill, text, edge, edge_focused) = if active {
            (colors.ink, colors.sheet, colors.ink, colors.ink3)
        } else {
            (
                transparent_black(),
                colors.ink2,
                transparent_black(),
                colors.ink,
            )
        };
        let on_click = on_press.clone();
        let pressed_fill = colors.field;
        div()
            .id(id)
            .key_context(QUICK_LOOK_BUTTON)
            .track_focus(focus)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_action(cx.listener(move |this, _: &controls::Press, window, cx| {
                on_press(this, window, cx);
            }))
            // A keyboard "click" (Enter or Space on key-up) is ignored: Enter arrives as `Press`
            // and Space is the panel's.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    on_click(this, window, cx);
                }
            }))
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .justify_center()
            .h(metrics::QUICK_LOOK_SEGMENT_HEIGHT)
            .px(metrics::QUICK_LOOK_SEGMENT_PADDING)
            .rounded(radius::row())
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_color(text)
            .text_size(text::BODY.size)
            .whitespace_nowrap()
            .cursor_pointer()
            .when(!active, move |button| {
                button
                    .hover(move |style| style.bg(hover_fill))
                    .active(move |style| style.bg(pressed_fill))
            })
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(edge_focused))
            })
    }

    /// The kind tile, name and meta line (with the fork switch), the tabs centred, and the
    /// toolbar at the right. `title` is the name and the meta line.
    fn render_header(
        &self,
        title: (SharedString, SharedString),
        tab: Tab,
        stream: Stream,
        fork_switch: bool,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let (name, meta) = title;
        let tabs = [
            (Tab::Preview, "Preview"),
            (Tab::Bytes, "Bytes"),
            (Tab::Details, "Details"),
        ];
        let tab_buttons = tabs
            .into_iter()
            .enumerate()
            .map(|(index, (target, label))| {
                Self::button(
                    ("quick-look-tab", index),
                    &self.tab_focus[index],
                    tab == target,
                    colors.hover,
                    colors,
                    move |this, _, cx| this.show_tab(target, cx),
                    cx,
                )
                .debug_selector(|| format!("quick-look-tab-{index}"))
                .child(label)
            })
            .collect::<Vec<_>>();
        let forks = [(Stream::Data, "Data"), (Stream::Resource, "Resource")];
        let fork_buttons = forks
            .into_iter()
            .enumerate()
            .map(|(index, (target, label))| {
                Self::button(
                    ("quick-look-fork", index),
                    &self.fork_focus[index],
                    stream == target,
                    colors.hover,
                    colors,
                    move |this, window, cx| this.show_fork(target, window, cx),
                    cx,
                )
                .debug_selector(|| format!("quick-look-fork-{index}"))
                .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                .px(space::S8)
                .text_size(text::SMALL.size)
                .child(label)
            })
            .collect::<Vec<_>>();
        let glyph = Glyph::from_class(classify_entry(&name, false, None));
        let tile = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(metrics::QUICK_LOOK_KIND_TILE)
            .rounded(radius::row())
            .bg(colors.wash(glyph))
            .child(
                svg()
                    .path(glyph.path())
                    .flex_none()
                    .size(metrics::QUICK_LOOK_KIND_ICON)
                    .text_color(colors.tint(glyph)),
            );
        let heading = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(text::HEADING.size)
                    .font_weight(FontWeight::BOLD)
                    .child(file_name("ql-name", name)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    // The text needs a box with a width of its own to be cut with an ellipsis.
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .when(!fork_switch, |wrap| wrap.flex_1())
                            .child(div().w_full().truncate().child(meta)),
                    )
                    .when(fork_switch, |line| {
                        line.child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_row()
                                .gap(space::S4)
                                .children(fork_buttons),
                        )
                    }),
            );
        // The two outer groups share the width equally, which centres the tabs; where half would
        // leave no room for the name, the left one keeps its minimum and the right one gives way.
        div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S16)
            .h(metrics::QUICK_LOOK_HEADER_HEIGHT)
            .px(space::S16)
            .child(
                div()
                    .flex_1()
                    .min_w(metrics::QUICK_LOOK_HEADING_MIN)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .child(tile)
                    .child(heading),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .p(metrics::QUICK_LOOK_SEGMENT_INSET)
                    .rounded(radius::row())
                    .bg(colors.field)
                    .children(tab_buttons),
            )
            // Pin, full screen and close are the window's own cluster in the title bar.
            .child(div().flex_1().min_w_0())
    }

    /// One line of the text preview, for the visible range.
    fn render_lines(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let (colors, syntax) = {
            let theme = Theme::get(cx);
            (theme.colors, theme.syntax)
        };
        let LoadState::Ready(Preview::Text(text)) = self.quick_look.read(cx).state() else {
            return Vec::new();
        };
        range
            .filter_map(|index| {
                let line = self.select.row(text, index, &syntax, &colors)?;
                Some(
                    div()
                        .h(metrics::QUICK_LOOK_LINE_HEIGHT)
                        .px(space::S16)
                        .whitespace_nowrap()
                        .text_size(text::BODY.size)
                        .text_color(colors.ink)
                        .child(line),
                )
            })
            .collect()
    }

    /// The Preview tab.
    fn preview_tab(&mut self, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let quick_look = self.quick_look.read(cx);
        let state = quick_look.state().clone();
        let generation = quick_look.generation();
        let loading = quick_look.show_loading();
        let stream = quick_look.stream();
        // Another file or state: the PDF viewer's pictures go.
        if !matches!(state, LoadState::Ready(Preview::Pdf(_)))
            && let Some(old) = self.pdf.take()
        {
            old.update(cx, |view, cx| view.release(cx));
        }
        match state {
            LoadState::Idle => {
                message("Select a file to preview it.", None, colors).into_any_element()
            }
            LoadState::Loading if loading => crate::components::busy::loading(
                "Reading this file\u{2026}",
                self.reduced_motion,
                colors,
            )
            .into_any_element(),
            LoadState::Loading => div().size_full().into_any_element(),
            LoadState::Failed(text) => message(
                &text,
                Some("Open the Bytes tab to see what is stored, or select another file."),
                colors,
            )
            .into_any_element(),
            LoadState::Ready(Preview::None) => if stream == Stream::Resource {
                message(
                    "A resource fork has no preview yet. Open the Bytes tab to see its contents.",
                    None,
                    colors,
                )
            } else {
                message(
                    "No preview for this kind of file. Open the Bytes tab to see its contents.",
                    None,
                    colors,
                )
            }
            .into_any_element(),
            LoadState::Ready(Preview::Text(text)) if text.text().is_empty() => {
                message("This file is empty.", None, colors).into_any_element()
            }
            LoadState::Ready(Preview::Text(text)) if self.shows_markdown(cx) => {
                self.markdown_tab(&text, generation, colors, cx)
            }
            LoadState::Ready(Preview::Text(text)) => self
                .text_tab(&text, generation, colors, cx)
                .into_any_element(),
            LoadState::Ready(Preview::Image(image)) => {
                self.image_tab(&image, colors, cx).into_any_element()
            }
            LoadState::Ready(Preview::Model(model)) => self.model_tab(&model, colors, cx),
            LoadState::Ready(Preview::Media(media)) => self.media_tab(&media, colors, cx),
            LoadState::Ready(Preview::Table(table)) => self.table_tab(&table, cx),
            LoadState::Ready(Preview::Pdf(pdf)) => self.pdf_tab(&pdf, colors, cx),
            LoadState::Ready(Preview::Office(office)) => self.office_tab(&office, cx),
        }
    }

    /// A PDF: the scrolling viewer, or the reason there is none.
    fn pdf_tab(&mut self, pdf: &PdfPreview, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        use crate::preview::pdf::PdfStatus;
        if pdf.status == PdfStatus::NoLibrary {
            return message(
                "Install pdfium to read PDF files here.",
                Some("Put pdfium.dll (libpdfium.so, libpdfium.dylib) next to Disk Atlas."),
                colors,
            )
            .into_any_element();
        }
        let stale = self
            .pdf
            .as_ref()
            .is_some_and(|view| !view.read(cx).is_for(pdf));
        if stale && let Some(old) = self.pdf.take() {
            old.update(cx, |view, cx| view.release(cx));
        }
        let view = match &self.pdf {
            Some(view) => view.clone(),
            None => {
                let focus = self.focus.clone();
                let view = cx.new(|cx| PdfView::new(pdf, focus, cx));
                self.pdf = Some(view.clone());
                view
            }
        };
        div().size_full().child(view).into_any_element()
    }

    /// Whether the Preview tab shows a PDF the viewer has open.
    fn shows_pdf(&self, cx: &Context<Self>) -> bool {
        let quick_look = self.quick_look.read(cx);
        quick_look.tab() == Tab::Preview
            && matches!(quick_look.state(), LoadState::Ready(Preview::Pdf(_)))
    }

    /// Runs `act` on the PDF viewer when one is on screen; false when none is.
    fn with_pdf(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut PdfView, &mut Context<PdfView>),
    ) -> bool {
        match (&self.pdf, self.shows_pdf(cx)) {
            (Some(view), true) => {
                view.update(cx, act);
                true
            }
            _ => false,
        }
    }

    /// A CSV or TSV file: the grid.
    fn table_tab(&mut self, table: &TablePreview, cx: &mut Context<Self>) -> AnyElement {
        if self
            .table
            .as_ref()
            .is_none_or(|view| !view.read(cx).is_for(table))
        {
            self.table = Some(cx.new(|_| TableView::new(table.clone())));
        }
        match &self.table {
            Some(view) => div().size_full().child(view.clone()).into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// A Word, Excel, PowerPoint or OpenDocument file.
    fn office_tab(&mut self, office: &OfficePreview, cx: &mut Context<Self>) -> AnyElement {
        if self
            .office
            .as_ref()
            .is_none_or(|view| !view.read(cx).is_for(office))
        {
            let office = office.clone();
            self.office = Some(cx.new(|cx| OfficeView::new(office, cx)));
        }
        match &self.office {
            Some(view) => div().size_full().child(view.clone()).into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// Video or audio: the player, or the notice when ffmpeg is missing.
    fn media_tab(
        &mut self,
        media: &MediaPreview,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !media.sidecar {
            let what = match media.kind {
                MediaKind::Video => "videos",
                MediaKind::Audio => "audio",
            };
            let notice = message(
                &format!("Install ffmpeg to play {what}."),
                Some("Put ffmpeg and ffprobe next to Disk Atlas, or on your PATH."),
                colors,
            );
            return match media.poster.as_ref() {
                // The shell's thumbnail over the notice.
                Some(poster) => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(Self::still_image(poster)))
                    .child(
                        div()
                            .flex_none()
                            .h(metrics::MEDIA_NOTICE_HEIGHT)
                            .child(notice),
                    )
                    .into_any_element(),
                None => notice.into_any_element(),
            };
        }
        let stale = self
            .media
            .as_ref()
            .is_some_and(|view| !view.read(cx).is_for(media));
        if stale && let Some(old) = self.media.take() {
            old.update(cx, |view, cx| view.release(cx));
        }
        let view = match &self.media {
            Some(view) => view.clone(),
            None => {
                let media = media.clone();
                let view = cx.new(|cx| MediaView::new(media, cx));
                self.media = Some(view.clone());
                view
            }
        };
        div().size_full().child(view).into_any_element()
    }

    /// A 3D model: Shaded / Wireframe / Reset over the GPU viewport, the facts under it.
    fn model_tab(
        &mut self,
        model: &ModelPreview,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let stale = self
            .model
            .as_ref()
            .is_some_and(|view| !view.read(cx).is_for(model));
        if stale && let Some(old) = self.model.take() {
            old.update(cx, |view, cx| view.release(cx));
        }
        let fullscreen = self.fullscreen;
        let wire_default = Settings::get(cx).choice_of("ql_model_view") == "wireframe";
        let viewport = match &self.model {
            Some(view) => view.clone(),
            None => {
                let view = model_view::make(model.clone(), wire_default, cx);
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                self.model = Some(view.clone());
                view
            }
        };
        let bar = (!fullscreen).then(|| {
            div()
                .flex_none()
                .flex()
                .flex_row()
                .justify_end()
                .px(space::S16)
                .py(space::S4)
                .border_b_1()
                .border_color(colors.line)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(space::S4)
                        .children(self.model_buttons(&viewport, colors, cx)),
                )
        });
        let f = &model.facts;
        let [w, h, d] = f.size();
        let unit = if model.format.millimetres() {
            " mm"
        } else {
            ""
        };
        let mut facts = format!(
            "{} triangles \u{b7} {} vertices \u{b7} {w:.2} \u{d7} {h:.2} \u{d7} {d:.2}{unit}",
            format::grouped(f.triangles as u64),
            format::grouped(f.vertices as u64),
        );
        match f.watertight {
            Some(true) => facts.push_str(" \u{b7} Watertight"),
            Some(false) => facts.push_str(" \u{b7} Not watertight"),
            None => {}
        }
        if model.format.millimetres() {
            facts.push_str(" \u{b7} Millimetres assumed");
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(bar)
            .child(div().flex_1().min_h_0().child(viewport))
            .child(
                div()
                    .flex_none()
                    .px(space::S16)
                    .py(space::S8)
                    .border_t_1()
                    .border_color(colors.line)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(facts),
            )
            .into_any_element()
    }

    /// A Markdown file: the Rendered / Source control over either the rendered document or the
    /// plain text list.
    fn markdown_tab(
        &mut self,
        text: &TextPreview,
        generation: u64,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_html = self.subject_is_html(cx);
        let broken = is_html.then(|| self.html.read(cx).failure()).flatten();
        let bar = (!self.fullscreen).then(|| {
            div()
                .flex_none()
                .flex()
                .flex_row()
                .justify_end()
                .px(space::S16)
                .py(space::S4)
                .border_b_1()
                .border_color(colors.line)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(space::S4)
                        .children(self.markdown_buttons(colors, cx)),
                )
        });
        let body = if is_html && self.rendered && broken.is_none() {
            self.html
                .update(cx, |pane, _| pane.set_page(generation, text.text()));
            div()
                .flex_1()
                .min_h_0()
                .child(html_view(&self.html))
                .into_any_element()
        } else if is_html && self.rendered {
            // No webview here: say so, and show the text.
            let notice = format!(
                "The page view is not available ({}). Showing the source.",
                broken.unwrap_or_default()
            );
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_none()
                        .px(space::S16)
                        .py(space::S8)
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .child(notice),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.text_tab(text, generation, colors, cx)),
                )
                .into_any_element()
        } else if self.rendered {
            let doc = match &self.markdown {
                Some((held, doc)) if *held == generation => Arc::clone(doc),
                _ => {
                    let doc = Arc::new(markdown::parse(text.text()));
                    self.markdown = Some((generation, Arc::clone(&doc)));
                    doc
                }
            };
            div()
                .flex_1()
                .min_h_0()
                .child(markdown_view::render("quick-look-markdown", &doc, colors))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .child(self.text_tab(text, generation, colors, cx))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(bar)
            .child(body)
            .into_any_element()
    }

    /// Text: the notice when cut, a virtualized list of lines that scrolls sideways, and the
    /// encoding under it.
    fn text_tab(
        &mut self,
        text: &TextPreview,
        generation: u64,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let widest = match self.widest {
            Some((held, row)) if held == generation => row,
            _ => {
                let row = widest_row(text);
                self.widest = Some((generation, row));
                row
            }
        };
        // A new file starts at the top left.
        if self.scrolled_for != generation {
            self.scrolled_for = generation;
            self.text_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(Pixels::ZERO, Pixels::ZERO));
        }
        let list = uniform_list(
            "quick-look-text",
            text.row_count(),
            cx.processor(Self::render_lines),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(widest))
        .track_scroll(self.text_scroll.clone())
        .size_full();
        self.select.follow(generation);
        self.select
            .scrolls(self.text_scroll.0.borrow().base_handle.clone());
        let surface = self.select.surface(
            "quick-look-text-select",
            cx.entity(),
            text,
            |view: &mut Self| &mut view.select,
            list,
        );
        let surface = surface.on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_text_menu(event.position, window, cx);
            }),
        );
        let note = |text: String| {
            div()
                .flex_none()
                .px(space::S16)
                .py(space::S4)
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(SharedString::from(text))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(text.truncated, |view| view.child(note(truncated_note())))
            .child(div().flex_1().min_h_0().py(space::S4).child(surface))
            .child(
                note(text.encoding.to_owned())
                    .border_t_1()
                    .border_color(colors.line),
            )
    }

    /// A picture inside the well's inner margin, fitted and never drawn past 2x its size, with
    /// zoom and pan (X3 P1): the wheel zooms around the pointer, a drag pans, a double click
    /// toggles fit and 100 %, `0` fits, `+` and `-` step. Its size is in the header.
    fn image_tab(&mut self, image: &ImagePreview, colors: &Colors, cx: &mut Context<Self>) -> Div {
        self.zoom.follow(Arc::as_ptr(&image.image) as usize);
        let picture = (image.width, image.height);
        let limit = metrics::QUICK_LOOK_IMAGE_MAX_SCALE;
        let element = if self.zoom.is_fitted() {
            // An id lets GPUI step an animated picture's frames.
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(ImageSource::Render(Arc::clone(&image.image)))
                        .id("quick-look-image")
                        .object_fit(ObjectFit::Contain)
                        .size_full()
                        .max_w(px(image.width as f32 * limit))
                        .max_h(px(image.height as f32 * limit)),
                )
        } else {
            let (w, h) = self.zoom.display_size(picture);
            let (pan_x, pan_y) = self.zoom.pan();
            let (sw, sh) = self.zoom.stage();
            div().size_full().child(
                img(ImageSource::Render(Arc::clone(&image.image)))
                    .id("quick-look-image")
                    .absolute()
                    .left(px((sw - w) / 2.0 + pan_x))
                    .top(px((sh - h) / 2.0 + pan_y))
                    .w(px(w))
                    .h(px(h)),
            )
        };
        let chip_opacity = self.zoom.chip_opacity(self.reduced_motion);
        if chip_opacity > 0.0 {
            // The chip fades by repainting, so keep the frames coming while it is up.
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
        let stage_bounds = self.zoom.bounds.clone();
        let dragging = self.zoom.dragging();
        let zoomed = !self.zoom.is_fitted();
        let chip = (chip_opacity > 0.0).then(|| {
            div()
                .absolute()
                .bottom(space::S12)
                .right(space::S12)
                .px(space::S8)
                .py(space::S4)
                .rounded(radius::mark())
                .bg(colors.well)
                .text_color(colors.ink2)
                .text_size(text::SMALL.size)
                .opacity(chip_opacity)
                .child(self.zoom.chip_text(picture))
        });
        div().size_full().p(metrics::QUICK_LOOK_IMAGE_INSET).child(
            div()
                .id("quick-look-stage")
                .relative()
                .size_full()
                .overflow_hidden()
                .when(zoomed, |stage| stage.cursor_grab())
                .when(dragging, |stage| stage.cursor_grabbing())
                .child(element)
                .children(chip)
                .child(
                    gpui::canvas(
                        move |bounds, _, _| stage_bounds.set(bounds),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .on_scroll_wheel(cx.listener(|this, event: &gpui::ScrollWheelEvent, _, cx| {
                    let dy = f32::from(event.delta.pixel_delta(px(20.0)).y);
                    let at = this.zoom_focus(event.position);
                    let picture = this.image_size(cx);
                    this.zoom.zoom_at(1.0015_f32.powf(dy), at, picture);
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                        let picture = this.image_size(cx);
                        if event.click_count >= 2 {
                            let at = this.zoom_focus(event.position);
                            this.zoom.toggle_actual(at, picture);
                        } else {
                            this.zoom.begin_drag((
                                f32::from(event.position.x),
                                f32::from(event.position.y),
                            ));
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                    let picture = this.image_size(cx);
                    let pointer = (f32::from(event.position.x), f32::from(event.position.y));
                    if this.zoom.drag_to(pointer, picture) {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.zoom.end_drag()),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.zoom.end_drag()),
                ),
        )
    }

    /// A picture fitted in the well, with no zoom (the shell thumbnail over a notice).
    fn still_image(image: &ImagePreview) -> Div {
        let limit = metrics::QUICK_LOOK_IMAGE_MAX_SCALE;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(metrics::QUICK_LOOK_IMAGE_INSET)
            .child(
                img(ImageSource::Render(Arc::clone(&image.image)))
                    .id("quick-look-still")
                    .object_fit(ObjectFit::Contain)
                    .size_full()
                    .max_w(px(image.width as f32 * limit))
                    .max_h(px(image.height as f32 * limit)),
            )
    }

    /// The size of the picture on screen, 0 by 0 when none is.
    fn image_size(&self, cx: &Context<Self>) -> (u32, u32) {
        match self.quick_look.read(cx).state() {
            LoadState::Ready(Preview::Image(image)) => (image.width, image.height),
            _ => (0, 0),
        }
    }

    /// `position` as pixels from the picture stage's centre.
    fn zoom_focus(&self, position: gpui::Point<Pixels>) -> (f32, f32) {
        let b = self.zoom.bounds.get();
        (
            f32::from(position.x - b.origin.x) - f32::from(b.size.width) / 2.0,
            f32::from(position.y - b.origin.y) - f32::from(b.size.height) / 2.0,
        )
    }

    /// Where a zoom key aims: the pointer when it is over the picture stage, else the centre.
    fn key_zoom_focus(&self, pointer: gpui::Point<Pixels>) -> (f32, f32) {
        if self.zoom.bounds.get().contains(&pointer) {
            self.zoom_focus(pointer)
        } else {
            (0.0, 0.0)
        }
    }

    /// Runs `act` on the zoom when a picture is on screen; false when none is.
    fn with_image_zoom(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut ZoomPan, (u32, u32)),
    ) -> bool {
        let quick_look = self.quick_look.read(cx);
        if quick_look.tab() != Tab::Preview {
            return false;
        }
        let LoadState::Ready(Preview::Image(image)) = quick_look.state() else {
            return false;
        };
        let picture = (image.width, image.height);
        act(&mut self.zoom, picture);
        cx.notify();
        true
    }

    /// The Details tab: a virtualized list of the rows `components::details` builds.
    fn details_tab(&mut self, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let quick_look = self.quick_look.read(cx);
        let state = quick_look.details().clone();
        let generation = quick_look.generation();
        let loading = quick_look.show_details_loading();
        let name = quick_look
            .subject()
            .map(|subject| subject.name.clone())
            .unwrap_or_default();
        match state {
            LoadState::Idle => {
                message("Select a file to see its details.", None, colors).into_any_element()
            }
            LoadState::Loading if loading => crate::components::busy::loading(
                "Reading details\u{2026}",
                self.reduced_motion,
                colors,
            )
            .into_any_element(),
            LoadState::Loading => div().size_full().into_any_element(),
            LoadState::Failed(text) => {
                message("The details could not be read.", Some(&text), colors).into_any_element()
            }
            LoadState::Ready(details) => {
                let rows = match &self.detail_rows {
                    Some((held, rows)) if *held == generation => rows.clone(),
                    _ => {
                        let rows: Arc<[DetailRow]> = tab_rows(&name, &details).into();
                        self.details_list.reset(rows.len());
                        self.detail_rows = Some((generation, rows.clone()));
                        rows
                    }
                };
                let label_width = if self.bar.narrow_rows {
                    metrics::QUICK_LOOK_GLASS_LABEL_WIDTH
                } else {
                    metrics::QUICK_LOOK_LABEL_WIDTH
                };
                let colors = *colors;
                list(self.details_list.clone(), move |index, _, _| {
                    rows.get(index)
                        .map(|row| detail_row(row, label_width, &colors).into_any_element())
                        .unwrap_or_else(|| div().into_any_element())
                })
                .size_full()
                .py(space::S4)
                .into_any_element()
            }
        }
    }
}

/// One row of the Details tab (X7 item 2). The row takes the list's width; a value takes the
/// rest of it after its label and wraps, breaking a name or path anywhere a word does not
/// fit. Labels keep one line and their width.
fn detail_row(row: &DetailRow, label_width: Pixels, colors: &Colors) -> Div {
    let frame = || {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(space::S16)
            .min_h(metrics::QUICK_LOOK_ROW_HEIGHT)
            .px(space::S16)
            .py((metrics::QUICK_LOOK_ROW_HEIGHT - metrics::QUICK_LOOK_LINE_HEIGHT) / 2.)
            .text_size(text::BODY.size)
            .line_height(metrics::QUICK_LOOK_LINE_HEIGHT)
    };
    let value = |text: SharedString| div().flex_1().min_w_0().child(text);
    match row {
        DetailRow::Heading(text) => frame()
            .pt(space::S8)
            .font_weight(FontWeight::BOLD)
            .child(value(text.clone())),
        DetailRow::Fact(name, text) => frame()
            .child(
                div()
                    .flex_none()
                    .w(label_width)
                    .truncate()
                    .text_color(colors.ink3)
                    .child(*name),
            )
            .child(value(text.clone())),
        DetailRow::Columns(left, right) => frame()
            .text_size(text::SMALL.size)
            .text_color(colors.ink3)
            .child(div().flex_1().min_w_0().truncate().child(*left))
            .child(div().flex_none().w(label_width).truncate().child(*right)),
        DetailRow::Pair(left, right) => frame()
            .child(value(left.clone()))
            .child(div().flex_none().w(label_width).child(right.clone())),
        DetailRow::Note(text) => frame().text_color(colors.ink3).child(value(text.clone())),
    }
}

impl QuickLookPanel {
    /// The header's meta line for the file shown.
    fn meta_text(&self, cx: &Context<Self>) -> SharedString {
        let quick_look = self.quick_look.read(cx);
        let Some(subject) = quick_look.subject() else {
            return SharedString::default();
        };
        let kind = kind_text(&subject.name, NodeKind::File, subject.finder_codes);
        let pixels = match quick_look.state() {
            LoadState::Ready(Preview::Image(image)) => {
                Some(pixels_text(image.width, image.height, image.frames))
            }
            _ => None,
        };
        let size = match quick_look.details() {
            LoadState::Ready(details) => details.metadata.size,
            _ => None,
        };
        meta_line(kind, pixels, size).into()
    }
}

impl Focusable for QuickLookPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for QuickLookPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = crate::watchdog::scope("quick_look.render");
        let want_on_top = Settings::get(cx).bool_of("ql_keep_on_top");
        if want_on_top != self.on_top {
            self.on_top = want_on_top;
            keep_on_top::set(window, want_on_top);
        }
        if !self.shows_office(cx)
            && let Some(view) = &self.office
        {
            view.update(cx, |view, cx| view.hide(cx));
        }
        let quick_look = self.quick_look.read(cx);
        if !quick_look.is_open() {
            // The window is closing.
            return Empty.into_any_element();
        }
        let tab = quick_look.tab();
        let fullscreen = window.is_fullscreen();
        self.fullscreen = fullscreen;
        if !self.shows_html(cx) {
            self.html.update(cx, |pane, _| pane.hide());
        }
        // Leaving the file or the tab stops the player and its ffmpeg children.
        if !self.shows_media(cx)
            && let Some(old) = self.media.take()
        {
            old.update(cx, |view, cx| view.release(cx));
        }
        let quick_look = self.quick_look.read(cx);
        let stream = quick_look.stream();
        let fork_switch = quick_look.has_resource_fork();
        let name = quick_look.subject().map_or_else(
            || SharedString::from("Quick Look"),
            |subject| subject.name.clone(),
        );
        let meta = self.meta_text(cx);
        let colors = Theme::get(cx).colors;

        let body = match tab {
            Tab::Preview => self.preview_tab(&colors, cx),
            Tab::Bytes => self.bytes.clone().into_any_element(),
            Tab::Details => self.details_tab(&colors, cx),
        };
        // A preview or tab arriving fades in (X1 §9); the key changes with the file and the tab.
        let body = if self.reduced_motion || tab == Tab::Bytes {
            body
        } else {
            let key = self.quick_look.read(cx).generation() * 4 + tab as u64;
            div()
                .size_full()
                .child(body)
                .with_animation(
                    ("quick-look-body", key as usize),
                    motion::QUICK.animation(),
                    |body, delta| body.opacity(delta),
                )
                .into_any_element()
        };
        let panel = div()
            .key_context(QUICK_LOOK)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &actions::CopyText, _, cx| {
                this.copy_text(cx);
            }))
            .on_action(cx.listener(|this, _: &actions::SelectAllText, _, cx| {
                this.select_all_text(cx);
            }))
            .on_action(cx.listener(|this, _: &actions::Close, window, cx| {
                this.close(window, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::Escape, window, cx| {
                this.escape(window, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::Space, window, cx| {
                this.space(window, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::FullDetails, window, cx| {
                if window.is_fullscreen() {
                    this.toggle_details(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &actions::PreviousFile, _, cx| {
                this.move_selection(Motion::Up, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::NextFile, _, cx| {
                this.move_selection(Motion::Down, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::FirstFile, _, cx| {
                this.move_selection(Motion::First, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::LastFile, _, cx| {
                this.move_selection(Motion::Last, cx);
            }))
            .on_action(cx.listener(|_, _: &actions::ToggleFullscreen, window, cx| {
                crate::platform::fullscreen::toggle(window, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::NextTab, _, cx| this.cycle_tab(true, cx)))
            .on_action(cx.listener(|this, _: &actions::PreviousTab, _, cx| {
                this.cycle_tab(false, cx);
            }))
            // Ctrl+G shows the Bytes tab and opens its "Go to byte" field.
            .on_action(cx.listener(|this, _: &actions::GoToByte, window, cx| {
                this.show_tab(Tab::Bytes, cx);
                this.bytes
                    .update(cx, |bytes, cx| bytes.open_go_to(window, cx));
            }))
            .on_action(
                cx.listener(|this, _: &keymap::workspace::FocusNext, window, cx| {
                    this.cycle_focus(true, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &keymap::workspace::FocusPrev, window, cx| {
                    this.cycle_focus(false, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &actions::ScrollPageUp, _, cx| {
                if !this.with_pdf(cx, |view, cx| view.scroll_page(-1, cx)) {
                    this.scroll_text(0, -1, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &actions::ScrollPageDown, _, cx| {
                if !this.with_pdf(cx, |view, cx| view.scroll_page(1, cx)) {
                    this.scroll_text(0, 1, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &actions::PdfFind, window, cx| {
                this.with_pdf(cx, |view, cx| view.open_find(window, cx));
            }))
            .on_action(cx.listener(|this, _: &actions::PdfZoomIn, window, cx| {
                let pointer = window.mouse_position();
                if !this.with_pdf(cx, |view, cx| view.zoom_by_at(1.25, pointer, cx))
                    && !this.with_player(cx, |view, cx| view.zoom_by_at(1.25, pointer, cx))
                {
                    let at = this.key_zoom_focus(pointer);
                    this.with_image_zoom(cx, |z, p| z.zoom_at(1.25, at, p));
                }
            }))
            .on_action(cx.listener(|this, _: &actions::PdfZoomOut, window, cx| {
                let pointer = window.mouse_position();
                if !this.with_pdf(cx, |view, cx| view.zoom_by_at(0.8, pointer, cx))
                    && !this.with_player(cx, |view, cx| view.zoom_by_at(0.8, pointer, cx))
                {
                    let at = this.key_zoom_focus(pointer);
                    this.with_image_zoom(cx, |z, p| z.zoom_at(0.8, at, p));
                }
            }))
            .on_action(cx.listener(|this, _: &actions::PdfFitWidth, _, cx| {
                if !this.with_pdf(cx, |view, cx| view.fit_width(cx))
                    && !this.with_player(cx, MediaView::zoom_fit)
                {
                    this.with_image_zoom(cx, |z, _| z.fit());
                }
            }))
            .on_action(cx.listener(|this, _: &actions::PdfFitPage, _, cx| {
                this.with_pdf(cx, |view, cx| view.fit_page(cx));
            }))
            .on_action(cx.listener(|this, _: &actions::PdfSidebar, _, cx| {
                this.with_pdf(cx, |view, cx| view.toggle_sidebar(cx));
            }))
            .on_action(cx.listener(|this, _: &actions::ScrollLeft, _, cx| {
                if !this.with_player(cx, |view, cx| view.seek_by(-SEEK_STEP, cx)) {
                    this.scroll_text(-1, 0, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &actions::ScrollRight, _, cx| {
                if !this.with_player(cx, |view, cx| view.seek_by(SEEK_STEP, cx)) {
                    this.scroll_text(1, 0, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &actions::PlayPause, _, cx| {
                this.with_player(cx, MediaView::toggle);
            }))
            .on_action(cx.listener(|this, _: &actions::StepFrame, _, cx| {
                this.with_player(cx, |view, cx| view.step_frame(1, cx));
            }))
            .on_action(cx.listener(|this, _: &actions::StepFrameBack, _, cx| {
                this.with_player(cx, |view, cx| view.step_frame(-1, cx));
            }))
            .on_action(cx.listener(|this, _: &actions::ToggleMute, _, cx| {
                this.with_player(cx, MediaView::toggle_mute);
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(colors.ink)
            .font(fonts::ui_font())
            .text_size(text::BODY.size)
            .relative()
            .children(self.menu.entity());
        self.bar.narrow_rows = false;
        // A webview or a preview handler is a window of its own over the body: it would hide
        // the top bar (and take the pointer that shows it), so it starts below the bar.
        let own_window = fullscreen
            && (self.shows_html(cx)
                || (self.shows_office(cx)
                    && self
                        .office
                        .as_ref()
                        .is_some_and(|view| view.read(cx).covered(cx))));
        let panel = if fullscreen {
            if self.pdf_find_open(cx) && !self.bar.shown {
                // Ctrl+F with the bar away: Find's box is in it.
                self.bar.shown = true;
                self.bar.exiting = false;
                self.bar.cycle += 1;
                self.bar.generation += 1;
            }
            // Full screen (W10): the content fills the window on black, the top bar overlays it.
            let view = cx.entity();
            // The Details glass floats over the picture, so its text is light whatever the theme.
            self.bar.narrow_rows = true;
            let mut glass = on_scrim(colors);
            glass.sheet = transparent_black();
            let details = self.bar.details.then(|| self.details_tab(&glass, cx));
            // Video controls run the full width at the bottom; the glass stops above them.
            let controls_clear = if self.shows_media(cx) {
                metrics::MEDIA_CONTROLS_HEIGHT + metrics::QUICK_LOOK_FULL_DETAILS_INSET * 3.0
            } else {
                metrics::QUICK_LOOK_FULL_DETAILS_INSET
            };
            let cycle = self.bar.details_cycle;
            let reduced = self.reduced_motion;
            let bar = (self.bar.shown || self.bar.exiting)
                .then(|| self.full_bar(name, &colors, window, cx));
            panel
                .bg(colors.stage())
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(colors.stage())
                        .when(own_window, |well| well.pt(metrics::QUICK_LOOK_BAR_HEIGHT))
                        .child(body),
                )
                // The pointer is followed over everything, the player's occluding bar included.
                .child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), window, _| {
                            let view = view.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    view.update(cx, |this, cx| {
                                        this.pointer_at(event.position.y, cx)
                                    });
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .children(details.map(|list| {
                    let inset = metrics::QUICK_LOOK_FULL_DETAILS_INSET;
                    let width = f32::from(metrics::QUICK_LOOK_FULL_DETAILS_WIDTH);
                    let panel = div()
                        .absolute()
                        .top(metrics::QUICK_LOOK_BAR_HEIGHT)
                        .right(inset)
                        .bottom(controls_clear)
                        .w(metrics::QUICK_LOOK_FULL_DETAILS_WIDTH)
                        .id("ql-full-details")
                        .occlude()
                        .overflow_hidden()
                        .rounded(radius::sheet())
                        .border_1()
                        .border_color(colors.on_mark.alpha(0.14))
                        .bg(colors.scrim(metrics::QUICK_LOOK_FULL_DETAILS_GLASS))
                        .text_color(colors.on_mark)
                        .child(list);
                    if reduced {
                        return panel.into_any_element();
                    }
                    // Slides in from the right edge (Y11).
                    let travel = width + f32::from(inset);
                    panel
                        .with_animation(
                            ("ql-full-details-slide", cycle),
                            Animation::new(motion::QUICK_LOOK_BAR_SLIDE)
                                .with_easing(ease_out_quint()),
                            move |panel, delta| {
                                panel
                                    .right(inset - px(travel * (1. - delta)))
                                    .opacity(delta)
                            },
                        )
                        .into_any_element()
                }))
                .children(bar)
        } else {
            panel
                .child(self.render_header((name, meta), tab, stream, fork_switch, &colors, cx))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .mx(metrics::QUICK_LOOK_WELL_MARGIN)
                        .mb(metrics::QUICK_LOOK_WELL_MARGIN)
                        .rounded(radius::sheet())
                        .bg(colors.well)
                        .overflow_hidden()
                        .child(body),
                )
        };

        // The window opens with a fade (opacity only: the window is the panel's size).
        if self.reduced_motion {
            panel.into_any_element()
        } else {
            panel
                .with_animation(
                    "quick-look-open",
                    Animation::new(motion::QUICK_LOOK_FADE).with_easing(ease_out_quint()),
                    |panel, delta| panel.opacity(delta),
                )
                .into_any_element()
        }
    }
}

/// The Quick Look window of one workspace: opens when `QuickLook` opens, closes when it closes,
/// and tells the workspace when the window went away some other way (the close button, Escape,
/// Ctrl+W, Alt+F4), so it can close `QuickLook` too.
#[derive(Default)]
pub struct QuickLookWindow {
    handle: Option<AnyWindowHandle>,
}

impl QuickLookWindow {
    /// Brings the window in line with `quick_look`; call it when that changes. One window at a
    /// time: a window the user closed is not opened again until [`QuickLookWindow::vanished`]
    /// has been told.
    pub fn sync(&mut self, quick_look: &Entity<QuickLook>, cx: &mut App) {
        let open = quick_look.read(cx).is_open();
        match (open, self.handle) {
            (true, None) => {
                let state = quick_look.clone();
                let options = AuxOptions {
                    bounds_key: "window.quick_look",
                    title: "Quick Look".into(),
                    size: size(
                        metrics::QUICK_LOOK_WINDOW_WIDTH,
                        metrics::QUICK_LOOK_WINDOW_HEIGHT,
                    ),
                    min_size: size(
                        metrics::QUICK_LOOK_MIN_WIDTH,
                        metrics::QUICK_LOOK_MIN_HEIGHT,
                    ),
                    cascade: false,
                    minimizable: false,
                    pin_setting: Some("ql_keep_on_top"),
                    full_screen: true,
                };
                match aux_window::open(options, cx, move |_, cx| {
                    cx.new(|cx| QuickLookPanel::new(state, cx))
                }) {
                    Ok(handle) => self.handle = Some(handle),
                    Err(error) => tracing::error!(%error, "could not open the Quick Look window"),
                }
            }
            (false, Some(handle)) => {
                self.handle = None;
                handle
                    .update(cx, |_, window, cx| aux_window::close_window(window, cx))
                    .ok();
            }
            _ => {}
        }
    }

    /// True once when the window has gone by itself. Call it when a window closes; the caller
    /// then closes `QuickLook` through the main window.
    pub fn vanished(&mut self, cx: &App) -> bool {
        match self.handle {
            Some(handle) if !cx.windows().contains(&handle) => {
                self.handle = None;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_stays_inside_the_panel() {
        // Forward wraps from the last stop to the first, backward the other way.
        assert_eq!(cycle(Some(2), 3, true), Some(0));
        assert_eq!(cycle(Some(0), 3, false), Some(2));
        assert_eq!(cycle(Some(0), 3, true), Some(1));
        assert_eq!(cycle(Some(2), 3, false), Some(1));
        // From outside the ring: in at the first stop, or at the last.
        assert_eq!(cycle(None, 3, true), Some(0));
        assert_eq!(cycle(None, 3, false), Some(2));
        assert_eq!(cycle(None, 0, true), None);
        assert_eq!(cycle(Some(0), 1, true), Some(0));
        assert_eq!(cycle(Some(0), 1, false), Some(0));
    }

    #[test]
    fn picture_sizes_say_pixels_and_frames() {
        assert_eq!(pixels_text(1_024, 768, 1), "1,024 \u{d7} 768 pixels");
        assert_eq!(pixels_text(800, 600, 0), "800 \u{d7} 600 pixels");
        assert_eq!(
            pixels_text(800, 600, 12),
            "800 \u{d7} 600 pixels, 12 frames"
        );
    }

    #[test]
    fn the_note_names_the_cut() {
        assert_eq!(truncated_note(), "Showing the first 256 KB");
    }

    #[test]
    fn the_widest_row_is_found_with_tabs_counted() {
        let text = TextPreview::new(
            "short\nthis is the longest line\n\t\t\t\tx\nend".to_owned(),
            "UTF-8",
            false,
        );
        assert_eq!(widest_row(&text), 1);
        // Four tabs draw as sixteen spaces and an x: 17 columns, still shorter than 24.
        let tabs = TextPreview::new("ab\n\t\t\t\tx\nabcdefghijklmnop".to_owned(), "UTF-8", false);
        assert_eq!(widest_row(&tabs), 1);
        let empty = TextPreview::new(String::new(), "UTF-8", false);
        assert_eq!(widest_row(&empty), 0);
    }

    #[test]
    fn the_meta_line_leaves_out_what_is_not_known() {
        assert_eq!(meta_line("Text file", None, None), "Text file");
        assert_eq!(
            meta_line(
                "PNG image",
                Some("1 \u{d7} 2 pixels".to_owned()),
                Some(2_048)
            ),
            "PNG image \u{b7} 1 \u{d7} 2 pixels \u{b7} 2 KB"
        );
    }
}
