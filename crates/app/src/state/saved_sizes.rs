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

//! Saved folder sizes (x1 §3.11, decision X8): where the host sizes tree of a drive is kept in the
//! app's cache folder, what a drive's saved file is called, and when to write it. The file format
//! and its validation live in the engine (`disk_atlas_lib::sizes::SavedTree`); this module only
//! finds, reads, writes and prunes files, all blocking and meant for the background executor.
//! Like the saved search indexes, the files stay inside the cache folder.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use disk_atlas_lib::sizes::SavedTree;

use super::temp_file;

/// Saved files kept; the oldest go first.
const MAX_FILES: usize = 16;
/// A saved file older than this is never loaded, so it is not kept either.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// A drive whose numbers keep changing is still saved this long after its first unsaved change.
pub const SAVE_EVERY: Duration = Duration::from_secs(5 * 60);
/// Numbers still for this long have settled, and are saved.
pub const QUIET: Duration = Duration::from_secs(5);
/// Saves are at least this far apart, so a trickle of changes does not rewrite a big file.
pub const MIN_GAP: Duration = Duration::from_secs(60);
/// What one drive's saved sizes may write in an hour (Y6 IX4). The table is rewritten whole, so a
/// large one is saved that much less often (33 MB: every two hours). The saved numbers only fill
/// the columns until the walk after the start has corrected them, so an older file costs little.
pub const BYTES_PER_HOUR: u64 = 16 * 1024 * 1024;

/// The folder the saved sizes live in, a sibling of the saved search indexes.
pub fn dir() -> Option<PathBuf> {
    super::search::cache_sibling("sizes")
}

/// Seconds since the Unix epoch, the clock the file format uses.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// FNV-1a 64 over the drive root's path, lower-cased where the system ignores case.
pub(super) fn root_hash(root: &Path) -> u64 {
    let text = root.to_string_lossy();
    let text = if cfg!(any(windows, target_os = "macos")) {
        text.to_lowercase()
    } else {
        text.into_owned()
    };
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Who a saved file belongs to: the drive root and its volume serial. A file made for another
/// serial (the drive was formatted or replaced) reads as not current.
pub fn identity(root: &Path, serial: u64) -> [u8; 16] {
    let mut id = [0u8; 16];
    id[..8].copy_from_slice(&root_hash(root).to_le_bytes());
    id[8..].copy_from_slice(&serial.to_le_bytes());
    id
}

/// The saved file of the drive at `root`: sixteen lowercase hex digits, then `.dsz`. The serial is
/// not in the name, so a drive that changed serial overwrites its stale file.
pub fn file_name(root: &Path) -> String {
    format!("{:016x}.dsz", root_hash(root))
}

/// True for a name [`file_name`] could have made.
fn is_saved_name(name: &str) -> bool {
    name.strip_suffix(".dsz").is_some_and(|stem| {
        stem.len() == 16 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The saved tree of the drive at `root` with volume serial `serial`, when there is a current
/// one. Anything else gives `None`: a missing file silently, an unusable one with a debug line.
pub fn load(root: &Path, serial: u64) -> Option<SavedTree> {
    let path = dir()?.join(file_name(root));
    load_from(&path, identity(root, serial), now_secs())
}

/// [`load`] with the file, identity and clock given.
fn load_from(path: &Path, identity: [u8; 16], now: u64) -> Option<SavedTree> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::debug!(%error, path = %path.display(), "saved sizes could not be opened");
            }
            return None;
        }
    };
    let len = match file.metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "saved sizes could not be measured");
            return None;
        }
    };
    match SavedTree::read(&mut BufReader::new(file), len, identity, now) {
        Ok(tree) => tree,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "saved sizes were not usable");
            None
        }
    }
}

/// The shortest time between two writes of a saved file of `len` bytes: [`MIN_GAP`], and longer
/// for a table so large that this would pass [`BYTES_PER_HOUR`].
pub fn gap(len: u64) -> Duration {
    Duration::from_secs(len.saturating_mul(3600) / BYTES_PER_HOUR).max(MIN_GAP)
}

/// How long from `now` until the saved file at `path` may be written again, by its age. Zero for
/// a file that is not there, and for one dated in the future (the clock was set back).
fn wait_for(path: &Path, now: SystemTime) -> Duration {
    let Ok(metadata) = fs::metadata(path) else {
        return Duration::ZERO;
    };
    metadata
        .modified()
        .ok()
        .and_then(|at| now.duration_since(at).ok())
        .map_or(Duration::ZERO, |age| {
            gap(metadata.len()).saturating_sub(age)
        })
}

/// Writes `tree()` as the saved file of the drive at `root`, then prunes old files. Failures are
/// logged, never shown: saving is a convenience. When the file is too young to be written again
/// (Y6 IX4, [`gap`]) nothing is done, `tree` is not asked, and the time still to wait is
/// returned.
pub fn save(root: &Path, serial: u64, tree: impl FnOnce() -> SavedTree) -> Option<Duration> {
    let dir = dir()?;
    let name = file_name(root);
    let wait = wait_for(&dir.join(&name), SystemTime::now());
    if !wait.is_zero() {
        return Some(wait);
    }
    let _job = disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::SizeSave);
    match save_to(&dir, &name, identity(root, serial), &tree(), now_secs()) {
        Ok(path) => prune(&dir, &path, SystemTime::now()),
        Err(error) => {
            tracing::warn!(%error, root = %root.display(), "folder sizes could not be saved");
        }
    }
    None
}

/// Writes `tree` to `<dir>/<name>` through `<name>.tmp` and a rename, so a crash never leaves
/// half a file under the real name. Creates `dir`.
fn save_to(
    dir: &Path,
    name: &str,
    identity: [u8; 16],
    tree: &SavedTree,
    saved_at: u64,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let target = dir.join(name);
    let temp = temp_file::beside(&target);
    let written = (|| {
        let mut out = BufWriter::new(File::create(&temp)?);
        tree.write(&mut out, identity, saved_at)
            .map_err(|error| io::Error::other(error.to_string()))?;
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

/// Which saved files to delete: only names [`file_name`] makes; those not modified within
/// [`MAX_AGE`] of `now`; then all but the newest [`MAX_FILES`]. `keep`, the file just written,
/// is never deleted and counts towards the limit.
fn prune_plan(files: Vec<(PathBuf, SystemTime)>, keep: &Path, now: SystemTime) -> Vec<PathBuf> {
    let mut files: Vec<_> = files
        .into_iter()
        .filter(|(path, _)| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_saved_name)
        })
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut kept = usize::from(files.iter().any(|(path, _)| path == keep));
    let mut doomed = Vec::new();
    for (path, modified) in files {
        if path == keep {
            continue;
        }
        let old = now.duration_since(modified).is_ok_and(|age| age > MAX_AGE);
        if old || kept >= MAX_FILES {
            doomed.push(path);
        } else {
            kept += 1;
        }
    }
    doomed
}

/// Deletes the saved files in `dir` that [`prune_plan`] names. Failures are logged.
fn prune(dir: &Path, keep: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let files = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then_some(())?;
            Some((entry.path(), metadata.modified().ok()?))
        })
        .collect();
    for path in prune_plan(files, keep, now) {
        if let Err(error) = fs::remove_file(&path) {
            tracing::warn!(%error, path = %path.display(), "old saved sizes could not be deleted");
        }
    }
}

/// When changed numbers are saved (S1): once they have been still for [`QUIET`] (a walk
/// finished, a burst of changes ended), but never sooner than [`MIN_GAP`] after the last save
/// (or the app's start), and no later than [`SAVE_EVERY`] after the first unsaved change, for a
/// drive that never goes quiet. Quit does not save: GPUI gives every quit task together 100 ms,
/// too little to write a big drive, and the quiet walk corrects a file that is a little old.
pub fn save_at(last_save: Instant, first_change: Instant, last_change: Instant) -> Instant {
    let settled = (last_change + QUIET).min(first_change + SAVE_EVERY);
    settled.max(last_save + MIN_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "disk-atlas-saved-sizes-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn small_tree() -> SavedTree {
        let mut tree = SavedTree::new();
        let mut classes = [0u64; disk_atlas_lib::sizes::saved::CLASS_SLOTS];
        classes[0] = 10;
        assert!(tree.push(0, b"", 10, 1, 0, &classes));
        assert!(tree.push(0, b"docs", 10, 1, 0, &classes));
        tree
    }

    #[test]
    fn identity_differs_with_serial_and_root() {
        let a = identity(Path::new("C:\\"), 1);
        assert_ne!(a, identity(Path::new("C:\\"), 2));
        assert_ne!(a, identity(Path::new("D:\\"), 1));
        assert_eq!(a, identity(Path::new("C:\\"), 1));
    }

    #[test]
    fn file_name_is_stable_hex_without_the_serial() {
        let name = file_name(Path::new("/mnt/data"));
        assert_eq!(name, file_name(Path::new("/mnt/data")));
        assert!(is_saved_name(&name), "{name}");
        assert_ne!(name, file_name(Path::new("/mnt/other")));
        // No path piece can leak into the name.
        assert!(is_saved_name(&file_name(Path::new("../../evil"))));
    }

    #[test]
    fn prune_drops_old_and_excess_files_and_never_the_kept_one() {
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 60 * 60);
        let name = |n: u64| PathBuf::from(format!("/c/{n:016x}.dsz"));
        let mut files = vec![
            (name(1), now - day * 40),                        // too old
            (PathBuf::from("/c/readme.txt"), now - day * 90), // not ours
            (name(2), now - day),
        ];
        for n in 10..40u64 {
            files.push((name(n), now - Duration::from_secs(n)));
        }
        let keep = name(1);
        let doomed = prune_plan(files, &keep, now);
        assert!(!doomed.contains(&keep), "the kept file stays");
        assert!(!doomed.contains(&PathBuf::from("/c/readme.txt")));
        assert!(doomed.contains(&name(2)), "the oldest of the rest overflow");
        // The kept file plus fifteen: 30 + 1 candidates, 16 survive.
        assert_eq!(doomed.len(), 31 - (MAX_FILES - 1));
        let stale = prune_plan(vec![(name(5), now - day * 31)], &name(9), now);
        assert_eq!(stale, vec![name(5)]);
    }

    #[test]
    fn a_large_table_is_written_less_often() {
        assert_eq!(gap(0), MIN_GAP);
        assert_eq!(gap(BYTES_PER_HOUR), Duration::from_secs(3600));
        assert_eq!(gap(2 * BYTES_PER_HOUR), Duration::from_secs(7200));
        let dir = temp_dir("gap");
        let path = dir.join("a.dsz");
        let now = SystemTime::now();
        assert_eq!(wait_for(&path, now), Duration::ZERO, "no file yet");
        fs::write(&path, [0u8; 100]).expect("write");
        let written = fs::metadata(&path)
            .and_then(|m| m.modified())
            .expect("time");
        assert_eq!(wait_for(&path, written), MIN_GAP);
        assert_eq!(wait_for(&path, written + MIN_GAP), Duration::ZERO);
        // The clock set back: written, not waited for.
        assert_eq!(wait_for(&path, written - MIN_GAP), Duration::ZERO);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn saves_wait_for_quiet_within_the_gap_and_the_cap() {
        let start = Instant::now();
        let secs = |n| start + Duration::from_secs(n);
        // A walk that ends at 200 s is saved once it has been quiet.
        assert_eq!(save_at(start, secs(10), secs(200)), secs(200) + QUIET);
        // Settled right after the last save: waits out the gap.
        assert_eq!(
            save_at(secs(100), secs(101), secs(102)),
            secs(100) + MIN_GAP
        );
        // Never quiet: saved SAVE_EVERY after the first change.
        assert_eq!(
            save_at(start, secs(100), secs(10_000)),
            secs(100) + SAVE_EVERY
        );
    }

    #[test]
    fn round_trip_and_unusable_files_give_none() {
        let dir = temp_dir("load");
        let id = identity(Path::new("C:\\"), 7);
        let now = now_secs();
        let path = save_to(&dir, "a.dsz", id, &small_tree(), now).expect("saved");
        assert!(load_from(&path, id, now).is_some());
        // Another drive's serial, a missing file, a file from the far future of the clock.
        assert!(load_from(&path, identity(Path::new("C:\\"), 8), now).is_none());
        assert!(load_from(&dir.join("missing.dsz"), id, now).is_none());
        assert!(load_from(&path, id, now + 40 * 24 * 60 * 60).is_none());
        // Truncated at every length: never a panic, never a tree.
        let bytes = fs::read(&path).expect("read");
        for len in 0..bytes.len() {
            let cut = dir.join("cut.dsz");
            fs::write(&cut, &bytes[..len]).expect("write");
            assert!(load_from(&cut, id, now).is_none(), "length {len}");
        }
        // Garbage.
        fs::write(dir.join("junk.dsz"), vec![0xA5u8; 4096]).expect("write");
        assert!(load_from(&dir.join("junk.dsz"), id, now).is_none());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_saved_tree_reads_exact_in_a_fresh_tree_before_any_walk() {
        use crate::state::sizes::SizeState;
        use disk_atlas_lib::sizes::{HostSizes, Priority};

        let tree_dir = temp_dir("tree");
        fs::create_dir_all(tree_dir.join("inner")).expect("inner");
        fs::write(tree_dir.join("a.bin"), vec![1u8; 3000]).expect("a");
        fs::write(tree_dir.join("inner").join("b.bin"), vec![2u8; 500]).expect("b");

        let first = HostSizes::new(tree_dir.clone(), Box::new(|| {}));
        first.request(&tree_dir, Priority::Visible);
        let deadline = Instant::now() + Duration::from_secs(20);
        let measured = loop {
            let state = SizeState::from_host(first.state(&tree_dir));
            if matches!(state, SizeState::Exact(_)) || Instant::now() > deadline {
                break state;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let SizeState::Exact(bytes) = measured else {
            panic!("the first tree never finished: {measured:?}");
        };
        assert!(bytes >= 3500, "{bytes}");

        let cache = temp_dir("cache");
        let id = identity(&tree_dir, 42);
        let now = now_secs();
        let path = save_to(&cache, "t.dsz", id, &first.snapshot(), now).expect("saved");
        first.shutdown();

        let saved = load_from(&path, id, now).expect("loads");
        let second = HostSizes::new(tree_dir.clone(), Box::new(|| {}));
        assert!(second.seed(&saved));
        // No request has been made: the saved number is there at once, as a final number.
        assert_eq!(
            SizeState::from_host(second.state(&tree_dir)),
            SizeState::Exact(bytes)
        );
        second.shutdown();
        fs::remove_dir_all(&tree_dir).ok();
        fs::remove_dir_all(&cache).ok();
    }
}
