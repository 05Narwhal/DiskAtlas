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

//! Storage layers under filesystems (Y5 V1): the members of multi-device sets (Linux MD RAID now;
//! LVM, ZFS, Storage Spaces, Dynamic Disks and Fusion as their crates land) and putting them
//! together into a block source a filesystem opens on like any disk.
//!
//! Each layer's parser is its own `atlas-*` crate; this module is the adapter between them and the
//! app. Looking for members comes **before** reading a partition map or probing a filesystem: a
//! mirror leg can start with the filesystem itself, and mounting one leg as that filesystem, or
//! writing to it, would corrupt the set.
//!
//! Read only. Writing through a layer is added with the layer's writer; until then nothing on an
//! assembled set, and no member, is offered writing.

use std::sync::Arc;

use crate::error::{Error, Result};
use crate::io::block::BlockSource;
use crate::partition::PartitionMap;

/// Which layer a set belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum LayerKind {
    /// Linux MD RAID (`mdadm`).
    MdRaid,
}

impl LayerKind {
    /// A short word for synthetic paths and logs.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::MdRaid => "md",
        }
    }

    /// What a member of it is called in the sidebar and the disk view.
    #[must_use]
    pub fn member_format(self) -> &'static str {
        match self {
            Self::MdRaid => "Linux RAID",
        }
    }
}

/// What tells one set apart from another.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SetKey {
    /// The layer.
    pub kind: LayerKind,
    /// The set's identifier in the layer's own spelling.
    pub id: String,
}

/// One member of a set, as its layer describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Member {
    /// A Linux MD RAID member.
    Md(atlas_raid::Member),
}

impl Member {
    /// The set it belongs to.
    #[must_use]
    pub fn key(&self) -> SetKey {
        match self {
            Self::Md(member) => SetKey {
                kind: LayerKind::MdRaid,
                id: member.array.to_string(),
            },
        }
    }

    /// The layer.
    #[must_use]
    pub fn kind(&self) -> LayerKind {
        self.key().kind
    }

    /// The set's name for the user, or an empty string when the set has none. MD names are
    /// `host:name`; only the part after the colon says anything.
    #[must_use]
    pub fn set_name(&self) -> &str {
        match self {
            Self::Md(member) => member
                .name
                .rsplit_once(':')
                .map_or(member.name.as_str(), |(_, name)| name),
        }
    }

    /// The set's level or shape, such as "RAID 1".
    #[must_use]
    pub fn level(&self) -> &'static str {
        match self {
            Self::Md(member) => member.level.label(),
        }
    }

    /// Where the member's superblock is on it, in bytes.
    fn superblock_at(&self) -> u64 {
        match self {
            Self::Md(member) => member.super_offset,
        }
    }

    /// Everything about this member that changes how the set comes out: assembling again is
    /// needed exactly when this changes for any member.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        match self {
            Self::Md(member) => format!(
                "{:?}/{}/{}/{:?}",
                member.identity(),
                member.events,
                member.damage.is_some(),
                member.recovered_to
            ),
        }
    }
}

/// The member `source` is, if it is one. An error only when reading fails.
pub fn probe(source: &dyn BlockSource) -> Result<Option<Member>> {
    Ok(atlas_raid::probe(source)?.map(Member::Md))
}

/// The member the whole disk is, if it is one, given its partition map when it has one. A
/// superblock that lies inside a partition belongs to that partition, not to the disk (a member
/// partition that ends where the disk ends would otherwise be read as a whole-disk member too).
pub fn probe_whole(source: &dyn BlockSource, map: Option<&PartitionMap>) -> Result<Option<Member>> {
    let Some(member) = probe(source)? else {
        return Ok(None);
    };
    let at = member.superblock_at();
    let covered = map.is_some_and(|map| {
        map.partitions.iter().any(|partition| {
            at >= partition.start && at.checked_sub(partition.start) < Some(partition.len)
        })
    });
    Ok((!covered).then_some(member))
}

/// How complete a set is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SetState {
    /// Every member is there.
    Complete,
    /// Members are missing and the data still reads.
    Degraded,
    /// The set cannot be read; the text says why.
    Unreadable(String),
}

/// A set put together from the members at hand.
#[non_exhaustive]
pub struct Set {
    /// Which set.
    pub key: SetKey,
    /// Its name, or an empty string.
    pub name: String,
    /// "RAID 1" and the like.
    pub level: &'static str,
    /// Members the set has.
    pub slots: u32,
    /// Members that are there and in step.
    pub present: u32,
    /// Complete, degraded or unreadable.
    pub state: SetState,
    /// The assembled volume, when it reads.
    pub source: Option<Arc<dyn BlockSource>>,
}

/// Assembles the set that `members` belong to; they must all carry the same [`SetKey`].
pub fn assemble(members: &[(Member, Arc<dyn BlockSource>)]) -> Result<Set> {
    let Some((first, _)) = members.first() else {
        return Err(Error::unsupported("a set with no members"));
    };
    let key = first.key();
    if members.iter().any(|(member, _)| member.key() != key) {
        return Err(Error::unsupported("members of different sets"));
    }
    match first.kind() {
        LayerKind::MdRaid => {
            let md: Vec<(atlas_raid::Member, Arc<dyn BlockSource>)> = members
                .iter()
                .map(|(member, source)| match member {
                    Member::Md(member) => (member.clone(), Arc::clone(source)),
                })
                .collect();
            let array = atlas_raid::assemble(&md)?;
            let state = match array.state {
                atlas_raid::State::Complete => SetState::Complete,
                atlas_raid::State::Degraded => SetState::Degraded,
                _ => SetState::Unreadable(
                    array
                        .why_unreadable
                        .clone()
                        .unwrap_or_else(|| "the set cannot be read".to_owned()),
                ),
            };
            Ok(Set {
                key,
                name: first.set_name().to_owned(),
                level: array.level.label(),
                slots: array.slots,
                present: array.present,
                state,
                source: array.source,
            })
        }
    }
}

#[cfg(test)]
mod tests;
