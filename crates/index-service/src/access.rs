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

//! Who may see which names. The service reads every folder of a volume, so it
//! must apply the folder permissions itself: a client gets the name of an entry
//! only when it may list the folder the entry is in, and every folder above
//! that one. This is what a recursive listing by the client's own account gives.
//!
//! [`DirAcls`] holds each folder's security descriptor (equal ones once);
//! [`View`] answers for one client, during one request. A folder whose
//! descriptor could not be read is not listable.

use std::collections::HashMap;
use std::sync::Arc;

use disk_atlas_lib::usn::UsnTree;

/// The low 48 bits of a file reference: the MFT record number.
const RECORD_MASK: u128 = (1 << 48) - 1;
/// NTFS keeps its metafiles in the records below this one (the root is 5).
const FIRST_USER_RECORD: u128 = 24;
/// Folders above an entry before the chain is given up (a cycle, or deeper than
/// a 32767-character path can be).
const MAX_DEPTH: usize = 16 * 1024;

/// One client's right to list folders.
pub trait Access {
    /// Whether the client may list the folder with this self-relative
    /// security descriptor.
    fn may_list(&self, descriptor: &[u8]) -> bool;
}

/// Most bytes of distinct descriptors kept for a volume. A volume has a few
/// thousand; users write them, so there is a bound.
const MAX_TABLE_BYTES: usize = 256 << 20;

/// The security descriptors of a volume's folders, equal ones stored once.
#[derive(Debug)]
pub struct DirAcls {
    of: HashMap<u128, u32>,
    table: Vec<Arc<[u8]>>,
    ids: HashMap<Arc<[u8]>, u32>,
    /// Bytes the table may still take. Past them a new descriptor is not kept,
    /// and its folders stay hidden.
    room: usize,
}

impl Default for DirAcls {
    fn default() -> Self {
        Self {
            of: HashMap::new(),
            table: Vec::new(),
            ids: HashMap::new(),
            room: MAX_TABLE_BYTES,
        }
    }
}

impl DirAcls {
    fn intern(&mut self, descriptor: &[u8]) -> Option<u32> {
        if let Some(&id) = self.ids.get(descriptor) {
            return Some(id);
        }
        let id = u32::try_from(self.table.len()).ok()?;
        self.room = self.room.checked_sub(descriptor.len())?;
        let shared: Arc<[u8]> = Arc::from(descriptor);
        self.table.push(Arc::clone(&shared));
        self.ids.insert(shared, id);
        Some(id)
    }

    /// Records the folder's descriptor; `None` (unreadable) forgets it.
    pub fn set(&mut self, folder: u128, descriptor: Option<&[u8]>) {
        match descriptor.and_then(|d| self.intern(d)) {
            Some(id) => {
                self.of.insert(folder, id);
            }
            None => self.remove(folder),
        }
    }

    /// Records one descriptor for all of `folders`.
    pub fn set_all(&mut self, folders: &[u128], descriptor: &[u8]) {
        if let Some(id) = self.intern(descriptor) {
            self.of.extend(folders.iter().map(|&f| (f, id)));
        }
    }

    /// Forgets the folder.
    pub fn remove(&mut self, folder: u128) {
        self.of.remove(&folder);
    }

    /// The id of the folder's descriptor: equal ids, equal descriptors.
    pub fn id_of(&self, folder: u128) -> Option<u32> {
        self.of.get(&folder).copied()
    }

    /// The descriptor with that id.
    pub fn descriptor(&self, id: u32) -> Option<&[u8]> {
        self.table.get(usize::try_from(id).ok()?).map(|d| &**d)
    }

    /// Takes over what `other` holds.
    pub fn merge(&mut self, other: &Self) {
        for (folder, id) in &other.of {
            self.set(*folder, other.descriptor(*id));
        }
    }

    /// Folders held.
    pub fn len(&self) -> usize {
        self.of.len()
    }
}

/// What one client may see of one volume. Answers are cached, so build one per
/// request and use it only while the volume's lock is held.
pub struct View<'a> {
    tree: &'a UsnTree,
    acls: &'a DirAcls,
    root: u128,
    access: &'a dyn Access,
    /// Descriptor id to the access check's answer.
    checked: HashMap<u32, bool>,
    /// Folder to whether its contents are visible.
    folders: HashMap<u128, bool>,
}

impl<'a> View<'a> {
    /// A view of the volume whose root folder is `root`.
    pub fn new(tree: &'a UsnTree, acls: &'a DirAcls, root: u128, access: &'a dyn Access) -> Self {
        Self {
            tree,
            acls,
            root,
            access,
            checked: HashMap::new(),
            folders: HashMap::new(),
        }
    }

    /// Whether the client may list the folder with that descriptor id.
    pub fn may_list(&mut self, id: Option<u32>) -> bool {
        let Some(id) = id else { return false };
        if let Some(&answer) = self.checked.get(&id) {
            return answer;
        }
        let answer = self
            .acls
            .descriptor(id)
            .is_some_and(|d| self.access.may_list(d));
        self.checked.insert(id, answer);
        answer
    }

    /// Whether the client gets the names of what is in `folder`: it may list
    /// that folder and every folder above it, up to the root. A metafile
    /// folder, an unknown one and a chain that does not reach the root are not
    /// visible.
    pub fn contents_visible(&mut self, folder: u128) -> bool {
        let mut chain = Vec::new();
        let mut at = folder;
        let top = loop {
            if let Some(&answer) = self.folders.get(&at) {
                break answer;
            }
            if at == self.root {
                let answer = self.may_list(self.acls.id_of(at));
                self.folders.insert(at, answer);
                break answer;
            }
            let parent = match self.tree.get(at) {
                Some((parent, _, true)) if !is_metafile(at) && chain.len() < MAX_DEPTH => parent,
                _ => {
                    self.folders.insert(at, false);
                    break false;
                }
            };
            chain.push(at);
            at = parent;
        };
        let mut visible = top;
        for folder in chain.into_iter().rev() {
            visible = visible && self.may_list(self.acls.id_of(folder));
            self.folders.insert(folder, visible);
        }
        visible
    }
}

/// An NTFS metafile: never sent.
pub fn is_metafile(frn: u128) -> bool {
    frn & RECORD_MASK < FIRST_USER_RECORD
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Open;

    impl Access for Open {
        fn may_list(&self, d: &[u8]) -> bool {
            d == b"open"
        }
    }

    #[test]
    fn a_folder_is_visible_only_when_the_whole_chain_above_it_is_listable() {
        let mut tree = UsnTree::new();
        tree.upsert(100, 5, "secret", true).unwrap();
        tree.upsert(101, 100, "inside", true).unwrap();
        tree.upsert(102, 5, "public", true).unwrap();
        // A cycle and a folder whose parent is unknown.
        tree.upsert(200, 201, "a", true).unwrap();
        tree.upsert(201, 200, "b", true).unwrap();
        tree.upsert(300, 999, "orphan", true).unwrap();
        let mut acls = DirAcls::default();
        acls.set(5, Some(b"open"));
        acls.set(100, Some(b"closed"));
        for folder in [101, 102, 200, 201, 300] {
            acls.set(folder, Some(b"open"));
        }
        let mut view = View::new(&tree, &acls, 5, &Open);
        assert!(view.contents_visible(5));
        assert!(view.contents_visible(102));
        assert!(!view.contents_visible(100));
        assert!(!view.contents_visible(101), "below a closed folder");
        assert!(!view.contents_visible(200), "a cycle");
        assert!(!view.contents_visible(300), "an orphan");
        assert!(!view.contents_visible(11), "a metafile folder");
        assert!(!view.contents_visible(4242), "unknown");
    }

    #[test]
    fn an_unreadable_descriptor_hides_the_folder_and_merging_keeps_answers() {
        let mut a = DirAcls::default();
        a.set(100, Some(b"open"));
        a.set(100, None);
        assert_eq!(a.id_of(100), None);
        // A full table keeps what it has and hides what is new.
        let mut full = DirAcls {
            room: 4,
            ..DirAcls::default()
        };
        full.set(1, Some(b"open"));
        full.set(2, Some(b"other"));
        full.set_all(&[3], b"open");
        assert_eq!((full.id_of(2), full.id_of(3)), (None, full.id_of(1)));
        let mut b = DirAcls::default();
        b.set(101, Some(b"closed"));
        b.set(102, Some(b"open"));
        a.set(103, Some(b"open"));
        a.merge(&b);
        assert_eq!(a.len(), 3);
        assert_eq!(a.id_of(102), a.id_of(103));
        assert_eq!(a.descriptor(a.id_of(101).unwrap()), Some(&b"closed"[..]));
    }
}
