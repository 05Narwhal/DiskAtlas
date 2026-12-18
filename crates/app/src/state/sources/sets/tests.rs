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
use disk_atlas_lib::io::block::MemSource;

use super::*;

fn member(change: impl FnOnce(&mut Sb)) -> MemberAt {
    let mut sb = Sb::new(Version::V12);
    change(&mut sb);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(sb.image()));
    (layer::probe(&*source).unwrap().unwrap(), source)
}

fn leg(number: u32) -> MemberAt {
    member(|sb| {
        sb.number = number;
        sb.role = number as u16;
        sb.device = [number as u8 + 1; 16];
    })
}

fn disk(id: u32, group: SourceGroup, set: Option<DiskSet>) -> Disk {
    Disk {
        id: DiskId(id),
        group,
        label: format!("disk {id}").into(),
        path: PathBuf::from(format!("disk{id}")),
        size: 1 << 20,
        removable: false,
        bus: Bus::Other,
        optical: false,
        burner: false,
        media_present: true,
        scheme: None,
        unallocated: 0,
        volumes: Vec::new(),
        whole: None,
        portable: None,
        set,
    }
}

#[test]
fn legs_on_two_disks_make_one_wanted_set_and_a_missing_leg_changes_its_signature() {
    let disks = [
        disk(1, SourceGroup::DiskImages, None),
        disk(2, SourceGroup::Disks, None),
    ];
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![leg(0)]);
    members.insert(DiskId(2), vec![leg(1)]);
    let both = wanted_sets(&members, &disks);
    assert_eq!(both.len(), 1);
    assert_eq!(both[0].members.len(), 2);
    // A physical disk among the members lists the set with the disks.
    assert_eq!(both[0].group, SourceGroup::Disks);
    assert_eq!(both[0].origins, [DiskId(1), DiskId(2)]);

    members.remove(&DiskId(2));
    let one = wanted_sets(&members, &disks);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].group, SourceGroup::DiskImages);
    assert_ne!(one[0].signature, both[0].signature);
}

#[test]
fn a_set_nested_too_deep_is_not_put_together() {
    let set = |depth| DiskSet {
        key: leg(0).0.key().unwrap(),
        state: SetState::Complete,
        present: 2,
        slots: 2,
        signature: String::new(),
        origins: Vec::new(),
        depth,
    };
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![leg(0)]);
    let ok = [disk(1, SourceGroup::DiskImages, Some(set(MAX_DEPTH - 1)))];
    assert_eq!(wanted_sets(&members, &ok).len(), 1);
    let deep = [disk(1, SourceGroup::DiskImages, Some(set(MAX_DEPTH)))];
    assert!(wanted_sets(&members, &deep).is_empty());
}

#[test]
fn sets_and_members_are_described_in_words() {
    assert_eq!(
        set_label("data", "RAID 1", &SetState::Complete),
        "data (RAID 1)"
    );
    assert_eq!(
        set_label("data", "RAID 1", &SetState::Degraded),
        "data (RAID 1, degraded)"
    );
    assert_eq!(
        set_label("", "RAID 1", &SetState::Degraded),
        "RAID 1 (degraded)"
    );
    let (one, _) = leg(0);
    assert!(member_text(&one).contains("\u{201c}data\u{201d}"));
    let set = |present| DiskSet {
        key: one.key().unwrap(),
        state: SetState::Degraded,
        present,
        slots: 2,
        signature: String::new(),
        origins: Vec::new(),
        depth: 1,
    };
    assert_eq!(
        missing_text(&set(1)).as_deref(),
        Some("1 of 2 members missing")
    );
    assert_eq!(missing_text(&set(2)), None);
}

#[test]
fn a_leg_is_never_mounted_as_the_filesystem_it_starts_with() {
    // A 1.2 superblock sits 4 KiB in: the first sector is free to look like a filesystem. The
    // member is found before anything else reads the disk.
    let mut sb = Sb::new(Version::V12);
    sb.fill = 0;
    let mut bytes = sb.image();
    bytes[510..512].copy_from_slice(&[0x55, 0xAA]);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes));
    let layout = lay_out(&source, "leg", true);
    let [volume] = layout.volumes.as_slice() else {
        panic!("one volume, got {}", layout.volumes.len());
    };
    assert!(volume.member.is_some());
    assert_eq!(volume.format, "Linux RAID");
    // With the search off (a disc), it is the plain probe again.
    let layout = lay_out(&source, "leg", false);
    assert!(layout.volumes.iter().all(|volume| volume.member.is_none()));
}

const PV0: &str = "PvZeroPvZeroPvZeroPvZeroPvZeroPv";
const PV1: &str = "PvOneePvOneePvOneePvOneePvOneePv";

/// A physical volume of the built group: one volume `data`, two extents on the first disk and one
/// on the second. `fill` is what the disk's extents hold.
fn pv(id: &str, fill: u8) -> MemberAt {
    let text = atlas_lvm::testing::text(1, [PV0, PV1], 2, 1);
    let image = atlas_lvm::testing::pv(id, &text, 4 << 20, fill);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    (layer::probe(&*source).unwrap().unwrap(), source)
}

#[test]
fn a_volume_group_lists_its_volumes_and_says_when_a_disk_is_missing() {
    let disks = [
        disk(1, SourceGroup::DiskImages, None),
        disk(2, SourceGroup::DiskImages, None),
    ];
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![pv(PV0, 0xA1)]);
    members.insert(DiskId(2), vec![pv(PV1, 0xB2)]);
    let wanted = wanted_sets(&members, &disks);
    assert_eq!(wanted.len(), 1);
    let (prepared, set) = scan_set(&wanted[0]);
    assert_eq!(prepared.found.label, "vg (LVM)");
    assert_eq!(prepared.found.size, 3 << 20);
    assert_eq!((set.present, set.slots), (2, 2));
    let [row] = prepared.volumes.as_slice() else {
        panic!("one volume, got {}", prepared.volumes.len());
    };
    assert_eq!(row.plan.label, "data");
    assert_eq!((row.plan.start, row.plan.len), (0, 3 << 20));

    members.remove(&DiskId(2));
    let wanted = wanted_sets(&members, &disks);
    let (prepared, set) = scan_set(&wanted[0]);
    assert_eq!(set.state, SetState::Degraded);
    assert_eq!(
        missing_text(&set).as_deref(),
        Some("1 of 2 members missing")
    );
    let [row] = prepared.volumes.as_slice() else {
        panic!("one volume, got {}", prepared.volumes.len());
    };
    let Availability::Failed(why) = &row.availability else {
        panic!("a volume with a disk missing has nothing to mount");
    };
    assert_eq!(
        why.as_ref(),
        "This volume cannot be read: a disk it uses is missing."
    );
}

#[test]
fn a_physical_volume_in_no_group_makes_no_set() {
    // No metadata text: the label and an empty metadata area.
    let image = atlas_lvm::testing::pv(PV0, "", 4 << 20, 0);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    let member = layer::probe(&*source).unwrap().unwrap();
    assert!(member.key().is_none());
    assert!(member_text(&member).starts_with("An LVM physical volume"));
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![(member, source)]);
    assert!(wanted_sets(&members, &[disk(1, SourceGroup::DiskImages, None)]).is_empty());
}
