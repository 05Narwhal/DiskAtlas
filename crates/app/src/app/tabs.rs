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

use super::{Mode, Workspace};
use crate::components::tab_strip::{TabItem, TabRequest};
use crate::state::dnd::DropOn;
use crate::state::navigation::{Location, NavSnapshot};
use crate::state::sources::{EjectStep, SourceId, SourceKind, Sources};
use crate::state::tab_drag::on_strip;
use crate::state::tabs::{Closed, TabId, Tabs};
use crate::state::view::ViewMode;
use crate::theme::Icon;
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
    /// A folder of this computer the tab opens when first shown (a restored session's tabs that
    /// were never shown yet); `nav` is empty until then.
    pending: Option<std::path::PathBuf>,
}

impl TabSnapshot {
    /// A tab that opens Home. Not the start folder: "Last location" may be on the disk that an
    /// eject is closing.
    fn home() -> Self {
        let folder = std::env::home_dir();
        #[cfg(feature = "test-driver")]
        let folder = crate::platform::test_pipe::start_folder_in(
            crate::platform::test_pipe::test_root(),
            folder,
        );
        Self {
            pending: folder,
            ..Self::default()
        }
    }

    /// Whether the tab shows one of the sources `ids`.
    fn shows(&self, ids: &[SourceId]) -> bool {
        self.nav
            .current()
            .is_some_and(|here| ids.contains(&here.source()))
    }

    /// The folder a drop on this tab's header goes into: none for a tab that shows search
    /// results or has not opened its folder yet.
    fn drop_folder(&self) -> Option<&Location> {
        if self.search.is_some() || self.pending.is_some() {
            return None;
        }
        self.nav.current()
    }

    /// A tab that opens `folder` when it is first shown.
    fn at(folder: std::path::PathBuf) -> Self {
        Self {
            pending: Some(folder),
            ..Self::default()
        }
    }

    /// The folder's name for the tab's title.
    fn title(&self) -> SharedString {
        match (&self.pending, self.nav.current()) {
            (Some(folder), None) => folder.file_name().map_or_else(
                || SharedString::from("New tab"),
                |name| SharedString::from(name.to_string_lossy().into_owned()),
            ),
            (_, here) => title_of(here),
        }
    }
}

/// The icon of a tab: the one the sidebar and the list use for the folder it shows. A source's
/// top is its drive or Home; deeper on the host, a known folder (Documents, Downloads, ...) or
/// Home itself. `None` is the plain folder glyph (the lookup knows no per-folder icons beyond
/// these).
fn icon_of(
    location: Option<&Location>,
    pending: Option<&std::path::Path>,
    sources: &Sources,
) -> Option<Icon> {
    let by_path = |path: &std::path::Path| {
        let text = path.display().to_string();
        if crate::state::pins::home()
            .is_some_and(|home| crate::state::pins::same(&home.display().to_string(), &text))
        {
            return Some(Icon::Home);
        }
        crate::state::pins::known_of(&text).map(crate::state::pins::Known::icon)
    };
    let Some(location) = location else {
        return pending.and_then(by_path);
    };
    let source = sources.source(location.source())?;
    if location.crumbs().len() <= 1 {
        // A host source's top is Home, a known folder, or a drive: its path says which.
        if let Some(root) = sources.host_root(location.source()) {
            if let Some(icon) = by_path(root) {
                return Some(icon);
            }
            return (root.parent().is_none()).then_some(Icon::DiskInternal);
        }
        return Some(match source.kind {
            SourceKind::WholeDisk { disk } => sources
                .disk(disk)
                .map_or(Icon::DiskInternal, crate::components::sidebar::disk_glyph),
            SourceKind::Host if source.label == "Home" => Icon::Home,
            _ => Icon::DiskInternal,
        });
    }
    let mut path = sources.host_root(location.source())?.to_path_buf();
    for crumb in location.crumbs().iter().skip(1) {
        path.push(crumb.name.as_ref());
    }
    by_path(&path)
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
            pending: None,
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
        if let (true, Some(folder)) = (empty, snapshot.pending.take()) {
            self.open_host_folder(folder, cx);
        } else if empty {
            self.show_start(None, cx);
        }
        if let Some(text) = snapshot.search.filter(|text| !text.is_empty()) {
            // The folder change above is told by an event, and a change of folder ends the
            // search: it starts once the event has been heard.
            let (workspace, tab) = (cx.entity(), self.tabs.active_id());
            cx.defer(move |cx| {
                workspace.update(cx, |workspace, cx| {
                    if workspace.tabs.active_id() == tab {
                        workspace.start_search(text.to_string(), cx);
                    }
                });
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

    /// A step of ejecting a disk (`state/sources/eject.rs`): the tabs on it are parked at Home
    /// while it goes, then closed, or put back if it stays.
    pub(super) fn eject_step(
        &mut self,
        step: &EjectStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            EjectStep::Started { disk, park, closed } => {
                // A preview reads the file it shows.
                self.close_quick_look(window, cx);
                self.forget_sources(closed, cx);
                self.park_tabs(disk, park, cx);
            }
            EjectStep::Forget(volumes) => self.forget_sources(volumes, cx),
            EjectStep::Ended {
                disk,
                ejected: true,
            } => self.close_parked_tabs(disk, window, cx),
            EjectStep::Ended {
                disk,
                ejected: false,
            } => self.unpark_tabs(disk, cx),
        }
    }

    /// Every history, and every cache that reads a source, lets the sources `gone` go.
    fn forget_sources(&mut self, gone: &[SourceId], cx: &mut Context<Self>) {
        if gone.is_empty() {
            return;
        }
        let keep = |id: SourceId| !gone.contains(&id);
        self.tabs.each_snapshot_mut(|tab| {
            let had = !tab.nav.is_empty();
            tab.nav.retain_sources(keep);
            if had && tab.nav.is_empty() {
                *tab = TabSnapshot::home();
            }
        });
        for (_, _, tab) in &mut self.parked {
            tab.nav.retain_sources(keep);
        }
        self.release_readers(gone, cx);
        self.navigation
            .update(cx, |navigation, cx| navigation.forget_sources(gone, cx));
        if self.navigation.read(cx).current().is_none() {
            self.restore_tab(TabSnapshot::home(), cx);
        }
        self.sync_tabs(cx);
    }

    /// Pictures and Properties windows of the sources `ids`, which read them.
    fn release_readers(&mut self, ids: &[SourceId], cx: &mut Context<Self>) {
        self.thumbnails.update(cx, |thumbnails, cx| {
            for id in ids {
                thumbnails.forget(*id, cx);
            }
        });
        crate::state::properties::PropertiesWindows::close_for(ids, cx);
    }

    /// Sends every tab that shows one of `park` to Home, remembering what it showed.
    fn park_tabs(&mut self, disk: &std::path::Path, park: &[SourceId], cx: &mut Context<Self>) {
        let active = self.tabs.active_id();
        let shown = self
            .navigation
            .read(cx)
            .current()
            .is_some_and(|here| park.contains(&here.source()));
        if shown {
            self.save_active_tab(cx);
        }
        let parked: Vec<(TabId, TabSnapshot)> = self
            .tabs
            .tabs()
            .iter()
            .filter(|tab| {
                if tab.id() == active {
                    shown
                } else {
                    tab.snapshot().shows(park)
                }
            })
            .map(|tab| (tab.id(), tab.snapshot().clone()))
            .collect();
        for (id, was) in parked {
            self.tabs.store(id, TabSnapshot::home());
            self.parked.push((disk.to_path_buf(), id, was));
        }
        if shown {
            self.restore_tab(TabSnapshot::home(), cx);
        }
        self.release_readers(park, cx);
        self.sync_tabs(cx);
    }

    /// Takes the tabs parked for `disk` that are still where parking put them: at Home. One the
    /// user has since taken elsewhere is theirs again.
    fn take_parked(&mut self, disk: &std::path::Path, cx: &gpui::App) -> Vec<(TabId, TabSnapshot)> {
        let (of_disk, others) = std::mem::take(&mut self.parked)
            .into_iter()
            .partition::<Vec<_>, _>(|(parked, _, _)| parked == disk);
        self.parked = others;
        let home = TabSnapshot::home().pending;
        of_disk
            .into_iter()
            .filter(|(_, id, _)| {
                let here = if *id == self.tabs.active_id() {
                    self.navigation.read(cx).current()
                } else {
                    let Some(tab) = self.tabs.get(*id) else {
                        return false;
                    };
                    tab.snapshot().nav.current()
                };
                here.is_none_or(|here| self.sources.read(cx).host_path_of(here) == home)
            })
            .map(|(_, id, was)| (id, was))
            .collect()
    }

    /// The disk stayed: its parked tabs show what they did.
    fn unpark_tabs(&mut self, disk: &std::path::Path, cx: &mut Context<Self>) {
        for (id, was) in self.take_parked(disk, cx) {
            if id == self.tabs.active_id() {
                self.restore_tab(was, cx);
            } else {
                self.tabs.store(id, was);
            }
        }
        self.sync_tabs(cx);
    }

    /// The disk went: its tabs close. A window with nothing else in it closes too if the user is
    /// in another one; the window in use keeps a tab at Home, so an eject never quits.
    fn close_parked_tabs(
        &mut self,
        disk: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parked: Vec<TabId> = self
            .take_parked(disk, cx)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        if parked.is_empty() {
            return;
        }
        if parked.len() == self.tabs.len()
            && self.mode != Mode::Picker
            && self.is_background_window(cx)
        {
            let guard = Rc::clone(&self.close_guard);
            guard(window, cx);
            return;
        }
        let active = self.tabs.active_id();
        // The active tab goes last: it is the one that stays when all of them were parked.
        for id in parked
            .iter()
            .copied()
            .filter(|id| *id != active)
            .chain(parked.contains(&active).then_some(active))
        {
            if self.tabs.len() > 1 {
                self.close_tab(id, window, cx);
            }
        }
        self.sync_tabs(cx);
    }

    /// Draws the strip again and saves where "Last location" reopens: after a change of tabs or
    /// of place. A change that moves nothing (a search, an index) only draws the strip.
    pub(super) fn sync_tabs(&mut self, cx: &mut Context<Self>) {
        self.draw_tabs(cx);
        self.save_session_tabs(cx);
    }

    /// Tells the strip what the tabs are: the active one by the folder shown, the others by
    /// their snapshots.
    pub(super) fn draw_tabs(&mut self, cx: &mut Context<Self>) {
        let active = self.tabs.active_id();
        let live = title_of(self.navigation.read(cx).current());
        let live_icon = icon_of(
            self.navigation.read(cx).current(),
            None,
            self.sources.read(cx),
        );
        // Search results are not a folder to drop into.
        let live_drop = self
            .navigation
            .read(cx)
            .current()
            .filter(|_| !self.search.read(cx).is_active())
            .map(|location| DropOn::of(location.source(), self.sources.read(cx)));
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
                icon: if tab.id() == active {
                    live_icon
                } else {
                    let snapshot = tab.snapshot();
                    icon_of(
                        snapshot.nav.current(),
                        snapshot.pending.as_deref(),
                        self.sources.read(cx),
                    )
                },
                drop: if tab.id() == active {
                    live_drop
                } else {
                    tab.snapshot()
                        .drop_folder()
                        .map(|location| DropOn::of(location.source(), self.sources.read(cx)))
                },
            })
            .collect();
        self.tab_strip
            .update(cx, |strip, cx| strip.set_items(items, cx));
    }

    /// The folder a drop on the header of tab `id` goes into, as the header was drawn.
    pub(super) fn drop_folder_of(&self, id: TabId, cx: &gpui::App) -> Option<Location> {
        if id == self.tabs.active_id() {
            return self
                .navigation
                .read(cx)
                .current()
                .filter(|_| !self.search.read(cx).is_active())
                .cloned();
        }
        self.tabs.get(id)?.snapshot().drop_folder().cloned()
    }

    /// Saves the views into the tab being left.
    pub(super) fn save_active_tab(&mut self, cx: &gpui::App) {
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
    pub fn step_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let to = self.tabs.neighbour(by);
        self.activate_tab(to, cx);
    }

    /// Ctrl+1 to Ctrl+8 (`Some(n)`, from 0) and Ctrl+9 (`None`, the last tab).
    pub fn go_to_tab(&mut self, n: Option<usize>, cx: &mut Context<Self>) {
        let id = match n {
            Some(n) if n < self.tabs.len() => self.tabs.nth(n),
            Some(_) => return,
            None => self.tabs.nth(self.tabs.len().saturating_sub(1)),
        };
        self.activate_tab(id, cx);
    }

    /// Ctrl+T.
    pub(super) fn new_tab_key(
        &mut self,
        _: &crate::keymap::workspace::NewTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_tab(cx);
    }

    /// Ctrl+W: the active tab, and the window with its last tab.
    pub(super) fn close_tab_key(
        &mut self,
        _: &crate::keymap::workspace::CloseTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.tabs.active_id();
        self.close_tab(id, window, cx);
    }

    /// Writes the host folder of every tab, and which one is shown, under `start.tabs`, for
    /// "Last location" to reopen. The first field is the shown tab's place among the folders
    /// written; a tab on a disk or in an archive has no host path and is left out.
    pub(super) fn save_session_tabs(&mut self, cx: &mut Context<Self>) {
        // Only the window in use saves: two windows each writing their own tabs never settle.
        // The file picker is a window of another program's dialog and leaves the app's alone.
        if crate::picker::active().is_some() || self.is_background_window(cx) {
            return;
        }
        let active = self.tabs.active_id();
        let live = self.navigation.read(cx).current().cloned();
        let sources = self.sources.read(cx);
        let mut paths = Vec::new();
        let mut shown = 0;
        for tab in self.tabs.tabs() {
            let here = if tab.id() == active {
                live.as_ref()
            } else {
                tab.snapshot().nav.current()
            };
            let Some(path) = here
                .and_then(|here| sources.host_path_of(here))
                .or_else(|| tab.snapshot().pending.clone())
                .and_then(|path| path.to_str().map(str::to_owned))
            else {
                continue;
            };
            // The settings file is one line per value and "|" splits it.
            if path.contains('|') {
                continue;
            }
            if tab.id() == active {
                shown = paths.len();
            }
            paths.push(path);
        }
        let value = (!paths.is_empty()).then(|| format!("{shown}|{}", paths.join("|")));
        let last = live
            .as_ref()
            .and_then(|here| sources.host_path_of(here))
            .and_then(|path| path.to_str().map(str::to_owned));
        let settings = crate::state::settings::Settings::get(cx);
        if settings.dynamic("start.tabs") != value.as_deref() {
            crate::state::settings::Settings::set_dynamic(cx, "start.tabs", value);
        }
        if let Some(last) = last
            && crate::state::settings::Settings::get(cx).dynamic("start.last") != Some(&last)
        {
            crate::state::settings::Settings::set_dynamic(cx, "start.last", Some(last));
        }
    }

    /// True while another main window is the one the user is in.
    pub(super) fn is_background_window(&self, cx: &gpui::App) -> bool {
        crate::views::aux_window::main_window(cx)
            .is_some_and(|active| Some(active) != self.main.map(Into::into))
    }

    /// A new window's start: "Last location" with no place handed over reopens the tabs the last
    /// window had; every other case is `show_start`.
    pub fn start_window(&mut self, here: Option<Location>, cx: &mut Context<Self>) {
        use crate::state::settings::Settings;
        let settings = Settings::get(cx);
        // Only the process's first window reopens the tabs; a window made later starts as usual.
        let first = crate::views::aux_window::main_windows(cx).len() <= 1;
        let saved = (first && here.is_none() && settings.choice_of("start_at") == "last_place")
            .then(|| settings.dynamic("start.tabs").map(str::to_owned))
            .flatten();
        let Some(saved) = saved else {
            self.show_start(here, cx);
            return;
        };
        let mut parts = saved.split('|');
        let shown: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let folders: Vec<std::path::PathBuf> = parts
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_dir())
            .collect();
        if folders.len() < 2 {
            self.show_start(here, cx);
            return;
        }
        // Opening a folder runs off the UI thread, so the tabs are not driven one by one: each
        // holds its folder and opens it when it is first shown.
        let want = shown.min(folders.len() - 1);
        let mut folders = folders.into_iter().map(TabSnapshot::at);
        self.tabs = Tabs::new(folders.next().unwrap_or_default());
        for snapshot in folders {
            self.tabs.open(snapshot);
        }
        let id = self.tabs.nth(want);
        self.tabs.activate(id);
        let snapshot = self.tabs.get(id).map(|tab| tab.snapshot().clone());
        if let Some(snapshot) = snapshot {
            self.restore_tab(snapshot, cx);
        }
        self.sync_tabs(cx);
    }

    /// The tab `id` out of this window, with what it shows; `None` when it is the only tab.
    pub(super) fn take_tab(&mut self, id: TabId, cx: &mut Context<Self>) -> Option<TabSnapshot> {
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
    pub(super) fn adopt_tab(&mut self, snapshot: TabSnapshot, at: usize, cx: &mut Context<Self>) {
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

    /// Shows the tab beside `id` when `id` is the one shown: it is being dragged away.
    pub(super) fn show_neighbour(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.tabs.active_id() != id {
            return;
        }
        if let Some(at) = self.tabs.position(id) {
            let beside = if at + 1 < self.tabs.len() {
                at + 1
            } else {
                at.saturating_sub(1)
            };
            let beside = self.tabs.nth(beside);
            self.activate_tab(beside, cx);
        }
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

    /// A drag ended away from the strip with nothing carried (see `tab_carry`: off Windows, or
    /// before the floating window had drawn). Over another window's strip the tab joins that
    /// window; otherwise it becomes a window under the pointer.
    fn drop_tab(
        &mut self,
        id: TabId,
        at: Point<Pixels>,
        grab: Point<Pixels>,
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
        // A window's only tab has a window already.
        if self.tabs.len() > 1 {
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
            TabRequest::Dragged(report) => self.carry_moved(report, window, cx),
            TabRequest::Cancelled(_) => self.carry_cancelled(cx),
            TabRequest::Drop { id, at, grab, torn } => {
                if !self.carry_dropped(id, window, cx) && torn {
                    self.drop_tab(id, at, grab, window, cx);
                }
            }
            TabRequest::Duplicate(id) => self.duplicate_tab(id, cx),
            TabRequest::ToNewWindow(id) => self.tab_to_window(id, None, cx),
            TabRequest::CloseOthers(id) => self.close_other_tabs(id, cx),
            TabRequest::CloseRight(id) => self.close_tabs_right(id, cx),
        }
    }
}
