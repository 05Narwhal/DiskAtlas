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

//! "Writing" a read-only image by rebuilding it (Y4 B5, `y4-writers.md` 8.3).
//!
//! SquashFS and cramfs cannot be changed in place, so Enable writing keeps a
//! [`ChangeList`] and **Apply** rebuilds the whole image: [`rebuild_squashfs`]
//! and [`rebuild_cramfs`] read the original, apply the changes to its tree, and
//! encode the result into `<name>.rebuild` beside it with the original's
//! compressor, block size and options. Unchanged file data is copied as it is
//! stored where the block layout allows. Then [`apply_atomically`] replaces the
//! original in one step and keeps nothing else, so a failure or a crash at any
//! point leaves the original whole. A `.rebuild` left by a crash is removed by
//! [`remove_stale`] the next time the image is opened.
//!
//! The change list holds sources it can open again at Apply (a host path,
//! bytes, or a node of another open volume), never one-shot readers. The same
//! list serves the disc Burn action (lane F, F8).
//!
//! The caller closes its own mount of the image before [`apply_atomically`]
//! replaces it (rule 1: a host operation never targets an image the app has
//! open); the rebuild functions open and close the original themselves.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlas_fs_core::error::{Error, IoContext, Result};
use atlas_fs_core::fs::{FileSystem, NodeId, Stream};
use atlas_fs_core::io::block::BlockSource;
use atlas_fs_core::io::file::FileSource;

use super::cramfs;
use super::squashfs;

/// Where a file's new bytes come from, opened again when the image is rebuilt.
#[derive(Clone)]
pub enum Source {
    /// A file on the host.
    Host(PathBuf),
    /// Bytes held by the change list.
    Bytes(Arc<[u8]>),
    /// A file of another volume the app has open.
    Volume {
        /// The volume.
        fs: Arc<dyn FileSystem>,
        /// The file.
        node: NodeId,
    },
    /// A file of the image being rebuilt, by its path in it (copying within the image). It is
    /// resolved against the image's tree at Apply, so the change list never holds the app's own
    /// mount of the image, and its stored blocks are copied as they are.
    Image(String),
}

impl Source {
    /// Opens the source. A source that has gone missing or changed type is an error the
    /// caller lists before the rebuild starts.
    pub fn open(&self) -> Result<Arc<dyn BlockSource>> {
        match self {
            Self::Host(path) => Ok(Arc::new(FileSource::open(path)?)),
            Self::Bytes(b) => Ok(Arc::new(atlas_fs_core::io::block::MemSource::new(
                b.to_vec(),
            ))),
            Self::Volume { fs, node } => fs.open(*node, Stream::Data),
            Self::Image(path) => Err(Error::Unsupported(
                format!("{path} is read from the image when it is rebuilt").into(),
            )),
        }
    }

    /// The size in bytes, for the limits checked when a change is recorded (`None` for a file
    /// of the image itself, which the image already held).
    pub fn len(&self) -> Result<Option<u64>> {
        match self {
            Self::Image(_) => Ok(None),
            other => Ok(Some(other.open()?.len())),
        }
    }
}

/// One recorded change. Paths are folder names joined by `/`, from the image's root.
#[derive(Clone)]
pub enum Change {
    /// A new empty folder.
    NewFolder {
        /// The folder it goes in (empty for the root).
        parent: String,
        /// Its name.
        name: String,
    },
    /// A new file.
    AddFile {
        /// The folder it goes in (empty for the root).
        parent: String,
        /// Its name.
        name: String,
        /// The permission bits.
        mode: u16,
        /// Its bytes.
        source: Source,
    },
    /// New bytes for an existing file.
    Overwrite {
        /// The file.
        path: String,
        /// Its new bytes.
        source: Source,
    },
    /// Removes a file, link or folder (and what is in it).
    Remove {
        /// What to remove.
        path: String,
    },
    /// Gives an item a new name in the same folder.
    Rename {
        /// The item.
        path: String,
        /// The new name.
        new_name: String,
    },
    /// Moves an item into another folder, keeping its name.
    Move {
        /// The item.
        path: String,
        /// The folder it goes to (empty for the root).
        to_parent: String,
    },
}

/// What a rebuilt image can hold, so a change is refused when it is recorded and not at Apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebuildFormat {
    /// SquashFS 4.
    Squashfs,
    /// cramfs.
    Cramfs,
    /// A UDF disc: the changes are recorded the same way, and **Burn** writes them to the drive
    /// ([`super::disc`], Y4 F8), not [`Self::rebuild`]. Never found by [`Self::from_name`]: an
    /// image of UDF is written in place.
    Udf,
}

impl RebuildFormat {
    /// The format a mounted volume of this name is rebuilt as (`FileSystem::info().format`),
    /// `None` for a format that is written in place or not at all.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Squashfs, Self::Cramfs]
            .into_iter()
            .find(|format| format.name() == name)
    }

    /// Rebuilds the image at `original` with `changes` (see [`apply_atomically`]).
    pub fn rebuild(self, original: &Path, changes: &ChangeList) -> Result<()> {
        match self {
            Self::Squashfs => rebuild_squashfs(original, changes),
            Self::Cramfs => rebuild_cramfs(original, changes),
            Self::Udf => Err(Error::Unsupported(
                "a disc is written by Burn, not rebuilt".into(),
            )),
        }
    }

    /// The format name the mounted volume gives (`FileSystem::info().format`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Squashfs => "SquashFS",
            Self::Cramfs => "cramfs",
            Self::Udf => "UDF",
        }
    }

    fn name_limit(self) -> usize {
        match self {
            Self::Squashfs => 256,
            Self::Cramfs => cramfs::MAX_NAME_LEN,
            // A UDF file identifier is at most 255 bytes of dstring (one byte of compression id).
            Self::Udf => 254,
        }
    }

    fn file_limit(self) -> u64 {
        match self {
            Self::Squashfs => u64::MAX,
            Self::Cramfs => cramfs::MAX_FILE_SIZE,
            Self::Udf => u64::MAX,
        }
    }

    /// Refuses a name the rebuilt image cannot hold.
    pub fn check_name(self, name: &str) -> Result<()> {
        if name.is_empty()
            || name.len() > self.name_limit()
            || name.contains(['/', '\0'])
            || name == "."
            || name == ".."
        {
            return Err(Error::InvalidName {
                reason: format!(
                    "not a {} name (1 to {} bytes, no slash)",
                    self.name(),
                    self.name_limit()
                )
                .into(),
            });
        }
        Ok(())
    }

    /// What the confirmation says about how the image is rewritten.
    #[must_use]
    pub fn confirmation(self) -> &'static str {
        match self {
            Self::Squashfs => {
                "This rewrites the whole SquashFS image: a new copy is built beside it, \
                 with the same compression and block size, and then replaces the original. \
                 Unchanged file data is copied as it is where it can be."
            }
            Self::Cramfs => {
                "This rewrites the whole cramfs image: a new copy is built beside it, \
                 with the same byte order and block size, and then replaces the original. \
                 Unchanged file data is copied as it is where it can be."
            }
            Self::Udf => {
                "Nothing reaches the drive until you press Burn. A write-once disc keeps \
                 everything written to it for good."
            }
        }
    }
}

/// The changes recorded since Enable writing, in order.
#[derive(Clone, Default)]
pub struct ChangeList {
    changes: Vec<Change>,
    /// For each change, how its host file looked when it was recorded (`None` for any other
    /// change or source): size and time, to tell a file that changed before it is read.
    stamps: Vec<Option<Stamp>>,
}

/// A host file's size and modification time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// A recorded file whose source is not what it was when it was recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedSource {
    /// The change's place in the list (stable: the list only grows until it is cleared).
    pub index: usize,
    /// Where the file goes in the image, for the person to read.
    pub path: String,
}

impl ChangeList {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The changes, oldest first.
    #[must_use]
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The number of changes, for the pending-changes bar.
    #[must_use]
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// True when nothing is recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Drops every change (the bar's Discard).
    pub fn clear(&mut self) {
        self.changes.clear();
        self.stamps.clear();
    }

    /// The recorded files whose host source has a different size or time now than when it was
    /// recorded. A source that is gone is not listed here: `Source::len` names it. Reads the
    /// host's metadata, so call it on a background thread.
    #[must_use]
    pub fn changed_sources(&self) -> Vec<ChangedSource> {
        let mut out = Vec::new();
        for (index, (change, stamp)) in self.changes.iter().zip(&self.stamps).enumerate() {
            let (Some(stamp), Some((path, Source::Host(host)))) = (stamp, source_of(change)) else {
                continue;
            };
            if Stamp::of(host).is_some_and(|now| now != *stamp) {
                out.push(ChangedSource { index, path });
            }
        }
        out
    }

    /// The list without the files at `skip` (indices from [`Self::changed_sources`]), and
    /// without every later change that depends on one of them (renaming, moving, overwriting or
    /// removing the file it would have added), so the rest still applies. Skipping an
    /// `Overwrite` leaves the old bytes in place and drops nothing else: the file exists.
    #[must_use]
    pub fn without(&self, skip: &[usize]) -> Self {
        let mut dead: Vec<String> = Vec::new();
        // The dead path that `path` is (or lies under), if any.
        fn under(dead: &[String], path: &str) -> Option<String> {
            dead.iter()
                .find(|d| {
                    path == d.as_str()
                        || path
                            .strip_prefix(d.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                })
                .cloned()
        }
        let mut out = Self::default();
        for (index, (change, stamp)) in self.changes.iter().zip(&self.stamps).enumerate() {
            if skip.contains(&index) {
                if let Change::AddFile { parent, name, .. } = change {
                    dead.push(join_path(parent, name));
                }
                continue;
            }
            let depends = match change {
                Change::Overwrite { path, .. } | Change::Remove { path } => {
                    under(&dead, path).is_some()
                }
                Change::Rename { path, new_name } => under(&dead, path).is_some_and(|at| {
                    let rest = path.get(at.len()..).unwrap_or("");
                    let moved = join_path(split_parent(&at), new_name);
                    dead.push(format!("{moved}{rest}"));
                    true
                }),
                Change::Move { path, to_parent } => under(&dead, path).is_some_and(|at| {
                    let rest = path.get(at.len()..).unwrap_or("");
                    let moved = join_path(to_parent, split_name(&at));
                    dead.push(format!("{moved}{rest}"));
                    true
                }),
                _ => false,
            };
            if !depends {
                out.changes.push(change.clone());
                out.stamps.push(*stamp);
            }
        }
        out
    }

    /// Records `change` for an image of `format`, or refuses it with the reason. The limits of
    /// the format are checked here: a name too long, a file too big for cramfs.
    pub fn record(&mut self, format: RebuildFormat, change: Change) -> Result<()> {
        let name = match &change {
            Change::NewFolder { name, .. } | Change::AddFile { name, .. } => Some(name.as_str()),
            Change::Rename { new_name, .. } => Some(new_name.as_str()),
            _ => None,
        };
        if let Some(n) = name {
            format.check_name(n)?;
        }
        if let Change::AddFile { source, .. } | Change::Overwrite { source, .. } = &change
            && source.len()?.is_some_and(|n| n > format.file_limit())
        {
            return Err(Error::Unsupported(
                format!("a {} file is at most 16 MiB", format.name()).into(),
            ));
        }
        // Naming the item just made (the explorer makes "New folder" and then renames it) is one
        // change, not two: nothing between the two can refer to the old name.
        if let Change::Rename { path, new_name } = &change {
            let made =
                match self.changes.last_mut() {
                    Some(
                        Change::NewFolder { parent, name } | Change::AddFile { parent, name, .. },
                    ) if join_path(parent, name) == *path => Some(name),
                    _ => None,
                };
            if let Some(name) = made {
                new_name.clone_into(name);
                return Ok(());
            }
        }
        let stamp = match &change {
            Change::AddFile {
                source: Source::Host(path),
                ..
            }
            | Change::Overwrite {
                source: Source::Host(path),
                ..
            } => Stamp::of(path),
            _ => None,
        };
        self.changes.push(change);
        self.stamps.push(stamp);
        Ok(())
    }
}

/// The path a file change puts its bytes at, and where the bytes come from.
fn source_of(change: &Change) -> Option<(String, &Source)> {
    match change {
        Change::AddFile {
            parent,
            name,
            source,
            ..
        } => Some((join_path(parent, name), source)),
        Change::Overwrite { path, source } => Some((path.clone(), source)),
        _ => None,
    }
}

/// The folder part of `a/b/c` (`a/b`; empty for a name in the root).
fn split_parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// The last name of `a/b/c`.
fn split_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// `dir/name`, or `name` for the root (an empty `dir`).
fn join_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// The tree edits both formats share: implemented for each format's `Node`.
trait EditNode: Sized {
    /// The format's file data.
    type Data: Clone;
    fn node_name(&self) -> &str;
    fn set_node_name(&mut self, name: &str);
    /// The children of a folder, or `None` for anything else.
    fn kids(&mut self) -> Option<&mut Vec<Self>>;
    fn new_dir(name: &str, mode: u16) -> Self;
    fn new_file(name: &str, mode: u16, data: Self::Data) -> Self;
    /// A file's data, or `None` for anything that is not a file.
    fn file_data(&self) -> Option<Self::Data>;
    /// Replaces a file's bytes; false for anything that is not a file.
    fn set_data(&mut self, data: Self::Data) -> bool;
    fn from_source(source: Arc<dyn BlockSource>) -> Self::Data;
}

/// The seconds since 1970 now, for what the user creates or overwrites.
fn now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX))
}

impl EditNode for cramfs::build::Node {
    type Data = cramfs::build::Data;
    fn node_name(&self) -> &str {
        &self.name
    }
    fn set_node_name(&mut self, name: &str) {
        self.name = name.into();
    }
    fn kids(&mut self) -> Option<&mut Vec<Self>> {
        match &mut self.content {
            cramfs::build::Content::Dir(k) => Some(k),
            _ => None,
        }
    }
    fn new_dir(name: &str, mode: u16) -> Self {
        Self::dir(name, mode, Vec::new())
    }
    fn new_file(name: &str, mode: u16, data: Self::Data) -> Self {
        Self::file(name, mode, data)
    }
    fn file_data(&self) -> Option<Self::Data> {
        match &self.content {
            cramfs::build::Content::File(d) => Some(d.clone()),
            _ => None,
        }
    }
    fn set_data(&mut self, data: Self::Data) -> bool {
        match &mut self.content {
            cramfs::build::Content::File(d) => {
                *d = data;
                true
            }
            _ => false,
        }
    }
    fn from_source(source: Arc<dyn BlockSource>) -> Self::Data {
        cramfs::build::Data::Source(source)
    }
}

impl EditNode for squashfs::build::Node {
    type Data = squashfs::build::Data;
    fn node_name(&self) -> &str {
        &self.name
    }
    fn set_node_name(&mut self, name: &str) {
        self.name = name.into();
    }
    fn kids(&mut self) -> Option<&mut Vec<Self>> {
        match &mut self.content {
            squashfs::build::Content::Dir(k) => Some(k),
            _ => None,
        }
    }
    fn new_dir(name: &str, mode: u16) -> Self {
        let mut n = Self::dir(name, mode, Vec::new());
        n.mtime = now();
        n
    }
    fn new_file(name: &str, mode: u16, data: Self::Data) -> Self {
        let mut n = Self::file(name, mode, data);
        n.mtime = now();
        n
    }
    fn file_data(&self) -> Option<Self::Data> {
        match &self.content {
            squashfs::build::Content::File(d) => Some(d.clone()),
            _ => None,
        }
    }
    fn set_data(&mut self, data: Self::Data) -> bool {
        match &mut self.content {
            squashfs::build::Content::File(d) => {
                *d = data;
                // The name is its own file now: the other names of the old one keep the old bytes.
                self.id = None;
                self.mtime = now();
                true
            }
            _ => false,
        }
    }
    fn from_source(source: Arc<dyn BlockSource>) -> Self::Data {
        squashfs::build::Data::Source(source)
    }
}

fn not_found(path: &str) -> Error {
    Error::Unsupported(format!("{path} is not in the image any more").into())
}

/// The folder at `path` below `root`.
fn folder<'a, N: EditNode>(root: &'a mut N, path: &str) -> Result<&'a mut N> {
    let mut at = root;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let kids = at.kids().ok_or_else(|| not_found(path))?;
        at = kids
            .iter_mut()
            .find(|k| k.node_name() == part)
            .ok_or_else(|| not_found(path))?;
    }
    if at.kids().is_none() {
        return Err(not_found(path));
    }
    Ok(at)
}

fn split(path: &str) -> Result<(&str, &str)> {
    let path = path.trim_matches('/');
    if path.is_empty() {
        return Err(Error::Unsupported("the root cannot be changed".into()));
    }
    Ok(path.rsplit_once('/').unwrap_or(("", path)))
}

fn insert<N: EditNode>(parent: &mut N, node: N) -> Result<()> {
    let kids = parent.kids().ok_or_else(|| not_found(node.node_name()))?;
    if kids.iter().any(|k| k.node_name() == node.node_name()) {
        return Err(Error::AlreadyExists {
            name: node.node_name().into(),
        });
    }
    kids.push(node);
    Ok(())
}

fn take<N: EditNode>(root: &mut N, path: &str) -> Result<N> {
    let (parent, name) = split(path)?;
    let kids = folder(root, parent)?
        .kids()
        .ok_or_else(|| not_found(path))?;
    let at = kids
        .iter()
        .position(|k| k.node_name() == name)
        .ok_or_else(|| not_found(path))?;
    Ok(kids.remove(at))
}

/// The data a source stands for, found in the tree for a file of the image itself.
fn data_of<N: EditNode>(root: &mut N, source: &Source) -> Result<N::Data> {
    match source {
        Source::Image(path) => {
            let (parent, name) = split(path)?;
            folder(root, parent)?
                .kids()
                .and_then(|k| k.iter().find(|k| k.node_name() == name))
                .and_then(EditNode::file_data)
                .ok_or_else(|| not_found(path))
        }
        other => Ok(N::from_source(other.open()?)),
    }
}

fn apply_changes<N: EditNode>(root: &mut N, changes: &[Change]) -> Result<()> {
    for change in changes {
        match change {
            Change::NewFolder { parent, name } => {
                insert(folder(root, parent)?, N::new_dir(name, 0o755))?;
            }
            Change::AddFile {
                parent,
                name,
                mode,
                source,
            } => {
                let data = data_of(root, source)?;
                insert(folder(root, parent)?, N::new_file(name, *mode, data))?;
            }
            Change::Overwrite { path, source } => {
                let (parent, name) = split(path)?;
                let data = data_of(root, source)?;
                let node = folder(root, parent)?
                    .kids()
                    .and_then(|k| k.iter_mut().find(|k| k.node_name() == name))
                    .ok_or_else(|| not_found(path))?;
                if !node.set_data(data) {
                    return Err(Error::Unsupported(format!("{path} is not a file").into()));
                }
            }
            Change::Remove { path } => {
                take(root, path)?;
            }
            Change::Rename { path, new_name } => {
                let (parent, name) = split(path)?;
                let kids = folder(root, parent)?
                    .kids()
                    .ok_or_else(|| not_found(path))?;
                if kids.iter().any(|k| k.node_name() == new_name) {
                    return Err(Error::AlreadyExists {
                        name: new_name.clone(),
                    });
                }
                kids.iter_mut()
                    .find(|k| k.node_name() == name)
                    .ok_or_else(|| not_found(path))?
                    .set_node_name(new_name);
            }
            Change::Move { path, to_parent } => {
                let node = take(root, path)?;
                insert(folder(root, to_parent)?, node)?;
            }
        }
    }
    Ok(())
}

fn path_error(op: &'static str, path: &Path, source: std::io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op,
            path: path.to_path_buf(),
        },
        source,
    )
}

/// The file the new image is built in: `<name>.rebuild` beside `original`.
#[must_use]
pub fn rebuild_path(original: &Path) -> PathBuf {
    let mut name = original.file_name().unwrap_or_default().to_os_string();
    name.push(".rebuild");
    original.with_file_name(name)
}

/// Removes a `.rebuild` that a crash left beside `original`; true when there was one.
/// Call it when an image is opened, before anything reads the folder.
pub fn remove_stale(original: &Path) -> Result<bool> {
    let stale = rebuild_path(original);
    match std::fs::remove_file(&stale) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(path_error("removing", &stale, e)),
    }
}

/// Builds a new image with `build` in `<name>.rebuild`, makes it durable, and replaces
/// `original` with it in one step. The original is not opened for writing. On an error
/// the `.rebuild` is removed and the original is untouched, and a crash at any point
/// leaves the original whole (and at worst a `.rebuild` for [`remove_stale`]).
///
/// The caller has closed every handle on `original` (on Windows the replace fails
/// while one is open; the failure is an error and the original is still whole).
pub fn apply_atomically<F>(original: &Path, build: F) -> Result<()>
where
    F: FnOnce(&mut File) -> Result<()>,
{
    apply_atomically_verified(original, build, |_, ()| Ok(()))
}

/// [`apply_atomically`] with a read-back (Y5 A6): `build` hands what it built to `verify`, which
/// reads the finished `.rebuild` back (no handle of the builder is open then) before it replaces
/// `original`. A failed verification removes the `.rebuild` and leaves the original untouched.
pub fn apply_atomically_verified<V, F, G>(original: &Path, build: F, verify: G) -> Result<()>
where
    F: FnOnce(&mut File) -> Result<V>,
    G: FnOnce(&Path, V) -> Result<()>,
{
    let rebuild = rebuild_path(original);
    remove_stale(original)?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&rebuild)
        .map_err(|e| path_error("creating", &rebuild, e))?;
    let built = build(&mut file).and_then(|v| {
        file.sync_all()
            .map_err(|e| path_error("flushing", &rebuild, e))?;
        Ok(v)
    });
    drop(file);
    let result = built.and_then(|v| verify(&rebuild, v)).and_then(|()| {
        std::fs::rename(&rebuild, original).map_err(|e| path_error("replacing", original, e))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&rebuild);
    }
    result
}

fn open_original(original: &Path) -> Result<Arc<dyn BlockSource>> {
    Ok(Arc::new(FileSource::open(original)?))
}

/// Builds the rebuilt SquashFS image of `original` with `changes` into `out`.
#[cfg(test)]
pub(crate) fn build_squashfs<W: Write + Seek>(
    original: &Path,
    changes: &ChangeList,
    out: &mut W,
) -> Result<()> {
    build_squashfs_tree(original, changes, out).map(|_| ())
}

/// [`build_squashfs`], giving back the tree it encoded (what the image should hold, for the read-back).
pub(crate) fn build_squashfs_tree<W: Write + Seek>(
    original: &Path,
    changes: &ChangeList,
    out: &mut W,
) -> Result<squashfs::build::Node> {
    let fs = squashfs::mount(open_original(original)?)?;
    let options = squashfs::build::Options {
        compressor: fs.compressor(),
        block_size: fs.block_size(),
        compressor_options: fs.compressor_options().to_vec(),
        mod_time: now(),
        fragments: !fs.flags().has(squashfs::Flags::NO_FRAGMENTS),
        exportable: fs.flags().has(squashfs::Flags::EXPORTABLE),
    };
    let mut tree = fs.tree()?;
    apply_changes(&mut tree, changes.changes())?;
    squashfs::build::encode(&tree, &options, out)?;
    Ok(tree)
}

/// Builds the rebuilt cramfs image of `original` with `changes` into `out`. The encoder
/// reads back what it wrote to find the image's CRC.
#[cfg(test)]
pub(crate) fn build_cramfs<W: Read + Write + Seek>(
    original: &Path,
    changes: &ChangeList,
    out: &mut W,
) -> Result<()> {
    build_cramfs_tree(original, changes, out).map(|_| ())
}

/// [`build_cramfs`], giving back the tree it encoded.
pub(crate) fn build_cramfs_tree<W: Read + Write + Seek>(
    original: &Path,
    changes: &ChangeList,
    out: &mut W,
) -> Result<cramfs::build::Node> {
    let fs = cramfs::mount(open_original(original)?)?;
    let options = cramfs::build::Options {
        order: fs.byte_order(),
        block_size: fs.block_size(),
        holes: fs.flags().has(cramfs::Flags::HOLES),
        padded: fs.base() != 0,
        name: fs.name().chars().take(15).collect(),
        edition: fs.fsid().1,
    };
    let mut tree = fs.tree()?;
    apply_changes(&mut tree, changes.changes())?;
    cramfs::build::encode(&tree, &options, out)?;
    Ok(tree)
}

/// What a failed mount or walk of the rebuilt image is: a failed verification (of the image as a whole).
fn unreadable(format: &str, e: &Error) -> Error {
    Error::VerifyFailed {
        name: format!("the rebuilt {format} image"),
        reason: format!("could not be read back: {e}").into(),
    }
}

/// Reads the rebuilt SquashFS image at `rebuilt` back and checks it is `expected`: every entry
/// and every file's bytes ([`squashfs::build::verify_written`]). The handle on the file is
/// closed when this returns.
pub(crate) fn verify_squashfs(rebuilt: &Path, expected: &squashfs::build::Node) -> Result<()> {
    let written = {
        let fs =
            squashfs::mount(open_original(rebuilt)?).map_err(|e| unreadable("SquashFS", &e))?;
        fs.tree().map_err(|e| unreadable("SquashFS", &e))?
    };
    squashfs::build::verify_written(expected, &written)
}

/// The cramfs twin of [`verify_squashfs`].
pub(crate) fn verify_cramfs(rebuilt: &Path, expected: &cramfs::build::Node) -> Result<()> {
    let written = {
        let fs = cramfs::mount(open_original(rebuilt)?).map_err(|e| unreadable("cramfs", &e))?;
        fs.tree().map_err(|e| unreadable("cramfs", &e))?
    };
    cramfs::build::verify_written(expected, &written)
}

/// Rebuilds the SquashFS image at `original` with `changes` (see [`apply_atomically`]), then
/// reads the new image back before it replaces the original (verify-after-write, on unless the
/// format is proven on real devices: [`super::verify::required`]).
pub fn rebuild_squashfs(original: &Path, changes: &ChangeList) -> Result<()> {
    apply_atomically_verified(
        original,
        |file| {
            // The encoder writes large runs and seeks only for the superblock, so a buffer is enough.
            let mut out = BufWriter::with_capacity(1 << 20, file);
            let tree = build_squashfs_tree(original, changes, &mut out)?;
            out.flush()
                .map_err(|e| path_error("writing", original, e))?;
            Ok(tree)
        },
        |rebuilt, tree| {
            if super::verify::required(Some(RebuildFormat::Squashfs.name())) {
                verify_squashfs(rebuilt, &tree)?;
            }
            Ok(())
        },
    )
}

/// Rebuilds the cramfs image at `original` with `changes` (see [`apply_atomically`]) and reads it back.
pub fn rebuild_cramfs(original: &Path, changes: &ChangeList) -> Result<()> {
    apply_atomically_verified(
        original,
        |file| build_cramfs_tree(original, changes, file),
        |rebuilt, tree| {
            if super::verify::required(Some(RebuildFormat::Cramfs.name())) {
                verify_cramfs(rebuilt, &tree)?;
            }
            Ok(())
        },
    )
}
