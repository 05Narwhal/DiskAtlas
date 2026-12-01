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

//! The permissions editor's model (`y3-ntfs-write.md` 7.4): a draft of one NTFS security
//! descriptor and what the editor may do to it, as the Security tab does it. Pure: no window, no
//! volume.
//!
//! A row can be ticked only when the boxes say everything its entries say. A row with rights the
//! five boxes cannot express, or a scope the tab has no name for, can only be removed: writing it
//! back from the boxes would lose bits.

use disk_atlas_lib::fs::ntfs::security::edit::{self, Applies};
use disk_atlas_lib::fs::ntfs::security::inherit::inherit;
use disk_atlas_lib::fs::ntfs::security::{
    AclSlot, Descriptor, Sid, ace_flags, ace_type, control, rights,
};

/// `SYNCHRONIZE`: Windows leaves it out of a deny entry (but not out of a deny of full control),
/// since denying it would stop the file being opened at all.
const SYNCHRONIZE: u32 = 0x0010_0000;

/// The principals offered by name: Everyone, Users, Authenticated Users, Administrators, SYSTEM
/// and CREATOR OWNER.
pub const COMMON: [&str; 6] = [
    "S-1-1-0",
    "S-1-5-32-545",
    "S-1-5-11",
    "S-1-5-32-544",
    "S-1-5-18",
    "S-1-3-0",
];

/// One box of the Security tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Right {
    /// Full control.
    FullControl,
    /// Modify.
    Modify,
    /// Read & execute.
    ReadExecute,
    /// Read.
    Read,
    /// Write.
    Write,
}

impl Right {
    /// The boxes in the tab's order.
    pub const ALL: [Right; 5] = [
        Right::FullControl,
        Right::Modify,
        Right::ReadExecute,
        Right::Read,
        Right::Write,
    ];

    /// The access bits the box stands for.
    pub fn mask(self) -> u32 {
        match self {
            Self::FullControl => rights::FULL_CONTROL,
            Self::Modify => rights::MODIFY,
            Self::ReadExecute => rights::READ_EXECUTE,
            Self::Read => rights::READ,
            Self::Write => rights::WRITE,
        }
    }

    /// The tab's wording.
    pub fn label(self) -> &'static str {
        match self {
            Self::FullControl => "Full control",
            Self::Modify => "Modify",
            Self::ReadExecute => "Read & execute",
            Self::Read => "Read",
            Self::Write => "Write",
        }
    }

    /// True when `mask` has every bit of the box.
    pub fn ticked(self, mask: u32) -> bool {
        mask & self.mask() == self.mask()
    }
}

/// What `mask` is after the box `right` is clicked. Ticking adds its bits. Unticking keeps the
/// other ticked boxes that do not contain it, as the tab does.
fn clicked(mask: u32, right: Right) -> u32 {
    if !right.ticked(mask) {
        return mask | right.mask();
    }
    Right::ALL
        .into_iter()
        .filter(|other| other.ticked(mask) && !right.ticked(other.mask()))
        .fold(0, |all, other| all | other.mask())
}

/// What `mask` is after `right` was ticked on the opposite side: the boxes that overlap it go.
fn without(mask: u32, right: Right) -> u32 {
    Right::ALL
        .into_iter()
        .filter(|other| {
            other.ticked(mask) && !right.ticked(other.mask()) && !other.ticked(right.mask())
        })
        .fold(0, |all, other| all | other.mask())
}

/// One principal of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The trustee.
    pub sid: Sid,
    /// Where its entries apply (`ace_flags` scope bits).
    pub scope: u8,
    /// The entries come from the folder above.
    pub inherited: bool,
    /// The rights allowed.
    pub allow: u32,
    /// The rights denied, with `SYNCHRONIZE` put back so the boxes can read them.
    pub deny: u32,
}

impl Entry {
    /// The boxes can be clicked: an explicit entry the boxes express in full.
    pub fn editable(&self) -> bool {
        !self.inherited
            && Applies::of(self.scope).is_some()
            && !rights::Simple::of(self.allow).special
            && !rights::Simple::of(self.deny).special
    }

    /// Where the entry applies, in the tab's words.
    pub fn applies_to(&self) -> &'static str {
        Applies::of(self.scope).map_or("Special inheritance", Applies::label)
    }
}

/// What happens to inheritance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inheritance {
    /// Stop inheriting and keep the inherited entries as the item's own.
    KeepAsOwn,
    /// Stop inheriting and drop the inherited entries.
    Remove,
    /// Take the folder's entries again.
    Enable,
}

/// The descriptor being edited.
#[derive(Debug, Clone)]
pub struct Draft {
    original: Descriptor,
    draft: Descriptor,
    folder: bool,
    parent: Option<Descriptor>,
    /// The explicit rows, in the order shown: a row whose boxes are all off stays in the list.
    listed: Vec<(Sid, u8)>,
    replace: bool,
}

impl Draft {
    /// A draft of `original`, the descriptor of a file or (`folder`) a folder. `parent` is the
    /// descriptor of the folder it is in, when known.
    pub fn new(original: Descriptor, folder: bool, parent: Option<Descriptor>) -> Self {
        let mut draft = Self {
            draft: original.clone(),
            original,
            folder,
            parent,
            listed: Vec::new(),
            replace: false,
        };
        draft.relist();
        draft
    }

    fn acl_rows(&self) -> Vec<edit::Row> {
        self.draft.dacl.acl().map(edit::rows).unwrap_or_default()
    }

    fn relist(&mut self) {
        self.listed = self
            .acl_rows()
            .into_iter()
            .filter(|row| !row.inherited)
            .map(|row| (row.sid, row.scope))
            .collect();
    }

    /// The rows shown: the item's own first, then the inherited ones.
    pub fn entries(&self) -> Vec<Entry> {
        let rows = self.acl_rows();
        let entry = |sid: &Sid, scope: u8, inherited: bool, allow: u32, deny: u32| Entry {
            sid: sid.clone(),
            scope,
            inherited,
            allow,
            deny: if deny == 0 { 0 } else { deny | SYNCHRONIZE },
        };
        let own = self.listed.iter().map(|(sid, scope)| {
            let found = rows
                .iter()
                .find(|row| !row.inherited && row.sid == *sid && row.scope == *scope);
            let (allow, deny) = found.map_or((0, 0), |row| (row.allow, row.deny));
            entry(sid, *scope, false, allow, deny)
        });
        let above = rows
            .iter()
            .filter(|row| row.inherited)
            .map(|row| entry(&row.sid, row.scope, true, row.allow, row.deny));
        own.chain(above).collect()
    }

    /// Clicks the box `right` of row `index`, in the Allow column or (`!allow`) the Deny one.
    /// Nothing happens on a row that cannot be edited.
    pub fn click(&mut self, index: usize, allow: bool, right: Right) {
        let Some(entry) = self
            .entries()
            .into_iter()
            .nth(index)
            .filter(Entry::editable)
        else {
            return;
        };
        let (mine, other) = if allow {
            (entry.allow, entry.deny)
        } else {
            (entry.deny, entry.allow)
        };
        let now = clicked(mine, right);
        self.put(&entry.sid, entry.scope, allow, now);
        if now & right.mask() == right.mask() {
            let rest = without(other, right);
            if rest != other {
                self.put(&entry.sid, entry.scope, !allow, rest);
            }
        }
    }

    fn put(&mut self, sid: &Sid, scope: u8, allow: bool, mask: u32) {
        let mask = if !allow && mask != rights::FULL_CONTROL {
            mask & !SYNCHRONIZE
        } else {
            mask
        };
        self.draft.set_rights(sid, allow, mask, scope);
    }

    /// Adds `sid` with Read & execute (on a folder: for it and everything in it), or finds the
    /// row it already has. The row's index.
    pub fn add(&mut self, sid: &Sid) -> usize {
        let scope = if self.folder {
            Applies::ThisFolderSubfoldersFiles.flags()
        } else {
            0
        };
        if let Some(at) = self.listed.iter().position(|(s, _)| s == sid) {
            return at;
        }
        self.put(sid, scope, true, rights::READ_EXECUTE);
        self.listed.push((sid.clone(), scope));
        self.listed.len().saturating_sub(1)
    }

    /// Removes the item's own entries of row `index`. An inherited row stays.
    pub fn remove(&mut self, index: usize) {
        let Some((sid, scope)) = self.listed.get(index).cloned() else {
            return;
        };
        self.draft.set_rights(&sid, true, 0, scope);
        self.draft.set_rights(&sid, false, 0, scope);
        self.listed.remove(index);
    }

    /// Who owns the item.
    pub fn owner(&self) -> Option<&Sid> {
        self.draft.owner.as_ref()
    }

    /// Gives the item to `sid`.
    pub fn set_owner(&mut self, sid: Sid) {
        self.draft.set_owner(sid);
    }

    /// The item takes entries from the folder above.
    pub fn inherits(&self) -> bool {
        self.draft.control & control::DACL_PROTECTED == 0
    }

    /// Inheritance can be turned on: the folder above is known.
    pub fn can_enable(&self) -> bool {
        self.parent.is_some()
    }

    /// Turns inheritance off or on.
    pub fn set_inheritance(&mut self, change: Inheritance) {
        match change {
            Inheritance::KeepAsOwn => self.draft.disable_inheritance(true),
            Inheritance::Remove => self.draft.disable_inheritance(false),
            Inheritance::Enable => {
                let Some(parent) = &self.parent else {
                    return;
                };
                self.draft.enable_inheritance(parent, self.folder);
            }
        }
        self.relist();
    }

    /// The item is a folder.
    pub fn folder(&self) -> bool {
        self.folder
    }

    /// "Replace all child permissions" is ticked.
    pub fn replace(&self) -> bool {
        self.replace
    }

    /// Ticks or unticks "Replace all child permissions"; a file has none.
    pub fn set_replace(&mut self, replace: bool) {
        self.replace = replace && self.folder;
    }

    /// The disk's access list lets everyone in (there is no list at all).
    pub fn open_to_everyone(&self) -> bool {
        matches!(self.draft.dacl, AclSlot::Null | AclSlot::Absent)
    }

    /// The volume's list is not in the canonical order: editing it re-orders it.
    pub fn unordered(&self) -> bool {
        self.original
            .dacl
            .acl()
            .is_some_and(|acl| !acl.is_canonical())
    }

    /// There is something to apply.
    pub fn changed(&self) -> bool {
        self.replace || self.draft != self.original
    }

    /// Why the draft cannot be applied.
    pub fn problem(&self) -> Option<&'static str> {
        let lets_someone_in = |d: &Descriptor| {
            d.dacl.acl().is_none_or(|acl| {
                acl.aces
                    .iter()
                    .any(|a| a.ty != ace_type::DENIED && a.flags & ace_flags::INHERIT_ONLY == 0)
            })
        };
        if !lets_someone_in(&self.draft) && lets_someone_in(&self.original) {
            return Some("Nobody would be able to open this item. Allow at least one account.");
        }
        if self.replace
            && (inherit(&self.draft, false).is_none() || inherit(&self.draft, true).is_none())
        {
            return Some(
                "Nothing here is passed on to the items inside, so theirs cannot be replaced.",
            );
        }
        None
    }

    /// Applying changes what is inside the folder too.
    pub fn reaches_below(&self) -> bool {
        let passed_on = |d: &Descriptor, folder| inherit(d, folder).map(|child| child.dacl);
        self.folder
            && (self.replace
                || [false, true].into_iter().any(|folder| {
                    passed_on(&self.original, folder) != passed_on(&self.draft, folder)
                }))
    }

    /// The descriptor to write. An access list nobody edited keeps its order.
    pub fn bytes(&self) -> disk_atlas_lib::error::Result<Vec<u8>> {
        let mut out = self.draft.clone();
        if out.dacl != self.original.dacl
            && let AclSlot::Acl(acl) = &mut out.dacl
        {
            acl.canonicalise();
        }
        out.to_bytes()
    }
}

/// The principal `text` names: a SID string, one of [`COMMON`] by its name (with or without the
/// part before the backslash), or what `lookup` finds.
pub fn principal_from(text: &str, lookup: impl Fn(&str) -> Option<Sid>) -> Option<Sid> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(sid) = Sid::parse_str(text) {
        return Some(sid);
    }
    let short = |name: &str| name.rsplit('\\').next().unwrap_or(name).to_lowercase();
    let typed = text.to_lowercase();
    COMMON
        .into_iter()
        .filter_map(Sid::parse_str)
        .find(|sid| {
            sid.well_known_name()
                .is_some_and(|name| name.to_lowercase() == typed || short(name) == typed)
        })
        .or_else(|| lookup(text))
}

#[cfg(test)]
#[path = "permissions_edit_tests.rs"]
mod tests;
