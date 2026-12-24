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

//! A copy, move or duplicate of several host items as one job of the transfer queue
//! (`x9-transfers-write-polish.md` 2.2): the items one by one, the first failure stopping the
//! rest, with what was done kept for undo whatever the end. Blocking.

use std::path::{Path, PathBuf};

use disk_atlas_lib::fs::native::exact_path;

use super::{Copying, HostPath, Resolve, copy_into, move_into};

/// What the job does with each item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOp {
    Copy,
    Move,
    /// A copy beside the item, under a free name.
    Duplicate,
}

/// What the job tells its watcher. Every call is also a place to wait; returning false stops
/// the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// How much will be copied. Sent at most once, and not at all when nothing is (a move
    /// within one volume is a rename).
    Total { files: u64, bytes: u64 },
    /// A file starts.
    File,
    /// Bytes written by the whole job so far.
    Bytes(u64),
    /// Nothing to report.
    Check,
}

/// What a job did.
#[derive(Debug, Default)]
pub struct Done {
    /// The new items a copy or duplicate made, a folder it only partly filled included.
    pub copied: Vec<PathBuf>,
    /// The items moved: where each was and where it is.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// The new items of either kind, in order, for the selection afterwards.
    pub made: Vec<PathBuf>,
    /// The files a Replace sent to the Recycle Bin, by the path they had (and the new file has).
    pub replaced: Vec<PathBuf>,
    /// Files and folders written by copying.
    pub entries: u64,
    /// Symlinks and junctions a copy or duplicate did not copy.
    pub links_left_out: u64,
    /// The watcher stopped the job.
    pub cancelled: bool,
    /// Why it could not go on.
    pub error: Option<String>,
}

/// The folder `item` goes into.
fn folder_of<'a>(item: &'a HostPath, dir: &'a Path, op: HostOp) -> Option<&'a Path> {
    match op {
        HostOp::Duplicate => item.path().parent(),
        HostOp::Copy | HostOp::Move => Some(dir),
    }
}

/// The files and bytes copying `items` would write, by the same rules as the copy: nothing for
/// an item that will be left out, links never followed. What cannot be read counts nothing; the
/// copy will say why. `None` when the watcher stopped it.
fn measure(
    items: &[HostPath],
    dir: &Path,
    op: HostOp,
    resolve: &Resolve,
    watch: &mut dyn FnMut(Event) -> bool,
) -> Option<(u64, u64)> {
    let mut total = (0u64, 0u64);
    // (what to count, where it goes): the destination tells which files a Skip leaves out.
    let mut open = Vec::new();
    for item in items {
        let (from, Some(into)) = (item.path(), folder_of(item, dir, op)) else {
            continue;
        };
        let Some(name) = from.file_name() else {
            continue;
        };
        let dest = exact_path(into.join(name));
        let clash = dest.symlink_metadata().is_ok();
        let left_out = (op == HostOp::Move && super::same_as(into)(from.parent()))
            // Without merging, a Skip leaves the whole item out; with it, only the clashes.
            || (!resolve.merge && resolve.default == super::Conflict::Skip && clash)
            || (from.is_dir() && into.starts_with(from));
        if !left_out {
            open.push((from.to_path_buf(), dest));
        }
    }
    while let Some((path, dest)) = open.pop() {
        if !watch(Event::Check) {
            return None;
        }
        let Ok(metadata) = path.symlink_metadata() else {
            continue;
        };
        if metadata.is_dir() {
            let Ok(entries) = std::fs::read_dir(&path) else {
                continue;
            };
            open.extend(entries.flatten().map(|entry| {
                let to = dest.join(entry.file_name());
                (exact_path(entry.path()), exact_path(to))
            }));
        } else if metadata.is_file() && !(resolve.merge && resolve.skips(&dest)) {
            total.0 = total.0.saturating_add(1);
            total.1 = total.1.saturating_add(metadata.len());
        }
    }
    Some(total)
}

/// Copies, moves or duplicates `items`. `dir` is the destination folder (a duplicate goes
/// beside each item instead).
pub fn run(
    items: &[HostPath],
    dir: &HostPath,
    op: HostOp,
    conflict: impl Into<Resolve>,
    watch: &mut dyn FnMut(Event) -> bool,
) -> Done {
    let resolve: Resolve = conflict.into();
    let mut done = Done::default();
    // Bytes of the files already written.
    let mut written = 0u64;
    let mut measured = false;
    if op != HostOp::Move {
        let Some((files, bytes)) = measure(items, dir.path(), op, &resolve, watch) else {
            done.cancelled = true;
            return done;
        };
        watch(Event::Total { files, bytes });
        measured = true;
    }
    for (at, item) in items.iter().enumerate() {
        if !watch(Event::Check) {
            done.cancelled = true;
            break;
        }
        let Some(into) = folder_of(item, dir.path(), op) else {
            continue;
        };
        let into = HostPath::external(into.to_path_buf());
        let mut target = None;
        // What a merge made or moved inside folders that were there already.
        let mut made_inside: Vec<PathBuf> = Vec::new();
        let mut moved_inside: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut replaced_inside: Vec<PathBuf> = Vec::new();
        let mut entries = 0u64;
        let mut stopped = false;
        let mut hear = |what: Copying<'_>| {
            let go = match what {
                Copying::Target(path) => {
                    target = Some(path.to_path_buf());
                    true
                }
                // The first item that cannot be renamed: now there is something to count.
                Copying::Across => {
                    if measured {
                        true
                    } else {
                        measured = true;
                        let rest = items.get(at..).unwrap_or_default();
                        match measure(rest, dir.path(), op, &resolve, watch) {
                            Some((files, bytes)) => watch(Event::Total { files, bytes }),
                            None => false,
                        }
                    }
                }
                Copying::Between => watch(Event::Check),
                Copying::Made(path) => {
                    made_inside.push(path.to_path_buf());
                    true
                }
                Copying::Relocated(from, to) => {
                    moved_inside.push((from.to_path_buf(), to.to_path_buf()));
                    true
                }
                Copying::Replaced(path) => {
                    replaced_inside.push(path.to_path_buf());
                    true
                }
                Copying::LinkLeftOut => {
                    done.links_left_out = done.links_left_out.saturating_add(1);
                    true
                }
                Copying::Folder => {
                    entries = entries.saturating_add(1);
                    true
                }
                Copying::File => watch(Event::File),
                Copying::Bytes(of_file) => watch(Event::Bytes(written.saturating_add(of_file))),
                Copying::Written(len) => {
                    entries = entries.saturating_add(1);
                    written = written.saturating_add(len);
                    watch(Event::Bytes(written))
                }
            };
            stopped |= !go;
            go
        };
        let result = match op {
            HostOp::Move => move_into(item, &into, resolve.clone(), &mut hear),
            HostOp::Copy | HostOp::Duplicate => copy_into(item, &into, resolve.clone(), &mut hear),
        };
        done.entries = done.entries.saturating_add(entries);
        done.copied.extend(made_inside.iter().cloned());
        done.made.extend(made_inside);
        done.moved.extend(moved_inside);
        done.replaced.extend(replaced_inside);
        match result {
            Ok(Some(to)) => {
                if op == HostOp::Move {
                    done.moved.push((item.path().to_path_buf(), to.clone()));
                } else {
                    done.copied.push(to.clone());
                }
                done.made.push(to);
            }
            Ok(None) => {}
            Err(error) => {
                if stopped {
                    done.cancelled = true;
                } else {
                    done.error = Some(error.to_string());
                }
                // What a copy had written before it ended can be undone. A move that did not
                // finish moved nothing: its source is where it was.
                if op != HostOp::Move
                    && entries > 0
                    && let Some(target) = target
                {
                    done.copied.push(target.clone());
                    done.made.push(target);
                }
                break;
            }
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Conflict;
    use crate::ops::tests::Temp;

    #[test]
    fn a_tree_is_counted_first_and_a_stop_keeps_what_was_copied_for_undo() {
        let temp = Temp::new("job");
        let (source, dest) = (temp.0.join("tree"), temp.0.join("dest"));
        std::fs::create_dir_all(source.join("inner")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(source.join("a.bin"), [1u8; 10]).unwrap();
        std::fs::write(source.join("inner/b.bin"), [2u8; 20]).unwrap();
        let items = [HostPath::for_test(source.clone())];
        let dir = HostPath::for_test(dest.clone());

        let mut events = Vec::new();
        let done = run(&items, &dir, HostOp::Copy, Conflict::KeepBoth, &mut |e| {
            events.push(e);
            true
        });
        assert!(events.contains(&Event::Total {
            files: 2,
            bytes: 30
        }));
        assert_eq!(events.iter().filter(|e| **e == Event::File).count(), 2);
        assert!(events.contains(&Event::Bytes(30)));
        assert_eq!(done.copied, [dest.join("tree")]);
        assert_eq!(done.entries, 4);

        // Stopped at the second file: the partly filled folder is there to be undone.
        let mut files = 0;
        let done = run(&items, &dir, HostOp::Copy, Conflict::KeepBoth, &mut |e| {
            files += u64::from(e == Event::File);
            files < 2
        });
        assert!(done.cancelled && done.error.is_none());
        assert_eq!(done.copied, [dest.join("tree (2)")]);
        assert!(source.join("a.bin").exists() && source.join("inner/b.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_copy_counts_the_links_it_leaves_out_and_a_picked_link_makes_nothing() {
        let temp = Temp::new("job-link");
        let (tree, outside) = (temp.0.join("tree"), temp.0.join("outside"));
        let dest = temp.0.join("dest");
        for folder in [&tree, &outside, &dest.join("j")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(dest.join("j/mine.txt"), b"mine").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(tree.join("j"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
        let into = HostPath::for_test(dest.clone());
        let copy = |from: PathBuf| {
            let items = [HostPath::for_test(from)];
            run(&items, &into, HostOp::Copy, Conflict::Replace, &mut |_| {
                true
            })
        };

        let done = copy(tree.clone());
        assert_eq!(done.links_left_out, 1);
        assert_eq!(done.copied, [dest.join("tree")]);
        assert!(!dest.join("tree/j").exists());

        // The link by itself: nothing is made, and its namesake is left as it was.
        let done = copy(tree.join("j"));
        assert_eq!(done.links_left_out, 1);
        assert!(done.copied.is_empty() && done.replaced.is_empty() && done.error.is_none());
        assert!(dest.join("j/mine.txt").exists());
    }

    /// Uses the Recycle Bin, and takes its file out of it again.
    #[cfg(windows)]
    #[test]
    fn a_pasted_file_that_replaced_one_brings_it_back_on_undo() {
        let temp = Temp::new("job-replace");
        let tag = format!("atlas-job-replace-{}.txt", std::process::id());
        let dest = temp.0.join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(temp.0.join(&tag), b"new").unwrap();
        std::fs::write(dest.join(&tag), b"old").unwrap();
        let mut resolve = Resolve::from(Conflict::Replace);
        resolve.merge = true;
        let done = run(
            &[HostPath::for_test(temp.0.join(&tag))],
            &HostPath::for_test(dest.clone()),
            HostOp::Copy,
            resolve,
            &mut |_| true,
        );
        assert_eq!(done.replaced, [dest.join(&tag)]);
        crate::ops::Step::Copied {
            created: done.copied,
            label: "Copy",
        }
        .with_replaced(&done.replaced)
        .undo()
        .unwrap();
        assert_eq!(std::fs::read(dest.join(&tag)).unwrap(), b"old");
        // Leave nothing of the test in the bin.
        let _ = crate::platform::com_thread::run(move || {
            let mine: Vec<_> = trash::os_limited::list()?
                .into_iter()
                .filter(|item| item.name.to_string_lossy() == tag)
                .collect();
            trash::os_limited::purge_all(mine)
        });
    }

    #[test]
    fn a_move_within_a_volume_counts_nothing_and_renames() {
        let temp = Temp::new("jobmove");
        let (file, dest) = (temp.0.join("a.txt"), temp.0.join("dest"));
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let mut events = Vec::new();
        let done = run(
            &[HostPath::for_test(file.clone())],
            &HostPath::for_test(dest.clone()),
            HostOp::Move,
            Conflict::KeepBoth,
            &mut |e| {
                events.push(e);
                true
            },
        );
        assert_eq!(done.moved, [(file.clone(), dest.join("a.txt"))]);
        assert!(events.iter().all(|e| *e == Event::Check), "{events:?}");
        assert!(!file.exists());
    }

    #[test]
    fn a_merging_job_counts_only_what_it_writes_and_undoes_only_what_it_made() {
        let temp = Temp::new("job-merge");
        let (src, dst) = (temp.0.join("src"), temp.0.join("dst"));
        std::fs::create_dir_all(dst.join("src")).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("same.txt"), [1u8; 10]).unwrap();
        std::fs::write(src.join("fresh.txt"), [2u8; 7]).unwrap();
        std::fs::write(dst.join("src").join("same.txt"), [9u8; 3]).unwrap();
        let mut resolve = Resolve::from(Conflict::Skip);
        resolve.merge = true;
        let mut total = None;
        let done = run(
            &[HostPath::for_test(src.clone())],
            &HostPath::for_test(dst.clone()),
            HostOp::Copy,
            resolve,
            &mut |event| {
                if let Event::Total { files, bytes } = event {
                    total = Some((files, bytes));
                }
                true
            },
        );
        assert_eq!(total, Some((1, 7)), "the skipped file is not counted");
        assert_eq!(done.copied, [dst.join("src").join("fresh.txt")]);
        assert_eq!(
            std::fs::read(dst.join("src").join("same.txt")).unwrap(),
            [9u8; 3]
        );
    }
}
