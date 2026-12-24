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

//! The clean-up squares of Settings, Storage and what opens from them (Y4 U6, design `y4-app.md`
//! §12.4 items 2 and 3, §12.5): Temp files, Disk Atlas data, Recycle Bins and Large and old files,
//! and a category row's detail (its biggest folders and files). The finding is
//! [`crate::state::space_cleanup`]; everything here measures on the background executor, shows what
//! will go, asks once, and deletes through [`crate::ops`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use disk_atlas_lib::storage::{Biggest, Category, Env};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, ParentElement, SharedString, Stateful, Styled, Window,
    div, prelude::*, px, svg,
};

use super::SettingsView;
use crate::components::modal::{self, Fact};
use crate::format;
use crate::keymap::controls;
use crate::state::cleanup::{self, Dirs, Outcome};
use crate::state::recycle::{self, BinRow, Origin, VolumeBin};
use crate::state::settings::Settings;
use crate::state::space_cleanup::{self as clean, Item, OwnPlan, Review, TempPlan, Why};
use crate::state::storage_scan;
use crate::theme::{
    Colors, Icon, metrics,
    scale::{radius, space, text},
};

/// How many rows of a review list show before "Show all".
const SHOWN: usize = 25;
/// The most things a category detail lists.
const DETAIL: usize = 8;
/// The longest the temp folders are measured.
const TEMP_BUDGET: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Card {
    Temp,
    Own,
    Bins,
    Large,
}

struct Bins {
    rows: Vec<BinRow>,
    volumes: Vec<VolumeBin>,
    bytes: u64,
    /// A folder in the bin is not sized: the bytes are "at least".
    lower: bool,
}

enum ReviewState {
    Working,
    Ready {
        review: Box<Review>,
        picked: HashSet<PathBuf>,
        all: bool,
        /// Some drive had no index yet, so its files are not in the lists.
        partial: bool,
        /// The duplicates are still being hashed.
        hashing: bool,
    },
}

enum DetailState {
    Working,
    NoIndex,
    Ready(Biggest),
}

#[derive(Default)]
pub(super) struct Cards {
    started: bool,
    temp: Option<TempPlan>,
    own: Option<(OwnPlan, u64)>,
    bins: Option<Bins>,
    busy: Option<Card>,
    note: Option<(Card, SharedString)>,
    review: Option<ReviewState>,
    detail: Option<Category>,
    details: HashMap<Category, DetailState>,
    focus: HashMap<String, FocusHandle>,
    cancel: Arc<AtomicBool>,
}

impl Cards {
    pub(super) fn focus(&mut self, id: &str, cx: &mut gpui::App) -> FocusHandle {
        self.focus
            .entry(id.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The category whose detail is open.
    pub(super) fn open_detail(&self) -> Option<Category> {
        self.detail
    }
}

/// Makes a button or row run `f` on a click or on Enter and Space; unlike `pressable`, `f` need not be
/// `Copy`, so it may own a path.
pub(super) fn pressing(
    button: Stateful<Div>,
    cx: &mut Context<SettingsView>,
    f: impl Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) + 'static,
) -> Stateful<Div> {
    let f = Rc::new(f);
    let key = Rc::clone(&f);
    button
        .on_action(cx.listener(move |this, _: &controls::Press, window, cx| key(this, window, cx)))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if !event.is_keyboard() {
                f(this, window, cx);
            }
        }))
}

/// The threshold of the Disk Atlas data card, in bytes; `None` for "Never".
fn own_threshold(cx: &gpui::App) -> Option<u64> {
    match Settings::get(cx).choice_of("storage.own_threshold") {
        "off" => None,
        "100mb" => Some(100_000_000),
        "1gb" => Some(1_000_000_000),
        "5gb" => Some(5_000_000_000),
        "10gb" => Some(10_000_000_000),
        _ => Some(2_000_000_000),
    }
}

fn at_least(bytes: u64, cut: bool) -> String {
    format!(
        "{}{}",
        if cut { "at least " } else { "" },
        format::size(bytes)
    )
}

/// Opens `path` in the main window, or tells the system to show it when there is none.
fn open_in_atlas(path: PathBuf, cx: &mut gpui::App) {
    let folder = if path.is_dir() {
        path.clone()
    } else {
        path.parent().map_or_else(|| path.clone(), PathBuf::from)
    };
    match crate::active_workspace(cx) {
        Some(main) => {
            main.update(cx, |workspace, window, cx| {
                workspace.open_host_folder(folder, cx);
                window.activate_window();
            })
            .ok();
        }
        None => cx.reveal_path(&path),
    }
}

/// True in a test instance confined to a folder: the storage squares then leave the computer's
/// own Temp folders and Recycle Bin unread.
#[cfg(feature = "test-driver")]
fn confined() -> bool {
    crate::platform::test_pipe::test_root().is_some()
}

#[cfg(not(feature = "test-driver"))]
fn confined() -> bool {
    false
}

impl SettingsView {
    /// Starts measuring the squares, once.
    pub(super) fn start_cards(&mut self, cx: &mut Context<Self>) {
        if self.usage.cards.started {
            return;
        }
        self.usage.cards.started = true;
        self.refresh_card(Card::Temp, cx);
        self.refresh_card(Card::Own, cx);
        self.refresh_card(Card::Bins, cx);
    }

    /// Measures one square again (at first, and after its clean-up).
    fn refresh_card(&mut self, card: Card, cx: &mut Context<Self>) {
        match card {
            Card::Temp if confined() => self.usage.cards.temp = Some(TempPlan::default()),
            Card::Temp => {
                let (dirs, own, now) = (Dirs::current(), cleanup::own_folders(), SystemTime::now());
                cx.spawn(async move |this, cx| {
                    let plan = cx
                        .background_spawn(
                            async move { clean::plan_temp(&dirs, &own, now, TEMP_BUDGET) },
                        )
                        .await;
                    this.update(cx, |this, cx| {
                        this.usage.cards.temp = Some(plan);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            Card::Own => {
                cx.spawn(async move |this, cx| {
                    let found = cx
                        .background_spawn(async move {
                            (clean::plan_own(SystemTime::now()), clean::own_total())
                        })
                        .await;
                    this.update(cx, |this, cx| {
                        this.usage.cards.own = Some(found);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            Card::Bins => {
                let volumes = storage_scan::shared(cx)
                    .map(|model| model.read(cx).volume_bins(cx))
                    .unwrap_or_default();
                cx.spawn(async move |this, cx| {
                    let found = cx
                        .background_spawn(async move {
                            let mut rows = if confined() {
                                Vec::new()
                            } else {
                                recycle::load_host().unwrap_or_default()
                            };
                            for bin in &volumes {
                                rows.extend(recycle::load_volume(bin).unwrap_or_default());
                            }
                            (rows, volumes)
                        })
                        .await;
                    this.update(cx, |this, cx| {
                        let (rows, volumes) = found;
                        let mut bytes = 0u64;
                        let mut lower = false;
                        for row in &rows {
                            match row.size {
                                recycle::BinSize::Bytes(b) => bytes = bytes.saturating_add(b),
                                _ => lower = true,
                            }
                        }
                        this.usage.cards.bins = Some(Bins {
                            rows,
                            volumes,
                            bytes,
                            lower,
                        });
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            Card::Large => {}
        }
    }

    /// Asks (one question that says what goes), then runs `then`.
    #[allow(clippy::too_many_arguments)]
    fn confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        level: gpui::PromptLevel,
        message: String,
        detail: String,
        action: &'static str,
        facts: Vec<Fact>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let answer = this
                .update_in(cx, |_, window, cx| {
                    modal::ask(
                        window,
                        cx,
                        level,
                        &message,
                        Some(&detail),
                        // Cancel first: the modal focuses it, so a stray Enter deletes nothing.
                        &["Cancel", action],
                        modal::Extras {
                            facts,
                            ..Default::default()
                        },
                    )
                })
                .ok();
            let Some(answer) = answer else {
                return;
            };
            if answer.await != Some(1) {
                return;
            }
            this.update(cx, |this, cx| then(this, cx)).ok();
        })
        .detach();
    }

    /// Runs `work` on the background executor for `card`, shows its outcome, measures again.
    fn run_clean(
        &mut self,
        card: Card,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Outcome + Send + 'static,
    ) {
        self.usage.cards.busy = Some(card);
        self.usage.cards.note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = cx.background_spawn(async move { work() }).await;
            this.update(cx, |this, cx| {
                this.usage.cards.busy = None;
                let text = if outcome.problem.is_empty() {
                    format!("Cleaned up: {} removed.", format::items(outcome.done))
                } else {
                    outcome.problem.clone()
                };
                this.usage.cards.note = Some((card, text.into()));
                this.refresh_card(card, cx);
                if card == Card::Own {
                    this.refresh_storage(None, cx);
                }
                if let Some(model) = storage_scan::shared(cx) {
                    model.update(cx, |scan, cx| scan.rescan(cx));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn clean_temp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.usage.cards.temp.clone() else {
            return;
        };
        if plan.items.is_empty() {
            return;
        }
        let facts = plan
            .folders
            .iter()
            .filter(|(_, bytes)| *bytes > 0)
            .map(|(path, bytes)| Fact::new(path.display().to_string(), format::size(*bytes)))
            .collect();
        let message = format!(
            "Delete {} of temporary files?",
            at_least(plan.bytes, plan.cut)
        );
        let detail = "Only items that were not changed for a day, and none of Disk Atlas's own, \
             are deleted for good, without the Recycle Bin. Items in use stay."
            .to_owned();
        let items = plan.items;
        self.confirm(
            window,
            cx,
            gpui::PromptLevel::Critical,
            message,
            detail,
            "Clean up",
            facts,
            move |this, cx| {
                // Read when the delete runs: an image may have been opened since the list.
                let open = open_now(cx);
                this.run_clean(Card::Temp, cx, move || clean::delete_items(&items, &open))
            },
        );
    }

    fn clean_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plan, _)) = self.usage.cards.own.clone() else {
            return;
        };
        if plan.bytes() == 0 {
            return;
        }
        let facts = vec![
            Fact::new("Thumbnails", format::size(plan.thumbnails)),
            Fact::new(
                format!(
                    "Saved indexes not used for 30 days ({})",
                    plan.indexes.0.len()
                ),
                format::size(plan.indexes.1),
            ),
            Fact::new(
                format!("Logs older than 14 days ({})", plan.logs.0.len()),
                format::size(plan.logs.1),
            ),
        ];
        let message = format!("Clear {} of Disk Atlas's data?", format::size(plan.bytes()));
        let detail = "Thumbnails are made again when needed, and a disk's index is read again \
             the next time it is used. This cannot be undone."
            .to_owned();
        self.confirm(
            window,
            cx,
            gpui::PromptLevel::Critical,
            message,
            detail,
            "Clear",
            facts,
            move |this, cx| this.run_clean(Card::Own, cx, move || clean::clear_own(&plan)),
        );
    }

    fn empty_bins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bins) = self.usage.cards.bins.as_ref() else {
            return;
        };
        let rows: Vec<&BinRow> = bins
            .rows
            .iter()
            .filter(|row| row.locked.is_none())
            .collect();
        if rows.is_empty() {
            return;
        }
        let summary = recycle::empty_summary(&recycle::empty_lines(&bins.rows));
        let host = rows.iter().any(|row| row.origin == Origin::Host);
        let volumes: Vec<(VolumeBin, Vec<_>)> = bins
            .volumes
            .iter()
            .filter(|bin| bin.writer.is_some())
            .map(|bin| {
                let entries: Vec<_> = rows
                    .iter()
                    .filter(|row| row.origin == Origin::Volume(bin.source))
                    .filter_map(|row| row.entry.clone())
                    .collect();
                (bin.clone(), entries)
            })
            .filter(|(_, entries)| !entries.is_empty())
            .collect();
        let name = if cfg!(target_os = "windows") {
            "Recycle Bin"
        } else {
            "Trash"
        };
        self.confirm(
            window,
            cx,
            gpui::PromptLevel::Critical,
            format!("Empty the {name}?"),
            summary,
            "Empty",
            Vec::new(),
            move |this, cx| {
                this.run_clean(Card::Bins, cx, move || {
                    let mut problems = Vec::new();
                    let mut done = 0usize;
                    if host {
                        match recycle::empty() {
                            Ok(()) => done += 1,
                            Err(error) => problems.push(error),
                        }
                    }
                    for (bin, entries) in &volumes {
                        match recycle::empty_volume(bin, entries, &mut |_| {
                            std::ops::ControlFlow::Continue(())
                        }) {
                            Ok(n) => done += n,
                            Err(error) => problems.push(format!("{}: {error}", bin.label)),
                        }
                    }
                    Outcome {
                        done,
                        problem: problems.join(" "),
                    }
                });
            },
        );
    }

    /// Opens or closes the review of large and old files; opening finds them.
    fn toggle_review(&mut self, cx: &mut Context<Self>) {
        if self.usage.cards.review.is_some() {
            self.usage.cards.cancel.store(true, Ordering::Relaxed);
            self.usage.cards.review = None;
            cx.notify();
            return;
        }
        let Some(model) = storage_scan::shared(cx) else {
            return;
        };
        let (drives, open) = {
            let scan = model.read(cx);
            (scan.drive_indexes(cx), scan.open_paths(cx))
        };
        let partial = drives.iter().any(|(_, index)| index.is_none());
        let ready: Vec<_> = drives
            .into_iter()
            .filter_map(|(root, index)| index.map(|index| (root, index)))
            .collect();
        let downloads = Dirs::current().home.map(|home| home.join("Downloads"));
        let cancel = Arc::new(AtomicBool::new(false));
        self.usage.cards.cancel = Arc::clone(&cancel);
        self.usage.cards.review = Some(ReviewState::Working);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let flag = Arc::clone(&cancel);
            let mine = Arc::clone(&cancel);
            let (review, sized) = cx
                .background_spawn(async move {
                    clean::find_large_and_old(
                        &ready,
                        downloads.as_deref(),
                        &open,
                        SystemTime::now(),
                        &flag,
                    )
                })
                .await;
            let alive = this
                .update(cx, |this, cx| {
                    // A result of a review that was closed (and maybe reopened) is dropped.
                    let alive = Arc::ptr_eq(&mine, &this.usage.cards.cancel)
                        && matches!(this.usage.cards.review, Some(ReviewState::Working));
                    if alive {
                        this.usage.cards.review = Some(ReviewState::Ready {
                            review: Box::new(review),
                            picked: HashSet::new(),
                            all: false,
                            partial,
                            hashing: !sized.is_empty(),
                        });
                        cx.notify();
                    }
                    alive
                })
                .unwrap_or(false);
            if !alive || sized.is_empty() {
                return;
            }
            // The duplicates take longer (they read files); the rest is on screen meanwhile.
            let groups = cx
                .background_spawn(async move { clean::find_duplicates(&sized, &cancel) })
                .await;
            this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&mine, &this.usage.cards.cancel) {
                    return;
                }
                if let Some(ReviewState::Ready {
                    review, hashing, ..
                }) = &mut this.usage.cards.review
                {
                    review.duplicates = groups;
                    *hashing = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn pick_review(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(ReviewState::Ready { picked, .. }) = &mut self.usage.cards.review {
            if !picked.remove(&path) {
                picked.insert(path);
            }
            cx.notify();
        }
    }

    fn trash_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ReviewState::Ready { review, picked, .. }) = &self.usage.cards.review else {
            return;
        };
        let mut chosen: Vec<(PathBuf, u64)> = Vec::new();
        let every = review
            .large
            .iter()
            .chain(&review.old)
            .chain(review.duplicates.iter().flatten());
        for item in every {
            if picked.contains(&item.path) && !chosen.iter().any(|(p, _)| *p == item.path) {
                chosen.push((item.path.clone(), item.bytes));
            }
        }
        if chosen.is_empty() {
            return;
        }
        let total: u64 = chosen.iter().map(|(_, b)| *b).sum();
        let facts = chosen
            .iter()
            .take(8)
            .map(|(path, bytes)| Fact::new(path.display().to_string(), format::size(*bytes)))
            .collect();
        let paths: Vec<PathBuf> = chosen.into_iter().map(|(p, _)| p).collect();
        let message = format!(
            "Move {} to the Recycle Bin?",
            if paths.len() == 1 {
                "1 file".to_owned()
            } else {
                format!("{} files", paths.len())
            }
        );
        let detail = format!(
            "{} will come back when the Recycle Bin is emptied. You can restore them from it.",
            format::size(total)
        );
        self.confirm(
            window,
            cx,
            gpui::PromptLevel::Warning,
            message,
            detail,
            "Move to Recycle Bin",
            facts,
            move |this, cx| this.trash_now(paths, cx),
        );
    }

    /// Moves `paths` to the bin on the background executor and takes them out of the lists.
    fn trash_now(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let gone = paths.clone();
        self.usage.cards.busy = Some(Card::Large);
        // Read when the delete runs: an image may have been opened since the list was made.
        let open = open_now(cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { clean::trash_paths(&paths, &open) })
                .await;
            this.update(cx, |this, cx| {
                this.usage.cards.busy = None;
                match result {
                    Ok(()) => {
                        if let Some(ReviewState::Ready { review, picked, .. }) =
                            &mut this.usage.cards.review
                        {
                            let keep = |item: &Item| !gone.contains(&item.path);
                            review.large.retain(keep);
                            review.old.retain(keep);
                            for group in &mut review.duplicates {
                                group.retain(keep);
                            }
                            review.duplicates.retain(|group| group.len() > 1);
                            picked.clear();
                        }
                        this.usage.cards.note = Some((
                            Card::Large,
                            format!("Moved {} to the Recycle Bin.", format::items(gone.len()))
                                .into(),
                        ));
                        this.refresh_card(Card::Bins, cx);
                    }
                    Err(error) => {
                        this.usage.cards.note = Some((Card::Large, error.into()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens or closes a category's detail; opening finds its biggest folders and files.
    pub(super) fn toggle_detail(&mut self, category: Category, cx: &mut Context<Self>) {
        if self.usage.cards.detail == Some(category) {
            self.usage.cards.detail = None;
            cx.notify();
            return;
        }
        self.usage.cards.detail = Some(category);
        // A detail that found no index is tried again: the drives may be read by now.
        if !matches!(
            self.usage.cards.details.get(&category),
            Some(DetailState::Working | DetailState::Ready(_))
        ) {
            self.load_detail(category, cx);
        }
        cx.notify();
    }

    fn load_detail(&mut self, category: Category, cx: &mut Context<Self>) {
        if matches!(category, Category::Free | Category::DiskAtlas) {
            // Free has nothing to list; Disk Atlas lists its own parts.
            self.usage
                .cards
                .details
                .insert(category, DetailState::Ready(Biggest::default()));
            return;
        }
        let drives = storage_scan::shared(cx)
            .map(|model| model.read(cx).drive_indexes(cx))
            .unwrap_or_default();
        if drives.iter().all(|(_, index)| index.is_none()) {
            self.usage
                .cards
                .details
                .insert(category, DetailState::NoIndex);
            return;
        }
        self.usage
            .cards
            .details
            .insert(category, DetailState::Working);
        let own = cleanup::own_folders();
        cx.spawn(async move |this, cx| {
            let merged = cx
                .background_spawn(async move {
                    let env = Env::current(own);
                    let mut all = Biggest::default();
                    for (root, index) in drives {
                        if let Some(index) = index {
                            let one = disk_atlas_lib::storage::biggest(
                                &index, &root, &env, category, DETAIL,
                            );
                            all.files.extend(one.files);
                            all.folders.extend(one.folders);
                        }
                    }
                    for list in [&mut all.files, &mut all.folders] {
                        list.sort_by_key(|item| std::cmp::Reverse(item.1));
                        list.truncate(DETAIL);
                    }
                    all
                })
                .await;
            this.update(cx, |this, cx| {
                this.usage
                    .cards
                    .details
                    .insert(category, DetailState::Ready(merged));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- drawing ----------------------------------------------------------------------------

    /// The squares and, under them, the review when it is open.
    pub(super) fn render_cards(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        self.start_cards(cx);
        let busy = self.usage.cards.busy;
        let mut tiles = div().flex().flex_row().flex_wrap().gap(space::S12);

        let temp = self.usage.cards.temp.clone();
        let size = temp
            .as_ref()
            .map_or("Counting\u{2026}".to_owned(), |p| at_least(p.bytes, p.cut));
        let can = temp.as_ref().is_some_and(|p| !p.items.is_empty()) && busy.is_none();
        let button = self.tile_button("cards-temp", "Clean up\u{2026}", can, colors, cx);
        let button = if can {
            Self::pressable(button, cx, |this, window, cx| this.clean_temp(window, cx))
        } else {
            button
        };
        tiles = tiles.child(self.tile(
            Card::Temp,
            Icon::Delete,
            "Temp files",
            size,
            "Older than a day, deleted for good",
            button,
            colors,
        ));

        if let (Some((plan, total)), Some(limit)) =
            (self.usage.cards.own.clone(), own_threshold(cx))
            && total >= limit
        {
            {
                let can = plan.bytes() > 0 && busy.is_none();
                let button = self.tile_button("cards-own", "Clear\u{2026}", can, colors, cx);
                let button = if can {
                    Self::pressable(button, cx, |this, window, cx| this.clean_own(window, cx))
                } else {
                    button
                };
                tiles = tiles.child(self.tile(
                    Card::Own,
                    Icon::Refresh,
                    "Disk Atlas data",
                    format::size(plan.bytes()),
                    "Thumbnails, old indexes and logs",
                    button,
                    colors,
                ));
            }
        }

        let bins = self
            .usage
            .cards
            .bins
            .as_ref()
            .map(|b| (b.bytes, b.lower, b.rows.len()));
        let can = bins.is_some_and(|(_, _, rows)| rows > 0) && busy.is_none();
        let button = self.tile_button("cards-bins", "Empty\u{2026}", can, colors, cx);
        let button = if can {
            Self::pressable(button, cx, |this, window, cx| this.empty_bins(window, cx))
        } else {
            button
        };
        tiles = tiles.child(self.tile(
            Card::Bins,
            Icon::RecycleBinFull,
            if cfg!(target_os = "windows") {
                "Recycle Bins"
            } else {
                "Trash"
            },
            bins.map_or("Counting\u{2026}".to_owned(), |(bytes, lower, _)| {
                at_least(bytes, lower)
            }),
            "Every bin Disk Atlas can read",
            button,
            colors,
        ));

        let open = self.usage.cards.review.is_some();
        let button = self.tile_button(
            "cards-large",
            if open { "Close" } else { "Review\u{2026}" },
            busy.is_none(),
            colors,
            cx,
        );
        let button = if busy.is_none() {
            Self::pressable(button, cx, |this, _, cx| this.toggle_review(cx))
        } else {
            button
        };
        tiles = tiles.child(self.tile(
            Card::Large,
            Icon::SpaceMap,
            "Large and old files",
            "You choose".to_owned(),
            "Over 1 GB, old downloads, duplicates",
            button,
            colors,
        ));

        let mut block = div().flex().flex_col().gap(space::S12).child(tiles);
        if self.usage.cards.review.is_some() {
            block = block.child(self.render_review(colors, cx));
        }
        block
    }

    fn tile_button(
        &mut self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focus = self.usage.cards.focus(id, cx);
        Self::text_button(id, label, &focus, colors, enabled, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(
        &self,
        card: Card,
        icon: Icon,
        title: &'static str,
        size: String,
        help: &'static str,
        button: Stateful<Div>,
        colors: Colors,
    ) -> Div {
        let note = self
            .usage
            .cards
            .note
            .as_ref()
            .filter(|(which, _)| *which == card)
            .map(|(_, text)| text.clone());
        let working = self.usage.cards.busy == Some(card);
        Self::card(colors)
            .w(px(214.0))
            .py(space::S12)
            .gap(space::S8)
            .child(
                svg()
                    .path(icon.path())
                    .flex_none()
                    .size(metrics::ICON_CAPTION)
                    .text_color(colors.ink2),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink3)
                            .child(help),
                    ),
            )
            .child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink)
                    .child(if working {
                        "Working\u{2026}".to_owned()
                    } else {
                        size
                    }),
            )
            .when_some(note, |tile, note| {
                tile.child(
                    div()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .line_clamp(3)
                        .child(note),
                )
            })
            .child(div().flex().flex_row().child(button))
    }

    fn render_review(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let mut panel = Self::card(colors).py(space::S12).gap(space::S8);
        let Some(state) = self.usage.cards.review.as_ref() else {
            return panel;
        };
        let ReviewState::Ready {
            review,
            picked,
            all,
            partial,
            hashing,
        } = state
        else {
            return panel.child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink2)
                    .child("Looking for large files, old downloads and duplicates\u{2026}"),
            );
        };
        let (all, partial, hashing) = (*all, *partial, *hashing);
        let picked = picked.clone();
        let review = (**review).clone();
        let picked_bytes: u64 = review
            .large
            .iter()
            .chain(&review.old)
            .chain(review.duplicates.iter().flatten())
            .filter(|item| picked.contains(&item.path))
            .map(|item| item.bytes)
            .sum();
        let none = !hashing
            && review.large.is_empty()
            && review.old.is_empty()
            && review.duplicates.is_empty();
        if none {
            panel = panel.child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink2)
                    .child("Nothing large, old or duplicated was found."),
            );
        }
        for (title, list) in [
            ("Larger than 1 GB", &review.large),
            ("Downloads older than 90 days", &review.old),
        ] {
            if !list.is_empty() {
                panel = panel.child(self.review_section(title, list, &picked, all, colors, cx));
            }
        }
        if !review.duplicates.is_empty() {
            panel = panel.child(
                div()
                    .mt(space::S8)
                    .text_size(text::SMALL_BOLD.size)
                    .text_color(colors.ink3)
                    .child("The same file more than once"),
            );
            let shown = if all {
                review.duplicates.len()
            } else {
                SHOWN.min(review.duplicates.len())
            };
            for group in review.duplicates.iter().take(shown) {
                panel = panel.child(self.review_section("", group, &picked, true, colors, cx));
            }
        }
        if hashing {
            panel = panel.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child("Looking for duplicates\u{2026}"),
            );
        }
        if partial {
            panel = panel.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(
                        "A drive that Disk Atlas has not finished reading is not in these lists.",
                    ),
            );
        }
        let can = !picked.is_empty() && self.usage.cards.busy.is_none();
        let label = if picked.is_empty() {
            "Move to the Recycle Bin\u{2026}".to_owned()
        } else {
            format!(
                "Move {} ({}) to the Recycle Bin\u{2026}",
                picked.len(),
                format::size(picked_bytes)
            )
        };
        let focus = self.usage.cards.focus("review-trash", cx);
        let button = Self::text_button("review-trash", label, &focus, colors, can, can);
        let button = if can {
            Self::pressable(button, cx, |this, window, cx| this.trash_picked(window, cx))
        } else {
            button
        };
        let show_all = if all {
            None
        } else {
            let focus = self.usage.cards.focus("review-all", cx);
            let b = Self::text_button("review-all", "Show all", &focus, colors, true, false);
            Some(Self::pressable(b, cx, |this, _, cx| {
                if let Some(ReviewState::Ready { all, .. }) = &mut this.usage.cards.review {
                    *all = true;
                }
                cx.notify();
            }))
        };
        panel.child(
            div()
                .flex()
                .flex_row()
                .gap(space::S8)
                .mt(space::S8)
                .child(button)
                .when_some(show_all, |row, b| row.child(b)),
        )
    }

    fn review_section(
        &mut self,
        title: &'static str,
        list: &[Item],
        picked: &HashSet<PathBuf>,
        all: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut block = div().flex().flex_col();
        if !title.is_empty() {
            block = block.child(
                div()
                    .mt(space::S8)
                    .text_size(text::SMALL_BOLD.size)
                    .text_color(colors.ink3)
                    .child(title),
            );
        }
        let shown = if all {
            list.len()
        } else {
            SHOWN.min(list.len())
        };
        for item in list.iter().take(shown) {
            let on = picked.contains(&item.path);
            let path = item.path.clone();
            let name = item
                .path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let folder = item
                .path
                .parent()
                .map_or_else(String::new, |p| p.display().to_string());
            let id = SharedString::from(format!("review-{}", item.path.display()));
            let tint = match item.why {
                Why::Duplicate(_) | Why::Large | Why::OldDownload => colors.ink3,
            };
            block = block.child(
                div()
                    .id(id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S12)
                    .min_h(px(32.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_review(path.clone(), cx)))
                    .child(
                        div()
                            .flex_none()
                            .size(px(16.0))
                            .rounded(radius::field())
                            .border_1()
                            .border_color(tint)
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(on, |b| {
                                b.bg(colors.ink).child(
                                    svg()
                                        .path(Icon::Check.path())
                                        .size(px(12.0))
                                        .text_color(colors.sheet),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::BODY.size)
                                    .text_color(colors.ink)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::SMALL.size)
                                    .text_color(colors.ink3)
                                    .child(folder),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink2)
                            .child(format::size(item.bytes)),
                    ),
            );
        }
        block
    }

    /// The detail under a category's row: its parts, or its biggest things.
    pub(super) fn render_detail(
        &mut self,
        category: Category,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut block = div().flex().flex_col().gap(space::S4).pb(space::S12);
        if category == Category::DiskAtlas {
            return block.child(self.render_storage(colors, cx));
        }
        let say = |text: &'static str| {
            div()
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(text)
        };
        match self.usage.cards.details.get(&category) {
            None | Some(DetailState::Working) => block.child(say("Looking\u{2026}")),
            Some(DetailState::NoIndex) => block.child(say(
                "Disk Atlas is still reading the drives; this lists what it finds once they are read.",
            )),
            Some(DetailState::Ready(found)) => {
                let found = found.clone();
                if found.files.is_empty() && found.folders.is_empty() {
                    return block.child(say("Nothing to list."));
                }
                for (title, list) in [
                    ("Biggest folders", &found.folders),
                    ("Biggest files", &found.files),
                ] {
                    if list.is_empty() {
                        continue;
                    }
                    block = block.child(
                        div()
                            .mt(space::S4)
                            .text_size(text::SMALL_BOLD.size)
                            .text_color(colors.ink3)
                            .child(title),
                    );
                    for (n, (path, bytes)) in list.iter().enumerate() {
                        block = block.child(self.detail_row(title, n, path, *bytes, colors, cx));
                    }
                }
                block
            }
        }
    }

    fn detail_row(
        &mut self,
        group: &'static str,
        n: usize,
        path: &std::path::Path,
        bytes: u64,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let (open, reveal) = (path.to_path_buf(), path.to_path_buf());
        let open_id = format!("detail-open-{group}-{n}");
        let reveal_id = format!("detail-reveal-{group}-{n}");
        let focus_open = self.usage.cards.focus(&open_id, cx);
        let focus_reveal = self.usage.cards.focus(&reveal_id, cx);
        let open_button = pressing(
            Self::text_button(
                SharedString::from(open_id),
                "Open",
                &focus_open,
                colors,
                true,
                false,
            ),
            cx,
            move |_, _, cx| open_in_atlas(open.clone(), cx),
        );
        let reveal_button = pressing(
            Self::text_button(
                SharedString::from(reveal_id),
                "Reveal",
                &focus_reveal,
                colors,
                true,
                false,
            ),
            cx,
            move |_, _, cx| cx.reveal_path(&reveal),
        );
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(path.display().to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(format::size(bytes)),
            )
            .child(open_button)
            .child(reveal_button)
    }
}

/// The disks and images Disk Atlas has open at this moment.
fn open_now(cx: &gpui::App) -> Vec<PathBuf> {
    storage_scan::shared(cx).map_or_else(Vec::new, |model| model.read(cx).open_paths(cx))
}

#[cfg(feature = "test-driver")]
impl Cards {
    /// The squares of the storage page, for the test pipe: `null` while one is being measured.
    pub(super) fn test_state(&self) -> serde_json::Value {
        serde_json::json!({
            "temp": self.temp.as_ref().map(|temp| temp.bytes),
            "own": self.own.as_ref().map(|(_, total)| total),
            "bins": self.bins.as_ref().map(|bins| serde_json::json!({
                "items": bins.rows.len(),
                "bytes": bins.bytes,
            })),
        })
    }
}
