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

//! Search state: per-source indexes, the build queue, the running query.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::{FileSystem, NodeId, VolumeIdentity};
use disk_atlas_lib::search::dict::Dictionaries;
use disk_atlas_lib::search::kind::KindSet;
use disk_atlas_lib::search::{
    BuildProgress, FileMeta, Hits, Index, MetaCache, MetaProgress, MetaQuery, MetaSource, Query,
    Refreshed, build, persist, refine, refresh_checked, terms,
};
use gpui::{App, Context, Entity, EventEmitter, SharedString, Subscription, Task};

pub use super::index_store::IndexState;
use super::index_store::{IndexEvent, IndexStore};
use super::listing::{Listing, ListingEvent, LoadState};
use super::navigation::{Location, Navigation, NavigationEvent};
use super::order::SortColumn;
use super::scoped_search::{ScopedSearch, ScopedState, build_scoped};
use super::search_tags::{Chip, SearchScope, Spec};
use super::settings::Settings;
use super::sources::{Source, SourceId, SourceKind, Sources};
use super::temp_file;
use super::visibility::Visibility;
use super::window_layout::WindowLayout;

/// How often the UI side reads a running build's entry count.
pub(super) const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Most saved indexes kept in the cache folder.
const MAX_SAVED: usize = 32;

/// Most bytes all saved indexes may take together.
const MAX_SAVED_BYTES: u64 = 2 << 30;

/// Memory the finished indexes of all places may hold together (`Index::heap_bytes`, X2 S1). Past
/// it the index searched longest ago, not the current place's, is dropped and built (or loaded)
/// again on its next search. 1.5 GiB (Julian, 2026-11-21) so the two large local drives indexed at
/// launch stay held together: C: 7.8M entries and X: 4.2M at about 78 B each is about 940 MB.
pub(super) const INDEX_BUDGET: usize = 1536 << 20;

/// What narrows a search besides its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filters {
    /// Where the search looks (Where menu): the folder shown when it began, its volume, or every
    /// disk. Kept by the window between searches.
    pub scope: SearchScope,
    /// The kinds to admit; empty admits any.
    pub kinds: KindSet,
    /// Data size in bytes.
    pub size: Option<RangeInclusive<u64>>,
    /// Modification time in Unix nanoseconds.
    pub modified: Option<RangeInclusive<i64>>,
    /// Also admit hidden entries. A view option, not a filter.
    pub include_hidden: bool,
    /// The tags shown as chips in the search field, in the order they were added. Kind, Size,
    /// Modified and Location chips are also reflected in the fields above; the rest are read
    /// from here by [`Filters::extensions`] and [`Filters::meta_query`].
    pub chips: Vec<Chip>,
}

impl Filters {
    /// True when a filter is set. The scope and `include_hidden` are not filters: the scope is
    /// kept between searches (X4 W5), so a kept "This folder" alone does not start a search.
    pub fn is_active(&self) -> bool {
        !self.kinds.is_empty()
            || self.size.is_some()
            || self.modified.is_some()
            || !self.chips.is_empty()
    }

    /// Adds a chip and applies it. The same tag twice is one; a tag of a single-valued group
    /// (Size, Modified, Location) replaces the chip of that group.
    pub fn add_chip(&mut self, chip: Chip) {
        if self.chips.iter().any(|c| c.same(&chip)) {
            return;
        }
        if chip.spec.single() {
            while let Some(at) = self.chips.iter().position(|c| c.same_group(&chip)) {
                self.remove_chip(at);
            }
        }
        match &chip.spec {
            Spec::Kind(class) => self.kinds = self.kinds.with(*class),
            Spec::Size(range) => self.size = Some(range.clone()),
            Spec::Modified(range) => self.modified = Some(range.clone()),
            Spec::Where(scope) => self.scope = *scope,
            _ => {}
        }
        self.chips.push(chip);
    }

    /// Removes chip `at` and undoes what it applied.
    pub fn remove_chip(&mut self, at: usize) {
        if at >= self.chips.len() {
            return;
        }
        match self.chips.remove(at).spec {
            Spec::Kind(class) => self.kinds = self.kinds.without(class),
            Spec::Size(_) => self.size = None,
            Spec::Modified(_) => self.modified = None,
            Spec::Where(_) => self.scope = SearchScope::Disk,
            _ => {}
        }
    }

    /// The extensions the chips ask for.
    pub fn extensions(&self) -> Vec<String> {
        self.chips
            .iter()
            .filter_map(|c| match &c.spec {
                Spec::Extension(e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    }

    /// The colour label the chips ask for, if any.
    pub fn label(&self) -> Option<u8> {
        self.chips.iter().find_map(|c| match c.spec {
            Spec::Label(colour) => Some(colour),
            _ => None,
        })
    }

    /// What the chips ask of file metadata (Created and the picture tags). Two Dimensions chips
    /// combine their widths and heights separately, so they are a little looser than "either".
    pub fn meta_query(&self) -> MetaQuery {
        let mut q = MetaQuery::default();
        for chip in &self.chips {
            match &chip.spec {
                Spec::Created(r) => q.created.push(r.clone()),
                Spec::Taken(r) => q.taken.push(r.clone()),
                Spec::Camera(t) => q.camera.push(t.clone()),
                Spec::Lens(t) => q.lens.push(t.clone()),
                Spec::Iso(r) => q.iso.push(r.clone()),
                Spec::Focal(r) => q.focal_x100.push(r.clone()),
                Spec::Dimensions { width, height } => {
                    if *width > 0 {
                        q.width.push(*width..=u32::MAX);
                    }
                    if *height > 0 {
                        q.height.push(*height..=u32::MAX);
                    }
                }
                Spec::Gps(g) => q.has_gps = Some(*g),
                _ => {}
            }
        }
        q
    }
}

/// What changed in [`Search`].
pub enum SearchEvent {
    /// The text, the filters, an index state or the results changed: the field and the footer
    /// redraw.
    Changed,
    /// An index was built or loaded: the folder sizes of the volume can be worked out from it.
    IndexReady {
        /// The source the index belongs to.
        source: SourceId,
        /// The index, finished.
        index: Arc<Index>,
    },
}

impl EventEmitter<SearchEvent> for Search {}

/// The search entity: one index per source, the build queue and the running query.
pub struct Search {
    store: Entity<IndexStore>,
    sources: Entity<Sources>,
    navigation: Entity<Navigation>,
    listing: Entity<Listing>,
    text: SharedString,
    filters: Filters,
    /// Bumped by every query and by every end of the search; results of an older one are dropped.
    generation: u64,
    /// Set when the running query is superseded.
    cancel: Arc<AtomicBool>,
    query_task: Option<Task<()>>,
    last: Option<LastSearch>,
    active: bool,
    /// The folder shown when the search began.
    origin: Option<Location>,
    /// `show_hidden` as last seen: a search starts with its Hidden items filter at this, and
    /// follows it when it changes.
    show_hidden: bool,
    /// Progress of the metadata read of the running query, while it runs.
    meta_progress: Option<Arc<MetaProgress>>,
    /// Redraws the field while the metadata read runs.
    progress_task: Option<Task<()>>,
    /// Why the results are what they are, for the field (tags that cannot apply here).
    notice: Option<SharedString>,
    /// The small index of the folder searched, while its source's index is not ready.
    scoped: Option<ScopedSearch>,
    /// Counts the walks of `scoped`, so a finished one is told from one of a scope since dropped.
    scoped_serial: u64,
    /// The folder whose hits stand in for a "This volume" search while the volume's index is
    /// not ready (the field says so).
    partial: Option<SharedString>,
    /// What an All disks search found on the other disks (their names and counts), for a line in
    /// the field: the list shows the hits of the disk the window is on.
    elsewhere: Option<SharedString>,
    /// Set when the query over the other disks is superseded.
    elsewhere_cancel: Arc<AtomicBool>,
    elsewhere_generation: u64,
    elsewhere_task: Option<Task<()>>,
    /// The window's layout, whose hidden-items switch the filter follows (Y2 L1).
    layout: Option<Entity<WindowLayout>>,
    _subscriptions: Vec<Subscription>,
}

/// The last query and its hits, kept so the next keystroke can narrow them.
struct LastSearch {
    index: Arc<Index>,
    query: Query,
    hits: Arc<Hits>,
}

impl Search {
    /// Creates the entity; the indexes live in `store`, shared with the other windows.
    pub fn new(
        store: Entity<IndexStore>,
        sources: Entity<Sources>,
        navigation: Entity<Navigation>,
        listing: Entity<Listing>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.subscribe(&store, |this, _store, event: &IndexEvent, cx| match event {
                IndexEvent::Changed => cx.emit(SearchEvent::Changed),
                IndexEvent::Ready { source, index } => cx.emit(SearchEvent::IndexReady {
                    source: *source,
                    index: Arc::clone(index),
                }),
                IndexEvent::Dropped(dropped) => {
                    if this
                        .last
                        .as_ref()
                        .is_some_and(|last| last.index.shares(dropped))
                    {
                        this.last = None;
                    }
                }
                IndexEvent::Finished(source) => {
                    if !this.active {
                        return;
                    }
                    if this.current_source(cx) == Some(*source) {
                        this.run_query(cx);
                    } else if this.filters.scope == SearchScope::AllDisks {
                        // Another disk's index arrived: its hits join the line in the field.
                        this.run_elsewhere(cx);
                    }
                }
            }),
            cx.subscribe(
                &listing,
                |this, _listing, event: &ListingEvent, cx| match event {
                    // A navigation ended the search; the listing has already left the results.
                    ListingEvent::ResultsDropped => this.end(cx),
                    ListingEvent::CursorMoved => {}
                    // The base the next keystroke narrows from loses them too, so a deleted
                    // file does not come back before the index has caught up.
                    ListingEvent::HitsDeleted(gone) => {
                        if let Some(last) = this.last.as_mut() {
                            let gone: std::collections::HashSet<u32> =
                                gone.iter().copied().collect();
                            let keep: Vec<u32> = last
                                .hits
                                .by_entry()
                                .iter()
                                .copied()
                                .filter(|entry| !gone.contains(entry))
                                .collect();
                            last.hits = Arc::new(last.hits.retain(&keep));
                        }
                    }
                },
            ),
            // The first listing goes first: a build held back for it starts when it is done.
            cx.observe(&listing, |this, _listing, cx| this.report(cx)),
            cx.observe_global::<Settings>(|this, cx| this.follow_show_hidden(cx)),
            cx.subscribe(
                &navigation,
                |this, _navigation, event: &NavigationEvent, cx| match event {
                    NavigationEvent::Changed { .. } => this.navigated(cx),
                },
            ),
            // The store forgets this window when it closes.
            {
                let (store, id) = (store.clone(), cx.entity_id());
                cx.on_release(move |_, cx| {
                    store.update(cx, |store, cx| store.forget_window(id, cx))
                })
            },
        ];
        let search = Self {
            store,
            sources,
            navigation,
            listing,
            text: SharedString::default(),
            filters: Filters::default(),
            generation: 0,
            cancel: Arc::default(),
            query_task: None,
            last: None,
            active: false,
            origin: None,
            show_hidden: Visibility::current(cx).show_hidden,
            meta_progress: None,
            progress_task: None,
            notice: None,
            scoped: None,
            scoped_serial: 0,
            partial: None,
            elsewhere: None,
            elsewhere_cancel: Arc::default(),
            elsewhere_generation: 0,
            elsewhere_task: None,
            layout: None,
            _subscriptions: subscriptions,
        };
        search.report(cx);
        search
    }

    /// Tells the store where this window is, so its place is indexed first and builds wait for
    /// the first listing.
    fn report(&self, cx: &mut Context<Self>) {
        let current = self.current_source(cx);
        let listing = self.listing.read(cx);
        let loading = listing.state() == &LoadState::Loading;
        let by_size_or_date = listing.in_results()
            && matches!(
                listing.sort().column,
                SortColumn::Size | SortColumn::Modified
            );
        let (id, active) = (cx.entity_id(), self.active);
        self.store.update(cx, |store, cx| {
            store.report(id, current, loading, active, cx);
            if let Some(source) = current.filter(|_| by_size_or_date) {
                store.need_sizes(source, cx);
            }
        });
    }

    /// A search by size or date of `source` needs an index that holds them.
    fn want_sizes(&self, source: SourceId, cx: &mut Context<Self>) {
        if self.filters.size.is_some() || self.filters.modified.is_some() {
            self.store
                .update(cx, |store, cx| store.need_sizes(source, cx));
        }
    }

    /// What the field can suggest (X4 W6): the values the scope's volumes hold. This folder and
    /// This disk use the current volume's; All disks the union of every disk's. A volume whose
    /// dictionaries are not ready contributes nothing.
    pub fn dictionaries(&self, cx: &App) -> Vec<Arc<Dictionaries>> {
        let sources: Vec<SourceId> = match self.filters.scope {
            SearchScope::AllDisks => self.disk_sources(cx),
            SearchScope::Folder | SearchScope::Disk => {
                self.current_source(cx).into_iter().collect()
            }
        };
        self.store.read(cx).dictionaries(&sources)
    }

    /// The sources an All disks search covers (X4 W5): every local drive of this computer and
    /// every volume of a disk or image open in the app, not phones, network locations, archives,
    /// snapshots or the partitions the computer itself needs.
    fn disk_sources(&self, cx: &App) -> Vec<SourceId> {
        let sources = self.sources.read(cx);
        sources
            .items()
            .iter()
            .filter(|source| {
                indexable(source)
                    && source.snapshot.is_none()
                    && source.system.is_none()
                    && match source.kind {
                        SourceKind::Volume { .. } => true,
                        SourceKind::Host => sources.is_local_drive(source.id),
                        _ => false,
                    }
            })
            .map(|source| source.id)
            .collect()
    }

    /// Asks the store to index every disk an All disks search covers that has no index yet.
    fn want_scope(&mut self, cx: &mut Context<Self>) {
        if self.filters.scope != SearchScope::AllDisks {
            return;
        }
        let missing: Vec<SourceId> = {
            let store = self.store.read(cx);
            self.disk_sources(cx)
                .into_iter()
                .filter(|id| matches!(store.state(*id), None | Some(IndexState::Absent)))
                .collect()
        };
        for id in missing {
            self.store.update(cx, |store, cx| store.want(id, cx));
        }
    }

    /// Starts a search (Ctrl+F): remembers the folder shown, makes sure the current source gets
    /// an index soon, and runs the query if one is already set.
    pub fn activate(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            self.active = true;
            self.filters.include_hidden = self.show_hidden;
            self.origin = self.navigation.read(cx).current().cloned();
        }
        // The store hears of the search first: a build it held back for the listing may start.
        self.report(cx);
        if let Some(source) = self.current_source(cx) {
            self.store.update(cx, |store, cx| store.want(source, cx));
        }
        self.want_scope(cx);
        cx.emit(SearchEvent::Changed);
        self.run_query(cx);
    }

    /// Follows `layout`'s hidden-items switch instead of the settings'.
    pub fn follow_layout(&mut self, layout: Entity<WindowLayout>, cx: &mut Context<Self>) {
        self._subscriptions
            .push(cx.observe(&layout, |this, _, cx| this.follow_show_hidden(cx)));
        self.layout = Some(layout);
        self.follow_show_hidden(cx);
    }

    /// The `show_hidden` setting changed: the Hidden items filter of a search under way follows it.
    fn follow_show_hidden(&mut self, cx: &mut Context<Self>) {
        let now = match &self.layout {
            Some(layout) => layout.read(cx).visibility().show_hidden,
            None => Visibility::current(cx).show_hidden,
        };
        if now == self.show_hidden {
            return;
        }
        self.show_hidden = now;
        if self.active {
            let filters = Filters {
                include_hidden: now,
                ..self.filters.clone()
            };
            self.set_filters(filters, cx);
        }
    }

    /// Ends the search and shows the folder again.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.reset();
        self.report(cx);
        self.listing
            .update(cx, |listing, cx| listing.leave_results(cx));
        cx.emit(SearchEvent::Changed);
    }

    /// True while a search is under way.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// `(done, total)` of the file metadata read of the running query; `None` when none runs.
    pub fn meta_progress(&self) -> Option<(usize, usize)> {
        use std::sync::atomic::Ordering::Relaxed;
        let progress = self.meta_progress.as_ref()?;
        Some((progress.done.load(Relaxed), progress.total.load(Relaxed)))
    }

    /// A line for the field about why the results are what they are, when there is one.
    pub fn notice(&self) -> Option<&SharedString> {
        self.notice.as_ref().or(self.elsewhere.as_ref())
    }

    /// The folder a "This volume" search shows the hits of for now, while the volume's index
    /// is built: the hits are that folder's, not yet the whole volume's.
    pub fn partial(&self) -> Option<&SharedString> {
        self.partial.as_ref()
    }

    /// The text typed in the search field.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// Sets the text and runs the query.
    pub fn set_text(&mut self, text: SharedString, cx: &mut Context<Self>) {
        if self.text == text {
            return;
        }
        self.text = text;
        cx.emit(SearchEvent::Changed);
        self.run_query(cx);
    }

    /// The filters set.
    pub fn filters(&self) -> &Filters {
        &self.filters
    }

    /// Sets the filters and runs the query.
    pub fn set_filters(&mut self, filters: Filters, cx: &mut Context<Self>) {
        if self.filters == filters {
            return;
        }
        let widened = self.filters.scope != filters.scope;
        self.filters = filters;
        cx.emit(SearchEvent::Changed);
        if widened {
            self.want_scope(cx);
        }
        self.run_query(cx);
    }

    /// Clears every filter. `include_hidden` is a view option and stays as it is.
    pub fn clear_filters(&mut self, cx: &mut Context<Self>) {
        let cleared = Filters {
            include_hidden: self.filters.include_hidden,
            scope: self.filters.scope,
            ..Filters::default()
        };
        self.set_filters(cleared, cx);
    }

    /// Where the index of `source` stands. `None` for a source that is not indexed (and for a
    /// host source nobody searched yet).
    pub fn index_state<'a>(&self, source: SourceId, cx: &'a App) -> Option<&'a IndexState> {
        self.store.read(cx).state(source)
    }

    /// The entry count of the saved index being loaded for the current source (X8 B3).
    pub fn loading_saved(&self, cx: &App) -> Option<u64> {
        let source = self.current_source(cx)?;
        self.store.read(cx).loading_saved(source)
    }

    /// True while the current source's ready index is a saved one being brought up to date.
    pub fn catching_up(&self, cx: &App) -> bool {
        self.current_source(cx)
            .is_some_and(|source| self.store.read(cx).catching_up(source))
    }

    /// How far the build of `source`'s index is (0 to 0.99), when its total is known.
    pub fn index_progress(&self, source: SourceId, cx: &App) -> Option<f32> {
        self.store.read(cx).progress(source)
    }

    /// The finished index of `source`, shared; `None` until it is ready.
    pub fn index(&self, source: SourceId, cx: &App) -> Option<Arc<Index>> {
        self.store.read(cx).ready(source)
    }

    /// [`Self::index_state`] for the source `Navigation` shows.
    pub fn current_index_state<'a>(&self, cx: &'a App) -> Option<&'a IndexState> {
        let source = self.current_source(cx)?;
        self.store.read(cx).state(source)
    }

    fn current_source(&self, cx: &App) -> Option<SourceId> {
        self.navigation
            .read(cx)
            .current()
            .map(|location| location.source())
    }

    /// Ends the search without touching the listing: the caller knows it already left.
    fn end(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        self.reset();
        self.report(cx);
        cx.emit(SearchEvent::Changed);
    }

    /// Drops the query, the text and the filters and goes inactive.
    fn reset(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.generation += 1;
        self.query_task = None;
        self.meta_progress = None;
        self.notice = None;
        self.text = SharedString::default();
        // Where to look stays as the user left it.
        self.filters = Filters {
            scope: self.filters.scope,
            ..Filters::default()
        };
        self.stop_elsewhere();
        self.active = false;
        self.last = None;
        self.origin = None;
        self.scoped = None;
        self.partial = None;
    }

    /// The user moved: a search under way is over, and the source shown now gets its turn.
    fn navigated(&mut self, cx: &mut Context<Self>) {
        self.end(cx);
        self.report(cx);
    }

    /// The storage bar's "Calculate sizes": queues the index of `source` and moves it to the
    /// front, without starting a search.
    pub fn calculate_sizes(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.want(source, cx));
    }

    /// Builds the index of `source` again: its volume changed under the old one. The old index
    /// and its saved copy (which no longer matches the volume's identity) are not used.
    pub fn rebuild(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.last = None;
        self.store.update(cx, |store, cx| store.rebuild(source, cx));
    }

    /// Runs the query for the text and filters set, in place of the one under way.
    fn run_query(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        if terms(&self.text).is_empty() && !self.filters.is_active() {
            self.cancel.store(true, Ordering::Relaxed);
            self.cancel = Arc::default();
            self.generation += 1;
            self.query_task = None;
            self.meta_progress = None;
            self.notice = None;
            self.partial = None;
            self.stop_elsewhere();
            self.listing
                .update(cx, |listing, cx| listing.leave_results(cx));
            return;
        }
        self.run_elsewhere(cx);
        let Some(source) = self.current_source(cx) else {
            return;
        };
        self.want_sizes(source, cx);
        let (index, from_folder) = if let Some(index) = self.store.read(cx).ready(source) {
            // The full index covers the folder: the small one is not needed any more.
            self.scoped = None;
            self.store.update(cx, |store, _| store.touch(source));
            (index, false)
        } else if let Some(index) = self.scoped_index(source, cx) {
            (index, true)
        } else {
            // It runs when the index (or the walk of the folder) arrives.
            return;
        };

        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        self.generation += 1;
        let generation = self.generation;

        let text = self.text.clone();
        let filters = self.filters.clone();
        // An index over a host folder has scan-local ids, so its folder is found by name.
        let host = self
            .sources
            .read(cx)
            .source(source)
            .is_some_and(|source| matches!(source.kind, SourceKind::Host));
        // The folder's own index also holds the folders above it: a "This volume" search of it
        // keeps to the folder, so those are not shown as hits.
        let origin = if filters.scope == SearchScope::Folder || from_folder {
            self.origin
                .as_ref()
                .filter(|origin| origin.source() == source)
                .map(|origin| Scope::of(origin, host))
        } else {
            None
        };
        self.partial = (from_folder && filters.scope != SearchScope::Folder)
            .then(|| {
                self.origin
                    .as_ref()
                    .and_then(|origin| origin.crumbs().last())
                    .map(|crumb| crumb.name.clone())
            })
            .flatten();
        let last = self
            .last
            .as_ref()
            .filter(|last| Arc::ptr_eq(&last.index, &index))
            .map(|last| (last.query.clone(), Arc::clone(&last.hits)));

        // Created and the picture tags are read from the files, after the scan.
        let meta = filters.meta_query();
        let label = filters.label();
        let host_root = if host {
            self.sources
                .read(cx)
                .host_root(source)
                .map(Path::to_path_buf)
        } else {
            None
        };
        let progress = Arc::new(MetaProgress::default());
        self.meta_progress = (!meta.is_empty()).then(|| Arc::clone(&progress));
        self.notice = ((!meta.is_empty() || label.is_some()) && host_root.is_none())
            .then(|| "Not available inside disks".into());
        let cache = self.store.read(cx).meta();
        self.progress_task = (!meta.is_empty()).then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(PROGRESS_INTERVAL).await;
                    let go = this
                        .update(cx, |this, cx| {
                            if this.generation != generation || this.meta_progress.is_none() {
                                return false;
                            }
                            cx.emit(SearchEvent::Changed);
                            true
                        })
                        .unwrap_or(false);
                    if !go {
                        break;
                    }
                }
            })
        });

        self.query_task = Some(cx.spawn(async move |this, cx| {
            let search_index = Arc::clone(&index);
            let found = cx
                .background_executor()
                .spawn(async move {
                    // A scope that is not in the index gives no hits.
                    let scope = match origin {
                        Some(scope) => Some(scope.entry(&search_index)),
                        // A view of a drive's index holds the rest of the drive too: keep to
                        // its folder.
                        None => (search_index.view_root() != 0).then(|| search_index.view_root()),
                    };
                    let query = make_query(&text, &filters, scope);
                    let previous = last.as_ref().map(|(query, hits)| (query, hits.as_ref()));
                    let raw = search_index.search(&query, previous, &cancel)?;
                    let label_root = host_root.clone();
                    let mut grew = false;
                    let mut shown = if meta.is_empty() {
                        None
                    } else {
                        let (kept, added) = refine_hits(
                            &search_index,
                            &raw,
                            &meta,
                            host_root,
                            &cache,
                            &cancel,
                            &progress,
                        )?;
                        grew = added;
                        Some(kept)
                    };
                    if let Some(colour) = label {
                        let base = shown.as_ref().unwrap_or(&raw);
                        shown = Some(label_hits(&search_index, base, colour, label_root));
                    }
                    Some((query, raw, shown, grew))
                })
                .await;
            let Some((query, hits, shown, grew)) = found else {
                return;
            };
            this.update(cx, |this, cx| {
                if grew {
                    // Files were read: this volume's picture values for the field change.
                    this.store
                        .update(cx, |store, cx| store.refresh_pictures(source, cx));
                }
                this.apply_hits(generation, index, query, hits, shown, cx)
            })
            .ok();
        }));
    }

    /// The small index of the folder a search started in, for when the index of its source is
    /// not ready (X3 Z1): the folder is walked on its own, once, and each keystroke searches that
    /// index. A "This volume" search shows those hits until the volume's index arrives and
    /// replaces them. `None` when this search is not one of those (the caller waits for the full
    /// index), or while the walk runs: the query runs again when it ends.
    fn scoped_index(&mut self, source: SourceId, cx: &mut Context<Self>) -> Option<Arc<Index>> {
        let Some((folder, root_name, names)) = self.scoped_target(source, cx) else {
            self.scoped = None;
            return None;
        };
        if let Some(scoped) = self
            .scoped
            .as_ref()
            .filter(|scoped| scoped.source == source && scoped.folder == folder)
        {
            if let ScopedState::Ready(index) = &scoped.state {
                return Some(Arc::clone(index));
            }
            self.hold_results();
            return None;
        }
        self.scoped_serial += 1;
        let serial = self.scoped_serial;
        let cancel = Arc::new(AtomicBool::new(false));
        // A folder on a share or an optical drive can hang inside the walk: it stops waiting
        // after a while instead of holding a worker for ever (Y5 S2b).
        let hang_prone = self.sources.read(cx).is_hang_prone(source);
        let mut scoped = ScopedSearch::new(source, folder.clone(), serial, Arc::clone(&cancel));
        scoped._task = Some(cx.spawn(async move |this, cx| {
            let built = cx
                .background_executor()
                .spawn(
                    async move { build_scoped(&folder, &root_name, &names, &cancel, hang_prone) },
                )
                .await;
            this.update(cx, |this, cx| this.scoped_walked(serial, built, cx))
                .ok();
        }));
        // Replacing the old one stops its walk.
        self.scoped = Some(scoped);
        self.hold_results();
        None
    }

    /// The folder (on this computer), the root's name and the folder names down from the root,
    /// when this is a search started in a host folder below its source's root.
    fn scoped_target(&self, source: SourceId, cx: &App) -> Option<(PathBuf, String, Vec<String>)> {
        let origin = self
            .origin
            .as_ref()
            .filter(|origin| origin.source() == source)?;
        let sources = self.sources.read(cx);
        let item = sources.source(source)?;
        if !matches!(item.kind, SourceKind::Host) || origin.crumbs().len() < 2 {
            return None;
        }
        let folder = sources.host_path_of(origin)?;
        let Scope::Names(names) = Scope::of(origin, true) else {
            return None;
        };
        Some((folder, item.label.to_string(), names))
    }

    /// Stops the query over the other disks and forgets what it found.
    fn stop_elsewhere(&mut self) {
        self.elsewhere_cancel.store(true, Ordering::Relaxed);
        self.elsewhere_cancel = Arc::default();
        self.elsewhere_generation += 1;
        self.elsewhere_task = None;
        self.elsewhere = None;
    }

    /// All disks (X4 W5): runs the query on every other disk whose index is ready, on the
    /// background executor (one after the other, checking `cancel` between them), and puts how
    /// many hits each has in the line the field shows. The list shows the hits of the disk the
    /// window is on; the disks still indexing are named too. Nothing happens for the other scopes.
    fn run_elsewhere(&mut self, cx: &mut Context<Self>) {
        if self.filters.scope != SearchScope::AllDisks {
            if self.elsewhere.is_some() || self.elsewhere_task.is_some() {
                self.stop_elsewhere();
            }
            return;
        }
        // Keeps `elsewhere` shown until the new answer lands: the line does not flicker.
        self.elsewhere_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.elsewhere_cancel = Arc::clone(&cancel);
        self.elsewhere_generation += 1;
        let generation = self.elsewhere_generation;
        self.want_scope(cx);

        // The disk the window is on is the list's own (a folder of a drive means the drive).
        let here = self.current_source(cx).map(|source| {
            self.sources
                .read(cx)
                .covering_drive(source)
                .map_or(source, |(drive, _)| drive)
        });
        let mut ready: Vec<(SourceId, SharedString, Arc<Index>, Option<PathBuf>)> = Vec::new();
        let mut pending: Vec<SharedString> = Vec::new();
        for id in self.disk_sources(cx) {
            self.want_sizes(id, cx);
        }
        {
            let store = self.store.read(cx);
            let sources = self.sources.read(cx);
            for id in self.disk_sources(cx) {
                if Some(id) == here {
                    continue;
                }
                let Some(label) = sources.source(id).map(|source| source.label.clone()) else {
                    continue;
                };
                match store.ready(id) {
                    Some(index) => {
                        let root = sources.host_root(id).map(Path::to_path_buf);
                        ready.push((id, label, index, root));
                    }
                    None if !matches!(store.state(id), Some(IndexState::Failed(_))) => {
                        pending.push(label);
                    }
                    None => {}
                }
            }
        }
        for (id, ..) in &ready {
            self.store.update(cx, |store, _| store.touch(*id));
        }
        let (text, filters) = (self.text.clone(), self.filters.clone());
        let meta = filters.meta_query();
        let label = filters.label();
        let cache = self.store.read(cx).meta();
        self.elsewhere_task = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let progress = MetaProgress::default();
                    let mut counts: Vec<(SourceId, SharedString, usize, bool)> = Vec::new();
                    for (id, name, index, root) in ready {
                        if cancel.load(Ordering::Relaxed) {
                            return None;
                        }
                        // A view of a drive's index holds the rest of the drive too.
                        let scope = (index.view_root() != 0).then(|| index.view_root());
                        let query = make_query(&text, &filters, scope);
                        let raw = index.search(&query, None, &cancel)?;
                        let label_root = root.clone();
                        let mut grew = false;
                        let mut shown = if meta.is_empty() {
                            None
                        } else {
                            let (kept, added) =
                                refine_hits(&index, &raw, &meta, root, &cache, &cancel, &progress)?;
                            grew = added;
                            Some(kept)
                        };
                        if let Some(colour) = label {
                            let base = shown.as_ref().unwrap_or(&raw);
                            shown = Some(label_hits(&index, base, colour, label_root));
                        }
                        let count = shown.as_ref().unwrap_or(&raw).len();
                        counts.push((id, name, count, grew));
                    }
                    Some(counts)
                })
                .await;
            let Some(counts) = found else {
                return;
            };
            this.update(cx, |this, cx| {
                this.elsewhere_found(generation, counts, pending, cx);
            })
            .ok();
        }));
    }

    /// The other disks' hit counts of the query of `generation` are in.
    fn elsewhere_found(
        &mut self,
        generation: u64,
        counts: Vec<(SourceId, SharedString, usize, bool)>,
        pending: Vec<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.elsewhere_generation || !self.active {
            return;
        }
        for (id, _, _, grew) in &counts {
            if *grew {
                self.store
                    .update(cx, |store, cx| store.refresh_pictures(*id, cx));
            }
        }
        let with_hits: Vec<String> = counts
            .iter()
            .filter(|(_, _, count, _)| *count > 0)
            .map(|(_, name, count, _)| format!("{name} {count}"))
            .collect();
        let mut lines: Vec<String> = Vec::new();
        if !with_hits.is_empty() {
            lines.push(format!("Also on other disks: {}", with_hits.join(", ")));
        }
        if !pending.is_empty() {
            let names: Vec<&str> = pending.iter().map(SharedString::as_ref).collect();
            lines.push(format!("Still indexing {}", names.join(", ")));
        }
        self.elsewhere = (!lines.is_empty()).then(|| lines.join(". ").into());
        cx.emit(SearchEvent::Changed);
    }

    /// Stops the query under way and drops its result: there is nothing to search yet.
    fn hold_results(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.generation += 1;
        self.query_task = None;
    }

    /// The walk of the folder of `serial` ended: the query runs again on its index.
    fn scoped_walked(
        &mut self,
        serial: u64,
        built: Result<Option<Index>, Error>,
        cx: &mut Context<Self>,
    ) {
        let Some(scoped) = self
            .scoped
            .as_mut()
            .filter(|scoped| scoped.serial == serial)
        else {
            return;
        };
        match built {
            Ok(Some(index)) => {
                scoped.state = ScopedState::Ready(Arc::new(index));
                self.run_query(cx);
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "the folder could not be searched");
                scoped.state = ScopedState::Failed;
            }
        }
    }

    /// Hands the hits of the query of `generation` to the listing; older ones are dropped. `hits`
    /// are what the scan found (the base the next keystroke narrows); `shown` are those the
    /// metadata tags kept, when there are any.
    fn apply_hits(
        &mut self,
        generation: u64,
        index: Arc<Index>,
        query: Query,
        hits: Hits,
        shown: Option<Hits>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation || !self.active {
            return;
        }
        self.meta_progress = None;
        let hits = Arc::new(hits);
        let shown_terms: Arc<[String]> = Arc::from(terms(&self.text));
        self.last = Some(LastSearch {
            index: Arc::clone(&index),
            query,
            hits: Arc::clone(&hits),
        });
        let shown = shown.map_or(hits, Arc::new);
        self.listing.update(cx, |listing, cx| {
            listing.show_results(index, shown, shown_terms, cx)
        });
        cx.emit(SearchEvent::Changed);
    }
}

/// The file the saved metadata cache is in, under `<cache>/meta`.
pub(super) const META_FILE: &str = "files.meta";

/// The most bytes of a picture read for its details.
const META_HEAD: u64 = 1 << 20;

/// Reads the files of a host index for [`refine`], and names them for the picture dictionaries.
pub(super) struct HostMeta {
    pub(super) index: Arc<Index>,
    pub(super) root: PathBuf,
}

impl HostMeta {
    /// The host path of `entry`: the root of the source, the folders down from the index root
    /// (which is the source root itself), then the name. `None` for a chain that is too deep.
    fn file(&self, entry: u32) -> Option<PathBuf> {
        if entry == 0 || entry >= self.index.len() {
            return None;
        }
        // A view of a drive's index is rooted at a folder: the chain ends there, not at the
        // drive's root (the source's root is that folder).
        let top = self.index.view_root();
        let mut names = vec![self.index.name(entry)];
        let mut at = entry;
        for _ in 0..4096 {
            let parent = self.index.parent(at)?;
            if parent == top {
                let mut path = self.root.clone();
                path.extend(names.iter().rev());
                return Some(path);
            }
            if parent == at {
                // The index's own root, outside the view.
                return None;
            }
            names.push(self.index.name(parent));
            at = parent;
        }
        None
    }
}

impl MetaSource for HostMeta {
    fn path(&self, entry: u32) -> Option<String> {
        Some(self.file(entry)?.to_string_lossy().into_owned())
    }

    fn read(&self, entry: u32) -> Option<FileMeta> {
        use std::io::Read as _;
        let path = self.file(entry)?;
        let md = fs::metadata(&path).ok()?;
        let created = md
            .created()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_nanos()).ok());
        let mut meta = FileMeta::default();
        if self.index.kind_class(entry) == disk_atlas_lib::search::kind::KindClass::Image
            && !online_only(&md)
        {
            let mut bytes = Vec::new();
            File::open(&path)
                .ok()?
                .take(META_HEAD)
                .read_to_end(&mut bytes)
                .ok()?;
            if let Some(md) = crate::preview::exif::parse(&bytes) {
                meta = super::picture_meta::from_exif(&md);
            }
        }
        meta.created = created;
        Some(meta)
    }
}

/// True for a file whose data is not on this computer (a OneDrive or iCloud placeholder):
/// reading it would download it, so its picture details are left unread.
fn online_only(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        // OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS.
        const ONLINE_ONLY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
        md.file_attributes() & ONLINE_ONLY != 0
    }
    #[cfg(not(windows))]
    {
        let _ = md;
        false
    }
}

/// `raw` narrowed by the metadata tags, in the same order; `None` when `cancel` was set. Inside
/// a disk (`root` is `None`) nothing can be read, so nothing passes. Loads the cache on first
/// use and saves it when this read added to it.
fn refine_hits(
    index: &Arc<Index>,
    raw: &Hits,
    meta: &MetaQuery,
    root: Option<PathBuf>,
    cache: &Mutex<Option<MetaCache>>,
    cancel: &AtomicBool,
    progress: &MetaProgress,
) -> Option<(Hits, bool)> {
    let Some(root) = root else {
        return Some((raw.retain(&[]), false));
    };
    let source = HostMeta {
        index: Arc::clone(index),
        root,
    };
    let file = cache_sibling("meta").map(|dir| (dir.join(META_FILE), dir));
    let mut guard = cache.lock().ok()?;
    let cache = guard.get_or_insert_with(|| {
        file.as_ref()
            .and_then(|(path, _)| load_meta(path))
            .unwrap_or_default()
    });
    let before = cache.len();
    let kept = refine(
        index,
        &raw.entries_in_order(),
        meta,
        cache,
        &source,
        cancel,
        progress,
    );
    if cache.len() != before
        && let Some((path, dir)) = &file
        && let Err(error) = save_meta(dir, path, cache)
    {
        tracing::warn!(%error, "saving the file metadata cache failed");
    }
    let grew = cache.len() != before;
    let mut keep = kept?;
    keep.sort_unstable();
    Some((raw.retain(&keep), grew))
}

/// The hits that carry the colour label `colour` (host indexes only; a disk has no labels).
fn label_hits(index: &Arc<Index>, hits: &Hits, colour: u8, root: Option<PathBuf>) -> Hits {
    let Some(root) = root else {
        return hits.retain(&[]);
    };
    let source = HostMeta {
        index: Arc::clone(index),
        root,
    };
    let mut keep: Vec<u32> = hits
        .entries_in_order()
        .iter()
        .copied()
        .filter(|&entry| {
            source
                .file(entry)
                .is_some_and(|path| super::labels::matches(&path, colour))
        })
        .collect();
    keep.sort_unstable();
    hits.retain(&keep)
}

/// The saved metadata cache at `path`; `None` when it is missing, from another version or bad.
pub(super) fn load_meta(path: &Path) -> Option<MetaCache> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    MetaCache::load(&mut BufReader::new(file), len)
        .ok()
        .flatten()
}

/// Writes the metadata cache through a temporary file and a rename, inside the cache folder.
fn save_meta(dir: &Path, path: &Path, cache: &MetaCache) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let temp = temp_file::beside(path);
    let written = (|| {
        let mut out = BufWriter::new(File::create(&temp)?);
        cache
            .save(&mut out)
            .map_err(|error| io::Error::other(error.to_string()))?;
        out.flush()?;
        drop(out);
        fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// The folder a "This folder" search is limited to, before it is found in an index.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scope {
    /// A folder of a volume, whose index holds the volume's own ids.
    Node(NodeId),
    /// A folder of the host, by the names from the root down (the root's own name left out):
    /// the index holds scan-local ids that mean nothing outside it.
    Names(Vec<String>),
}

/// The entry number that stands for a scope no index entry matches: no hits.
const NO_SCOPE: u32 = u32::MAX;

impl Scope {
    /// The scope of the folder `origin`; `host` is true when its source is the host.
    fn of(origin: &Location, host: bool) -> Self {
        if host {
            Self::Names(
                origin
                    .crumbs()
                    .iter()
                    .skip(1)
                    .map(|crumb| crumb.name.to_string())
                    .collect(),
            )
        } else {
            Self::Node(origin.node())
        }
    }

    /// The entry of `index` this scope names; [`NO_SCOPE`] (no hits) when the folder is not in
    /// the index. Linear in the index, so call it off the UI thread.
    fn entry(&self, index: &Index) -> u32 {
        match self {
            Self::Node(node) => index.find_node(*node),
            Self::Names(names) => find_by_names(index, names),
        }
        .unwrap_or(NO_SCOPE)
    }
}

/// The entry reached from the root by `names`, matching each name exactly among the children of
/// the entry before. The index has no child-by-name lookup: each level scans the subtree of the
/// folder found so far, which is at most the whole index, so the cost is bounded by depth times
/// entries. An empty `names` is the root. The first match wins if names repeat.
pub(super) fn find_by_names<S: AsRef<str>>(index: &Index, names: &[S]) -> Option<u32> {
    if index.is_empty() {
        return None;
    }
    let mut at = index.view_root();
    for name in names {
        let below = index.subtree(at);
        at = (below.start.saturating_add(1)..below.end)
            .find(|&entry| index.parent(entry) == Some(at) && index.name(entry) == name.as_ref())?;
    }
    Some(at)
}

/// True for a source that gets an index as soon as it is listed: a browsable volume, or a host
/// drive (`host_drive`; Home and other folders inside a drive are covered by the drive's index).
/// Never a snapshot: its index builds on first use, like a host folder's (design/m7-apfs.md §8).
fn indexed_eagerly(source: &Source, host_drive: bool) -> bool {
    (matches!(source.kind, SourceKind::Volume { .. })
        || (matches!(source.kind, SourceKind::Host) && host_drive))
        && source.snapshot.is_none()
        && source.availability.is_browsable()
}

/// True for a source that is indexed when it is listed: `on_open` is the setting "Read disks
/// when opened".
pub(super) fn indexed_on_open(source: &Source, on_open: bool, host_drive: bool) -> bool {
    on_open && indexed_eagerly(source, host_drive)
}

/// The setting "Read disks when opened": whether a volume is indexed as soon as it is listed.
/// On when there are no settings (tests).
pub(super) fn index_on_open(cx: &App) -> bool {
    cx.try_global::<Settings>()
        .is_none_or(|settings| settings.bool_of("index_on_open"))
}

/// True for a source that can be indexed at all: a browsable volume, or a host folder on demand.
pub(super) fn indexable(source: &Source) -> bool {
    matches!(source.kind, SourceKind::Volume { .. } | SourceKind::Host)
        && source.availability.is_browsable()
}

/// What the field says when an index could not be built.
pub(super) fn failure_text(error: &Error) -> SharedString {
    format!("This volume could not be indexed ({error}), so it cannot be searched.").into()
}

/// The query for the text and filters, with `scope` already resolved to an entry number.
fn make_query(text: &str, filters: &Filters, scope: Option<u32>) -> Query {
    Query {
        text: text.to_owned(),
        scope,
        kinds: filters.kinds,
        size: filters.size.clone(),
        modified: filters.modified.clone(),
        include_hidden: filters.include_hidden,
        include_system: false,
        extensions: filters.extensions(),
    }
}

/// The operating systems whose cache folder differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Os {
    Windows,
    Mac,
    Other,
}

impl Os {
    fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

/// The folder holding saved indexes. `None` when the variables it comes from are missing: then
/// nothing is saved and the user is told nothing.
fn cache_dir(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| env(name).filter(|value| !value.is_empty());
    match os {
        Os::Windows => Some(
            PathBuf::from(var("LOCALAPPDATA")?)
                .join("DiskAtlas")
                .join("index"),
        ),
        Os::Mac => Some(
            PathBuf::from(var("HOME")?)
                .join("Library")
                .join("Caches")
                .join("DiskAtlas")
                .join("index"),
        ),
        Os::Other => {
            let xdg = var("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute());
            let base = match xdg {
                Some(xdg) => xdg,
                None => PathBuf::from(var("HOME")?).join(".cache"),
            };
            Some(base.join("disk-atlas").join("index"))
        }
    }
}

/// The saved-index folder, `<cache>/index`.
pub(crate) fn saved_index_dir() -> Option<PathBuf> {
    cache_dir(Os::current(), |var| std::env::var_os(var))
}

/// A sibling of the saved-index folder in the app's cache folder, such as `thumbs`.
pub(crate) fn cache_sibling(name: &str) -> Option<PathBuf> {
    Some(
        cache_dir(Os::current(), |var| std::env::var_os(var))?
            .parent()?
            .join(name),
    )
}

/// The saved index file of a volume: its id in lowercase hex, then `.idx`.
fn cache_file_name(id: &[u8; 16]) -> String {
    use std::fmt::Write as _;
    let mut name = String::with_capacity(36);
    for byte in id {
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".idx");
    name
}

/// True for a name [`cache_file_name`] could have made.
fn is_cache_file_name(name: &str) -> bool {
    name.strip_suffix(".idx").is_some_and(|stem| {
        stem.len() == 32 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Which saved indexes to delete. `files` are (path, length, modified) of what the cache folder
/// holds. Only cache file names are considered. The newest are kept while there are fewer than
/// [`MAX_SAVED`] and they fit [`MAX_SAVED_BYTES`] together; everything older goes. `keep`, the
/// file just saved, is never deleted and counts towards both limits.
fn prune_plan(files: Vec<(PathBuf, u64, SystemTime)>, keep: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = files
        .into_iter()
        .filter(|(path, ..)| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_cache_file_name)
        })
        .collect();
    files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

    let mut count = 0usize;
    let mut total = 0u64;
    if let Some((_, len, _)) = files.iter().find(|(path, ..)| path == keep) {
        count = 1;
        total = *len;
    }
    let mut full = false;
    let mut doomed = Vec::new();
    for (path, len, _) in files {
        if path == keep {
            continue;
        }
        if !full {
            let next = total.saturating_add(len);
            if count < MAX_SAVED && next <= MAX_SAVED_BYTES {
                count += 1;
                total = next;
                continue;
            }
            full = true;
        }
        doomed.push(path);
    }
    doomed
}

/// Loads the saved index at `path` if it is there and matches `expect`. Anything else gives
/// `None`: a missing file silently, an unreadable one with a debug line.
fn load_saved(path: &Path, expect: VolumeIdentity) -> Option<Index> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::debug!(%error, path = %path.display(), "a saved index could not be opened");
            }
            return None;
        }
    };
    let len = match file.metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "a saved index could not be measured");
            return None;
        }
    };
    match persist::load(&mut BufReader::new(file), len, expect) {
        Ok(index) => index,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "a saved index was not usable");
            None
        }
    }
}

/// Writes `index` to `<dir>/<name>` through `<name>.tmp` and a rename, so a crash never leaves
/// half a file under the real name. Creates `dir`. This and [`prune`] are the only places the
/// app writes besides copying files out, and they stay inside the cache folder.
fn save_to_cache(dir: &Path, name: &str, index: &Index) -> io::Result<PathBuf> {
    let _job = disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexSave);
    fs::create_dir_all(dir)?;
    let target = dir.join(name);
    let temp = temp_file::beside(&target);
    let written = (|| {
        let mut out = BufWriter::new(File::create(&temp)?);
        persist::save(index, &mut out).map_err(|error| io::Error::other(error.to_string()))?;
        out.flush()?;
        // The file closes here, before the rename.
        drop(out);
        fs::rename(&temp, &target)
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(target)
}

/// Saves the index of a host drive that was refreshed while the app ran (X3 S3), under the
/// identity it carries. Blocking; the caller is on the background executor. Does nothing for
/// an index with no identity or when there is no cache folder.
pub(super) fn save_live_index(index: &Index, dicts: &Dictionaries) {
    let Some(identity) = index.identity() else {
        return;
    };
    let Some(dir) = cache_dir(Os::current(), |name| std::env::var_os(name)) else {
        return;
    };
    let name = cache_file_name(&identity.id);
    match save_to_cache(&dir, &name, index) {
        Ok(saved) => {
            save_dicts(&dir.join(dict_file_name(&name)), dicts);
            prune(&dir, &saved);
        }
        Err(error) => tracing::warn!(%error, "the search index could not be saved"),
    }
}

/// Deletes the saved indexes in `dir` that [`prune_plan`] names. Failures are logged.
fn prune(dir: &Path, keep: &Path) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, "the index cache folder could not be listed");
            return;
        }
    };
    let files = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then_some(())?;
            Some((entry.path(), metadata.len(), metadata.modified().ok()?))
        })
        .collect();
    for path in prune_plan(files, keep) {
        if let Err(error) = fs::remove_file(&path) {
            tracing::warn!(%error, path = %path.display(), "an old saved index could not be deleted");
        } else {
            // Its dictionaries go with it.
            let _ = fs::remove_file(path.with_extension("dict"));
        }
    }
}

/// The dictionaries saved beside the index `<id>.idx`: `<id>.dict`.
fn dict_file_name(index_name: &str) -> String {
    format!(
        "{}.dict",
        index_name.strip_suffix(".idx").unwrap_or(index_name)
    )
}

/// Loads saved dictionaries; `None` for a missing, foreign or damaged file (they are rebuilt).
fn load_dicts(path: &Path) -> Option<Dictionaries> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    match Dictionaries::load(&mut BufReader::new(file), len) {
        Ok(dicts) => dicts,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "saved dictionaries were not usable");
            None
        }
    }
}

/// Saves dictionaries through a temporary file and a rename. A failure is logged: they are
/// rebuilt from the index next time.
fn save_dicts(path: &Path, dicts: &Dictionaries) {
    let _job = disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexSave);
    let temp = temp_file::beside(path);
    let written = (|| {
        let mut out = BufWriter::new(File::create(&temp)?);
        dicts
            .save(&mut out)
            .map_err(|error| io::Error::other(error.to_string()))?;
        out.flush()?;
        drop(out);
        fs::rename(&temp, path)
    })();
    if let Err(error) = written {
        tracing::warn!(%error, "the search dictionaries could not be saved");
        let _ = fs::remove_file(&temp);
    }
}

/// The identity under which a host folder's index is saved. A whole volume is known by its
/// volume id, so the same volume has one saved index whichever drive letter or GUID path it is
/// opened by, and keeps it when its letter changes (Y1 V1). Anything else, and a volume whose
/// id this platform does not give, is known by its path ([`path_identity`]).
fn host_identity(root: &Path) -> VolumeIdentity {
    match disk_atlas_lib::fs::native::stable_volume_id(root) {
        Some(id) => identity_of_text(&format!("volume:{id}")),
        None => path_identity(root),
    }
}

/// The identity of a host folder made from its canonical path (case-folded on Windows, where
/// paths are not case-sensitive), and no change marker, because the saved index is checked
/// against the disk by [`refresh`] instead. How every host index was keyed before Y1 V1.
fn path_identity(root: &Path) -> VolumeIdentity {
    let path = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut text = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        text = text.to_lowercase();
    }
    identity_of_text(&text)
}

fn identity_of_text(text: &str) -> VolumeIdentity {
    // FNV-1a twice, from two bases, so 16 bytes come out. Stable across runs and releases,
    // which `DefaultHasher` does not promise.
    let hash = |basis: u64| {
        text.bytes().fold(basis, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    };
    let mut id = [0_u8; 16];
    id[..8].copy_from_slice(&hash(0xcbf2_9ce4_8422_2325).to_le_bytes());
    id[8..].copy_from_slice(&hash(0x8422_2325_cbf2_9ce4).to_le_bytes());
    VolumeIdentity {
        id,
        change: [0; 16],
    }
}

/// The saved index of a drive from before drives were keyed by their volume: read from its old
/// path-keyed file, written again under `identity`, and the old files removed once the new one
/// is down. Nothing is rebuilt (rule 11). `None` when there is no old file.
fn migrate_path_keyed(dir: &Path, root: &Path, identity: VolumeIdentity) -> Option<Index> {
    let old = path_identity(root);
    if old.id == identity.id {
        return None;
    }
    let old_name = cache_file_name(&old.id);
    let old_path = dir.join(&old_name);
    let moved = load_saved_by_id(&old_path, old.id)?.with_identity(identity);
    let name = cache_file_name(&identity.id);
    let old_dicts = dir.join(dict_file_name(&old_name));
    let dicts = load_dicts(&old_dicts).unwrap_or_else(|| Dictionaries::of(&moved));
    match save_to_cache(dir, &name, &moved) {
        Ok(_) => {
            save_dicts(&dir.join(dict_file_name(&name)), &dicts);
            let _ = fs::remove_file(&old_path);
            let _ = fs::remove_file(&old_dicts);
            super::index_trace::line(|| {
                format!("{}: saved index moved to its volume's key", root.display())
            });
            Some(moved)
        }
        Err(error) => {
            tracing::warn!(%error, "a saved index could not be moved to its volume's key");
            None
        }
    }
}

/// Loads the saved index at `path` of the volume `id` in whatever state it was saved.
fn load_saved_by_id(path: &Path, id: [u8; 16]) -> Option<Index> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    match persist::load_by_id(&mut BufReader::new(file), len, id) {
        Ok(index) => index,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "a saved host index was not usable");
            None
        }
    }
}

/// Gets the index of a filesystem. A volume with a current saved index loads it; a host folder
/// with a saved one loads it and brings it up to date by folder times ([`refresh`]); anything
/// else is scanned. The result is saved (a volume with an identity, any host folder). `Ok(None)`:
/// cancelled. Runs on the background executor.
///
/// With `catch_up`, a saved host index is returned as soon as it is loaded and the flag is set:
/// the caller brings it up to date while it is already searchable (X8 B3).
pub(super) fn run_job(
    fs: &dyn FileSystem,
    volume: bool,
    host_root: Option<&Path>,
    cancel: &AtomicBool,
    progress: &AtomicU64,
    expected: &AtomicU64,
    catch_up: Option<&AtomicBool>,
) -> Result<Option<(Index, Dictionaries)>, Error> {
    let identity = if volume {
        fs.identity()
    } else {
        host_root.map(host_identity)
    };
    let target = identity
        .zip(cache_dir(Os::current(), |name| std::env::var_os(name)))
        .map(|(identity, dir)| (identity, cache_file_name(&identity.id), dir));
    let mut on_step = |step: BuildProgress| progress.store(step.entries, Ordering::Relaxed);

    let mut index = None;
    // Nothing was listed again: the saved file already holds this index.
    let mut unchanged = false;
    if let Some((identity, name, dir)) = &target {
        let path = dir.join(name);
        // The entry count of the last saved index, for the build's progress (header only).
        if let Ok(file) = File::open(&path)
            && let Ok(meta) = file.metadata()
            && let Some(n) =
                persist::saved_entries(&mut BufReader::new(file), meta.len(), identity.id)
        {
            expected.store(n, Ordering::Relaxed);
        }
        match host_root.filter(|_| !volume) {
            None => {
                if let Some(saved) = load_saved(&path, *identity) {
                    super::index_trace::line(|| {
                        format!(
                            "{}: loaded from cache, {} entries",
                            fs.info().name,
                            saved.len()
                        )
                    });
                    let dicts = load_dicts(&dir.join(dict_file_name(name)))
                        .unwrap_or_else(|| Dictionaries::of(&saved));
                    return Ok(Some((saved, dicts)));
                }
            }
            Some(root) => {
                let loading = std::time::Instant::now();
                let saved = load_saved_by_id(&path, identity.id)
                    .or_else(|| migrate_path_keyed(dir, root, *identity));
                if let Some(saved) = saved {
                    super::index_trace::line(|| {
                        format!(
                            "{}: saved index loaded, {} entries in {} ms",
                            fs.info().name,
                            saved.len(),
                            loading.elapsed().as_millis()
                        )
                    });
                    if let Some(catch_up) = catch_up {
                        catch_up.store(true, Ordering::Relaxed);
                        let saved = saved.with_identity(*identity);
                        let dicts = load_dicts(&dir.join(dict_file_name(name)))
                            .unwrap_or_else(|| Dictionaries::of(&saved));
                        return Ok(Some((saved, dicts)));
                    }
                    let started = std::time::Instant::now();
                    // The survey compares every folder's time on the bounded pool; a drive
                    // that did not change keeps its saved index with nothing built (X4 S2).
                    let Some(done) =
                        refresh_checked(root, &fs.info().name, &saved, cancel, &mut on_step)?
                    else {
                        return Ok(None);
                    };
                    let (fresh, listed) = match done {
                        Refreshed::Unchanged => (saved, 0),
                        Refreshed::Changed(fresh, listed) => (fresh, listed),
                    };
                    unchanged = listed == 0;
                    super::index_trace::line(|| {
                        format!(
                            "{}: cache loaded, catch-up listed {listed} folders in {} ms",
                            fs.info().name,
                            started.elapsed().as_millis()
                        )
                    });
                    tracing::debug!(
                        listed,
                        entries = fresh.len(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "a saved host index was refreshed"
                    );
                    index = Some(fresh);
                }
            }
        }
    }

    let index = match index {
        Some(index) => index,
        None => {
            super::index_trace::line(|| format!("{}: full scan starts", fs.info().name));
            let Some(built) = build(fs, cancel, &mut on_step)? else {
                return Ok(None);
            };
            built
        }
    };
    let index = match &target {
        Some((identity, ..)) if !volume => index.with_identity(*identity),
        _ => index,
    };

    let saved_dicts = unchanged
        .then(|| {
            target
                .as_ref()
                .and_then(|(_, name, dir)| load_dicts(&dir.join(dict_file_name(name))))
        })
        .flatten();
    let dicts = saved_dicts.unwrap_or_else(|| Dictionaries::of(&index));
    if unchanged {
        return Ok(Some((index, dicts)));
    }
    if let Some((_, name, dir)) = target {
        match save_to_cache(&dir, &name, &index) {
            Ok(saved) => {
                save_dicts(&dir.join(dict_file_name(&name)), &dicts);
                prune(&dir, &saved);
            }
            Err(error) => tracing::warn!(%error, "the search index could not be saved"),
        }
    }
    Ok(Some((index, dicts)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk_atlas_lib::error::Result;

    #[test]
    fn chips_apply_replace_and_undo() {
        use super::super::search_tags::typed;
        let now = chrono::Local::now();
        let chip = |k: &str, v: &str| typed(k, v, now).unwrap();
        let mut f = Filters::default();
        f.add_chip(chip("kind", "picture"));
        f.add_chip(chip("kind", "picture"));
        f.add_chip(chip("size", ">1MB"));
        f.add_chip(chip("size", "<10MB")); // replaces
        f.add_chip(chip("ext", "jpg"));
        f.add_chip(chip("camera", "x-t5"));
        f.add_chip(chip("created", "2025"));
        assert_eq!(f.chips.len(), 5);
        assert_eq!(f.size, Some(0..=(10 << 20) - 1));
        assert_eq!(f.extensions(), ["jpg"]);
        let q = f.meta_query();
        assert_eq!((q.camera.len(), q.created.len()), (1, 1));
        assert!(f.is_active());
        while !f.chips.is_empty() {
            f.remove_chip(0);
        }
        f.remove_chip(7); // out of range is a no-op
        assert_eq!(f, Filters::default());
    }
    use disk_atlas_lib::fs::native::NativeFs;
    use disk_atlas_lib::fs::{
        DirStream, EntryFlags, Metadata, NodeId, NodeKind, ScanEntry, ScanSummary, VolumeInfo,
    };
    use disk_atlas_lib::search::kind::KindClass;
    use std::ops::ControlFlow;

    fn env_of<'a>(pairs: &'a [(&'a str, OsString)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
        }
    }

    /// An absolute path on the platform the tests run on.
    fn absolute(rest: &str) -> OsString {
        if cfg!(windows) {
            format!("C:\\{rest}").into()
        } else {
            format!("/{rest}").into()
        }
    }

    fn volume_source(n: u32) -> Source {
        use super::super::sources::{Availability, DiskId, SourceGroup};
        let fs = NativeFs::new(std::env::temp_dir(), "test").expect("temp dir opens");
        Source {
            id: SourceId::for_test(n),
            group: SourceGroup::Disks,
            label: "Disk".into(),
            format: None,
            fs: Arc::new(fs),
            kind: SourceKind::Volume {
                disk: DiskId::for_test(0),
                start: 0,
                len: 0,
            },
            availability: Availability::Browsable,
            system: None,
            role: None,
            snapshot: None,
        }
    }

    #[test]
    fn a_volume_is_indexed_on_open_only_when_the_setting_is_on() {
        let source = volume_source(1);
        assert!(indexed_on_open(&source, true, false));
        // With it off, nothing is queued: the volume is indexed when it is searched.
        assert!(!indexed_on_open(&source, false, false));
    }

    #[test]
    fn cache_dir_windows() {
        let local = absolute("Users\\Me\\AppData\\Local");
        let expected = PathBuf::from(&local).join("DiskAtlas").join("index");
        let env = [("LOCALAPPDATA", local)];
        assert_eq!(cache_dir(Os::Windows, env_of(&env)), Some(expected));
        assert_eq!(cache_dir(Os::Windows, env_of(&[])), None);
        let empty = [("LOCALAPPDATA", OsString::new())];
        assert_eq!(cache_dir(Os::Windows, env_of(&empty)), None);
    }

    #[test]
    fn cache_dir_macos() {
        let home = absolute("Users/me");
        let expected = PathBuf::from(&home)
            .join("Library")
            .join("Caches")
            .join("DiskAtlas")
            .join("index");
        let env = [("HOME", home)];
        assert_eq!(cache_dir(Os::Mac, env_of(&env)), Some(expected));
        assert_eq!(cache_dir(Os::Mac, env_of(&[])), None);
        let empty = [("HOME", OsString::new())];
        assert_eq!(cache_dir(Os::Mac, env_of(&empty)), None);
    }

    #[test]
    fn cache_dir_other_prefers_an_absolute_xdg_cache_home() {
        let xdg = absolute("var/cache");
        let home = absolute("home/me");
        let both = [("XDG_CACHE_HOME", xdg.clone()), ("HOME", home.clone())];
        assert_eq!(
            cache_dir(Os::Other, env_of(&both)),
            Some(PathBuf::from(&xdg).join("disk-atlas").join("index"))
        );

        // Unset, empty or relative: fall back to the home folder.
        let fallback = Some(
            PathBuf::from(&home)
                .join(".cache")
                .join("disk-atlas")
                .join("index"),
        );
        let only_home = [("HOME", home.clone())];
        assert_eq!(cache_dir(Os::Other, env_of(&only_home)), fallback);
        let empty = [("XDG_CACHE_HOME", OsString::new()), ("HOME", home.clone())];
        assert_eq!(cache_dir(Os::Other, env_of(&empty)), fallback);
        let relative = [("XDG_CACHE_HOME", "cache".into()), ("HOME", home)];
        assert_eq!(cache_dir(Os::Other, env_of(&relative)), fallback);
    }

    #[test]
    fn cache_dir_other_without_a_home_is_none() {
        assert_eq!(cache_dir(Os::Other, env_of(&[])), None);
        let empty_home = [("HOME", OsString::new())];
        assert_eq!(cache_dir(Os::Other, env_of(&empty_home)), None);
        // An absolute XDG_CACHE_HOME needs no home.
        let xdg = [("XDG_CACHE_HOME", absolute("c"))];
        assert!(cache_dir(Os::Other, env_of(&xdg)).is_some());
    }

    #[test]
    fn cache_file_name_is_lowercase_hex() {
        let mut id = [0u8; 16];
        for (i, byte) in id.iter_mut().enumerate() {
            *byte = u8::try_from(i * 17).unwrap();
        }
        id[0] = 0xab;
        id[15] = 0x0f;
        let name = cache_file_name(&id);
        assert_eq!(name, "ab112233445566778899aabbccddee0f.idx");
        assert_eq!(name.len(), 36);
        assert!(is_cache_file_name(&name));
        assert_eq!(cache_file_name(&[0; 16]), format!("{}.idx", "0".repeat(32)));
    }

    #[test]
    fn cache_file_names_are_recognised_strictly() {
        let good = format!("{}.idx", "0123456789abcdef".repeat(2));
        assert!(is_cache_file_name(&good));
        assert!(!is_cache_file_name("notes.txt"));
        assert!(!is_cache_file_name(&format!("{}.tmp", "0".repeat(32))));
        assert!(!is_cache_file_name(&format!("{}.idx", "0".repeat(31))));
        assert!(!is_cache_file_name(&format!("{}.idx", "g".repeat(32))));
        assert!(!is_cache_file_name(&format!("{}.idx", "A".repeat(32))));
    }

    fn cache_path(n: u32) -> PathBuf {
        PathBuf::from("cache").join(format!("{n:032x}.idx"))
    }

    fn secs(n: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(n)
    }

    /// `count` files of one byte, file `n` modified at second `n`.
    fn small_files(count: u32) -> Vec<(PathBuf, u64, SystemTime)> {
        (0..count)
            .map(|n| (cache_path(n), 1, secs(u64::from(n))))
            .collect()
    }

    #[test]
    fn prune_keeps_everything_under_both_caps() {
        let files = small_files(5);
        assert!(prune_plan(files, &cache_path(0)).is_empty());
        let exactly = small_files(u32::try_from(MAX_SAVED).unwrap());
        assert!(prune_plan(exactly, &cache_path(0)).is_empty());
    }

    #[test]
    fn prune_keeps_the_32_newest_of_40() {
        let mut doomed = prune_plan(small_files(40), &cache_path(39));
        doomed.sort();
        let expected: Vec<PathBuf> = (0..8).map(cache_path).collect();
        assert_eq!(doomed, expected);
    }

    #[test]
    fn prune_deletes_the_oldest_beyond_the_size_cap() {
        let gib = 1u64 << 30;
        let files = vec![
            (cache_path(1), gib, secs(10)),
            (cache_path(2), gib, secs(20)),
            (cache_path(3), gib, secs(30)),
        ];
        // 2 GiB fits exactly; the oldest third does not.
        assert_eq!(prune_plan(files, &cache_path(3)), vec![cache_path(1)]);
    }

    #[test]
    fn prune_stops_keeping_once_a_file_does_not_fit() {
        let gib = 1u64 << 30;
        let files = vec![
            (cache_path(1), 1, secs(10)),
            (cache_path(2), 2 * gib, secs(20)),
            (cache_path(3), 1, secs(30)),
        ];
        // The big one pushes past the cap, so the small older one goes with it.
        let mut doomed = prune_plan(files, &cache_path(3));
        doomed.sort();
        assert_eq!(doomed, vec![cache_path(1), cache_path(2)]);
    }

    #[test]
    fn prune_never_deletes_the_file_just_saved() {
        let gib = 1u64 << 30;
        // Old and huge: still kept, and the rest has to fit around it.
        let files = vec![
            (cache_path(1), 3 * gib, secs(1)),
            (cache_path(2), 1, secs(20)),
            (cache_path(3), 1, secs(30)),
        ];
        let mut doomed = prune_plan(files, &cache_path(1));
        doomed.sort();
        assert_eq!(doomed, vec![cache_path(2), cache_path(3)]);

        // Old with many newer files: the keep file takes one of the 32 places.
        let doomed = prune_plan(small_files(40), &cache_path(0));
        assert!(!doomed.contains(&cache_path(0)));
        assert_eq!(doomed.len(), 8);
        assert!(doomed.contains(&cache_path(1)) && doomed.contains(&cache_path(8)));
        assert!(!doomed.contains(&cache_path(9)));
    }

    #[test]
    fn prune_ignores_foreign_names() {
        let mut files = small_files(34);
        files.push((PathBuf::from("cache").join("notes.txt"), 1 << 40, secs(0)));
        files.push((
            PathBuf::from("cache").join(format!("{}.idx.tmp", "0".repeat(32))),
            1,
            secs(0),
        ));
        let doomed = prune_plan(files, &cache_path(33));
        assert_eq!(doomed.len(), 2);
        assert!(
            doomed
                .iter()
                .all(|path| is_cache_file_name(path.file_name().and_then(|n| n.to_str()).unwrap()))
        );
    }

    #[test]
    fn only_filters_are_active_not_scope_or_hidden() {
        assert!(!Filters::default().is_active());
        let hidden = Filters {
            include_hidden: true,
            ..Filters::default()
        };
        assert!(!hidden.is_active());
        let folder = Filters {
            scope: SearchScope::Folder,
            ..Filters::default()
        };
        assert!(!folder.is_active());
        let kinds = Filters {
            kinds: KindSet::EMPTY.with(KindClass::Image),
            ..Filters::default()
        };
        assert!(kinds.is_active());
        let size = Filters {
            size: Some(1..=10),
            ..Filters::default()
        };
        assert!(size.is_active());
        let modified = Filters {
            modified: Some(0..=10),
            ..Filters::default()
        };
        assert!(modified.is_active());
    }

    #[test]
    fn the_query_carries_text_filters_and_scope() {
        let filters = Filters {
            scope: SearchScope::Folder,
            kinds: KindSet::EMPTY.with(KindClass::Document),
            size: Some(5..=50),
            modified: Some(-3..=7),
            include_hidden: true,
            chips: Vec::new(),
        };
        assert_eq!(
            make_query("report", &filters, Some(12)),
            Query {
                text: "report".into(),
                scope: Some(12),
                kinds: KindSet::EMPTY.with(KindClass::Document),
                size: Some(5..=50),
                modified: Some(-3..=7),
                include_hidden: true,
                include_system: false,
                extensions: filters.extensions(),
            }
        );
        // The scope comes from the caller, not from `scope`.
        assert_eq!(make_query("x", &filters, None).scope, None);
        assert_eq!(
            make_query("x", &Filters::default(), None),
            Query {
                text: "x".into(),
                ..Query::default()
            }
        );
    }

    /// A filesystem that only scans `entries` (node, parent node, name, kind), with a volume
    /// identity. The root is node 1.
    struct ScanFs {
        info: VolumeInfo,
        entries: Vec<(u64, u64, &'static str, NodeKind)>,
        identity: Option<VolumeIdentity>,
    }

    impl ScanFs {
        fn new(identity: Option<VolumeIdentity>) -> Self {
            // `VolumeInfo` is `#[non_exhaustive]`: borrow one from a real filesystem.
            let info = NativeFs::new(std::env::temp_dir(), "Volume")
                .expect("temp dir opens")
                .info();
            let dir = NodeKind::Directory;
            let file = NodeKind::File;
            Self {
                info,
                entries: vec![
                    (2, 1, "Photos", dir),
                    (3, 2, "holiday.jpg", file),
                    (4, 1, "notes.txt", file),
                ],
                identity,
            }
        }
    }

    impl FileSystem for ScanFs {
        fn info(&self) -> VolumeInfo {
            self.info.clone()
        }
        fn root(&self) -> NodeId {
            NodeId(1)
        }
        fn metadata(&self, node: NodeId) -> Result<Metadata> {
            Err(Error::NotFound { node: node.0 })
        }
        fn lookup(&self, _dir: NodeId, _name: &str) -> Result<Option<NodeId>> {
            Ok(None)
        }
        fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
            Err(Error::NotADirectory { node: dir.0 })
        }
        fn scan(
            &self,
            visit: &mut dyn FnMut(ScanEntry<'_>) -> ControlFlow<()>,
        ) -> Result<ScanSummary> {
            let mut summary = ScanSummary::default();
            for (node, parent, name, kind) in &self.entries {
                summary.entries += 1;
                let entry = ScanEntry {
                    node: NodeId(*node),
                    parent: NodeId(*parent),
                    name,
                    kind: *kind,
                    size: (*kind == NodeKind::File).then_some(10),
                    resource_size: None,
                    modified: None,
                    flags: EntryFlags::EMPTY,
                    finder_type: None,
                };
                if visit(entry).is_break() {
                    break;
                }
            }
            Ok(summary)
        }
        fn identity(&self) -> Option<VolumeIdentity> {
            self.identity
        }
    }

    fn identity(change: u8) -> VolumeIdentity {
        VolumeIdentity {
            id: [7; 16],
            change: [change; 16],
        }
    }

    fn built(fs: &ScanFs) -> Index {
        build(fs, &AtomicBool::new(false), &mut |_| {})
            .expect("scan succeeds")
            .expect("not cancelled")
    }

    /// A fresh folder under the system temp folder, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "disk-atlas-search-test-{label}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A host folder `a/b/c.txt`, `a/x.txt`, `b/c.txt`, `n.txt` and the index of a scan of it.
    fn host_index(dir: &TempDir) -> Index {
        fs::create_dir_all(dir.0.join("a").join("b")).unwrap();
        fs::create_dir_all(dir.0.join("b")).unwrap();
        fs::write(dir.0.join("a").join("b").join("c.txt"), b"c").unwrap();
        fs::write(dir.0.join("a").join("x.txt"), b"x").unwrap();
        fs::write(dir.0.join("b").join("c.txt"), b"c").unwrap();
        fs::write(dir.0.join("n.txt"), b"n").unwrap();
        let host = NativeFs::new(dir.0.clone(), "Home").expect("folder opens");
        build(&host, &AtomicBool::new(false), &mut |_| {})
            .expect("scan succeeds")
            .expect("not cancelled")
    }

    #[test]
    fn a_host_folder_is_found_by_its_names() {
        let dir = TempDir::new("scope-names");
        let index = host_index(&dir);
        let path = |entry: u32| -> Vec<String> {
            index
                .crumbs(entry)
                .into_iter()
                .skip(1)
                .map(|(_, name)| name)
                .collect()
        };
        // Every entry is found by its own path, the nested `b` apart from the top one.
        for entry in 0..index.len() {
            assert_eq!(find_by_names(&index, &path(entry)), Some(entry));
        }
        let a_b = find_by_names(&index, &["a", "b"]).unwrap();
        let top_b = find_by_names(&index, &["b"]).unwrap();
        assert_ne!(a_b, top_b);
        assert_eq!(index.parent(a_b), find_by_names(&index, &["a"]));
        assert_eq!(index.parent(top_b), Some(0));
        // The root is the empty path.
        assert_eq!(find_by_names::<&str>(&index, &[]), Some(0));
        // Missing: no such name, the right name in the wrong folder, another case.
        assert_eq!(find_by_names(&index, &["nope"]), None);
        assert_eq!(find_by_names(&index, &["a", "nope"]), None);
        assert_eq!(find_by_names(&index, &["a", "c.txt"]), None);
        assert_eq!(find_by_names(&index, &["a", "b", "c.txt", "deeper"]), None);
        assert_eq!(find_by_names(&index, &["A"]), None);
    }

    #[test]
    fn a_scope_finds_its_folder_or_matches_nothing() {
        let dir = TempDir::new("scope-entry");
        let index = host_index(&dir);
        let names = |names: &[&str]| Scope::Names(names.iter().map(|n| (*n).to_owned()).collect());
        let a = names(&["a"]).entry(&index);
        assert_ne!(a, NO_SCOPE);
        assert_eq!(index.name(a), "a");
        assert_eq!(names(&[]).entry(&index), 0);
        // A folder that is not in the index: no hits, as before.
        assert_eq!(names(&["gone"]).entry(&index), NO_SCOPE);
        // A volume's folder is found by its id; on a host index a real id is not there.
        assert_eq!(Scope::Node(NodeId(2)).entry(&index), NO_SCOPE);
        let entry = index.entry(a).unwrap().node;
        assert_eq!(Scope::Node(entry).entry(&index), a);
        // The scope narrows a search to the folder's subtree.
        let query = make_query("c.txt", &Filters::default(), Some(a));
        let hits = index
            .search(&query, None, &AtomicBool::new(false))
            .expect("not cancelled");
        assert_eq!(hits.len(), 1);
        let whole = make_query("c.txt", &Filters::default(), None);
        let hits = index
            .search(&whole, None, &AtomicBool::new(false))
            .expect("not cancelled");
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn a_saved_index_loads_back_and_a_stale_one_does_not() {
        let dir = TempDir::new("round-trip");
        // The folder does not exist yet: saving creates it.
        let cache = dir.0.join("nested").join("index");
        let index = built(&ScanFs::new(Some(identity(1))));
        let name = cache_file_name(&identity(1).id);

        let saved = save_to_cache(&cache, &name, &index).expect("saves");
        assert_eq!(saved, cache.join(&name));
        let temporary = fs::read_dir(&cache)
            .expect("the folder")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "tmp"))
            .count();
        assert_eq!(temporary, 0, "no temporary file is left");

        let loaded = load_saved(&saved, identity(1)).expect("loads");
        assert_eq!(loaded.len(), index.len());
        for i in 0..index.len() {
            assert_eq!(loaded.name(i), index.name(i));
        }

        // The volume changed since: the file is stale.
        assert!(load_saved(&saved, identity(2)).is_none());
        // A different volume.
        let other = VolumeIdentity {
            id: [8; 16],
            ..identity(1)
        };
        assert!(load_saved(&saved, other).is_none());
        // No file at all.
        assert!(load_saved(&cache.join("missing.idx"), identity(1)).is_none());
    }

    #[test]
    fn saving_an_index_without_an_identity_fails_and_leaves_nothing() {
        let dir = TempDir::new("no-identity");
        let index = built(&ScanFs::new(None));
        assert!(save_to_cache(&dir.0, "x.idx", &index).is_err());
        assert!(!dir.0.join("x.idx").exists());
        assert!(!dir.0.join("x.idx.tmp").exists());
    }

    #[test]
    fn saving_replaces_an_older_file() {
        let dir = TempDir::new("replace");
        let name = cache_file_name(&identity(1).id);
        let first = built(&ScanFs::new(Some(identity(1))));
        save_to_cache(&dir.0, &name, &first).expect("saves");
        let second = built(&ScanFs::new(Some(identity(2))));
        let saved = save_to_cache(&dir.0, &name, &second).expect("saves again");
        assert!(load_saved(&saved, identity(2)).is_some());
        assert!(load_saved(&saved, identity(1)).is_none());
    }

    #[test]
    fn pruning_deletes_what_the_plan_names_and_spares_the_rest() {
        let dir = TempDir::new("prune");
        fs::create_dir_all(&dir.0).unwrap();
        let keep = dir.0.join(cache_file_name(&[1; 16]));
        let foreign = dir.0.join("notes.txt");
        fs::write(&keep, b"k").unwrap();
        fs::write(&foreign, b"f").unwrap();
        // 33 more saved indexes; with `keep`, two more than the limit allows.
        for n in 0..33u8 {
            fs::write(dir.0.join(cache_file_name(&[100 + n; 16])), b"x").unwrap();
        }
        prune(&dir.0, &keep);
        let remaining = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| is_cache_file_name(entry.file_name().to_str().unwrap_or("")))
            .count();
        assert_eq!(remaining, MAX_SAVED);
        assert!(keep.exists() && foreign.exists());
    }

    /// A tree `top/a/b/needle.txt`, `top/a/other.txt`, `top/z/needle2.txt` under the system temp
    /// folder, removed on drop.
    struct Tree(PathBuf);

    impl Tree {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "disk-atlas-s3-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            fs::create_dir_all(dir.join("a").join("b")).unwrap();
            fs::create_dir_all(dir.join("z")).unwrap();
            fs::write(dir.join("a").join("b").join("needle.txt"), b"1").unwrap();
            fs::write(dir.join("a").join("other.txt"), b"22").unwrap();
            fs::write(dir.join("z").join("needle2.txt"), b"333").unwrap();
            Self(dir)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A search over a host source rooted at `tree`, with the window at `top/a` and the search
    /// active ("This folder" or "This volume") but the source's index never asked for.
    fn scoped_env(
        cx: &mut gpui::TestAppContext,
        tree: &Tree,
        this_folder: bool,
    ) -> (
        Entity<Search>,
        Entity<Listing>,
        Entity<IndexStore>,
        SourceId,
    ) {
        use super::super::navigation::Navigation;
        use gpui::AppContext as _;
        cx.executor().allow_parking();
        cx.update(|cx| cx.set_global(Settings::defaults()));
        let sources = cx.new(super::super::sources::Sources::new);
        let store = cx.new(|cx| IndexStore::new(sources.clone(), cx));
        let navigation = cx.new(|_| Navigation::new());
        let listing = cx.new(|cx| Listing::new(navigation.clone(), sources.clone(), cx));
        let search = cx.new(|cx| {
            Search::new(
                store.clone(),
                sources.clone(),
                navigation.clone(),
                listing.clone(),
                cx,
            )
        });
        let source = cx.update(|cx| {
            let source = sources
                .update(cx, |sources, cx| {
                    sources.add_host_for_test(tree.0.clone(), cx)
                })
                .expect("the temporary folder is a host source");
            let item = sources.read(cx).source(source).cloned().unwrap();
            let top = Location::root(&item);
            let fs = Arc::clone(top.fs());
            let a = fs.lookup(fs.root(), "a").unwrap().unwrap();
            let here = top.child(a, "a");
            navigation.update(cx, |navigation, cx| navigation.navigate(here.clone(), cx));
            source
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let here = navigation.read(cx).current().cloned().unwrap();
            search.update(cx, |search, _| {
                // `activate` would ask for the root's index; this test is about the time before.
                search.active = true;
                search.origin = Some(here);
                search.filters.scope = if this_folder {
                    SearchScope::Folder
                } else {
                    SearchScope::Disk
                };
            });
        });
        cx.run_until_parked();
        (search, listing, store, source)
    }

    /// Types `needle` and waits until the listing shows results.
    fn search_needle(
        cx: &mut gpui::TestAppContext,
        search: &Entity<Search>,
        listing: &Entity<Listing>,
    ) {
        cx.update(|cx| search.update(cx, |search, cx| search.set_text("needle".into(), cx)));
        let started = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            if cx.update(|cx| listing.read(cx).in_results()) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no results");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn a_volume_search_shows_the_folder_s_hits_before_the_index_exists(
        cx: &mut gpui::TestAppContext,
    ) {
        let tree = Tree::new("volume");
        let (search, listing, store, source) = scoped_env(cx, &tree, false);
        search_needle(cx, &search, &listing);
        cx.update(|cx| {
            assert!(store.read(cx).ready(source).is_none());
            let search = search.read(cx);
            // `a/b/needle.txt` only: the folders above `a` in its index are not hits, and
            // `z/needle2.txt` waits for the volume's index. The field says so.
            assert_eq!(search.last.as_ref().expect("a query ran").hits.len(), 1);
            assert_eq!(search.partial().map(|name| name.as_ref()), Some("a"));
        });
    }

    #[gpui::test]
    fn a_folder_search_finds_hits_before_the_root_index_exists(cx: &mut gpui::TestAppContext) {
        let tree = Tree::new("scoped");
        let (search, listing, store, source) = scoped_env(cx, &tree, true);
        search_needle(cx, &search, &listing);
        cx.update(|cx| assert!(search.read(cx).partial().is_none()));
        cx.update(|cx| {
            assert!(store.read(cx).ready(source).is_none());
            let search = search.read(cx);
            let Some(ScopedState::Ready(index)) = search.scoped.as_ref().map(|s| &s.state) else {
                panic!("the folder was not walked");
            };
            // Under `a` only: `a/b/needle.txt`, and its path starts at the root, so it resolves
            // from the source's root. `z/needle2.txt` is outside the folder.
            let hits = search.last.as_ref().expect("a query ran").hits.clone();
            assert_eq!(hits.len(), 1);
            let entry = hits.entry(0).unwrap();
            let names: Vec<String> = index.crumbs(entry).into_iter().map(|c| c.1).collect();
            assert_eq!(names[1..], ["a", "b", "needle.txt"]);
        });
    }

    /// A drive source rooted at `tree` and, inside it, the source `tree/a` (as Home lies in
    /// `C:\`), with the window at `tree/a` plus `below`. The drive's index is not built.
    fn covered_env(
        cx: &mut gpui::TestAppContext,
        tree: &Tree,
        below: &[&str],
        this_folder: bool,
    ) -> (
        Entity<Search>,
        Entity<Listing>,
        Entity<IndexStore>,
        SourceId,
        SourceId,
    ) {
        use super::super::navigation::Navigation;
        use gpui::AppContext as _;
        cx.executor().allow_parking();
        cx.update(|cx| cx.set_global(Settings::defaults()));
        let sources = cx.new(super::super::sources::Sources::new);
        let store = cx.new(|cx| IndexStore::new(sources.clone(), cx));
        let navigation = cx.new(|_| Navigation::new());
        let listing = cx.new(|cx| Listing::new(navigation.clone(), sources.clone(), cx));
        let search = cx.new(|cx| {
            Search::new(
                store.clone(),
                sources.clone(),
                navigation.clone(),
                listing.clone(),
                cx,
            )
        });
        let (drive, covered) = cx.update(|cx| {
            let ids = sources.update(cx, |sources, cx| {
                let drive = sources.add_host_drive_for_test(tree.0.clone(), cx);
                let covered = sources.add_host_for_test(tree.0.join("a"), cx);
                (drive.expect("a drive"), covered.expect("a covered source"))
            });
            let item = sources.read(cx).source(ids.1).cloned().unwrap();
            let mut here = Location::root(&item);
            for name in below {
                let fs = Arc::clone(here.fs());
                let node = fs.lookup(here.node(), name).unwrap().unwrap();
                here = here.child(node, name.to_string());
            }
            navigation.update(cx, |navigation, cx| navigation.navigate(here.clone(), cx));
            ids
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let here = navigation.read(cx).current().cloned().unwrap();
            search.update(cx, |search, _| {
                search.active = true;
                search.origin = Some(here);
                search.filters.scope = if this_folder {
                    SearchScope::Folder
                } else {
                    SearchScope::Disk
                };
            });
        });
        cx.run_until_parked();
        (search, listing, store, drive, covered)
    }

    /// Gives `drive` its index, built from `tree`, and waits until `covered` has its view.
    fn drive_becomes_ready(
        cx: &mut gpui::TestAppContext,
        tree: &Tree,
        store: &Entity<IndexStore>,
        drive: SourceId,
        covered: SourceId,
    ) {
        let nodes = NativeFs::new(tree.0.clone(), "T").unwrap();
        let index = build(&nodes, &AtomicBool::new(false), &mut |_| {})
            .unwrap()
            .unwrap();
        cx.update(|cx| {
            store.update(cx, |store, cx| store.set_ready_for_test(drive, index, cx));
        });
        let started = std::time::Instant::now();
        while cx.update(|cx| store.read(cx).ready(covered).is_none()) {
            cx.run_until_parked();
            assert!(started.elapsed() < Duration::from_secs(10), "no view");
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_size_search_makes_the_app_walk_a_drive_whose_index_has_no_sizes(
        cx: &mut gpui::TestAppContext,
    ) {
        let tree = Tree::new("sizeless");
        let (search, listing, store, drive, covered) = covered_env(cx, &tree, &[], false);
        drive_becomes_ready(cx, &tree, &store, drive, covered);
        cx.update(|cx| {
            store.update(cx, |store, _| store.set_sizeless_for_test(drive));
            // A name search keeps the index it has.
            assert!(store.read(cx).sized(covered).is_none());
            search.update(cx, |search, _| search.filters.size = Some(0..=u64::MAX));
        });
        search_needle(cx, &search, &listing);
        let started = std::time::Instant::now();
        while cx.update(|cx| store.read(cx).sized(covered).is_none()) {
            cx.run_until_parked();
            assert!(started.elapsed() < Duration::from_secs(10), "not walked");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn a_source_inside_a_drive_is_searched_in_the_drive_s_index(cx: &mut gpui::TestAppContext) {
        let tree = Tree::new("covered");
        let (search, listing, store, drive, covered) = covered_env(cx, &tree, &[], false);
        cx.update(|cx| assert!(store.read(cx).ready(covered).is_none()));
        drive_becomes_ready(cx, &tree, &store, drive, covered);
        search_needle(cx, &search, &listing);
        cx.update(|cx| {
            let store = store.read(cx);
            // No index, build or queue place for the covered source; it shows its drive's state.
            assert!(!store.owns_index_for_test(covered));
            assert!(matches!(store.state(covered), Some(IndexState::Ready(_))));
            let search = search.read(cx);
            let last = search.last.as_ref().expect("a query ran");
            assert!(last.index.view_root() != 0);
            assert!(store.ready(drive).unwrap().shares(&last.index));
            // `a/b/needle.txt` only: `z/needle2.txt` is in the drive but outside the source.
            assert_eq!(last.hits.len(), 1);
            let crumbs = last.index.crumbs(last.hits.entry(0).unwrap());
            let root = store.ready(covered).unwrap().crumbs(last.index.view_root());
            assert_eq!(root.len(), 1);
            assert_eq!(crumbs[0], root[0]);
            let names: Vec<&str> = crumbs.iter().map(|c| c.1.as_str()).collect();
            assert_eq!(names[1..], ["b", "needle.txt"]);
        });
    }

    #[gpui::test]
    fn a_folder_search_in_a_covered_source_walks_until_the_drive_is_ready(
        cx: &mut gpui::TestAppContext,
    ) {
        let tree = Tree::new("covered-walk");
        let (search, listing, store, drive, covered) = covered_env(cx, &tree, &["b"], true);
        search_needle(cx, &search, &listing);
        cx.update(|cx| {
            assert!(store.read(cx).ready(covered).is_none());
            let search = search.read(cx);
            assert!(matches!(
                search.scoped.as_ref().map(|s| &s.state),
                Some(ScopedState::Ready(_))
            ));
            assert_eq!(search.last.as_ref().expect("a query ran").hits.len(), 1);
        });
        drive_becomes_ready(cx, &tree, &store, drive, covered);
        cx.update(|cx| {
            let search = search.read(cx);
            // The query ran again on the drive's index and the walk's index is let go.
            let last = search.last.as_ref().expect("a query ran");
            assert!(last.index.view_root() != 0);
            assert_eq!(last.hits.len(), 1);
            assert!(search.scoped.is_none());
        });
    }

    #[gpui::test]
    fn a_result_of_an_older_generation_is_dropped(cx: &mut gpui::TestAppContext) {
        let tree = Tree::new("stale");
        let (search, listing, _store, _source) = scoped_env(cx, &tree, true);
        let nodes = NativeFs::new(tree.0.clone(), "T").unwrap();
        let index = Arc::new(
            build(&nodes, &AtomicBool::new(false), &mut |_| {})
                .unwrap()
                .unwrap(),
        );
        cx.update(|cx| {
            search.update(cx, |search, cx| {
                let query = make_query("needle", &Filters::default(), None);
                let hits = index.search(&query, None, &AtomicBool::new(false)).unwrap();
                search.generation = 5;
                search.apply_hits(4, Arc::clone(&index), query, hits, None, cx);
            });
            assert!(!listing.read(cx).in_results());
        });
    }
}
