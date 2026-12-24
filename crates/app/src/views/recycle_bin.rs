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

//! The Recycle Bin view (`x1-explorer-parity.md` 3.5, `y3-ntfs-write.md` 11.1): the host's bin
//! and the bin of every open disk in one list, with Name, Original location, Drive, Date
//! deleted and Size, and Restore, Delete permanently and Empty Recycle Bin. A disk open
//! read-only shows its rows greyed with the reason; Restore and Delete leave them alone. It
//! replaces the folder in the main area while the sidebar's row is chosen.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::ops::ControlFlow;
use std::time::Instant;

use disk_atlas_lib::fs::Timestamp;
use disk_atlas_lib::fs::bin_items::{BinEntry, Clash};
use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, Div, Entity, IntoElement, MouseButton,
    ParentElement, Render, SharedString, Stateful, Subscription, UniformListScrollHandle, Window,
    div, prelude::*, px, relative, svg, uniform_list,
};

use crate::format;
use crate::state::recycle::{self, BinRow, Origin, SortColumn, VolumeBin};
use crate::state::sources::{Sources, SourcesEvent};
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

/// A question the background job asks the person: a name is taken, what now?
type ClashAsk = (String, String, async_channel::Sender<Clash>);

/// The Recycle Bin.
pub struct RecycleBinView {
    sources: Entity<Sources>,
    /// Every row of every bin, in the order of `sort`.
    rows: Vec<BinRow>,
    /// What each bin last said: the host's, and each open volume's.
    parts: Vec<(Origin, Result<Vec<BinRow>, String>)>,
    /// The volumes listed at the last load, for the actions.
    volumes: Vec<VolumeBin>,
    /// Volume bins of the current load still being listed.
    pending_volumes: usize,
    /// The host's listing, which outlives a load.
    host: recycle::HostListing,
    /// Bumped by every load: a bin that answers for an older load is dropped.
    generation: u64,
    phase: Phase,
    /// The column rows are sorted by, and whether it is ascending.
    sort: (SortColumn, bool),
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
    /// Lists the bins whenever `view` opens the Recycle Bin, and again when a disk opens,
    /// closes or has its writing turned on or off.
    pub fn new(view: Entity<ViewState>, sources: Entity<Sources>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&view, |this, view, cx| {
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
            }),
            cx.subscribe(&sources, |this, _, event: &SourcesEvent, cx| {
                let relevant = matches!(
                    event,
                    SourcesEvent::Changed
                        | SourcesEvent::Replaced { .. }
                        | SourcesEvent::Removed(_)
                        | SourcesEvent::WritingChanged
                );
                // A change in progress lists again by itself when it ends.
                if relevant && this.was_shown && !this.busy {
                    this.reload(cx);
                }
            }),
        ];
        Self {
            sources,
            rows: Vec::new(),
            parts: Vec::new(),
            volumes: Vec::new(),
            pending_volumes: 0,
            host: recycle::HostListing::default(),
            generation: 0,
            phase: Phase::Loading,
            sort: (SortColumn::Date, false),
            selected: HashSet::new(),
            busy: false,
            scroll: UniformListScrollHandle::new(),
            entrance: None,
            was_shown: false,
            buttons: RefCell::new(HashMap::new()),
            _subscriptions: subscriptions,
        }
    }

    /// Lists every bin on the background executor, the host's and each open volume's side by
    /// side; the rows arrive bin by bin.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let volumes = recycle::volume_bins(self.sources.read(cx), cx);
        // What a bin that is gone said goes with it; the rest stays until it answers again.
        self.parts.retain(|(origin, _)| {
            matches!(origin, Origin::Host)
                || volumes
                    .iter()
                    .any(|bin| *origin == Origin::Volume(bin.source))
        });
        self.volumes = volumes.clone();
        self.pending_volumes = volumes.len();
        self.rebuild();
        if self.host.request() {
            self.list_host(cx);
        }
        for bin in volumes {
            cx.spawn(async move |this, cx| {
                let source = bin.source;
                let result = cx
                    .background_executor()
                    .spawn(async move { recycle::load_volume(&bin) })
                    .await;
                this.update(cx, |this, cx| {
                    if generation == this.generation {
                        this.pending_volumes = this.pending_volumes.saturating_sub(1);
                        this.arrived(Origin::Volume(source), result, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Lists the host's bin; `self.host` has said that none is running.
    fn list_host(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { recycle::load_host() })
                .await;
            this.update(cx, |this, cx| {
                if this.host.finished() {
                    this.list_host(cx);
                }
                this.arrived(Origin::Host, result, cx);
            })
            .ok();
        })
        .detach();
    }

    /// One bin's rows came in.
    fn arrived(
        &mut self,
        origin: Origin,
        result: Result<Vec<BinRow>, String>,
        cx: &mut Context<Self>,
    ) {
        match self.parts.iter_mut().find(|(known, _)| *known == origin) {
            Some(part) => part.1 = result,
            None => self.parts.push((origin, result)),
        }
        self.rebuild();
        if self.pending_volumes == 0 && !self.host.running() {
            let errors = self.errors();
            self.phase = if self.rows.is_empty() && !errors.is_empty() {
                Phase::Failed(errors.join(" ").into())
            } else {
                Phase::Ready
            };
            self.busy = false;
        }
        cx.notify();
    }

    /// What the bins that could not be listed said.
    fn errors(&self) -> Vec<String> {
        self.parts
            .iter()
            .filter_map(|(_, result)| result.as_ref().err().cloned())
            .collect()
    }

    /// The rows of every bin that answered, in the chosen order.
    fn rebuild(&mut self) {
        let mut rows: Vec<BinRow> = self
            .parts
            .iter()
            .filter_map(|(_, result)| result.as_ref().ok())
            .flatten()
            .cloned()
            .collect();
        recycle::sort_by(&mut rows, self.sort.0, self.sort.1);
        let present: HashSet<&OsString> = rows.iter().map(|row| &row.id).collect();
        self.selected.retain(|id| present.contains(id));
        self.rows = rows;
    }

    /// Runs `job` in the background, then lists the bins again; a failure shows in its place.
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

    /// The selected rows that can be acted on: not those of a disk open read-only.
    fn selected_rows(&self) -> Vec<BinRow> {
        self.rows
            .iter()
            .filter(|row| self.selected.contains(&row.id) && row.locked.is_none())
            .cloned()
            .collect()
    }

    /// Why a selected row cannot be acted on, for the line under the title.
    fn locked_reason(&self) -> Option<String> {
        self.rows
            .iter()
            .filter(|row| self.selected.contains(&row.id))
            .find_map(|row| row.locked.clone())
    }

    /// The volume of `origin`, as listed at the last load.
    fn volume_of(&self, origin: &Origin) -> Option<VolumeBin> {
        let Origin::Volume(source) = origin else {
            return None;
        };
        self.volumes
            .iter()
            .find(|bin| bin.source == *source)
            .cloned()
    }

    /// Rows split into the host's ids and each volume's entries.
    fn split(&self, rows: &[BinRow]) -> (Vec<OsString>, Vec<(VolumeBin, Vec<BinEntry>)>) {
        let mut host = Vec::new();
        let mut volumes: Vec<(VolumeBin, Vec<BinEntry>)> = Vec::new();
        for row in rows {
            match &row.origin {
                Origin::Host => host.push(row.id.clone()),
                origin => {
                    let (Some(bin), Some(entry)) = (self.volume_of(origin), row.entry.clone())
                    else {
                        continue;
                    };
                    match volumes
                        .iter_mut()
                        .find(|(known, _)| known.source == bin.source)
                    {
                        Some((_, entries)) => entries.push(entry),
                        None => volumes.push((bin, vec![entry])),
                    }
                }
            }
        }
        (host, volumes)
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.selected_rows();
        if rows.is_empty() || self.busy {
            return;
        }
        let (host, volumes) = self.split(&rows);
        // A name that is taken where the item goes back asks the person, from the job: the job
        // sends the question here and waits for the answer.
        let (ask, asked) = async_channel::unbounded::<ClashAsk>();
        cx.spawn_in(window, async move |_, cx| {
            while let Ok((name, drive, reply)) = asked.recv().await {
                let answer = cx
                    .update(|window, cx| {
                        window.prompt(
                            gpui::PromptLevel::Warning,
                            &format!("\u{201c}{name}\u{201d} already exists"),
                            Some(&format!(
                                "Something with that name is already where it was on {drive}."
                            )),
                            &["Replace", "Keep both", "Skip"],
                            cx,
                        )
                    })
                    .ok();
                let pick = match answer {
                    Some(receiver) => receiver.await.ok(),
                    None => None,
                };
                let verdict = match pick {
                    Some(0) => Clash::Replace,
                    Some(1) => Clash::KeepBoth,
                    _ => Clash::Skip,
                };
                reply.send(verdict).await.ok();
            }
        })
        .detach();
        self.change(cx, move || {
            let mut errors = Vec::new();
            if !host.is_empty() {
                errors.extend(recycle::restore(&host).err());
            }
            for (bin, entries) in &volumes {
                let label = bin.label.clone();
                let ask = ask.clone();
                let mut on_clash = move |_: &BinEntry, name: &str| {
                    let (reply, answer) = async_channel::bounded::<Clash>(1);
                    if ask
                        .send_blocking((name.to_owned(), label.clone(), reply))
                        .is_err()
                    {
                        return Clash::Skip;
                    }
                    answer.recv_blocking().unwrap_or(Clash::Skip)
                };
                let result = recycle::restore_volume(bin, entries, &mut on_clash, &mut |_| {
                    ControlFlow::Continue(())
                });
                errors.extend(result.err().map(|error| format!("{}: {error}", bin.label)));
            }
            drop(ask);
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join(" "))
            }
        });
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.selected_rows();
        if rows.is_empty() || self.busy {
            return;
        }
        let question = if rows.len() == 1 {
            "Delete this item permanently?".to_owned()
        } else {
            format!("Delete {} items permanently?", rows.len())
        };
        let (host, volumes) = self.split(&rows);
        self.ask(
            &question,
            None,
            "Delete permanently",
            window,
            cx,
            move |this, cx| {
                this.change(cx, move || remove_for_good(&host, &volumes));
            },
        );
    }

    /// Empties every bin that can be, after one question that lists each.
    fn empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<BinRow> = self
            .rows
            .iter()
            .filter(|row| row.locked.is_none())
            .cloned()
            .collect();
        if rows.is_empty() || self.busy {
            return;
        }
        let summary = recycle::empty_summary(&recycle::empty_lines(&self.rows));
        let question = format!("Empty the {}?", bin_name());
        let (host, volumes) = self.split(&rows);
        let host_has_rows = !host.is_empty();
        self.ask(
            &question,
            Some(&summary),
            "Empty",
            window,
            cx,
            move |this, cx| {
                this.change(cx, move || {
                    let mut errors = Vec::new();
                    if host_has_rows {
                        errors.extend(recycle::empty().err());
                    }
                    errors.extend(remove_volumes(&volumes).err());
                    if errors.is_empty() {
                        Ok(())
                    } else {
                        Err(errors.join(" "))
                    }
                });
            },
        );
    }

    /// Empties the bin of the disk the selected row is on, after the same question.
    fn empty_this_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(origin) = self.selected_volume_origin() else {
            return;
        };
        if self.busy {
            return;
        }
        let rows: Vec<BinRow> = self
            .rows
            .iter()
            .filter(|row| row.origin == origin && row.locked.is_none())
            .cloned()
            .collect();
        if rows.is_empty() {
            return;
        }
        let summary = recycle::empty_summary(&recycle::empty_lines(&rows));
        let question = format!("Empty the bin of {}?", rows[0].drive);
        let (_, volumes) = self.split(&rows);
        self.ask(
            &question,
            Some(&summary),
            "Empty",
            window,
            cx,
            move |this, cx| {
                this.change(cx, move || remove_volumes(&volumes));
            },
        );
    }

    /// The disk of the selected rows, when they are all on one that can be emptied.
    fn selected_volume_origin(&self) -> Option<Origin> {
        let mut found: Option<Origin> = None;
        for row in self
            .rows
            .iter()
            .filter(|row| self.selected.contains(&row.id) && row.locked.is_none())
        {
            if !matches!(row.origin, Origin::Volume(_)) {
                return None;
            }
            match &found {
                Some(origin) if *origin != row.origin => return None,
                _ => found = Some(row.origin.clone()),
            }
        }
        found
    }

    /// An alert with `label` as its first button; `then` runs when that one is chosen. Cancel is
    /// the button Enter takes (the modal's safe button).
    fn ask(
        &mut self,
        question: &str,
        detail: Option<&str>,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let detail = match detail {
            Some(lines) => format!("{lines}. This cannot be undone."),
            None => "This cannot be undone.".to_owned(),
        };
        let answer = window.prompt(
            gpui::PromptLevel::Critical,
            question,
            Some(&detail),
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

    /// A click on a column header: sort by it, or turn the order round when it is the one.
    fn click_column(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        self.sort = if self.sort.0 == column {
            (column, !self.sort.1)
        } else {
            (
                column,
                matches!(
                    column,
                    SortColumn::Name | SortColumn::Place | SortColumn::Drive
                ),
            )
        };
        self.rebuild();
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
                let locked = row.locked.is_some();
                let id = row.id.clone();
                let (hover, fill) = (colors.hover, colors.field);
                let date = row
                    .deleted
                    .map(|secs| format::date_time(Timestamp::from_unix(secs, 0)))
                    .unwrap_or_default();
                Some(
                    cells(
                        div()
                            .id(("bin-row", index))
                            .h(Density::default().row_height())
                            .px(metrics::ROW_PADDING)
                            .cursor_pointer()
                            .text_color(if locked { colors.ink3 } else { colors.ink })
                            .when(selected, |row| row.bg(fill))
                            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                this.click_row(id.clone(), event.modifiers().secondary(), cx);
                            })),
                        text_cell(row.name.clone()),
                        text_cell(row.place_text()),
                        text_cell(row.drive.clone()),
                        text_cell(date),
                        text_cell(recycle::size_text(row.size)),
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
        label: impl Into<SharedString>,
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
            .child(label.into());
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

    /// A column header: its name, an arrow when the rows are sorted by it, and a click that sorts.
    fn header_cell(
        &self,
        id: &'static str,
        title: &'static str,
        column: SortColumn,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let arrow = match (self.sort.0 == column, self.sort.1) {
            (true, true) => " \u{2191}",
            (true, false) => " \u{2193}",
            _ => "",
        };
        div()
            .id(id)
            .cursor_pointer()
            // One line however narrow the view: at 640 px the headers wrapped to three (Z3).
            .w_full()
            .truncate()
            .on_click(cx.listener(move |this, _, _, cx| this.click_column(column, cx)))
            .child(format!("{title}{arrow}"))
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

/// Removes the volumes' entries for good, the bins one after the other.
fn remove_volumes(volumes: &[(VolumeBin, Vec<BinEntry>)]) -> Result<(), String> {
    let mut errors = Vec::new();
    for (bin, entries) in volumes {
        let result = recycle::empty_volume(bin, entries, &mut |_| ControlFlow::Continue(()));
        errors.extend(result.err().map(|error| format!("{}: {error}", bin.label)));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" "))
    }
}

/// Delete permanently on a mixed selection: the host's items through the system, each volume's
/// through its writer.
fn remove_for_good(
    host: &[OsString],
    volumes: &[(VolumeBin, Vec<BinEntry>)],
) -> Result<(), String> {
    let mut errors = Vec::new();
    if !host.is_empty() {
        errors.extend(recycle::purge(host).err());
    }
    errors.extend(remove_volumes(volumes).err());
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" "))
    }
}

/// A cell of plain text.
fn text_cell(text: impl Into<SharedString>) -> AnyElement {
    div()
        .w_full()
        .truncate()
        .child(text.into())
        .into_any_element()
}

/// Lays `row` out as the five columns.
fn cells(
    row: Stateful<Div>,
    name: AnyElement,
    place: AnyElement,
    drive: AnyElement,
    date: AnyElement,
    size: AnyElement,
) -> Stateful<Div> {
    let cell = |width: f32, content: AnyElement| {
        div()
            .flex_none()
            .w(relative(width))
            .pr(space::S8)
            .child(content)
    };
    row.w_full()
        .flex()
        .flex_row()
        .items_center()
        .child(cell(0.25, name))
        .child(cell(0.23, place))
        .child(cell(0.14, drive))
        .child(cell(0.22, date))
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
        let any_selected = !self.selected_rows().is_empty();
        let has_rows = self.rows.iter().any(|row| row.locked.is_none());
        let disk = self.selected_volume_origin().is_some();
        let loading = matches!(self.phase, Phase::Loading) && self.rows.is_empty();
        let title = if loading {
            bin_name().to_string()
        } else {
            format!("{} \u{b7} {}", bin_name(), format::items(self.rows.len()))
        };
        let empty_text: SharedString = if recycle::HOST_SUPPORTED {
            format!("The {} is empty", bin_name()).into()
        } else {
            "The Mac's own Trash is in Finder. No open disk has anything in its bin.".into()
        };
        let message: Option<SharedString> = match &self.phase {
            Phase::Loading => loading.then(|| format!("Reading the {}\u{2026}", bin_name()).into()),
            Phase::Failed(error) => Some(error.clone()),
            Phase::Ready if self.rows.is_empty() => Some(empty_text),
            Phase::Ready => None,
        };
        // One line under the title: why the selected row cannot be changed, else what could
        // not be listed.
        let note: Option<SharedString> = self
            .locked_reason()
            .or_else(|| {
                (!self.rows.is_empty())
                    .then(|| self.errors().first().cloned())
                    .flatten()
            })
            .map(Into::into);
        let header = cells(
            div()
                .id("bin-columns")
                .h(Density::default().row_height())
                .px(metrics::ROW_PADDING)
                .text_size(text::SMALL_BOLD.size)
                .font_weight(text::SMALL_BOLD.weight)
                .text_color(colors.ink3),
            self.header_cell("bin-col-name", "Name", SortColumn::Name, cx),
            self.header_cell("bin-col-place", "Original location", SortColumn::Place, cx),
            self.header_cell("bin-col-drive", "Drive", SortColumn::Drive, cx),
            self.header_cell("bin-col-date", "Date deleted", SortColumn::Date, cx),
            self.header_cell("bin-col-size", "Size", SortColumn::Size, cx),
        );
        let restore = self.button(
            "bin-restore",
            Icon::RestoreDeleted,
            "Restore",
            any_selected && !self.busy,
            colors,
            Self::restore,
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
        // Only while the selection is on one disk: its button would not fit beside the others
        // at 640 px otherwise.
        let this_disk = disk.then(|| {
            self.button(
                "bin-empty-disk",
                Icon::Delete,
                "Empty this disk's bin",
                !self.busy,
                colors,
                Self::empty_this_disk,
                cx,
            )
        });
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
                    .flex_wrap()
                    .items_center()
                    .gap(space::S8)
                    .px(space::S16)
                    .pt(space::S12)
                    .pb(space::S8)
                    .child(
                        div()
                            .flex_none()
                            .text_size(text::HEADING.size)
                            .font_weight(text::HEADING.weight)
                            .text_color(colors.ink)
                            .child(title),
                    )
                    .child(div().flex_1())
                    .child(restore)
                    .child(delete)
                    .children(this_disk)
                    .child(empty),
            )
            .children(note.map(|note| {
                div()
                    .flex_none()
                    .px(space::S16)
                    .pb(space::S8)
                    .text_size(text::SMALL_BOLD.size)
                    .text_color(colors.ink3)
                    .child(note)
            }))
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
