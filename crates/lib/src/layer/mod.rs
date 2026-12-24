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

//! Storage layers under filesystems (Y5 V1 and W4): the members of multi-device sets (Linux MD
//! RAID, LVM2, ZFS, Btrfs over several devices, Windows Dynamic Disks, Storage Spaces and the two
//! kinds of Fusion Drive) and putting them together. A ZFS pool is only described: its datasets are
//! not read.
//!
//! A layer makes one assembled disk (MD), several named volumes each a disk
//! of its own (LVM, Dynamic Disks, the spaces of a pool), or the mounted filesystems of a
//! container that spans devices (Fusion Drive, Btrfs).
//!
//! Each layer's parser is its own `atlas-*` crate; this module is the adapter between them and the
//! app. Looking for members comes **before** reading a partition map or probing a filesystem: a
//! mirror leg can start with the filesystem itself, and mounting one leg as that filesystem, or
//! writing to it, would corrupt the set.
//!
//! [`assemble`] reads. [`assemble_writable`] is for the layers with a writer: LVM, whose linear
//! and striped volumes are written through, Dynamic Disks, whose simple, spanned and striped
//! volumes are, and MD, whose RAID 0, 1 and 10 arrays are (RAID 1 and 10 flip the clean flag of
//! every member's superblock around the writing and change nothing else outside the data
//! areas). A write reaches the volume's own extents and the layer's metadata is never changed.
//! A member on its own is never written.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::fs::ContainerVolume;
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
    /// Windows Dynamic Disks (LDM).
    Ldm,
    /// Windows Storage Spaces.
    Spaces,
    /// An Apple Core Storage volume group over several disks (a Fusion Drive).
    CoreStorage,
    /// An APFS container over two devices (a Fusion Drive).
    ApfsFusion,
    /// A ZFS pool, described but not read.
    Zfs,
    /// A Btrfs filesystem over several devices.
    Btrfs,
}

impl LayerKind {
    /// A short word for synthetic paths and logs.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::MdRaid => "md",
            Self::Lvm => "lvm",
            Self::Ldm => "ldm",
            Self::Spaces => "spaces",
            Self::CoreStorage => "corestorage",
            Self::ApfsFusion => "fusion",
            Self::Zfs => "zfs",
            Self::Btrfs => "btrfs",
        }
    }

    /// What a member of it is called in the sidebar and the disk view.
    #[must_use]
    pub fn member_format(self) -> &'static str {
        match self {
            Self::MdRaid => "Linux RAID",
            Self::Lvm => "LVM",
            Self::Ldm => "Dynamic Disk",
            Self::Spaces => "Storage Spaces",
            // Not "APFS" or "Core Storage": those names offer writing.
            Self::CoreStorage | Self::ApfsFusion => "Fusion Drive",
            Self::Zfs => "ZFS",
            // Not "Btrfs", which offers writing.
            Self::Btrfs => "Btrfs device",
        }
    }

    /// True for the layers whose sets hold several named volumes, each a block device of its own.
    #[must_use]
    pub fn has_volumes(self) -> bool {
        matches!(self, Self::Lvm | Self::Ldm | Self::Spaces)
    }

    /// True for the layers [`assemble_writable`] takes.
    #[must_use]
    pub fn is_writable(self) -> bool {
        matches!(self, Self::Lvm | Self::Ldm | Self::MdRaid)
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
    /// A Windows dynamic disk.
    Ldm(atlas_ldm::Member),
    /// A disk of a Storage Spaces pool.
    Spaces(atlas_spaces::Member),
    /// A physical volume of a Core Storage group that lists more than one.
    CoreStorage(CoreStorageMember),
    /// One half of an APFS Fusion container.
    ApfsFusion(FusionHalf),
    /// A device of a ZFS pool.
    Zfs(Box<atlas_zfs::Member>),
    /// A device of a Btrfs filesystem that has several.
    Btrfs(atlas_btrfs::Member),
}

/// A physical volume of a Core Storage group over several disks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreStorageMember {
    /// The volume group's UUID.
    pub group: [u8; 16],
    /// This physical volume's UUID.
    pub volume: [u8; 16],
    /// The group's physical volumes, as its metadata lists them.
    pub listed: Vec<[u8; 16]>,
}

/// One half of an APFS Fusion container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FusionHalf {
    /// What both halves of one Fusion Drive share.
    pub set: [u8; 16],
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|byte| format!("{byte:02x}")).collect()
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
            Self::Ldm(member) => member.group_guid.to_ascii_lowercase(),
            Self::Spaces(member) => hex(&member.pool),
            Self::CoreStorage(member) => hex(&member.group),
            Self::ApfsFusion(member) => hex(&member.set),
            // A spare or cache device may name no pool.
            Self::Zfs(member) if member.pool_guid == 0 => return None,
            Self::Zfs(member) => member.pool_guid.to_string(),
            Self::Btrfs(member) => hex(&member.fsid),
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
            Self::Ldm(_) => LayerKind::Ldm,
            Self::Spaces(_) => LayerKind::Spaces,
            Self::CoreStorage(_) => LayerKind::CoreStorage,
            Self::ApfsFusion(_) => LayerKind::ApfsFusion,
            Self::Zfs(_) => LayerKind::Zfs,
            Self::Btrfs(_) => LayerKind::Btrfs,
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
            Self::Ldm(member) => &member.group_name,
            Self::Zfs(member) => &member.pool_name,
            Self::Btrfs(member) => &member.label,
            Self::Spaces(_) | Self::CoreStorage(_) | Self::ApfsFusion(_) => "",
        }
    }

    /// The set's level or shape, such as "RAID 1".
    #[must_use]
    pub fn level(&self) -> &'static str {
        match self {
            Self::Md(member) => member.level.label(),
            Self::Lvm(_) => "LVM",
            Self::Ldm(_) => "Dynamic Disks",
            Self::Spaces(_) => "Storage Spaces",
            Self::CoreStorage(_) | Self::ApfsFusion(_) => "Fusion Drive",
            Self::Zfs(_) => "ZFS pool",
            Self::Btrfs(_) => "Btrfs",
        }
    }

    /// Where the member's superblock or label is on it, in bytes.
    fn superblock_at(&self) -> u64 {
        match self {
            Self::Md(member) => member.super_offset,
            Self::Lvm(member) => member.super_offset,
            // Never asked of the others: they say what they are by their first bytes or by the
            // partition map, which is not something a partition can cover.
            Self::Ldm(_)
            | Self::Spaces(_)
            | Self::CoreStorage(_)
            | Self::ApfsFusion(_)
            | Self::Zfs(_)
            | Self::Btrfs(_) => 0,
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
            Self::Ldm(member) => format!("{}/{}", member.disk_guid, member.group_guid),
            Self::Spaces(member) => format!("{}/{}", hex(&member.disk), member.len),
            Self::CoreStorage(member) => {
                format!("{}/{}", hex(&member.volume), member.listed.len())
            }
            // The two halves cannot be told apart here; the path tells them apart.
            Self::ApfsFusion(member) => hex(&member.set),
            Self::Zfs(member) => format!(
                "{}/{}/{}/{:?}",
                member.pool_guid, member.guid, member.txg, member.state
            ),
            Self::Btrfs(member) => format!(
                "{}/{}/{}",
                member.devid, member.num_devices, member.generation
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
            _ => None,
        })
        .collect();
    atlas_lvm::adopt_orphans(&mut pvs);
}

/// The member `source` is, if it is one. An error only when reading fails.
///
/// MD is looked for first: a leg of a mirror with its superblock at the end starts with whatever
/// the array holds, so each leg of an array carrying a physical volume would also read as that
/// physical volume.
pub fn probe(source: &Arc<dyn BlockSource>) -> Result<Option<Member>> {
    let bytes: &dyn BlockSource = &**source;
    if let Some(member) = atlas_raid::probe(bytes)? {
        return Ok(Some(Member::Md(member)));
    }
    if let Some(member) = atlas_lvm::probe(bytes)? {
        return Ok(Some(Member::Lvm(member)));
    }
    if let Some(member) = atlas_ldm::probe(bytes)? {
        return Ok(Some(Member::Ldm(member)));
    }
    if let Some(member) = atlas_spaces::probe(bytes)? {
        return Ok(Some(Member::Spaces(member)));
    }
    if let Some(member) = atlas_zfs::probe(bytes)?
        && zfs_is_current(&member, bytes)
    {
        return Ok(Some(Member::Zfs(Box::new(member))));
    }
    if let Some(member) = probe_btrfs(bytes)? {
        return Ok(Some(Member::Btrfs(member)));
    }
    if let Some(member) = probe_core_storage(source)? {
        return Ok(Some(Member::CoreStorage(member)));
    }
    Ok(atlas_apfs::fusion_set(bytes)?.map(|set| Member::ApfsFusion(FusionHalf { set })))
}

/// A device of a Btrfs filesystem that has several: one alone is not the volume. A filesystem on
/// one device is not a set.
fn probe_btrfs(bytes: &dyn BlockSource) -> Result<Option<atlas_btrfs::Member>> {
    // Only where the superblock has its magic: the reader also looks for the copies far into
    // the device.
    if !matches!(
        crate::fs::probe::probe(bytes),
        Ok(crate::fs::probe::Content::Btrfs)
    ) {
        return Ok(None);
    }
    match atlas_btrfs::probe_member(bytes) {
        Ok(member) if member.num_devices > 1 => Ok(Some(member)),
        Err(error @ (Error::Io { .. } | Error::AccessDenied { .. })) => Err(error),
        // Mounting it where it lies says what is wrong with it.
        _ => Ok(None),
    }
}

/// Whether ZFS labels still say what a device is. ZFS leaves the first 8 KiB of a device alone,
/// so a pool made over a filesystem keeps that filesystem's superblock and the labels must win;
/// a filesystem made over a pool can leave the two front labels (Linux's `mkfs` wipes them,
/// other formatters need not), and then the filesystem must win. A label at the end only a
/// device of a pool has; without one, the labels count only where no filesystem is recognised.
fn zfs_is_current(member: &atlas_zfs::Member, bytes: &dyn BlockSource) -> bool {
    member.end_labels
        || matches!(
            crate::fs::probe::probe(bytes),
            Ok(crate::fs::probe::Content::Unknown) | Err(_)
        )
}

/// Why a volume that carries ZFS labels may not be written, `None` when it carries none. This
/// covers a device that is listed as the filesystem found on it: with only the front labels left,
/// they are leftovers or the pool's end labels are damaged, and writing over a pool cannot be
/// undone. A label of transaction 0 is a device that was removed from its pool.
pub fn zfs_write_refusal(volume: &dyn BlockSource) -> Option<String> {
    let member = atlas_zfs::probe(volume).ok()??;
    let in_a_pool = !matches!(
        member.state,
        atlas_zfs::PoolState::Active | atlas_zfs::PoolState::Exported
    );
    (member.txg != 0 || in_a_pool).then(|| {
        "It carries ZFS labels, so it may belong to a ZFS pool, and writing could destroy that \
         pool. If they are left from an old pool, clear them (`zpool labelclear`) first"
            .to_owned()
    })
}

/// A Core Storage physical volume is a member only when its metadata lists others: a group on one
/// disk mounts where it lies.
fn probe_core_storage(source: &Arc<dyn BlockSource>) -> Result<Option<CoreStorageMember>> {
    let mut head = [0u8; 512];
    if source.len() < head.len() as u64 {
        return Ok(None);
    }
    source.read_at(0, &mut head)?;
    if !atlas_corestorage::is_core_storage(&head) {
        return Ok(None);
    }
    let opened = match atlas_corestorage::open(Arc::clone(source)) {
        Ok(opened) => opened,
        Err(error @ (Error::Io { .. } | Error::AccessDenied { .. })) => return Err(error),
        // Mounting it where it lies says what is wrong with it.
        Err(_) => return Ok(None),
    };
    Ok(opened.is_group().then(|| CoreStorageMember {
        group: opened.header().group_uuid,
        volume: opened.header().volume_uuid,
        listed: opened.group_members().to_vec(),
    }))
}

/// The member the whole disk is, if it is one, given its partition map when it has one. A
/// superblock that lies inside a partition belongs to that partition, not to the disk (a member
/// partition that ends where the disk ends would otherwise be read as a whole-disk member too).
/// A disk with partitions is never a whole-disk physical volume: LVM refuses such a disk, so a
/// label there is left over from before it was partitioned.
pub fn probe_whole(
    source: &Arc<dyn BlockSource>,
    map: Option<&PartitionMap>,
) -> Result<Option<Member>> {
    let Some(member) = probe(source)? else {
        return Ok(None);
    };
    let at = member.superblock_at();
    let covered = map.is_some_and(|map| match member.kind() {
        LayerKind::MdRaid => map.partitions.iter().any(|partition| {
            at >= partition.start && at.checked_sub(partition.start) < Some(partition.len)
        }),
        // ZFS puts a pool on a whole disk inside a partition it makes, so a label outside one
        // is left over.
        LayerKind::Lvm | LayerKind::Zfs => !map.partitions.is_empty(),
        // A dynamic disk and a pool member have a partition map by nature, and a disk with a
        // map does not start with a Core Storage or APFS superblock.
        LayerKind::Ldm | LayerKind::Spaces => false,
        LayerKind::CoreStorage | LayerKind::ApfsFusion | LayerKind::Btrfs => {
            !map.partitions.is_empty()
        }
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
    /// Members that are there but behind the others (Btrfs): they missed writes.
    pub stale: u32,
    /// Complete, degraded or unreadable.
    pub state: SetState,
    /// The assembled disk, when the layer makes one (MD) and it reads. It may carry a partition
    /// map.
    pub source: Option<Arc<dyn BlockSource>>,
    /// The named volumes, when the layer holds several (LVM), in the order its metadata lists.
    pub volumes: Vec<SetVolume>,
    /// The mounted volumes of a container that spans the members (Fusion Drive).
    pub containers: Vec<ContainerVolume>,
    /// The assembled disk for writing, from [`assemble_writable`] for an MD set that may be written.
    pub target: Option<Arc<dyn BlockTarget>>,
    /// Why the assembled disk may not be written (MD); `None` when it may.
    pub read_only: Option<String>,
    /// For a set that is described and not read (a ZFS pool): what it is made of.
    pub about: Option<About>,
}

/// A set that is only described.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct About {
    /// The usable size of what is known of it, in bytes.
    pub size: u64,
    /// What the user reads: its state, its layout and the missing devices.
    pub text: String,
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

/// Assembles an LVM set or a Dynamic Disk group over `members` opened for writing, giving each volume that may be written
/// a [`SetVolume::target`]. The members must all carry the same [`SetKey`], each on bytes the
/// caller has to itself. Nothing is written.
///
/// Fails with [`Error::ReadOnly`] for a layer that has no writer.
pub fn assemble_writable(members: &[(Member, Arc<dyn BlockTarget>)]) -> Result<Set> {
    let key = common_key(members.iter().map(|(member, _)| member))?;
    if key.kind == LayerKind::MdRaid {
        let md: Vec<(atlas_raid::Member, Arc<dyn BlockTarget>)> = members
            .iter()
            .filter_map(|(member, target)| match member {
                Member::Md(member) => Some((member.clone(), Arc::clone(target))),
                _ => None,
            })
            .collect();
        let name = members
            .first()
            .map_or_else(String::new, |(member, _)| member.set_name().to_owned());
        return Ok(md_set(key, name, atlas_raid::assemble_writable(&md)?));
    }
    if !key.kind.is_writable() {
        return Err(Error::ReadOnly {
            reason: "Disk Atlas does not write through this kind of set yet".into(),
        });
    }
    if key.kind == LayerKind::Ldm {
        let disks: Vec<(atlas_ldm::Member, Arc<dyn BlockTarget>)> = members
            .iter()
            .filter_map(|(member, target)| match member {
                Member::Ldm(member) => Some((member.clone(), Arc::clone(target))),
                _ => None,
            })
            .collect();
        return Ok(ldm_set(
            key,
            members.len(),
            atlas_ldm::assemble_writable(&disks)?,
        ));
    }
    let pvs: Vec<(atlas_lvm::Member, Arc<dyn BlockTarget>)> = members
        .iter()
        .filter_map(|(member, target)| match member {
            Member::Lvm(member) => Some((member.clone(), Arc::clone(target))),
            _ => None,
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

fn md_set(key: SetKey, name: String, array: atlas_raid::Array) -> Set {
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
    Set {
        key,
        name,
        level: array.level.label(),
        slots: array.slots,
        present: array.present,
        stale: 0,
        state,
        source: array.source,
        volumes: Vec::new(),
        containers: Vec::new(),
        target: array.target,
        read_only: array.why_not_writable,
        about: None,
    }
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
        stale: 0,
        state,
        source: None,
        volumes,
        containers: Vec::new(),
        target: None,
        read_only: None,
        about: None,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn ldm_set(key: SetKey, given: usize, group: atlas_ldm::DiskGroup) -> Set {
    let state = match group.state {
        atlas_ldm::State::Complete => SetState::Complete,
        _ => SetState::Degraded,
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
        level: "Dynamic Disks",
        slots: count(given.saturating_add(group.missing.len())),
        present: count(given),
        stale: 0,
        state,
        source: None,
        volumes,
        containers: Vec::new(),
        target: None,
        read_only: None,
        about: None,
    }
}

fn spaces_set(key: SetKey, sources: Vec<Arc<dyn BlockSource>>) -> Result<Set> {
    let pool = atlas_spaces::assemble(sources)?
        .into_iter()
        .find(|pool| hex(&pool.id) == key.id)
        .ok_or_else(|| Error::unsupported("a Storage Spaces pool that cannot be read"))?;
    let present = count(pool.disks.iter().filter(|disk| disk.present).count());
    let slots = count(pool.disks.len());
    let mut degraded = present < slots;
    let volumes = pool
        .spaces
        .into_iter()
        .map(|space| {
            let unavailable = match space.state {
                atlas_spaces::State::Complete => None,
                atlas_spaces::State::Degraded => {
                    degraded = true;
                    None
                }
                atlas_spaces::State::Unavailable(why) => Some(why.to_owned()),
            };
            SetVolume {
                name: space.name,
                len: space.size,
                source: space.source,
                unavailable,
                target: None,
                read_only: Some("Storage Spaces are read only in Disk Atlas".into()),
            }
        })
        .collect();
    Ok(Set {
        key,
        name: pool.name,
        level: "Storage Spaces",
        slots,
        present,
        stale: 0,
        state: if degraded {
            SetState::Degraded
        } else {
            SetState::Complete
        },
        source: None,
        volumes,
        containers: Vec::new(),
        target: None,
        read_only: None,
        about: None,
    })
}

/// A Btrfs filesystem over several devices. It is one volume, mounted by its own reader from
/// all of them: a missing device leaves what the others hold readable.
fn btrfs_set(key: SetKey, members: &[(Member, Arc<dyn BlockSource>)]) -> Result<Set> {
    // The newest superblock speaks for the filesystem.
    let newest = members
        .iter()
        .filter_map(|(member, _)| match member {
            Member::Btrfs(member) => Some(member),
            _ => None,
        })
        .max_by_key(|member| member.generation)
        .ok_or_else(|| Error::unsupported("a set with no members"))?;
    // An image of a device listed beside the device itself is the same device: the newest of
    // the copies is read.
    let mut devices: BTreeMap<u64, (u64, &Arc<dyn BlockSource>)> = BTreeMap::new();
    for (member, source) in members {
        if let Member::Btrfs(member) = member {
            let have = devices
                .entry(member.devid)
                .or_insert((member.generation, source));
            if member.generation > have.0 {
                *have = (member.generation, source);
            }
        }
    }
    let given = count(devices.len());
    let sources = devices
        .into_values()
        .map(|(_, source)| Arc::clone(source))
        .collect();
    let name = newest.label.clone();
    let slots = u32::try_from(newest.num_devices).unwrap_or(u32::MAX);
    let set = |present, stale, state, containers| Set {
        key,
        name: name.clone(),
        level: "Btrfs",
        slots,
        present,
        stale,
        state,
        source: None,
        volumes: Vec::new(),
        containers,
        target: None,
        read_only: None,
        about: None,
    };
    Ok(match atlas_btrfs::mount_devices(sources) {
        Ok(volume) => {
            let devices = volume.devices();
            let stale = count(devices.stale.len());
            let present = count(devices.open.len()).saturating_sub(stale);
            let state = if devices.is_complete() {
                SetState::Complete
            } else {
                SetState::Degraded
            };
            let mounted = ContainerVolume::new(
                name.clone(),
                None,
                crate::fs::VolumeState::Ready(Arc::new(volume)),
            );
            set(present, stale, state, vec![mounted])
        }
        Err(error) => set(
            given,
            0,
            SetState::Unreadable(error.to_string()),
            Vec::new(),
        ),
    })
}

/// A set that spans a Fusion Drive: its filesystems are mounted by the reader of its format.
fn fusion_set_of(key: SetKey, slots: u32, given: u32, containers: Vec<ContainerVolume>) -> Set {
    Set {
        key,
        name: String::new(),
        level: "Fusion Drive",
        slots,
        present: given.min(slots),
        stale: 0,
        state: if given < slots {
            SetState::Degraded
        } else {
            SetState::Complete
        },
        source: None,
        volumes: Vec::new(),
        containers,
        target: None,
        read_only: None,
        about: None,
    }
}

/// A ZFS pool as a set: nothing of it is read, so it is only described.
fn zfs_set(key: SetKey, pool: &atlas_zfs::Pool) -> Set {
    let state = match pool.health {
        atlas_zfs::Health::Complete => SetState::Complete,
        atlas_zfs::Health::Degraded => SetState::Degraded,
        atlas_zfs::Health::Unavailable => {
            SetState::Unreadable("too many of its devices are missing".into())
        }
    };
    let size = pool
        .vdevs
        .iter()
        .filter(|vdev| !vdev.log)
        .fold(0, |sum: u64, vdev| sum.saturating_add(vdev.size));
    Set {
        key,
        name: pool.name.clone(),
        level: "ZFS pool",
        slots: pool.devices,
        present: pool.present,
        stale: 0,
        state,
        source: None,
        volumes: Vec::new(),
        containers: Vec::new(),
        target: None,
        read_only: None,
        about: Some(About {
            size,
            text: zfs_description(pool),
        }),
    }
}

/// What the user reads about a pool.
fn zfs_description(pool: &atlas_zfs::Pool) -> String {
    use std::fmt::Write as _;

    let health = match pool.health {
        atlas_zfs::Health::Complete => "all devices present",
        atlas_zfs::Health::Degraded => "degraded",
        atlas_zfs::Health::Unavailable => "unavailable: too many devices are missing",
    };
    let exported = match pool.state {
        atlas_zfs::PoolState::Exported => ", exported",
        _ => "",
    };
    let mut text = format!(
        "ZFS datasets are not read yet.\n\nPool \u{201c}{}\u{201d} (GUID {}{exported}): {health}.",
        pool.name, pool.guid
    );
    // A host with no name says "(none)".
    if let Some(host) = pool.hostname.as_deref().filter(|host| *host != "(none)") {
        let _ = write!(text, "\nLast used on {host}.");
    }
    for vdev in &pool.vdevs {
        if vdev.disks.is_empty() {
            let _ = write!(text, "\nvdev {}: none of its devices is here", vdev.id);
            continue;
        }
        let disks: Vec<String> = vdev
            .disks
            .iter()
            .map(|disk| {
                let name = disk
                    .path
                    .clone()
                    .unwrap_or_else(|| format!("GUID {}", disk.guid));
                if disk.present {
                    name
                } else {
                    format!("{name} (missing)")
                }
            })
            .collect();
        let log = if vdev.log { " (log)" } else { "" };
        let _ = write!(text, "\n{}{log}: {}", vdev.name, disks.join(", "));
    }
    text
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
                    _ => None,
                })
                .collect();
            let array = atlas_raid::assemble(&md)?;
            Ok(md_set(key, first.set_name().to_owned(), array))
        }
        LayerKind::Lvm => {
            let pvs: Vec<(atlas_lvm::Member, Arc<dyn BlockSource>)> = members
                .iter()
                .filter_map(|(member, source)| match member {
                    Member::Lvm(member) => Some((member.clone(), Arc::clone(source))),
                    _ => None,
                })
                .collect();
            Ok(lvm_set(key, atlas_lvm::assemble(&pvs)?))
        }
        LayerKind::Ldm => {
            let disks: Vec<(atlas_ldm::Member, Arc<dyn BlockSource>)> = members
                .iter()
                .filter_map(|(member, source)| match member {
                    Member::Ldm(member) => Some((member.clone(), Arc::clone(source))),
                    _ => None,
                })
                .collect();
            Ok(ldm_set(key, disks.len(), atlas_ldm::assemble(&disks)?))
        }
        LayerKind::Spaces => spaces_set(
            key,
            members
                .iter()
                .map(|(_, source)| Arc::clone(source))
                .collect(),
        ),
        LayerKind::CoreStorage => {
            let slots = match first {
                Member::CoreStorage(member) => count(member.listed.len()),
                _ => 0,
            };
            let volumes = atlas_corestorage::mount_group(
                members
                    .iter()
                    .map(|(_, source)| Arc::clone(source))
                    .collect(),
                crate::fs::probe::mount_inside_core_storage,
            )?;
            Ok(fusion_set_of(key, slots, count(members.len()), volumes))
        }
        LayerKind::Zfs => {
            let devices: Vec<&atlas_zfs::Member> = members
                .iter()
                .filter_map(|(member, _)| match member {
                    Member::Zfs(member) => Some(&**member),
                    _ => None,
                })
                .collect();
            Ok(zfs_set(key, &atlas_zfs::assemble(&devices)?))
        }
        LayerKind::Btrfs => btrfs_set(key, members),
        LayerKind::ApfsFusion => match members {
            [(_, one), (_, other)] => {
                let volumes = atlas_apfs::mount_fusion(Arc::clone(one), Arc::clone(other))?;
                Ok(fusion_set_of(key, 2, 2, volumes))
            }
            [_] => Ok(Set {
                state: SetState::Unreadable(
                    "the other device of the Fusion Drive is missing (open the SSD and the hard drive together)"
                        .into(),
                ),
                ..fusion_set_of(key, 2, 1, Vec::new())
            }),
            _ => Err(Error::unsupported(
                "more than two devices say they belong to this Fusion Drive",
            )),
        },
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod write_tests;
