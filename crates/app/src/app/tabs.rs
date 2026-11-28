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

//! The window's tabs (y1 item 14): what a tab remembers, and the switch between them.
//!
//! The window keeps one live set of views. The active tab's state is in them; leaving a tab
//! saves it into the tab's snapshot, arriving restores the snapshot into the views. Scroll is
//! the explorer's own memory of folders it left (ten minutes), so a tab keeps its scroll while it
//! is switched away for that long.

use std::rc::Rc;
use std::sync::Arc;

use disk_atlas_lib::fs::FileSystem;
use gpui::{Context, Entity, Pixels, Point, SharedString, Window, point, px};

use super::Workspace;
use crate::components::tab_strip::{TabItem, TabRequest};
use crate::state::navigation::{Location, NavSnapshot};
use crate::state::sources::{SourceId, Sources};
use crate::state::tab_drag::on_strip;
use crate::state::tabs::{Closed, TabId, Tabs};
use crate::state::view::ViewMode;
use crate::theme::scale::size;

/// What a tab remembers while it is not the one shown. It also carries a tab to another window:
/// the sources are shared by every window, so a place means the same in each.
#[derive(Clone, Default)]
pub struct TabSnapshot {
    /// The folder and the history.
    nav: NavSnapshot,
    /// The cursor's row in that folder.
    cursor: Option<SharedString>,
    /// List, icons or the space map.
    mode: ViewMode,
    /// The search text, when a search was under way.
    search: Option<SharedString>,
}

impl TabSnapshot {
    /// The folder's name for the tab's title.
    fn title(&self) -> SharedString {
        title_of(self.nav.current())
    }
}

/// A tab's title: the name of the folder it shows.
fn title_of(location: Option<&Location>) -> SharedString {
    location
        .map(|location| location.name().clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SharedString::from("New tab"))
}

/// The filesystem `id` has now, if the source is still there.
fn fs_of(sources: &Entity<Sources>, id: SourceId, cx: &gpui::App) -> Option<Arc<dyn FileSystem>> {
    sources
        .read(cx)
        .source(id)
        .map(|source| Arc::clone(&source.fs))
}

/// The tabs of a new window: one, empty until the window shows its start folder.
pub fn first() -> Tabs<TabSnapshot> {
    Tabs::new(TabSnapshot::default())
}

impl Workspace {
    /// What the views show now, as the active tab remembers it.
    fn capture_tab(&self, cx: &gpui::App) -> TabSnapshot {
        let search = self.search.read(cx);
        let cursor = self
            .listing
            .read(cx)
            .primary()
            .map(|entry| SharedString::from(entry.name.to_owned()));
        TabSnapshot {
            nav: self.navigation.read(cx).snapshot(),
            cursor,
            mode: self.view_state.read(cx).mode(),
            search: search.is_active().then(|| search.text().clone()),
        }
    }

    /// Puts `snapshot` into the views.
    fn restore_tab(&mut self, mut snapshot: TabSnapshot, cx: &mut Context<Self>) {
        // Order matters: the search ends before the folder changes, the view mode is set before
        // the folder loads, and a search starts again only once the folder is back.
        if self.search.read(cx).is_active() {
            self.leave_search(cx);
        }
        self.view_state
            .update(cx, |view, cx| view.set_mode(snapshot.mode, cx));
        // A disk that went, or was mounted again, while the tab was away (kept current by
        // `refresh_tabs`; this is the last look).
        let sources = self.sources.clone();
        snapshot.nav.refresh(|id| fs_of(&sources, id, cx));
        let empty = snapshot.nav.is_empty();
        self.navigation.update(cx, |navigation, cx| {
            navigation.restore(snapshot.nav, snapshot.cursor, cx);
        });
        if empty {
            self.show_start(None, cx);
        }
        if let Some(text) = snapshot.search.filter(|text| !text.is_empty()) {
            self.search_field
                .update(cx, |field, cx| field.set_text(&text, cx));
            self.search.update(cx, |search, cx| {
                search.activate(cx);
                search.set_text(text, cx);
            });
        }
    }

    /// A source went or got a new filesystem: every tab's history follows, so a tab shown later
    /// browses the current mount and a hidden one does not keep a writer open.
    pub(super) fn refresh_tabs(&mut self, cx: &mut Context<Self>) {
        let sources = self.sources.clone();
        self.tabs
            .each_snapshot_mut(|tab| tab.nav.refresh(|id| fs_of(&sources, id, cx)));
        self.sync_tabs(cx);
    }

    /// Tells the strip what the tabs are: the active one by the folder shown, the others by
    /// their snapshots.
    pub(super) fn sync_tabs(&mut self, cx: &mut Context<Self>) {
        let active = self.tabs.active_id();
        let live = title_of(self.navigation.read(cx).current());
        let items = self
            .tabs
            .tabs()
            .iter()
            .map(|tab| TabItem {
                id: tab.id(),
                title: if tab.id() == active {
                    live.clone()
                } else {
                    tab.snapshot().title()
                },
                active: tab.id() == active,
            })
            .collect();
        self.tab_strip
            .update(cx, |strip, cx| strip.set_items(items, cx));
    }

    /// Saves the views into the tab being left.
    fn save_active_tab(&mut self, cx: &gpui::App) {
        let id = self.tabs.active_id();
        let snapshot = self.capture_tab(cx);
        self.tabs.store(id, snapshot);
    }

    /// Shows the tab `id`.
    pub fn activate_tab(&mut self, id: TabId, cx: &mut Context<Self>) {
        if id == self.tabs.active_id() || self.tabs.position(id).is_none() {
            return;
        }
        self.save_active_tab(cx);
        self.tabs.activate(id);
        let snapshot = self.tabs.get(id).map(|tab| tab.snapshot().clone());
        if let Some(snapshot) = snapshot {
            self.restore_tab(snapshot, cx);
        }
        self.sync_tabs(cx);
    }

    /// A new tab right of the active one, showing the start folder.
    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.save_active_tab(cx);
        self.tabs.open(TabSnapshot::default());
        self.restore_tab(TabSnapshot::default(), cx);
        self.sync_tabs(cx);
    }

    /// `atlas [path]` and `atlas search <text> [--in <path>]`: a new tab (unless this is a window
    /// just opened for it) on `folder`, then the search for `search` there. `navigate` is false
    /// for a window that was opened on `folder` already.
    pub fn open_from_command_line(
        &mut self,
        folder: Option<std::path::PathBuf>,
        search: Option<String>,
        new_tab: bool,
        navigate: bool,
        cx: &mut Context<Self>,
    ) {
        self.command_search = None;
        if new_tab {
            self.new_tab(cx);
        }
        match (folder, search) {
            // The folder loads first: a search begun now would end when the folder changes.
            (Some(folder), Some(text)) => {
                self.command_search = Some((folder.clone(), text));
                if navigate {
                    self.open_host_folder(folder, cx);
                } else {
                    let here = self.shown_host_path(cx);
                    self.run_command_search(here.as_deref(), cx);
                }
            }
            (Some(folder), None) => {
                if navigate {
                    self.open_host_folder(folder, cx);
                }
            }
            (None, Some(text)) => self.start_search(text, cx),
            (None, None) => {}
        }
    }

    /// The host folder the active tab shows.
    fn shown_host_path(&self, cx: &gpui::App) -> Option<std::path::PathBuf> {
        let here = self.navigation.read(cx).current().cloned()?;
        self.sources.read(cx).host_path_of(&here)
    }

    /// Starts the search `atlas search --in` asked for once `here` is that folder.
    pub(super) fn run_command_search(
        &mut self,
        here: Option<&std::path::Path>,
        cx: &mut Context<Self>,
    ) {
        if let Some((folder, _)) = &self.command_search
            && here == Some(folder.as_path())
            && let Some((_, text)) = self.command_search.take()
        {
            self.start_search(text, cx);
        }
    }

    /// Types `text` into the search box and searches.
    pub(super) fn start_search(&mut self, text: String, cx: &mut Context<Self>) {
        self.search_field
            .update(cx, |field, cx| field.set_text(&text, cx));
        self.search.update(cx, |search, cx| {
            search.activate(cx);
            search.set_text(text.into(), cx);
        });
    }

    /// Closes the tab `id`; the last tab closes the window.
    pub fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        match self.tabs.close(id) {
            Closed::Unknown => {}
            // The window's own close path, with its question about a copy still running.
            Closed::LastTab => {
                let guard = Rc::clone(&self.close_guard);
                guard(window, cx);
            }
            Closed::Other => self.sync_tabs(cx),
            Closed::Activated(now) => {
                // The tab that was shown is gone: nothing to save, only the neighbour to show.
                let snapshot = self.tabs.get(now).map(|tab| tab.snapshot().clone());
                if let Some(snapshot) = snapshot {
                    self.restore_tab(snapshot, cx);
                }
                self.sync_tabs(cx);
            }
        }
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab: the next or previous tab, wrapping.
    #[expect(dead_code, reason = "the tab keys are W3's")]
    pub fn step_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let to = self.tabs.neighbour(by);
        self.activate_tab(to, cx);
    }

    /// The tab `id` out of this window, with what it shows; `None` when it is the only tab.
    fn take_tab(&mut self, id: TabId, cx: &mut Context<Self>) -> Option<TabSnapshot> {
        if self.tabs.len() < 2 {
            return None;
        }
        if id == self.tabs.active_id() {
            self.save_active_tab(cx);
        }
        let (snapshot, now_active) = self.tabs.take(id)?;
        if let Some(now) = now_active {
            let next = self.tabs.get(now).map(|tab| tab.snapshot().clone());
            if let Some(next) = next {
                self.restore_tab(next, cx);
            }
        }
        self.sync_tabs(cx);
        Some(snapshot)
    }

    /// A tab from another window (or this one's tear-off): added at `at` and shown.
    fn adopt_tab(&mut self, snapshot: TabSnapshot, at: usize, cx: &mut Context<Self>) {
        self.save_active_tab(cx);
        self.tabs.insert_at(at, snapshot.clone());
        self.restore_tab(snapshot, cx);
        self.sync_tabs(cx);
    }

    /// A tab dropped on this window's strip at window x `x`.
    fn adopt_tab_at(&mut self, snapshot: TabSnapshot, x: Pixels, cx: &mut Context<Self>) {
        let at = self.tab_strip.read(cx).slot_at(x);
        self.adopt_tab(snapshot, at, cx);
    }

    /// A new window's only tab: what a torn-off tab was showing.
    pub fn seed_tab(&mut self, snapshot: TabSnapshot, cx: &mut Context<Self>) {
        self.restore_tab(snapshot, cx);
        self.sync_tabs(cx);
    }

    /// A copy of the tab `id` right of it, shown.
    fn duplicate_tab(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.activate_tab(id, cx);
        self.save_active_tab(cx);
        let Some(snapshot) = self.tabs.get(id).map(|tab| tab.snapshot().clone()) else {
            return;
        };
        self.tabs.open(snapshot.clone());
        self.restore_tab(snapshot, cx);
        self.sync_tabs(cx);
    }

    /// Every tab but `keep`.
    fn close_other_tabs(&mut self, keep: TabId, cx: &mut Context<Self>) {
        self.activate_tab(keep, cx);
        self.tabs.close_others(keep);
        self.sync_tabs(cx);
    }

    /// Every tab right of `of`.
    fn close_tabs_right(&mut self, of: TabId, cx: &mut Context<Self>) {
        let before = self.tabs.active_id();
        let gone = self.tabs.close_right(of);
        if gone.contains(&before) {
            let now = self.tabs.active_id();
            let snapshot = self.tabs.get(now).map(|tab| tab.snapshot().clone());
            if let Some(snapshot) = snapshot {
                self.restore_tab(snapshot, cx);
            }
        }
        self.sync_tabs(cx);
    }

    /// The tab `id` into a window of its own, with its top left at `origin` (screen) or cascaded.
    fn tab_to_window(&mut self, id: TabId, origin: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(snapshot) = self.take_tab(id, cx) else {
            return;
        };
        cx.defer(move |cx| {
            if let Some(window) = crate::open_main_window_with_tab(cx, origin, snapshot) {
                window
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
        });
    }

    /// A drag ended away from the strip. Over another window's strip the tab joins that window;
    /// otherwise, past the tear-off distance, it becomes a window under the pointer. The window is
    /// made on release: the pointer belongs to this window until then, so one made earlier
    /// could not follow it.
    fn drop_tab(
        &mut self,
        id: TabId,
        at: Point<Pixels>,
        grab: Point<Pixels>,
        torn: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = window.bounds();
        let screen = point(bounds.origin.x + at.x, bounds.origin.y + at.y);
        let me = window.window_handle();
        let bar = f32::from(size::TAB_BAR);
        let target = crate::views::aux_window::main_windows(cx)
            .into_iter()
            .filter(|other| *other != me)
            .find_map(|other| {
                let there = other.update(cx, |_, window, _| window.bounds()).ok()?;
                on_strip(
                    (f32::from(screen.x), f32::from(screen.y)),
                    (f32::from(there.origin.x), f32::from(there.origin.y)),
                    (f32::from(there.size.width), f32::from(there.size.height)),
                    bar,
                )
                .then_some((other, there.origin.x))
            });
        if let Some((other, left)) = target
            && let Some(other) = other.downcast::<Workspace>()
        {
            let only = self.tabs.len() < 2;
            let snapshot = if only {
                self.save_active_tab(cx);
                self.tabs.get(id).map(|tab| tab.snapshot().clone())
            } else {
                self.take_tab(id, cx)
            };
            let Some(snapshot) = snapshot else {
                return;
            };
            let x = screen.x - left;
            other
                .update(cx, |workspace, window, cx| {
                    workspace.adopt_tab_at(snapshot, x, cx);
                    window.activate_window();
                })
                .ok();
            if only {
                // The window it came from has nothing left to show.
                self.close_tab(id, window, cx);
            }
            return;
        }
        if torn {
            let lift = (f32::from(size::TAB_BAR) - f32::from(size::CONTROL)) / 2.0;
            let origin = point(
                screen.x - grab.x - crate::theme::metrics::ROW_PADDING,
                screen.y - grab.y - px(lift),
            );
            self.tab_to_window(id, Some(origin), cx);
        }
    }

    /// What the strip asked for.
    pub(super) fn tab_request(
        &mut self,
        request: TabRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            TabRequest::New => self.new_tab(cx),
            TabRequest::Activate(id) => self.activate_tab(id, cx),
            TabRequest::Close(id) => self.close_tab(id, window, cx),
            TabRequest::Move(id, to) => {
                self.tabs.move_to(id, to);
                self.sync_tabs(cx);
            }
            TabRequest::Drop { id, at, grab, torn } => {
                self.drop_tab(id, at, grab, torn, window, cx)
            }
            TabRequest::Duplicate(id) => self.duplicate_tab(id, cx),
            TabRequest::ToNewWindow(id) => self.tab_to_window(id, None, cx),
            TabRequest::CloseOthers(id) => self.close_other_tabs(id, cx),
            TabRequest::CloseRight(id) => self.close_tabs_right(id, cx),
        }
    }
}
