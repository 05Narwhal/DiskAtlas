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

//! The Properties window's body (`r10-everyday.md` section 7): a header with the kind's tile, the
//! name and the line under it, then the sections of [`Properties`], each collapsible.
//!
//! Tone and space separate things, never outlines. A section that is `Absent` is not drawn; one
//! that is `Failed` shows its head and the reason; one still loading shows its head and a quiet
//! line. A fact that leads somewhere is a link; right-click a row for "Copy" and "Copy everything".
//! The window frame is `views/aux_window.rs`: Escape and Ctrl+W close it.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use gpui::{
    AnimationExt, AnyElement, AnyWindowHandle, App, ClickEvent, ClipboardItem, Context, Div,
    Entity, FocusHandle, Focusable, FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, SharedString, Stateful, Subscription, Transformation,
    Window, div, prelude::*, radians, relative, size, svg, transparent_black,
};

use crate::assets::icon;
use crate::components::menu::{MenuItem, MenuSlot};
use crate::components::rename_text::rename_text;
use crate::keymap::{BUTTON, PROPERTIES, RENAMING, controls, host_ops, workspace};
use crate::platform::file_meta::MAX_COMMENT;
use crate::state::checksum::{Checksum, Phase, running_text};
use crate::state::facts::{Fact, SectionId, SectionState};
use crate::state::label_sync;
use crate::state::labels;
use crate::state::properties::{
    Header, LABELS_SECTION, LabelChange, Properties, PropertiesEnv, PropertiesTarget,
};
use crate::state::rename::RenameEdit;
use crate::theme::colors::{label_colour, mix};
use crate::theme::{
    Colors, Theme, fonts, metrics, motion,
    scale::{radius, size as sizes, space, text},
};
use crate::views::aux_window::{self, AuxOptions};

gpui::actions!(
    properties,
    [
        /// Put the value of the row the menu was opened on on the clipboard.
        CopyValue,
        /// Put the whole window, as text, on the clipboard.
        CopyEverything,
    ]
);

/// A value longer than this many characters folds to two lines, with "More" to open it.
const FOLD_FROM_CHARS: usize = 120;

/// Opens the window for `target`. The registry in `state/properties.rs` calls this.
pub fn open(
    target: PropertiesTarget,
    env: PropertiesEnv,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    let title = Properties::title_of(&target, env.sources.read(cx));
    let options = AuxOptions {
        bounds_key: "window.properties",
        title,
        size: size(metrics::PROPERTIES_WIDTH, metrics::PROPERTIES_HEIGHT),
        min_size: size(
            metrics::PROPERTIES_MIN_WIDTH,
            metrics::PROPERTIES_MIN_HEIGHT,
        ),
        cascade: true,
        minimizable: false,
        pin_setting: None,
        full_screen: false,
    };
    aux_window::open(options, cx, move |_, cx| {
        cx.new(|cx| PropertiesView::new(target, env, cx))
    })
}

/// Something in the window the keyboard can stop on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The head of a section: Enter and Space fold it.
    Head(SectionId),
    /// The value of a row that leads somewhere.
    Link(SectionId, usize),
    /// The one button a section offers at a time: Calculate, then Cancel.
    Action(SectionId),
    /// One colour of the Labels section (0 is "no label").
    Colour(u8),
    /// The stars of the Labels section.
    Rating,
    /// The comment field of the Labels section.
    Comment,
}

/// The Properties window's body.
pub struct PropertiesView {
    state: Entity<Properties>,
    /// The body's own handle: the frame gives it the keyboard when the window opens.
    focus: FocusHandle,
    /// Tab stops, made as the rows that need them appear.
    stops: HashMap<Stop, FocusHandle>,
    menu: MenuSlot,
    /// What "Copy" puts on the clipboard for the row the menu was opened on.
    menu_text: Option<SharedString>,
    /// Long values the user opened with "More", by section slot and row.
    unfolded: std::collections::HashSet<(usize, usize)>,
    /// The comment being typed in the Labels section.
    comment: RenameEdit,
    /// The `loaded` count of the Labels section the comment was last taken from.
    comment_seen: u64,
    /// The star the pointer is over.
    star_hover: Option<u8>,
    _subscription: Subscription,
}

impl PropertiesView {
    fn new(target: PropertiesTarget, env: PropertiesEnv, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| Properties::new(target, env, cx));
        let subscription = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            focus: cx.focus_handle(),
            stops: HashMap::new(),
            menu: MenuSlot::default(),
            menu_text: None,
            unfolded: std::collections::HashSet::new(),
            comment: RenameEdit::new(""),
            comment_seen: 0,
            star_hover: None,
            _subscription: subscription,
        }
    }

    /// Opens the menu of a row: Copy (its value) and Copy everything.
    fn open_menu(
        &mut self,
        copy: SharedString,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.menu_text = Some(copy);
        let items = vec![
            MenuItem::action("Copy", CopyValue),
            MenuItem::action("Copy everything", CopyEverything),
        ];
        let focus = self.focus.clone();
        self.menu
            .show(items, at, Some(focus), window, cx, |this, _, _, cx| {
                // `menu_text` stays: a chosen item's action arrives after the menu closed.
                this.menu.clear();
                cx.notify();
            });
    }

    fn copy_value(&mut self, _: &CopyValue, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.menu_text.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        }
    }

    fn copy_everything(&mut self, _: &CopyEverything, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.state.read(cx).as_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Makes the tab stops the rows now showing need.
    fn make_stops(&mut self, cx: &Context<Self>) {
        let state = self.state.read(cx);
        for (id, section) in state.sections() {
            if matches!(section, SectionState::Absent) {
                continue;
            }
            self.stops
                .entry(Stop::Head(*id))
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
            let acts = matches!(section, SectionState::Checksum(_))
                || (*id == SectionId::Permissions && state.can_edit_permissions(cx));
            if acts && !state.is_collapsed(*id) {
                self.stops
                    .entry(Stop::Action(*id))
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
            if *id == LABELS_SECTION
                && matches!(section, SectionState::Ready(_))
                && !state.is_collapsed(*id)
            {
                let stops = std::iter::once(Stop::Colour(0))
                    .chain(labels::MENU_ORDER.into_iter().map(Stop::Colour))
                    .chain([Stop::Rating, Stop::Comment]);
                for stop in stops {
                    self.stops
                        .entry(stop)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true));
                }
            }
            if let SectionState::Ready(rows) = section
                && !state.is_collapsed(*id)
            {
                for (index, fact) in rows.iter().enumerate() {
                    if fact.goes_to.is_some() {
                        self.stops
                            .entry(Stop::Link(*id, index))
                            .or_insert_with(|| cx.focus_handle().tab_stop(true));
                    }
                }
            }
        }
    }

    // ---- drawing ----

    /// The disclosure chevron: pointing right when folded, down when open.
    fn chevron(open: bool, colors: &Colors) -> gpui::Svg {
        let turn = if open { FRAC_PI_2 } else { 0.0 };
        svg()
            .path(icon::CHEVRON)
            .flex_none()
            .w(metrics::CHEVRON_WIDTH)
            .h(metrics::CHEVRON_HEIGHT)
            .text_color(colors.ink3)
            .with_transformation(Transformation::rotate(radians(turn)))
    }

    /// The glyph tile, the name and the line under it.
    fn render_header(header: &Header, colors: &Colors) -> Div {
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(space::S16)
            .min_h(metrics::PROPERTIES_HEADER_HEIGHT)
            .p(space::S16)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(metrics::DETAILS_KIND_TILE)
                    .rounded(radius::field())
                    .bg(colors.wash(header.glyph))
                    .child(
                        svg()
                            .path(header.glyph.path())
                            .flex_none()
                            .size(metrics::DETAILS_KIND_ICON)
                            .text_color(colors.tint(header.glyph)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(space::S4)
                    // A long name wraps, breaking anywhere a word does not fit, and the header
                    // grows with it (X7 item 2). Not `truncate()`: GPUI 0.2.2 keeps a no-wrap
                    // text's first, unconstrained measure, so it is clipped with no ellipsis.
                    .child(
                        div()
                            .text_size(text::HEADING.size)
                            .font_weight(FontWeight::BOLD)
                            .text_color(colors.ink)
                            .child(header.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(colors.ink2)
                            .child(header.subtitle.clone()),
                    ),
            )
    }

    /// A section head: the chevron and the title; Enter, Space or a click folds the section.
    fn render_head(
        &self,
        id: SectionId,
        open: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover = colors.hover;
        let mut head = div()
            .id(("properties-head", id.slot()))
            .key_context(BUTTON)
            .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                this.state.update(cx, |state, cx| state.toggle(id, cx));
            }))
            // A keyboard "click" (Enter or Space on key-up) is ignored: both arrive as `Press`.
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    this.state.update(cx, |state, cx| state.toggle(id, cx));
                }
            }))
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .rounded(radius::row())
            .text_size(text::SMALL_BOLD.size)
            .font_weight(FontWeight::BOLD)
            .text_color(colors.ink3)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .focus(move |style| crate::theme::keyboard_only(style, |style| style.bg(hover)));
        if let Some(handle) = self.stops.get(&Stop::Head(id)) {
            head = head.track_focus(handle);
        }
        head.child(Self::chevron(open, colors)).child(id.title())
    }

    /// A line of quiet text under a head.
    fn quiet(text: impl Into<SharedString>, color: Hsla) -> Div {
        div().text_color(color).child(text.into())
    }

    /// One fact: the label column and the value, which is a link when the fact leads somewhere.
    fn render_fact(
        &self,
        id: SectionId,
        index: usize,
        fact: &Fact,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let copy: SharedString = fact.copy.clone().unwrap_or_else(|| fact.value.clone());
        let ink = if fact.running || fact.muted {
            colors.ink3
        } else {
            colors.ink
        };
        let hover = colors.hover;
        let value: AnyElement = match (&fact.goes_to, self.stops.get(&Stop::Link(id, index))) {
            (Some(link), Some(handle)) => {
                let (pressed, clicked) = (link.clone(), link.clone());
                div()
                    .id(("properties-link", id.slot() * 1000 + index))
                    .key_context(BUTTON)
                    .track_focus(handle)
                    .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                        this.state.update(cx, |state, cx| state.go(&pressed, cx));
                    }))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            this.state.update(cx, |state, cx| state.go(&clicked, cx));
                        }
                    }))
                    .flex_1()
                    .min_w_0()
                    .text_color(ink)
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .focus(move |style| {
                        crate::theme::keyboard_only(style, |style| style.bg(hover).underline())
                    })
                    .child(fact.value.clone())
                    .into_any_element()
            }
            _ => {
                let key = (id.slot(), index);
                let long = fact.value.chars().count() > FOLD_FROM_CHARS;
                let open = self.unfolded.contains(&key);
                let text = div()
                    .min_w_0()
                    .text_color(ink)
                    .when(long && !open, |text| text.line_clamp(2))
                    .child(fact.value.clone());
                let more = long.then(|| {
                    div()
                        .id(("properties-more", id.slot() * 1000 + index))
                        .text_color(colors.ink3)
                        .cursor_pointer()
                        .hover(|style| style.underline())
                        .child(if open { "Less" } else { "More" })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.unfolded.remove(&key) {
                                this.unfolded.insert(key);
                            }
                            cx.notify();
                        }))
                });
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(text)
                    .children(more)
                    .into_any_element()
            }
        };
        if fact.heading {
            return div()
                .pt(space::S8)
                .text_color(colors.ink2)
                .child(fact.label.clone())
                .into_any_element();
        }
        let hint = fact.hint.clone();
        let click_copy = fact.hint.is_some().then(|| copy.clone());
        div()
            .id(("properties-fact", id.slot() * 1000 + index))
            .flex()
            .flex_row()
            .gap(metrics::ROW_PADDING)
            .when_some(hint, |row, tag| {
                row.tooltip(move |_, cx| crate::components::sidebar::tooltip(tag.clone(), cx))
            })
            .when_some(click_copy, |row, text| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
                    }))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(copy.clone(), event.position, window, cx);
                }),
            )
            .child(
                div()
                    .flex_none()
                    .w(metrics::PROPERTIES_LABEL_WIDTH)
                    .text_color(colors.ink3)
                    .child(fact.label.clone()),
            )
            .child(value)
            .into_any_element()
    }

    /// A bar of `height` whose stretches (fractions of its width, 0 to 1) are drawn in `fill`.
    fn bar(spans: &[(f32, f32)], track: Hsla, fill: Hsla) -> Div {
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(metrics::PROPERTIES_STRIP_HEIGHT)
            .rounded(radius::mark())
            .overflow_hidden()
            .bg(track)
            .children(spans.iter().map(|&(from, to)| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(from.clamp(0.0, 1.0)))
                    .w(relative((to - from).clamp(0.0, 1.0)))
                    .min_w(metrics::STRIP_MARK_MIN_WIDTH)
                    .bg(fill)
            }))
    }

    /// A plain text button, on the `field` tone like the Settings window's.
    fn text_button(
        id: &'static str,
        label: &'static str,
        focus: Option<&FocusHandle>,
        colors: Colors,
    ) -> Stateful<Div> {
        let button = div()
            .id(id)
            .key_context(BUTTON)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(sizes::CONTROL)
            .px(space::S12)
            .rounded(radius::field())
            .border_1()
            .border_color(transparent_black())
            .bg(colors.field)
            .text_size(text::BODY.size)
            .text_color(colors.ink)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|style| style.opacity(0.85))
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(colors.ink3))
            });
        match focus {
            Some(handle) => button.track_focus(handle).child(label),
            None => button.child(label),
        }
    }

    /// The Checksum section's body: the button, the progress, or the digest.
    fn render_checksum(&self, checksum: &Checksum, colors: &Colors, cx: &Context<Self>) -> Div {
        let focus = self.stops.get(&Stop::Action(SectionId::Checksum));
        let label = || {
            div()
                .flex_none()
                .w(metrics::PROPERTIES_LABEL_WIDTH)
                .text_color(colors.ink3)
                .child(checksum.label())
        };
        let row = |label: Div, button: Stateful<Div>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(metrics::ROW_PADDING)
                .child(label)
                .child(button)
        };
        let calculate = || {
            Self::text_button(
                "properties-checksum-start",
                "Calculate SHA-256",
                focus,
                *colors,
            )
            .on_action(cx.listener(|this, _: &controls::Press, _, cx| {
                this.state.update(cx, |state, cx| state.start_checksum(cx));
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    this.state.update(cx, |state, cx| state.start_checksum(cx));
                }
            }))
        };
        let column = div().flex().flex_col().gap(space::S8);
        match &checksum.phase {
            Phase::Idle => column.child(row(label(), calculate())),
            Phase::Failed(reason) => column
                .child(Self::quiet(reason.clone(), colors.ink2))
                .child(row(label(), calculate())),
            Phase::Running { done, total } => {
                let share = if *total == 0 {
                    None
                } else {
                    Some(
                        (u128::from((*done).min(*total)) * 1000 / u128::from(*total)) as f32
                            / 1000.0,
                    )
                };
                let spans: Vec<(f32, f32)> = share.map(|share| (0.0, share)).into_iter().collect();
                let fact = Fact::new(checksum.label(), running_text(*done, *total)).running();
                let cancel =
                    Self::text_button("properties-checksum-cancel", "Cancel", focus, *colors)
                        .on_action(cx.listener(|this, _: &controls::Press, _, cx| {
                            this.state.update(cx, |state, cx| state.cancel_checksum(cx));
                        }))
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            if !event.is_keyboard() {
                                this.state.update(cx, |state, cx| state.cancel_checksum(cx));
                            }
                        }));
                column
                    .child(self.render_fact(SectionId::Checksum, 0, &fact, colors, cx))
                    .child(Self::bar(&spans, colors.well, colors.ink3))
                    .child(div().flex().flex_row().child(cancel))
            }
            Phase::Done(digest) => column.child(self.render_fact(
                SectionId::Checksum,
                0,
                &Fact::new(checksum.label(), digest.clone()),
                colors,
                cx,
            )),
        }
    }

    /// The button over the permissions of an item that can be edited.
    fn render_edit_permissions(&self, colors: &Colors, cx: &Context<Self>) -> Div {
        let open = |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(request) = this.state.read(cx).editor_request(cx) {
                crate::views::permissions_editor::open(request, cx);
            }
        };
        let button = Self::text_button(
            "properties-edit-permissions",
            "Edit permissions…",
            self.stops.get(&Stop::Action(SectionId::Permissions)),
            *colors,
        )
        .on_action(cx.listener(move |this, _: &controls::Press, _, cx| open(this, cx)))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            if !event.is_keyboard() {
                open(this, cx);
            }
        }));
        div().flex().flex_row().child(button)
    }

    /// One section: its head, then what its state says.
    fn render_section(
        &self,
        id: SectionId,
        section: &SectionState,
        colors: &Colors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let state = self.state.read(cx);
        let open = !state.is_collapsed(id);
        let head = self.render_head(id, open, colors, cx);
        let body = div().flex().flex_col().gap(space::S8).child(head);
        let body = match section {
            SectionState::Absent => return None,
            SectionState::Loading => body.child(Self::quiet("Reading\u{2026}", colors.ink3)),
            SectionState::Failed(reason) => body.child(Self::quiet(reason.clone(), colors.ink2)),
            SectionState::Checksum(_) if !open => body,
            SectionState::Checksum(checksum) => {
                body.child(self.render_checksum(checksum, colors, cx))
            }
            SectionState::Ready(_) if !open => body,
            SectionState::Ready(_) if id == LABELS_SECTION => {
                body.child(self.render_labels(colors, window, cx))
            }
            SectionState::Ready(rows) => {
                let mut body = body;
                // The pieces of a file, on a strip of the volume.
                if id == SectionId::OnDisk
                    && let Some(strip) = state.strip()
                {
                    body = body.child(Self::bar(&strip.spans, colors.well, colors.pin));
                }
                // A volume's used space.
                if id == SectionId::General
                    && let Some((used, total)) = state.usage().filter(|&(_, total)| total > 0)
                {
                    let share = (used as f64 / total as f64) as f32;
                    body = body.child(Self::bar(&[(0.0, share)], colors.well, colors.ink3));
                }
                // Above the rows: the access list below it can be long.
                if id == SectionId::Permissions && state.can_edit_permissions(cx) {
                    body = body.child(self.render_edit_permissions(colors, cx));
                }
                body.children(
                    rows.iter()
                        .enumerate()
                        .map(|(index, fact)| self.render_fact(id, index, fact, colors, cx)),
                )
            }
        };
        Some(body)
    }

    // ---- the Labels section ----

    /// The comment box as an edit with the caret at the end.
    fn comment_edit(text: &str) -> RenameEdit {
        let mut edit = RenameEdit::new(text);
        edit.end(false);
        edit
    }

    /// Takes the comment from the app's entry whenever the file's values were read again.
    fn sync_comment(&mut self, cx: &Context<Self>) {
        let Some((loaded, path)) = self
            .state
            .read(cx)
            .labels_panel()
            .map(|panel| (panel.loaded, panel.path.clone()))
        else {
            return;
        };
        if loaded != self.comment_seen {
            self.comment_seen = loaded;
            let comment = labels::entry(&path)
                .and_then(|entry| entry.comment)
                .unwrap_or_default();
            self.comment = Self::comment_edit(&comment);
        }
    }

    /// The app's entry for the file in the Labels section.
    fn labels_entry(&self, cx: &Context<Self>) -> labels::Entry {
        self.state
            .read(cx)
            .labels_panel()
            .and_then(|panel| labels::entry(&panel.path))
            .unwrap_or_default()
    }

    fn change_labels(&mut self, change: LabelChange, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.change_labels(change, cx));
    }

    /// Typed characters and paste in the comment box, up to the comment's size limit.
    fn comment_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let text = if modifiers.secondary() && keystroke.key == "v" {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        } else if keystroke.key == "space" {
            // GPUI 0.2.2 on Windows treats Space as a named key with no `key_char`
            // (`parse_immutable`), so it is typed here.
            Some(" ".to_owned())
        } else {
            keystroke.key_char.clone()
        };
        let Some(text) = text else {
            return;
        };
        let mut room = MAX_COMMENT.saturating_sub(self.comment.text().len());
        let mut fits = String::new();
        for c in text.lines().next().unwrap_or_default().chars() {
            if c.is_control() || c.len_utf8() > room {
                break;
            }
            room -= c.len_utf8();
            fits.push(c);
        }
        if !fits.is_empty() {
            self.comment.insert(&fits);
            cx.notify();
        }
    }

    /// Enter: the typed comment becomes the file's.
    fn commit_comment(&mut self, cx: &mut Context<Self>) {
        let text = self.comment.text();
        let comment = (!text.trim().is_empty()).then(|| text.to_owned());
        self.change_labels(LabelChange::Comment(comment), cx);
    }

    /// Escape: back to the comment the app holds.
    fn revert_comment(&mut self, cx: &mut Context<Self>) {
        let comment = self.labels_entry(cx).comment.unwrap_or_default();
        self.comment = Self::comment_edit(&comment);
        cx.notify();
    }

    /// Left, Right and 0 to 5 on the stars.
    fn star_keys(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let current = self.labels_entry(cx).rating;
        if let Some(next) = label_sync::star_key(current, &event.keystroke.key) {
            cx.stop_propagation();
            if next != current {
                self.change_labels(LabelChange::Rating(next), cx);
            }
        }
    }

    /// A row of the section: the label column, then the control.
    fn labels_row(name: &'static str, control: impl IntoElement, colors: &Colors) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(metrics::ROW_PADDING)
            .child(
                div()
                    .flex_none()
                    .w(metrics::PROPERTIES_LABEL_WIDTH)
                    .text_color(colors.ink3)
                    .child(name),
            )
            .child(control)
    }

    /// One colour dot (0 is "no label"): a ring marks the one that is set.
    fn colour_dot(
        &self,
        colour: u8,
        current: u8,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover = colors.hover;
        let name: SharedString = if colour == 0 {
            "No label".into()
        } else {
            labels::name(colour).into()
        };
        let chosen = colour == current;
        let fill = label_colour(colour);
        let mut dot = div()
            .id(("properties-label-colour", usize::from(colour)))
            .key_context(BUTTON)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .p(space::S2)
            .rounded_full()
            .border_1()
            .border_color(if chosen {
                colors.ink
            } else {
                transparent_black()
            })
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .focus(move |style| crate::theme::keyboard_only(style, |style| style.bg(hover)))
            .tooltip(move |_, cx| crate::components::sidebar::tooltip(name.clone(), cx))
            .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                this.change_labels(LabelChange::Colour(colour), cx);
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    this.change_labels(LabelChange::Colour(colour), cx);
                }
            }));
        if let Some(handle) = self.stops.get(&Stop::Colour(colour)) {
            dot = dot.track_focus(handle);
        }
        let mark = div()
            .flex_none()
            .size(metrics::LABEL_DOT * 2.0)
            .rounded_full()
            .border_1()
            .border_color(colors.line);
        dot.child(match fill {
            Some(fill) => mark.bg(fill),
            None => mark,
        })
    }

    /// The five stars: a click sets one (the set one clears), the keys step them.
    fn render_stars(
        &self,
        rating: Option<u8>,
        colors: &Colors,
        reduced: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let shown = self.star_hover.or(rating).unwrap_or(0);
        let hover = colors.hover;
        let mut stars = div()
            .id("properties-rating")
            .flex()
            .flex_row()
            .items_center()
            .rounded(radius::row())
            .focus(move |style| crate::theme::keyboard_only(style, |style| style.bg(hover)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.star_keys(event, cx);
            }));
        if let Some(handle) = self.stops.get(&Stop::Rating) {
            stars = stars.track_focus(handle);
        }
        let animation = motion::timing_for(motion::QUICK, reduced).animation();
        for n in 1..=5u8 {
            let on = n <= shown;
            let look = |on: bool| if on { colors.ink } else { colors.ink3 };
            let (from, to) = (look(!on), look(on));
            let star = div()
                .id(("properties-star", usize::from(n)))
                .px(space::S2)
                .text_size(text::HEADING.size)
                .cursor_pointer()
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        this.star_hover = Some(n);
                    } else if this.star_hover == Some(n) {
                        this.star_hover = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if !event.is_keyboard() {
                        let current = this.labels_entry(cx).rating;
                        let next = label_sync::star_click(current, n);
                        this.star_hover = None;
                        this.change_labels(LabelChange::Rating(next), cx);
                    }
                }));
            // The colour animates on the glyph inside: a wrapper around the star would give it
            // fresh state at every hover change and lose the exit (X6 Z2).
            stars = stars.child(star.child(div().child("\u{2605}").with_animation(
                ("properties-star-fade", usize::from(n) * 2 + usize::from(on)),
                animation.clone(),
                move |glyph, t| glyph.text_color(mix(from, to, t)),
            )));
        }
        stars
    }

    /// The Labels section's body: label, rating, comment, the file's other tags, and what the
    /// file could not take.
    fn render_labels(&self, colors: &Colors, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(panel) = self.state.read(cx).labels_panel() else {
            return div().into_any_element();
        };
        let entry = self.labels_entry(cx);
        let reduced = motion::reduced(cx);
        let dots = std::iter::once(0)
            .chain(labels::MENU_ORDER)
            .map(|colour| self.colour_dot(colour, entry.colour, colors, cx));
        let focused = self
            .stops
            .get(&Stop::Comment)
            .is_some_and(|handle| handle.is_focused(window));
        let field: AnyElement = if focused {
            rename_text(
                "properties-comment-text",
                &self.comment,
                colors,
                reduced,
                false,
                true,
                Some(std::rc::Rc::new(cx.listener(
                    |this: &mut Self,
                     pointer: &crate::components::text_line::FieldPointer,
                     _,
                     cx| {
                        pointer.apply(&mut this.comment);
                        cx.notify();
                    },
                ))),
            )
            .flex_1()
            .into_any_element()
        } else if self.comment.text().is_empty() {
            Self::quiet("Add a comment", colors.ink3)
                .flex_1()
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.ink)
                .child(SharedString::from(self.comment.text().to_owned()))
                .into_any_element()
        };
        let mut comment = div()
            .id("properties-comment")
            .key_context(RENAMING)
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .rounded(radius::row())
            .on_action(cx.listener(|this, _: &host_ops::EditLeft, _, cx| {
                this.comment.left(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditRight, _, cx| {
                this.comment.right(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectLeft, _, cx| {
                this.comment.left(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectRight, _, cx| {
                this.comment.right(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditHome, _, cx| {
                this.comment.home(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditEnd, _, cx| {
                this.comment.end(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditBackspace, _, cx| {
                this.comment.backspace();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditDelete, _, cx| {
                this.comment.delete();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectAll, _, cx| {
                this.comment.select_all();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditCommit, _, cx| {
                this.commit_comment(cx);
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditCancel, _, cx| {
                this.revert_comment(cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.comment_key(event, cx);
            }));
        comment = crate::components::rename_text::word_actions(comment, cx, |this: &mut Self| {
            Some(&mut this.comment)
        });
        if let Some(handle) = self.stops.get(&Stop::Comment) {
            comment = comment.track_focus(handle);
        }
        let mut column = div()
            .flex()
            .flex_col()
            .gap(space::S8)
            .child(Self::labels_row(
                "Label",
                div().flex().flex_row().items_center().children(dots),
                colors,
            ))
            .child(Self::labels_row(
                "Rating",
                self.render_stars(entry.rating, colors, reduced, cx),
                colors,
            ))
            .child(Self::labels_row("Comment", comment.child(field), colors));
        if !panel.other.is_empty() {
            let fact = Fact::new("Other tags", panel.other.join(", "));
            column = column.child(self.render_fact(LABELS_SECTION, 0, &fact, colors, cx));
        }
        if panel.unsupported {
            column = column.child(Self::quiet(
                "This kind of file cannot store these. Disk Atlas keeps them for you.",
                colors.ink3,
            ));
            if cfg!(target_os = "macos") {
                column = column.child(Self::quiet(
                    "Finder may also keep comments in .DS_Store; Disk Atlas never writes it.",
                    colors.ink3,
                ));
            }
        }
        if let Some(error) = &panel.error {
            column = column.child(Self::quiet(error.clone(), colors.log_error));
        }
        column
            .with_animation(
                "properties-labels-in",
                motion::timing_for(motion::STANDARD, reduced).animation(),
                |column, t| column.opacity(t),
            )
            .into_any_element()
    }
}

impl Focusable for PropertiesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PropertiesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.make_stops(cx);
        self.sync_comment(cx);
        let colors = Theme::get(cx).colors;
        let state = self.state.read(cx);
        let sections: Vec<Div> = state
            .sections()
            .iter()
            .filter_map(|(id, section)| self.render_section(*id, section, &colors, window, cx))
            .collect();
        div()
            .key_context(PROPERTIES)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::copy_value))
            .on_action(cx.listener(Self::copy_everything))
            .on_action(cx.listener(|_, _: &workspace::FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &workspace::FocusPrev, window, _| window.focus_prev()))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.sheet)
            .text_color(colors.ink)
            .font(fonts::ui_font())
            .text_size(text::BODY.size)
            .child(Self::render_header(state.header(), &colors))
            .child(
                div()
                    .id("properties-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(space::S24)
                    .px(space::S16)
                    .pb(space::S16)
                    .children(sections),
            )
            .children(self.menu.entity())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_is_told_apart_by_its_section_and_row() {
        assert_ne!(
            Stop::Link(SectionId::General, 1),
            Stop::Link(SectionId::General, 2)
        );
        assert_ne!(Stop::Head(SectionId::General), Stop::Head(SectionId::Mac));
    }
}
