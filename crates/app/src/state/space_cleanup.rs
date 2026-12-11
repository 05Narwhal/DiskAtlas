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

//! What Settings, Storage can free (Y4 U6, design `y4-app.md` §12.4 item 2): the plain, blocking
//! parts of the four clean-up cards. Everything here runs on the background executor; the view
//! asks the user once before it deletes anything and goes through [`crate::ops`] for it.
//!
//! - **Temp files**: the children of the temp folders that are older than a day and not Disk
//!   Atlas's own ([`plan_temp`]), deleted for good.
//! - **Disk Atlas data**: what the app keeps and can make again ([`plan_own`]): thumbnails,
//!   saved indexes not touched for 30 days, logs older than 14 days.
//! - **Large and old files**: a list to pick from, never preselected ([`find_large_and_old`]): files over
//!   1 GB, Downloads older than 90 days, and files with the same size and the same bytes.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use disk_atlas_lib::fs::NodeKind;
use disk_atlas_lib::search::Index;
use sha2::{Digest, Sha256};

use super::cleanup::{self, Dirs, Outcome};
use super::storage::{self, Kind};
use crate::ops::{self, HostPath};

/// Files this big are "large" (design: 1 GB).
pub const LARGE: u64 = 1_000_000_000;
/// Downloads older than this are "old" (90 days).
pub const OLD_DOWNLOAD: Duration = Duration::from_secs(90 * 24 * 60 * 60);
/// A saved index not touched for this long goes (30 days), and a log older than [`LOG_AGE`].
pub const INDEX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
pub const LOG_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Duplicates are looked for among files at least this big, so a drive of small files costs nothing.
const DUPLICATE_FLOOR: u64 = 1 << 20;
/// The most bytes read to tell duplicates apart, and the most entries of each list shown.
const HASH_BUDGET: u64 = 24 << 30;
pub const LIST_LIMIT: usize = 200;
/// Entries of Downloads looked at before the walk stops.
const WALK_LIMIT: usize = 200_000;

// ---- temp files ----------------------------------------------------------------------------

/// What a temp clean-up would take.
#[derive(Debug, Clone, Default)]
pub struct TempPlan {
    /// The entries that go: direct children of the temp folders, old enough, not Disk Atlas's.
    pub items: Vec<PathBuf>,
    /// Each temp folder and the bytes of what would go from it.
    pub folders: Vec<(PathBuf, u64)>,
    pub bytes: u64,
    /// Measuring stopped early: the bytes are "at least".
    pub cut: bool,
}

/// The temp folders: the user's and the system's, and on Unix `/tmp` and the cache folder.
pub fn temp_folders(dirs: &Dirs) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = [&dirs.temp, &dirs.windows_temp]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    if cfg!(unix) {
        all.push(PathBuf::from("/tmp"));
        all.extend(dirs.cache_home.iter().cloned());
    }
    // A drive root is never a temp folder, whatever the environment says.
    all.retain(|folder| folder.parent().is_some() && cleanup::safe_folder(folder, dirs));
    all.sort();
    all.dedup();
    all
}

/// Works out what a temp clean-up takes at `now`. Blocking.
pub fn plan_temp(dirs: &Dirs, own: &[PathBuf], now: SystemTime, budget: Duration) -> TempPlan {
    let mut plan = TempPlan::default();
    for folder in temp_folders(dirs) {
        let (bytes, cut) = cleanup::measure_takeable_within(&folder, own, now, Some(budget));
        plan.items
            .extend(cleanup::children(std::slice::from_ref(&folder), own, now));
        plan.bytes = plan.bytes.saturating_add(bytes);
        plan.cut |= cut;
        plan.folders.push((folder, bytes));
    }
    plan
}

/// Deletes `items` for good, one by one, so an item in use does not stop the rest. The outcome
/// counts what went and says what stayed.
pub fn delete_items(items: &[PathBuf], open: &[PathBuf]) -> Outcome {
    let mut done = 0usize;
    let mut stayed = 0usize;
    for item in items {
        if touches_open(item, open) {
            stayed += 1;
            continue;
        }
        match ops::delete_permanently(&[HostPath::external(item.clone())]) {
            Ok(()) => done += 1,
            Err(_) => stayed += 1,
        }
    }
    Outcome {
        done,
        problem: if stayed == 0 {
            String::new()
        } else {
            format!(
                "{stayed} items stayed: they are in use, open in Disk Atlas, or this account may not remove them."
            )
        },
    }
}

// ---- Disk Atlas's own data ---------------------------------------------------------------

/// What Disk Atlas's own clean-up takes.
#[derive(Debug, Clone, Default)]
pub struct OwnPlan {
    /// Thumbnails: all of them (they are made again).
    pub thumbnails: u64,
    /// Saved indexes and folder sizes not touched for [`INDEX_AGE`], and their bytes.
    pub indexes: (Vec<PathBuf>, u64),
    /// Logs older than [`LOG_AGE`], the current one spared.
    pub logs: (Vec<PathBuf>, u64),
}

impl OwnPlan {
    pub fn bytes(&self) -> u64 {
        self.thumbnails
            .saturating_add(self.indexes.1)
            .saturating_add(self.logs.1)
    }
}

/// The top-level files of `kind`'s folders that were last written before `now - age`.
fn older_files(kind: Kind, age: Duration, now: SystemTime) -> (Vec<PathBuf>, u64) {
    let mut items = Vec::new();
    let mut bytes = 0u64;
    for folder in kind.folders() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if kind == Kind::Logs && entry.file_name() == "disk-atlas.log" {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let old = meta
                .modified()
                .is_ok_and(|at| now.duration_since(at).is_ok_and(|since| since >= age));
            if meta.is_file() && old {
                bytes = bytes.saturating_add(meta.len());
                items.push(entry.path());
            }
        }
    }
    (items, bytes)
}

/// Works out what clearing Disk Atlas's data takes at `now`. Blocking.
pub fn plan_own(now: SystemTime) -> OwnPlan {
    OwnPlan {
        thumbnails: storage::measure(Kind::Thumbnails),
        indexes: older_files(Kind::Indexes, INDEX_AGE, now),
        logs: older_files(Kind::Logs, LOG_AGE, now),
    }
}

/// Everything Disk Atlas keeps, for the threshold: the four kinds of Settings, Storage.
pub fn own_total() -> u64 {
    Kind::ALL
        .into_iter()
        .map(storage::measure)
        .fold(0u64, u64::saturating_add)
}

/// Clears what `plan` lists.
pub fn clear_own(plan: &OwnPlan) -> Outcome {
    let thumbnails = storage::clear(Kind::Thumbnails);
    let mut done = usize::from(thumbnails > 0);
    let mut stayed = 0usize;
    for file in plan.indexes.0.iter().chain(&plan.logs.0) {
        match fs::remove_file(file) {
            Ok(()) => done += 1,
            Err(_) => stayed += 1,
        }
    }
    Outcome {
        done,
        problem: if stayed == 0 {
            String::new()
        } else {
            format!("{stayed} files stayed: they are in use.")
        },
    }
}

// ---- large and old files -------------------------------------------------------------------

/// Why a file is in the review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Large,
    OldDownload,
    /// One of a group with the same bytes; the number tells the group.
    Duplicate(usize),
}

/// One file the user may pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub bytes: u64,
    pub why: Why,
}

/// The review's three lists, each largest first and at most [`LIST_LIMIT`] long.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    pub large: Vec<Item>,
    pub old: Vec<Item>,
    /// Files with the same bytes, grouped (a group is at least two items).
    pub duplicates: Vec<Vec<Item>>,
}

/// True when `path` is one of `open` (the disks and images this app has open) or inside one: a
/// host operation never targets what the app has open.
pub fn is_open(path: &Path, open: &[PathBuf]) -> bool {
    let path = ops::normal(path);
    open.iter().any(|o| path.starts_with(ops::normal(o)))
}

/// True when `path` is, is inside, or holds one of `open`: a folder of temp files may hold an
/// image the app has open. Checked again when a delete runs, because the user can open an image
/// between the list and the confirmation.
pub fn touches_open(path: &Path, open: &[PathBuf]) -> bool {
    let path = ops::normal(path);
    open.iter().any(|o| {
        let o = ops::normal(o);
        path.starts_with(&o) || o.starts_with(&path)
    })
}

/// Windows' paging, hibernation and swap files at a drive's root: the system holds them, so a
/// review never offers them.
fn is_system_file(path: &Path, root: &Path) -> bool {
    path.parent() == Some(root)
        && path.file_name().is_some_and(|name| {
            let name = name.to_string_lossy().to_ascii_lowercase();
            matches!(
                name.as_str(),
                "pagefile.sys" | "hiberfil.sys" | "swapfile.sys"
            )
        })
}

/// Files as `(path, bytes)`.
type Sized = Vec<(PathBuf, u64)>;

/// Files of the host drive at `root` from its finished `index`: the big ones over `large`, and
/// those at least [`DUPLICATE_FLOOR`] long, as `(path, bytes)`.
fn index_candidates(
    index: &Index,
    root: &Path,
    large: u64,
    open: &[PathBuf],
    cancel: &AtomicBool,
) -> (Sized, Sized) {
    let (mut big, mut sized) = (Vec::new(), Vec::new());
    let range = index.subtree(index.view_root());
    for i in range {
        if i % 65_536 == 0 && cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(entry) = index.entry(i) else {
            continue;
        };
        let Some(bytes) = entry.size.filter(|_| entry.kind == NodeKind::File) else {
            continue;
        };
        if bytes < DUPLICATE_FLOOR {
            continue;
        }
        let mut path = root.to_path_buf();
        let crumbs = index.crumbs(i);
        for (_, name) in crumbs.into_iter().skip(1) {
            path.push(name);
        }
        if is_open(&path, open) || is_system_file(&path, root) {
            continue;
        }
        if bytes >= large {
            big.push((path.clone(), bytes));
        }
        sized.push((path, bytes));
    }
    (big, sized)
}

/// Files of `folder` last written before `now - age`, as `(path, bytes)`; the walk stops after
/// [`WALK_LIMIT`] entries and never follows links.
fn old_files(
    folder: &Path,
    age: Duration,
    now: SystemTime,
    open: &[PathBuf],
) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > WALK_LIMIT {
                return out;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file()
                && !is_open(&path, open)
                && meta
                    .modified()
                    .is_ok_and(|at| now.duration_since(at).is_ok_and(|since| since >= age))
            {
                out.push((path, meta.len()));
            }
        }
    }
    out
}

/// The SHA-256 of the first `limit` bytes of `path` (the whole file when `limit` is `u64::MAX`),
/// counting what it reads in `read`. `None` when it cannot be read or `cancel` was set.
fn hash_prefix(path: &Path, limit: u64, read: &mut u64, cancel: &AtomicBool) -> Option<[u8; 32]> {
    let mut file = fs::File::open(path).ok()?.take(limit);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let n = file.read(&mut buffer).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(buffer.get(..n)?);
        *read = read.saturating_add(n as u64);
    }
    Some(hasher.finalize().into())
}

/// Groups `files` that have the same size and the same bytes: by size first, then the first 64 KiB,
/// then the whole file. Stops reading after [`HASH_BUDGET`] bytes. Groups largest first.
pub fn find_duplicates(files: &[(PathBuf, u64)], cancel: &AtomicBool) -> Vec<Vec<Item>> {
    let mut by_size: HashMap<u64, Vec<&PathBuf>> = HashMap::new();
    for (path, bytes) in files {
        by_size.entry(*bytes).or_default().push(path);
    }
    let mut sizes: Vec<u64> = by_size
        .iter()
        .filter(|(_, paths)| paths.len() > 1)
        .map(|(&bytes, _)| bytes)
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let mut read = 0u64;
    let mut groups: Vec<Vec<Item>> = Vec::new();
    for bytes in sizes {
        if read > HASH_BUDGET || cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(paths) = by_size.get(&bytes) else {
            continue;
        };
        let mut heads: HashMap<[u8; 32], Vec<&PathBuf>> = HashMap::new();
        for path in paths {
            if let Some(digest) = hash_prefix(path, 64 << 10, &mut read, cancel) {
                heads.entry(digest).or_default().push(path);
            }
        }
        for same_head in heads.into_values().filter(|paths| paths.len() > 1) {
            let mut wholes: HashMap<[u8; 32], Vec<&PathBuf>> = HashMap::new();
            for path in same_head {
                if let Some(digest) = hash_prefix(path, u64::MAX, &mut read, cancel) {
                    wholes.entry(digest).or_default().push(path);
                }
            }
            for same in wholes.into_values().filter(|paths| paths.len() > 1) {
                let n = groups.len();
                let mut group: Vec<Item> = same
                    .into_iter()
                    .map(|path| Item {
                        path: path.clone(),
                        bytes,
                        why: Why::Duplicate(n),
                    })
                    .collect();
                group.sort_by(|a, b| a.path.cmp(&b.path));
                groups.push(group);
            }
        }
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.first().map_or(0, |item| item.bytes)));
    // Numbered again in the order shown.
    for (n, group) in groups.iter_mut().enumerate() {
        for item in group {
            item.why = Why::Duplicate(n);
        }
    }
    groups.truncate(LIST_LIMIT);
    groups
}

fn items(mut files: Vec<(PathBuf, u64)>, why: Why) -> Vec<Item> {
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    files.truncate(LIST_LIMIT);
    files
        .into_iter()
        .map(|(path, bytes)| Item { path, bytes, why })
        .collect()
}

/// The review's first half: `drives` are the local drives' roots with their finished indexes,
/// `downloads` the user's Downloads folder, `open` the disks and images the app has open (never
/// listed). Gives the large and old lists and the files [`find_duplicates`] should look through, so
/// the page can show the lists while the hashing runs. Blocking; `cancel` stops it.
pub fn find_large_and_old(
    drives: &[(PathBuf, std::sync::Arc<Index>)],
    downloads: Option<&Path>,
    open: &[PathBuf],
    now: SystemTime,
    cancel: &AtomicBool,
) -> (Review, Sized) {
    let (mut large, mut sized) = (Vec::new(), Vec::new());
    for (root, index) in drives {
        let (big, all) = index_candidates(index, root, LARGE, open, cancel);
        large.extend(big);
        sized.extend(all);
    }
    let old = downloads
        .map(|folder| old_files(folder, OLD_DOWNLOAD, now, open))
        .unwrap_or_default();
    let review = Review {
        large: items(large, Why::Large),
        old: items(old, Why::OldDownload),
        duplicates: Vec::new(),
    };
    (review, sized)
}

/// Sends `paths` to the Recycle Bin through the app's own host operation.
pub fn trash_paths(paths: &[PathBuf], open: &[PathBuf]) -> Result<(), String> {
    // Rule 1: a host operation never targets a disk or image the app has open.
    if let Some(path) = paths.iter().find(|path| touches_open(path, open)) {
        return Err(format!(
            "\u{201c}{}\u{201d} is open in Disk Atlas, so nothing was moved. Close it first.",
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned()
            )
        ));
    }
    let host: Vec<HostPath> = paths.iter().cloned().map(HostPath::external).collect();
    ops::trash(&host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atlas-u6-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_systems_own_files_are_never_offered() {
        let root = Path::new("C:\\");
        assert!(is_system_file(&root.join("pagefile.sys"), root));
        assert!(is_system_file(&root.join("HIBERFIL.SYS"), root));
        assert!(!is_system_file(
            &root.join("data").join("pagefile.sys"),
            root
        ));
        assert!(!is_system_file(&root.join("movie.mkv"), root));
    }

    #[test]
    fn duplicates_need_the_same_size_and_the_same_bytes() {
        let dir = scratch("dups");
        let big = |fill: u8| vec![fill; (1 << 20) + 3];
        write(&dir.join("a.bin"), &big(1));
        write(&dir.join("b.bin"), &big(1));
        // Same size, different bytes at the end: not a duplicate.
        let mut other = big(1);
        let last = other.len() - 1;
        other[last] = 9;
        write(&dir.join("c.bin"), &other);
        write(&dir.join("d.bin"), &[1u8; 10]);
        let files: Vec<(PathBuf, u64)> = ["a.bin", "b.bin", "c.bin", "d.bin"]
            .iter()
            .map(|n| (dir.join(n), fs::metadata(dir.join(n)).unwrap().len()))
            .collect();
        let groups = find_duplicates(&files, &AtomicBool::new(false));
        assert_eq!(groups.len(), 1);
        let names: Vec<_> = groups[0]
            .iter()
            .map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.bin", "b.bin"]);
        assert!(find_duplicates(&files, &AtomicBool::new(true)).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_files_are_found_below_a_folder_and_open_images_are_left_out() {
        let dir = scratch("old");
        fs::create_dir_all(dir.join("sub")).unwrap();
        write(&dir.join("sub").join("x.iso"), b"1234");
        write(&dir.join("y.txt"), b"12");
        // Everything is "new" by the clock, so nothing is old at the real time ...
        let now = SystemTime::now();
        assert!(old_files(&dir, OLD_DOWNLOAD, now, &[]).is_empty());
        // ... and everything is old a year on, but the open image is never listed.
        let later = now + Duration::from_secs(400 * 24 * 60 * 60);
        let mut found = old_files(&dir, OLD_DOWNLOAD, later, &[]);
        found.sort();
        assert_eq!(found.len(), 2);
        let open = [dir.join("sub").join("x.iso")];
        assert_eq!(old_files(&dir, OLD_DOWNLOAD, later, &open).len(), 1);
        assert!(is_open(&open[0], &open));
        assert!(!is_open(&dir.join("y.txt"), &open));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_temp_clean_up_takes_old_children_only_and_never_a_root() {
        let dir = scratch("temp");
        let tmp = dir.join("deep").join("Temp");
        fs::create_dir_all(tmp.join("folder")).unwrap();
        write(&tmp.join("a.tmp"), &[0u8; 100]);
        write(&tmp.join("folder").join("b.tmp"), &[0u8; 50]);
        let dirs = Dirs {
            temp: Some(tmp.clone()),
            ..Dirs::default()
        };
        // Fresh files are left alone.
        let now = SystemTime::now();
        assert!(
            plan_temp(&dirs, &[], now, Duration::from_secs(5))
                .items
                .is_empty()
        );
        // Two days on they are old; Disk Atlas's own folder inside is spared.
        let later = now + Duration::from_secs(2 * 24 * 60 * 60);
        let own = [tmp.join("folder")];
        let plan = plan_temp(&dirs, &own, later, Duration::from_secs(5));
        assert_eq!(plan.items, vec![tmp.join("a.tmp")]);
        assert_eq!(plan.bytes, 100);
        // A drive root as the temp folder is refused.
        let root = Dirs {
            temp: Some(PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" })),
            ..Dirs::default()
        };
        assert!(temp_folders(&root).is_empty());
        // Deleting goes item by item and reports what stayed.
        let outcome = delete_items(&[tmp.join("a.tmp"), tmp.join("missing.tmp")], &[]);
        assert_eq!(outcome.done, 1);
        assert!(outcome.problem.starts_with("1 items stayed"));
        assert!(!tmp.join("a.tmp").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_delete_refuses_what_the_app_has_open_even_if_it_was_opened_after_the_list() {
        let dir = scratch("open-guard");
        let image = dir.join("big.img");
        let other = dir.join("other.img");
        let folder = dir.join("held");
        fs::create_dir_all(&folder).unwrap();
        let inner = folder.join("inside.img");
        for file in [&image, &other, &inner] {
            write(file, b"x");
        }
        let open = [image.clone(), inner.clone()];
        // Trash: the whole batch is refused, nothing moves.
        let error = trash_paths(&[other.clone(), image.clone()], &open).unwrap_err();
        assert!(error.contains("big.img"), "{error}");
        assert!(other.exists() && image.exists());
        // Temp: the open image stays, a folder holding one stays, the rest goes.
        let loose = dir.join("loose.tmp");
        write(&loose, b"x");
        let outcome = delete_items(&[image.clone(), folder.clone(), loose.clone()], &open);
        assert_eq!(outcome.done, 1);
        assert!(outcome.problem.starts_with("2 items stayed"));
        assert!(image.exists() && inner.exists() && !loose.exists());
        // The match is not case sensitive on Windows and ignores the verbatim prefix.
        if cfg!(windows) {
            let shouted = PathBuf::from(image.to_string_lossy().to_uppercase());
            assert!(touches_open(&shouted, &open));
            let verbatim = PathBuf::from(format!(r"\\?\{}", image.display()).to_uppercase());
            assert!(touches_open(&verbatim, &open));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_review_lists_nothing_for_nothing_and_the_lists_are_bounded() {
        let (none, sized) =
            find_large_and_old(&[], None, &[], SystemTime::now(), &AtomicBool::new(false));
        assert_eq!(none, Review::default());
        assert!(sized.is_empty());
        let many: Vec<(PathBuf, u64)> = (0..500)
            .map(|n| (PathBuf::from(format!("/f{n}")), n as u64))
            .collect();
        let listed = items(many, Why::Large);
        assert_eq!(listed.len(), LIST_LIMIT);
        assert_eq!(listed[0].bytes, 499);
    }
}
