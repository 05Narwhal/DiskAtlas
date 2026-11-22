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

//! Undo and redo (`x4-resident-media-ntfs.md` W7): one stack for the whole process, at most
//! [`MAX_STEPS`] deep. Host file operations and the sidebar's layout both go through it. A step
//! records what actually happened (the names a collision produced, not the ones asked for), so
//! taking it back is exact, and is refused with a sentence when the place it touches has changed.

use std::path::{Path, PathBuf};

use super::HostPath;

/// Most steps kept, on each side.
pub const MAX_STEPS: usize = 50;

/// The sidebar's saved layout, as plain data: the pins and the text settings that order and hide
/// its sections and entries. Undo of a sidebar change puts the whole snapshot back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarLayout {
    pub pinned: Vec<String>,
    pub texts: Vec<(&'static str, String)>,
}

/// One thing that was done, with what is needed to take it back and do it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Each `from` was renamed or moved to its `to` (the name a collision left, as it is on disk).
    Moved { pairs: Vec<(PathBuf, PathBuf)> },
    /// An empty folder was made.
    NewFolder { path: PathBuf },
    /// An empty text file was made.
    NewFile { path: PathBuf },
    /// Items were made by copying (or duplicating, extracting, compressing); the copies are
    /// `created`. `label` names the action ("Copy", "Duplicate", "Extract", "Compress").
    Copied {
        created: Vec<PathBuf>,
        label: &'static str,
    },
    /// Items that were at these paths went to the Recycle Bin.
    Trashed { originals: Vec<PathBuf> },
    /// The sidebar changed from `before` to `after`. Applied on the UI thread by the caller.
    Sidebar {
        label: &'static str,
        before: SidebarLayout,
        after: SidebarLayout,
    },
}

impl Step {
    /// The action in two or three words, for "Undo Move" and the toast.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Moved { pairs } => match pairs.as_slice() {
                [(from, to)] if from.parent() == to.parent() => "Rename",
                _ => "Move",
            },
            Self::NewFolder { .. } => "New folder",
            Self::NewFile { .. } => "New file",
            Self::Copied { label, .. } => label,
            Self::Trashed { .. } => "Delete",
            Self::Sidebar { label, .. } => label,
        }
    }

    /// The sidebar's steps change settings and run on the UI thread; every other step is blocking
    /// file work for the background executor.
    pub fn is_sidebar(&self) -> bool {
        matches!(self, Self::Sidebar { .. })
    }

    /// Takes the step back. Blocking. The error is a sentence for the user.
    pub fn undo(&self) -> Result<(), String> {
        match self {
            Self::Moved { pairs } => relocate_all(pairs.iter().map(|(from, to)| (to, from))),
            Self::NewFolder { path } => std::fs::remove_dir(path).map_err(|error| {
                format!(
                    "Could not remove \u{201c}{}\u{201d}: {error}",
                    name_of(path)
                )
            }),
            Self::NewFile { path } => {
                // Only an empty file goes: what was typed into it since is not ours to delete.
                if std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0) {
                    return Err(format!(
                        "\u{201c}{}\u{201d} has text in it now, so it stays.",
                        name_of(path)
                    ));
                }
                std::fs::remove_file(path).map_err(|error| {
                    format!(
                        "Could not remove \u{201c}{}\u{201d}: {error}",
                        name_of(path)
                    )
                })
            }
            Self::Copied { created, .. } => send_to_bin(created),
            Self::Trashed { originals } => {
                if let Some(taken) = originals
                    .iter()
                    .find(|path| path.symlink_metadata().is_ok())
                {
                    return Err(format!(
                        "Something named \u{201c}{}\u{201d} is in that place already.",
                        name_of(taken)
                    ));
                }
                restore(originals)
            }
            Self::Sidebar { .. } => Ok(()),
        }
    }

    /// Does the step again after it was taken back. Blocking.
    pub fn redo(&self) -> Result<(), String> {
        match self {
            Self::Moved { pairs } => relocate_all(pairs.iter().map(|(from, to)| (from, to))),
            Self::NewFolder { path } => {
                if path.symlink_metadata().is_ok() {
                    return Err(format!("\u{201c}{}\u{201d} exists already.", name_of(path)));
                }
                std::fs::create_dir(path).map_err(|error| {
                    format!("Could not make \u{201c}{}\u{201d}: {error}", name_of(path))
                })
            }
            Self::NewFile { path } => std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map(drop)
                .map_err(|error| {
                    format!("Could not make \u{201c}{}\u{201d}: {error}", name_of(path))
                }),
            // The copies went to the bin on undo; bring them back.
            Self::Copied { created, .. } => restore(created),
            Self::Trashed { originals } => send_to_bin(originals),
            Self::Sidebar { .. } => Ok(()),
        }
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// Sends `paths` to the bin, after checking all of them are still there.
fn send_to_bin(paths: &[PathBuf]) -> Result<(), String> {
    if let Some(gone) = paths.iter().find(|path| path.symlink_metadata().is_err()) {
        return Err(format!(
            "\u{201c}{}\u{201d} is not there any more.",
            name_of(gone)
        ));
    }
    let paths: Vec<HostPath> = paths.iter().cloned().map(HostPath::new_unchecked).collect();
    super::trash(&paths)
}

/// Renames each `(from, to)` after checking that every `from` is there and every `to` is free;
/// nothing is touched when a check fails.
fn relocate_all<'a>(pairs: impl Iterator<Item = (&'a PathBuf, &'a PathBuf)>) -> Result<(), String> {
    let pairs: Vec<_> = pairs.collect();
    for (from, to) in &pairs {
        if from.symlink_metadata().is_err() {
            return Err(format!(
                "\u{201c}{}\u{201d} is not there any more.",
                name_of(from)
            ));
        }
        if to.symlink_metadata().is_ok() {
            return Err(format!(
                "\u{201c}{}\u{201d} is in that place already.",
                name_of(to)
            ));
        }
    }
    for (from, to) in pairs {
        relocate(from, to).map_err(|error| {
            format!("Could not move \u{201c}{}\u{201d}: {error}", name_of(from))
        })?;
    }
    Ok(())
}

/// Moves `from` to `to`: a rename, or across volumes a copy, a size check, then removing the
/// original (as [`super::move_into`] does).
fn relocate(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            super::copy_tree(from, to)?;
            if super::tree_size(from)? != super::tree_size(to)? {
                return Err(std::io::Error::other(
                    "the copy is not the same size as the original, which was left in place",
                ));
            }
            if from.is_dir() {
                std::fs::remove_dir_all(from)?;
            } else {
                std::fs::remove_file(from)?;
            }
        }
        Err(error) => return Err(error),
    }
    crate::state::labels::moved(from, to);
    Ok(())
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn restore(originals: &[PathBuf]) -> Result<(), String> {
    crate::platform::com_thread::run(|| restore_inner(originals))
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn restore_inner(originals: &[PathBuf]) -> Result<(), String> {
    let items = trash::os_limited::list().map_err(|error| error.to_string())?;
    // The newest bin entry per original path: what was just deleted.
    let mut chosen = Vec::new();
    for original in originals {
        let found = items
            .iter()
            .filter(|item| item.original_path() == *original)
            .max_by_key(|item| item.time_deleted);
        match found {
            Some(item) => chosen.push(item.clone()),
            None => {
                return Err(format!(
                    "\u{201c}{}\u{201d} is no longer in the Recycle Bin.",
                    name_of(original)
                ));
            }
        }
    }
    trash::os_limited::restore_all(chosen).map_err(|error| error.to_string())
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn restore(_originals: &[PathBuf]) -> Result<(), String> {
    Err("Restore it from the Trash in Finder.".to_owned())
}

/// What can be undone and what can be redone, newest last. A new step clears the redo side.
#[derive(Debug, Default)]
pub struct UndoStack {
    done: Vec<Step>,
    undone: Vec<Step>,
}

fn keep_newest(steps: &mut Vec<Step>, step: Step) {
    steps.push(step);
    if steps.len() > MAX_STEPS {
        steps.remove(0);
    }
}

impl UndoStack {
    /// Records a step that was just done. What was undone can no longer be redone.
    pub fn push(&mut self, step: Step) {
        self.undone.clear();
        keep_newest(&mut self.done, step);
    }

    /// Takes the newest step to undo off the stack.
    pub fn take_undo(&mut self) -> Option<Step> {
        self.done.pop()
    }

    /// Takes the newest step to redo off the stack.
    pub fn take_redo(&mut self) -> Option<Step> {
        self.undone.pop()
    }

    /// A step was undone: it can be redone now.
    pub fn undone(&mut self, step: Step) {
        keep_newest(&mut self.undone, step);
    }

    /// A step was redone: it can be undone again, and the rest of the redo side stays.
    pub fn redone(&mut self, step: Step) {
        keep_newest(&mut self.done, step);
    }

    /// The label of what Undo would take back.
    pub fn undo_label(&self) -> Option<&'static str> {
        self.done.last().map(Step::label)
    }

    /// The label of what Redo would do again.
    pub fn redo_label(&self) -> Option<&'static str> {
        self.undone.last().map(Step::label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::Temp;

    fn folder(n: u32) -> Step {
        Step::NewFolder {
            path: PathBuf::from(n.to_string()),
        }
    }

    #[test]
    fn the_stack_keeps_the_newest_fifty_and_a_new_step_ends_the_redo() {
        let mut stack = UndoStack::default();
        for n in 0..60 {
            stack.push(folder(n));
        }
        assert_eq!(stack.done.len(), MAX_STEPS);
        assert_eq!(stack.done[0], folder(10));
        let newest = stack.take_undo().unwrap();
        assert_eq!(newest, folder(59));
        stack.undone(newest);
        assert_eq!(stack.redo_label(), Some("New folder"));
        stack.push(folder(60));
        assert_eq!(stack.redo_label(), None);
    }

    #[test]
    fn a_new_text_file_is_only_undone_while_empty() {
        let dir = Temp::new("undofile");
        let path = dir.0.join("New text file.txt");
        std::fs::write(&path, b"typed").unwrap();
        let step = Step::NewFile { path: path.clone() };
        assert!(step.undo().is_err());
        assert!(path.exists());
        std::fs::write(&path, b"").unwrap();
        step.undo().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_move_that_a_collision_renamed_is_undone_by_its_real_name_and_redone() {
        let dir = Temp::new("undo");
        let (from, to) = (dir.0.join("a.txt"), dir.0.join("sub").join("a (2).txt"));
        std::fs::create_dir(dir.0.join("sub")).unwrap();
        std::fs::write(&to, b"x").unwrap();
        let step = Step::Moved {
            pairs: vec![(from.clone(), to.clone())],
        };
        assert_eq!(step.label(), "Move");
        step.undo().unwrap();
        assert!(from.exists() && !to.exists());
        step.redo().unwrap();
        assert!(!from.exists() && to.exists());
    }

    #[test]
    fn undoing_is_refused_when_the_place_is_taken_or_the_item_has_gone() {
        let dir = Temp::new("undorefuse");
        let (from, to) = (dir.0.join("a.txt"), dir.0.join("b.txt"));
        std::fs::write(&to, b"x").unwrap();
        let step = Step::Moved {
            pairs: vec![(from.clone(), to.clone())],
        };
        assert_eq!(step.label(), "Rename");
        std::fs::write(&from, b"other").unwrap();
        assert!(step.undo().unwrap_err().contains("in that place already"));
        assert!(to.exists());
        std::fs::remove_file(&from).unwrap();
        std::fs::remove_file(&to).unwrap();
        assert!(step.undo().unwrap_err().contains("not there any more"));
    }

    #[test]
    fn a_new_folder_is_only_undone_while_empty_and_comes_back_on_redo() {
        let dir = Temp::new("undofolder");
        let path = dir.0.join("New folder");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("kept.txt"), b"x").unwrap();
        let step = Step::NewFolder { path: path.clone() };
        assert!(step.undo().is_err());
        std::fs::remove_file(path.join("kept.txt")).unwrap();
        step.undo().unwrap();
        assert!(!path.exists());
        step.redo().unwrap();
        assert!(path.is_dir());
        assert!(step.redo().is_err());
    }
}
