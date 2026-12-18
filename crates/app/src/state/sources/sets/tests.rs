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
        key: leg(0).0.key(),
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
        key: one.key(),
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
