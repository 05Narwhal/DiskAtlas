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

//! Rows with no host path (a disk, an image, an archive) dragged out of the window (x9 D1).
//!
//! Other programs take a drop of files only as host paths. So when such a drag leaves the
//! window, its rows are copied out, read only, into a fresh folder under the app's cache
//! (`<cache>/drag/<stamp>`) on a thread of their own while the user drags, and the OS drag
//! carries the paths they will have there. The drop waits for the copy to end
//! ([`Staging::wait`]) and the target then copies (or moves) them from the cache like any
//! other files. A cancelled drag throws its folder away; folders left by drops are removed by
//! the next drag once they are an hour old.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use disk_atlas_lib::extract::names::sanitize;
use disk_atlas_lib::extract::{CopyOptions, CopySummary, HostRules, Item, copy_out};

use crate::state::transfers::Selection;

/// How old a stage folder must be before a later drag removes it. Long enough for a target
/// that reads the files some time after the drop (a browser's upload, a mail draft).
const KEEP: Duration = Duration::from_secs(60 * 60);

/// Most old stage folders one sweep looks at.
const MAX_SWEEP: usize = 256;

/// The rows of the staged drag now running (or just ended): a drop that lands in one of our own
/// windows copies them straight from their source instead of from the stage (Y1 item 2).
struct Live {
    dir: PathBuf,
    selection: Selection,
    /// The stage's copy: a claimed drop stops and removes it.
    staging: Arc<Staging>,
    /// Bumped by each new drag, so a late clear never removes a newer drag's entry.
    seq: u64,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static LIVE_SEQ: AtomicU64 = AtomicU64::new(0);

/// How long the drag's rows stay claimable after the drag loop returns: GPUI may deliver the
/// drop a moment after the release.
const LIVE_GRACE: Duration = Duration::from_secs(5);

/// A staged drag of `selection` into `dir` starts. Returns the number to give [`end_live`].
#[cfg_attr(not(windows), allow(dead_code))]
pub fn begin_live(dir: &Path, selection: &Selection, staging: &Arc<Staging>) -> u64 {
    let seq = LIVE_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(mut live) = LIVE.lock() {
        *live = Some(Live {
            dir: dir.to_path_buf(),
            selection: selection.clone(),
            staging: Arc::clone(staging),
            seq,
        });
    }
    seq
}

/// The staged drag `seq` has ended: its rows are claimable for a few seconds more, then let go
/// (the entry holds the source filesystem).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn end_live(seq: u64) {
    let spawned = std::thread::Builder::new()
        .name("drag-live".into())
        .spawn(move || {
            std::thread::sleep(LIVE_GRACE);
            if let Ok(mut live) = LIVE.lock()
                && live.as_ref().is_some_and(|held| held.seq == seq)
            {
                *live = None;
            }
        });
    if spawned.is_err()
        && let Ok(mut live) = LIVE.lock()
        && live.as_ref().is_some_and(|held| held.seq == seq)
    {
        *live = None;
    }
}

/// Whether a staged drag is running: the drop source's cue to skip the stage.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_live() -> bool {
    LIVE.lock().is_ok_and(|live| live.is_some())
}

/// The rows behind `dropped`, when every dropped path is one the live staged drag predicted in
/// its stage folder: the drop then goes straight from the source (no stage, no temp files).
///
/// A claim stops the stage and removes its folder: the caller must go direct, or tell the user
/// why it cannot (a target that only takes host paths).
pub fn claim(dropped: &[PathBuf]) -> Option<Selection> {
    let live = LIVE.lock().ok()?;
    let live = live.as_ref()?;
    if !claims(&live.dir, dropped) {
        return None;
    }
    tracing::info!("drag out: dropped in the app, copying direct, stage discarded");
    live.staging.discard();
    Some(live.selection.clone())
}

/// Whether every path of `dropped` sits directly in the stage folder `dir`.
fn claims(dir: &Path, dropped: &[PathBuf]) -> bool {
    !dropped.is_empty() && dropped.iter().all(|path| path.parent() == Some(dir))
}

/// What a finished copy left in its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    /// The paths made directly in the stage folder, AppleDouble sidecars included.
    pub paths: Vec<PathBuf>,
    /// Files and folders that could not be read and were left out.
    pub failed: u64,
}

enum State {
    Running,
    Done(Result<Staged, String>),
}

/// One drag's copy into its stage folder.
pub struct Staging {
    dir: PathBuf,
    state: Mutex<State>,
    ready: Condvar,
    cancel: AtomicBool,
    /// The drag ended without a drop: the folder goes once the copy has stopped.
    discard: AtomicBool,
}

impl Staging {
    /// Starts copying `selection` into the new, empty folder `dir`, on a thread of its own:
    /// it must keep going while the UI thread sits in the OS drag loop.
    pub fn start(selection: Selection, dir: PathBuf) -> Arc<Staging> {
        let staging = Arc::new(Staging {
            dir,
            state: Mutex::new(State::Running),
            ready: Condvar::new(),
            cancel: AtomicBool::new(false),
            discard: AtomicBool::new(false),
        });
        let worker = Arc::clone(&staging);
        let spawned = std::thread::Builder::new()
            .name("drag-stage".into())
            .spawn(move || worker.run(&selection));
        if let Err(error) = spawned {
            staging.finish(Err(format!("could not start the copy: {error}")));
        }
        staging
    }

    /// A copy someone else runs into `dir` (a paste's is a row of the Transfers window): it
    /// ends when [`Staging::finish`] or [`Staging::finish_copy`] is called.
    pub(crate) fn pending(dir: PathBuf) -> Arc<Staging> {
        Arc::new(Staging {
            dir,
            state: Mutex::new(State::Running),
            ready: Condvar::new(),
            cancel: AtomicBool::new(false),
            discard: AtomicBool::new(false),
        })
    }

    fn run(&self, selection: &Selection) {
        let started = std::time::Instant::now();
        let mut ignore = |_: disk_atlas_lib::extract::CopyEvent<'_>| {};
        let result = copy_out(
            selection.fs.as_ref(),
            &selection.items,
            &self.dir,
            &CopyOptions::default(),
            &self.cancel,
            &mut ignore,
        );
        let result = result.map_err(|error| error.to_string());
        tracing::debug!(ok = result.is_ok(), took = ?started.elapsed(), "drag out: staged");
        self.finish_copy(result.as_ref());
    }

    /// The folder the copy goes into.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Ends the copy with what `copy_out` into [`Staging::dir`] reported.
    pub(crate) fn finish_copy(&self, summary: Result<&CopySummary, &String>) {
        self.finish(match summary {
            Ok(summary) if summary.cancelled => Err("cancelled".to_owned()),
            Ok(summary) if summary.created.is_empty() => Err(summary
                .first_failures
                .first()
                .map_or_else(|| "nothing could be read".to_owned(), |(_, e)| e.clone())),
            Ok(summary) => Ok(Staged {
                paths: in_folder(&self.dir, &summary.created),
                failed: summary.failed,
            }),
            Err(error) => Err(error.clone()),
        });
    }

    pub(crate) fn finish(&self, result: Result<Staged, String>) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        *state = State::Done(result);
        if self.discard.load(Ordering::Relaxed) {
            remove(&self.dir);
        }
        self.ready.notify_all();
    }

    /// The copy's result once it has ended, waiting at most `timeout`; `None` while it runs.
    pub fn wait(&self, timeout: Duration) -> Option<Result<Staged, String>> {
        let state = self.state.lock().ok()?;
        let (state, _) = self
            .ready
            .wait_timeout_while(state, timeout, |state| matches!(state, State::Running))
            .ok()?;
        match &*state {
            State::Running => None,
            State::Done(result) => Some(result.clone()),
        }
    }

    /// The drag ended without a drop: stop the copy and remove what it made.
    pub fn discard(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        let Ok(state) = self.state.lock() else {
            return;
        };
        self.discard.store(true, Ordering::Relaxed);
        if matches!(*state, State::Done(_)) {
            remove(&self.dir);
        }
    }
}

/// Held by whoever has to run a pending [`Staging`]'s copy. Dropped with the copy not ended (the
/// job was stopped before it ran, or it panicked), it ends it as cancelled, so a program
/// waiting for the files is let go.
pub struct Owed(pub Arc<Staging>);

impl Drop for Owed {
    fn drop(&mut self) {
        if self.0.wait(Duration::ZERO).is_none() {
            self.0.finish(Err("cancelled".to_owned()));
        }
    }
}

/// `created` (the copy's direct children of `dir`, which it names from the canonical folder:
/// `\\?\C:\…` on Windows) rejoined to `dir` as given. Explorer takes no verbatim paths in a
/// drop: it answers Copy and copies nothing.
fn in_folder(dir: &Path, created: &[PathBuf]) -> Vec<PathBuf> {
    created
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| dir.join(name))
        .collect()
}

fn remove(dir: &Path) {
    if let Err(error) = std::fs::remove_dir_all(dir) {
        tracing::debug!(%error, dir = %dir.display(), "drag out: stage folder not removed");
    }
}

/// `<cache>/drag`, where stage folders live; `None` when the variables it comes from are
/// missing (then such drags end at the window's edge as before).
pub fn root() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows) {
        Some(
            PathBuf::from(var("LOCALAPPDATA")?)
                .join("DiskAtlas")
                .join("drag"),
        )
    } else {
        None
    }
}

/// Makes a new, empty stage folder under `root`, first removing the folders older than
/// [`KEEP`]. Blocking: it touches the disk.
pub fn new_folder(root: &Path) -> std::io::Result<PathBuf> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(root)?;
    sweep(root, SystemTime::now());
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = root.join(format!("{stamp}-{}-{seq}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

/// A folder name under `root` that is never made: the key a drag of virtual files (no stage)
/// puts its predicted paths under, so a drop inside the app can claim them like a stage's.
pub fn virtual_dir(root: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    root.join(format!("virtual-{}-{seq}", std::process::id()))
}

/// Removes the stage folders in `root` last changed more than [`KEEP`] before `now`.
fn sweep(root: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten().take(MAX_SWEEP) {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > KEEP);
        if old && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove(&entry.path());
        }
    }
}

/// The paths `items` will most likely have in `dir`, for the OS drag before the copy ends: the
/// names made legal for this host. A target that reads them early (GPUI does, on enter) sees
/// these; the drop itself gets the real list.
pub fn predicted(dir: &Path, items: &[Item]) -> Vec<PathBuf> {
    items
        .iter()
        .map(|item| dir.join(sanitize(&item.name, HostRules::current()).as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_dropped_before_it_ran_lets_the_waiter_go() {
        let staging = Staging::pending(PathBuf::from("nowhere"));
        drop(Owed(Arc::clone(&staging)));
        assert_eq!(
            staging.wait(Duration::ZERO),
            Some(Err("cancelled".to_owned()))
        );
    }

    #[test]
    fn only_paths_made_in_the_stage_folder_are_claimed() {
        let dir = Path::new("stage");
        assert!(claims(dir, &[dir.join("a"), dir.join("b")]));
        assert!(!claims(dir, &[]));
        assert!(!claims(
            dir,
            &[dir.join("a"), PathBuf::from("other").join("b")]
        ));
        assert!(!claims(dir, &[dir.join("a").join("deeper")]));
    }

    #[test]
    fn predicted_names_are_legal_on_this_host() {
        let dir = Path::new("stage");
        let items = [Item {
            node: disk_atlas_lib::fs::NodeId(7),
            name: "a/b".to_owned(),
        }];
        let paths = predicted(dir, &items);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].parent(), Some(dir));
        let name = paths[0].file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(!name.contains('/'), "{name}");
    }

    #[test]
    fn staged_paths_keep_the_folder_as_given_not_its_canonical_form() {
        let dir = Path::new(r"C:\cache\drag\1");
        let created = [
            PathBuf::from(r"\\?\C:\cache\drag\1\Docs"),
            PathBuf::from(r"\\?\C:\cache\drag\1\._a.txt"),
        ];
        assert_eq!(
            in_folder(dir, &created),
            [dir.join("Docs"), dir.join("._a.txt")]
        );
    }

    #[test]
    fn a_sweep_keeps_new_folders_and_removes_old_ones() {
        let root = std::env::temp_dir().join(format!("da-drag-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let fresh = new_folder(&root).expect("stage folder");
        assert!(fresh.is_dir());
        // Seen from two hours on, the folder is old.
        sweep(&root, SystemTime::now() + 2 * KEEP);
        assert!(!fresh.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
