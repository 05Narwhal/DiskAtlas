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

//! Keeping a ready host-drive index current while the app runs (X3 S3, Z2 "without the
//! service"): a platform watcher on the drive collects the folders that changed, and a
//! background refresh lists only those folders again. The scheduling is plain functions so it
//! can be tested; the [`IndexStore`](super::index_store::IndexStore) owns the [`Live`] state and
//! does the swapping.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use disk_atlas_lib::error::Error;
use disk_atlas_lib::search::dict::Dictionaries;
use disk_atlas_lib::search::{Index, Refreshed, refresh, refresh_checked, refresh_dirty};
use disk_atlas_lib::sizes::watch::{MAX_BATCH_DIRS, WatchBatch, Watcher};
use disk_atlas_lib::sys::Background;
use gpui::Task;

use super::index_trace;
use super::search::cache_sibling;

/// A refresh starts at most this often per source; changes arriving meanwhile are collected.
/// The shortest gap; larger indexes wait longer ([`refresh_every`]).
pub const REFRESH_EVERY: Duration = Duration::from_secs(10);

/// The longest gap between two refreshes of one source.
pub const REFRESH_EVERY_MAX: Duration = Duration::from_secs(120);

/// The gap between refreshes for an index of `entries`: 10 s per million entries, from
/// [`REFRESH_EVERY`] to [`REFRESH_EVERY_MAX`]. Every refresh rebuilds the whole index, measured
/// at about 2.7 s of CPU for 5.95M entries (performance.md, X3 S3), so a busy 6M drive costs
/// about 5% of one core at 60 s instead of 27% at 10 s.
pub fn refresh_every(entries: u32) -> Duration {
    let per_million = u64::from(entries.div_ceil(1_000_000));
    REFRESH_EVERY
        .saturating_mul(u32::try_from(per_million).unwrap_or(u32::MAX))
        .clamp(REFRESH_EVERY, REFRESH_EVERY_MAX)
}

/// A live-refreshed index is saved to the cache at most this often per source.
pub const SAVE_EVERY: Duration = Duration::from_secs(300);

/// How often the foreground looks at what the watcher collected.
pub const POLL: Duration = Duration::from_secs(2);

/// What the watcher has reported since the last refresh started.
#[derive(Debug, Default)]
pub struct Collected {
    dirty: HashSet<PathBuf>,
    rescan: bool,
}

impl Collected {
    /// Adds one batch. More folders than a batch may hold become a rescan.
    pub fn merge(&mut self, batch: WatchBatch) {
        if self.rescan {
            return;
        }
        match batch {
            WatchBatch::Rescan => self.rescan = true,
            WatchBatch::Dirs(dirs) => {
                self.dirty.extend(dirs);
                if self.dirty.len() > MAX_BATCH_DIRS {
                    self.rescan = true;
                }
            }
        }
        if self.rescan {
            self.dirty.clear();
        }
    }

    fn is_empty(&self) -> bool {
        !self.rescan && self.dirty.is_empty()
    }
}

/// What a refresh should do.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// List again only these folders.
    Dirty(HashSet<PathBuf>),
    /// Compare every saved folder's time.
    Full,
    /// The first pass over an index just loaded from the cache (X8 B3): as `Full`, but when
    /// nothing changed the loaded index stays.
    CatchUp,
}

/// Takes what was collected as a plan when a refresh may start now: something changed, none is
/// running, and the last one started at least `every` ago.
pub fn next_plan(
    collected: &mut Collected,
    running: bool,
    last_start: Option<Instant>,
    every: Duration,
    now: Instant,
) -> Option<Plan> {
    if running || collected.is_empty() {
        return None;
    }
    if last_start.is_some_and(|at| now.saturating_duration_since(at) < every) {
        return None;
    }
    let taken = std::mem::take(collected);
    Some(if taken.rescan {
        Plan::Full
    } else {
        Plan::Dirty(taken.dirty)
    })
}

/// True when a refreshed index is waiting to be saved and the last save is old enough.
pub fn save_due(unsaved: bool, last_save: Instant, now: Instant) -> bool {
    unsaved && now.saturating_duration_since(last_save) >= SAVE_EVERY
}

/// True for a folder inside the app's own data folder (cache, saved indexes, logs): changes
/// there are the app's own writes and must not start a refresh. Where the system compares
/// paths without case, so does this.
pub fn is_own_folder(folder: &Path, own: Option<&Path>) -> bool {
    let Some(own) = own else {
        return false;
    };
    if cfg!(windows) {
        let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        lower(folder).starts_with(lower(own))
    } else {
        folder.starts_with(own)
    }
}

/// The app's data folder: the parent of the saved-index and thumbnail folders.
fn own_folder() -> Option<PathBuf> {
    cache_sibling("meta")?.parent().map(Path::to_path_buf)
}

/// A refresh in flight: dropping it sets the flag that stops the walk.
pub struct RefreshJob {
    pub cancel: Arc<AtomicBool>,
    pub _task: Task<()>,
}

impl Drop for RefreshJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// The live watching of one source's index.
pub struct Live {
    /// Tells a stale callback from the current one.
    pub token: u64,
    pub name: String,
    pub root: PathBuf,
    pub collected: Arc<Mutex<Collected>>,
    /// `None` until the watcher has started.
    pub watcher: Option<Watcher>,
    pub job: Option<RefreshJob>,
    pub last_start: Option<Instant>,
    /// The gap between refreshes, from the index's size ([`refresh_every`]).
    pub every: Duration,
    pub last_save: Instant,
    /// The ready index changed since it was saved.
    pub unsaved: bool,
    /// The ready index is a saved one whose first catch-up has not ended (X8 B3).
    pub catching_up: bool,
    pub _poll: Option<Task<()>>,
}

impl Live {
    pub fn new(token: u64, name: String, root: PathBuf) -> Self {
        Self {
            token,
            name,
            root,
            collected: Arc::default(),
            watcher: None,
            job: None,
            last_start: None,
            every: REFRESH_EVERY,
            last_save: Instant::now(),
            unsaved: false,
            catching_up: false,
            _poll: None,
        }
    }

    /// Takes the plan for a refresh to start at `now`, if one is due.
    pub fn plan(&mut self, now: Instant) -> Option<Plan> {
        let mut collected = self
            .collected
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        next_plan(
            &mut collected,
            self.job.is_some(),
            self.last_start,
            self.every,
            now,
        )
    }
}

/// Starts the watcher on `root`. Blocking: the background executor. Its sink only merges into
/// `collected`; the foreground reads it on its poll.
pub fn start_watcher(root: &Path, collected: Arc<Mutex<Collected>>) -> Result<Watcher, Error> {
    let own = own_folder();
    Watcher::new(
        root,
        Box::new(move |folder| !is_own_folder(folder, own.as_deref())),
        Box::new(move |batch| {
            collected
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .merge(batch);
        }),
    )
}

/// Brings `old` up to date as `plan` says, and works out its dictionaries. Blocking: the
/// background executor. `Ok(None)` when cancelled.
pub fn run_refresh(
    root: &Path,
    name: &str,
    old: &Index,
    plan: &Plan,
    cancel: &AtomicBool,
) -> Result<Option<(Index, Dictionaries)>, Error> {
    let _background = Background::enter();
    let _job = disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::IndexRefresh);
    let mut ignore = |_| {};
    let started = Instant::now();
    let built = match plan {
        Plan::Dirty(dirty) => refresh_dirty(root, name, old, dirty, cancel, &mut ignore)?,
        Plan::Full => refresh(root, name, old, cancel, &mut ignore)?,
        Plan::CatchUp => match refresh_checked(root, name, old, cancel, &mut ignore)? {
            Some(Refreshed::Changed(index, listed)) => Some((index, listed)),
            Some(Refreshed::Unchanged) | None => None,
        },
    };
    let catch_up = *plan == Plan::CatchUp;
    if catch_up {
        index_trace::line(|| {
            format!(
                "{name}: catch-up listed {} folders in {} ms",
                built.as_ref().map_or(0, |(_, listed)| *listed),
                started.elapsed().as_millis()
            )
        });
    }
    let Some((index, listed)) = built else {
        return Ok(None);
    };
    tracing::debug!(
        listed,
        entries = index.len(),
        "a live index refresh finished"
    );
    let index = match old.identity() {
        Some(identity) => index.with_identity(identity),
        None => index,
    };
    // Picture values are the store's, per index.
    let dicts = Dictionaries::of(&index);
    Ok(Some((index, dicts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: Duration = REFRESH_EVERY;

    fn dirs(names: &[&str]) -> WatchBatch {
        WatchBatch::Dirs(names.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn a_catch_up_gives_an_index_only_when_the_folder_changed() {
        use disk_atlas_lib::fs::native::NativeFs;
        let dir = std::env::temp_dir().join(format!("disk-atlas-x8-b3-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a").join("one.txt"), b"1").unwrap();
        let fs = NativeFs::new(dir.clone(), "T").unwrap();
        let cancel = AtomicBool::new(false);
        let build = || {
            disk_atlas_lib::search::build(&fs, &cancel, &mut |_| {})
                .unwrap()
                .unwrap()
        };
        // NTFS reports a folder's own time late in its parent's listing, until the folder
        // itself has been opened: the first build opens `a`, the second reads its real time.
        build();
        let old = build();
        let same = run_refresh(&dir, "T", &old, &Plan::CatchUp, &cancel).unwrap();
        assert!(same.is_none(), "the saved index stays as it is");
        std::fs::write(dir.join("a").join("two.txt"), b"2").unwrap();
        let (new, _) = run_refresh(&dir, "T", &old, &Plan::CatchUp, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(new.len(), old.len() + 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn batches_merge_and_a_plan_waits_for_the_debounce() {
        let mut c = Collected::default();
        let t0 = Instant::now();
        assert_eq!(next_plan(&mut c, false, None, E, t0), None, "nothing yet");
        c.merge(dirs(&["a", "b"]));
        c.merge(dirs(&["b", "c"]));
        let soon = t0 + Duration::from_secs(3);
        assert_eq!(next_plan(&mut c, false, Some(t0), E, soon), None);
        let busy = t0 + Duration::from_secs(30);
        assert_eq!(next_plan(&mut c, true, None, E, busy), None);
        let Some(Plan::Dirty(set)) = next_plan(&mut c, false, Some(t0), E, t0 + E) else {
            panic!("a plan was due");
        };
        assert_eq!(set.len(), 3);
        assert!(c.is_empty(), "taken");
    }

    #[test]
    fn bigger_indexes_refresh_less_often() {
        assert_eq!(refresh_every(0), REFRESH_EVERY);
        assert_eq!(refresh_every(400_000), REFRESH_EVERY);
        assert_eq!(refresh_every(5_951_013), Duration::from_secs(60));
        assert_eq!(refresh_every(u32::MAX), REFRESH_EVERY_MAX);
        let mut c = Collected::default();
        c.merge(dirs(&["a"]));
        let t0 = Instant::now();
        let every = refresh_every(6_000_000);
        let early = t0 + REFRESH_EVERY;
        assert_eq!(next_plan(&mut c, false, Some(t0), every, early), None);
        assert!(next_plan(&mut c, false, Some(t0), every, t0 + every).is_some());
    }

    #[test]
    fn a_rescan_or_too_many_folders_is_a_full_refresh() {
        let t0 = Instant::now();
        let mut c = Collected::default();
        c.merge(dirs(&["a"]));
        c.merge(WatchBatch::Rescan);
        c.merge(dirs(&["b"]));
        assert_eq!(next_plan(&mut c, false, None, E, t0), Some(Plan::Full));

        let many = (0..=MAX_BATCH_DIRS).map(|n| PathBuf::from(n.to_string()));
        c.merge(WatchBatch::Dirs(many.collect()));
        assert_eq!(next_plan(&mut c, false, None, E, t0), Some(Plan::Full));
    }

    #[test]
    fn saves_wait_five_minutes_and_need_a_change() {
        let t0 = Instant::now();
        assert!(!save_due(true, t0, t0 + Duration::from_secs(60)));
        assert!(!save_due(false, t0, t0 + SAVE_EVERY));
        assert!(save_due(true, t0, t0 + SAVE_EVERY));
    }

    #[test]
    fn the_app_data_folder_is_not_watched() {
        let own = Path::new(if cfg!(windows) {
            r"C:\Users\u\AppData\Local\DiskAtlas"
        } else {
            "/home/u/.cache/disk-atlas"
        });
        assert!(is_own_folder(&own.join("index"), Some(own)));
        assert!(is_own_folder(own, Some(own)));
        assert!(!is_own_folder(own.parent().unwrap(), Some(own)));
        assert!(!is_own_folder(own, None));
    }
}
