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

use atlas_raid::Version;
use atlas_raid::testing::Sb;

use super::*;
use crate::io::block::MemSource;

const PV0: &str = "PvZeroPvZeroPvZeroPvZeroPvZeroPv";
const PV1: &str = "PvOneePvOneePvOneePvOneePvOneePv";

fn source(bytes: Vec<u8>) -> Arc<dyn BlockSource> {
    Arc::new(MemSource::new(bytes))
}

fn member(change: impl FnOnce(&mut Sb)) -> (Member, Arc<dyn BlockSource>) {
    let mut sb = Sb::new(Version::V12);
    change(&mut sb);
    let source = source(sb.image());
    (probe(&source).unwrap().unwrap(), source)
}

/// `bytes` with an MBR holding one Linux partition of `count` sectors from sector `start`.
fn partitioned(mut bytes: Vec<u8>, start: u32, count: u32) -> (Arc<dyn BlockSource>, PartitionMap) {
    bytes[446..510].fill(0);
    bytes[450] = 0x83;
    bytes[454..458].copy_from_slice(&start.to_le_bytes());
    bytes[458..462].copy_from_slice(&count.to_le_bytes());
    bytes[510..512].copy_from_slice(&[0x55, 0xAA]);
    let disk = source(bytes);
    let map = crate::partition::read(&*disk).unwrap().expect("an MBR");
    (disk, map)
}

#[test]
fn a_superblock_inside_a_partition_does_not_make_the_disk_a_member() {
    // The member's 0.90 superblock is 192 KiB into a 256 KiB device.
    let image = Sb::new(Version::V090).image();
    let (disk, map) = partitioned(image.clone(), 256, 256);
    assert!(
        probe_whole(&disk, Some(&map)).unwrap().is_none(),
        "it belongs to the partition"
    );
    let (disk, map) = partitioned(image.clone(), 8, 8);
    assert!(probe_whole(&disk, Some(&map)).unwrap().is_some());
    assert!(probe_whole(&source(image), None).unwrap().is_some());
}

#[test]
fn members_are_grouped_by_set_and_assembled() {
    let one = member(|_| {});
    let two = member(|sb| {
        sb.number = 1;
        sb.role = 1;
        sb.device = [2; 16];
    });
    assert_eq!(one.0.key(), two.0.key());
    assert_eq!(one.0.set_name(), "data");
    assert_eq!(one.0.level(), "RAID 1");
    let set = assemble(&[one.clone(), two]).unwrap();
    assert_eq!(set.state, SetState::Complete);
    assert_eq!((set.present, set.slots), (2, 2));

    let degraded = assemble(std::slice::from_ref(&one)).unwrap();
    assert_eq!(degraded.state, SetState::Degraded);
    assert!(degraded.source.is_some());

    let other = member(|sb| sb.array = [9; 16]);
    assert_ne!(one.0.key(), other.0.key());
    assert!(assemble(&[one, other]).is_err());
}

#[test]
fn a_change_that_matters_changes_the_fingerprint() {
    let base = member(|_| {}).0.fingerprint();
    assert_eq!(member(|sb| sb.fill = 1).0.fingerprint(), base);
    assert_ne!(member(|sb| sb.events = 8).0.fingerprint(), base);
    assert_ne!(member(|sb| sb.recovery = Some(1)).0.fingerprint(), base);
    assert_ne!(
        member(|sb| sb.corrupt_checksum = true).0.fingerprint(),
        base
    );
}

/// A RAID 1 leg with its superblock at the end starts with the array's bytes: when those are a
/// physical volume, every leg reads as that volume too and must still be a RAID member.
#[test]
fn a_leg_that_also_reads_as_a_physical_volume_is_a_raid_member() {
    let text = atlas_lvm::testing::text(1, [PV0, PV1], 2, 1);
    let pv = atlas_lvm::testing::pv(PV0, &text, 2 << 20, 0);
    let alone = probe(&source(pv.clone())).unwrap().expect("a PV");
    assert_eq!(alone.kind(), LayerKind::Lvm);
    let mut leg = Sb::new(Version::V090).image();
    leg[..4096].copy_from_slice(&pv[..4096]);
    let as_pv = atlas_lvm::probe(&*source(leg.clone())).unwrap();
    assert!(as_pv.is_some(), "the leg does read as a physical volume");
    let member = probe(&source(leg)).unwrap().expect("a member");
    assert_eq!(member.kind(), LayerKind::MdRaid);
}

#[test]
fn a_disk_with_partitions_is_not_a_physical_volume() {
    let text = atlas_lvm::testing::text(1, [PV0, PV1], 2, 1);
    let pv = atlas_lvm::testing::pv(PV0, &text, 2 << 20, 0);
    assert!(probe_whole(&source(pv.clone()), None).unwrap().is_some());
    let (disk, map) = partitioned(pv, 2048, 1024);
    assert!(probe_whole(&disk, Some(&map)).unwrap().is_none());
}

/// Each of `disks` probed as a whole disk, with its bytes.
fn members(disks: Vec<Vec<u8>>) -> Vec<(Member, Arc<dyn BlockSource>)> {
    disks
        .into_iter()
        .map(|bytes| {
            let source = source(bytes);
            let map = crate::partition::read(&*source).ok().flatten();
            (
                probe_whole(&source, map.as_ref())
                    .unwrap()
                    .expect("a member"),
                source,
            )
        })
        .collect()
}

#[test]
fn dynamic_disks_are_one_group_and_can_be_written() {
    use atlas_ldm::testing::{Group, Vol, part};
    let group = Group::new(
        2,
        vec![Vol::concat(
            "Volume1",
            vec![part(0, 0, 40, 0), part(1, 0, 16, 40)],
        )],
    );
    let found = members(group.filled());
    assert_eq!(found[0].0.kind(), LayerKind::Ldm);
    assert_eq!(found[0].0.key(), found[1].0.key());
    let set = assemble(&found).unwrap();
    assert_eq!(set.state, SetState::Complete);
    assert_eq!((set.present, set.slots), (2, 2));
    assert_eq!(set.volumes[0].name, "Volume1");
    assert_eq!(set.volumes[0].source.as_ref().unwrap().len(), 56 * 512);
    let degraded = assemble(&found[..1]).unwrap();
    assert_eq!(degraded.state, SetState::Degraded);
    assert!(degraded.volumes[0].source.is_none());

    let targets: Vec<(Member, Arc<dyn BlockTarget>)> = found
        .iter()
        .zip(group.filled())
        .map(|((member, _), bytes)| {
            let target: Arc<dyn BlockTarget> = Arc::new(crate::io::block::MemTarget::new(bytes));
            (member.clone(), target)
        })
        .collect();
    let writable = assemble_writable(&targets).unwrap();
    assert!(writable.volumes[0].target.is_some());
}

#[test]
fn a_storage_spaces_pool_lists_its_spaces_read_only() {
    use atlas_spaces::testing::{Extent, Plan, pool};
    let extent = |copy, disk| Extent {
        first: 0,
        count: 1,
        column: 0,
        copy,
        disk,
        slab: 0,
        tier: None,
    };
    let mirror = Plan {
        resiliency: 2,
        size: 1 << 20,
        columns: 1,
        copies: 2,
        shift: 16,
        extents: vec![extent(0, 0), extent(1, 1)],
        tiers: Vec::new(),
        thin: false,
        cache: None,
    };
    let found = members(pool(2, &[mirror]));
    assert_eq!(found[0].0.kind(), LayerKind::Spaces);
    let set = assemble(&found).unwrap();
    assert_eq!(set.state, SetState::Complete);
    assert_eq!(set.volumes[0].len, 1 << 20);
    assert!(set.volumes[0].source.is_some());
    assert!(set.volumes[0].read_only.is_some());
    let degraded = assemble(&found[..1]).unwrap();
    assert_eq!(degraded.state, SetState::Degraded);
    assert!(degraded.volumes[0].source.is_some());
    let targets: Vec<(Member, Arc<dyn BlockTarget>)> = vec![(
        found[0].0.clone(),
        Arc::new(crate::io::block::MemTarget::new(vec![0; 4096])),
    )];
    assert!(assemble_writable(&targets).is_err());
}

#[test]
fn the_two_disks_of_a_core_storage_fusion_drive_mount_together() {
    use atlas_corestorage::testkit::{Spec, build_group};
    let found = members(build_group(&Spec::default(), 0).images);
    assert_eq!(found[0].0.kind(), LayerKind::CoreStorage);
    assert_eq!(found[0].0.key(), found[1].0.key());
    let set = assemble(&found).unwrap();
    assert_eq!(set.state, SetState::Complete);
    assert!(!set.containers.is_empty());
    let degraded = assemble(&found[..1]).unwrap();
    assert_eq!(degraded.state, SetState::Degraded);
    assert_eq!((degraded.present, degraded.slots), (1, 2));
}

#[test]
fn the_two_halves_of_an_apfs_fusion_drive_mount_together_and_are_never_written() {
    use atlas_apfs::fusion_testkit::{FusionOpts, make_fusion};
    use atlas_apfs::test_container::{ContainerBuilder, FsSpec, VolumeSpec};
    let mut fs = FsSpec::new();
    fs.file(2, "plain.txt", b"on the main device");
    let mut volume = VolumeSpec::new("Atlas");
    volume.fs = fs;
    let built = ContainerBuilder::new()
        .volumes(vec![volume])
        .free_blocks(16)
        .build();
    let pair = make_fusion(&built, &FusionOpts::default());
    let found = members(vec![pair.main, pair.tier2]);
    assert_eq!(found[0].0.kind(), LayerKind::ApfsFusion);
    assert_eq!(found[0].0.key(), found[1].0.key());
    let set = assemble(&found).unwrap();
    assert_eq!(set.containers.len(), 1);
    assert_eq!(set.containers[0].name, "Atlas");
    let half = assemble(&found[..1]).unwrap();
    assert!(matches!(half.state, SetState::Unreadable(_)));
    assert_eq!((half.present, half.slots), (1, 2));
    let targets: Vec<(Member, Arc<dyn BlockTarget>)> = vec![(
        found[0].0.clone(),
        Arc::new(crate::io::block::MemTarget::new(vec![0; 4096])),
    )];
    assert!(matches!(
        assemble_writable(&targets),
        Err(Error::ReadOnly { .. })
    ));
}

#[test]
fn a_mirror_is_written_through_both_legs_and_an_unclean_one_says_why_not() {
    use crate::io::block::MemTarget;
    let legs: Vec<(Member, Arc<dyn BlockTarget>)> = (0..2u8)
        .map(|n| {
            let mut sb = Sb::new(Version::V12);
            sb.number = u32::from(n);
            sb.role = u16::from(n);
            sb.device = [n + 1; 16];
            let leg = Arc::new(MemTarget::new(sb.image()));
            let as_source: Arc<dyn BlockSource> = leg.clone();
            (
                probe(&as_source).unwrap().unwrap(),
                leg as Arc<dyn BlockTarget>,
            )
        })
        .collect();
    let set = assemble_writable(&legs).unwrap();
    assert!(set.read_only.is_none());
    let target = set.target.clone().expect("a mirror may be written");
    target.write_at(1000, b"through both legs").unwrap();
    target.flush().unwrap();
    drop((target, set));
    // Each leg alone holds what was written, and the array is clean again.
    for (_, leg) in &legs {
        let member = atlas_raid::probe(&**leg).unwrap().unwrap();
        assert!(member.clean);
        let again =
            assemble(&[(Member::Md(member), Arc::clone(leg) as Arc<dyn BlockSource>)]).unwrap();
        let mut got = [0u8; 17];
        again.source.unwrap().read_at(1000, &mut got).unwrap();
        assert_eq!(&got, b"through both legs");
    }
    // A set read the ordinary way says whether it could be written.
    let pair: Vec<_> = (0..2u8)
        .map(|n| {
            member(|sb| {
                sb.clean = false;
                sb.number = u32::from(n);
                sb.role = u16::from(n);
                sb.device = [n + 1; 16];
            })
        })
        .collect();
    let set = assemble(&pair).unwrap();
    assert!(set.read_only.unwrap().contains("not shut down cleanly"));
}

#[test]
fn a_zfs_pool_is_described_and_leftover_labels_yield_to_a_filesystem() {
    use atlas_zfs::testing::{Device, group};
    let tree = group("raidz", 1, 0, 100, &[1, 2, 3]);
    let leg = |guid| Device::new(guid, 1, tree.clone()).image(2 << 20);
    let set = assemble(&members(vec![leg(1), leg(2)])).unwrap();
    assert_eq!((set.level, set.name.as_str()), ("ZFS pool", "tank"));
    assert_eq!((set.present, set.slots), (2, 3));
    assert_eq!(set.state, SetState::Degraded);
    assert!(set.source.is_none() && set.target.is_none() && set.volumes.is_empty());
    let text = &set.about.as_ref().expect("a description").text;
    assert!(text.starts_with("ZFS datasets are not read yet."), "{text}");
    assert!(
        text.contains("raidz1-0: /dev/disk1, /dev/disk2, /dev/disk3 (missing)"),
        "{text}"
    );

    // One device of three: too many are gone, and the layout still shows.
    let set = assemble(&members(vec![leg(1)])).unwrap();
    assert!(matches!(set.state, SetState::Unreadable(_)));
    assert!(set.about.is_some());

    // Another filesystem's boot sector over the device: with the labels at the end there too
    // the pool wins (ZFS keeps what lay in the first 8 KiB); with only the front ones left, the
    // filesystem does.
    let mut reused = leg(1);
    reused[3..11].copy_from_slice(b"NTFS    ");
    reused[11..13].copy_from_slice(&512u16.to_le_bytes());
    reused[13] = 8;
    reused[510..512].copy_from_slice(&[0x55, 0xAA]);
    assert!(probe(&source(reused.clone())).unwrap().is_some());
    let back = reused.len() - (512 << 10);
    reused[back..].fill(0);
    // It is listed as the filesystem then, and still not written.
    assert!(zfs_write_refusal(&*source(reused.clone())).is_some());
    assert!(zfs_write_refusal(&*source(vec![0u8; 2 << 20])).is_none());
    assert!(probe(&source(reused)).unwrap().is_none());
    // Front labels alone, and nothing else there: still a member.
    let mut front = leg(1);
    front[back..].fill(0);
    assert!(probe(&source(front)).unwrap().is_some());
}

#[test]
fn a_btrfs_set_names_a_device_that_is_behind_and_reads_one_copy_of_each() {
    use atlas_btrfs::test_image::{Behind, multi};
    // Read from its superblock alone, as the stale device's other bytes are junk.
    let member = |source: Arc<dyn BlockSource>| {
        let member = atlas_btrfs::probe_member(&*source).unwrap();
        (Member::Btrfs(member), source)
    };
    let one = member(multi("raid1", 1));
    let behind = member(Arc::new(Behind(multi("raid1", 2))));
    let set = assemble(&[one.clone(), behind.clone()]).unwrap();
    assert_eq!((set.present, set.stale, set.slots), (1, 1, 2));
    assert_eq!(set.state, SetState::Degraded);
    assert_eq!(set.containers.len(), 1);
    // A current copy of the device listed beside the old one is the one read.
    let current = member(multi("raid1", 2));
    let set = assemble(&[behind, one.clone(), current, one]).unwrap();
    assert_eq!((set.present, set.stale, set.slots), (2, 0, 2));
    assert_eq!(set.state, SetState::Complete);
}
