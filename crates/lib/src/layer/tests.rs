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
    (probe(&*source).unwrap().unwrap(), source)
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
        probe_whole(&*disk, Some(&map)).unwrap().is_none(),
        "it belongs to the partition"
    );
    let (disk, map) = partitioned(image.clone(), 8, 8);
    assert!(probe_whole(&*disk, Some(&map)).unwrap().is_some());
    assert!(probe_whole(&*source(image), None).unwrap().is_some());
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
    let alone = probe(&*source(pv.clone())).unwrap().expect("a PV");
    assert_eq!(alone.kind(), LayerKind::Lvm);
    let mut leg = Sb::new(Version::V090).image();
    leg[..4096].copy_from_slice(&pv[..4096]);
    let as_pv = atlas_lvm::probe(&*source(leg.clone())).unwrap();
    assert!(as_pv.is_some(), "the leg does read as a physical volume");
    let member = probe(&*source(leg)).unwrap().expect("a member");
    assert_eq!(member.kind(), LayerKind::MdRaid);
}

#[test]
fn a_disk_with_partitions_is_not_a_physical_volume() {
    let text = atlas_lvm::testing::text(1, [PV0, PV1], 2, 1);
    let pv = atlas_lvm::testing::pv(PV0, &text, 2 << 20, 0);
    assert!(probe_whole(&*source(pv.clone()), None).unwrap().is_some());
    let (disk, map) = partitioned(pv, 2048, 1024);
    assert!(probe_whole(&*disk, Some(&map)).unwrap().is_none());
}
