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

//! The in-memory tree of an archive, built from its flat entry list.
//!
//! Every path from the archive is hostile: it is split on `/` and `\`, loses
//! empty, `.` and `..` components and any drive prefix, and each component
//! goes through [`names::sanitize`] with the Windows rules (the strictest
//! the module has). Names that collide (compared case-insensitively) are made
//! unique with [`NameSet`]. Missing parent folders are created.

use std::collections::HashMap;

use super::Limits;
use crate::error::{CorruptKind, Corruption, Location, Result};
use crate::extract::HostRules;
use crate::extract::names::{self, NameSet};
use crate::fs::{NodeKind, Owner, Timestamp};

/// `Node::rec` of a node that has no content record (folders, links).
pub(crate) const NO_REC: u32 = u32::MAX;

pub(crate) struct Node {
    pub parent: u32,
    pub name: Box<str>,
    pub kind: NodeKind,
    pub size: Option<u64>,
    pub modified: Option<Timestamp>,
    pub owner: Option<Owner>,
    /// Target text of a symbolic or hard link. Never resolved.
    pub link: Option<Box<str>>,
    /// Index of the content record in the archive's record table.
    pub rec: u32,
    pub children: Vec<u32>,
}

/// One entry as the format readers hand it over.
pub(crate) struct EntryInfo<'a> {
    pub path: &'a str,
    pub kind: NodeKind,
    pub size: Option<u64>,
    pub modified: Option<Timestamp>,
    pub owner: Option<Owner>,
    pub link: Option<String>,
    pub rec: u32,
}

pub(crate) struct Index {
    nodes: Vec<Node>,
    by_name: HashMap<(u32, Box<str>), u32>,
    pub(crate) total_declared: u64,
}

impl Index {
    pub(crate) fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(usize::try_from(id).ok()?)
    }

    /// Case-insensitive child lookup (names are unique under case folding).
    pub(crate) fn lookup(&self, dir: u32, name: &str) -> Option<u32> {
        self.by_name
            .get(&(dir, fold(name).into_boxed_str()))
            .copied()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| Some((u32::try_from(i).ok()?, n)))
    }
}

/// Same folding as `NameSet` uses.
fn fold(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

fn limit(what: &'static str, limit: u64) -> crate::error::Error {
    Corruption::new(
        "archive",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

pub(crate) struct IndexBuilder {
    nodes: Vec<Node>,
    by_name: HashMap<(u32, Box<str>), u32>,
    /// A set exists for a folder once a name in it has collided.
    sets: HashMap<u32, NameSet>,
    limits: Limits,
    total_declared: u64,
}

impl IndexBuilder {
    pub(crate) fn new(limits: Limits) -> Self {
        let root = Node {
            parent: 0,
            name: "".into(),
            kind: NodeKind::Directory,
            size: None,
            modified: None,
            owner: None,
            link: None,
            rec: NO_REC,
            children: Vec::new(),
        };
        Self {
            nodes: vec![root],
            by_name: HashMap::new(),
            sets: HashMap::new(),
            limits,
            total_declared: 0,
        }
    }

    /// The cleaned components of `path`, or an error past the depth or name caps.
    fn components(&self, path: &str) -> Result<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        for raw in path.split(['/', '\\']) {
            let mut part = raw;
            if out.is_empty() {
                // A drive prefix: `C:` alone, or `C:name`.
                let bytes = part.as_bytes();
                if bytes.len() >= 2
                    && bytes.first().is_some_and(u8::is_ascii_alphabetic)
                    && bytes.get(1) == Some(&b':')
                {
                    part = part.get(2..).unwrap_or("");
                }
            }
            if part.is_empty() || part == "." || part == ".." {
                continue;
            }
            if part.len() > self.limits.max_name_bytes {
                return Err(limit(
                    "bytes in an entry name",
                    u64::try_from(self.limits.max_name_bytes).unwrap_or(u64::MAX),
                ));
            }
            if out.len() >= self.limits.max_depth {
                return Err(limit(
                    "path components in an entry",
                    u64::try_from(self.limits.max_depth).unwrap_or(u64::MAX),
                ));
            }
            out.push(names::sanitize(part, HostRules::Windows).into_owned());
        }
        Ok(out)
    }

    fn existing(&self, parent: u32, name: &str) -> Option<u32> {
        self.by_name
            .get(&(parent, fold(name).into_boxed_str()))
            .copied()
    }

    fn node_ref(&self, id: u32) -> Option<&Node> {
        self.nodes.get(usize::try_from(id).ok()?)
    }

    /// A free name in `parent` for `name`, recorded as taken.
    fn free_name(&mut self, parent: u32, name: &str) -> String {
        if !self.sets.contains_key(&parent) {
            if self.existing(parent, name).is_none() {
                return name.to_owned();
            }
            // First collision in this folder: seed the set with what is there.
            let mut set = NameSet::new();
            if let Some(node) = self.node_ref(parent) {
                for &child in &node.children {
                    if let Some(c) = self.node_ref(child) {
                        set.claim(&c.name);
                    }
                }
            }
            self.sets.insert(parent, set);
        }
        match self.sets.get_mut(&parent) {
            Some(set) => set.unique(name, HostRules::Windows),
            None => name.to_owned(),
        }
    }

    fn create(&mut self, parent: u32, name: &str, mut node: Node) -> Result<u32> {
        if u64::try_from(self.nodes.len()).unwrap_or(u64::MAX) >= self.limits.max_entries {
            return Err(limit("entries in the archive", self.limits.max_entries));
        }
        let id = u32::try_from(self.nodes.len())
            .map_err(|_| limit("entries in the archive", u64::from(u32::MAX)))?;
        let unique = self.free_name(parent, name);
        // Keep a set (when one exists) in step with names added without a collision.
        node.name = unique.as_str().into();
        node.parent = parent;
        self.by_name
            .insert((parent, fold(&unique).into_boxed_str()), id);
        self.nodes.push(node);
        if let Some(p) = usize::try_from(parent)
            .ok()
            .and_then(|i| self.nodes.get_mut(i))
        {
            p.children.push(id);
        }
        Ok(id)
    }

    fn blank(kind: NodeKind) -> Node {
        Node {
            parent: 0,
            name: "".into(),
            kind,
            size: None,
            modified: None,
            owner: None,
            link: None,
            rec: NO_REC,
            children: Vec::new(),
        }
    }

    /// Adds one entry. `Ok(None)` when its path cleans to nothing (`./`,
    /// `../`): such an entry is dropped.
    pub(crate) fn add(&mut self, entry: EntryInfo<'_>) -> Result<Option<u32>> {
        let comps = self.components(entry.path)?;
        let Some((last, dirs)) = comps.split_last() else {
            return Ok(None);
        };
        let mut parent = 0u32;
        for comp in dirs {
            let reuse = self.existing(parent, comp).filter(|&id| {
                self.node_ref(id)
                    .is_some_and(|n| n.kind == NodeKind::Directory)
            });
            parent = match reuse {
                Some(id) => id,
                None => self.create(parent, comp, Self::blank(NodeKind::Directory))?,
            };
        }
        let reuse_dir = (entry.kind == NodeKind::Directory)
            .then(|| {
                self.existing(parent, last).filter(|&id| {
                    self.node_ref(id)
                        .is_some_and(|n| n.kind == NodeKind::Directory)
                })
            })
            .flatten();
        let id = match reuse_dir {
            Some(id) => id,
            None => self.create(parent, last, Self::blank(entry.kind))?,
        };
        if let Some(node) = usize::try_from(id).ok().and_then(|i| self.nodes.get_mut(i)) {
            if node.modified.is_none() {
                node.modified = entry.modified;
            }
            if node.owner.is_none() {
                node.owner = entry.owner;
            }
            if entry.kind != NodeKind::Directory {
                node.size = entry.size;
                node.link = entry.link.map(String::into_boxed_str);
                node.rec = entry.rec;
            }
        }
        if let Some(size) = entry.size
            && entry.kind == NodeKind::File
        {
            self.total_declared = self.total_declared.saturating_add(size);
        }
        Ok(Some(id))
    }

    /// Finishes the tree after checking the total declared size against
    /// `max(min_total_declared, bomb_ratio * archive_len)`.
    pub(crate) fn finish(self, archive_len: u64) -> Result<Index> {
        let cap = self
            .limits
            .min_total_declared
            .max(self.limits.bomb_ratio.saturating_mul(archive_len));
        if self.total_declared > cap {
            return Err(limit("total declared uncompressed size", cap));
        }
        Ok(Index {
            nodes: self.nodes,
            by_name: self.by_name,
            total_declared: self.total_declared,
        })
    }
}
