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
use gpui::{Context, Entity, SharedString, Window};

use super::Workspace;
use crate::components::tab_strip::{TabItem, TabRequest};
use crate::state::navigation::{Location, NavSnapshot};
use crate::state::sources::{SourceId, Sources};
use crate::state::tabs::{Closed, TabId, Tabs};
use crate::state::view::ViewMode;

/// What a tab remembers while it is not the one shown.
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
        }
    }
}
