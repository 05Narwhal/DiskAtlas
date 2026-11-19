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

//! The Recycle Bin view (`x1-explorer-parity.md` 3.5): the system's bin listed with Name,
//! Original location, Date deleted and Size, and Restore, Delete permanently and Empty Recycle
//! Bin. It replaces the folder in the main area while the sidebar's row is chosen.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::time::Instant;

use disk_atlas_lib::fs::Timestamp;
use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, Div, Entity, IntoElement, MouseButton,
    ParentElement, Render, SharedString, Stateful, Subscription, UniformListScrollHandle, Window,
    div, prelude::*, px, relative, svg, uniform_list,
};

use crate::format;
use crate::state::recycle::{self, BinRow};
use crate::state::view::ViewState;
use crate::theme::motion::{self, Entrance};
use crate::theme::scale::{Density, radius, size, space, text};
use crate::theme::{Colors, Icon, Theme, metrics};

/// What the view is doing.
enum Phase {
    Loading,
    Ready,
    Failed(SharedString),
}

/// The Recycle Bin.
pub struct RecycleBinView {
    rows: Vec<BinRow>,
    phase: Phase,
    /// Ids of the selected items.
    selected: HashSet<OsString>,
    /// A change is being made; the buttons wait.
    busy: bool,
    scroll: UniformListScrollHandle,
    /// The slide and fade of the view arriving.
    entrance: Option<Entrance>,
    /// Whether the view was showing at the last look, to notice it opening.
    was_shown: bool,
    /// Whether each button was enabled at the last look and how often that changed, so a
    /// button dims and wakes with a fade (it plays once per change).
    buttons: RefCell<HashMap<&'static str, (bool, usize)>>,
    _subscriptions: Vec<Subscription>,
}

impl RecycleBinView {
    /// Lists the bin whenever `view` opens it.
    pub fn new(view: Entity<ViewState>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.observe(&view, |this, view, cx| {
            let shown = view.read(cx).recycle();
            if shown && !this.was_shown {
                this.entrance = Some(Entrance::new(
                    motion::FOLDER_SLIDE,
                    motion::STANDARD,
                    Instant::now(),
                    motion::reduced(cx),
                ));
                this.phase = Phase::Loading;
                this.reload(cx);
            }
            this.was_shown = shown;
            cx.notify();
        })];
        Self {
            rows: Vec::new(),
            phase: Phase::Loading,
            selected: HashSet::new(),
            busy: false,
            scroll: UniformListScrollHandle::new(),
            entrance: None,
            was_shown: false,
            buttons: RefCell::new(HashMap::new()),
            _subscriptions: subscriptions,
        }
    }

    /// Reads the bin again on the background executor.
    fn reload(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { recycle::load() })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(rows) => {
                        let present: HashSet<&OsString> = rows.iter().map(|row| &row.id).collect();
                        this.selected.retain(|id| present.contains(id));
                        this.rows = rows;
                        this.phase = Phase::Ready;
                    }
                    Err(error) => {
                        this.rows.clear();
                        this.phase = Phase::Failed(error.into());
                    }
                }
                this.busy = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs `job` in the background, then lists the bin again; a failure shows in its place.
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { job() }).await;
            this.update(cx, |this, cx| {
                this.reload(cx);
                if let Err(error) = result {
                    this.phase = Phase::Failed(error.into());
                }
            })
            .ok();
        })
        .detach();
    }

    fn selected_ids(&self) -> Vec<OsString> {
        self.rows
            .iter()
            .filter(|row| self.selected.contains(&row.id))
            .map(|row| row.id.clone())
            .collect()
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        let ids = self.selected_ids();
        if !ids.is_empty() && !self.busy {
            self.change(cx, move || recycle::restore(&ids));
        }
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selected_ids();
        if ids.is_empty() || self.busy {
            return;
        }
        let question = if ids.len() == 1 {
            "Delete this item permanently?".to_owned()
        } else {
            format!("Delete {} items permanently?", ids.len())
        };
        self.ask(
            &question,
            "Delete permanently",
            window,
            cx,
            move |this, cx| {
                this.change(cx, move || recycle::purge(&ids));
            },
        );
    }

    fn empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() || self.busy {
            return;
        }
        let question = format!("Empty the {}?", bin_name());
        self.ask(&question, "Empty", window, cx, |this, cx| {
            this.change(cx, recycle::empty);
        });
    }

    /// An alert with `label` as its first button; `then` runs when that one is chosen.
    fn ask(
        &mut self,
        question: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let answer = window.prompt(
            gpui::PromptLevel::Critical,
            question,
            Some("This cannot be undone."),
            &[label, "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                this.update(cx, |this, cx| then(this, cx)).ok();
            }
        })
        .detach();
    }

    fn click_row(&mut self, id: OsString, toggle: bool, cx: &mut Context<Self>) {
        if toggle {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
        } else {
            self.selected.clear();
            self.selected.insert(id);
        }
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = Theme::get(cx).colors;
        range
            .filter_map(|index| {
                let row = self.rows.get(index)?;
                let selected = self.selected.contains(&row.id);
                let id = row.id.clone();
                let (hover, fill) = (colors.hover, colors.field);
                Some(
                    cells(
                        div()
                            .id(("bin-row", index))
                            .h(Density::default().row_height())
                            .px(metrics::ROW_PADDING)
                            .cursor_pointer()
                            .text_color(colors.ink)
                            .when(selected, |row| row.bg(fill))
                            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                this.click_row(id.clone(), event.modifiers().secondary(), cx);
                            })),
                        row.name.clone().into(),
                        row.parent.to_string_lossy().into_owned().into(),
                        format::date_time(Timestamp::from_unix(row.deleted, 0)).into(),
                        recycle::size_text(row.size).into(),
                    )
                    .into_any_element(),
                )
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: &'static str,
        icon: Icon,
        label: &'static str,
        enabled: bool,
        colors: Colors,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = colors.hover;
        // The first look sets the baseline; a later flip of `enabled` bumps the change count,
        // which keys a fresh fade.
        let changes = {
            let mut buttons = self.buttons.borrow_mut();
            let entry = buttons.entry(id).or_insert((enabled, 0));
            if entry.0 != enabled {
                *entry = (enabled, entry.1 + 1);
            }
            entry.1
        };
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        let dimmed = 0.4;
        let button = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .h(size::CONTROL)
            .px(space::S12)
            .rounded(radius::field())
            .border_1()
            .border_color(colors.line)
            .text_color(colors.ink)
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            })
            .child(
                svg()
                    .path(icon.path())
                    .size(metrics::MENU_CHECK_WIDTH)
                    .text_color(colors.ink2),
            )
            .child(label);
        if changes == 0 {
            return button
                .opacity(if enabled { 1.0 } else { dimmed })
                .into_any_element();
        }
        button
            .with_animation((id, changes), timing.animation(), move |button, delta| {
                button.opacity(if enabled {
                    dimmed + (1.0 - dimmed) * delta
                } else {
                    1.0 - (1.0 - dimmed) * delta
                })
            })
            .into_any_element()
    }
}

/// The platform's name for the bin.
fn bin_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Recycle Bin"
    } else {
        "Trash"
    }
}

/// Lays `row` out as the four columns.
fn cells(
    row: Stateful<Div>,
    name: SharedString,
    place: SharedString,
    date: SharedString,
    size: SharedString,
) -> Stateful<Div> {
    let cell = |width: f32, text: SharedString| {
        div()
            .flex_none()
            .w(relative(width))
            .pr(space::S8)
            .child(div().w_full().truncate().child(text))
    };
    row.w_full()
        .flex()
        .flex_row()
        .items_center()
        .child(cell(0.30, name))
        .child(cell(0.30, place))
        .child(cell(0.24, date))
        .child(cell(0.16, size))
}

impl Render for RecycleBinView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let slide = self
            .entrance
            .and_then(|entrance| entrance.at(Instant::now()));
        if slide.is_some() {
            window.request_animation_frame();
        } else {
            self.entrance = None;
        }
        let any_selected = !self.selected.is_empty();
        let has_rows = !self.rows.is_empty();
        let title = format!("{} · {}", bin_name(), format::items(self.rows.len()));
        let message: Option<SharedString> = match &self.phase {
            Phase::Loading => None,
            Phase::Failed(error) => Some(error.clone()),
            Phase::Ready if !has_rows => Some(format!("The {} is empty", bin_name()).into()),
            Phase::Ready => None,
        };
        let header = cells(
            div()
                .id("bin-columns")
                .h(Density::default().row_height())
                .px(metrics::ROW_PADDING)
                .text_size(text::SMALL_BOLD.size)
                .font_weight(text::SMALL_BOLD.weight)
                .text_color(colors.ink3),
            "Name".into(),
            "Original location".into(),
            "Date deleted".into(),
            "Size".into(),
        );
        let restore = self.button(
            "bin-restore",
            Icon::RestoreDeleted,
            "Restore",
            any_selected && !self.busy,
            colors,
            |this, _, cx| this.restore(cx),
            cx,
        );
        let delete = self.button(
            "bin-delete",
            Icon::Delete,
            "Delete permanently",
            any_selected && !self.busy,
            colors,
            Self::delete_selected,
            cx,
        );
        let empty = self.button(
            "bin-empty",
            Icon::Delete,
            "Empty",
            has_rows && !self.busy,
            colors,
            Self::empty,
            cx,
        );
        div()
            .size_full()
            .relative()
            .when_some(slide, |area, (offset, opacity)| {
                area.left(px(offset)).opacity(opacity)
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .px(space::S16)
                    .pt(space::S12)
                    .pb(space::S8)
                    .child(
                        div()
                            .flex_1()
                            .text_size(text::HEADING.size)
                            .font_weight(text::HEADING.weight)
                            .text_color(colors.ink)
                            .child(title),
                    )
                    .child(restore)
                    .child(delete)
                    .child(empty),
            )
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list("bin-list", self.rows.len(), cx.processor(Self::render_rows))
                            .track_scroll(self.scroll.clone())
                            .size_full()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.selected.clear();
                                    cx.notify();
                                }),
                            ),
                    )
                    .children(message.map(|message| {
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(space::S16)
                            .text_color(colors.ink3)
                            .child(message)
                    })),
            )
    }
}
