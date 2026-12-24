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

//! File operations on the host filesystem (`r1-redesign.md` 4): new folder, rename, copy, move,
//! Recycle Bin and their undo. Everything here is blocking; the caller runs it on the
//! background executor.
//!
//! Rule 1 allows writes on the host only. [`HostPath`] is the type-level guard: it can be made
//! only from a row of a listing whose source is the host, so no operation here can be handed a
//! node of a disk or image Disk Atlas reads itself.
//!
//! Permanent delete exists only behind Shift+Delete and the alert shown when the Recycle Bin
//! refuses an item (`x1-explorer-parity.md` X9); it is never undone.

use std::io;
use std::path::{Path, PathBuf};

use disk_atlas_lib::fs::native::exact_path;

pub mod host_job;
pub mod launch;
pub mod merge;
pub mod rotate;
pub mod undo;

pub use merge::Resolve;
pub use undo::{Step, UndoStack};

/// Longest name a host filesystem takes, in bytes (the common limit).
const MAX_NAME_BYTES: usize = 255;

/// A path on the host filesystem. Made only by [`HostPath::of`] from a listing row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPath(PathBuf);

impl HostPath {
    /// The path of row `position` of `listing`; `None` for anything that is not a plain row of a
    /// host folder (a disk, an image, a search hit).
    pub fn of(
        listing: &crate::state::listing::Listing,
        position: usize,
        cx: &gpui::App,
    ) -> Option<Self> {
        listing.host_path_of(position, cx).map(Self)
    }

    /// [`Self::of`], and a search hit on the host too. For every operation on a hit: copy, cut, drag,
    /// rename and delete (the index follows the change and the results are made again).
    pub fn of_hit(
        listing: &crate::state::listing::Listing,
        position: usize,
        cx: &gpui::App,
    ) -> Option<Self> {
        listing.pick_path_of(position, cx).map(Self)
    }

    /// The folder shown, when it is a host folder.
    ///
    /// `None` in search results: the folder behind them is where the search began, not a place
    /// to drop or write into.
    pub fn folder_of(listing: &crate::state::listing::Listing, cx: &gpui::App) -> Option<Self> {
        if listing.in_results() {
            return None;
        }
        listing.host_folder_path(cx).map(Self)
    }

    /// The path.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// A path the operating system handed over in a drop from another program: a host path.
    pub fn external(path: PathBuf) -> Self {
        Self(exact_path(path))
    }

    /// For undo, which only ever holds paths this module made or was given.
    pub(in crate::ops) fn new_unchecked(path: PathBuf) -> Self {
        Self(path)
    }

    #[cfg(test)]
    pub fn for_test(path: PathBuf) -> Self {
        Self(path)
    }
}

/// What to do when the target of a copy or move exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// Put the existing one in the Recycle Bin and write the new one.
    Replace,
    /// Write the new one under another name: "name (2)".
    KeepBoth,
    /// Leave this one out.
    Skip,
}

/// Why a name cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// Holds a character a host filesystem refuses.
    BadCharacter(char),
    /// "." or "..", or ends in a dot or space.
    BadEnd,
    /// A device name Windows reserves.
    Reserved,
    TooLong,
}

impl NameError {
    /// The sentence for the user.
    pub fn message(self) -> String {
        match self {
            Self::Empty => "A name cannot be empty.".to_owned(),
            Self::BadCharacter(c) => format!("A name cannot contain \u{201c}{c}\u{201d}."),
            Self::BadEnd => "A name cannot end with a dot or a space.".to_owned(),
            Self::Reserved => "Windows keeps that name for a device.".to_owned(),
            Self::TooLong => "That name is too long.".to_owned(),
        }
    }
}

/// Checks `name` against what every host filesystem Disk Atlas runs on accepts, so a name that
/// works here also works on the other systems.
pub fn check_name(name: &str) -> Result<(), NameError> {
    if name.trim().is_empty() {
        return Err(NameError::Empty);
    }
    if let Some(c) = name.chars().find(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err(NameError::BadCharacter(c));
    }
    if name == "." || name == ".." || name.ends_with('.') || name.ends_with(' ') {
        return Err(NameError::BadEnd);
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(NameError::TooLong);
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit() && c != '0'));
    if reserved {
        return Err(NameError::Reserved);
    }
    Ok(())
}

/// Where the rename field's selection ends: the stem, not the extension.
pub fn stem_len(name: &str) -> usize {
    match name.rfind('.') {
        Some(0) | None => name.len(),
        Some(dot) => dot,
    }
}

/// `name` made unique inside `dir`: "name", then "name (2)", "name (3)" and so on, the number
/// before the extension. A folder has no extension: its number goes at the end.
pub fn unique_name(dir: &Path, name: &str) -> String {
    if !exists(&exact_path(dir.join(name))) {
        return name.to_owned();
    }
    let stem = if exact_path(dir.join(name)).is_dir() {
        name.len()
    } else {
        stem_len(name)
    };
    let (base, extension) = name.split_at(stem);
    (2u32..)
        .map(|n| format!("{base} ({n}){extension}"))
        .find(|candidate| !exists(&exact_path(dir.join(candidate))))
        .unwrap_or_else(|| name.to_owned())
}

/// True when something is at `path`, a link included.
fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// `path` with its links, junctions and other spellings resolved; as given when that fails.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Tells whether a folder is `dir`, however it was reached: a paste into the source's own folder
/// through a junction must not replace the source with itself. Remembers the last answer, as the
/// items of one job share their folder.
fn same_as(dir: &Path) -> impl FnMut(Option<&Path>) -> bool {
    let target = real(dir);
    let dir = dir.to_path_buf();
    let mut last: Option<(PathBuf, bool)> = None;
    move |parent: Option<&Path>| {
        let Some(parent) = parent else { return false };
        if parent == dir {
            return true;
        }
        match &last {
            Some((seen, same)) if seen == parent => *same,
            _ => {
                let same = real(parent) == target;
                last = Some((parent.to_path_buf(), same));
                same
            }
        }
    }
}

/// True when `path` is the folder `holder` or lies in it, however either was reached. A link is
/// judged by its own place, not by where it points.
fn inside(path: &Path, holder: &Path) -> bool {
    let link = |p: &Path| {
        p.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    };
    path.starts_with(holder) || (!link(holder) && real(path).starts_with(real(holder)))
}

/// True when `to` is `from` under another case of its name, on a filesystem that ignores case.
/// Where case matters another item may hold that name, and a rename onto it would destroy it.
fn only_case_differs(from: &Path, to: &Path) -> bool {
    let (Some(old), Some(new), Some(dir)) = (from.file_name(), to.file_name(), to.parent()) else {
        return false;
    };
    from.parent() == Some(dir)
        && old.to_string_lossy().to_lowercase() == new.to_string_lossy().to_lowercase()
        // Fails closed: a folder that cannot be listed counts as holding the name.
        && std::fs::read_dir(dir)
            .is_ok_and(|entries| entries.flatten().all(|entry| entry.file_name() != new))
}

/// Makes "New folder" (or "New folder (2)") in `parent`.
pub fn new_folder(parent: &HostPath) -> io::Result<PathBuf> {
    let parent = parent.path();
    // `create_dir` fails when the name exists, so two makers cannot pick the same name.
    for _ in 0..1000 {
        let path = parent.join(unique_name(parent, "New folder"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free name for a new folder",
    ))
}

/// Makes an empty "New text file.txt" (or "New text file (2).txt") in `parent`.
pub fn new_text_file(parent: &HostPath) -> io::Result<PathBuf> {
    let parent = parent.path();
    // `create_new` fails when the name exists, so two makers cannot pick the same name.
    for _ in 0..1000 {
        let path = parent.join(unique_name(parent, "New text file.txt"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free name for a new file",
    ))
}

/// Renames the item at `from` to `new_name` in the same folder. Refuses a name that is taken,
/// except for a change of case only.
pub fn rename(from: &HostPath, new_name: &str) -> io::Result<PathBuf> {
    check_name(new_name)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.message()))?;
    let from = from.path();
    let to = from.with_file_name(new_name);
    if exists(&to) && !only_case_differs(from, &to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("\u{201c}{new_name}\u{201d} already exists here."),
        ));
    }
    std::fs::rename(from, &to)?;
    crate::state::labels::moved(from, &to);
    Ok(to)
}

/// The first of `items` that is, or holds, a disk or image Disk Atlas has open. A host
/// operation never targets one (rule 1).
pub fn open_conflict<'a>(items: &'a [HostPath], open: &[PathBuf]) -> Option<&'a HostPath> {
    items
        .iter()
        .find(|item| open.iter().any(|path| path.starts_with(item.path())))
}

/// The namesake in `dir` that Replace would put in the Recycle Bin and that is, or holds, a disk
/// or image Disk Atlas has open. `None` for any other conflict rule.
pub fn replace_conflict(
    items: &[HostPath],
    dir: &Path,
    conflict: Conflict,
    open: &[PathBuf],
) -> Option<PathBuf> {
    if conflict != Conflict::Replace {
        return None;
    }
    let mut here = same_as(dir);
    items
        .iter()
        .filter(|item| !here(item.path().parent()))
        .filter_map(|item| item.path().file_name())
        .map(|name| exact_path(dir.join(name)))
        .find(|namesake| {
            exists(namesake) && {
                let namesake = normal(namesake);
                open.iter().any(|path| normal(path).starts_with(&namesake))
            }
        })
}

/// A path as it is compared for "is this the open image": no `\?\` prefix, and on Windows
/// without case.
pub(crate) fn normal(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if cfg!(windows) {
        PathBuf::from(text.to_lowercase())
    } else {
        PathBuf::from(text.to_string())
    }
}

/// Moves `paths` to the Recycle Bin (Trash on macOS and Linux).
///
/// The items go in chunks, and the call is watched for progress instead of timed (Y5 S2b): a
/// delete can legitimately take long (a big folder past the bin's size, a slow disk), so it is
/// only given up on when a chunk makes no progress at all for [`com_thread::STALL_LIMIT`].
pub fn trash(paths: &[HostPath]) -> Result<(), String> {
    /// Items sent to the bin in one call; a chunk done is a unit of progress.
    const CHUNK: usize = 64;
    let owned: Vec<PathBuf> = paths.iter().map(|item| item.path().to_path_buf()).collect();
    // Checked before anything moves: a refusal part way would leave half a selection in the bin.
    for path in &owned {
        binnable(path)?;
    }
    crate::platform::com_thread::run_watched(
        crate::platform::com_thread::STALL_LIMIT,
        move |progress| {
            for chunk in owned.chunks(CHUNK) {
                trash::delete_all(chunk).map_err(|error| error.to_string())?;
                progress.tick();
            }
            Ok(())
        },
    )
    .map_err(|stalled| stalled.to_string())?
}

/// Refuses what the Recycle Bin cannot take by name. The Windows shell drops a dot or a space at
/// the end of a name, so it would bin the neighbour of that name instead.
fn binnable(path: &Path) -> Result<(), String> {
    let rewritten = cfg!(windows)
        && path.components().any(|part| match part {
            std::path::Component::Normal(name) => {
                matches!(name.as_encoded_bytes().last(), Some(b'.' | b' '))
            }
            _ => false,
        });
    if rewritten {
        return Err(format!(
            "Could not move \u{201c}{}\u{201d} to the Recycle Bin: {}",
            name_of(path),
            NameError::BadEnd.message()
        ));
    }
    Ok(())
}

/// Sends one existing item to the Recycle Bin, watched for progress like [`trash`]; for the
/// replace paths of a copy or move.
pub(crate) fn trash_one(path: &Path) -> io::Result<()> {
    binnable(path).map_err(io::Error::other)?;
    let owned = path.to_path_buf();
    crate::platform::com_thread::run_watched(crate::platform::com_thread::STALL_LIMIT, move |_| {
        trash::delete(&owned).map_err(|error| io::Error::other(error.to_string()))
    })
    .map_err(|stalled| io::Error::new(io::ErrorKind::TimedOut, stalled.to_string()))?
}

/// Deletes `paths` for good: files and links are unlinked, folders are removed with everything
/// in them. Links are never followed. Stops at the first failure and says which item it was.
/// Not undoable; the caller asks first.
pub fn delete_permanently(paths: &[HostPath]) -> Result<(), String> {
    for item in paths {
        let path = item.path();
        let fail = |error: io::Error| {
            format!(
                "Could not delete \u{201c}{}\u{201d}: {error}",
                name_of(path)
            )
        };
        let metadata = path.symlink_metadata().map_err(fail)?;
        if metadata.is_dir() {
            std::fs::remove_dir_all(path).map_err(fail)?;
        } else {
            remove_leaf(path, &metadata).map_err(fail)?;
        }
        crate::state::labels::removed(path);
    }
    Ok(())
}

/// Splits `items` after a failed move to the bin into those that are gone (the bin took them,
/// which undo must know) and those still in place (which the alert offers to delete for good).
pub fn split_by_presence(items: &[HostPath]) -> (Vec<HostPath>, Vec<HostPath>) {
    items
        .iter()
        .cloned()
        .partition(|item| item.path().symlink_metadata().is_err())
}

/// What Delete does (X9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletePlan {
    /// Straight to the Recycle Bin, then a toast with Undo.
    Straight,
    /// Ask first, then to the Recycle Bin (the setting "Confirm before recycling").
    AskThenRecycle,
    /// Shift+Delete: always ask, then delete for good.
    AskThenDelete,
}

/// Decides what a Delete press does from the setting and Shift.
pub fn plan_delete(confirm_recycle: bool, shift: bool) -> DeletePlan {
    if shift {
        DeletePlan::AskThenDelete
    } else if confirm_recycle {
        DeletePlan::AskThenRecycle
    } else {
        DeletePlan::Straight
    }
}

/// The name of the last component, for sentences.
fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// What a copy or a move tells whoever watches it. Each call is also a place to wait; returning
/// false where something is about to be written stops the work.
#[derive(Debug, Clone, Copy)]
pub enum Copying<'a> {
    /// The place the item goes to is settled; nothing is written there yet.
    Target(&'a Path),
    /// A move cannot be a rename (another volume): it is about to be copied.
    Across,
    /// Between two entries, and before the first and the last change.
    Between,
    /// A folder was made.
    Folder,
    /// A file starts.
    File,
    /// Bytes of the current file written so far.
    Bytes(u64),
    /// A file is written whole; its length.
    Written(u64),
    /// A symlink or junction was left out of a copy.
    LinkLeftOut,
    /// A merge made this file or folder (a folder is named before it is filled).
    Made(&'a Path),
    /// A merge moved an item: where it was and where it is.
    Relocated(&'a Path, &'a Path),
    /// A merge sent the file at this path to the Recycle Bin to make room for the incoming one.
    Replaced(&'a Path),
}

/// Whoever watches a copy.
pub type Watch<'w> = dyn FnMut(Copying<'_>) -> bool + 'w;

/// The error of work its watcher stopped.
fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "stopped")
}

/// Tells `watch` and ends the work when it says so.
fn ask(watch: &mut Watch<'_>, what: Copying<'_>) -> io::Result<()> {
    if watch(what) { Ok(()) } else { Err(stopped()) }
}

/// Copies the file or folder `from` into the folder `dir`, applying `conflict` when the name is
/// taken. Links are not followed and not copied. Returns the new path, or `None` when skipped.
pub fn copy_into(
    from: &HostPath,
    dir: &HostPath,
    conflict: impl Into<Resolve>,
    watch: &mut Watch<'_>,
) -> io::Result<Option<PathBuf>> {
    let mut resolve = conflict.into();
    let (from, dir) = (from.path(), dir.path());
    let name = from
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no name"))?
        .to_string_lossy()
        .into_owned();
    // A link picked by itself: nothing is written, so no namesake is replaced or merged into.
    if from
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        ask(watch, Copying::LinkLeftOut)?;
        return Ok(None);
    }
    if from.is_dir() && inside(dir, from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A folder cannot be copied into itself.",
        ));
    }
    // The namesake of an item copied into its own folder is the item itself: "Replace" would
    // bin the source.
    if same_as(dir)(from.parent()) {
        resolve = Conflict::KeepBoth.into();
    }
    if resolve.merge && from.is_dir() && exact_path(dir.join(&name)).is_dir() {
        merge::merge_dir(from, &exact_path(dir.join(&name)), false, &resolve, watch)?;
        return Ok(None);
    }
    // Before `settle_target`, which may put the namesake in the bin.
    ask(watch, Copying::Between)?;
    let Some((target, binned)) = settle_target(from, dir, &name, &resolve, watch)? else {
        return Ok(None);
    };
    watch(Copying::Target(&target));
    let copied = copy_tree_watched(from, &target, watch);
    or_put_back(copied, &target, binned)?;
    Ok(Some(target))
}

/// Moves the item `from` into the folder `dir`. Within a volume it is a rename; across volumes
/// it is a copy, a check of the copy, then removing the original.
pub fn move_into(
    from: &HostPath,
    dir: &HostPath,
    conflict: impl Into<Resolve>,
    watch: &mut Watch<'_>,
) -> io::Result<Option<PathBuf>> {
    let resolve = conflict.into();
    let (source, folder) = (from.path(), dir.path());
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no name"))?
        .to_string_lossy()
        .into_owned();
    if same_as(folder)(source.parent()) {
        // Already there.
        return Ok(None);
    }
    if source.is_dir() && inside(folder, source) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A folder cannot be moved into itself.",
        ));
    }
    if resolve.merge && source.is_dir() && exact_path(folder.join(&name)).is_dir() {
        merge::merge_dir(
            source,
            &exact_path(folder.join(&name)),
            true,
            &resolve,
            watch,
        )?;
        // A folder with nothing left in it is gone; one that kept a skipped file stays.
        let _ = std::fs::remove_dir(source);
        return Ok(None);
    }
    ask(watch, Copying::Between)?;
    let Some((target, binned)) = settle_target(source, folder, &name, &resolve, watch)? else {
        return Ok(None);
    };
    watch(Copying::Target(&target));
    let moved = match std::fs::rename(source, &target) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            ask(watch, Copying::Across).and_then(|()| move_across(source, &target, watch))
        }
        other => other,
    };
    or_put_back(moved, &target, binned)?;
    crate::state::labels::moved(source, &target);
    Ok(Some(target))
}

/// When the work that was to fill `target` failed and left nothing there, the file a Replace
/// binned for it (`binned`) comes straight back.
fn or_put_back(result: io::Result<()>, target: &Path, binned: bool) -> io::Result<()> {
    if result.is_err()
        && binned
        && !exists(target)
        && let Err(error) = undo::put_back(target)
    {
        tracing::warn!(%error, "a replaced file stayed in the Recycle Bin");
    }
    result
}

/// The move between volumes: copy, check the size, then delete the source. A stop or a failure
/// at any point before the delete leaves the source whole.
/// What did reach the target is told as `Made`, so that undo can take it away: never once the
/// original has started to go, when the copy may hold the only one of some files.
pub(crate) fn move_across(source: &Path, target: &Path, watch: &mut Watch<'_>) -> io::Result<()> {
    let copied = copy_tree_links(source, target, watch, true)
        .and_then(|()| check_copy(source, target, watch));
    if let Err(error) = copied {
        if error.kind() != io::ErrorKind::AlreadyExists && exists(target) {
            let _ = watch(Copying::Made(target));
        }
        return Err(error);
    }
    remove_original(source)
}

/// The end of a move between volumes: check the copy, then remove the original (links in it
/// are removed as links, never followed).
pub(crate) fn finish_move(source: &Path, target: &Path, watch: &mut Watch<'_>) -> io::Result<()> {
    check_copy(source, target, watch)?;
    remove_original(source)
}

/// The first half of [`finish_move`]: nothing is changed.
fn check_copy(source: &Path, target: &Path, watch: &mut Watch<'_>) -> io::Result<()> {
    // The last chance to stop: after this the original goes.
    ask(watch, Copying::Between)?;
    // Bytes and links both: a link that did not come across must not go with the original.
    if tree_size(source)? != tree_size(target)? || tree_links(source)? != tree_links(target)? {
        return Err(io::Error::other(
            "The copy is not the same as the original, which was left in place.",
        ));
    }
    Ok(())
}

fn remove_original(source: &Path) -> io::Result<()> {
    let metadata = source.symlink_metadata()?;
    if metadata.is_dir() {
        std::fs::remove_dir_all(source)
    } else {
        remove_leaf(source, &metadata)
    }
}

/// Removes a file or a link (never what the link points at). Windows removes a link to a folder
/// (a junction included) as a folder: `remove_file` refuses it.
fn remove_leaf(path: &Path, metadata: &std::fs::Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if metadata.file_type().is_symlink_dir() {
            return std::fs::remove_dir(path);
        }
    }
    let _ = metadata;
    std::fs::remove_file(path)
}

/// The path to write `from` to inside `dir` under `name`, or `None` to skip it, and whether a
/// file was binned to free it. A file Replace
/// sends to the bin is told to `watch`, so undo can bring it back.
fn settle_target(
    from: &Path,
    dir: &Path,
    name: &str,
    resolve: &Resolve,
    watch: &mut Watch<'_>,
) -> io::Result<Option<(PathBuf, bool)>> {
    let target = exact_path(dir.join(name));
    if !exists(&target) {
        return Ok(Some((target, false)));
    }
    match resolve.rule_for(&target) {
        Conflict::Skip => Ok(None),
        Conflict::KeepBoth => Ok(Some((exact_path(dir.join(unique_name(dir, name))), false))),
        Conflict::Replace => {
            // As in a merge, a whole folder is never binned for a file of its name (nor a file
            // for a folder), nor anything that holds the incoming item: it arrives beside it.
            let folder = |p: &Path| p.symlink_metadata().is_ok_and(|meta| meta.is_dir());
            if folder(&target) != folder(from) || inside(from, &target) {
                return Ok(Some((exact_path(dir.join(unique_name(dir, name))), false)));
            }
            resolve.guard_replace(&target)?;
            trash_one(&target)?;
            // The old file is gone already: a stop is heard at the next step.
            let _ = watch(Copying::Replaced(&target));
            Ok(Some((target, true)))
        }
    }
}

/// Copies a file or a folder tree. Links inside are left out.
#[cfg(test)]
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    copy_tree_watched(from, to, &mut |_| true)
}

/// [`copy_tree`], telling `watch` how far it is. A stopped copy leaves no half-written file.
fn copy_tree_watched(from: &Path, to: &Path, watch: &mut Watch<'_>) -> io::Result<()> {
    copy_tree_links(from, to, watch, false)
}

/// [`copy_tree_watched`]; with `links` a symlink or junction is made again at the target (a
/// move needs that, a copy leaves links out). A link that cannot be made is an error.
pub(crate) fn copy_tree_links(
    from: &Path,
    to: &Path,
    watch: &mut Watch<'_>,
    links: bool,
) -> io::Result<()> {
    ask(watch, Copying::Between)?;
    let metadata = from.symlink_metadata()?;
    if links && metadata.file_type().is_symlink() {
        return make_link_like(from, to);
    }
    if metadata.is_dir() {
        std::fs::create_dir(to)?;
        watch(Copying::Folder);
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let (from, to) = (entry.path(), to.join(entry.file_name()));
            copy_tree_links(&exact_path(from), &exact_path(to), watch, links)?;
        }
        Ok(())
    } else if metadata.is_file() {
        ask(watch, Copying::File)?;
        crate::platform::copy_file::copy_with_progress(from, to, &mut |bytes| {
            watch(Copying::Bytes(bytes))
        })?;
        watch(Copying::Written(metadata.len()));
        Ok(())
    } else {
        if metadata.file_type().is_symlink() {
            ask(watch, Copying::LinkLeftOut)?;
        }
        Ok(())
    }
}

/// Makes at `to` a link to what the link `from` points at.
fn make_link_like(from: &Path, to: &Path) -> io::Result<()> {
    let target = std::fs::read_link(from)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, to)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
        // A link to a folder is a directory link; a junction reports as a folder through it.
        let dir = from.symlink_metadata()?.file_type().is_symlink_dir()
            || std::fs::metadata(from).is_ok_and(|m| m.is_dir());
        let made = if dir {
            symlink_dir(&target, to)
        } else {
            symlink_file(&target, to)
        };
        // A junction cannot be made without native code: refuse, the original stays.
        made.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("A link in the folder could not be made on the other drive, so the original was left in place ({error})."),
            )
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, to);
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// How many links (symlinks and junctions) are under `path`, itself included.
fn tree_links(path: &Path) -> io::Result<u64> {
    let metadata = path.symlink_metadata()?;
    if metadata.file_type().is_symlink() {
        Ok(1)
    } else if metadata.is_dir() {
        let mut total = 0u64;
        for entry in std::fs::read_dir(path)? {
            total = total.saturating_add(tree_links(&exact_path(entry?.path()))?);
        }
        Ok(total)
    } else {
        Ok(0)
    }
}

/// Total size of the files under `path`, for checking a copy.
fn tree_size(path: &Path) -> io::Result<u64> {
    let metadata = path.symlink_metadata()?;
    if metadata.is_dir() {
        let mut total = 0u64;
        for entry in std::fs::read_dir(path)? {
            total = total.saturating_add(tree_size(&exact_path(entry?.path()))?);
        }
        Ok(total)
    } else if metadata.is_file() {
        Ok(metadata.len())
    } else {
        Ok(0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// `twin.` beside `twin`: Windows reads the first as the second in an ordinary path.
    #[cfg(windows)]
    #[test]
    fn a_name_ending_in_a_dot_is_not_taken_for_its_neighbour() {
        let temp = Temp::new("dotted");
        let at = |name: &str| exact_path(temp.0.join(name));
        std::fs::create_dir(at("tree")).unwrap();
        std::fs::create_dir(at("out")).unwrap();
        std::fs::write(at("tree").join("twin"), b"plain").unwrap();
        std::fs::write(exact_path(at("tree").join("twin.")), b"dotted").unwrap();

        // A folder holding both is copied as it is: the destination keeps the two apart.
        let tree = HostPath::external(at("tree"));
        let out = HostPath::external(at("out"));
        copy_into(&tree, &out, Conflict::KeepBoth, &mut |_| true).unwrap();
        let read = |name: &str| {
            std::fs::read(exact_path(temp.0.join("out").join("tree").join(name))).unwrap()
        };
        assert_eq!(
            (read("twin"), read("twin.")),
            (b"plain".to_vec(), b"dotted".to_vec())
        );
        assert_eq!(tree_size(&at("tree")).unwrap(), 11);

        // The Recycle Bin cannot name it, and says so before anything moves.
        let dotted = HostPath::external(exact_path(temp.0.join("tree").join("twin.")));
        let plain = HostPath::external(temp.0.join("tree").join("twin"));
        assert!(trash(&[plain, dotted.clone()]).is_err());
        assert!(trash_one(dotted.path()).is_err());
        assert!(at("tree").join("twin").exists());

        // Delete removes the one named.
        delete_permanently(std::slice::from_ref(&dotted)).unwrap();
        assert!(!dotted.path().exists());
        assert_eq!(std::fs::read(at("tree").join("twin")).unwrap(), b"plain");
    }

    #[test]
    fn delete_plan_follows_setting_and_shift() {
        assert_eq!(plan_delete(false, false), DeletePlan::Straight);
        assert_eq!(plan_delete(true, false), DeletePlan::AskThenRecycle);
        // Shift+Delete asks whatever the setting says.
        assert_eq!(plan_delete(false, true), DeletePlan::AskThenDelete);
        assert_eq!(plan_delete(true, true), DeletePlan::AskThenDelete);
    }

    #[test]
    fn permanent_delete_removes_trees_and_stops_at_a_missing_item() {
        let temp = Temp::new("perm");
        let tree = temp.0.join("tree");
        std::fs::create_dir_all(tree.join("a/b")).unwrap();
        std::fs::write(tree.join("a/b/f.txt"), b"x").unwrap();
        let file = temp.0.join("one.txt");
        std::fs::write(&file, b"x").unwrap();
        let kept = temp.0.join("kept.txt");
        std::fs::write(&kept, b"x").unwrap();
        let items = [
            HostPath::new_unchecked(tree.clone()),
            HostPath::new_unchecked(file.clone()),
        ];
        delete_permanently(&items).unwrap();
        assert!(!tree.exists() && !file.exists() && kept.exists());
        // The second run finds nothing and says so, naming the item.
        let error = delete_permanently(&items).unwrap_err();
        assert!(error.contains("tree"), "{error}");
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_deletes_as_itself() {
        let temp = Temp::new("del-junction");
        let (outside, link) = (temp.0.join("outside"), temp.0.join("link"));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
        delete_permanently(&[HostPath::for_test(link.clone())]).unwrap();
        assert!(link.symlink_metadata().is_err());
        assert!(outside.join("keep.txt").exists());
    }

    #[test]
    fn split_by_presence_separates_taken_from_left() {
        let temp = Temp::new("split");
        let left = temp.0.join("left.txt");
        std::fs::write(&left, b"x").unwrap();
        let gone = temp.0.join("gone.txt");
        let items = [
            HostPath::new_unchecked(left.clone()),
            HostPath::new_unchecked(gone.clone()),
        ];
        let (taken, still) = split_by_presence(&items);
        assert_eq!(taken, vec![HostPath::new_unchecked(gone)]);
        assert_eq!(still, vec![HostPath::new_unchecked(left)]);
    }

    #[test]
    fn replace_refuses_a_namesake_that_is_an_open_image() {
        let temp = Temp::new("replace-open");
        let dir = temp.0.join("dest");
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("disk.img");
        std::fs::write(&image, b"x").unwrap();
        let source = temp.0.join("disk.img");
        std::fs::write(&source, b"y").unwrap();
        let items = [HostPath::new_unchecked(source)];
        let open = [image.clone()];
        assert_eq!(
            replace_conflict(&items, &dir, Conflict::Replace, &open),
            Some(image)
        );
        assert!(replace_conflict(&items, &dir, Conflict::KeepBoth, &open).is_none());
        assert!(replace_conflict(&items, &dir, Conflict::Replace, &[]).is_none());
    }

    /// Links made where the platform lets a test make them without a privilege.
    #[test]
    fn a_move_across_keeps_links_and_counts_them() {
        let temp = Temp::new("links");
        let tree = temp.0.join("tree");
        std::fs::create_dir_all(tree.join("real")).unwrap();
        std::fs::write(tree.join("real/f.txt"), b"abc").unwrap();
        std::fs::write(tree.join("file.txt"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("file.txt", tree.join("link.txt")).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file("file.txt", tree.join("link.txt")).is_err() {
            return; // no privilege to make a symlink here
        }
        assert_eq!(tree_links(&tree).unwrap(), 1);
        let copy = temp.0.join("copy");
        copy_tree_links(&tree, &copy, &mut |_| true, true).unwrap();
        assert_eq!(tree_links(&copy).unwrap(), 1);
        assert!(
            copy.join("link.txt")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(tree_size(&tree).unwrap(), tree_size(&copy).unwrap());
        // A plain copy still leaves links out.
        let plain = temp.0.join("plain");
        copy_tree(&tree, &plain).unwrap();
        assert_eq!(tree_links(&plain).unwrap(), 0);
    }

    /// The dangerous step: the original goes, a link in it is removed as a link and what it
    /// points at stays. Windows junctions need no privilege, so the test makes one.
    #[cfg(windows)]
    #[test]
    fn finishing_a_move_removes_a_junction_without_following_it() {
        let temp = Temp::new("junction");
        let outside = temp.0.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let tree = temp.0.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(tree.join("j"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
        assert_eq!(tree_links(&tree).unwrap(), 1);
        // Same drive: the links and sizes compare, then the original is removed.
        let copy = temp.0.join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("a.txt"), b"a").unwrap();
        // The copy lacks the link: the check refuses and the original stays whole.
        let refused = finish_move(&tree, &copy, &mut |_| true);
        assert!(refused.is_err() && tree.exists());
        // With the link made again, the move ends and what the junction pointed at stays.
        let again = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(copy.join("j"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(again.status.success());
        finish_move(&tree, &copy, &mut |_| true).unwrap();
        assert!(!tree.exists());
        assert!(outside.join("keep.txt").exists());
    }

    /// A fresh empty folder under the system's temp folder, removed on drop.
    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new(label: &str) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "disk-atlas-ops-{label}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("creates the folder");
            Self(path)
        }

        pub fn host(&self) -> HostPath {
            HostPath::for_test(self.0.clone())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_copy_into_its_own_folder_keeps_the_source_whatever_the_answer() {
        let dir = Temp::new("own-folder");
        let file = dir.0.join("a.txt");
        std::fs::write(&file, b"keep").unwrap();
        let item = HostPath::for_test(file.clone());
        let made = copy_into(&item, &dir.host(), Conflict::Replace, &mut |_| true)
            .unwrap()
            .expect("a copy is made");
        assert_eq!(made, dir.0.join("a (2).txt"));
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
        assert_eq!(std::fs::read(&made).unwrap(), b"keep");
    }

    #[test]
    fn a_change_of_case_renames_and_is_undone_and_redone() {
        let dir = Temp::new("case");
        let file = dir.0.join("report.txt");
        std::fs::write(&file, b"x").unwrap();
        let to = rename(&HostPath::for_test(file.clone()), "Report.txt").unwrap();
        let name = || {
            let entry = std::fs::read_dir(&dir.0).unwrap().next().unwrap();
            entry.unwrap().file_name().into_string().unwrap()
        };
        assert_eq!(name(), "Report.txt");
        let step = Step::Moved {
            pairs: vec![(file, to)],
        };
        step.undo().unwrap();
        assert_eq!(name(), "report.txt");
        step.redo().unwrap();
        assert_eq!(name(), "Report.txt");
    }

    #[test]
    fn replace_never_bins_a_folder_for_a_file_of_the_same_name() {
        let temp = Temp::new("mixed-top");
        let (file, dest) = (temp.0.join("v1.2"), temp.0.join("dest"));
        std::fs::write(&file, b"a file").unwrap();
        std::fs::create_dir_all(dest.join("v1.2")).unwrap();
        std::fs::write(dest.join("v1.2/inside.txt"), b"precious").unwrap();
        let item = HostPath::for_test(file);
        let into = HostPath::for_test(dest.clone());
        let made = copy_into(&item, &into, Conflict::Replace, &mut |_| true).unwrap();
        assert_eq!(made, Some(dest.join("v1.2 (2)")));
        assert!(dest.join("v1.2/inside.txt").exists());
    }

    #[cfg(windows)]
    #[test]
    fn the_same_folder_through_a_junction_keeps_the_source() {
        let temp = Temp::new("same-junction");
        let (data, link) = (temp.0.join("data"), temp.0.join("link"));
        std::fs::create_dir_all(data.join("tree")).unwrap();
        std::fs::write(data.join("a.txt"), b"keep").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&data)
            .output()
            .unwrap();
        assert!(made.status.success());
        let item = HostPath::for_test(data.join("a.txt"));
        let into = HostPath::for_test(link.clone());
        let go: &mut Watch<'_> = &mut |_| true;
        assert_eq!(
            move_into(&item, &into, Conflict::Replace, go).unwrap(),
            None
        );
        let copy = copy_into(&item, &into, Conflict::Replace, go).unwrap();
        assert_eq!(copy, Some(link.join("a (2).txt")));
        assert_eq!(std::fs::read(data.join("a.txt")).unwrap(), b"keep");
        // A folder into itself, under the junction's name for it.
        let tree = HostPath::for_test(data.join("tree"));
        let within = HostPath::for_test(link.join("tree"));
        assert!(copy_into(&tree, &within, Conflict::KeepBoth, go).is_err());
    }

    #[test]
    fn names_the_filesystems_refuse_are_refused() {
        assert_eq!(check_name(""), Err(NameError::Empty));
        assert_eq!(check_name("  "), Err(NameError::Empty));
        assert_eq!(check_name("a/b"), Err(NameError::BadCharacter('/')));
        assert_eq!(check_name("a:b"), Err(NameError::BadCharacter(':')));
        assert_eq!(check_name("a\0b"), Err(NameError::BadCharacter('\0')));
        assert_eq!(check_name(".."), Err(NameError::BadEnd));
        assert_eq!(check_name("name."), Err(NameError::BadEnd));
        assert_eq!(check_name("con.txt"), Err(NameError::Reserved));
        assert_eq!(check_name("LPT3"), Err(NameError::Reserved));
        assert_eq!(check_name(&"x".repeat(256)), Err(NameError::TooLong));
        assert_eq!(check_name("report 2.txt"), Ok(()));
        assert_eq!(check_name(".gitignore"), Ok(()));
        assert_eq!(check_name("com0"), Ok(()));
    }

    #[test]
    fn open_images_and_their_folders_are_protected() {
        let image = PathBuf::from("/disks/os9.dmg");
        let open = vec![image];
        let holder = [HostPath::for_test(PathBuf::from("/disks"))];
        let itself = [HostPath::for_test(PathBuf::from("/disks/os9.dmg"))];
        let other = [HostPath::for_test(PathBuf::from("/disks/other.dmg"))];
        assert!(open_conflict(&holder, &open).is_some());
        assert!(open_conflict(&itself, &open).is_some());
        assert!(open_conflict(&other, &open).is_none());
    }

    #[test]
    fn the_stem_stops_before_the_last_dot() {
        assert_eq!(stem_len("photo.jpg"), 5);
        assert_eq!(stem_len("a.tar.gz"), 5);
        assert_eq!(stem_len(".gitignore"), 10);
        assert_eq!(stem_len("README"), 6);
    }

    #[test]
    fn a_taken_name_gets_a_number_before_the_extension() {
        let dir = Temp::new("unique");
        assert_eq!(unique_name(&dir.0, "a.txt"), "a.txt");
        std::fs::write(dir.0.join("a.txt"), b"x").unwrap();
        assert_eq!(unique_name(&dir.0, "a.txt"), "a (2).txt");
        std::fs::write(dir.0.join("a (2).txt"), b"x").unwrap();
        assert_eq!(unique_name(&dir.0, "a.txt"), "a (3).txt");
    }

    #[test]
    fn new_folders_never_share_a_name() {
        let dir = Temp::new("newfolder");
        let first = new_folder(&dir.host()).unwrap();
        let second = new_folder(&dir.host()).unwrap();
        assert_eq!(first.file_name().unwrap(), "New folder");
        assert_eq!(second.file_name().unwrap(), "New folder (2)");
    }

    #[test]
    fn new_text_file_is_empty_and_never_replaces() {
        let dir = Temp::new("newfile");
        let first = new_text_file(&dir.host()).unwrap();
        std::fs::write(&first, b"keep").unwrap();
        let second = new_text_file(&dir.host()).unwrap();
        assert_eq!(first.file_name().unwrap(), "New text file.txt");
        assert_eq!(second.file_name().unwrap(), "New text file (2).txt");
        assert_eq!(std::fs::read(&first).unwrap(), b"keep");
        assert_eq!(std::fs::metadata(&second).unwrap().len(), 0);
    }

    #[test]
    fn rename_refuses_a_taken_name_and_a_bad_one() {
        let dir = Temp::new("rename");
        std::fs::write(dir.0.join("a.txt"), b"a").unwrap();
        std::fs::write(dir.0.join("b.txt"), b"b").unwrap();
        let a = HostPath::for_test(dir.0.join("a.txt"));
        assert_eq!(
            rename(&a, "b.txt").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            rename(&a, "x/y").unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let renamed = rename(&a, "c.txt").unwrap();
        assert!(renamed.exists() && !dir.0.join("a.txt").exists());
    }

    #[test]
    fn copy_and_move_apply_the_conflict_choice() {
        let dir = Temp::new("copymove");
        let (src, dst) = (dir.0.join("src"), dir.0.join("dst"));
        std::fs::create_dir_all(src.join("tree/inner")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("tree/inner/f.txt"), b"data").unwrap();
        std::fs::write(src.join("a.txt"), b"new").unwrap();
        std::fs::write(dst.join("a.txt"), b"old").unwrap();
        let dst_host = HostPath::for_test(dst.clone());

        let a = HostPath::for_test(src.join("a.txt"));
        let go: &mut Watch<'_> = &mut |_| true;
        assert_eq!(copy_into(&a, &dst_host, Conflict::Skip, go).unwrap(), None);
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"old");
        let kept = copy_into(&a, &dst_host, Conflict::KeepBoth, go)
            .unwrap()
            .unwrap();
        assert_eq!(kept.file_name().unwrap(), "a (2).txt");
        assert_eq!(std::fs::read(&kept).unwrap(), b"new");

        let tree = HostPath::for_test(src.join("tree"));
        let copied = copy_into(&tree, &dst_host, Conflict::Skip, go)
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(copied.join("inner/f.txt")).unwrap(), b"data");
        assert!(src.join("tree").exists());

        let moved = move_into(
            &a,
            &HostPath::for_test(dir.0.join("elsewhere")),
            Conflict::Skip,
            go,
        );
        assert!(moved.is_err(), "the target folder does not exist");
        // Moving into its own folder changes nothing; into itself is refused.
        assert_eq!(
            move_into(&a, &HostPath::for_test(src.clone()), Conflict::Skip, go).unwrap(),
            None
        );
        let inside = HostPath::for_test(src.join("tree/inner"));
        assert!(move_into(&tree, &inside, Conflict::Skip, go).is_err());
        assert!(copy_into(&tree, &inside, Conflict::Skip, go).is_err());
    }

    #[test]
    fn a_stopped_move_across_volumes_keeps_the_source() {
        const LEN: u64 = 2 * 1024 * 1024;
        let temp = Temp::new("across");
        let source = temp.0.join("tree");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.bin"), vec![1u8; LEN as usize]).unwrap();
        // Stopped while a file is being written (where the system can stop one), and stopped
        // when everything is written but nothing is deleted yet.
        for (name, at_the_end) in [("mid", false), ("end", true)] {
            let target = temp.0.join(name);
            let mut written = false;
            let error = move_across(&source, &target, &mut |what| match what {
                Copying::Bytes(_) => at_the_end || !cfg!(windows),
                Copying::Written(_) => {
                    written = true;
                    true
                }
                Copying::Between => !written,
                _ => true,
            })
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted);
            assert_eq!(std::fs::metadata(source.join("a.bin")).unwrap().len(), LEN);
            // No half file: it is whole or it is not there.
            let copy = std::fs::metadata(target.join("a.bin"));
            assert_eq!(copy.is_ok(), at_the_end || !cfg!(windows));
            assert!(copy.map_or(true, |copy| copy.len() == LEN));
        }
    }

    #[test]
    fn a_stopped_move_across_tells_of_the_partial_copy_and_keeps_the_original() {
        let temp = Temp::new("across-stop");
        let (from, to) = (temp.0.join("from"), temp.0.join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("a"), b"a").unwrap();
        std::fs::write(from.join("b"), b"b").unwrap();
        let (mut files, mut made) = (0, Vec::new());
        let stopped = move_across(&from, &to, &mut |what| {
            if let Copying::Made(path) = what {
                made.push(path.to_path_buf());
            }
            files += u32::from(matches!(what, Copying::File));
            files < 2
        });
        assert!(stopped.is_err());
        assert_eq!(made, std::slice::from_ref(&to));
        assert!(from.join("a").exists() && from.join("b").exists());
    }

    /// Against the real Recycle Bin, which is left as it was.
    #[cfg(windows)]
    #[test]
    fn a_stopped_replace_puts_the_old_file_back() {
        let temp = Temp::new("replace-stop");
        let tag = format!("atlas-replace-stop-{}.txt", std::process::id());
        let (from, dir) = (temp.0.join("from"), temp.0.join("dir"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(from.join(&tag), b"new").unwrap();
        std::fs::write(dir.join(&tag), b"old").unwrap();
        let item = HostPath::for_test(from.join(&tag));
        let into = HostPath::for_test(dir.clone());
        let stopped = copy_into(&item, &into, Conflict::Replace, &mut |what| {
            !matches!(what, Copying::File)
        });
        assert!(stopped.is_err());
        assert_eq!(std::fs::read(dir.join(&tag)).unwrap(), b"old");
    }
}
