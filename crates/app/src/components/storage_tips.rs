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

//! The Suggestions of the storage bar's details (Y2 B3, item 13): what the drive holds that can
//! go (caches, temp, the Recycle Bin), each with its size, "Open" and "Clean up". The finding and
//! the cleaning are `state::cleanup`; this view measures on the background executor when the
//! details are shown, and asks in a modal before it moves or deletes anything.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    ClickEvent, Context, Div, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Task, Window, div, prelude::*, px,
};

use super::modal::{self, Extras, Fact};
use crate::format;
use crate::keymap::{BUTTON, controls};
use crate::state::cleanup::{self, Dirs, Disposal, Group, Outcome};
use crate::state::navigation::{Location, Navigation};
use crate::state::sources::{SourceId, SourceKind, Sources};
use crate::state::view::ViewState;
use crate::theme::{
    Theme, motion,
    scale::{radius, space, text},
};

/// Height of the heading line and of one row, for the details' open and close motion.
const HEADING: f32 = 20.0;
const ROW: f32 = 28.0;

/// The longest one folder is measured; a bigger one is "at least" what was counted.
const BUDGET: std::time::Duration = std::time::Duration::from_secs(8);

/// One group found on the drive.
#[derive(Clone)]
struct Row {
    group: Group,
    /// The folders and their bytes, for Open (the largest) and for the modal.
    folders: Vec<(PathBuf, u64)>,
    /// The bin's items on this drive.
    ids: Vec<OsString>,
    bytes: u64,
    /// The bytes are at least this much (a folder in the bin is not sized).
    lower_bound: bool,
}

enum State {
    /// No drive here, or nothing asked yet.
    Idle,
    Measuring,
    Ready,
}

pub struct StorageTips {
    sources: Entity<Sources>,
    navigation: Entity<Navigation>,
    view: Entity<ViewState>,
    /// The drive the rows are for.
    drive: Option<SourceId>,
    /// Bumped by each measuring; a result of an older one is dropped.
    generation: u64,
    state: State,
    rows: Vec<Row>,
    /// A clean-up is running for this group.
    busy: Option<Group>,
    /// What the last clean-up said, under its row.
    note: Option<(Group, SharedString)>,
    entrance: Option<motion::Entrance>,
    work: Option<Task<()>>,
    /// The tab stops of each row's Open and Clean up, kept so focus survives a repaint.
    focus: Vec<(FocusHandle, FocusHandle)>,
}

impl StorageTips {
    pub fn new(
        sources: Entity<Sources>,
        navigation: Entity<Navigation>,
        view: Entity<ViewState>,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            sources,
            navigation,
            view,
            drive: None,
            generation: 0,
            state: State::Idle,
            rows: Vec::new(),
            busy: None,
            note: None,
            entrance: None,
            work: None,
            focus: Vec::new(),
        }
    }

    /// How tall the block is, so the details can open to the right height.
    pub fn height(&self) -> f32 {
        match self.state {
            State::Idle => 0.0,
            State::Measuring => HEADING,
            State::Ready if self.rows.is_empty() => 0.0,
            State::Ready => HEADING + ROW * self.rows.len() as f32,
        }
    }

    /// The local drive whose root the bar is showing, when this location is on one.
    fn current_drive(&self, cx: &gpui::App) -> Option<SourceId> {
        let sources = self.sources.read(cx);
        let current = self.navigation.read(cx).current()?.source();
        match sources.source(current)?.kind {
            SourceKind::Host => {
                if sources.is_local_drive(current) {
                    Some(current)
                } else {
                    sources.covering_drive(current).map(|(drive, _)| drive)
                }
            }
            SourceKind::Volume { .. } => sources.same_volume_drive(sources.live_volume(current)),
            _ => None,
        }
    }

    /// Starts measuring when the drive is new (or `force`d after a clean-up).
    fn ensure(&mut self, force: bool, cx: &mut Context<Self>) {
        let drive = self.current_drive(cx);
        if !force && drive == self.drive && !matches!(self.state, State::Idle) {
            return;
        }
        self.drive = drive;
        self.generation += 1;
        let generation = self.generation;
        let root = drive.and_then(|id| self.sources.read(cx).host_root(id).map(PathBuf::from));
        let Some(root) = root else {
            self.state = State::Idle;
            self.rows.clear();
            self.work = None;
            return;
        };
        if self.rows.is_empty() {
            self.state = State::Measuring;
        }
        self.work = Some(cx.spawn(async move |this, cx| {
            let rows = cx.background_spawn(async move { gather(&root) }).await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let first = this.rows.is_empty();
                this.rows = rows;
                this.state = State::Ready;
                if first && !this.rows.is_empty() {
                    this.entrance = Some(motion::Entrance::new(
                        6.0,
                        motion::STANDARD,
                        Instant::now(),
                        motion::reduced(cx),
                    ));
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Opens the group's folder (the largest), or the Recycle Bin.
    fn open(&mut self, group: Group, cx: &mut Context<Self>) {
        if group == Group::Bin {
            self.view.update(cx, |view, cx| view.show_recycle(cx));
            return;
        }
        let Some(path) = self
            .rows
            .iter()
            .find(|r| r.group == group)
            .and_then(|r| r.folders.iter().max_by_key(|(_, bytes)| *bytes))
            .map(|(path, _)| path.clone())
        else {
            return;
        };
        let source = self
            .sources
            .update(cx, |sources, cx| sources.open_host_folder(path, cx));
        let to = source.and_then(|id| self.sources.read(cx).source(id).map(Location::root));
        if let Some(to) = to {
            self.navigation
                .update(cx, |navigation, cx| navigation.navigate(to, cx));
        }
    }

    /// Asks, then cleans the group on the background executor.
    fn clean(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|r| r.group == group).cloned() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let size = format!(
            "{}{}",
            if row.lower_bound { "at least " } else { "" },
            format::size(row.bytes)
        );
        let name = group.label().to_lowercase();
        let (message, detail, extras) = match group.disposal() {
            Disposal::Bin => (
                format!("Move {size} of {name} to the Recycle Bin?"),
                "The space comes back when the Recycle Bin is emptied. Files that are in use \
                 stay where they are."
                    .to_owned(),
                Extras {
                    facts: row
                        .folders
                        .iter()
                        .map(|(path, bytes)| {
                            Fact::new(path.display().to_string(), format::size(*bytes))
                        })
                        .collect(),
                    ..Extras::default()
                },
            ),
            Disposal::Permanent => (
                format!("Delete {size} of {name} for good?"),
                if group == Group::Bin {
                    "The items in the Recycle Bin from this drive are deleted and cannot be \
                     restored."
                } else {
                    "They are made again when Disk Atlas needs them. This cannot be undone."
                }
                .to_owned(),
                Extras::default(),
            ),
        };
        // A deletion for good is a critical alert (danger colour, Cancel focused).
        let level = match group.disposal() {
            Disposal::Bin => gpui::PromptLevel::Warning,
            Disposal::Permanent => gpui::PromptLevel::Critical,
        };
        cx.spawn_in(window, async move |this, cx| {
            let answer = this
                .update_in(cx, |_, window, cx| {
                    modal::ask(
                        window,
                        cx,
                        level,
                        &message,
                        Some(&detail),
                        // Cancel first: the modal focuses it, so a stray Enter cleans nothing.
                        &["Cancel", "Clean up"],
                        extras,
                    )
                })
                .ok();
            let Some(answer) = answer else {
                return;
            };
            if answer.await != Some(1) {
                return;
            }
            this.update(cx, |this, cx| {
                this.busy = Some(group);
                this.note = None;
                cx.notify();
            })
            .ok();
            let outcome = cx.background_spawn(async move { run_clean(&row) }).await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.note = Some((group, summary(group, &outcome).into()));
                this.ensure(true, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn row_view(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> Div {
        let colors = Theme::get(cx).colors;
        let group = row.group;
        let busy = self.busy == Some(group);
        let size: SharedString = format!(
            "{}{}",
            if row.lower_bound { "at least " } else { "" },
            format::size(row.bytes)
        )
        .into();
        let ink = colors.ink;
        // A button with a tab stop, a ring on keyboard focus, and Enter or Space to press it.
        let button = |id: &'static str, label: &'static str, enabled: bool, focus: &FocusHandle| {
            div()
                .id((id, index))
                .key_context(BUTTON)
                .track_focus(focus)
                .flex_none()
                .px(space::S8)
                .h(px(ROW - 6.0))
                .flex()
                .items_center()
                .rounded(radius::row())
                .border_1()
                .border_color(gpui::transparent_black())
                .bg(colors.field)
                .text_color(if enabled { colors.ink } else { colors.ink3 })
                .when(enabled, |b| {
                    b.cursor_pointer().hover(|s| s.bg(colors.hover))
                })
                .focus(move |style| {
                    crate::theme::keyboard_only(style, |style| style.border_color(ink))
                })
                .child(label)
        };
        let (open_focus, clean_focus) = self.focus.get(index).cloned().unwrap_or_else(|| {
            (
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            )
        });
        let note = self
            .note
            .as_ref()
            .filter(|(g, _)| *g == group)
            .map(|(_, text)| text.clone());
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .h(px(ROW))
            .child(div().flex_none().child(group.label()))
            .child(div().flex_none().text_color(colors.ink3).child(size))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.ink3)
                    .child(note.unwrap_or_default()),
            )
            .child(
                button("tip-open", "Open", true, &open_focus)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open(group, cx)))
                    .on_action(
                        cx.listener(move |this, _: &controls::Press, _, cx| this.open(group, cx)),
                    ),
            )
            .child(
                button(
                    "tip-clean",
                    if busy { "Cleaning…" } else { "Clean up" },
                    !busy && self.busy.is_none(),
                    &clean_focus,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.clean(group, window, cx);
                }))
                .on_action(cx.listener(
                    move |this, _: &controls::Press, window, cx| {
                        this.clean(group, window, cx);
                    },
                )),
            )
    }
}

impl Render for StorageTips {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure(false, cx);
        while self.focus.len() < self.rows.len() {
            self.focus.push((
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ));
        }
        let colors = Theme::get(cx).colors;
        let frame = self.entrance.and_then(|e| e.at(Instant::now()));
        if frame.is_some() {
            window.request_animation_frame();
        } else {
            self.entrance = None;
        }
        let (offset, opacity) = frame.unwrap_or((0.0, 1.0));
        let heading =
            |text_: &'static str| div().h(px(HEADING)).text_color(colors.ink3).child(text_);
        let body = match self.state {
            State::Idle => return div().id("storage-tips"),
            State::Measuring => div().child(heading("Looking for things you can clean up…")),
            State::Ready if self.rows.is_empty() => return div().id("storage-tips"),
            State::Ready => {
                let rows: Vec<Row> = self.rows.clone();
                div().child(heading("Suggestions")).children(
                    rows.iter()
                        .enumerate()
                        .map(|(index, row)| self.row_view(index, row, cx)),
                )
            }
        };
        div()
            .id("storage-tips")
            .relative()
            .top(px(offset))
            .opacity(opacity)
            .text_size(text::SMALL.size)
            .text_color(colors.ink2)
            .child(body)
    }
}

/// Finds what the drive at `root` holds, groups measured side by side (blocking).
fn gather(root: &std::path::Path) -> Vec<Row> {
    let dirs = Dirs::current();
    let own = cleanup::own_folders();
    let now = std::time::SystemTime::now();
    let started = Instant::now();
    let measure_group = |group: Group| -> Option<Row> {
        let mut cut = false;
        // One budget for the whole group, not one per folder.
        let group_start = Instant::now();
        let folders: Vec<(PathBuf, u64)> = cleanup::folders(group, &dirs, root)
            .into_iter()
            .map(|path| {
                // Temp and caches count what a clean-up would take, so the number in the modal is
                // what moves; Disk Atlas's own folders go whole. A folder with millions of files
                // stops at `BUDGET` and counts "at least" (rule 11: the block never waits long).
                let left = BUDGET.saturating_sub(group_start.elapsed());
                let (bytes, stopped) = if group == Group::DiskAtlas {
                    cleanup::measure_within(std::slice::from_ref(&path), left)
                } else {
                    cleanup::measure_takeable_within(&path, &own, now, Some(left))
                };
                cut |= stopped;
                (path, bytes)
            })
            .filter(|(_, bytes)| *bytes > 0)
            .collect();
        let bytes = folders.iter().map(|(_, b)| *b).sum();
        tracing::debug!(
            group = group.label(),
            folders = folders.len(),
            bytes,
            cut,
            ms = started.elapsed().as_millis() as u64,
            "storage tips measured"
        );
        (bytes > 0).then_some(Row {
            group,
            folders,
            ids: Vec::new(),
            bytes,
            lower_bound: cut,
        })
    };
    // The groups and the bin's listing run side by side.
    let (mut rows, bin) = std::thread::scope(|scope| {
        let handles: Vec<_> = [Group::Temp, Group::Caches, Group::DiskAtlas]
            .into_iter()
            .map(|group| scope.spawn(move || measure_group(group)))
            .collect();
        let bin_handle = scope.spawn(|| {
            let bin = cleanup::bin_of(root);
            tracing::debug!(
                ms = started.elapsed().as_millis() as u64,
                "storage tips: bin listed"
            );
            bin
        });
        let rows: Vec<Row> = handles
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect();
        (rows, bin_handle.join().ok())
    });
    if let Some(Ok(bin)) = bin
        && !bin.ids.is_empty()
    {
        rows.push(Row {
            group: Group::Bin,
            folders: Vec::new(),
            ids: bin.ids,
            bytes: bin.bytes,
            lower_bound: bin.lower_bound,
        });
    }
    rows
}

/// Does the clean-up of `row` (blocking).
fn run_clean(row: &Row) -> Outcome {
    match row.group {
        Group::Temp | Group::Caches => {
            let folders: Vec<PathBuf> = row.folders.iter().map(|(p, _)| p.clone()).collect();
            cleanup::trash_children(&folders)
        }
        Group::DiskAtlas => cleanup::clear_own(),
        Group::Bin => cleanup::purge_bin(&row.ids),
    }
}

/// The line under a row after its clean-up.
fn summary(group: Group, outcome: &Outcome) -> String {
    if !outcome.problem.is_empty() {
        return outcome.problem.clone();
    }
    match group.disposal() {
        Disposal::Bin => format!("{} items moved to the Recycle Bin.", outcome.done),
        Disposal::Permanent => "Done.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_is_what_the_row_says() {
        let outcome = Outcome {
            done: 3,
            problem: "2 items stayed: they are in use.".into(),
        };
        assert_eq!(summary(Group::Temp, &outcome), outcome.problem);
        let fine = Outcome {
            done: 5,
            problem: String::new(),
        };
        assert_eq!(
            summary(Group::Caches, &fine),
            "5 items moved to the Recycle Bin."
        );
        assert_eq!(summary(Group::Bin, &fine), "Done.");
    }
}
