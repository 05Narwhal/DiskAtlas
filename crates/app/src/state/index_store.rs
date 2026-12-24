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

//! The search indexes of the process (X2 P7): one store for every window. Two windows searching
//! one place share one index, one dictionary set, one build queue and one memory budget; each
//! window's [`Search`](super::search::Search) keeps only its text, filters and running query.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::NodeId;
use disk_atlas_lib::search::dict::Dictionaries;
use disk_atlas_lib::search::{Index, KindTotals, MetaCache};
use disk_atlas_lib::sizes::watch::Watcher;
use disk_atlas_lib::sys::Background;
use gpui::{Context, Entity, EntityId, EventEmitter, SharedString, Subscription, Task};

use super::index_service::{self, Failure, Mirror, Refreshed};
use super::index_trace;
use super::index_watch::{self, Live, POLL, Plan, REFRESH_EVERY, RefreshJob};
use super::search::{
    HostMeta, INDEX_BUDGET, META_FILE, PROGRESS_INTERVAL, cache_sibling, failure_text,
    find_by_names, index_on_open, indexable, indexed_on_open, load_meta, run_job, save_live_index,
};
use super::settings::Settings;
use super::sources::{Source, SourceGroup, SourceId, SourceKind, Sources, SourcesEvent};

/// Where a source's index stands.
pub enum IndexState {
    /// Not built yet; the source is queued.
    Absent,
    /// A build is running; this many entries have been scanned.
    Building { entries: u64 },
    /// Ready to search.
    Ready(Arc<Index>),
    /// The index could not be built. The text says why, for the user.
    Failed(SharedString),
}

/// The metadata cache of files, loaded on first use and shared with the running queries.
pub type SharedMeta = Arc<Mutex<Option<MetaCache>>>;

/// What changed in the [`IndexStore`].
pub enum IndexEvent {
    /// A state, a count or a dictionary changed: fields and footers redraw.
    Changed,
    /// An index was built or loaded: the folder sizes of the volume can be worked out from it.
    Ready {
        /// The source the index belongs to.
        source: SourceId,
        /// The index, finished.
        index: Arc<Index>,
    },
    /// A build for `source` ended (ready, failed or gone): a window searching it runs its query.
    Finished(SourceId),
    /// A ready index was dropped (for the budget, or to be built again): a window that keeps its
    /// hits for narrowing lets them go.
    Dropped(Arc<Index>),
}

impl EventEmitter<IndexEvent> for IndexStore {}

/// What a window tells the store: where it is and what it waits for.
#[derive(Default)]
struct Window {
    /// The source its navigation shows.
    current: Option<SourceId>,
    /// Its folder listing is loading: builds wait for it, unless somebody is searching.
    loading: bool,
    /// When that listing started loading: builds wait for it only [`LISTING_HOLD`] (X5 S2).
    loading_since: Option<Instant>,
    /// A search is on.
    searching: bool,
}

/// How long a folder listing holds back the index builds (X5 S2). The hold lets the first
/// listing have the disk to itself; a listing that never ends (a folder on a device that stopped
/// answering) no longer holds every build of the process for good.
const LISTING_HOLD: Duration = Duration::from_secs(2);

/// Where a volume's index stands, for the storage bar (X5 S2, read by lane L).
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "the storage bar (lane L) is the reader")]
pub enum VolumePhase {
    /// Queued behind another build (or held for the first listing).
    Waiting,
    /// Being built or loaded: `entries` read so far, `fraction` 0.0..=0.99 when the total is
    /// known from a saved index.
    Building { entries: u64, fraction: Option<f32> },
    /// Ready to search.
    Ready,
    /// Could not be built.
    Failed,
}

/// A volume's index state and the file bytes per kind class of the whole volume (X5 S2).
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "the storage bar (lane L) is the reader")]
pub struct VolumeProgress {
    pub phase: VolumePhase,
    /// The category sizes of the volume's last ready index. Kept when the index itself is
    /// dropped for the memory budget, so the bar keeps its parts; `None` until a first index
    /// is ready, and for an index from the index service (it has no file sizes).
    pub kinds: Option<KindTotals>,
}

/// The indexes, their dictionaries, the build queue and the budget.
pub struct IndexStore {
    sources: Entity<Sources>,
    indexes: HashMap<SourceId, IndexState>,
    /// The values each ready index holds, for suggestions.
    dicts: HashMap<SourceId, Arc<Dictionaries>>,
    /// The camera and lens values of the picture files of each ready index, read from the
    /// metadata cache (X4 S3). Each index has its own: a value read on another volume is not
    /// here.
    pictures: HashMap<SourceId, Arc<Dictionaries>>,
    /// The tasks that work out `pictures`, one per index; a newer one replaces the older.
    picture_tasks: HashMap<SourceId, Task<()>>,
    /// The metadata cache of files (Created and picture tags), loaded on first use.
    meta_cache: SharedMeta,
    /// When each index was last searched (a counter), for the budget.
    used: HashMap<SourceId, u64>,
    clock: u64,
    queue: BuildQueue,
    /// The source whose build holds the queue: queued builds run one at a time. A source a window
    /// is searching builds beside it ([`Self::start_next`]) and is only in `build_tasks`.
    running: Option<SourceId>,
    build_tasks: HashMap<SourceId, BuildJob>,
    /// Why each queued source is waiting to build, for the trace.
    why: HashMap<SourceId, &'static str>,
    /// How far each running build is, 0.0..=0.99, never going back (W17).
    fractions: HashMap<SourceId, f32>,
    next_serial: u64,
    /// The live watching of each ready local-drive index (X3 S3).
    live: HashMap<SourceId, Live>,
    next_live: u64,
    /// Each host source that lies inside a local drive source, with that drive (S3): it is
    /// searched in the drive's index and never builds one of its own.
    covers: HashMap<SourceId, SourceId>,
    /// The re-rooted views of the drives' ready indexes, by covered source, with the drive each
    /// was cut from. Views share the drive's arrays, so they never count for the budget.
    views: HashMap<SourceId, (SourceId, Arc<Index>)>,
    /// The drives whose ready index came from the index service (X3 S4): kept current from its
    /// journal changes instead of the watcher, and without file sizes.
    service: HashMap<SourceId, ServiceLive>,
    /// The drives the app watches itself while it looks for the service to take them over.
    awaiting: HashMap<SourceId, RefreshJob>,
    /// Sources the service failed for: they use the scan, the cache and the watcher.
    no_service: HashSet<SourceId>,
    /// The saved entry count of each build that has counted nothing yet: its saved index is
    /// loading (X8 B3).
    loading: HashMap<SourceId, u64>,
    /// The tasks that cut the views of each drive's index.
    view_tasks: HashMap<SourceId, Task<()>>,
    /// The windows, by the id of their `Search`.
    windows: HashMap<EntityId, Window>,
    /// The category sizes of each volume's last ready index (X5 S2), kept across budget drops.
    kinds: HashMap<SourceId, KindTotals>,
    /// The tasks that work out `kinds`, one per volume; a newer one replaces the older.
    kind_tasks: HashMap<SourceId, Task<()>>,
    /// Wakes the queue when the listing hold runs out (X5 S2).
    hold_wake: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// The index service's changes for one drive's ready index (X3 S4).
struct ServiceLive {
    /// Tells a stale callback from the current one.
    token: u64,
    drive: char,
    /// The root's name, for the index built from the mirror.
    name: String,
    /// The drive's tree; `None` while a refresh has it.
    mirror: Option<Mirror>,
    last_start: Option<Instant>,
    /// The gap between asks, from the index's size.
    every: Duration,
    /// Since when no ask has reached the service.
    unreachable_since: Option<Instant>,
    job: Option<RefreshJob>,
    _poll: Task<()>,
}

/// A build in flight: its tasks and the flag that stops it.
struct BuildJob {
    serial: u64,
    cancel: Arc<AtomicBool>,
    _build: Task<()>,
    _progress: Task<()>,
}

impl Drop for BuildJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl IndexStore {
    /// Creates the store and queues the indexes of the sources already listed.
    pub fn new(sources: Entity<Sources>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.subscribe(
                &sources,
                |this, _sources, event: &SourcesEvent, cx| match event {
                    SourcesEvent::Changed => this.sync_sources(cx),
                    // Writing was turned off: the volume changed under its index (X9 C6b).
                    SourcesEvent::VolumeWritten(source) => this.rebuild(*source, cx),
                    SourcesEvent::Selected(_)
                    | SourcesEvent::Replaced { .. }
                    | SourcesEvent::Removed(_)
                    | SourcesEvent::Reread(_)
                    | SourcesEvent::WritingChanged
                    | SourcesEvent::Notice { .. } => {}
                },
            ),
            // "Read disks when opened" turned on queues the volumes that are listed.
            cx.observe_global::<Settings>(|this, cx| this.sync_sources(cx)),
            // A refreshed index not saved yet is saved on the way out (X4 S2).
            cx.on_app_quit(|this, cx| this.save_dirty_on_quit(cx)),
        ];
        let mut store = Self {
            sources,
            indexes: HashMap::new(),
            dicts: HashMap::new(),
            pictures: HashMap::new(),
            picture_tasks: HashMap::new(),
            meta_cache: Arc::default(),
            used: HashMap::new(),
            clock: 0,
            queue: BuildQueue::default(),
            running: None,
            build_tasks: HashMap::new(),
            why: HashMap::new(),
            fractions: HashMap::new(),
            next_serial: 0,
            live: HashMap::new(),
            next_live: 0,
            covers: HashMap::new(),
            views: HashMap::new(),
            service: HashMap::new(),
            awaiting: HashMap::new(),
            no_service: HashSet::new(),
            loading: HashMap::new(),
            view_tasks: HashMap::new(),
            windows: HashMap::new(),
            kinds: HashMap::new(),
            kind_tasks: HashMap::new(),
            hold_wake: None,
            _subscriptions: subscriptions,
        };
        store.sync_sources(cx);
        store.load_meta_cache(cx);
        store
    }

    /// Saves, on the background executor, the live indexes that changed since their last save.
    /// The returned future ends when the saves have; the app waits for it only for GPUI's short
    /// shutdown time, and a save cut short leaves its temporary file, never a torn cache file
    /// (the cache is written beside itself and renamed).
    fn save_dirty_on_quit(
        &mut self,
        cx: &mut Context<Self>,
    ) -> impl std::future::Future<Output = ()> + use<> {
        let mut saves = Vec::new();
        for (source, live) in &mut self.live {
            if !live.unsaved || live.job.is_some() {
                continue;
            }
            if let (Some(IndexState::Ready(index)), Some(dicts)) =
                (self.indexes.get(source), self.dicts.get(source))
            {
                live.unsaved = false;
                let (index, dicts) = (Arc::clone(index), Arc::clone(dicts));
                index_trace::line(|| {
                    format!("source {source:?}: saving the changed index on quit")
                });
                saves.push(
                    cx.background_executor()
                        .spawn(async move { save_live_index(&index, &dicts) }),
                );
            }
        }
        async move {
            for save in saves {
                save.await;
            }
        }
    }

    /// Where the index of `source` stands. `None` for a source that is not indexed (and for a
    /// host source nobody searched yet).
    ///
    /// A source inside a local drive has no state of its own: it shows its drive's.
    pub fn state(&self, source: SourceId) -> Option<&IndexState> {
        self.indexes.get(&source).or_else(|| {
            self.covers
                .get(&source)
                .and_then(|drive| self.indexes.get(drive))
        })
    }

    /// How far the build of `source`'s index is, from 0.0 to 0.99 (it never reaches 1: the
    /// index is ready then), for "Indexing... 43 %". `None` when no build is running for it or
    /// its drive, and when the total is not known: the total is the entry count of the volume's
    /// previous saved index, so a volume never indexed before has none. Never goes back.
    /// A source inside a drive reports its drive's progress, as [`state`](Self::state) does.
    pub fn progress(&self, source: SourceId) -> Option<f32> {
        let id = if self.indexes.contains_key(&source) {
            source
        } else {
            *self.covers.get(&source)?
        };
        match self.indexes.get(&id)? {
            IndexState::Building { .. } => self.fractions.get(&id).copied(),
            _ => None,
        }
    }

    /// The entry count of the saved index being loaded for `source` (or its drive), while
    /// its build has counted nothing yet (X8 B3).
    pub fn loading_saved(&self, source: SourceId) -> Option<u64> {
        let id = self.covers.get(&source).copied().unwrap_or(source);
        self.loading.get(&id).copied()
    }

    /// True while the ready index of `source` (or its drive) is a saved one that has not been
    /// brought up to date yet (X8 B3).
    pub fn catching_up(&self, source: SourceId) -> bool {
        let id = self.covers.get(&source).copied().unwrap_or(source);
        self.live.get(&id).is_some_and(|live| live.catching_up)
    }

    /// Where the index of `source` (or of the drive holding it) stands, and the volume's
    /// category sizes (X5 S2). `None` for a source that is not indexed.
    #[allow(dead_code, reason = "the storage bar (lane L) is the caller")]
    pub fn volume_progress(&self, source: SourceId) -> Option<VolumeProgress> {
        let id = self.covers.get(&source).copied().unwrap_or(source);
        let phase = match self.indexes.get(&id)? {
            IndexState::Absent => VolumePhase::Waiting,
            IndexState::Building { entries } => VolumePhase::Building {
                entries: *entries,
                fraction: self.fractions.get(&id).copied(),
            },
            IndexState::Ready(_) => VolumePhase::Ready,
            IndexState::Failed(_) => VolumePhase::Failed,
        };
        Some(VolumeProgress {
            phase,
            kinds: self.kinds.get(&id).copied(),
        })
    }

    /// Works out, on the background executor, the category sizes of `source`'s new ready
    /// `index` and keeps them (X5 S2). An index from the service has no sizes: none are kept.
    fn cut_kinds(&mut self, source: SourceId, index: Arc<Index>, cx: &mut Context<Self>) {
        if self.service.contains_key(&source) {
            self.kinds.remove(&source);
            self.kind_tasks.remove(&source);
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            let totals = cx
                .background_executor()
                .spawn(async move { index.kind_totals(index.view_root()) })
                .await;
            this.update(cx, |this, cx| {
                this.kind_tasks.remove(&source);
                if this.indexes.contains_key(&source) {
                    this.kinds.insert(source, totals);
                    cx.emit(IndexEvent::Changed);
                }
            })
            .ok();
        });
        // Replacing the old task stops it.
        self.kind_tasks.insert(source, task);
    }

    /// The finished index of `source`, shared; `None` until it is ready.
    ///
    /// For a source inside a local drive, the view of the drive's ready index rooted at it
    /// (S3), once the drive's index is ready and the view is cut.
    pub fn ready(&self, source: SourceId) -> Option<Arc<Index>> {
        match self.indexes.get(&source) {
            Some(IndexState::Ready(index)) => Some(Arc::clone(index)),
            Some(_) => None,
            None => {
                let (drive, view) = self.views.get(&source)?;
                match self.indexes.get(drive) {
                    Some(IndexState::Ready(index)) if view.shares(index) => Some(Arc::clone(view)),
                    _ => None,
                }
            }
        }
    }

    /// The ready index of `source` when it holds file sizes. An index from the index service has
    /// none: its totals would read as empty, so this is `None` for it (Settings, Storage then
    /// walks the drive instead).
    pub fn sized(&self, source: SourceId) -> Option<Arc<Index>> {
        let drive = self.covers.get(&source).copied().unwrap_or(source);
        if self.service.contains_key(&drive) {
            return None;
        }
        self.ready(source)
    }

    /// The bytes and files per kind class in the ready index of `source`: `within` is a folder
    /// as a path of names down from the index root (the root's own name left out), `None` for
    /// the whole root. `None` when there is no ready index or no such folder in it. Linear in
    /// the folder's subtree: call it off the UI thread.
    #[allow(dead_code, reason = "the storage bar (lane L) is the caller")]
    pub fn kind_totals(&self, source: SourceId, within: Option<&Path>) -> Option<KindTotals> {
        let index = self.sized(source)?;
        let at = match within {
            None => index.view_root(),
            Some(path) => {
                let names: Vec<String> = path
                    .components()
                    .filter_map(|part| match part {
                        std::path::Component::Normal(name) => {
                            Some(name.to_string_lossy().into_owned())
                        }
                        _ => None,
                    })
                    .collect();
                find_by_names(&index, &names)?
            }
        };
        Some(index.kind_totals(at))
    }

    /// Makes `index` the ready index of `drive` and cuts the views of the sources inside it.
    #[cfg(test)]
    pub(super) fn set_ready_for_test(
        &mut self,
        drive: SourceId,
        index: Index,
        cx: &mut Context<Self>,
    ) {
        self.indexes
            .insert(drive, IndexState::Ready(Arc::new(index)));
        self.refresh_views(drive, cx);
    }

    /// True when `source` has an index, a build or a place in the queue of its own.
    #[cfg(test)]
    pub(super) fn owns_index_for_test(&self, source: SourceId) -> bool {
        self.indexes.contains_key(&source)
            || self.build_tasks.contains_key(&source)
            || self.queue.waiting.contains(&source)
    }

    /// What the field suggests for a search over `sources` (X4 W6): for each, the values its
    /// index holds and the picture values of its files, nothing from any other volume. A source
    /// inside a drive counts as the drive. One whose dictionaries are not ready yet contributes
    /// nothing, so with none ready the field offers only what was typed as a tag.
    pub fn dictionaries(&self, sources: &[SourceId]) -> Vec<Arc<Dictionaries>> {
        let mut seen: Vec<SourceId> = Vec::new();
        let mut out = Vec::new();
        for source in sources {
            let owner = self.covers.get(source).copied().unwrap_or(*source);
            if seen.contains(&owner) {
                continue;
            }
            seen.push(owner);
            out.extend(self.dicts.get(&owner).map(Arc::clone));
            out.extend(self.pictures.get(&owner).map(Arc::clone));
        }
        out
    }

    /// The metadata cache a query reads and extends.
    pub fn meta(&self) -> SharedMeta {
        Arc::clone(&self.meta_cache)
    }

    /// Works out, on the background executor, the camera and lens values of the picture files of
    /// `source`'s index from the metadata cache, and keeps them for the field's suggestions.
    /// Called when the index is built, replaced or refined (the cache grew), and when the saved
    /// cache has loaded. A source inside a drive means the drive. Inside a disk there are no
    /// picture values (nothing is read from them).
    pub fn refresh_pictures(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let source = self.covers.get(&source).copied().unwrap_or(source);
        let Some(IndexState::Ready(index)) = self.indexes.get(&source) else {
            self.pictures.remove(&source);
            self.picture_tasks.remove(&source);
            return;
        };
        let Some(root) = self
            .sources
            .read(cx)
            .host_root(source)
            .map(Path::to_path_buf)
        else {
            self.pictures.remove(&source);
            return;
        };
        let index = Arc::clone(index);
        let cache = Arc::clone(&self.meta_cache);
        let task = cx.spawn(async move |this, cx| {
            let searched = Arc::clone(&index);
            let built = cx
                .background_executor()
                .spawn(async move {
                    let guard = cache.lock().ok()?;
                    let records = guard.as_ref()?;
                    let from = HostMeta {
                        index: Arc::clone(&searched),
                        root,
                    };
                    Some(Dictionaries::pictures_of(&searched, records, &from))
                })
                .await;
            this.update(cx, |this, cx| {
                this.pictures_ready(source, &index, built, cx)
            })
            .ok();
        });
        // Replacing the old task stops it.
        self.picture_tasks.insert(source, task);
    }

    /// The picture values of `index` are worked out: keep them unless that index was replaced
    /// meanwhile. `None`: the cache is not loaded yet (the load asks again).
    fn pictures_ready(
        &mut self,
        source: SourceId,
        index: &Arc<Index>,
        built: Option<Dictionaries>,
        cx: &mut Context<Self>,
    ) {
        let current = matches!(
            self.indexes.get(&source),
            Some(IndexState::Ready(now)) if Arc::ptr_eq(now, index)
        );
        if !current {
            return;
        }
        if let Some(built) = built {
            self.pictures.insert(source, Arc::new(built));
            cx.emit(IndexEvent::Changed);
        }
    }

    /// [`Self::refresh_pictures`] for every ready index.
    fn refresh_all_pictures(&mut self, cx: &mut Context<Self>) {
        let ready: Vec<SourceId> = self
            .indexes
            .iter()
            .filter(|(_, state)| matches!(state, IndexState::Ready(_)))
            .map(|(id, _)| *id)
            .collect();
        for source in ready {
            self.refresh_pictures(source, cx);
        }
    }

    /// Notes that `source`'s index was just searched, for the budget.
    pub fn touch(&mut self, source: SourceId) {
        self.clock += 1;
        self.used.insert(source, self.clock);
        if let Some(drive) = self.covers.get(&source) {
            self.used.insert(*drive, self.clock);
        }
    }

    /// A window reports where it is. Its source goes first in the queue, and a build held back
    /// for the first listing starts when every window is done loading.
    pub fn report(
        &mut self,
        window: EntityId,
        current: Option<SourceId>,
        loading: bool,
        searching: bool,
        cx: &mut Context<Self>,
    ) {
        let slot = self.windows.entry(window).or_default();
        let moved = slot.current != current;
        // A listing that goes on loading keeps the time it started.
        let loading_since = match (loading, slot.loading_since) {
            (true, Some(at)) if !moved => Some(at),
            (true, _) => Some(Instant::now()),
            (false, _) => None,
        };
        *slot = Window {
            current,
            loading,
            loading_since,
            searching,
        };
        if let Some(source) = current {
            let owner = self.covers.get(&source).copied().unwrap_or(source);
            // X5 S2: an index dropped for the memory budget is `Absent` and in no queue. Shown
            // again, it is built (or loaded) again; before, it stayed absent for good, and its
            // drive's storage bar had no parts.
            if matches!(self.indexes.get(&owner), Some(IndexState::Absent))
                && !self.queue.waiting.contains(&owner)
            {
                self.queue.push(owner);
                self.why.entry(owner).or_insert("shown again after a drop");
            }
            if moved {
                self.queue.prioritize(owner);
            }
        }
        self.start_next(cx);
    }

    /// A window is gone. A build its listing held back may start now (X5 S2: before, nothing
    /// woke the queue when the last loading window closed).
    pub fn forget_window(&mut self, window: EntityId, cx: &mut Context<Self>) {
        self.windows.remove(&window);
        self.start_next(cx);
    }

    /// The sources the windows are at; a source inside a drive counts as the drive, whose index
    /// answers it.
    fn currents(&self) -> impl Iterator<Item = SourceId> + '_ {
        self.windows
            .values()
            .filter_map(|window| window.current)
            .map(|source| self.covers.get(&source).copied().unwrap_or(source))
    }

    /// Reads the saved picture metadata once, in the background; then the picture values of the
    /// indexes that are ready by then are worked out.
    fn load_meta_cache(&mut self, cx: &mut Context<Self>) {
        let cache = Arc::clone(&self.meta_cache);
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let file = cache_sibling("meta").map(|dir| dir.join(META_FILE))?;
                    let loaded = load_meta(&file)?;
                    let mut guard = cache.lock().ok()?;
                    guard.get_or_insert(loaded);
                    Some(())
                })
                .await;
            if loaded.is_some() {
                this.update(cx, |this, cx| this.refresh_all_pictures(cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Drops the least recently searched ready indexes, never `keep`, until the rest fit
    /// [`INDEX_BUDGET`].
    fn enforce_budget(&mut self, keep: &HashSet<SourceId>, cx: &mut Context<Self>) {
        loop {
            let held: Vec<(SourceId, usize)> = self
                .indexes
                .iter()
                .filter_map(|(id, state)| match state {
                    IndexState::Ready(index) => Some((*id, index.heap_bytes())),
                    _ => None,
                })
                .collect();
            if held.iter().map(|(_, bytes)| bytes).sum::<usize>() <= INDEX_BUDGET {
                return;
            }
            let victim = held
                .iter()
                .filter(|(id, _)| !keep.contains(id))
                .min_by_key(|(id, _)| self.used.get(id).copied().unwrap_or(0))
                .map(|(id, _)| *id);
            let Some(victim) = victim else {
                return;
            };
            tracing::info!(
                ?victim,
                "search index dropped to stay within its memory budget"
            );
            if let Some(IndexState::Ready(dropped)) = self.indexes.get(&victim) {
                cx.emit(IndexEvent::Dropped(Arc::clone(dropped)));
            }
            self.drop_views(victim, cx);
            self.stop_live(victim, cx);
            self.indexes.insert(victim, IndexState::Absent);
            self.dicts.remove(&victim);
            self.pictures.remove(&victim);
            self.picture_tasks.remove(&victim);
            self.used.remove(&victim);
        }
    }

    /// Follows the list of sources: queues new volumes, forgets the ones that are gone.
    fn sync_sources(&mut self, cx: &mut Context<Self>) {
        let on_open = index_on_open(cx);
        let sources = self.sources.read(cx);
        let covers: HashMap<SourceId, SourceId> = sources
            .items()
            .iter()
            .filter_map(|source| Some((source.id, sources.covering_drive(source.id)?.0)))
            .collect();
        let listed: Vec<(SourceId, bool)> = sources
            .items()
            .iter()
            .map(|source| {
                // Tests list the machine's real drive letters too; indexing them at launch made
                // every GPUI test scan C:\ and write the user's index cache.
                let drive = !cfg!(test) && sources.is_local_drive(source.id);
                (source.id, indexed_on_open(source, on_open, drive))
            })
            .collect();
        let present: HashSet<SourceId> = listed.iter().map(|(id, _)| *id).collect();

        let gone: Vec<SourceId> = self
            .indexes
            .keys()
            .chain(self.build_tasks.keys())
            // A source that has just been covered by a drive (its Volumes row, listed before the
            // host roots were) gives up the index or build it had started: it shows the drive's.
            .filter(|id| !present.contains(id) || covers.contains_key(id))
            .copied()
            .collect();
        // A volume opened by two routes (its drive and its Volumes row) is one volume with one
        // index: say so once, naming the id (Y1 V1).
        for (id, drive) in &covers {
            if !self.covers.contains_key(id) && sources.same_volume_drive(*id) == Some(*drive) {
                index_trace::line(|| {
                    format!("source {id:?} answered from source {drive:?}: one volume, one index")
                });
            }
        }
        self.covers = covers;
        // A source that left, or is no longer inside that drive, loses its view.
        let stale: Vec<SourceId> = self
            .views
            .iter()
            .filter(|(id, (drive, _))| self.covers.get(*id) != Some(drive))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some((_, view)) = self.views.remove(&id) {
                cx.emit(IndexEvent::Dropped(view));
            }
        }
        for id in gone {
            self.drop_views(id, cx);
            if let Some(IndexState::Ready(dropped)) = self.indexes.remove(&id) {
                cx.emit(IndexEvent::Dropped(dropped));
            }
            self.stop_live(id, cx);
            self.awaiting.remove(&id);
            self.dicts.remove(&id);
            self.pictures.remove(&id);
            self.picture_tasks.remove(&id);
            self.kinds.remove(&id);
            self.kind_tasks.remove(&id);
            self.used.remove(&id);
            self.loading.remove(&id);
            self.queue.remove(id);
            // Dropping the job sets its cancel flag.
            self.build_tasks.remove(&id);
            if self.running == Some(id) {
                self.running = None;
            }
        }

        for (id, eager) in listed {
            if eager
                && !self.covers.contains_key(&id)
                && !self.indexes.contains_key(&id)
                && self.sources.read(cx).may_scan(id)
            {
                self.indexes.insert(id, IndexState::Absent);
                self.queue.push(id);
                self.why.entry(id).or_insert("listed at start");
            }
        }
        let currents: Vec<SourceId> = self.currents().collect();
        for current in currents {
            self.queue.prioritize(current);
        }
        // A source that came inside a drive whose index is ready gets its view.
        let missing: HashSet<SourceId> = self
            .covers
            .iter()
            .filter(|(id, _)| !self.views.contains_key(*id))
            .map(|(_, drive)| *drive)
            .filter(|drive| matches!(self.indexes.get(drive), Some(IndexState::Ready(_))))
            .collect();
        for drive in missing {
            self.refresh_views(drive, cx);
        }
        cx.emit(IndexEvent::Changed);
        self.start_next(cx);
    }

    /// Cuts, on the background executor (finding a folder by name is linear), the view of the
    /// ready index of `drive` for each host source inside it, then lets the windows searching
    /// those sources run their query again.
    fn refresh_views(&mut self, drive: SourceId, cx: &mut Context<Self>) {
        let Some(IndexState::Ready(index)) = self.indexes.get(&drive) else {
            return;
        };
        let index = Arc::clone(index);
        let targets: Vec<(SourceId, Vec<String>, NodeId, String)> = {
            let sources = self.sources.read(cx);
            sources
                .items()
                .iter()
                .filter_map(|source| {
                    let (at, names) = sources.covering_drive(source.id)?;
                    // The root a `Location` of the source starts with.
                    (at == drive)
                        .then(|| (source.id, names, source.fs.root(), source.label.to_string()))
                })
                .collect()
        };
        if targets.is_empty() {
            self.view_tasks.remove(&drive);
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            let base = Arc::clone(&index);
            let views = cx
                .background_executor()
                .spawn(async move {
                    targets
                        .into_iter()
                        .map(|(id, names, node, name)| {
                            let view = find_by_names(&base, &names)
                                .and_then(|at| base.view_below(at, node, &name));
                            (id, view)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| this.views_cut(drive, &index, views, cx))
                .ok();
        });
        // Replacing the old task stops it.
        self.view_tasks.insert(drive, task);
    }

    /// The views of `drive`'s index `index` are cut: keep them, unless that index was replaced
    /// meanwhile.
    fn views_cut(
        &mut self,
        drive: SourceId,
        index: &Arc<Index>,
        views: Vec<(SourceId, Option<Index>)>,
        cx: &mut Context<Self>,
    ) {
        let current = matches!(self.indexes.get(&drive), Some(IndexState::Ready(now)) if Arc::ptr_eq(now, index));
        if !current {
            return;
        }
        for (id, view) in views {
            if self.covers.get(&id) != Some(&drive) {
                continue;
            }
            match view {
                Some(view) => {
                    self.views.insert(id, (drive, Arc::new(view)));
                }
                None => {
                    if let Some((_, old)) = self.views.remove(&id) {
                        cx.emit(IndexEvent::Dropped(old));
                    }
                }
            }
            cx.emit(IndexEvent::Finished(id));
        }
    }

    /// Forgets the views cut from `drive`'s index: it is dropped, replaced or gone.
    fn drop_views(&mut self, drive: SourceId, cx: &mut Context<Self>) {
        self.view_tasks.remove(&drive);
        let cut: Vec<SourceId> = self
            .views
            .iter()
            .filter(|(_, (from, _))| *from == drive)
            .map(|(id, _)| *id)
            .collect();
        for id in cut {
            if let Some((_, view)) = self.views.remove(&id) {
                cx.emit(IndexEvent::Dropped(view));
            }
        }
    }

    /// Makes sure `source` has, or is about to get, an index, and moves it up the queue.
    pub fn want(&mut self, source: SourceId, cx: &mut Context<Self>) {
        // A source inside a local drive is answered from the drive's index (S3): that one is
        // wanted, and none is queued for the source.
        if let Some((drive, _)) = self.sources.read(cx).covering_drive(source) {
            self.covers.insert(source, drive);
            if !matches!(self.indexes.get(&drive), Some(IndexState::Ready(_))) {
                self.want(drive, cx);
            } else if !self.views.contains_key(&source) {
                self.refresh_views(drive, cx);
            }
            return;
        }
        if !self.sources.read(cx).may_scan(source) {
            return;
        }
        if !self.indexes.contains_key(&source) {
            let can_index = self.sources.read(cx).source(source).is_some_and(indexable);
            if !can_index {
                return;
            }
            self.indexes.insert(source, IndexState::Absent);
            self.queue.push(source);
            self.why.entry(source).or_insert("wanted by a window");
        }
        if matches!(self.indexes.get(&source), Some(IndexState::Absent)) {
            // Dropped for the memory budget: built or loaded again.
            self.queue.push(source);
            self.why
                .entry(source)
                .or_insert("wanted again after a drop");
        }
        self.queue.prioritize(source);
        cx.emit(IndexEvent::Changed);
        self.start_next(cx);
    }

    /// Builds the index of `source` again: its volume changed under the old one. The old index
    /// and its saved copy (which no longer matches the volume's identity) are not used.
    pub fn rebuild(&mut self, source: SourceId, cx: &mut Context<Self>) {
        if self.running == Some(source) {
            return;
        }
        let Some(IndexState::Ready(old)) = self.indexes.get(&source) else {
            return;
        };
        cx.emit(IndexEvent::Dropped(Arc::clone(old)));
        self.drop_views(source, cx);
        self.stop_live(source, cx);
        self.indexes.insert(source, IndexState::Absent);
        self.queue.push(source);
        self.why.insert(source, "rebuild asked");
        self.queue.prioritize(source);
        cx.emit(IndexEvent::Changed);
        self.start_next(cx);
    }

    /// Starts the queued builds that are due. A source a window is searching never waits behind
    /// a build already running: a drive's takes minutes, and a search in a small image waited
    /// for all of it with nothing shown (Y5 D1). It starts beside the running one, and so does
    /// an opened image or archive that is only shown, whose storage bar is waiting.
    fn start_next(&mut self, cx: &mut Context<Self>) {
        let searched: Vec<SourceId> = self
            .windows
            .values()
            .filter(|window| window.searching)
            .filter_map(|window| window.current)
            .map(|source| self.covers.get(&source).copied().unwrap_or(source))
            .collect();
        // A free queue takes what is being searched first, so no other scan starts beside it.
        for &id in &searched {
            self.queue.prioritize(id);
        }
        self.start_queued(cx);
        let mut beside = searched;
        if !self.listing_holds(cx) {
            let sources = self.sources.read(cx);
            beside.extend(self.currents().filter(|&id| {
                sources.source(id).is_some_and(|source| {
                    matches!(
                        source.group,
                        SourceGroup::DiskImages | SourceGroup::Archives
                    )
                })
            }));
        }
        for id in beside {
            if self.queue.waiting.contains(&id) {
                self.queue.remove(id);
                self.start(id, cx);
            }
        }
    }

    /// Whether builds still wait for a folder listing; arms the timer that wakes the queue when
    /// the wait runs out. Somebody searching ends the wait.
    fn listing_holds(&mut self, cx: &mut Context<Self>) -> bool {
        if self.windows.values().any(|window| window.searching) {
            return false;
        }
        let now = Instant::now();
        // X5 S2: a listing holds the builds for LISTING_HOLD at most, and a timer wakes the
        // queue when the hold runs out (before, a listing that never ended held every build).
        let hold = self
            .windows
            .values()
            .filter(|window| window.loading)
            .filter_map(|window| window.loading_since)
            .map(|since| LISTING_HOLD.saturating_sub(now.duration_since(since)))
            .filter(|left| !left.is_zero())
            .max();
        let Some(left) = hold else {
            return false;
        };
        if !self.queue.waiting.is_empty() && self.hold_wake.is_none() {
            index_trace::line(|| format!("builds held {} ms for a listing", left.as_millis()));
            self.hold_wake = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(left).await;
                this.update(cx, |this, cx| {
                    this.hold_wake = None;
                    this.start_next(cx);
                })
                .ok();
            }));
        }
        true
    }

    /// Starts the build of the queued source `id`; false when the source is gone.
    fn start(&mut self, id: SourceId, cx: &mut Context<Self>) -> bool {
        let Some(source) = self.sources.read(cx).source(id).cloned() else {
            self.indexes.remove(&id);
            return false;
        };
        self.start_build(source, cx);
        true
    }

    /// Starts the first queued build if none holds the queue. Until the folders shown have been
    /// listed, only a build the user asked for by searching starts.
    fn start_queued(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listing_holds(cx) {
            return;
        }
        while let Some(id) = self.queue.pop() {
            if self.start(id, cx) {
                self.running = Some(id);
                return;
            }
        }
    }

    /// The drive letter to ask the index service about for `source`: a whole local drive, with
    /// the setting on, that the service has not failed for. Never in tests (they must not
    /// reach a service installed on the machine that runs them).
    fn service_drive(&self, source: SourceId, cx: &Context<Self>) -> Option<char> {
        if cfg!(test) || self.no_service.contains(&source) {
            return None;
        }
        let on = cx
            .try_global::<Settings>()
            .is_none_or(|settings| settings.bool_of("use_index_service"));
        let sources = self.sources.read(cx);
        if !on || !sources.is_local_drive(source) {
            return None;
        }
        index_service::drive_letter(sources.host_root(source)?)
    }

    /// Starts building (or loading) the index of `source` on the background executor.
    fn start_build(&mut self, source: Source, cx: &mut Context<Self>) {
        let id = source.id;
        let volume = matches!(source.kind, SourceKind::Volume { .. });
        let fs = source.fs;
        let host_root = self.sources.read(cx).host_root(id).map(Path::to_path_buf);
        let service_drive = self.service_drive(id, cx);
        let name = fs.info().name.to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU64::new(0));
        let expected = Arc::new(AtomicU64::new(0));
        let why = self.why.remove(&id).unwrap_or("queued");
        index_trace::line(|| format!("source {id:?}: build starts ({why})"));
        self.fractions.remove(&id);
        self.loading.remove(&id);
        // A drive that will be watched takes its saved index at once and catches up behind it.
        let defer = self.sources.read(cx).is_local_host(id) && !self.covers.contains_key(&id);
        let stale = Arc::new(AtomicBool::new(false));
        self.next_serial += 1;
        let serial = self.next_serial;

        let build_task = {
            let cancel = Arc::clone(&cancel);
            let progress = Arc::clone(&progress);
            let expected = Arc::clone(&expected);
            let stale = Arc::clone(&stale);
            cx.spawn(async move |this, cx| {
                let flag = Arc::clone(&stale);
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let _job =
                            disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexBuild);
                        // The service first for a local NTFS drive; the scan when it cannot.
                        index_service::job(
                            service_drive,
                            &index_service::connect,
                            &name,
                            &cancel,
                            &progress,
                            || {
                                run_job(
                                    fs.as_ref(),
                                    volume,
                                    host_root.as_deref(),
                                    &cancel,
                                    &progress,
                                    &expected,
                                    defer.then_some(&*flag),
                                )
                            },
                        )
                    })
                    .await;
                this.update(cx, |this, cx| {
                    let stale = stale.load(Ordering::Relaxed);
                    this.finish_build(id, serial, result.result, result.mirror, stale, cx);
                })
                .ok();
            })
        };
        let progress_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    this.apply_progress(
                        id,
                        serial,
                        progress.load(Ordering::Relaxed),
                        expected.load(Ordering::Relaxed),
                        cx,
                    )
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        });

        self.indexes.insert(id, IndexState::Building { entries: 0 });
        self.build_tasks.insert(
            id,
            BuildJob {
                serial,
                cancel,
                _build: build_task,
                _progress: progress_task,
            },
        );
        cx.emit(IndexEvent::Changed);
    }

    /// Copies a running build's count into its state. False once that build is over.
    fn apply_progress(
        &mut self,
        id: SourceId,
        serial: u64,
        entries: u64,
        expected: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.build_tasks.get(&id).map(|job| job.serial) != Some(serial) {
            return false;
        }
        if entries > 0 {
            self.loading.remove(&id);
        } else if expected > 0 && self.loading.insert(id, expected) != Some(expected) {
            cx.emit(IndexEvent::Changed);
        }
        if let Some(IndexState::Building { entries: shown }) = self.indexes.get_mut(&id)
            && *shown != entries
        {
            if *shown == 0 {
                index_trace::line(|| format!("source {id:?}: first count shown, {entries}"));
            }
            *shown = entries;
            if let Some(next) = fraction(entries, expected, self.fractions.get(&id).copied()) {
                self.fractions.insert(id, next);
            }
            cx.emit(IndexEvent::Changed);
        }
        true
    }

    /// Stops the live watching of `source`: its refresh is cancelled and its watcher is dropped
    /// on the background executor (dropping one can block).
    fn stop_live(&mut self, source: SourceId, cx: &mut Context<Self>) {
        // Dropping the service's live state cancels its job and ends its poll.
        self.service.remove(&source);
        if let Some(mut live) = self.live.remove(&source)
            && let Some(watcher) = live.watcher.take()
        {
            cx.background_executor()
                .spawn(async move { drop(watcher) })
                .detach();
        }
    }

    /// Starts watching the root of `source`, whose index just became ready, if it is on a local
    /// drive: a whole drive, or Home, which is indexed on its own when it is searched. The
    /// watcher starts on the background executor; the foreground then looks at what it
    /// collected every [`POLL`].
    ///
    /// With `catching_up`, the index is a saved one: a compare of the whole drive runs as soon
    /// as the watcher is up, so no change falls between the two.
    fn start_live(&mut self, source: SourceId, catching_up: bool, cx: &mut Context<Self>) {
        self.stop_live(source, cx);
        let sources = self.sources.read(cx);
        // A source inside a drive is followed by the drive's watcher.
        if !sources.is_local_host(source) || self.covers.contains_key(&source) {
            return;
        }
        let (Some(root), Some(name)) = (
            sources.host_root(source).map(Path::to_path_buf),
            sources.source(source).map(|s| s.fs.info().name.to_string()),
        ) else {
            return;
        };
        self.next_live += 1;
        let token = self.next_live;
        let mut live = Live::new(token, name, root.clone());
        live.catching_up = catching_up;
        if let Some(IndexState::Ready(index)) = self.indexes.get(&source) {
            live.every = index_watch::refresh_every(index.len());
        }
        let collected = Arc::clone(&live.collected);
        live._poll = Some(cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move { index_watch::start_watcher(&root, collected) })
                .await;
            let watching = this
                .update(cx, |this, cx| this.live_started(source, token, started, cx))
                .unwrap_or(false);
            if !watching {
                return;
            }
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update(cx, |this, cx| this.live_tick(source, token, cx));
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
        self.live.insert(source, live);
    }

    /// The watcher of `source` started, or could not. True while its poll should go on.
    fn live_started(
        &mut self,
        source: SourceId,
        token: u64,
        started: Result<Watcher, Error>,
        cx: &mut Context<Self>,
    ) -> bool {
        let current = self
            .live
            .get(&source)
            .is_some_and(|live| live.token == token);
        match started {
            Ok(watcher) if current => {
                if let Some(live) = self.live.get_mut(&source) {
                    live.watcher = Some(watcher);
                }
                self.start_catch_up(source, cx);
                true
            }
            Ok(watcher) => {
                cx.background_executor()
                    .spawn(async move { drop(watcher) })
                    .detach();
                false
            }
            Err(error) => {
                if current {
                    tracing::warn!(%error, "changes on this drive are not followed for search");
                    // A saved index still gets its catch-up; the entry holds that job.
                    if self.live.get(&source).is_some_and(|live| live.catching_up) {
                        self.start_catch_up(source, cx);
                    } else {
                        self.live.remove(&source);
                    }
                }
                false
            }
        }
    }

    /// Starts the first compare of a saved index with its drive, if one is owed.
    fn start_catch_up(&mut self, source: SourceId, cx: &mut Context<Self>) {
        if self
            .live
            .get(&source)
            .is_some_and(|live| live.catching_up && live.job.is_none())
        {
            let now = std::time::Instant::now();
            self.start_live_refresh(source, Plan::CatchUp, now, cx);
        }
    }

    /// One look at what the watcher of `source` collected: starts a refresh when one is due and
    /// saves the cache when it is old enough. False once this watching is over.
    fn live_tick(&mut self, source: SourceId, token: u64, cx: &mut Context<Self>) -> bool {
        let now = std::time::Instant::now();
        let Some(live) = self
            .live
            .get_mut(&source)
            .filter(|live| live.token == token)
        else {
            return false;
        };
        if let Some(plan) = live.plan(now) {
            self.start_live_refresh(source, plan, now, cx);
            return true;
        }
        if live.job.is_none() && index_watch::save_due(live.unsaved, live.last_save, now) {
            self.save_now(source, cx);
        }
        true
    }

    /// Saves the ready index of the watched `source` on the background executor.
    fn save_now(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(live) = self.live.get_mut(&source) else {
            return;
        };
        live.unsaved = false;
        live.last_save = std::time::Instant::now();
        if let (Some(IndexState::Ready(index)), Some(dicts)) =
            (self.indexes.get(&source), self.dicts.get(&source))
        {
            let (index, dicts) = (Arc::clone(index), Arc::clone(dicts));
            cx.background_executor()
                .spawn(async move {
                    let _background = Background::enter();
                    save_live_index(&index, &dicts);
                })
                .detach();
        }
    }

    /// Refreshes the ready index of `source` on the background executor, as `plan` says.
    fn start_live_refresh(
        &mut self,
        source: SourceId,
        plan: Plan,
        now: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        let Some(IndexState::Ready(old)) = self.indexes.get(&source) else {
            return;
        };
        let old = Arc::clone(old);
        let Some(live) = self.live.get_mut(&source) else {
            return;
        };
        let token = live.token;
        let (root, name) = (live.root.clone(), live.name.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { index_watch::run_refresh(&root, &name, &old, &plan, &flag) })
                .await;
            this.update(cx, |this, cx| {
                this.finish_live_refresh(source, token, result, cx);
            })
            .ok();
        });
        live.last_start = Some(now);
        live.job = Some(RefreshJob {
            cancel,
            _task: task,
        });
    }

    /// A live refresh ended: the new index takes the old one's place, so the next search sees
    /// it. No build state is shown. A window searching this source runs its query again
    /// ([`IndexEvent::Finished`]).
    fn finish_live_refresh(
        &mut self,
        source: SourceId,
        token: u64,
        result: Result<Option<(Index, Dictionaries)>, Error>,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self
            .live
            .get_mut(&source)
            .filter(|live| live.token == token)
        else {
            return;
        };
        live.job = None;
        // The footer stops saying "updating" however the first compare ended.
        let caught_up = std::mem::take(&mut live.catching_up);
        if caught_up {
            cx.emit(IndexEvent::Changed);
        }
        let (index, dicts) = match result {
            Ok(Some(done)) => done,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "refreshing a search index failed");
                // The folders this refresh took are not in the index yet: the next one
                // compares every folder by time instead.
                live.collected
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .merge(disk_atlas_lib::sizes::watch::WatchBatch::Rescan);
                return;
            }
        };
        live.unsaved = true;
        live.every = index_watch::refresh_every(index.len());
        self.install_refreshed(source, index, dicts, cx);
        // The cache gets a caught-up index now, not at the next periodic save; the index is
        // searchable while it is written.
        if caught_up {
            index_trace::line(|| format!("source {source:?}: caught-up index in place"));
            self.save_now(source, cx);
        }
    }

    /// A refreshed index replaces the ready one of `source`; the windows searching it run
    /// their query again.
    fn install_refreshed(
        &mut self,
        source: SourceId,
        index: Index,
        dicts: Dictionaries,
        cx: &mut Context<Self>,
    ) {
        let Some(IndexState::Ready(old)) = self.indexes.get(&source) else {
            return;
        };
        cx.emit(IndexEvent::Dropped(Arc::clone(old)));
        self.drop_views(source, cx);
        self.dicts.insert(source, Arc::new(dicts));
        self.indexes
            .insert(source, IndexState::Ready(Arc::new(index)));
        let mut keep: HashSet<SourceId> = self.currents().collect();
        keep.insert(source);
        self.enforce_budget(&keep, cx);
        if let Some(IndexState::Ready(index)) = self.indexes.get(&source) {
            let index = Arc::clone(index);
            self.refresh_views(source, cx);
            self.refresh_pictures(source, cx);
            self.cut_kinds(source, index, cx);
        }
        cx.emit(IndexEvent::Changed);
        cx.emit(IndexEvent::Finished(source));
    }

    /// Follows the journal changes of the service for `source`, whose index was just built
    /// from it (X3 S4). The foreground looks every [`POLL`]; an ask goes out no more often
    /// than [`index_watch::refresh_every`] says, as the watcher's refresh does.
    fn start_service_live(&mut self, source: SourceId, mirror: Mirror, cx: &mut Context<Self>) {
        self.stop_live(source, cx);
        let sources = self.sources.read(cx);
        let (Some(drive), Some(name)) = (
            sources
                .host_root(source)
                .and_then(index_service::drive_letter),
            sources.source(source).map(|s| s.fs.info().name.to_string()),
        ) else {
            return;
        };
        self.next_live += 1;
        let token = self.next_live;
        let every = match self.indexes.get(&source) {
            Some(IndexState::Ready(index)) => index_watch::refresh_every(index.len()),
            _ => REFRESH_EVERY,
        };
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update(cx, |this, cx| this.service_tick(source, token, cx));
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        });
        self.service.insert(
            source,
            ServiceLive {
                token,
                drive,
                name,
                mirror: Some(mirror),
                last_start: Some(Instant::now()),
                every,
                unreachable_since: None,
                job: None,
                _poll: poll,
            },
        );
    }

    /// One look at the service for `source`: asks for its changes when the gap since the last
    /// ask has passed. False once this watching is over.
    fn service_tick(&mut self, source: SourceId, token: u64, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let Some(live) = self
            .service
            .get_mut(&source)
            .filter(|live| live.token == token)
        else {
            return false;
        };
        if live.job.is_some()
            || live
                .last_start
                .is_some_and(|at| now.duration_since(at) < live.every)
        {
            return true;
        }
        let Some(mirror) = live.mirror.take() else {
            return true;
        };
        let (drive, name) = (live.drive, live.name.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let task = cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let _background = Background::enter();
                    let _job =
                        disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexMirror);
                    index_service::refresh(
                        mirror,
                        drive,
                        &name,
                        &index_service::connect,
                        &flag,
                        &AtomicU64::new(0),
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                this.finish_service_refresh(source, token, done, cx);
            })
            .ok();
        });
        live.last_start = Some(now);
        live.job = Some(RefreshJob {
            cancel,
            _task: task,
        });
        true
    }

    /// A look at the service ended. A new index takes the old one's place. When the mirror can
    /// no longer be trusted the drive is indexed by scanning from now on (this run), silently.
    fn finish_service_refresh(
        &mut self,
        source: SourceId,
        token: u64,
        done: Refreshed,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self
            .service
            .get_mut(&source)
            .filter(|live| live.token == token)
        else {
            return;
        };
        live.job = None;
        let Some(mirror) = done.mirror else {
            if let Err(error) = &done.result {
                tracing::warn!(%error, "the index service failed; scanning the drive");
            }
            self.service.remove(&source);
            self.no_service.insert(source);
            self.rebuild(source, cx);
            return;
        };
        live.mirror = Some(mirror);
        let unreachable = matches!(done.result, Err(Failure::Unavailable(_)));
        if index_service::gone(&mut live.unreachable_since, unreachable, Instant::now()) {
            index_trace::line(|| {
                format!("source {source:?}: the index service is gone, back to the watcher")
            });
            // The watcher takes the drive back and compares all of it first; the index
            // shown stays until that is done.
            self.start_live(source, true, cx);
            self.await_service(source, cx);
            return;
        }
        match done.result {
            Ok(Some((index, dicts))) => {
                live.every = index_watch::refresh_every(index.len());
                self.install_refreshed(source, index, dicts, cx);
            }
            Ok(None) => {}
            // Cancelled, or not reachable for the moment: the mirror stays; ask again later.
            Err(Failure::Cancelled) => {}
            Err(error) => tracing::debug!(%error, "the index service did not answer"),
        }
    }

    /// The app watches `source` itself; while the service is installed and may serve its
    /// drive, looks for it and hands the drive over once it does. After a Windows start the
    /// service is still reading the drives when the app asks first.
    fn await_service(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let (Some(drive), Some(name)) = (
            self.service_drive(source, cx),
            self.sources
                .read(cx)
                .source(source)
                .map(|s| s.fs.info().name.to_string()),
        ) else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let task = cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async { index_service::installed() })
                .await;
            let (mut tries, mut failures) = (0_u32, 0_u32);
            while installed && failures < 3 {
                cx.background_executor()
                    .timer(index_service::retry_after(tries))
                    .await;
                tries = tries.saturating_add(1);
                // Still a ready index, and the setting still on.
                let wanted = this.update(cx, |this, cx| {
                    this.service_drive(source, cx).is_some()
                        && matches!(this.indexes.get(&source), Some(IndexState::Ready(_)))
                });
                if !matches!(wanted, Ok(true)) {
                    break;
                }
                let (name, flag) = (name.clone(), Arc::clone(&flag));
                let built = cx
                    .background_executor()
                    .spawn(async move {
                        let _background = Background::enter();
                        let _job =
                            disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexMirror);
                        index_service::first_build(
                            &index_service::connect,
                            drive,
                            &name,
                            &flag,
                            &AtomicU64::new(0),
                        )
                        .map(|built| built.map(|built| (Dictionaries::of(&built.index), built)))
                    })
                    .await;
                match built {
                    Ok(Some((dicts, built))) => {
                        this.update(cx, |this, cx| this.take_over(source, built, dicts, cx))
                            .ok();
                        break;
                    }
                    Ok(None) | Err(Failure::Cancelled) => break,
                    Err(Failure::Unavailable(_)) => {}
                    Err(error) => {
                        failures += 1;
                        tracing::warn!(%error, "the index service failed; the drive stays watched");
                    }
                }
            }
        });
        self.awaiting.insert(
            source,
            RefreshJob {
                cancel,
                _task: task,
            },
        );
    }

    /// The service's index of `source` takes the place of the watched one.
    fn take_over(
        &mut self,
        source: SourceId,
        built: index_service::Built,
        dicts: Dictionaries,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.indexes.get(&source), Some(IndexState::Ready(_)))
            || self.build_tasks.contains_key(&source)
        {
            return;
        }
        index_trace::line(|| format!("source {source:?}: switched to the index service"));
        // The storage bar keeps the parts it has: the service's index has no file sizes.
        let kinds = self.kinds.get(&source).copied();
        // Ends the watcher; from here the service's journal keeps the index current.
        self.start_service_live(source, built.mirror, cx);
        self.install_refreshed(source, built.index, dicts, cx);
        if let Some(kinds) = kinds {
            self.kinds.insert(source, kinds);
        }
    }

    /// A build ended: store its outcome, start the next one, and let the windows know.
    fn finish_build(
        &mut self,
        id: SourceId,
        serial: u64,
        result: Result<Option<(Index, Dictionaries)>, Error>,
        mirror: Option<Mirror>,
        stale: bool,
        cx: &mut Context<Self>,
    ) {
        if self.build_tasks.get(&id).map(|job| job.serial) != Some(serial) {
            return;
        }
        self.build_tasks.remove(&id);
        self.fractions.remove(&id);
        self.loading.remove(&id);
        if self.running == Some(id) {
            self.running = None;
        }
        match result {
            Ok(Some((index, dicts))) => {
                index_trace::line(|| {
                    format!(
                        "source {id:?}: index ready, {} entries, {} MB held",
                        index.len(),
                        index.heap_bytes() >> 20
                    )
                });
                let index = Arc::new(index);
                // A saved copy may hold picture values read on other volumes: they are not this
                // volume's. Its own come from `refresh_pictures`.
                let dicts = dicts.without_pictures();
                self.touch(id);
                self.dicts.insert(id, Arc::new(dicts));
                self.indexes
                    .insert(id, IndexState::Ready(Arc::clone(&index)));
                // Every window's place stays; with none, the one just built.
                let mut keep: HashSet<SourceId> = self.currents().collect();
                keep.insert(id);
                self.enforce_budget(&keep, cx);
                if matches!(self.indexes.get(&id), Some(IndexState::Ready(_))) {
                    match mirror {
                        // Built from the service: its journal changes keep it current.
                        Some(mirror) => {
                            index_trace::line(|| {
                                format!("source {id:?}: built from the index service")
                            });
                            self.awaiting.remove(&id);
                            self.start_service_live(id, mirror, cx);
                        }
                        None => {
                            self.start_live(id, stale, cx);
                            self.await_service(id, cx);
                        }
                    }
                    self.refresh_views(id, cx);
                    self.refresh_pictures(id, cx);
                    self.cut_kinds(id, Arc::clone(&index), cx);
                }
                cx.emit(IndexEvent::Ready { source: id, index });
            }
            Ok(None) => {
                self.indexes.remove(&id);
            }
            Err(error) => {
                tracing::warn!(%error, "building a search index failed");
                self.indexes
                    .insert(id, IndexState::Failed(failure_text(&error)));
            }
        }
        cx.emit(IndexEvent::Changed);
        self.start_next(cx);
        cx.emit(IndexEvent::Finished(id));
    }
}

/// The next shown fraction of a build that has scanned `entries` of an `expected` total (0 when
/// not known): clamped to 0.99, never below `previous`. `None` with no total.
fn fraction(entries: u64, expected: u64, previous: Option<f32>) -> Option<f32> {
    if expected == 0 {
        return None;
    }
    let now = (entries as f64 / expected as f64).clamp(0.0, 0.99) as f32;
    Some(now.max(previous.unwrap_or(0.0)))
}

/// Sources waiting for their index, first in line first. A source appears once.
#[derive(Default)]
struct BuildQueue {
    waiting: VecDeque<SourceId>,
}

impl BuildQueue {
    /// Adds `id` at the back unless it is queued already.
    fn push(&mut self, id: SourceId) {
        if !self.waiting.contains(&id) {
            self.waiting.push_back(id);
        }
    }

    /// Moves `id` to the front if it is queued.
    fn prioritize(&mut self, id: SourceId) {
        if let Some(at) = self.waiting.iter().position(|&queued| queued == id) {
            self.waiting.remove(at);
            self.waiting.push_front(id);
        }
    }

    /// Takes the first.
    fn pop(&mut self) -> Option<SourceId> {
        self.waiting.pop_front()
    }

    /// Takes `id` out.
    fn remove(&mut self, id: SourceId) {
        self.waiting.retain(|&queued| queued != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> SourceId {
        SourceId::for_test(n)
    }

    #[test]
    fn progress_is_monotonic_and_capped() {
        assert_eq!(fraction(10, 0, None), None);
        let mut shown = None;
        let mut last = 0.0_f32;
        // The count passes the expected total, and one report comes in lower than the one before.
        for entries in [0, 250, 500, 400, 999, 1000, 5000] {
            shown = fraction(entries, 1000, shown);
            let now = shown.unwrap();
            assert!(now >= last, "{now} went below {last}");
            assert!(now <= 0.99);
            last = now;
        }
        assert_eq!(last, 0.99);
        assert_eq!(fraction(500, 1000, None), Some(0.5));
    }

    #[test]
    fn queue_has_no_duplicates() {
        let mut queue = BuildQueue::default();
        queue.push(id(1));
        queue.push(id(2));
        queue.push(id(1));
        assert_eq!(queue.pop(), Some(id(1)));
        assert_eq!(queue.pop(), Some(id(2)));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn queue_prioritize_moves_to_the_front_only_when_queued() {
        let mut queue = BuildQueue::default();
        for n in 1..=3 {
            queue.push(id(n));
        }
        queue.prioritize(id(3));
        queue.prioritize(id(9));
        assert_eq!(queue.pop(), Some(id(3)));
        assert_eq!(queue.pop(), Some(id(1)));
        assert_eq!(queue.pop(), Some(id(2)));
        // 9 was never queued and still is not.
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn queue_remove_takes_one_out() {
        let mut queue = BuildQueue::default();
        for n in 1..=3 {
            queue.push(id(n));
        }
        queue.remove(id(2));
        assert_eq!(queue.pop(), Some(id(1)));
        assert_eq!(queue.pop(), Some(id(3)));
        assert_eq!(queue.pop(), None);
    }

    /// Y5 D1: a source a window is searching, or an opened image it shows, builds beside the
    /// build that holds the queue (a drive's scan takes minutes); a drive that is only shown or
    /// wanted waits its turn.
    #[gpui::test]
    fn a_searched_source_does_not_wait_for_the_running_build(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        cx.update(|cx| cx.set_global(Settings::defaults()));
        let base = std::env::temp_dir().join(format!("disk-atlas-d1-queue-{}", std::process::id()));
        for name in ["drive", "image", "other", "shown"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
        }
        let sources = cx.new(Sources::new);
        let store = cx.new(|cx| IndexStore::new(sources.clone(), cx));
        let window = cx.new(|_| ()).entity_id();
        cx.update(|cx| {
            // Drives of their own: the machine's real `C:\` would otherwise cover them.
            let [drive, image, other, shown] = ["drive", "image", "other", "shown"].map(|name| {
                sources
                    .update(cx, |sources, cx| {
                        sources.add_host_drive_for_test(base.join(name), cx)
                    })
                    .unwrap()
            });
            sources.update(cx, |sources, _| {
                sources.set_group_for_test(shown, SourceGroup::DiskImages);
            });
            store.update(cx, |store, cx| {
                store.want(drive, cx);
                assert_eq!(store.running, Some(drive));
                store.want(other, cx);
                store.report(window, Some(image), false, true, cx);
                store.want(image, cx);
                assert!(matches!(
                    store.state(image),
                    Some(IndexState::Building { .. })
                ));
                assert!(matches!(store.state(other), Some(IndexState::Absent)));
                // Shown, not searched: a drive waits, an image does not.
                store.report(window, Some(other), false, false, cx);
                assert!(matches!(store.state(other), Some(IndexState::Absent)));
                store.want(shown, cx);
                assert!(matches!(store.state(shown), Some(IndexState::Absent)));
                store.report(window, Some(shown), false, false, cx);
                assert!(matches!(
                    store.state(shown),
                    Some(IndexState::Building { .. })
                ));
                assert_eq!(store.running, Some(drive), "the queue is still the drive's");
                // Dropped before any of them runs: a test writes no index to the cache.
                store.build_tasks.clear();
            });
        });
        let _ = std::fs::remove_dir_all(&base);
    }

    /// X5 S2: an index dropped for the budget is `Absent` and in no queue; a window showing its
    /// volume queues it again (before, it stayed absent for good).
    #[gpui::test]
    fn a_dropped_index_is_queued_again_when_a_window_shows_it(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        cx.update(|cx| cx.set_global(Settings::defaults()));
        let sources = cx.new(Sources::new);
        let store = cx.new(|cx| IndexStore::new(sources, cx));
        let window = cx.new(|_| ()).entity_id();
        cx.update(|cx| {
            store.update(cx, |store, cx| {
                store.indexes.insert(id(7), IndexState::Absent);
                assert!(!store.queue.waiting.contains(&id(7)));
                // The window's listing is loading, so nothing starts and the queue can be seen.
                store.report(window, Some(id(7)), true, false, cx);
                assert_eq!(store.queue.waiting.front(), Some(&id(7)));
                assert!(
                    store
                        .volume_progress(id(7))
                        .is_some_and(|p| p.phase == VolumePhase::Waiting)
                );
            });
        });
    }

    /// X8 B3: while a saved index loads, nothing is counted yet; its saved count is known.
    #[gpui::test]
    fn a_loading_saved_index_reports_its_saved_count(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        cx.update(|cx| cx.set_global(Settings::defaults()));
        let sources = cx.new(Sources::new);
        let store = cx.new(|cx| IndexStore::new(sources, cx));
        cx.update(|cx| {
            store.update(cx, |store, cx| {
                store
                    .indexes
                    .insert(id(7), IndexState::Building { entries: 0 });
                let job = BuildJob {
                    serial: 1,
                    cancel: Arc::default(),
                    _build: Task::ready(()),
                    _progress: Task::ready(()),
                };
                store.build_tasks.insert(id(7), job);
                store.apply_progress(id(7), 1, 0, 500, cx);
                assert_eq!(store.loading_saved(id(7)), Some(500));
                store.apply_progress(id(7), 1, 10, 500, cx);
                assert_eq!(store.loading_saved(id(7)), None);
            });
        });
    }

    #[gpui::test]
    fn kind_totals_come_from_the_ready_index(cx: &mut gpui::TestAppContext) {
        use disk_atlas_lib::fs::native::NativeFs;
        use disk_atlas_lib::search::build;
        use gpui::AppContext as _;
        let dir = std::env::temp_dir().join(format!("disk-atlas-s3-totals-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a").join("x.txt"), b"12345").unwrap();
        std::fs::write(dir.join("y.txt"), b"1").unwrap();
        let fs = NativeFs::new(dir.clone(), "T").unwrap();
        let index = build(&fs, &AtomicBool::new(false), &mut |_| {})
            .unwrap()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        cx.update(|cx| cx.set_global(Settings::defaults()));
        let sources = cx.new(Sources::new);
        let store = cx.new(|cx| IndexStore::new(sources, cx));
        cx.update(|cx| {
            store.update(cx, |store, _| {
                assert!(store.kind_totals(id(1), None).is_none());
                store
                    .indexes
                    .insert(id(1), IndexState::Ready(Arc::new(index)));
                let whole = store.kind_totals(id(1), None).unwrap();
                let below = store.kind_totals(id(1), Some(Path::new("a"))).unwrap();
                assert_ne!(whole, below);
                assert!(store.kind_totals(id(1), Some(Path::new("nope"))).is_none());
            });
        });
    }
}
