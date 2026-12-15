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

//! The details pane: what the app knows about the selected file or folder.
//!
//! It reads the [`Listing`] and never changes it. The facts the listing already carries (name,
//! kind, size, modified) show at once; the rest comes from `FileSystem::metadata`, which runs on the
//! background executor when the selected node changes and is dropped if the selection moved on.
//!
//! The preview well shows what `QuickLook` holds for the selection (it follows the selection while
//! the pane is visible, with the panel closed too), scaled down. The same file holds the rows of
//! Quick Look's Details tab, which say the same things in technical words.

use std::sync::Arc;

use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::{EntryFlags, NodeKind, Stream, Timestamp};
use disk_atlas_lib::search::kind::classify_entry;
use gpui::{
    Context, Div, Entity, FocusHandle, FontWeight, HighlightStyle, ImageSource, IntoElement,
    MouseButton, ObjectFit, Render, SharedString, StyledImage, StyledText, Subscription, Task,
    Window, div, img, prelude::*, svg,
};

use crate::components::menu::{CloseReason, MenuItem, MenuSlot};
use crate::components::selectable_text::TextSelect;
use crate::components::sidebar::tooltip;
use crate::format;
use crate::keymap::{BUTTON, controls, quick_look as actions};
use crate::preview::highlight::{Span, Token};
use crate::preview::{Preview, TextPreview};
use crate::state::facts::{Extra, facts, journal_text, selection_text, subtitle};
use crate::state::listing::{Listing, ReachKey};
use crate::state::quick_look::{LoadState, QuickLook};
use crate::state::sources::SourceId;
use crate::state::transfers::{
    NOTHING_SELECTED, Offer, Selection as CopySelection, Transfers, offer,
};
use crate::theme::{
    Colors, Glyph, Syntax, Theme, metrics,
    scale::{radius, space, text},
};
use crate::views::model_view::{self, ModelView};

/// The selected row: the source it belongs to and which row it is there (a node, or a hit of a
/// search whose ids are not the filesystem's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    source: SourceId,
    row: ReachKey,
}

/// The selected entry, copied out of the listing so rendering holds no borrow of it.
struct Subject {
    name: SharedString,
    kind: NodeKind,
    size: Option<u64>,
    modified: Option<Timestamp>,
    browsable: bool,
    /// The volume keeps local time: dates are shown as stored.
    local_times: bool,
}

/// What the pane shows.
enum Content {
    One(Subject, Option<Extra>),
    Many(usize),
    /// The folder shown: its name, its item count and the journal row's text, if any.
    Folder(SharedString, usize, Option<String>),
    Nothing,
}

/// The details pane: facts about the selected item.
pub struct Details {
    listing: Entity<Listing>,
    /// Holds the preview the well shows.
    quick_look: Entity<QuickLook>,
    /// Receives the copy the button asks for.
    transfers: Entity<Transfers>,
    /// The copy button's keyboard focus.
    copy_focus: FocusHandle,
    /// The node whose metadata is held in `extra` or being fetched.
    requested: Option<Key>,
    /// The metadata that arrived, with the node it belongs to.
    extra: Option<(Key, Extra)>,
    /// Replacing the task drops the previous one.
    task: Option<Task<()>>,
    /// The 3D still in the well, for the model it was made for (X2 P6).
    model_still: Option<Entity<ModelView>>,
    /// The selection in the text peek, and the menu of its right click (Y4 U4).
    select: TextSelect,
    menu: MenuSlot,
    /// What the peek's menu returns to: the pane itself, since the copy button is not always there.
    peek_focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl Details {
    /// Shows facts about the selection in `listing`.
    pub fn new(
        listing: Entity<Listing>,
        quick_look: Entity<QuickLook>,
        transfers: Entity<Transfers>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&listing, |this, _listing, cx| {
            this.follow_selection(cx);
            cx.notify();
        });
        let preview_subscription = cx.observe(&quick_look, |_, _, cx| cx.notify());
        let mut details = Self {
            listing,
            quick_look,
            transfers,
            copy_focus: cx.focus_handle().tab_stop(true),
            requested: None,
            extra: None,
            task: None,
            model_still: None,
            select: TextSelect::default(),
            menu: MenuSlot::default(),
            peek_focus: cx.focus_handle(),
            _subscriptions: [subscription, preview_subscription],
        };
        details.follow_selection(cx);
        details
    }

    /// Starts fetching metadata when the selected node is not the one already requested.
    fn follow_selection(&mut self, cx: &mut Context<Self>) {
        let selected = {
            let listing = self.listing.read(cx);
            match (listing.location(), listing.primary_reach()) {
                (Some(location), Some(reach)) => Some((
                    Key {
                        source: location.source(),
                        row: reach.key(),
                    },
                    reach,
                    Arc::clone(location.fs()),
                )),
                _ => None,
            }
        };
        let key = selected.as_ref().map(|(key, _, _)| *key);
        if key == self.requested {
            return;
        }
        self.requested = key;
        self.extra = None;
        self.task = None;
        let Some((key, reach, fs)) = selected else {
            return;
        };
        self.task = Some(cx.spawn(async move |this, cx| {
            // A hit on a host folder is walked to its real id first; all of it is disk work.
            let result = cx
                .background_executor()
                .spawn({
                    let reach = reach.clone();
                    async move {
                        match reach.resolve(fs.as_ref())? {
                            Some(node) => Ok(Some((node, fs.metadata(node)?))),
                            None => Ok::<_, Error>(None),
                        }
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                // The selection may have moved on while the filesystem answered.
                if this.requested != Some(key) {
                    return;
                }
                match result {
                    Ok(Some((node, metadata))) => {
                        this.listing
                            .update(cx, |listing, _| listing.remember_resolved(&reach, node));
                        let extra = Extra {
                            created: metadata.created,
                            accessed: metadata.accessed,
                            link_target: metadata.link_target,
                            resource_size: metadata.resource_size,
                            finder_codes: metadata.finder_codes,
                            owner: metadata.owner,
                            attributes: metadata.attributes,
                            compressed: metadata.flags.contains(EntryFlags::COMPRESSED),
                        };
                        this.extra = Some((key, extra));
                        cx.notify();
                    }
                    Ok(None) => tracing::debug!("details: the selected hit no longer exists"),
                    Err(error) => tracing::debug!(%error, "details: metadata unavailable"),
                }
            })
            .ok();
        }));
    }

    fn content(&self, cx: &Context<Self>) -> Content {
        let listing = self.listing.read(cx);
        if let Some(entry) = listing.primary() {
            let subject = Subject {
                name: SharedString::from(entry.name.to_owned()),
                kind: entry.kind,
                size: entry.size,
                modified: entry.modified,
                browsable: entry.is_browsable(),
                local_times: listing.local_times(),
            };
            let key = listing
                .location()
                .zip(listing.primary_reach())
                .map(|(location, reach)| Key {
                    source: location.source(),
                    row: reach.key(),
                });
            let extra = self
                .extra
                .as_ref()
                .filter(|(held, _)| key == Some(*held))
                .map(|(_, extra)| extra.clone());
            return Content::One(subject, extra);
        }
        let selected = listing.selected_count();
        if selected > 1 {
            return Content::Many(selected);
        }
        match listing.location() {
            Some(location) => Content::Folder(
                location.name().clone(),
                listing.len(),
                listing.journal().and_then(journal_text),
            ),
            None => Content::Nothing,
        }
    }
}

/// Label and value rows in two columns, as the details pane lays out its facts.
fn fact_rows(rows: Vec<(&'static str, SharedString)>, colors: &Colors) -> Div {
    let ink3 = colors.ink3;
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(space::S8)
        .text_size(text::SMALL.size)
        .children(rows.into_iter().map(move |(label, value)| {
            div()
                .flex()
                .flex_row()
                .gap(metrics::ROW_PADDING)
                .child(
                    div()
                        .flex_none()
                        .w(metrics::DETAILS_LABEL_WIDTH)
                        .text_color(ink3)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        }))
}

/// A name in bold that wraps instead of being cut off, with a line of secondary text under it.
fn heading(name: SharedString, subtitle: String, colors: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(space::S4)
        .child(
            div()
                .min_w_0()
                .text_size(text::HEADING.size)
                .font_weight(FontWeight::BOLD)
                .child(name),
        )
        .child(
            div()
                .min_w_0()
                .text_color(colors.ink3)
                .child(SharedString::from(subtitle)),
        )
}

impl Details {
    /// "Copy to this computer", the one filled button of the app, at the foot of the pane. Not
    /// there for the computer's own filesystem; greyed, with its reason in the tooltip, when
    /// nothing is selected.
    fn copy_button(&self, colors: &Colors, cx: &Context<Self>) -> Option<Div> {
        let (host, selected) = {
            let listing = self.listing.read(cx);
            (
                listing.source_facts(cx).is_none_or(|facts| facts.host),
                listing.selected_count(),
            )
        };
        let ready = match offer(host, selected) {
            Offer::NotHere => return None,
            Offer::Nothing => false,
            Offer::Ready => true,
        };
        let focus_ring = colors.sheet;
        let button = div()
            .id("details-copy")
            .key_context(BUTTON)
            .track_focus(&self.copy_focus)
            .flex_none()
            .w_full()
            .h(metrics::DETAILS_COPY_HEIGHT)
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius::row())
            .bg(colors.ink)
            .text_color(colors.sheet)
            .font_weight(FontWeight::BOLD)
            .border_1()
            .border_color(colors.ink)
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(focus_ring))
            })
            .child("Copy to this computer");
        let button = if ready {
            button
                .cursor_pointer()
                .on_action(cx.listener(|this, _: &controls::Press, _, cx| this.copy(cx)))
                .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
        } else {
            button
                .opacity(0.4)
                .tooltip(|_, cx| tooltip(SharedString::new_static(NOTHING_SELECTED), cx))
        };
        Some(div().flex_none().w_full().child(button))
    }

    /// Asks the transfers for a copy of what is selected.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = CopySelection::from_listing(self.listing.read(cx), cx) else {
            return;
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.request(selection, cx));
    }

    /// The text of the peek, when it shows text.
    fn peek_text(&self, cx: &Context<Self>) -> Option<TextPreview> {
        let quick_look = self.quick_look.read(cx);
        match quick_look.state() {
            LoadState::Ready(Preview::Text(text))
                if quick_look.stream() == Stream::Data && !text.text().is_empty() =>
            {
                Some(text.clone())
            }
            _ => None,
        }
    }

    /// The right click on the peek's text: Copy while something is selected, and Select all.
    fn open_text_menu(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.peek_text(cx).is_none() {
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
        let focus = self.peek_focus.clone();
        // The menu hands focus to the pane so its actions have somewhere to go; the keys go back
        // to where they were (the list) once it has closed, unless the click went elsewhere.
        let before = window.focused(cx);
        self.menu.show(
            items,
            at,
            Some(focus),
            window,
            cx,
            move |this, reason, window, cx| {
                this.menu.clear();
                if !matches!(reason, CloseReason::Blur | CloseReason::FocusLost)
                    && let Some(before) = &before
                {
                    window.focus(before);
                }
                cx.notify();
            },
        );
    }

    /// The well above the name: the selection's picture or first lines when `QuickLook` has them
    /// ready, otherwise the kind's icon.
    fn preview_well(&mut self, glyph: Glyph, colors: &Colors, cx: &mut Context<Self>) -> Div {
        // The still belongs to one model: another file, or none, gives its texture back.
        let model = {
            let quick_look = self.quick_look.read(cx);
            match quick_look.state() {
                LoadState::Ready(Preview::Model(model)) if quick_look.stream() == Stream::Data => {
                    Some(model.clone())
                }
                _ => None,
            }
        };
        let stale = self.model_still.as_ref().is_some_and(|view| {
            model
                .as_ref()
                .is_none_or(|model| !view.read(cx).is_for(model))
        });
        if stale && let Some(old) = self.model_still.take() {
            old.update(cx, |view, cx| view.release(cx));
        }
        if let Some(model) = model
            && self.model_still.is_none()
        {
            let view = model_view::make_still(model, cx);
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            self.model_still = Some(view);
        }
        let syntax = Theme::get(cx).syntax;
        let quick_look = self.quick_look.read(cx);
        let generation = quick_look.generation();
        // A resource fork has no preview; show the file's own.
        let preview = match quick_look.state() {
            LoadState::Ready(preview) if quick_look.stream() == Stream::Data => Some(preview),
            _ => None,
        };

        let well = |height| {
            div()
                .flex_none()
                .w_full()
                .h(height)
                .rounded(radius::well())
                .bg(colors.well)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
        };
        match preview {
            Some(Preview::Image(image)) => well(metrics::PREVIEW_WELL_HEIGHT).p(space::S8).child(
                img(ImageSource::Render(image.image.clone()))
                    .object_fit(ObjectFit::Contain)
                    .size_full(),
            ),
            Some(Preview::Pdf(pdf)) if pdf.poster.is_some() => {
                let poster = pdf.poster.as_ref().map(|poster| poster.image.clone());
                well(metrics::PREVIEW_WELL_HEIGHT)
                    .p(space::S8)
                    .children(poster.map(|image| {
                        img(ImageSource::Render(image))
                            .object_fit(ObjectFit::Contain)
                            .size_full()
                    }))
            }
            Some(Preview::Media(media)) if media.poster.is_some() => {
                let poster = media.poster.as_ref().map(|poster| poster.image.clone());
                well(metrics::PREVIEW_WELL_HEIGHT)
                    .p(space::S8)
                    .children(poster.map(|image| {
                        img(ImageSource::Render(image))
                            .object_fit(ObjectFit::Contain)
                            .size_full()
                    }))
            }
            Some(Preview::Model(_)) if self.model_still.is_some() => {
                well(metrics::PREVIEW_WELL_HEIGHT).children(
                    self.model_still
                        .clone()
                        .map(|view| div().size_full().child(view)),
                )
            }
            Some(Preview::Text(text)) if !text.text().is_empty() => {
                self.select.follow(generation);
                let lines = (0..text.row_count().min(metrics::PEEK_LINES))
                    .filter_map(|index| {
                        let line = self.select.row(text, index, &syntax, colors)?;
                        Some(
                            div()
                                .flex_none()
                                .w_full()
                                .h(metrics::PEEK_LINE_HEIGHT)
                                .truncate()
                                .child(line),
                        )
                    })
                    .collect::<Vec<_>>();
                let column = div().size_full().flex().flex_col().children(lines);
                let surface = self
                    .select
                    .surface(
                        "details-peek-select",
                        cx.entity(),
                        text,
                        |view: &mut Self| &mut view.select,
                        column,
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                            this.open_text_menu(event.position, window, cx);
                        }),
                    );
                well(metrics::PEEK_TEXT_WELL_HEIGHT)
                    .items_start()
                    .justify_start()
                    .flex_col()
                    .p(space::S8)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(surface)
            }
            _ => well(metrics::PREVIEW_WELL_HEIGHT).child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(metrics::DETAILS_KIND_TILE)
                    .rounded(radius::field())
                    .bg(colors.wash(glyph))
                    .child(
                        svg()
                            .path(glyph.path())
                            .flex_none()
                            .size(metrics::DETAILS_KIND_ICON)
                            .text_color(colors.tint(glyph)),
                    ),
            ),
        }
    }
}

impl Render for Details {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = crate::watchdog::scope("details.render");
        let colors = Theme::get(cx).colors;
        let pane = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .p(space::S16)
            .gap(space::S16);

        let button = self.copy_button(&colors, cx);
        let menu = self.menu.entity();
        let content = match self.content(cx) {
            Content::One(subject, extra) => {
                let glyph =
                    Glyph::from_class(classify_entry(&subject.name, subject.browsable, None));
                let well = self.preview_well(glyph, &colors, cx);
                let rows = facts(subject.modified, extra.as_ref(), subject.local_times);
                let compressed = extra.as_ref().is_some_and(|extra| extra.compressed);
                let codes = extra.as_ref().and_then(|extra| extra.finder_codes);
                let line = subtitle(
                    &subject.name,
                    subject.kind,
                    codes,
                    subject.size,
                    subject.browsable,
                    compressed,
                );
                pane.child(well)
                    .child(heading(subject.name, line, &colors))
                    .child(fact_rows(rows, &colors))
                    .child(div().flex_1().min_h_0())
                    .children(button)
            }
            Content::Many(count) => pane
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.ink3)
                        .child(SharedString::from(selection_text(count))),
                )
                .children(button),
            Content::Folder(name, count, journal) => {
                let rows: Vec<_> = journal
                    .into_iter()
                    .map(|text| ("Journal", SharedString::from(text)))
                    .collect();
                pane.child(heading(name, format::items(count), &colors))
                    .child(fact_rows(rows, &colors))
                    .child(div().flex_1().min_h_0())
                    .children(button)
            }
            Content::Nothing => pane,
        };
        // The menu is beside the pane, not in it: a child of the pane would take a gap's room.
        div()
            .size_full()
            .track_focus(&self.peek_focus)
            .on_action(cx.listener(|this, _: &actions::CopyText, _, cx| {
                if let Some(text) = this.peek_text(cx) {
                    this.select.copy(&text, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &actions::SelectAllText, _, cx| {
                if let Some(text) = this.peek_text(cx) {
                    this.select.select_all(&text);
                    cx.notify();
                }
            }))
            .child(content)
            .children(menu)
    }
}

/// A line of text with tabs as spaces, since one glyph cannot be a tab stop.
pub fn display_line(row: &str) -> SharedString {
    SharedString::from(row.replace('\t', "    "))
}

/// Row `index` of `text` as a styled line: tabs as spaces and the highlighter's runs coloured
/// from the theme's `[syntax]`. A plain file gives a line with no runs.
/// With `selection`, a byte range of the displayed line (tabs already as spaces) and its colour,
/// painted behind the text; `None` for a line without one.
pub fn code_line_selected(
    text: &TextPreview,
    index: usize,
    syntax: &Syntax,
    selection: Option<(std::ops::Range<usize>, gpui::Hsla)>,
) -> Option<StyledText> {
    let row = text.row(index)?;
    let (line, runs) = code_runs(row, text.row_spans(index));
    let highlights = runs.into_iter().map(|(range, token)| {
        let style = HighlightStyle {
            color: Some(syntax.colour(token)),
            ..HighlightStyle::default()
        };
        (range, style)
    });
    let selected = selection.into_iter().map(|(range, colour)| {
        let style = HighlightStyle {
            background_color: Some(colour),
            ..HighlightStyle::default()
        };
        (range, style)
    });
    Some(StyledText::new(line).with_highlights(gpui::combine_highlights(highlights, selected)))
}

/// `row` with tabs as four spaces, and `spans` moved to match (each tab before an offset adds
/// three bytes). Runs that fall outside the row or off a character boundary are dropped.
fn code_runs(row: &str, spans: &[Span]) -> (SharedString, Vec<(std::ops::Range<usize>, Token)>) {
    let line = display_line(row);
    let shift = |offset: usize| -> Option<usize> {
        let before = row.get(..offset)?;
        Some(offset + before.bytes().filter(|&byte| byte == b'\t').count() * 3)
    };
    let runs = spans
        .iter()
        .filter_map(|span| {
            let start = shift(span.start as usize)?;
            let end = shift(span.end as usize)?;
            (start < end && line.is_char_boundary(start) && line.is_char_boundary(end))
                .then_some((start..end, span.token))
        })
        .collect();
    (line, runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_follow_tabs_and_drop_bad_offsets() {
        let span = |start, end| Span {
            start,
            end,
            token: Token::Keyword,
        };
        let (line, runs) = code_runs("	fn é", &[span(1, 3), span(5, 6), span(0, 99), span(5, 5)]);
        assert_eq!(line.as_ref(), "    fn é");
        // "fn" moved past the tab; the run inside "é" and the out-of-range one are dropped.
        assert_eq!(runs, vec![(4..6, Token::Keyword)]);
    }

    #[test]
    fn tabs_become_spaces_in_a_line() {
        assert_eq!(display_line("a	b"), "a    b");
        assert_eq!(display_line("plain"), "plain");
    }
}
