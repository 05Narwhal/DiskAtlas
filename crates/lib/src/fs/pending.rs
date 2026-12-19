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

//! The pending view of an image that is written by rebuilding it (Y4 B5, `y4-writers.md` 8.3).
//!
//! [`PendingFs`] lies over the read-only mount of a SquashFS or cramfs image. The explorer
//! lists, opens and writes through it as through any writable volume: every write is checked,
//! recorded in a [`ChangeList`] and shown at once, and nothing touches the image. The app takes
//! the list with [`PendingFs::take_changes`], drops every handle on the overlay and the mount,
//! and calls [`super::rebuild::rebuild_squashfs`] or [`super::rebuild::rebuild_cramfs`] (Apply),
//! or forgets it with [`PendingFs::discard`].
//!
//! The overlay gives every name its own node id, so a file with two names (a SquashFS hard
//! link) is renamed or removed under the name it was reached through, and no id of the image's
//! reader can clash with an id the overlay makes up.
//!
//! The list holds sources it can open again at Apply, never copies of the bytes (rule 11,
//! `y4-writers.md` 10). [`FileSystemWrite::create_file`] and [`FileSystemWrite::overwrite`] are
//! given a one-shot reader, so the caller names the source with [`with_source`] around the call;
//! without one only an empty file can be made. A copy within the image goes through
//! [`FileSystemWrite::clone_file`] and is recorded as a copy of the image's own file.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use atlas_fs_core::error::{Error, Result};
use atlas_fs_core::fs::{
    Allowed, DirBatch, DirEntry, DirProgress, DirStream, EntryFlags, FileSystem, FileSystemWrite,
    Metadata, NewTimes, NodeId, NodeKind, Owner, Stream, Timestamp, VolumeInfo, WriteSupport,
    XattrInfo,
};
use atlas_fs_core::io::block::BlockSource;

use super::rebuild::{Change, ChangeList, RebuildFormat, Source};

thread_local! {
    static HINT: RefCell<Option<Source>> = const { RefCell::new(None) };
}

/// Runs `f` with `source` as the reopenable source of the next [`FileSystemWrite::create_file`]
/// or [`FileSystemWrite::overwrite`] on this thread. The hint is cleared when `f` returns or
/// unwinds, whether or not a write took it.
pub fn with_source<R>(source: Source, f: impl FnOnce() -> R) -> R {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            HINT.with(|h| h.borrow_mut().take());
        }
    }
    HINT.with(|h| *h.borrow_mut() = Some(source));
    let _clear = Clear;
    f()
}

fn take_hint() -> Option<Source> {
    HINT.with(|h| h.borrow_mut().take())
}

// The root folder (the first entry) keeps the image reader's own root id, so a window at the
// image's root stays there when the explorer swaps the reader for a view and back. Every other
// entry's id is the view's own range start plus its index in `State::entries`.

/// Each view takes the next range of ids: the explorer keeps node ids across a swap to a new
/// view (Enable, Apply, and back to the read mount), and an id of another view or of the
/// image's reader must find nothing rather than another item. Readers give ids below 2^48 (a
/// SquashFS inode reference; cramfs offsets are smaller), so the ranges start at 2^62.
const RANGE: u64 = 1 << 36;

/// Where the first view's range starts.
const FIRST_RANGE: u64 = 1 << 62;

/// How many ranges fit between 2^62 and 2^63; past that the ranges start again (ids of
/// long-gone views).
const VIEWS: u64 = 1 << 26;

static NEXT_VIEW: AtomicU64 = AtomicU64::new(0);

fn next_range() -> u64 {
    let k = NEXT_VIEW
        .fetch_add(1, Ordering::Relaxed)
        .checked_rem(VIEWS)
        .unwrap_or(0);
    FIRST_RANGE.saturating_add(k.saturating_mul(RANGE))
}

#[derive(Clone)]
enum Item {
    /// A node of the image as it was.
    Base(NodeId),
    /// A folder made since Enable writing.
    Dir,
    /// A file made or overwritten since Enable writing.
    File {
        source: Source,
        /// The image's node that holds the bytes (a copy within the image).
        data_from: Option<NodeId>,
        /// The image's node whose attributes the file keeps (an overwritten file).
        attrs_from: Option<NodeId>,
        mode: u16,
    },
}

struct Entry {
    parent: u64,
    name: String,
    item: Item,
    kind: NodeKind,
    size: Option<u64>,
    modified: Option<Timestamp>,
    /// Shown through the image's listing of `parent` under `name` (else through `View::added`).
    listed: bool,
    alive: bool,
}

#[derive(Default)]
struct View {
    /// Names of the image's listing that are no longer there (removed, renamed or moved away).
    hidden: HashSet<String>,
    /// Entries shown in the folder that its listing in the image does not have.
    added: Vec<u64>,
}

struct State {
    entries: Vec<Entry>,
    children: HashMap<u64, HashMap<String, u64>>,
    views: HashMap<u64, View>,
    changes: ChangeList,
    /// The start of this view's id range (see [`RANGE`]).
    first: u64,
    /// The root folder's id: the reader's.
    root: u64,
}

impl State {
    fn new(root: NodeId) -> Self {
        Self {
            first: next_range(),
            root: root.0,
            entries: vec![Entry {
                parent: 0,
                name: String::new(),
                item: Item::Base(root),
                kind: NodeKind::Directory,
                size: None,
                modified: None,
                listed: false,
                alive: true,
            }],
            children: HashMap::new(),
            views: HashMap::new(),
            changes: ChangeList::new(),
        }
    }

    /// The index in `entries` of `id`, `None` for an id outside this view's range.
    fn index(&self, id: u64) -> Option<usize> {
        if id == self.root {
            return Some(0);
        }
        id.checked_sub(self.first)
            .filter(|&i| i != 0 && i < RANGE)
            .and_then(|i| usize::try_from(i).ok())
    }

    fn get(&self, id: u64) -> Result<&Entry> {
        self.index(id)
            .and_then(|i| self.entries.get(i))
            .filter(|e| e.alive)
            .ok_or(Error::NotFound { node: id })
    }

    fn get_mut(&mut self, id: u64) -> Result<&mut Entry> {
        self.index(id)
            .and_then(|i| self.entries.get_mut(i))
            .filter(|e| e.alive)
            .ok_or(Error::NotFound { node: id })
    }

    fn dir(&self, id: u64) -> Result<&Entry> {
        let e = self.get(id)?;
        if e.kind == NodeKind::Directory {
            Ok(e)
        } else {
            Err(Error::NotADirectory { node: id })
        }
    }

    fn is_hidden(&self, dir: u64, name: &str) -> bool {
        self.views
            .get(&dir)
            .is_some_and(|v| v.hidden.contains(name))
    }

    /// The live entry named `name` in `dir`, if the overlay has seen it.
    fn child(&self, dir: u64, name: &str) -> Option<u64> {
        let id = *self.children.get(&dir)?.get(name)?;
        self.get(id).is_ok().then_some(id)
    }

    /// The path of `id` from the root, names joined by `/` (empty for the root).
    fn path(&self, id: u64) -> Result<String> {
        let mut names = Vec::new();
        let mut at = id;
        while at != self.root {
            // Each step goes to a parent made before the child or moved above it, so a chain
            // longer than the entries is a bug, not a loop to follow.
            if names.len() > self.entries.len() {
                return Err(Error::NotFound { node: id });
            }
            let e = self.get(at)?;
            names.push(e.name.as_str());
            at = e.parent;
        }
        names.reverse();
        Ok(names.join("/"))
    }

    fn push(&mut self, entry: Entry) -> u64 {
        let (parent, name) = (entry.parent, entry.name.clone());
        self.entries.push(entry);
        // The new entry's index is at least 1 (the root is index 0).
        let index = self.entries.len().saturating_sub(1) as u64;
        let id = self.first.saturating_add(index);
        self.children.entry(parent).or_default().insert(name, id);
        id
    }

    /// The id of the image's entry `name` in `dir`, made on first sight.
    fn intern(&mut self, dir: u64, e: &DirEntry<'_>) -> u64 {
        if let Some(id) = self.child(dir, e.name) {
            return id;
        }
        self.push(Entry {
            parent: dir,
            name: e.name.to_owned(),
            item: Item::Base(e.node),
            kind: e.kind,
            size: e.size,
            modified: e.modified,
            listed: true,
            alive: true,
        })
    }

    /// Takes `id` out of its folder's view.
    fn detach(&mut self, id: u64) -> Result<()> {
        let (parent, name, listed) = {
            let e = self.get(id)?;
            (e.parent, e.name.clone(), e.listed)
        };
        if let Some(kids) = self.children.get_mut(&parent) {
            kids.remove(&name);
        }
        let view = self.views.entry(parent).or_default();
        if listed {
            view.hidden.insert(name);
        } else {
            view.added.retain(|&a| a != id);
        }
        Ok(())
    }

    /// Puts `id` into `parent` under `name`.
    fn attach(&mut self, id: u64, parent: u64, name: &str) -> Result<()> {
        let e = self.get_mut(id)?;
        e.parent = parent;
        e.name = name.to_owned();
        e.listed = false;
        self.children
            .entry(parent)
            .or_default()
            .insert(name.to_owned(), id);
        self.views.entry(parent).or_default().added.push(id);
        Ok(())
    }
}

fn now() -> Timestamp {
    Timestamp::from_system_time(std::time::SystemTime::now())
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A SquashFS or cramfs image with the changes recorded since Enable writing shown over it.
pub struct PendingFs {
    base: Arc<dyn FileSystem>,
    format: RebuildFormat,
    state: Arc<Mutex<State>>,
    /// Apply is building the new image from the recorded list: nothing more is recorded.
    applying: AtomicBool,
}

impl PendingFs {
    /// The overlay over `base`, a mount of an image of `format`, with nothing recorded.
    pub fn new(base: Arc<dyn FileSystem>, format: RebuildFormat) -> Self {
        let state = Arc::new(Mutex::new(State::new(base.root())));
        Self {
            base,
            format,
            state,
            applying: AtomicBool::new(false),
        }
    }

    /// Marks Apply as running (true) or done (false). While it runs every change is refused,
    /// so nothing is recorded that the image being built would leave out.
    pub fn set_applying(&self, applying: bool) {
        self.applying.store(applying, Ordering::Release);
    }

    /// The format the image is rebuilt as.
    #[must_use]
    pub fn format(&self) -> RebuildFormat {
        self.format
    }

    /// The number of recorded changes, for the pending-changes bar.
    #[must_use]
    pub fn pending(&self) -> usize {
        lock(&self.state).changes.len()
    }

    /// A copy of the recorded changes, oldest first.
    #[must_use]
    pub fn changes(&self) -> ChangeList {
        lock(&self.state).changes.clone()
    }

    /// Takes the recorded changes for Apply and shows the image as it was again.
    #[must_use]
    pub fn take_changes(&self) -> ChangeList {
        let mut state = lock(&self.state);
        // Every id but the root's dies and none is given out again, so an id the explorer
        // still holds (a selection, a listing in flight) finds nothing rather than another item.
        for e in state.entries.iter_mut().skip(1) {
            e.alive = false;
        }
        state.children.clear();
        state.views.clear();
        std::mem::take(&mut state.changes)
    }

    /// Forgets every recorded change (the bar's Discard).
    pub fn discard(&self) {
        let _ = self.take_changes();
    }

    /// Refuses `name` in `dir` when the format cannot hold it or the folder shows it already.
    fn check_new(&self, dir: u64, name: &str) -> Result<()> {
        self.format.check_name(name)?;
        lock(&self.state).dir(dir)?;
        if self.lookup(NodeId(dir), name)?.is_some() {
            return Err(Error::AlreadyExists {
                name: name.to_owned(),
            });
        }
        Ok(())
    }

    /// The reopenable source the caller named with [`with_source`]; an empty file needs none.
    fn source_for(&self, len: u64) -> Result<Source> {
        match take_hint() {
            Some(s) => Ok(s),
            None if len == 0 => Ok(Source::Bytes(Arc::from(&[][..]))),
            None => Err(Error::Unsupported(
                format!(
                    "a {} image keeps changes until Apply; this copy names no source it can read again",
                    self.format.name()
                )
                .into(),
            )),
        }
    }

    /// The mode a file keeps when it is overwritten or copied.
    fn mode_of(&self, id: u64) -> Result<u16> {
        let item = lock(&self.state).get(id)?.item.clone();
        Ok(match item {
            Item::File { mode, .. } => mode,
            Item::Base(n) => self
                .base
                .metadata(n)?
                .owner
                .map_or(0o644, |o| o.mode & 0o7777),
            Item::Dir => 0o755,
        })
    }

    fn record(&self, state: &mut State, change: Change) -> Result<()> {
        if self.applying.load(Ordering::Acquire) {
            return Err(Error::ReadOnly {
                reason: "the image's changes are being applied".into(),
            });
        }
        state.changes.record(self.format, change)
    }

    /// True when the folder shows nothing.
    fn is_empty_dir(&self, id: u64) -> Result<bool> {
        let mut stream = self.read_dir(NodeId(id))?;
        let mut batch = DirBatch::new();
        // A batch can come back empty with more to come (the image's first entries were
        // removed or moved away), so list until an entry shows or the folder ends.
        loop {
            let progress = stream.next_batch(&mut batch, 64)?;
            if !batch.is_empty() {
                return Ok(false);
            }
            if progress == DirProgress::Done {
                return Ok(true);
            }
        }
    }
}

impl FileSystem for PendingFs {
    fn info(&self) -> VolumeInfo {
        self.base.info()
    }

    fn volume_uuid(&self) -> Option<atlas_fs_core::fs::VolumeUuid> {
        self.base.volume_uuid()
    }

    fn health(&self) -> atlas_fs_core::fs::VolumeHealth {
        self.base.health()
    }

    fn capabilities(&self) -> Option<&'static atlas_fs_core::capability::Capabilities> {
        self.base.capabilities()
    }

    /// The image's own count for a name the overlay has not touched; a name it created or
    /// replaced has no count yet (the trait's `None`).
    fn link_count(&self, node: NodeId) -> Result<Option<u32>> {
        let item = lock(&self.state).get(node.0)?.item.clone();
        match item {
            Item::Base(n) => self.base.link_count(n),
            Item::Dir | Item::File { .. } => Ok(None),
        }
    }

    fn root(&self) -> NodeId {
        self.base.root()
    }

    fn metadata(&self, node: NodeId) -> Result<Metadata> {
        let (item, kind, size, modified) = {
            let state = lock(&self.state);
            let e = state.get(node.0)?;
            (e.item.clone(), e.kind, e.size, e.modified)
        };
        let mode = match item {
            Item::Base(n) => {
                let mut meta = self.base.metadata(n)?;
                meta.node = node;
                return Ok(meta);
            }
            Item::Dir => 0o755,
            Item::File { mode, .. } => mode,
        };
        Ok(Metadata {
            node,
            kind,
            size,
            resource_size: None,
            created: None,
            modified,
            accessed: None,
            flags: EntryFlags::EMPTY,
            link_target: None,
            finder_codes: None,
            owner: Some(Owner {
                user: 0,
                group: 0,
                mode,
            }),
            attributes: None,
            finder_info: None,
        })
    }

    fn lookup(&self, dir: NodeId, name: &str) -> Result<Option<NodeId>> {
        let base_dir = {
            let state = lock(&self.state);
            let d = state.dir(dir.0)?;
            if let Some(id) = state.child(dir.0, name) {
                return Ok(Some(NodeId(id)));
            }
            if state.is_hidden(dir.0, name) {
                return Ok(None);
            }
            match d.item {
                Item::Base(n) => n,
                _ => return Ok(None),
            }
        };
        let Some(found) = self.base.lookup(base_dir, name)? else {
            return Ok(None);
        };
        let meta = self.base.metadata(found)?;
        let mut state = lock(&self.state);
        if state.is_hidden(dir.0, name) {
            return Ok(None);
        }
        let entry = DirEntry {
            node: found,
            name,
            kind: meta.kind,
            size: meta.size,
            resource_size: None,
            modified: meta.modified,
            flags: meta.flags,
        };
        Ok(Some(NodeId(state.intern(dir.0, &entry))))
    }

    fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
        let (base_dir, added) = {
            let state = lock(&self.state);
            let d = state.dir(dir.0)?;
            let base_dir = match d.item {
                Item::Base(n) => Some(n),
                _ => None,
            };
            let added = state
                .views
                .get(&dir.0)
                .map(|v| {
                    v.added
                        .iter()
                        .filter_map(|&id| {
                            let e = state.get(id).ok()?;
                            Some(Added {
                                id,
                                name: e.name.clone(),
                                kind: e.kind,
                                size: e.size,
                                modified: e.modified,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            (base_dir, added)
        };
        let base = base_dir.map(|n| self.base.read_dir(n)).transpose()?;
        Ok(Box::new(Listing {
            state: Arc::clone(&self.state),
            dir: dir.0,
            base,
            scratch: DirBatch::new(),
            added,
            next_added: 0,
        }))
    }

    fn open(&self, node: NodeId, stream: Stream) -> Result<Arc<dyn BlockSource>> {
        let item = lock(&self.state).get(node.0)?.item.clone();
        match item {
            Item::Base(n) => self.base.open(n, stream),
            Item::Dir => Err(Error::IsADirectory { node: node.0 }),
            Item::File { .. } if stream != Stream::Data => {
                Err(Error::NoSuchStream { node: node.0 })
            }
            Item::File {
                data_from: Some(n), ..
            } => self.base.open(n, Stream::Data),
            Item::File { source, .. } => source.open(),
        }
    }

    fn xattrs(&self, node: NodeId) -> Result<Vec<XattrInfo>> {
        match self.attrs_node(node)? {
            Some(n) => self.base.xattrs(n),
            None => Ok(Vec::new()),
        }
    }

    fn read_xattr(&self, node: NodeId, name: &str, max: usize) -> Result<Option<Vec<u8>>> {
        match self.attrs_node(node)? {
            Some(n) => self.base.read_xattr(n, name, max),
            None => Ok(None),
        }
    }

    fn writer(&self) -> Option<&dyn FileSystemWrite> {
        Some(self)
    }
}

impl PendingFs {
    /// The image's node whose attributes `node` shows (a new file or folder has none).
    fn attrs_node(&self, node: NodeId) -> Result<Option<NodeId>> {
        Ok(match lock(&self.state).get(node.0)?.item {
            Item::Base(n) => Some(n),
            Item::File { attrs_from, .. } => attrs_from,
            Item::Dir => None,
        })
    }
}

struct Added {
    id: u64,
    name: String,
    kind: NodeKind,
    size: Option<u64>,
    modified: Option<Timestamp>,
}

/// A folder's listing: the image's entries that are still there, then the ones added.
struct Listing {
    state: Arc<Mutex<State>>,
    dir: u64,
    base: Option<Box<dyn DirStream>>,
    scratch: DirBatch,
    added: Vec<Added>,
    next_added: usize,
}

impl DirStream for Listing {
    fn next_batch(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
        if max == 0 {
            return Ok(DirProgress::More);
        }
        if let Some(base) = &mut self.base {
            self.scratch.clear();
            let result = base.next_batch(&mut self.scratch, max);
            let mut state = lock(&self.state);
            for e in self.scratch.iter() {
                if state.is_hidden(self.dir, e.name) {
                    continue;
                }
                let id = state.intern(self.dir, &e);
                let shown = state.get(id).ok();
                let (size, modified) = match shown {
                    Some(s) if !matches!(s.item, Item::Base(_)) => (s.size, s.modified),
                    _ => (e.size, e.modified),
                };
                out.push(DirEntry {
                    node: NodeId(id),
                    size,
                    modified,
                    ..e
                });
            }
            drop(state);
            match result? {
                DirProgress::More => return Ok(DirProgress::More),
                DirProgress::Done => self.base = None,
            }
        }
        let end = self.next_added.saturating_add(max).min(self.added.len());
        for a in self.added.get(self.next_added..end).unwrap_or_default() {
            out.push(DirEntry {
                node: NodeId(a.id),
                name: &a.name,
                kind: a.kind,
                size: a.size,
                resource_size: None,
                modified: a.modified,
                flags: EntryFlags::EMPTY,
            });
        }
        self.next_added = end;
        Ok(if end >= self.added.len() {
            DirProgress::Done
        } else {
            DirProgress::More
        })
    }
}

impl FileSystemWrite for PendingFs {
    fn write_support(&self, node: NodeId) -> WriteSupport {
        let kind = match lock(&self.state).get(node.0) {
            Ok(e) => e.kind,
            Err(_) => return WriteSupport::none("this item is no longer there"),
        };
        let mut support = WriteSupport::all();
        if node.0 == self.base.root().0 {
            support.rename = Allowed::No("the root folder cannot be renamed".into());
            support.remove = Allowed::No("the root folder cannot be removed".into());
        }
        if kind == NodeKind::File {
            support.clone = Allowed::Yes;
        } else {
            support.overwrite = Allowed::No("only a file's data can be replaced".into());
        }
        if kind != NodeKind::Directory {
            support.create = Allowed::No("not a folder".into());
        }
        support
    }

    fn create_dir(&self, parent: NodeId, name: &str, _times: &NewTimes) -> Result<NodeId> {
        self.check_new(parent.0, name)?;
        let mut state = lock(&self.state);
        let change = Change::NewFolder {
            parent: state.path(parent.0)?,
            name: name.to_owned(),
        };
        self.record(&mut state, change)?;
        let id = state.push(Entry {
            parent: parent.0,
            name: name.to_owned(),
            item: Item::Dir,
            kind: NodeKind::Directory,
            size: None,
            modified: Some(now()),
            listed: false,
            alive: true,
        });
        state.views.entry(parent.0).or_default().added.push(id);
        Ok(NodeId(id))
    }

    fn create_file(
        &self,
        parent: NodeId,
        name: &str,
        _data: &mut dyn std::io::Read,
        len: u64,
        _times: &NewTimes,
        progress: &mut dyn FnMut(u64) -> ControlFlow<()>,
    ) -> Result<NodeId> {
        let source = self.source_for(len)?;
        self.check_new(parent.0, name)?;
        let size = source.len()?.unwrap_or(len);
        if progress(size).is_break() {
            return Err(Error::Cancelled);
        }
        let mode = 0o644;
        let mut state = lock(&self.state);
        let change = Change::AddFile {
            parent: state.path(parent.0)?,
            name: name.to_owned(),
            mode,
            source: source.clone(),
        };
        self.record(&mut state, change)?;
        let id = state.push(Entry {
            parent: parent.0,
            name: name.to_owned(),
            item: Item::File {
                source,
                data_from: None,
                attrs_from: None,
                mode,
            },
            kind: NodeKind::File,
            size: Some(size),
            modified: Some(now()),
            listed: false,
            alive: true,
        });
        state.views.entry(parent.0).or_default().added.push(id);
        Ok(NodeId(id))
    }

    fn overwrite(
        &self,
        node: NodeId,
        _data: &mut dyn std::io::Read,
        len: u64,
        _times: &NewTimes,
        progress: &mut dyn FnMut(u64) -> ControlFlow<()>,
    ) -> Result<()> {
        let source = self.source_for(len)?;
        if lock(&self.state).get(node.0)?.kind != NodeKind::File {
            return Err(Error::IsADirectory { node: node.0 });
        }
        let mode = self.mode_of(node.0)?;
        let size = source.len()?.unwrap_or(len);
        if progress(size).is_break() {
            return Err(Error::Cancelled);
        }
        let mut state = lock(&self.state);
        let change = Change::Overwrite {
            path: state.path(node.0)?,
            source: source.clone(),
        };
        self.record(&mut state, change)?;
        let e = state.get_mut(node.0)?;
        let attrs_from = match e.item {
            Item::Base(n) => Some(n),
            Item::File { attrs_from, .. } => attrs_from,
            Item::Dir => None,
        };
        e.item = Item::File {
            source,
            data_from: None,
            attrs_from,
            mode,
        };
        e.size = Some(size);
        e.modified = Some(now());
        Ok(())
    }

    fn rename(&self, node: NodeId, new_parent: NodeId, new_name: &str) -> Result<()> {
        if node.0 == self.base.root().0 {
            return Err(Error::unsupported("renaming the root folder"));
        }
        let (old_parent, old_name) = {
            let state = lock(&self.state);
            let e = state.get(node.0)?;
            state.dir(new_parent.0)?;
            // A folder cannot go into itself or into a folder inside it.
            let mut at = new_parent.0;
            let mut steps = 0usize;
            while at != 0 {
                if at == node.0 {
                    return Err(Error::unsupported("moving a folder into itself"));
                }
                steps = steps.saturating_add(1);
                if steps > state.entries.len() {
                    break;
                }
                at = state.get(at).map_or(0, |p| p.parent);
            }
            (e.parent, e.name.clone())
        };
        if old_parent == new_parent.0 && old_name == new_name {
            return Ok(());
        }
        self.format.check_name(new_name)?;
        if self.lookup(new_parent, new_name)?.is_some() {
            return Err(Error::AlreadyExists {
                name: new_name.to_owned(),
            });
        }
        let renamed_first =
            old_name != new_name && self.lookup(NodeId(old_parent), new_name)?.is_none();
        let moved_clashes =
            old_parent != new_parent.0 && self.lookup(new_parent, &old_name)?.is_some();
        let mut state = lock(&self.state);
        let path = state.path(node.0)?;
        let to_parent = state.path(new_parent.0)?;
        let parent_path = state.path(old_parent)?;
        let join = |dir: &str, name: &str| {
            if dir.is_empty() {
                name.to_owned()
            } else {
                format!("{dir}/{name}")
            }
        };
        let mut changes = Vec::new();
        if old_parent == new_parent.0 {
            changes.push(Change::Rename {
                path,
                new_name: new_name.to_owned(),
            });
        } else if old_name == new_name {
            changes.push(Change::Move { path, to_parent });
        } else if renamed_first {
            changes.push(Change::Rename {
                path,
                new_name: new_name.to_owned(),
            });
            changes.push(Change::Move {
                path: join(&parent_path, new_name),
                to_parent,
            });
        } else if !moved_clashes {
            changes.push(Change::Move {
                path,
                to_parent: to_parent.clone(),
            });
            changes.push(Change::Rename {
                path: join(&to_parent, &old_name),
                new_name: new_name.to_owned(),
            });
        } else {
            return Err(Error::AlreadyExists {
                name: new_name.to_owned(),
            });
        }
        // Checked as a pair so that a refusal records neither half.
        let mut trial = state.changes.clone();
        for c in &changes {
            trial.record(self.format, c.clone())?;
        }
        state.changes = trial;
        state.detach(node.0)?;
        state.attach(node.0, new_parent.0, new_name)?;
        Ok(())
    }

    fn remove(&self, node: NodeId) -> Result<()> {
        if node.0 == self.base.root().0 {
            return Err(Error::unsupported("removing the root folder"));
        }
        let kind = lock(&self.state).get(node.0)?.kind;
        if kind == NodeKind::Directory && !self.is_empty_dir(node.0)? {
            return Err(Error::NotEmpty);
        }
        let mut state = lock(&self.state);
        let change = Change::Remove {
            path: state.path(node.0)?,
        };
        self.record(&mut state, change)?;
        state.detach(node.0)?;
        state.get_mut(node.0)?.alive = false;
        Ok(())
    }

    fn check_name(&self, parent: NodeId, name: &str) -> Result<()> {
        self.check_new(parent.0, name)
    }

    fn clone_file(&self, node: NodeId, new_parent: NodeId, name: &str) -> Result<NodeId> {
        let (item, kind, size) = {
            let state = lock(&self.state);
            let e = state.get(node.0)?;
            (e.item.clone(), e.kind, e.size)
        };
        if kind != NodeKind::File {
            return Err(Error::unsupported("copying anything but a file this way"));
        }
        self.check_new(new_parent.0, name)?;
        let mode = self.mode_of(node.0)?;
        let mut state = lock(&self.state);
        // The overlay reads the copy from where the original's bytes are; the list names the
        // original by its path now, which the in-order replay at Apply finds with these bytes.
        let (source, data_from, attrs_from) = match item {
            Item::Base(n) => (Source::Image(state.path(node.0)?), Some(n), None),
            Item::File {
                source, data_from, ..
            } => (source, data_from, None),
            Item::Dir => return Err(Error::IsADirectory { node: node.0 }),
        };
        let change = Change::AddFile {
            parent: state.path(new_parent.0)?,
            name: name.to_owned(),
            mode,
            source: Source::Image(state.path(node.0)?),
        };
        self.record(&mut state, change)?;
        let id = state.push(Entry {
            parent: new_parent.0,
            name: name.to_owned(),
            item: Item::File {
                source,
                data_from,
                attrs_from,
                mode,
            },
            kind: NodeKind::File,
            size,
            modified: Some(now()),
            listed: false,
            alive: true,
        });
        state.views.entry(new_parent.0).or_default().added.push(id);
        Ok(NodeId(id))
    }

    /// Refuses while changes are recorded: they reach the image only through Apply, and
    /// closing would lose them (Turn writing off and eject say so and stay as they are).
    fn close(&self) -> Result<()> {
        match self.pending() {
            0 => Ok(()),
            n => Err(Error::ReadOnly {
                reason: format!(
                    "{n} change{} to this {} image {} not applied yet: apply or discard {} first",
                    if n == 1 { "" } else { "s" },
                    self.format.name(),
                    if n == 1 { "is" } else { "are" },
                    if n == 1 { "it" } else { "them" },
                )
                .into(),
            }),
        }
    }
}
