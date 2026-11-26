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

use super::{Conflict, Copying, HostPath, copy_into, move_into};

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
    /// Files and folders written by copying.
    pub entries: u64,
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
    conflict: Conflict,
    watch: &mut dyn FnMut(Event) -> bool,
) -> Option<(u64, u64)> {
    let mut total = (0u64, 0u64);
    let mut open = Vec::new();
    for item in items {
        let (from, Some(into)) = (item.path(), folder_of(item, dir, op)) else {
            continue;
        };
        let Some(name) = from.file_name() else {
            continue;
        };
        let left_out = (op == HostOp::Move && from.parent() == Some(into))
            || (conflict == Conflict::Skip && into.join(name).symlink_metadata().is_ok())
            || (from.is_dir() && into.starts_with(from));
        if !left_out {
            open.push(from.to_path_buf());
        }
    }
    while let Some(path) = open.pop() {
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
            open.extend(entries.flatten().map(|entry| entry.path()));
        } else if metadata.is_file() {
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
    conflict: Conflict,
    watch: &mut dyn FnMut(Event) -> bool,
) -> Done {
    let mut done = Done::default();
    // Bytes of the files already written.
    let mut written = 0u64;
    let mut measured = false;
    if op != HostOp::Move {
        let Some((files, bytes)) = measure(items, dir.path(), op, conflict, watch) else {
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
                        match measure(rest, dir.path(), op, conflict, watch) {
                            Some((files, bytes)) => watch(Event::Total { files, bytes }),
                            None => false,
                        }
                    }
                }
                Copying::Between => watch(Event::Check),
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
            HostOp::Move => move_into(item, &into, conflict, &mut hear),
            HostOp::Copy | HostOp::Duplicate => copy_into(item, &into, conflict, &mut hear),
        };
        done.entries = done.entries.saturating_add(entries);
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
}
