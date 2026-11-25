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

//! Bringing a saved host index up to date by folder modification times (X2 §4.7).
//!
//! A host folder has no change marker, so its saved index is walked again instead: a folder
//! whose modified time still equals the saved one keeps its saved children (no listing, one
//! `stat`); a folder that changed is listed again, and its sub-folders are compared the same
//! way. The result goes through the same builder as a full scan, so it is an ordinary
//! [`Index`]. A file edited in place inside an unchanged folder keeps its saved size and time
//! until its folder changes or the index is rebuilt: that is the price of not listing it.

use std::collections::{HashMap, HashSet};

use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::error::Result;
use crate::fs::native::{FIRST_SCAN_ID, ROOT, gather, scan_workers, timestamp};
use crate::fs::{MAX_SCAN_FOLDERS, NodeId, NodeKind, ScanEntry, ScanSummary};
use crate::search::build::{BuildProgress, INDEX_LIMITS, ScanSource, build_scan};
use crate::search::index::Index;
use crate::sys::Background;

const NONE: u32 = u32::MAX;

/// First child and next sibling of every entry of an index, from one pass over `parent`
/// (entries are in pre-order, so children come in listing order).
struct Links {
    first_child: Vec<u32>,
    next_sibling: Vec<u32>,
}

impl Links {
    fn of(old: &Index) -> Self {
        let n = old.len() as usize;
        let mut first_child = vec![NONE; n];
        let mut next_sibling = vec![NONE; n];
        let mut last_child = vec![NONE; n];
        for j in 1..old.len() {
            let Some(p) = old.parent(j).map(|p| p as usize).filter(|&p| p < n) else {
                continue;
            };
            let last = last_child.get(p).copied().unwrap_or(NONE);
            if last != NONE {
                if let Some(slot) = next_sibling.get_mut(last as usize) {
                    *slot = j;
                }
            } else if let Some(slot) = first_child.get_mut(p) {
                *slot = j;
            }
            if let Some(slot) = last_child.get_mut(p) {
                *slot = j;
            }
        }
        Self {
            first_child,
            next_sibling,
        }
    }

    /// The children of folder `i`, in the order they were listed.
    fn children(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let mut next = self.first_child.get(i as usize).copied().unwrap_or(NONE);
        std::iter::from_fn(move || {
            if next == NONE {
                return None;
            }
            let at = next;
            next = self.next_sibling.get(at as usize).copied().unwrap_or(NONE);
            Some(at)
        })
    }
}

/// Builds the index of the host folder `root` (shown as `name`) from `old`, its saved index:
/// folders whose modified time is unchanged are not listed. `Ok(None)` when `cancel` is set.
/// Blocking: call it on a background thread. Also returns how many folders were listed again,
/// for the caller's log.
///
/// # Errors
///
/// As [`build`](crate::search::build): the walk's own failures (too many folders).
pub fn refresh(
    root: &Path,
    name: &str,
    old: &Index,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(BuildProgress),
) -> Result<Option<(Index, u64)>> {
    match refresh_checked(root, name, old, cancel, progress)? {
        None => Ok(None),
        Some(Refreshed::Changed(index, listed)) => Ok(Some((index, listed))),
        // Nothing changed: the same walk, which keeps every saved folder, gives the index.
        Some(Refreshed::Unchanged) => rebuild_from(
            root,
            name,
            old,
            &Reuse::Unless(&HashSet::new()),
            cancel,
            progress,
        ),
    }
}

/// What [`refresh_checked`] found.
pub enum Refreshed {
    /// Every saved folder still has its saved modified time: the saved index is current as it
    /// is, and no new index was built.
    Unchanged,
    /// The new index, and how many folders were listed again.
    Changed(Index, u64),
}

/// [`refresh`] in two steps (X4 S2). First every saved folder's time is compared, in parallel
/// on [`scan_workers`] background threads and without building anything; when none changed the
/// answer is [`Refreshed::Unchanged`] and the caller keeps the saved index. Otherwise the index
/// is built from the saved one, listing again only the folders found changed. The index is the
/// same as [`refresh`]'s sequential walk gives (a test holds the two together).
///
/// # Errors
///
/// As [`refresh`].
pub fn refresh_checked(
    root: &Path,
    name: &str,
    old: &Index,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(BuildProgress),
) -> Result<Option<Refreshed>> {
    let links = Links::of(old);
    let (reuse_changed, slow) = match survey(root, old, &links, cancel) {
        Survey::Cancelled => return Ok(None),
        Survey::Changed(changed) if changed.is_empty() => return Ok(Some(Refreshed::Unchanged)),
        Survey::Changed(changed) => (changed, false),
        // A saved name that cannot be joined back to a path: compare the slow way.
        Survey::Fallback => (HashSet::new(), true),
    };
    let reuse = if slow {
        Reuse::ByTime
    } else {
        Reuse::Unless(&reuse_changed)
    };
    Ok(rebuild_from(root, name, old, &reuse, cancel, progress)?
        .map(|(index, listed)| Refreshed::Changed(index, listed)))
}

enum Survey {
    Cancelled,
    Fallback,
    Changed(HashSet<PathBuf>),
}

/// Folders per claim of a survey worker.
const SURVEY_CHUNK: usize = 64;

/// The host paths of the saved folders whose modified time is no longer the saved one (or whose
/// names cannot be joined back to a path), found by walking the saved tree level by level and
/// reading each level's times on [`scan_workers`] threads in background mode.
fn survey(root: &Path, old: &Index, links: &Links, cancel: &AtomicBool) -> Survey {
    let workers = scan_workers();
    let mut changed = HashSet::new();
    let mut level: Vec<(u32, PathBuf)> = vec![(0, root.to_path_buf())];
    while !level.is_empty() {
        let moved: Vec<AtomicBool> = (0..level.len()).map(|_| AtomicBool::new(false)).collect();
        let next = AtomicUsize::new(0);
        let work = || {
            let _background = Background::enter();
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let from = next.fetch_add(SURVEY_CHUNK, Ordering::Relaxed);
                let Some(chunk) = level.get(from..).filter(|chunk| !chunk.is_empty()) else {
                    return;
                };
                for (at, (saved, path)) in chunk.iter().take(SURVEY_CHUNK).enumerate() {
                    // A folder whose time differs may still hold exactly its saved children
                    // (NTFS reports a folder's own time late in its parent's listing, and the
                    // root has no saved time): one listing tells, and then it is not changed.
                    if (*saved == 0 || !unchanged(old, links, *saved, path))
                        && !folder_same(path, old, links, *saved)
                        && let Some(flag) = moved.get(from.saturating_add(at))
                    {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
            }
        };
        if workers <= 1 || level.len() <= SURVEY_CHUNK {
            work();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(work);
                }
            });
        }
        if cancel.load(Ordering::Relaxed) {
            return Survey::Cancelled;
        }
        let mut below = Vec::new();
        for ((saved, path), flag) in level.into_iter().zip(&moved) {
            for j in links.children(saved).filter(|&j| old.is_folder(j)) {
                if old.name(j).contains('\u{FFFD}') {
                    return Survey::Fallback;
                }
                below.push((j, path.join(old.name(j))));
            }
            if flag.load(Ordering::Relaxed) {
                changed.insert(path);
            }
        }
        level = below;
    }
    Survey::Changed(changed)
}

/// True when listing the folder at `path` gives exactly the saved children of entry `saved`:
/// the same names, kinds, sizes, times and flags (the order of the listing is not compared).
fn folder_same(path: &Path, old: &Index, links: &Links, saved: u32) -> bool {
    let Ok(listing) = fs::read_dir(path) else {
        return false;
    };
    let kept: HashMap<&str, u32> = links.children(saved).map(|j| (old.name(j), j)).collect();
    let mut seen = 0_usize;
    for item in listing {
        let Ok(entry) = item else {
            return false;
        };
        let g = gather(&entry);
        let name = g.name.to_string_lossy();
        let same = kept
            .get(&*name)
            .and_then(|&j| old.entry(j))
            .is_some_and(|e| {
                e.kind == g.kind
                    && e.size == g.size
                    && e.modified == g.modified
                    && e.flags == g.flags
            });
        if !same {
            return false;
        }
        seen = seen.saturating_add(1);
    }
    seen == kept.len()
}

/// Like [`refresh`], for a caller that knows which folders changed (the live watcher of the
/// app, X3 S3): a saved folder is listed again only when its host path is in `dirty`, and every
/// other saved folder keeps its saved children with no `stat` at all. A folder missing from
/// the saved index is listed in full; a dirty path that is not in the index is ignored (its
/// parent's listing brings it in). Paths are compared as [`Path`]s, with no case folding, as
/// the watcher reports them.
///
/// # Errors
///
/// As [`refresh`].
pub fn refresh_dirty(
    root: &Path,
    name: &str,
    old: &Index,
    dirty: &HashSet<PathBuf>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(BuildProgress),
) -> Result<Option<(Index, u64)>> {
    rebuild_from(root, name, old, &Reuse::Unless(dirty), cancel, progress)
}

fn rebuild_from(
    root: &Path,
    name: &str,
    old: &Index,
    reuse: &Reuse<'_>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(BuildProgress),
) -> Result<Option<(Index, u64)>> {
    let links = Links::of(old);
    let mut listed = 0_u64;
    let built = build_scan(
        ScanSource {
            root: ROOT,
            name,
            identity: None,
            scan: &mut |visit| scan_reusing(root, old, &links, reuse, &mut listed, visit),
        },
        cancel,
        progress,
        INDEX_LIMITS,
    )?;
    Ok(built.map(|index| (index, listed)))
}

/// How a saved folder is judged: by its modified time, or by being named as changed.
enum Reuse<'a> {
    ByTime,
    Unless(&'a HashSet<PathBuf>),
}

impl Reuse<'_> {
    /// True when the saved children of entry `saved`, at host `path`, can be kept.
    fn keeps(&self, old: &Index, links: &Links, saved: u32, path: &Path) -> bool {
        match self {
            Self::ByTime => unchanged(old, links, saved, path),
            Self::Unless(dirty) => !dirty.contains(path) && joinable(old, links, saved),
        }
    }
}

/// A folder waiting to be walked: its id in this scan, its host path and its saved entry.
struct Pending {
    id: NodeId,
    path: PathBuf,
    saved: Option<u32>,
}

fn scan_reusing(
    root: &Path,
    old: &Index,
    links: &Links,
    reuse: &Reuse<'_>,
    listed: &mut u64,
    visit: &mut dyn FnMut(ScanEntry<'_>) -> ControlFlow<()>,
) -> Result<ScanSummary> {
    let mut summary = ScanSummary::default();
    let mut queue = Vec::new();
    queue.push(Pending {
        id: ROOT,
        path: root.to_path_buf(),
        saved: Some(0),
    });
    let mut folders: u64 = 1;
    let mut next_id = FIRST_SCAN_ID.0;

    // One level of folders at a time: their times are compared (a survey has done the
    // parallel work already when the caller is `refresh_checked`), then the level is walked in order.
    while !queue.is_empty() {
        let level: Vec<Pending> = std::mem::take(&mut queue);
        let same: Vec<bool> = level
            .iter()
            .map(|p| {
                p.saved
                    .is_some_and(|saved| reuse.keeps(old, links, saved, &p.path))
            })
            .collect();
        for (
            Pending {
                id: dir,
                path,
                saved,
            },
            same,
        ) in level.into_iter().zip(same)
        {
            if let (Some(saved), true) = (saved, same) {
                for j in links.children(saved) {
                    let Some(e) = old.entry(j) else {
                        continue;
                    };
                    let node = NodeId(next_id);
                    next_id = next_id.saturating_add(1);
                    summary.entries = summary.entries.saturating_add(1);
                    let flow = visit(ScanEntry {
                        node,
                        parent: dir,
                        name: e.name,
                        kind: e.kind,
                        size: e.size,
                        resource_size: e.resource_size,
                        modified: e.modified,
                        flags: e.flags,
                        finder_type: None,
                    });
                    if flow.is_break() {
                        return Ok(summary);
                    }
                    if e.kind == NodeKind::Directory && folders < MAX_SCAN_FOLDERS {
                        folders = folders.saturating_add(1);
                        queue.push(Pending {
                            id: node,
                            path: path.join(e.name),
                            saved: Some(j),
                        });
                    }
                }
                continue;
            }

            *listed = listed.saturating_add(1);
            let Ok(listing) = fs::read_dir(&path) else {
                summary.skipped = summary.skipped.saturating_add(1);
                continue;
            };
            // The saved sub-folders by name, to compare their times when they are reached.
            let by_name: HashMap<&str, u32> = saved
                .map(|s| {
                    links
                        .children(s)
                        .filter(|&j| old.is_folder(j))
                        .map(|j| (old.name(j), j))
                        .collect()
                })
                .unwrap_or_default();
            for item in listing {
                let Ok(entry) = item else {
                    summary.skipped = summary.skipped.saturating_add(1);
                    break;
                };
                let g = gather(&entry);
                let node = NodeId(next_id);
                next_id = next_id.saturating_add(1);
                summary.entries = summary.entries.saturating_add(1);
                let name = g.name.to_string_lossy();
                let flow = visit(ScanEntry {
                    node,
                    parent: dir,
                    name: &name,
                    kind: g.kind,
                    size: g.size,
                    resource_size: None,
                    modified: g.modified,
                    flags: g.flags,
                    finder_type: None,
                });
                if flow.is_break() {
                    return Ok(summary);
                }
                if g.kind == NodeKind::Directory && folders < MAX_SCAN_FOLDERS {
                    folders = folders.saturating_add(1);
                    queue.push(Pending {
                        id: node,
                        path: entry.path(),
                        saved: by_name.get(&*name).copied(),
                    });
                }
            }
        }
    }
    Ok(summary)
}

/// True when the folder at `path` has the modified time saved for entry `saved`, and every
/// child folder's name can be walked again from the saved text (a name that is not valid
/// UTF-8 was saved lossily and cannot be joined back to a path).
fn unchanged(old: &Index, links: &Links, saved: u32, path: &Path) -> bool {
    let Some(was) = old.modified_nanos(saved) else {
        return false;
    };
    now_nanos(path) == Some(was) && joinable(old, links, saved)
}

/// The modified time of the folder at `path`, in Unix nanoseconds, as the index stores it.
fn now_nanos(path: &Path) -> Option<i64> {
    #[cfg(windows)]
    if let Some(found) = windows_modified(path) {
        return found;
    }
    timestamp(fs::metadata(path).and_then(|m| m.modified())).map(|t| t.unix_nanos())
}

/// One system call for a folder's time, without opening a handle: `std::fs::metadata` opens,
/// asks and closes, which measured at about 380 us a folder on a busy drive (X4 S2). `None`
/// when the path is too long for the call (the caller then uses `std`); `Some(None)` when the
/// folder cannot be asked about.
#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_modified(path: &Path) -> Option<Option<i64>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
    };
    /// 100 ns ticks from 1601-01-01 to 1970-01-01.
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    // Past MAX_PATH the call needs a `\?\` form that `std` makes for itself.
    if path.as_os_str().len() >= 240 {
        return None;
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `data` is a plain-data struct that the call fills; `wide` is a NUL-terminated
    // UTF-16 string that lives for the call; the info level matches the struct passed.
    let data = unsafe {
        let mut data: WIN32_FILE_ATTRIBUTE_DATA = std::mem::zeroed();
        let ok = GetFileAttributesExW(
            wide.as_ptr(),
            GetFileExInfoStandard,
            std::ptr::from_mut(&mut data).cast(),
        );
        if ok == 0 {
            return Some(None);
        }
        data
    };
    let time = &data.ftLastWriteTime;
    let ticks = (i64::from(time.dwHighDateTime) << 32) | i64::from(time.dwLowDateTime);
    Some(
        ticks
            .checked_sub(UNIX_EPOCH_TICKS)
            .and_then(|t| t.checked_mul(100)),
    )
}

/// True when every child folder's name of entry `saved` can be joined back to a path.
fn joinable(old: &Index, links: &Links, saved: u32) -> bool {
    !links
        .children(saved)
        .any(|j| old.is_folder(j) && old.name(j).contains('\u{FFFD}'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::native::NativeFs;
    use crate::search::build::build;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("disk-atlas-refresh-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn full(dir: &Path) -> Index {
        let fs = NativeFs::new(dir, "root").expect("opens");
        build(&fs, &AtomicBool::new(false), &mut |_| {})
            .expect("builds")
            .expect("not cancelled")
    }

    /// Every path below the root, names joined with `/` (the root's own name left out), sorted.
    fn paths(index: &Index) -> Vec<String> {
        let mut out: Vec<String> = (1..index.len())
            .map(|mut i| {
                let mut names = vec![index.name(i)];
                while let Some(p) = index.parent(i).filter(|&p| p != 0 && p < i) {
                    names.push(index.name(p));
                    i = p;
                }
                names.reverse();
                names.join("/")
            })
            .collect();
        out.sort();
        out
    }

    /// Lets the clock move on so that a change to a folder gives it a new modified time even
    /// on a file system with coarse timestamps (a folder's time cannot be set from a test on
    /// every platform, so the changes themselves move it).
    fn tick() {
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    fn tree(dir: &Path) {
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::create_dir_all(dir.join("c")).unwrap();
        fs::write(dir.join("a/one.txt"), b"1").unwrap();
        fs::write(dir.join("a/b/two.txt"), b"22").unwrap();
        fs::write(dir.join("c/three.txt"), b"333").unwrap();
        fs::write(dir.join("top.txt"), b"4444").unwrap();
    }

    fn run(dir: &Path, old: &Index) -> (Index, u64) {
        refresh(dir, "root", old, &AtomicBool::new(false), &mut |_| {})
            .unwrap()
            .unwrap()
    }

    #[test]
    fn the_parallel_survey_gives_the_sequential_walks_index() {
        let dir = TempDir::new("survey");
        tree(&dir.0);
        // More folders in one level than a worker claims at once, so threads really share it.
        for n in 0..150 {
            fs::create_dir_all(dir.0.join(format!("wide/w{n:03}"))).unwrap();
            fs::write(dir.0.join(format!("wide/w{n:03}/f.txt")), b"x").unwrap();
        }
        let old = full(&dir.0);
        let never = AtomicBool::new(false);
        let checked = |old: &Index| {
            refresh_checked(&dir.0, "root", old, &never, &mut |_| {})
                .unwrap()
                .unwrap()
        };
        // Nothing changed. NTFS may report a folder's time in its parent's listing later than
        // from the folder itself, so a folder or two can be listed again: either way the
        // result is the tree as it is.
        match checked(&old) {
            Refreshed::Unchanged => {}
            Refreshed::Changed(index, _) => assert_eq!(paths(&index), paths(&old)),
        }
        let (same, _) = rebuild_from(&dir.0, "root", &old, &Reuse::ByTime, &never, &mut |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(paths(&same), paths(&old));

        tick();
        fs::write(dir.0.join("wide/w077/new.txt"), b"n").unwrap();
        fs::create_dir_all(dir.0.join("wide/w140/sub")).unwrap();
        fs::remove_file(dir.0.join("c/three.txt")).unwrap();
        let Refreshed::Changed(fast, listed) = checked(&old) else {
            panic!("changes were missed");
        };
        let (slow, _) = rebuild_from(&dir.0, "root", &old, &Reuse::ByTime, &never, &mut |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(paths(&fast), paths(&slow));
        assert_eq!(paths(&fast), paths(&full(&dir.0)));
        assert!(listed >= 3, "w077, w140 and c were listed again: {listed}");

        // A change to the root alone is seen by its own listing.
        let old = full(&dir.0);
        tick();
        fs::write(dir.0.join("top2.txt"), b"t").unwrap();
        let Refreshed::Changed(root_only, _) = checked(&old) else {
            panic!("a new file in the root was missed");
        };
        assert_eq!(paths(&root_only), paths(&full(&dir.0)));
    }

    #[cfg(windows)]
    #[test]
    fn the_one_call_folder_time_equals_the_std_one() {
        let dir = TempDir::new("nanos");
        tree(&dir.0);
        for folder in [dir.0.clone(), dir.0.join("a"), dir.0.join("a/b")] {
            let std_time =
                timestamp(fs::metadata(&folder).and_then(|m| m.modified())).map(|t| t.unix_nanos());
            assert!(std_time.is_some());
            assert_eq!(windows_modified(&folder), Some(std_time));
        }
        assert_eq!(windows_modified(&dir.0.join("missing")), Some(None));
    }

    #[test]
    fn a_cancelled_survey_gives_nothing() {
        let dir = TempDir::new("survey-cancel");
        tree(&dir.0);
        let old = full(&dir.0);
        let out =
            refresh_checked(&dir.0, "root", &old, &AtomicBool::new(true), &mut |_| {}).unwrap();
        assert!(out.is_none());
    }

    #[test]
    fn an_untouched_tree_refreshes_to_the_same_names() {
        let dir = TempDir::new("same");
        tree(&dir.0);
        let old = full(&dir.0);
        let (new, listed) = run(&dir.0, &old);
        assert_eq!(paths(&new), paths(&old));
        // NTFS reports the root's time differently in a listing, so the root is listed; where
        // the times agree (Linux) nothing is listed again.
        #[cfg(windows)]
        assert!(listed >= 1);
        #[cfg(not(windows))]
        let _ = listed;
    }

    #[test]
    fn changed_folders_are_listed_again_and_untouched_ones_keep_their_saved_entries() {
        let dir = TempDir::new("changed");
        tree(&dir.0);
        let old = full(&dir.0);
        tick();
        fs::write(dir.0.join("c/four.txt"), b"5").unwrap();
        fs::remove_file(dir.0.join("top.txt")).unwrap();
        fs::create_dir(dir.0.join("d")).unwrap();

        let (new, _) = run(&dir.0, &old);
        let names = paths(&new);
        assert!(names.iter().any(|p| p == "c/four.txt"), "{names:?}");
        assert!(names.iter().any(|p| p == "d"), "{names:?}");
        assert!(!names.iter().any(|p| p == "top.txt"), "{names:?}");
        assert!(names.iter().any(|p| p == "a/b/two.txt"), "{names:?}");
        assert_eq!(names, paths(&full(&dir.0)));
    }

    #[test]
    fn a_new_folder_with_a_saved_namesake_is_compared_not_trusted() {
        let dir = TempDir::new("namesake");
        tree(&dir.0);
        let old = full(&dir.0);
        tick();
        fs::write(dir.0.join("a/b/extra.txt"), b"x").unwrap();
        let (new, _) = run(&dir.0, &old);
        assert_eq!(paths(&new), paths(&full(&dir.0)));
    }

    #[test]
    fn refresh_dirty_lists_only_the_named_folders() {
        let dir = TempDir::new("dirty");
        tree(&dir.0);
        let old = full(&dir.0);
        tick();
        fs::write(dir.0.join("c/four.txt"), b"5").unwrap();
        fs::write(dir.0.join("a/five.txt"), b"5").unwrap();
        fs::create_dir(dir.0.join("d")).unwrap();
        // `a` changed too, but nobody said so: with no stat it keeps its saved children.
        let dirty: HashSet<PathBuf> = [dir.0.clone(), dir.0.join("c")].into();
        let cancel = AtomicBool::new(false);
        let (new, listed) = refresh_dirty(&dir.0, "root", &old, &dirty, &cancel, &mut |_| {})
            .unwrap()
            .unwrap();
        let names = paths(&new);
        assert!(names.iter().any(|p| p == "c/four.txt"), "{names:?}");
        assert!(names.iter().any(|p| p == "d"), "{names:?}");
        assert!(!names.iter().any(|p| p == "a/five.txt"), "{names:?}");
        assert!(names.iter().any(|p| p == "a/b/two.txt"), "{names:?}");
        assert_eq!(listed, 3, "the root, c and the new d");
        // An unknown dirty path is ignored.
        let stray: HashSet<PathBuf> = [dir.0.join("nowhere")].into();
        let (same, listed) = refresh_dirty(&dir.0, "root", &old, &stray, &cancel, &mut |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(paths(&same), paths(&old));
        assert_eq!(listed, 0);
    }

    #[test]
    fn a_cancelled_refresh_gives_nothing() {
        let dir = TempDir::new("cancel");
        tree(&dir.0);
        let old = full(&dir.0);
        let out = refresh(&dir.0, "root", &old, &AtomicBool::new(true), &mut |_| {}).unwrap();
        assert!(out.is_none());
    }

    #[test]
    fn a_folder_that_is_gone_refreshes_to_the_root_alone() {
        let dir = TempDir::new("gone");
        tree(&dir.0);
        let old = full(&dir.0);
        let (new, _) = run(&dir.0.join("nothing-here"), &old);
        assert_eq!(new.len(), 1);
        assert_eq!(new.summary().skipped, 1);
    }

    /// A measurement, not a check: `DISK_ATLAS_REFRESH_ROOT=<folder> cargo test -p
    /// disk-atlas-lib --lib --release refresh_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement over a real folder"]
    #[allow(clippy::print_stdout)]
    fn refresh_timing() {
        let Some(root) = std::env::var_os("DISK_ATLAS_REFRESH_ROOT") else {
            return;
        };
        let root = PathBuf::from(root);
        let t = std::time::Instant::now();
        let old = full(&root);
        println!("full build: {} entries in {:?}", old.len(), t.elapsed());
        let t = std::time::Instant::now();
        let (new, listed) = run(&root, &old);
        println!(
            "refresh: {} entries in {:?}, {listed} folders listed again",
            new.len(),
            t.elapsed()
        );
        let t = std::time::Instant::now();
        let mut bytes = Vec::new();
        crate::search::persist::save(
            &new.with_identity(crate::fs::VolumeIdentity {
                id: [1; 16],
                change: [0; 16],
            }),
            &mut bytes,
        )
        .unwrap();
        let saved = t.elapsed();
        let t = std::time::Instant::now();
        let len = bytes.len() as u64;
        let loaded = crate::search::persist::load_by_id(&mut bytes.as_slice(), len, [1; 16])
            .unwrap()
            .unwrap();
        println!(
            "save {saved:?} ({len} bytes), load {:?} ({} entries)",
            t.elapsed(),
            loaded.len()
        );
        let t = std::time::Instant::now();
        let dicts = crate::search::Dictionaries::of(&loaded);
        println!(
            "dictionaries: {:?}, {} bytes",
            t.elapsed(),
            dicts.heap_bytes()
        );
    }
}
