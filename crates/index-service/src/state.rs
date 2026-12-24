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

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, PoisonError, RwLock};

use disk_atlas_lib::usn::wire::{VolumeInfo, WireRecord};
use disk_atlas_lib::usn::{UsnError, UsnTree};

use crate::access::DirAcls;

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

/// A journal record as the engine read it (the old-name half of a rename is
/// left out).
#[derive(Debug, Clone)]
pub struct Change {
    /// The entry after the change.
    pub record: WireRecord,
    /// The entry's security descriptor changed.
    pub security: bool,
    /// The last handle on the entry was closed with this record.
    pub closed: bool,
}

/// A record in the log.
#[derive(Debug)]
pub struct Logged {
    /// What is sent, to a client that may see it.
    pub record: WireRecord,
    /// The entry left the folder it was in: a client that may not see where it
    /// went must still drop it.
    pub moved: bool,
}

/// A folder whose visibility may have changed: what it was before.
#[derive(Debug)]
pub struct Shifted {
    /// The folder.
    pub folder: u128,
    /// The folder it was in.
    pub parent: u128,
    /// Its descriptor's id in [`DirAcls`].
    pub acl: Option<u32>,
}

/// Changes applied by one poll: where in the journal they start, and what they were.
#[derive(Debug)]
pub struct Batch {
    from: i64,
    /// The records.
    pub records: Vec<Logged>,
    /// Folders moved or given another descriptor.
    pub shifted: Vec<Shifted>,
}

/// Takes one journal record into `open`, the folders whose permissions changed
/// and whose last handle is not closed yet.
pub fn note_permissions(
    open: &mut HashSet<u128>,
    frn: u128,
    dir: bool,
    deleted: bool,
    security: bool,
    closed: bool,
) {
    if deleted || closed {
        open.remove(&frn);
    } else if dir && security {
        open.insert(frn);
    }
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
    /// The folders' security descriptors.
    pub acls: DirAcls,
    log: VecDeque<Batch>,
    log_records: usize,
    /// Folders whose permissions changed while a handle stayed open. The
    /// journal names a reason once until the last close, so a further change
    /// writes nothing: these are read again on every poll.
    unsettled: HashSet<u128>,
    /// Raised when a permission change the journal did not name is found.
    epoch: u64,
}

impl VolumeState {
    /// A state for a freshly enumerated tree that is current to `next_usn`.
    pub fn new(
        root_frn: u128,
        journal_id: u64,
        next_usn: i64,
        tree: UsnTree,
        acls: DirAcls,
    ) -> Self {
        Self {
            root_frn,
            journal_id,
            next_usn,
            tree,
            acls,
            log: VecDeque::new(),
            log_records: 0,
            unsettled: HashSet::new(),
            epoch: 0,
        }
    }

    /// Takes over the folders whose permission change was already open when
    /// the volume was read (see [`note_permissions`]).
    pub fn watch(&mut self, folders: HashSet<u128>) {
        self.unsettled.extend(folders);
    }

    /// The journal id clients hold a position in. It changes when something
    /// changed that the log cannot tell, so that they take a new snapshot.
    pub fn position_id(&self) -> u64 {
        self.journal_id.wrapping_add(self.epoch)
    }

    /// The folders whose descriptor must be read before
    /// [`apply`](Self::apply): new ones, ones whose security changed, and
    /// unsettled ones.
    pub fn stale_folders(&self, changes: &[Change]) -> Vec<u128> {
        let mut folders: Vec<u128> = changes
            .iter()
            .filter(|c| c.record.dir && !c.record.deleted)
            .filter(|c| c.security || self.acls.id_of(c.record.frn).is_none())
            .map(|c| c.record.frn)
            .chain(self.unsettled.iter().copied())
            .collect();
        folders.sort_unstable();
        folders.dedup();
        folders
    }

    /// Applies what was read up to journal position `to`. `read` holds the
    /// descriptors of [`stale_folders`](Self::stale_folders), `None` for one
    /// that could not be read. On an error the tree is half updated and the
    /// state must be thrown away.
    pub fn apply(
        &mut self,
        to: i64,
        changes: Vec<Change>,
        read: &HashMap<u128, Option<Vec<u8>>>,
    ) -> Result<(), UsnError> {
        let mut records = Vec::with_capacity(changes.len());
        let mut shifted = Vec::new();
        let mut named = HashSet::new();
        for Change {
            record,
            security,
            closed,
        } in changes
        {
            let frn = record.frn;
            note_permissions(
                &mut self.unsettled,
                frn,
                record.dir,
                record.deleted,
                security,
                closed,
            );
            if read.contains_key(&frn) {
                named.insert(frn);
            }
            let before = self.tree.get(frn).map(|(parent, _, _)| parent);
            let acl = self.acls.id_of(frn);
            self.tree.apply_wire(&record)?;
            let moved = before.is_some_and(|parent| parent != record.parent);
            if record.deleted {
                self.acls.remove(frn);
            } else if record.dir {
                if let Some(descriptor) = read.get(&frn) {
                    self.acls.set(frn, descriptor.as_deref());
                }
                if let Some(parent) = before
                    && (moved || acl != self.acls.id_of(frn))
                {
                    shifted.push(Shifted {
                        folder: frn,
                        parent,
                        acl,
                    });
                }
            }
            records.push(Logged { record, moved });
        }
        self.push_batch(to, records, shifted);
        // Unsettled folders no record named: the journal position may not
        // have moved, so a changed descriptor cannot be told through the log.
        let mut silent = false;
        for (&frn, descriptor) in read {
            if !named.contains(&frn) && (frn == self.root_frn || self.tree.get(frn).is_some()) {
                let before = self.acls.id_of(frn);
                self.acls.set(frn, descriptor.as_deref());
                silent |= before != self.acls.id_of(frn);
            }
        }
        if silent {
            self.epoch = self.epoch.wrapping_add(1);
            self.log.clear();
            self.log_records = 0;
        }
        Ok(())
    }

    /// Logs a batch that took the tree to `to`. An empty one that does not
    /// advance is dropped.
    fn push_batch(&mut self, to: i64, records: Vec<Logged>, shifted: Vec<Shifted>) {
        if to <= self.next_usn && records.is_empty() {
            return;
        }
        self.log_records = self.log_records.saturating_add(records.len());
        self.log.push_back(Batch {
            from: self.next_usn,
            records,
            shifted,
        });
        self.next_usn = to.max(self.next_usn);
        while self.log_records > MAX_LOG_RECORDS && self.log.len() > 1 {
            if let Some(old) = self.log.pop_front() {
                self.log_records = self.log_records.saturating_sub(old.records.len());
            }
        }
    }

    /// The batches after `since_usn` of journal `journal_id`, or `None` when
    /// the log cannot answer: another journal, or a position that is not one
    /// the log starts a batch at (older than the log, or never a boundary).
    pub fn batches_since(
        &self,
        journal_id: u64,
        since_usn: i64,
    ) -> Option<impl Iterator<Item = &Batch> + Clone> {
        if journal_id != self.position_id() {
            return None;
        }
        let skip = if since_usn == self.next_usn {
            self.log.len()
        } else {
            self.log.iter().position(|b| b.from == since_usn)?
        };
        Some(self.log.iter().skip(skip))
    }
}

/// Most bytes all replies being built or sent hold at once: two large volumes.
/// A request past it is refused, and the app scans the drive itself.
pub const REPLY_BUDGET: usize = 2 << 30;

/// The volumes being served.
#[derive(Debug)]
pub struct Service {
    volumes: RwLock<BTreeMap<char, Arc<RwLock<VolumeState>>>>,
    /// Bytes replies hold now, and the most they may.
    pub replying: AtomicUsize,
    /// See [`replying`](Self::replying).
    pub reply_budget: usize,
}

impl Default for Service {
    fn default() -> Self {
        Self {
            volumes: RwLock::default(),
            replying: AtomicUsize::new(0),
            reply_budget: REPLY_BUDGET,
        }
    }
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
                    journal_id: st.position_id(),
                    next_usn: st.next_usn,
                }
            })
            .collect()
    }
}
