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

//! The selection as a flat list of files and folders, for "virtual files".
//!
//! [`copy_out`](super::copy_out) writes a tree to the host. A drag or paste
//! into Explorer instead describes the tree up front (one descriptor per
//! file and folder) and pulls each file's bytes when the target asks.
//! [`flatten`] makes that description from the same rules `copy_out` uses:
//! links and special files are left out, hidden entries and housekeeping
//! items follow [`CopyOptions`], names are made legal and unique per folder,
//! and folders deeper than [`MAX_DEPTH`] are not entered. Nothing is read
//! from a file and nothing is written.
//!
//! Folders come before what is in them, and each folder's files before its
//! subfolders, so a target that creates folders as it meets them always has
//! the parent. Paths use `\`, the separator of a file group descriptor.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{CorruptKind, Corruption, Error, Location, Result};
use crate::fs::{
    DirBatch, DirProgress, FileSystem, MAX_EMPTY_BATCHES, NodeId, NodeKind, Timestamp,
};
use crate::mac::read_hidden_list;

use super::names::{NameSet, sanitize};
use super::{CopyOptions, Item, MAX_DEPTH, MAX_FOLDER_VISITS, left_out_by};

/// Most entries (files and folders) one flattened selection holds. A bigger
/// selection is not described; the caller falls back to staging.
pub const MAX_ENTRIES: usize = 100_000;

/// Longest relative path, in UTF-16 units, a descriptor can carry: its name
/// field is 260 units with the end mark.
pub const MAX_PATH_UNITS: usize = 259;

/// Entries asked of a folder listing per call.
const LIST_BATCH: usize = 1024;

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A file; its bytes are read from [`Entry::node`].
    File,
    /// A folder.
    Folder,
}

/// One file or folder of the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The entry's node on the volume.
    pub node: NodeId,
    /// Path from the selection's top, `\` separated, every part legal on the
    /// chosen host and unique within its folder.
    pub path: String,
    /// File or folder.
    pub kind: EntryKind,
    /// Bytes of the data fork; `0` for a folder.
    pub size: u64,
    /// Last modification, if the volume knows it.
    pub modified: Option<Timestamp>,
}

/// What [`flatten`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flattened {
    /// The entries, folders before what they hold.
    pub entries: Vec<Entry>,
    /// Sum of the files' sizes.
    pub bytes: u64,
    /// Entries left out on purpose (links, special files, hidden entries,
    /// housekeeping items, folders too deep), as `copy_out` would.
    pub skipped: u64,
    /// Entries a descriptor cannot carry or that could not be read: a path
    /// over [`MAX_PATH_UNITS`], a folder that failed to list, more than
    /// [`MAX_ENTRIES`], a loop. When this is not zero `entries` is not the
    /// whole selection and a caller that must not lose files stages instead. The walk
    /// stops soon after the first, so the count is a lower bound.
    pub unfit: u64,
    /// `cancel` was set; `entries` is partial.
    pub cancelled: bool,
}

/// Folder frames on the walk's explicit stack.
enum Frame {
    Enter {
        node: NodeId,
        /// The folder's path, `""` never (a top-level item is emitted
        /// before it is entered).
        path: String,
        depth: usize,
    },
    Leave(NodeId),
}

/// Describes `items` of `fs` as a flat list under `options` (see the module
/// docs). `options.rules` names the host the paths are legal for.
///
/// `Err` is only for a selected item whose own metadata cannot be read and
/// that is the only item; every other failure is counted in
/// [`Flattened::unfit`] and the walk goes on.
pub fn flatten(
    fs: &dyn FileSystem,
    items: &[Item],
    options: &CopyOptions,
    cancel: &AtomicBool,
) -> Result<Flattened> {
    let mut walk = Walk {
        fs,
        options,
        cancel,
        out: Flattened::default(),
        visits: HashMap::new(),
        on_path: HashSet::new(),
        root: fs.root(),
        hidden_names: None,
    };
    let mut top = NameSet::new();
    let mut first_error = None;
    for item in items {
        if walk.stop() {
            break;
        }
        if let Err(error) = walk.item(item, &mut top) {
            first_error.get_or_insert(error);
            walk.out.unfit = walk.out.unfit.saturating_add(1);
        }
    }
    match first_error {
        Some(error) if walk.out.entries.is_empty() && !walk.out.cancelled => Err(error),
        _ => Ok(walk.out),
    }
}

struct Walk<'a> {
    fs: &'a dyn FileSystem,
    options: &'a CopyOptions,
    cancel: &'a AtomicBool,
    out: Flattened,
    visits: HashMap<NodeId, u32>,
    on_path: HashSet<NodeId>,
    root: NodeId,
    hidden_names: Option<HashSet<String>>,
}

impl Walk<'_> {
    /// True once `cancel` is set or something has been found unfit: the result is unusable
    /// from then on, so the walk ends instead of listing the rest of the tree.
    fn stop(&mut self) -> bool {
        if self.cancel.load(Ordering::Relaxed) {
            self.out.cancelled = true;
        }
        self.out.cancelled || self.out.unfit > 0
    }

    /// Adds an entry; false (and `unfit`) past [`MAX_ENTRIES`].
    fn push(&mut self, entry: Entry) -> bool {
        if self.out.entries.len() >= MAX_ENTRIES {
            self.out.unfit = self.out.unfit.saturating_add(1);
            return false;
        }
        self.out.bytes = self.out.bytes.saturating_add(entry.size);
        self.out.entries.push(entry);
        true
    }

    fn skipped(&mut self) {
        self.out.skipped = self.out.skipped.saturating_add(1);
    }

    fn unfit(&mut self) {
        self.out.unfit = self.out.unfit.saturating_add(1);
    }

    /// `name` made legal, unique among `names`, and the path it gives under
    /// `parent`; `None` (counted `unfit`) when the path is too long.
    fn child_path(&mut self, parent: &str, names: &mut NameSet, name: &str) -> Option<String> {
        let legal = sanitize(name, self.options.rules);
        let chosen = names.unique(&legal, self.options.rules);
        let mut path =
            String::with_capacity(parent.len().saturating_add(chosen.len()).saturating_add(1));
        if !parent.is_empty() {
            path.push_str(parent);
            path.push('\\');
        }
        path.push_str(&chosen);
        if path.encode_utf16().count() > MAX_PATH_UNITS {
            self.unfit();
            return None;
        }
        Some(path)
    }

    /// One selected top-level item.
    fn item(&mut self, item: &Item, top: &mut NameSet) -> Result<()> {
        let meta = self.fs.metadata(item.node)?;
        match meta.kind {
            NodeKind::File => {
                if let Some(path) = self.child_path("", top, &item.name) {
                    self.push(Entry {
                        node: item.node,
                        path,
                        kind: EntryKind::File,
                        size: meta.size.unwrap_or(0),
                        modified: meta.modified,
                    });
                }
            }
            NodeKind::Directory => {
                let Some(path) = self.child_path("", top, &item.name) else {
                    return Ok(());
                };
                if !self.push(Entry {
                    node: item.node,
                    path: path.clone(),
                    kind: EntryKind::Folder,
                    size: 0,
                    modified: meta.modified,
                }) {
                    return Ok(());
                }
                self.tree(item.node, path);
            }
            NodeKind::Symlink | NodeKind::Other => self.skipped(),
        }
        Ok(())
    }

    /// The content of the folder `first` (already emitted), depth first.
    fn tree(&mut self, first: NodeId, first_path: String) {
        let mut stack = vec![Frame::Enter {
            node: first,
            path: first_path,
            depth: 1,
        }];
        let mut batch = DirBatch::new();
        while let Some(frame) = stack.pop() {
            let (node, folder, depth) = match frame {
                Frame::Leave(node) => {
                    self.on_path.remove(&node);
                    continue;
                }
                Frame::Enter { node, path, depth } => (node, path, depth),
            };
            if self.stop() {
                return;
            }
            self.on_path.insert(node);
            let at_root = node == self.root;
            if at_root && !self.options.hidden && self.hidden_names.is_none() {
                self.hidden_names = Some(read_hidden_list(self.fs).into_iter().collect());
            }
            batch.clear();
            if self.list(node, &mut batch).is_err() {
                self.unfit();
            }
            let mut names = NameSet::new();

            // Files first, then the folders, which are filled after this one.
            for entry in batch.iter() {
                if let Some(_why) =
                    left_out_by(self.options, self.hidden_names.as_ref(), &entry, at_root)
                {
                    self.skipped();
                    continue;
                }
                match entry.kind {
                    NodeKind::File => {
                        let Some(path) = self.child_path(&folder, &mut names, entry.name) else {
                            continue;
                        };
                        self.push(Entry {
                            node: entry.node,
                            path,
                            kind: EntryKind::File,
                            size: entry.size.unwrap_or(0),
                            modified: entry.modified,
                        });
                    }
                    NodeKind::Directory => {}
                    NodeKind::Symlink | NodeKind::Other => self.skipped(),
                }
            }
            let mut children = Vec::new();
            for entry in batch.iter() {
                if entry.kind != NodeKind::Directory
                    || left_out_by(self.options, self.hidden_names.as_ref(), &entry, at_root)
                        .is_some()
                {
                    continue;
                }
                if depth >= MAX_DEPTH {
                    self.skipped();
                    continue;
                }
                let visits = self.visits.entry(entry.node).or_insert(0);
                if self.on_path.contains(&entry.node) || *visits >= MAX_FOLDER_VISITS {
                    self.unfit();
                    continue;
                }
                *visits = visits.saturating_add(1);
                let Some(path) = self.child_path(&folder, &mut names, entry.name) else {
                    continue;
                };
                if !self.push(Entry {
                    node: entry.node,
                    path: path.clone(),
                    kind: EntryKind::Folder,
                    size: 0,
                    modified: entry.modified,
                }) {
                    continue;
                }
                children.push(Frame::Enter {
                    node: entry.node,
                    path,
                    depth: depth.saturating_add(1),
                });
            }
            stack.push(Frame::Leave(node));
            stack.extend(children.into_iter().rev());
        }
    }

    /// Lists `node` fully into `batch`; what was listed before a failure
    /// stays in `batch`.
    fn list(&self, node: NodeId, batch: &mut DirBatch) -> Result<()> {
        let mut stream = self.fs.read_dir(node)?;
        let mut empty_in_a_row: u32 = 0;
        loop {
            let before = batch.len();
            match stream.next_batch(batch, LIST_BATCH)? {
                DirProgress::Done => return Ok(()),
                DirProgress::More if batch.len() == before => {
                    empty_in_a_row = empty_in_a_row.saturating_add(1);
                    if empty_in_a_row >= MAX_EMPTY_BATCHES {
                        return Err(Error::from(Corruption::new(
                            "folder listing",
                            Location::Object(node.0),
                            CorruptKind::LimitExceeded {
                                what: "empty listing batches in a row",
                                limit: u64::from(MAX_EMPTY_BATCHES),
                            },
                        )));
                    }
                }
                DirProgress::More => empty_in_a_row = 0,
            }
        }
    }
}
