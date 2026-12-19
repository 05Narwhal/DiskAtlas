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

//! Storage layers under filesystems (Y5 V1): the members of multi-device sets (Linux MD RAID and
//! LVM2 now; ZFS, Storage Spaces, Dynamic Disks and Fusion as their crates land) and putting them
//! together into block sources a filesystem opens on like any disk. A layer makes either one
//! assembled disk (MD) or several named volumes (LVM).
//!
//! Each layer's parser is its own `atlas-*` crate; this module is the adapter between them and the
//! app. Looking for members comes **before** reading a partition map or probing a filesystem: a
//! mirror leg can start with the filesystem itself, and mounting one leg as that filesystem, or
//! writing to it, would corrupt the set.
//!
//! [`assemble`] reads. [`assemble_writable`] is for the one layer with a writer, LVM, whose linear
//! and striped volumes are written through: a write reaches the volume's own extents and the
//! layer's metadata is never changed. A member on its own is never written.

use std::sync::Arc;

use crate::error::{Error, Result};
use crate::io::block::{BlockSource, BlockTarget};
use crate::partition::PartitionMap;

/// Which layer a set belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum LayerKind {
    /// Linux MD RAID (`mdadm`).
    MdRaid,
    /// Linux LVM2.
    Lvm,
}

impl LayerKind {
    /// A short word for synthetic paths and logs.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::MdRaid => "md",
            Self::Lvm => "lvm",
        }
    }

    /// What a member of it is called in the sidebar and the disk view.
    #[must_use]
    pub fn member_format(self) -> &'static str {
        match self {
            Self::MdRaid => "Linux RAID",
            Self::Lvm => "LVM",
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
    /// An LVM2 physical volume.
    Lvm(atlas_lvm::Member),
}

impl Member {
    /// The set it belongs to. `None` for a physical volume that names no volume group: one in no
    /// group, one that keeps no copy of the metadata, or one whose metadata is damaged.
    #[must_use]
    pub fn key(&self) -> Option<SetKey> {
        let id = match self {
            Self::Md(member) => member.array.to_string(),
            Self::Lvm(member) if member.vg_uuid.is_empty() => return None,
            Self::Lvm(member) => member.vg_uuid.clone(),
        };
        Some(SetKey {
            kind: self.kind(),
            id,
        })
    }

    /// The layer.
    #[must_use]
    pub fn kind(&self) -> LayerKind {
        match self {
            Self::Md(_) => LayerKind::MdRaid,
            Self::Lvm(_) => LayerKind::Lvm,
        }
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
            Self::Lvm(member) => &member.vg_name,
        }
    }

    /// The set's level or shape, such as "RAID 1".
    #[must_use]
    pub fn level(&self) -> &'static str {
        match self {
            Self::Md(member) => member.level.label(),
            Self::Lvm(_) => "LVM",
        }
    }

    /// Where the member's superblock or label is on it, in bytes.
    fn superblock_at(&self) -> u64 {
        match self {
            Self::Md(member) => member.super_offset,
            Self::Lvm(member) => member.super_offset,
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
            Self::Lvm(member) => format!(
                "{}/{}/{}/{}/{}",
                member.pv_uuid,
                member.vg_uuid,
                member.seqno,
                member.damaged_copies,
                member.damage.is_some()
            ),
        }
    }
}

/// Places the LVM physical volumes that keep no metadata copy (`pvcreate --pvmetadatacopies 0`)
/// into the groups whose metadata lists them ([`atlas_lvm::adopt_orphans`]), for reading: a group
/// with such a PV is never written. `members` is every member at hand, whatever disk it is on.
pub fn adopt_orphans(members: &mut [&mut Member]) {
    let mut pvs: Vec<&mut atlas_lvm::Member> = members
        .iter_mut()
        .filter_map(|member| match &mut **member {
            Member::Lvm(pv) => Some(pv),
            Member::Md(_) => None,
        })
        .collect();
    atlas_lvm::adopt_orphans(&mut pvs);
}

/// The member `source` is, if it is one. An error only when reading fails.
///
/// MD is looked for first: a leg of a mirror with its superblock at the end starts with whatever
/// the array holds, so each leg of an array carrying a physical volume would also read as that
/// physical volume.
pub fn probe(source: &dyn BlockSource) -> Result<Option<Member>> {
    if let Some(member) = atlas_raid::probe(source)? {
        return Ok(Some(Member::Md(member)));
    }
    Ok(atlas_lvm::probe(source)?.map(Member::Lvm))
}

/// The member the whole disk is, if it is one, given its partition map when it has one. A
/// superblock that lies inside a partition belongs to that partition, not to the disk (a member
/// partition that ends where the disk ends would otherwise be read as a whole-disk member too).
/// A disk with partitions is never a whole-disk physical volume: LVM refuses such a disk, so a
/// label there is left over from before it was partitioned.
pub fn probe_whole(source: &dyn BlockSource, map: Option<&PartitionMap>) -> Result<Option<Member>> {
    let Some(member) = probe(source)? else {
        return Ok(None);
    };
    let at = member.superblock_at();
    let covered = map.is_some_and(|map| match member.kind() {
        LayerKind::MdRaid => map.partitions.iter().any(|partition| {
            at >= partition.start && at.checked_sub(partition.start) < Some(partition.len)
        }),
        LayerKind::Lvm => !map.partitions.is_empty(),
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
    /// "RAID 1", "LVM" and the like.
    pub level: &'static str,
    /// Members the set has.
    pub slots: u32,
    /// Members that are there and in step.
    pub present: u32,
    /// Complete, degraded or unreadable.
    pub state: SetState,
    /// The assembled disk, when the layer makes one (MD) and it reads. It may carry a partition
    /// map.
    pub source: Option<Arc<dyn BlockSource>>,
    /// The named volumes, when the layer holds several (LVM), in the order its metadata lists.
    pub volumes: Vec<SetVolume>,
}

/// One volume of a set that holds several.
#[non_exhaustive]
pub struct SetVolume {
    /// Its name in the set.
    pub name: String,
    /// Its size in bytes.
    pub len: u64,
    /// Its bytes, when it can be read.
    pub source: Option<Arc<dyn BlockSource>>,
    /// Why it cannot be read, when `source` is `None`.
    pub unavailable: Option<String>,
    /// Its bytes for writing, from [`assemble_writable`] for a volume that may be written.
    pub target: Option<Arc<dyn BlockTarget>>,
    /// Why it may not be written; `None` when it may.
    pub read_only: Option<String>,
}

/// Assembles an LVM set over `members` opened for writing, giving each volume that may be written
/// a [`SetVolume::target`]. The members must all carry the same [`SetKey`], each on bytes the
/// caller has to itself. Nothing is written.
///
/// Fails with [`Error::ReadOnly`] for a layer that has no writer.
pub fn assemble_writable(members: &[(Member, Arc<dyn BlockTarget>)]) -> Result<Set> {
    let key = common_key(members.iter().map(|(member, _)| member))?;
    if key.kind != LayerKind::Lvm {
        return Err(Error::ReadOnly {
            reason: "Disk Atlas does not write through this kind of set yet".into(),
        });
    }
    let pvs: Vec<(atlas_lvm::Member, Arc<dyn BlockTarget>)> = members
        .iter()
        .filter_map(|(member, target)| match member {
            Member::Lvm(member) => Some((member.clone(), Arc::clone(target))),
            Member::Md(_) => None,
        })
        .collect();
    Ok(lvm_set(key, atlas_lvm::assemble_writable(&pvs)?))
}

/// The one set every member belongs to.
fn common_key<'a>(mut members: impl Iterator<Item = &'a Member>) -> Result<SetKey> {
    let Some(first) = members.next() else {
        return Err(Error::unsupported("a set with no members"));
    };
    let Some(key) = first.key() else {
        return Err(Error::unsupported("a physical volume in no volume group"));
    };
    if members.any(|member| member.key().as_ref() != Some(&key)) {
        return Err(Error::unsupported("members of different sets"));
    }
    Ok(key)
}

fn lvm_set(key: SetKey, group: atlas_lvm::VolumeGroup) -> Set {
    let state = match group.state {
        atlas_lvm::State::Complete => SetState::Complete,
        atlas_lvm::State::Degraded => SetState::Degraded,
        _ => SetState::Unreadable(
            group
                .why_unreadable
                .clone()
                .unwrap_or_else(|| "the volume group cannot be read".to_owned()),
        ),
    };
    let volumes = group
        .volumes
        .into_iter()
        .map(|volume| SetVolume {
            name: volume.name,
            len: volume.len,
            source: volume.source,
            unavailable: volume.unavailable,
            target: volume.target,
            read_only: volume.read_only,
        })
        .collect();
    Set {
        key,
        name: group.name,
        level: "LVM",
        slots: group.pvs,
        present: group.present,
        state,
        source: None,
        volumes,
    }
}

/// Assembles the set that `members` belong to; they must all carry the same [`SetKey`].
pub fn assemble(members: &[(Member, Arc<dyn BlockSource>)]) -> Result<Set> {
    let key = common_key(members.iter().map(|(member, _)| member))?;
    let Some((first, _)) = members.first() else {
        return Err(Error::unsupported("a set with no members"));
    };
    match key.kind {
        LayerKind::MdRaid => {
            let md: Vec<(atlas_raid::Member, Arc<dyn BlockSource>)> = members
                .iter()
                .filter_map(|(member, source)| match member {
                    Member::Md(member) => Some((member.clone(), Arc::clone(source))),
                    Member::Lvm(_) => None,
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
                volumes: Vec::new(),
            })
        }
        LayerKind::Lvm => {
            let pvs: Vec<(atlas_lvm::Member, Arc<dyn BlockSource>)> = members
                .iter()
                .filter_map(|(member, source)| match member {
                    Member::Lvm(member) => Some((member.clone(), Arc::clone(source))),
                    Member::Md(_) => None,
                })
                .collect();
            Ok(lvm_set(key, atlas_lvm::assemble(&pvs)?))
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod write_tests;
