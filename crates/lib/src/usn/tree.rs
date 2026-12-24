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

//! The volume as file reference number -> (parent, name, kind).
//!
//! Names live in one arena string; a slot holds its offset and length, so a
//! million entries cost no per-name allocation. A renamed entry leaves its
//! old bytes behind; the arena is compacted when over half of it is dead.

use std::collections::HashMap;
use std::ops::ControlFlow;

use super::wire::WireRecord;
use super::{MAX_ENTRIES, MAX_NAME_UNITS, Record, UsnError};
use crate::fs::native::FIRST_SCAN_ID;
use crate::fs::{EntryFlags, NodeId, NodeKind, ScanEntry, ScanSummary};

/// The node id [`UsnTree::scan`] reports as the parent of the root's children.
pub const SCAN_ROOT: NodeId = NodeId(1);

/// NTFS keeps its metafiles (`$MFT`, `$LogFile`, `$Extend` …) in the first
/// records and reserves the rest up to 24; the root folder is record 5.
const FIRST_USER_RECORD: u128 = 24;

/// The MFT record number of a file reference (its low 48 bits).
const RECORD_MASK: u128 = (1 << 48) - 1;

/// `FILE_ATTRIBUTE_HIDDEN`.
const ATTR_HIDDEN: u32 = 0x2;

/// Dead arena bytes below which compaction is not worth its pass.
const COMPACT_MIN: usize = 1 << 20;

#[derive(Debug, Clone, Copy)]
struct Slot {
    frn: u128,
    parent: u128,
    start: u32,
    len: u16,
    dir: bool,
    hidden: bool,
    live: bool,
}

/// One entry of [`UsnTree::walk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeEntry<'a> {
    /// File reference number.
    pub frn: u128,
    /// The folder's reference number.
    pub parent: u128,
    /// File name.
    pub name: &'a str,
    /// A folder.
    pub dir: bool,
    /// `FILE_ATTRIBUTE_HIDDEN` was set.
    pub hidden: bool,
}

/// The tree. Not thread-safe by itself (`&mut` to change); wrap it for sharing.
#[derive(Debug)]
pub struct UsnTree {
    map: HashMap<u128, u32>,
    slots: Vec<Slot>,
    free: Vec<u32>,
    names: String,
    dead: usize,
    limit: usize,
    scratch: String,
}

impl Default for UsnTree {
    fn default() -> Self {
        Self::new()
    }
}

impl UsnTree {
    /// An empty tree capped at the search index's entry limit.
    pub fn new() -> Self {
        Self::with_limit(MAX_ENTRIES)
    }

    /// An empty tree holding at most `limit` entries.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            map: HashMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
            names: String::new(),
            dead: 0,
            limit,
            scratch: String::new(),
        }
    }

    /// Entries held.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// True when the tree holds nothing.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Adds or replaces an entry from an enumeration record.
    pub fn insert(&mut self, rec: &Record<'_>) -> Result<(), UsnError> {
        let mut name = std::mem::take(&mut self.scratch);
        rec.write_name(&mut name);
        let hidden = rec.attributes & ATTR_HIDDEN != 0;
        let r = self.put(rec.frn, rec.parent, &name, rec.is_dir(), hidden);
        self.scratch = name;
        r
    }

    /// Applies a journal record: a delete removes the entry, the old half of
    /// a rename is ignored, anything else adds or updates (so renames and
    /// moves take effect from the new-name record).
    pub fn apply(&mut self, rec: &Record<'_>) -> Result<(), UsnError> {
        if rec.is_delete() {
            self.remove(rec.frn);
            Ok(())
        } else if rec.is_rename_old() {
            Ok(())
        } else {
            self.insert(rec)
        }
    }

    /// Adds or replaces an entry. The name must be 1 to 255 UTF-16 units.
    pub fn upsert(
        &mut self,
        frn: u128,
        parent: u128,
        name: &str,
        dir: bool,
    ) -> Result<(), UsnError> {
        self.put(frn, parent, name, dir, false)
    }

    fn put(
        &mut self,
        frn: u128,
        parent: u128,
        name: &str,
        dir: bool,
        hidden: bool,
    ) -> Result<(), UsnError> {
        let units = name
            .encode_utf16()
            .take(MAX_NAME_UNITS.saturating_add(1))
            .count();
        if units == 0 || units > MAX_NAME_UNITS {
            return Err(UsnError::BadName);
        }
        let existing = self.map.get(&frn).copied();
        if existing.is_none() && self.map.len() >= self.limit {
            return Err(UsnError::TooManyEntries { limit: self.limit });
        }
        let too_many = UsnError::TooManyEntries { limit: self.limit };
        let start = u32::try_from(self.names.len())
            .map_err(|_| UsnError::TooManyEntries { limit: self.limit })?;
        let len = u16::try_from(name.len()).map_err(|_| UsnError::BadName)?;
        // The arena must stay addressable by `start + len` as a u32.
        u32::try_from(self.names.len().saturating_add(name.len())).map_err(|_| too_many)?;
        self.names.push_str(name);
        let slot = Slot {
            frn,
            parent,
            start,
            len,
            dir,
            hidden,
            live: true,
        };
        match existing.and_then(|i| self.slots.get_mut(usize::try_from(i).ok()?)) {
            Some(s) => {
                self.dead = self.dead.saturating_add(usize::from(s.len));
                *s = slot;
            }
            None => {
                let index = match self.free.pop() {
                    Some(i) => {
                        if let Some(s) = self.slots.get_mut(i as usize) {
                            *s = slot;
                        }
                        i
                    }
                    None => {
                        let i = u32::try_from(self.slots.len())
                            .map_err(|_| UsnError::TooManyEntries { limit: self.limit })?;
                        self.slots.push(slot);
                        i
                    }
                };
                self.map.insert(frn, index);
            }
        }
        self.maybe_compact();
        Ok(())
    }

    /// Removes an entry; true when it was there.
    pub fn remove(&mut self, frn: u128) -> bool {
        let Some(i) = self.map.remove(&frn) else {
            return false;
        };
        if let Some(s) = self.slots.get_mut(i as usize) {
            s.live = false;
            self.dead = self.dead.saturating_add(usize::from(s.len));
            self.free.push(i);
        }
        self.maybe_compact();
        true
    }

    /// The reference number of every folder held, in no order.
    pub fn folders(&self) -> impl Iterator<Item = u128> + '_ {
        self.slots.iter().filter(|s| s.live && s.dir).map(|s| s.frn)
    }

    /// The entry for `frn`: parent, name, is a folder.
    pub fn get(&self, frn: u128) -> Option<(u128, &str, bool)> {
        let s = self.slots.get(*self.map.get(&frn)? as usize)?;
        Some((s.parent, self.name_of(s), s.dir))
    }

    fn name_of(&self, s: &Slot) -> &str {
        let start = s.start as usize;
        let end = start.saturating_add(usize::from(s.len));
        self.names.get(start..end).unwrap_or("")
    }

    fn maybe_compact(&mut self) {
        if self.dead < COMPACT_MIN || self.dead < self.names.len() / 2 {
            return;
        }
        let mut arena = String::with_capacity(self.names.len().saturating_sub(self.dead));
        let names = std::mem::take(&mut self.names);
        for s in self.slots.iter_mut().filter(|s| s.live) {
            let start = s.start as usize;
            let end = start.saturating_add(usize::from(s.len));
            // The arena was bounded to u32 when it was filled, and shrinks here.
            s.start = u32::try_from(arena.len()).unwrap_or(u32::MAX);
            arena.push_str(names.get(start..end).unwrap_or(""));
        }
        self.names = arena;
        self.dead = 0;
    }

    /// Reports every entry reachable from `root_frn`, a folder before what it
    /// holds, with scan-local ids from `FIRST_SCAN_ID` and the root's children
    /// listed under [`SCAN_ROOT`]. No entry carries a size or a date: USN records
    /// have none, and unknown is not 0.
    ///
    /// NTFS metafiles (records below 24 other than the root) are left out
    /// and not counted; `$Extend`'s children then fall out as orphans.
    /// Entries the walk never reaches (orphans, cycles, children of a file)
    /// are counted in `skipped`. Each entry is visited at most once, so the
    /// walk is bounded by the tree's size. Stops at `ControlFlow::Break`.
    pub fn scan(
        &self,
        root_frn: u128,
        visit: &mut dyn FnMut(ScanEntry<'_>) -> ControlFlow<()>,
    ) -> ScanSummary {
        let mut next_id = FIRST_SCAN_ID.0;
        self.walk_tagged(root_frn, SCAN_ROOT, &mut |s, parent| {
            let node = NodeId(next_id);
            let Some(n) = next_id.checked_add(1) else {
                return ControlFlow::Break(());
            };
            next_id = n;
            visit(ScanEntry {
                node,
                parent,
                name: self.name_of(s),
                kind: if s.dir {
                    NodeKind::Directory
                } else {
                    NodeKind::File
                },
                size: None,
                resource_size: None,
                modified: None,
                flags: if s.hidden {
                    EntryFlags::HIDDEN
                } else {
                    EntryFlags::EMPTY
                },
                finder_type: None,
            })?;
            ControlFlow::Continue(node)
        })
    }

    /// The same walk as [`scan`](Self::scan) (same order, same entries left
    /// out), reporting reference numbers: the root's children name
    /// `root_frn` as their parent. This is what a snapshot sends, so a
    /// receiver can keep a mirror that later journal records apply to.
    pub fn walk(
        &self,
        root_frn: u128,
        visit: &mut dyn FnMut(TreeEntry<'_>) -> ControlFlow<()>,
    ) -> ScanSummary {
        self.walk_tagged(root_frn, (), &mut |s, ()| {
            visit(TreeEntry {
                frn: s.frn,
                parent: s.parent,
                name: self.name_of(s),
                dir: s.dir,
                hidden: s.hidden,
            })
        })
    }

    /// Applies a record from the service: a deletion removes the entry,
    /// anything else adds or replaces it (with its hidden flag).
    pub fn apply_wire(&mut self, rec: &WireRecord) -> Result<(), UsnError> {
        if rec.deleted {
            self.remove(rec.frn);
            Ok(())
        } else {
            self.put(rec.frn, rec.parent, &rec.name, rec.dir, rec.hidden)
        }
    }

    /// The walk under `scan` and `walk`. `visit` gets each reachable slot and
    /// its parent's tag and returns the tag its children get (used only for
    /// folders), or `Break` to stop.
    fn walk_tagged<T: Copy>(
        &self,
        root_frn: u128,
        root_tag: T,
        visit: &mut dyn FnMut(&Slot, T) -> ControlFlow<(), T>,
    ) -> ScanSummary {
        let mut kids: Vec<(u128, u32)> = self
            .map
            .iter()
            .filter(|&(&frn, _)| frn != root_frn && frn & RECORD_MASK >= FIRST_USER_RECORD)
            .filter_map(|(_, &i)| Some((self.slots.get(i as usize)?.parent, i)))
            .collect();
        kids.sort_unstable();
        let candidates = kids.len();
        let mut emitted: usize = 0;
        let mut stack: Vec<(u128, T)> = vec![(root_frn, root_tag)];
        'walk: while let Some((frn, tag)) = stack.pop() {
            let lo = kids.partition_point(|&(p, _)| p < frn);
            let hi = kids.partition_point(|&(p, _)| p <= frn);
            for &(_, i) in kids.get(lo..hi).unwrap_or(&[]) {
                let Some(s) = self.slots.get(i as usize) else {
                    continue;
                };
                if emitted >= candidates {
                    break 'walk;
                }
                emitted = emitted.saturating_add(1);
                match visit(s, tag) {
                    ControlFlow::Break(()) => break 'walk,
                    ControlFlow::Continue(child) => {
                        if s.dir {
                            stack.push((s.frn, child));
                        }
                    }
                }
            }
        }
        ScanSummary {
            entries: u64::try_from(emitted).unwrap_or(u64::MAX),
            skipped: u64::try_from(candidates.saturating_sub(emitted)).unwrap_or(u64::MAX),
        }
    }
}
