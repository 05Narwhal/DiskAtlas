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

//! The service's shared state: one [`VolumeState`] per indexed volume, and a
//! bounded log of the changes it has applied, so a client holding a recent
//! USN can catch up without a new snapshot.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, PoisonError, RwLock};

use disk_atlas_lib::usn::UsnTree;
use disk_atlas_lib::usn::wire::{VolumeInfo, WireRecord};

/// `Error` reply code: the client's `Hello` version is not ours, or no `Hello` came first.
pub const ERR_VERSION: u16 = 1;
/// `Error` reply code: the volume is not indexed.
pub const ERR_NO_VOLUME: u16 = 2;
/// `Error` reply code: the service cannot answer from that position; take a `Snapshot`.
pub const ERR_NEED_SNAPSHOT: u16 = 3;
/// `Error` reply code: the reply could not be built.
pub const ERR_INTERNAL: u16 = 4;

/// Most records the change log keeps per volume; older batches are dropped.
pub const MAX_LOG_RECORDS: usize = 1 << 20;

/// Changes applied by one poll: where in the journal they start, and their records.
#[derive(Debug)]
struct Batch {
    from: i64,
    records: Vec<WireRecord>,
}

/// One volume's tree and journal position. Changed only under the write lock.
#[derive(Debug)]
pub struct VolumeState {
    /// The root folder's reference number (for `UsnTree::scan`).
    pub root_frn: u128,
    /// The journal the tree follows.
    pub journal_id: u64,
    /// The USN the tree is current to.
    pub next_usn: i64,
    /// The volume's entries.
    pub tree: UsnTree,
    log: VecDeque<Batch>,
    log_records: usize,
}

impl VolumeState {
    /// A state for a freshly enumerated tree that is current to `next_usn`.
    pub fn new(root_frn: u128, journal_id: u64, next_usn: i64, tree: UsnTree) -> Self {
        Self {
            root_frn,
            journal_id,
            next_usn,
            tree,
            log: VecDeque::new(),
            log_records: 0,
        }
    }

    /// Records that the tree now includes the journal up to `to`, with the
    /// changes that took it there. An empty batch that does not advance is dropped.
    pub fn push_batch(&mut self, to: i64, records: Vec<WireRecord>) {
        if to <= self.next_usn && records.is_empty() {
            return;
        }
        self.log_records = self.log_records.saturating_add(records.len());
        self.log.push_back(Batch {
            from: self.next_usn,
            records,
        });
        self.next_usn = to.max(self.next_usn);
        while self.log_records > MAX_LOG_RECORDS && self.log.len() > 1 {
            if let Some(old) = self.log.pop_front() {
                self.log_records = self.log_records.saturating_sub(old.records.len());
            }
        }
    }

    /// The changes after `since_usn` of journal `journal_id`, or `None` when
    /// the log cannot answer: another journal, or a position that is not one
    /// the log starts a batch at (older than the log, or never a boundary).
    pub fn changes_since(
        &self,
        journal_id: u64,
        since_usn: i64,
    ) -> Option<impl Iterator<Item = &WireRecord>> {
        if journal_id != self.journal_id {
            return None;
        }
        let skip = if since_usn == self.next_usn {
            self.log.len()
        } else {
            self.log.iter().position(|b| b.from == since_usn)?
        };
        Some(self.log.iter().skip(skip).flat_map(|b| b.records.iter()))
    }
}

/// The volumes being served.
#[derive(Debug, Default)]
pub struct Service {
    volumes: RwLock<BTreeMap<char, Arc<RwLock<VolumeState>>>>,
}

impl Service {
    /// An empty service.
    pub fn new() -> Self {
        Self::default()
    }

    /// Publishes (or replaces) a volume.
    pub fn set(&self, drive: char, state: VolumeState) {
        self.volumes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(drive, Arc::new(RwLock::new(state)));
    }

    /// Stops serving a volume.
    pub fn remove(&self, drive: char) {
        self.volumes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&drive);
    }

    /// The volume's state, when it is served.
    pub fn get(&self, drive: char) -> Option<Arc<RwLock<VolumeState>>> {
        self.volumes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&drive)
            .cloned()
    }

    /// The served volumes with their journal positions.
    pub fn list(&self) -> Vec<VolumeInfo> {
        let all: Vec<_> = self
            .volumes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(d, v)| (*d, Arc::clone(v)))
            .collect();
        all.into_iter()
            .map(|(drive, v)| {
                let st = v.read().unwrap_or_else(PoisonError::into_inner);
                VolumeInfo {
                    drive,
                    journal_id: st.journal_id,
                    next_usn: st.next_usn,
                }
            })
            .collect()
    }
}
