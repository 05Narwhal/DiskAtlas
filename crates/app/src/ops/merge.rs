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

//! Name clashes, the way Windows handles them (Y2 D3). A copy or move into a folder that has
//! some of the names already:
//!
//! - a folder meeting a folder **merges**: nothing is replaced as a whole, the files inside go
//!   through the same rules;
//! - a file meeting a file (or a file and a folder) is a **clash**, decided by [`Resolve`]: the
//!   answer for the whole job, or one answer per destination path ("Let me decide").
//!
//! [`scan`] finds the clashes before the job starts (for the dialog), [`Resolve`] carries the
//! answers into it, and [`merge_dir`] is the merge itself. Everything here runs on a background
//! thread.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use disk_atlas_lib::fs::native::exact_path;

use super::{
    Conflict, Copying, HostPath, Watch, ask, exists, name_of, normal, same_as, unique_name,
};

/// Most clashes the scan lists; a job with more is decided by the whole-job answer.
const MAX_CLASHES: usize = 20_000;

/// What the job does about each clash.
#[derive(Debug, Clone)]
pub struct Resolve {
    /// The answer for a clash that has no entry of its own.
    pub default: Conflict,
    /// A folder meeting a folder merges (the Windows way) instead of following `default`.
    pub merge: bool,
    /// One answer per destination path.
    pub per: Arc<HashMap<PathBuf, Conflict>>,
    /// Disks and images Disk Atlas has open: a clash is never replaced onto one (rule 1).
    pub open: Arc<Vec<PathBuf>>,
}

impl From<Conflict> for Resolve {
    fn from(default: Conflict) -> Self {
        Self {
            default,
            merge: false,
            per: Arc::default(),
            open: Arc::default(),
        }
    }
}

impl Resolve {
    /// The rule for the destination `dest`.
    pub fn rule_for(&self, dest: &Path) -> Conflict {
        self.per.get(dest).copied().unwrap_or(self.default)
    }

    /// True when the rule for `dest` is Skip, so nothing under it will be written.
    pub fn skips(&self, dest: &Path) -> bool {
        self.rule_for(dest) == Conflict::Skip && exists(dest)
    }

    /// Fails when replacing `dest` would bin a disk or image Disk Atlas has open.
    pub fn guard_replace(&self, dest: &Path) -> io::Result<()> {
        let namesake = normal(dest);
        if self
            .open
            .iter()
            .any(|path| normal(path).starts_with(&namesake))
        {
            return Err(io::Error::other(format!(
                "\u{201c}{}\u{201d} is open in Disk Atlas and would be replaced. Close it first.",
                name_of(dest)
            )));
        }
        Ok(())
    }
}

/// What one side of a clash is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub size: u64,
    /// Seconds since 1970, when the file system says.
    pub modified: Option<i64>,
    pub dir: bool,
}

impl Facts {
    fn of(path: &Path) -> Self {
        let meta = path.symlink_metadata().ok();
        Self {
            size: meta
                .as_ref()
                .filter(|meta| meta.is_file())
                .map_or(0, std::fs::Metadata::len),
            modified: meta
                .as_ref()
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|span| i64::try_from(span.as_secs()).ok()),
            dir: meta.as_ref().is_some_and(std::fs::Metadata::is_dir),
        }
    }

    /// True when `other` is the same size and was modified at the same time.
    pub fn same_as(&self, other: &Self) -> bool {
        !self.dir && !other.dir && self.size == other.size && self.modified == other.modified
    }
}

/// A name that is taken: the incoming item and what is in the way.
#[derive(Debug, Clone)]
pub struct Clash {
    /// The incoming file or folder.
    pub from: PathBuf,
    pub to: PathBuf,
    pub incoming: Facts,
    pub existing: Facts,
}

/// What [`scan`] found.
#[derive(Debug, Default)]
pub struct Scan {
    /// Folders that will merge: the existing folder of each, outermost only.
    pub merges: Vec<PathBuf>,
    /// File-level clashes, by destination path.
    pub clashes: Vec<Clash>,
    /// More clashes than [`MAX_CLASHES`] were found.
    pub truncated: bool,
}

/// The clashes of copying or moving `items` into `dir`. An item already in `dir` is not one: a
/// copy of it there is made beside it. Links are not followed.
pub fn scan(items: &[HostPath], dir: &HostPath) -> Scan {
    let mut found = Scan::default();
    // (incoming, destination, directly under `dir`)
    let mut here = same_as(dir.path());
    let mut open: Vec<(PathBuf, PathBuf, bool)> = items
        .iter()
        .filter(|item| !here(item.path().parent()))
        .filter_map(|item| {
            let name = item.path().file_name()?;
            let to = exact_path(dir.path().join(name));
            Some((item.path().to_path_buf(), to, true))
        })
        .collect();
    open.reverse();
    while let Some((from, to, top)) = open.pop() {
        let Ok(incoming) = from.symlink_metadata() else {
            continue;
        };
        if incoming.file_type().is_symlink() {
            continue;
        }
        let Ok(existing) = to.symlink_metadata() else {
            continue;
        };
        if incoming.is_dir() && existing.is_dir() {
            if top {
                found.merges.push(to.clone());
            }
            if let Ok(entries) = std::fs::read_dir(&from) {
                for entry in entries.flatten() {
                    let below = to.join(entry.file_name());
                    open.push((exact_path(entry.path()), exact_path(below), false));
                }
            }
        } else if found.clashes.len() >= MAX_CLASHES {
            found.truncated = true;
            break;
        } else {
            found.clashes.push(Clash {
                incoming: Facts::of(&from),
                existing: Facts::of(&to),
                from,
                to,
            });
        }
    }
    found.clashes.sort_by(|a, b| a.to.cmp(&b.to));
    found
}

/// Merges the contents of the folder `from` into the existing folder `to`, applying `resolve` to
/// each clash. With `moving` each piece is renamed (or, across volumes, copied and then
/// removed) and a folder left empty is removed; a piece that was skipped stays in `from`.
/// Every piece made or moved is told to `watch` (`Made`, `Relocated`) so the undo step names
/// those and never the folders that were there before.
pub fn merge_dir(
    from: &Path,
    to: &Path,
    moving: bool,
    resolve: &Resolve,
    watch: &mut Watch<'_>,
) -> io::Result<()> {
    ask(watch, Copying::Between)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = exact_path(entry.path());
        let name = entry.file_name();
        let meta = source.symlink_metadata()?;
        if meta.file_type().is_symlink() && !moving {
            ask(watch, Copying::LinkLeftOut)?;
            continue;
        }
        let dest = exact_path(to.join(&name));
        if !exists(&dest) {
            place(&source, &dest, moving, None, watch)?;
            continue;
        }
        let dest_is_dir = dest.symlink_metadata().is_ok_and(|meta| meta.is_dir());
        if meta.is_dir() && dest_is_dir {
            merge_dir(&source, &dest, moving, resolve, watch)?;
            if moving {
                // Only if nothing was left behind.
                let _ = std::fs::remove_dir(&source);
            }
            continue;
        }
        // A file meeting a folder (or the reverse) is never replaced: that would bin a whole
        // folder (or put a folder over a file). The incoming item arrives beside it instead.
        let mixed = meta.is_dir() != dest_is_dir;
        match resolve.rule_for(&dest) {
            Conflict::Skip => {}
            Conflict::KeepBoth => {
                let free = exact_path(to.join(unique_name(to, &name.to_string_lossy())));
                place(&source, &free, moving, None, watch)?;
            }
            Conflict::Replace if mixed => {
                let free = exact_path(to.join(unique_name(to, &name.to_string_lossy())));
                place(&source, &free, moving, None, watch)?;
            }
            Conflict::Replace => {
                resolve.guard_replace(&dest)?;
                place(&source, &dest, moving, Some(&dest), watch)?;
            }
        }
    }
    Ok(())
}

/// Puts `source` at the place `dest`: a rename, a copy, or across volumes a move. `bin` is an
/// existing file to send to the Recycle Bin first; it goes only after the last chance to cancel
/// before the copy, so a cancel never leaves the old file binned and nothing in its place.
fn place(
    source: &Path,
    dest: &Path,
    moving: bool,
    bin: Option<&Path>,
    watch: &mut Watch<'_>,
) -> io::Result<()> {
    ask(watch, Copying::Between)?;
    if let Some(old) = bin {
        super::trash_one(old)?;
        // The old file is in the bin now: undo must bring it back. A stop here is ignored; the
        // next step asks again.
        let _ = watch(Copying::Replaced(old));
    }
    let folder = source.symlink_metadata()?.is_dir();
    let placed = if moving {
        match std::fs::rename(source, dest) {
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                ask(watch, Copying::Across).and_then(|()| super::move_across(source, dest, watch))
            }
            other => other,
        }
    } else {
        if folder {
            // Before the copy: a copy that stops half way leaves a folder undo must find.
            ask(watch, Copying::Made(dest))?;
        }
        super::copy_tree_links(source, dest, watch, false)
    };
    super::or_put_back(placed, dest, bin.is_some())?;
    if moving {
        crate::state::labels::moved(source, dest);
        ask(watch, Copying::Relocated(source, dest))
    } else if folder {
        Ok(())
    } else {
        ask(watch, Copying::Made(dest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::Temp;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Source `src/{a.txt, sub/b.txt, new/c.txt}` and destination `dst/src/{a.txt, sub/b.txt, keep.txt}`.
    fn fixture(temp: &Temp) -> (PathBuf, PathBuf) {
        let (src, dst) = (temp.0.join("src"), temp.0.join("dst"));
        write(&src.join("a.txt"), b"new a");
        write(&src.join("sub").join("b.txt"), b"new b");
        write(&src.join("new").join("c.txt"), b"new c");
        write(&dst.join("src").join("a.txt"), b"old a");
        write(&dst.join("src").join("sub").join("b.txt"), b"old b");
        write(&dst.join("src").join("keep.txt"), b"mine");
        (src, dst)
    }

    #[test]
    fn the_scan_lists_files_not_the_folders_that_merge() {
        let temp = Temp::new("merge-scan");
        let (src, dst) = fixture(&temp);
        let found = scan(&[HostPath::for_test(src)], &HostPath::for_test(dst.clone()));
        let clashes: Vec<_> = found.clashes.iter().map(|c| c.to.clone()).collect();
        assert_eq!(
            clashes,
            [
                dst.join("src").join("a.txt"),
                dst.join("src").join("sub").join("b.txt")
            ]
        );
        assert_eq!(found.merges, [dst.join("src")], "the top folder merges");
        assert!(!found.truncated);
        assert_eq!(found.clashes[0].existing.size, 5);
    }

    #[test]
    fn a_merge_follows_one_answer_per_file_and_names_only_what_it_made() {
        let temp = Temp::new("merge-copy");
        let (src, dst) = fixture(&temp);
        let (a, b) = (
            dst.join("src").join("a.txt"),
            dst.join("src").join("sub").join("b.txt"),
        );
        let mut resolve = Resolve::from(Conflict::Skip);
        resolve.merge = true;
        resolve.per = Arc::new(HashMap::from([(a.clone(), Conflict::KeepBoth)]));
        let mut made = Vec::new();
        merge_dir(&src, &dst.join("src"), false, &resolve, &mut |what| {
            if let Copying::Made(path) = what {
                made.push(path.to_path_buf());
            }
            true
        })
        .unwrap();
        // a.txt kept both, b.txt skipped, the new folder came across, keep.txt untouched.
        assert_eq!(std::fs::read(&a).unwrap(), b"old a");
        assert_eq!(
            std::fs::read(dst.join("src").join("a (2).txt")).unwrap(),
            b"new a"
        );
        assert_eq!(std::fs::read(&b).unwrap(), b"old b");
        assert_eq!(
            std::fs::read(dst.join("src").join("new").join("c.txt")).unwrap(),
            b"new c"
        );
        assert_eq!(
            std::fs::read(dst.join("src").join("keep.txt")).unwrap(),
            b"mine"
        );
        made.sort();
        assert_eq!(
            made,
            [
                dst.join("src").join("a (2).txt"),
                dst.join("src").join("new")
            ],
            "undo gets the pieces made, never the folder that was there"
        );
    }

    #[test]
    fn a_move_merge_leaves_the_skipped_file_and_its_folder_behind() {
        let temp = Temp::new("merge-move");
        let (src, dst) = fixture(&temp);
        let mut resolve = Resolve::from(Conflict::Skip);
        resolve.merge = true;
        let mut moved = Vec::new();
        merge_dir(&src, &dst.join("src"), true, &resolve, &mut |what| {
            if let Copying::Relocated(from, to) = what {
                moved.push((from.to_path_buf(), to.to_path_buf()));
            }
            true
        })
        .unwrap();
        // Skipped: both clashing files stay in the source with their folders.
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"new a");
        assert_eq!(
            std::fs::read(src.join("sub").join("b.txt")).unwrap(),
            b"new b"
        );
        assert!(!src.join("new").exists(), "the new folder moved over");
        assert_eq!(moved, [(src.join("new"), dst.join("src").join("new"))]);
        assert_eq!(
            std::fs::read(dst.join("src").join("a.txt")).unwrap(),
            b"old a"
        );
    }

    #[test]
    fn replacing_onto_an_open_image_is_refused() {
        let temp = Temp::new("merge-open");
        let (src, dst) = fixture(&temp);
        let mut resolve = Resolve::from(Conflict::Replace);
        resolve.merge = true;
        resolve.open = Arc::new(vec![dst.join("src").join("sub").join("b.txt")]);
        let error = merge_dir(&src, &dst.join("src"), false, &resolve, &mut |_| true).unwrap_err();
        assert!(error.to_string().contains("is open in Disk Atlas"));
        assert_eq!(
            std::fs::read(dst.join("src").join("sub").join("b.txt")).unwrap(),
            b"old b"
        );
    }

    #[test]
    fn replace_never_bins_a_folder_for_a_file_of_the_same_name() {
        let temp = Temp::new("merge-mixed");
        let (src, dst) = (temp.0.join("src"), temp.0.join("dst"));
        write(&src.join("x"), b"a file");
        write(&dst.join("x").join("inside.txt"), b"precious");
        let mut resolve = Resolve::from(Conflict::Replace);
        resolve.merge = true;
        merge_dir(&src, &dst, false, &resolve, &mut |_| true).unwrap();
        assert_eq!(
            std::fs::read(dst.join("x").join("inside.txt")).unwrap(),
            b"precious",
            "the folder is still there"
        );
        assert_eq!(std::fs::read(dst.join("x (2)")).unwrap(), b"a file");
    }
}
