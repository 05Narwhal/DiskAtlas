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

//! Where the space of every volume goes (Y4 U6, design `y4-app.md` §12): the model Settings,
//! Storage reads. One row per mounted local volume and per volume of a disk or image that is open,
//! each with its [`Breakdown`] (the engine is `disk_atlas_lib::storage`), plus Disk Atlas's own
//! data by part.
//!
//! A scan starts when the page asks for it ([`StorageScan::start`]), never at launch. The last
//! result of each volume is read from the cache folder first and shows at once, marked
//! [`RowState::Cached`], while the volume is measured again on the background executor, one task
//! per volume; the rows fill in as the tree grows and the new result replaces the cached one. A
//! volume's tree is the app's own (`HostTrees`) when it already has one, so a drive that was
//! browsed is not walked twice; otherwise a private tree is made and stopped when the scan ends.
//! Nothing here touches a disk on the UI thread.

// U6 builds the model and its scanner; U7's Storage page is its reader and calls `start`.
#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use disk_atlas_lib::sizes::{HostSizes, is_network_drive};
use disk_atlas_lib::storage::{self, Breakdown, Category, Env, Progress, Saved};
use gpui::{App, Context, Entity, EventEmitter, SharedString, Subscription, Task};

use super::index_store::{IndexEvent, IndexStore};
use super::saved_sizes::{now_secs, root_hash};
use super::sizes::HostTrees;
use super::sources::{SourceKind, Sources};
use super::storage::Kind;

/// A saved result older than this is not shown.
const MAX_AGE_SECS: u64 = 90 * 24 * 60 * 60;

/// Where a row's numbers stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    /// Queued behind nothing yet; no numbers.
    Waiting,
    /// Being measured: the numbers so far, `files` files seen.
    Scanning { files: u64 },
    /// The saved numbers of an earlier scan, shown until the new one lands.
    Cached,
    /// Measured just now.
    Fresh,
    /// The volume cannot be measured (not ready, network drive, no index for an open volume):
    /// used and free only, when the system says them.
    Unreadable,
}

/// One volume of the page.
#[derive(Debug, Clone)]
pub struct VolumeRow {
    /// Stable between scans: the drive's root, or the open volume's disk and offset.
    pub key: String,
    pub label: SharedString,
    /// The drive's root folder; `None` for a volume of an open disk or image.
    pub root: Option<PathBuf>,
    pub removable: bool,
    pub breakdown: Option<Breakdown>,
    /// Seconds since the Unix epoch when `breakdown` was measured.
    pub taken: Option<u64>,
    pub state: RowState,
}

/// What Disk Atlas keeps, by part (design §12.4: each part with its own Clear).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnPart {
    pub kind: Kind,
    pub bytes: u64,
}

pub enum StorageScanEvent {
    /// A row or the own parts changed.
    Changed,
}

impl EventEmitter<StorageScanEvent> for StorageScan {}

/// What a scan task tells the entity.
enum Message {
    Cached(String, Saved),
    Progress(String, Progress),
    Done(String, Option<Progress>),
    Unreadable(String, Option<Breakdown>),
    Own(Vec<OwnPart>),
}

pub struct StorageScan {
    sources: Entity<Sources>,
    trees: Entity<HostTrees>,
    indexes: Entity<IndexStore>,
    rows: Vec<VolumeRow>,
    own: Vec<OwnPart>,
    /// Bumped by each scan; a message of an older one is dropped.
    generation: u64,
    /// Set to stop the running scan.
    cancel: Arc<AtomicBool>,
    running: usize,
    _task: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl StorageScan {
    pub fn new(
        sources: Entity<Sources>,
        trees: Entity<HostTrees>,
        indexes: Entity<IndexStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        // A drive's index that becomes ready after a scan began walks the drive in vain: measure
        // again, now from the index. Before the page asked for a scan, nothing is measured.
        let subscription = cx.subscribe(&indexes, |this, _, event, cx| {
            if matches!(event, IndexEvent::Ready { .. }) && this.generation > 0 {
                this.rescan(cx);
            }
        });
        // Disks that appear or go (or were not known yet when the scan began) change the rows.
        let watching = cx.observe(&sources, |this, _, cx| {
            if this.generation > 0 && this.volumes_changed(cx) {
                this.rescan(cx);
            }
        });
        Self {
            sources,
            trees,
            indexes,
            rows: Vec::new(),
            own: Vec::new(),
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            running: 0,
            _task: None,
            _subscriptions: [subscription, watching],
        }
    }

    pub fn rows(&self) -> &[VolumeRow] {
        &self.rows
    }

    pub fn own(&self) -> &[OwnPart] {
        &self.own
    }

    /// Volumes still being measured.
    pub fn scanning(&self) -> bool {
        self.running > 0
    }

    /// The bins of the open volumes that have one (for the Recycle Bins card). Reads memory only.
    pub fn volume_bins(&self, cx: &App) -> Vec<super::recycle::VolumeBin> {
        super::recycle::volume_bins(self.sources.read(cx), cx)
    }

    /// Every local drive's root with its finished search index when it has one that holds file
    /// sizes (for the review of large files and the category details).
    pub fn drive_indexes(
        &self,
        cx: &App,
    ) -> Vec<(PathBuf, Option<Arc<disk_atlas_lib::search::Index>>)> {
        let sources = self.sources.read(cx);
        let indexes = self.indexes.read(cx);
        sources
            .local_drives()
            .into_iter()
            .map(|(id, root, _)| (root, indexes.sized(id)))
            .collect()
    }

    /// The disks and images the app has open: no clean-up touches them.
    pub fn open_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.sources
            .read(cx)
            .disks()
            .iter()
            .map(|disk| disk.path.clone())
            .collect()
    }

    /// All volumes together: each category summed, Free included.
    pub fn combined(&self) -> Breakdown {
        combine(&self.rows)
    }

    /// Starts a scan when none has run yet; the page calls it when it opens.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.generation == 0 {
            self.rescan(cx);
        }
    }

    /// Measures every volume again (Settings' "Rescan"). The rows keep their numbers meanwhile.
    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation += 1;
        let generation = self.generation;
        let plans = self.plan(cx);
        let previous: HashMap<String, VolumeRow> = self
            .rows
            .drain(..)
            .map(|row| (row.key.clone(), row))
            .collect();
        self.rows = plans
            .iter()
            .map(|plan| {
                let kept = previous.get(&plan.key);
                VolumeRow {
                    key: plan.key.clone(),
                    label: plan.label.clone(),
                    root: plan.root.clone(),
                    removable: plan.removable,
                    breakdown: kept.and_then(|row| row.breakdown),
                    taken: kept.and_then(|row| row.taken),
                    state: kept.map_or(RowState::Waiting, |row| match row.breakdown {
                        Some(_) => RowState::Cached,
                        None => RowState::Waiting,
                    }),
                }
            })
            .collect();
        self.running = plans.len() + 1;
        cx.emit(StorageScanEvent::Changed);
        cx.notify();

        let (sender, receiver) = async_channel::unbounded::<Message>();
        let cancel = Arc::clone(&self.cancel);
        for plan in plans {
            let sender = sender.clone();
            let cancel = Arc::clone(&cancel);
            cx.background_executor()
                .spawn(async move {
                    let _job =
                        disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::StorageScan);
                    run_plan(plan, &cancel, &sender)
                })
                .detach();
        }
        {
            let sender = sender.clone();
            cx.background_executor()
                .spawn(async move {
                    let parts = Kind::ALL
                        .map(|kind| OwnPart {
                            kind,
                            bytes: super::storage::measure(kind),
                        })
                        .to_vec();
                    sender.try_send(Message::Own(parts)).ok();
                })
                .detach();
        }
        drop(sender);
        self._task = Some(cx.spawn(async move |this, cx| {
            while let Ok(first) = receiver.recv().await {
                // Everything that arrived together is applied with one notify.
                let mut batch = vec![first];
                while let Ok(more) = receiver.try_recv() {
                    batch.push(more);
                }
                let alive = this
                    .update(cx, |this, cx| {
                        if this.generation != generation {
                            return;
                        }
                        for message in batch {
                            this.apply(message);
                        }
                        cx.emit(StorageScanEvent::Changed);
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    fn apply(&mut self, message: Message) {
        let row =
            |rows: &mut Vec<VolumeRow>, key: &str| rows.iter_mut().position(|row| row.key == key);
        match message {
            Message::Cached(key, saved) => {
                if let Some(at) = row(&mut self.rows, &key) {
                    let row = &mut self.rows[at];
                    // A result that already came in is newer than the file.
                    if matches!(row.state, RowState::Waiting) {
                        row.breakdown = Some(saved.breakdown);
                        row.taken = Some(saved.taken);
                        row.state = RowState::Cached;
                    }
                }
            }
            Message::Progress(key, progress) => {
                if let Some(at) = row(&mut self.rows, &key) {
                    let row = &mut self.rows[at];
                    row.breakdown = Some(progress.breakdown);
                    row.state = RowState::Scanning {
                        files: progress.files,
                    };
                }
            }
            Message::Done(key, finished) => {
                self.running = self.running.saturating_sub(1);
                if let (Some(at), Some(progress)) = (row(&mut self.rows, &key), finished) {
                    let row = &mut self.rows[at];
                    row.breakdown = Some(progress.breakdown);
                    row.taken = Some(now_secs());
                    row.state = RowState::Fresh;
                }
            }
            Message::Unreadable(key, used_free) => {
                self.running = self.running.saturating_sub(1);
                if let Some(at) = row(&mut self.rows, &key) {
                    let row = &mut self.rows[at];
                    row.breakdown = used_free;
                    row.state = RowState::Unreadable;
                }
            }
            Message::Own(parts) => {
                self.running = self.running.saturating_sub(1);
                self.own = parts;
            }
        }
    }

    /// Whether the volumes to measure now are not the rows' volumes.
    fn volumes_changed(&self, cx: &App) -> bool {
        let plans = self.plan(cx);
        plans.len() != self.rows.len()
            || plans
                .iter()
                .zip(&self.rows)
                .any(|(plan, row)| plan.key != row.key)
    }

    /// What to measure: this computer's local volumes, then the volumes of the open disks and
    /// images. Reads only the app's own tables.
    fn plan(&self, cx: &App) -> Vec<Plan> {
        let sources = self.sources.read(cx);
        let own_dirs = own_folders();
        let mut plans = Vec::new();
        let mut removable_drives = Vec::new();
        for disk in sources.disks() {
            if disk.removable {
                removable_drives.extend(
                    disk.volumes
                        .iter()
                        .filter_map(|&volume| sources.same_volume_drive(volume)),
                );
            }
        }
        for (id, root, label) in sources.local_drives() {
            if !sources.may_scan(id) {
                continue;
            }
            plans.push(Plan {
                key: root.to_string_lossy().into_owned(),
                label,
                root: Some(root.clone()),
                removable: removable_drives.contains(&id),
                work: Work::Host {
                    root,
                    index: self.indexes.read(cx).sized(id),
                    shared: self.trees.read(cx).tree(id),
                    env: Box::new(Env::current(own_dirs.clone())),
                },
            });
        }
        for disk in sources.disks() {
            for &volume in &disk.volumes {
                let Some(source) = sources.source(volume) else {
                    continue;
                };
                let SourceKind::Volume { start, len, .. } = source.kind else {
                    continue;
                };
                if !sources.may_scan(volume) {
                    continue;
                }
                plans.push(Plan {
                    key: format!("disk:{}:{start}", disk.path.display()),
                    label: source.label.clone(),
                    root: None,
                    removable: disk.removable,
                    work: Work::Open {
                        index: self.indexes.read(cx).ready(volume),
                        capacity: len,
                    },
                });
            }
        }
        plans
    }
}

/// The rows' breakdowns added up; rows with no numbers yet add nothing.
fn combine(rows: &[VolumeRow]) -> Breakdown {
    let mut all = Breakdown::default();
    for breakdown in rows.iter().filter_map(|row| row.breakdown.as_ref()) {
        // A volume that counted more than it uses is shrunk to what it uses first, so the
        // combined bar adds up to the disks' used space.
        let breakdown = breakdown.scaled();
        for (sum, part) in all.bytes.iter_mut().zip(breakdown.bytes) {
            *sum = sum.saturating_add(part);
        }
        all.capacity = all.capacity.saturating_add(breakdown.capacity);
        all.over = all.over.saturating_add(breakdown.over);
        all.partial |= breakdown.partial;
    }
    all
}

impl VolumeRow {
    /// The share of the volume that is used, 0 to 1; 0 when the capacity is unknown.
    pub fn used_share(&self) -> f32 {
        let Some(b) = &self.breakdown else {
            return 0.0;
        };
        if b.capacity == 0 {
            return 0.0;
        }
        (b.used() as f64 / b.capacity as f64).clamp(0.0, 1.0) as f32
    }
}

struct Plan {
    key: String,
    label: SharedString,
    removable: bool,
    root: Option<PathBuf>,
    work: Work,
}

enum Work {
    Host {
        root: PathBuf,
        /// The drive's finished search index, when it holds sizes: the answer without a walk.
        index: Option<Arc<disk_atlas_lib::search::Index>>,
        shared: Option<Arc<HostSizes>>,
        env: Box<Env>,
    },
    Open {
        index: Option<Arc<disk_atlas_lib::search::Index>>,
        capacity: u64,
    },
}

/// The folders whose contents are Disk Atlas's own, for the Disk Atlas category.
fn own_folders() -> Vec<PathBuf> {
    super::cleanup::own_folders()
}

/// Runs one volume's work on a background thread, reporting through `sender`.
fn run_plan(plan: Plan, cancel: &AtomicBool, sender: &async_channel::Sender<Message>) {
    let key = plan.key;
    match plan.work {
        Work::Host {
            root,
            index,
            shared,
            env,
        } => {
            if let Some(saved) = load_saved(&root) {
                sender.try_send(Message::Cached(key.clone(), saved)).ok();
            }
            // The volume's space and its drive type read the drive: on a dead share they hang.
            // They run on the network pool with a limit (Y5 S2b), so a hung drive costs this
            // volume its numbers and no worker of the shared executor.
            let probed = {
                let probe_root = root.clone();
                crate::platform::guarded::run(
                    crate::platform::guarded::Class::Network,
                    crate::platform::guarded::NETWORK_LIMIT,
                    move || {
                        (
                            disk_atlas_lib::io::space::volume_space(&probe_root),
                            is_network_drive(&probe_root),
                        )
                    },
                )
                .done()
            };
            let Some((space, network)) = probed else {
                sender.try_send(Message::Unreadable(key, None)).ok();
                return;
            };
            let skip = space.is_none() || network;
            if skip {
                let used_free = space.map(|(total, free)| unreadable(total, free));
                sender.try_send(Message::Unreadable(key, used_free)).ok();
                return;
            }
            if let Some(index) = index {
                let done = storage::scan_index(&index, &root, &env);
                save(&root, &done);
                sender.try_send(Message::Done(key, Some(done))).ok();
                return;
            }
            let private = shared.is_none();
            let tree =
                shared.unwrap_or_else(|| Arc::new(HostSizes::new(root.clone(), Box::new(|| {}))));
            let out = storage::scan::scan_host(&tree, &root, &env, cancel, &mut |progress| {
                if !progress.done {
                    sender
                        .try_send(Message::Progress(key.clone(), *progress))
                        .ok();
                }
            });
            if private {
                tree.shutdown();
            }
            if let Some(done) = &out {
                save(&root, done);
            }
            sender.try_send(Message::Done(key, out)).ok();
        }
        Work::Open { index, capacity } => {
            let Some(index) = index else {
                // Nothing says what the volume uses: no numbers rather than a false "all free".
                sender.try_send(Message::Unreadable(key, None)).ok();
                return;
            };
            // The volume's bytes per kind, from the index; no folder rules (the index has none).
            let totals = index.kind_totals(index.view_root());
            let mut classes = disk_atlas_lib::sizes::ClassBytes::default();
            for class in disk_atlas_lib::search::kind::KindClass::ALL {
                classes.by_class[usize::from(class.bits())] = totals.get(class).0;
            }
            let mut breakdown = Breakdown {
                capacity,
                ..Breakdown::default()
            };
            for class in disk_atlas_lib::search::kind::KindClass::ALL {
                let slot = &mut breakdown.bytes[storage::kind_category(class).index()];
                *slot = slot.saturating_add(classes.of(class));
            }
            let used = breakdown.used();
            breakdown.bytes[Category::Free.index()] = capacity.saturating_sub(used);
            breakdown.over = used.saturating_sub(capacity);
            let progress = Progress {
                breakdown,
                files: totals.total_files(),
                done: true,
            };
            sender.try_send(Message::Done(key, Some(progress))).ok();
        }
    }
}

/// A row with only the used and free the system says.
fn unreadable(total: u64, free: u64) -> Breakdown {
    let mut breakdown = Breakdown {
        capacity: total,
        ..Breakdown::default()
    };
    breakdown.bytes[Category::Other.index()] = total.saturating_sub(free);
    breakdown.bytes[Category::Free.index()] = free;
    breakdown
}

/// `<cache>/storage`, a sibling of the saved sizes.
fn cache_dir() -> Option<PathBuf> {
    super::search::cache_sibling("storage")
}

fn cache_file(root: &Path) -> Option<PathBuf> {
    Some(cache_dir()?.join(format!("{:016x}.dsb", root_hash(root))))
}

/// The last result of the drive at `root`, when it is of the same volume and not too old.
fn load_saved(root: &Path) -> Option<Saved> {
    let serial = crate::platform::volume::serial(root)?;
    let bytes = fs::read(cache_file(root)?).ok()?;
    let saved = Saved::decode(&bytes)?;
    (saved.serial == serial && now_secs().saturating_sub(saved.taken) < MAX_AGE_SECS)
        .then_some(saved)
}

/// Writes the result next to the others through a temp file and a rename; failures are logged.
fn save(root: &Path, done: &Progress) {
    let (Some(serial), Some(file)) = (crate::platform::volume::serial(root), cache_file(root))
    else {
        return;
    };
    let saved = Saved {
        serial,
        taken: now_secs(),
        breakdown: done.breakdown,
    };
    let temp = crate::state::temp_file::beside(&file);
    let written = file
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&temp, saved.encode()))
        .and_then(|()| fs::rename(&temp, &file));
    if let Err(error) = written {
        tracing::warn!(%error, root = %root.display(), "the storage result could not be saved");
    }
}

/// The shared model, once the app has made it.
pub fn shared(cx: &App) -> Option<Entity<StorageScan>> {
    cx.try_global::<SharedStorage>()
        .map(|shared| shared.0.clone())
}

/// The one model of the app, kept as a global (made with the shared tables).
#[derive(Clone)]
pub struct SharedStorage(pub Entity<StorageScan>);

impl gpui::Global for SharedStorage {}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(breakdown: Option<Breakdown>) -> VolumeRow {
        VolumeRow {
            key: "k".into(),
            label: "L".into(),
            root: None,
            removable: false,
            breakdown,
            taken: None,
            state: RowState::Waiting,
        }
    }

    #[test]
    fn a_folder_is_measured_saved_and_read_back() {
        let dir = std::env::temp_dir().join(format!("atlas-u6-{}", std::process::id()));
        fs::create_dir_all(dir.join("pics")).unwrap();
        fs::write(dir.join("pics").join("a.jpg"), vec![0u8; 3000]).unwrap();
        fs::write(dir.join("b.txt"), vec![0u8; 500]).unwrap();
        let (sender, receiver) = async_channel::unbounded();
        run_plan(
            Plan {
                key: "k".into(),
                label: "T".into(),
                removable: false,
                root: Some(dir.clone()),
                work: Work::Host {
                    root: dir.clone(),
                    index: None,
                    shared: None,
                    env: Box::new(Env::current(Vec::new())),
                },
            },
            &AtomicBool::new(false),
            &sender,
        );
        let mut done = None;
        while let Ok(message) = receiver.try_recv() {
            if let Message::Done(_, Some(progress)) = message {
                done = Some(progress);
            }
        }
        let done = done.expect("the scan reports a final result");
        assert!(done.done);
        assert_eq!(done.breakdown.of(Category::Pictures), 3000);
        assert_eq!(done.breakdown.of(Category::Documents), 500);
        // It was saved: the next scan shows it at once.
        let saved = load_saved(&dir).expect("the result is cached");
        assert_eq!(saved.breakdown.of(Category::Pictures), 3000);
        if let Some(file) = cache_file(&dir) {
            fs::remove_file(file).ok();
        }
        // A cancelled scan reports no result and saves nothing.
        let cancel = AtomicBool::new(true);
        run_plan(
            Plan {
                key: "k".into(),
                label: "T".into(),
                removable: false,
                root: Some(dir.clone()),
                work: Work::Host {
                    root: dir.clone(),
                    index: None,
                    shared: None,
                    env: Box::new(Env::current(Vec::new())),
                },
            },
            &cancel,
            &sender,
        );
        assert!(load_saved(&dir).is_none());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_open_volume_without_an_index_has_no_numbers_not_all_free() {
        let (sender, receiver) = async_channel::unbounded();
        run_plan(
            Plan {
                key: "d".into(),
                label: "V".into(),
                removable: false,
                root: None,
                work: Work::Open {
                    index: None,
                    capacity: 1000,
                },
            },
            &AtomicBool::new(false),
            &sender,
        );
        match receiver.try_recv() {
            Ok(Message::Unreadable(key, None)) => assert_eq!(key, "d"),
            _ => panic!("expected an unreadable row with no numbers"),
        }
    }

    #[test]
    fn a_volume_with_only_used_and_free_adds_up() {
        let b = unreadable(1000, 400);
        assert_eq!(b.used(), 600);
        assert_eq!(b.of(Category::Free), 400);
        // A system that says more free than total does not underflow.
        assert_eq!(unreadable(10, 99).used(), 0);
    }

    #[test]
    fn the_combined_bar_sums_rows_and_skips_the_ones_without_numbers() {
        let rows = [
            row(Some(unreadable(1000, 400))),
            row(None),
            row(Some(Breakdown {
                partial: true,
                ..unreadable(500, 500)
            })),
        ];
        let all = combine(&rows);
        assert_eq!(all.capacity, 1500);
        assert_eq!(all.used(), 600);
        assert_eq!(all.of(Category::Free), 900);
        assert!(all.partial);
        assert_eq!(combine(&[]), Breakdown::default());
    }

    #[test]
    fn the_used_share_is_clamped_and_zero_without_a_capacity() {
        assert_eq!(row(None).used_share(), 0.0);
        assert_eq!(row(Some(Breakdown::default())).used_share(), 0.0);
        assert!((row(Some(unreadable(1000, 750))).used_share() - 0.25).abs() < 1e-6);
        let over = Breakdown {
            bytes: [u64::MAX; 13],
            capacity: 10,
            ..Breakdown::default()
        };
        assert_eq!(row(Some(over)).used_share(), 1.0);
    }
}
