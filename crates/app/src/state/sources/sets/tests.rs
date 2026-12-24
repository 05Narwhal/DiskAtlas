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

use std::path::Path;

use atlas_raid::Version;
use atlas_raid::testing::Sb;
use disk_atlas_lib::io::block::MemSource;

use super::*;

fn no_cache() -> Arc<ChunkCache> {
    Arc::new(ChunkCache::new(1 << 20))
}

fn member(change: impl FnOnce(&mut Sb)) -> MemberAt {
    let mut sb = Sb::new(Version::V12);
    change(&mut sb);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(sb.image()));
    (layer::probe(&source).unwrap().unwrap(), source, 0)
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
        in_place: false,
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
        stale: 0,
        signature: String::new(),
        origins: Vec::new(),
        depth,
        parts: Vec::new(),
        spans: Vec::new(),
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
    let (one, _, _) = leg(0);
    assert!(member_text(&one).contains("\u{201c}data\u{201d}"));
    let set = |present| DiskSet {
        key: one.key().unwrap(),
        state: SetState::Degraded,
        present,
        slots: 2,
        stale: 0,
        signature: String::new(),
        origins: Vec::new(),
        depth: 1,
        parts: Vec::new(),
        spans: Vec::new(),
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
    (layer::probe(&source).unwrap().unwrap(), source, 0)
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
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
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
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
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
fn a_physical_volume_with_no_metadata_copy_is_listed_under_its_group() {
    let disks = [
        disk(1, SourceGroup::DiskImages, None),
        disk(2, SourceGroup::DiskImages, None),
    ];
    let image = atlas_lvm::testing::bare_pv(PV1, 4 << 20, 0xB2);
    let bare: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    let member = layer::probe(&bare).unwrap().unwrap();
    assert!(member.key().is_none());
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![pv(PV0, 0xA1)]);
    members.insert(DiskId(2), vec![(member, bare, 0)]);
    let wanted = wanted_sets(&members, &disks);
    assert_eq!(wanted.len(), 1);
    let (_, set) = scan_set(&wanted[0], &no_cache());
    assert_eq!((set.present, set.slots), (2, 2));
    assert_eq!(set.state, SetState::Complete);
    // It reads; nothing on that disk shows it still belongs to the group.
    let why = write_in(&set, 0, Some("ext"), false).unwrap_err();
    assert!(why.contains("no copy"), "{why}");
}

#[test]
fn a_physical_volume_in_no_group_makes_no_set() {
    // No metadata text: the label and an empty metadata area.
    let image = atlas_lvm::testing::pv(PV0, "", 4 << 20, 0);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    let member = layer::probe(&source).unwrap().unwrap();
    assert!(member.key().is_none());
    assert!(member_text(&member).starts_with("An LVM physical volume"));
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![(member, source, 0)]);
    assert!(wanted_sets(&members, &[disk(1, SourceGroup::DiskImages, None)]).is_empty());
}

/// An empty folder of this test's own.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("atlas-app-sets-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The built group on two image files, the metadata saying it may be written.
fn image_group(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let text = atlas_lvm::testing::text(1, [PV0, PV1], 2, 1)
        .replace("seqno = 1", "seqno = 1\nstatus = [\"READ\", \"WRITE\"]");
    [(PV0, 0xA1u8), (PV1, 0xB2)]
        .into_iter()
        .enumerate()
        .map(|(n, (id, fill))| {
            let path = dir.join(format!("pv{n}.img"));
            let image = atlas_lvm::testing::pv(id, &text, 4 << 20, fill);
            std::fs::write(&path, &image).unwrap();
            (path, image)
        })
        .collect()
}

/// The set the app makes of `images`, scanned the way an opened image is.
fn scanned(images: &[(PathBuf, Vec<u8>)]) -> (PreparedDisk, DiskSet) {
    let mut members = HashMap::new();
    let mut disks = Vec::new();
    for (n, (path, _)) in images.iter().enumerate() {
        let id = u32::try_from(n).unwrap() + 1;
        let mut listed = disk(id, SourceGroup::DiskImages, None);
        listed.path = path.clone();
        members.insert(DiskId(id), scan_image(path.clone(), &no_cache()).members);
        disks.push(listed);
    }
    let wanted = wanted_sets(&members, &disks);
    scan_set(&wanted[0], &no_cache())
}

#[test]
fn a_linear_volume_on_images_is_written_into_the_images_and_nowhere_else() {
    let dir = scratch("linear");
    let images = image_group(&dir);
    let (prepared, set) = scanned(&images);
    assert_eq!(prepared.volumes.len(), 1);
    let (target, offset) = write_in(&set, 0, Some("ext"), false).unwrap();
    assert_eq!((target.volume.as_str(), offset), ("data", 0));

    let volume = target.open_writable().unwrap();
    assert_eq!(volume.len(), 3 << 20);
    // Across the join: the last 512 bytes of the first disk's part, the first 512 of the second's.
    let join = 2 << 20;
    volume.write_at(join - 512, &[0x5A; 1024]).unwrap();
    volume.flush().unwrap();
    drop(volume);
    let mut back = [0u8; 1024];
    target
        .open_read()
        .unwrap()
        .read_at(join - 512, &mut back)
        .unwrap();
    assert_eq!(back, [0x5A; 1024]);
    // The data starts 1 MiB into each image.
    for (n, (path, before)) in images.iter().enumerate() {
        let mut want = before.clone();
        let at = if n == 0 { (3 << 20) - 512 } else { 1 << 20 };
        want[at..at + 512].fill(0x5A);
        assert!(std::fs::read(path).unwrap() == want, "image {n}");
    }

    // A set put together again shows what was written, not what was read when it was listed.
    let (again, _) = scanned(&images);
    assert_eq!(again.volumes.len(), 1);
}

#[test]
fn what_may_not_be_written_says_why() {
    let dir = scratch("refused");
    let images = image_group(&dir);
    let (_, set) = scanned(&images);
    let why = |set: &DiskSet, format, encrypted| write_in(set, 0, format, encrypted).unwrap_err();

    assert!(why(&set, Some("ext"), true).contains("encrypted"));
    assert!(why(&set, Some("APFS"), false).contains("APFS"));
    let mut physical = set.clone();
    physical.parts[1].group = SourceGroup::Disks;
    assert!(why(&physical, Some("ext"), false).contains("physical disk"));
    let mut nested = set.clone();
    nested.depth = 2;
    assert!(why(&nested, Some("ext"), false).contains("another set"));
    let mut refused = set.clone();
    refused.spans[0].read_only = Some("it holds a snapshot's changes".into());
    assert!(why(&refused, Some("ext"), false).contains("snapshot"));
    assert!(
        write_in(&set, 3 << 20, Some("ext"), false).is_err(),
        "past the volume"
    );

    // The images changed since they were listed: nothing is opened for writing.
    let (target, _) = write_in(&set, 0, Some("ext"), false).unwrap();
    let other = atlas_lvm::testing::pv(PV1, "", 4 << 20, 0);
    std::fs::write(&images[1].0, &other).unwrap();
    assert!(target.open_writable().is_err());
    assert!(std::fs::read(&images[1].0).unwrap() == other);
}

/// The two devices of an APFS Fusion Drive, each a whole image.
fn fusion_pair() -> [MemberAt; 2] {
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
    [pair.main, pair.tier2].map(|bytes| {
        let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes));
        (layer::probe(&source).unwrap().unwrap(), source, 0)
    })
}

#[test]
fn a_fusion_drive_lists_its_volumes_and_is_never_written() {
    let disks = [
        disk(1, SourceGroup::DiskImages, None),
        disk(2, SourceGroup::DiskImages, None),
    ];
    let [main, tier2] = fusion_pair();
    // The half on its own is never offered as APFS: that name would offer writing.
    assert_eq!(main.0.kind().member_format(), "Fusion Drive");
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![main]);
    members.insert(DiskId(2), vec![tier2]);
    let wanted = wanted_sets(&members, &disks);
    assert_eq!(wanted.len(), 1);
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
    assert_eq!(prepared.found.label, "Fusion Drive");
    let [row] = prepared.volumes.as_slice() else {
        panic!("one volume, got {}", prepared.volumes.len());
    };
    assert_eq!(row.plan.label, "Atlas");
    assert!(row.fs.is_some());
    assert_eq!(
        write_in(&set, row.plan.start, Some("APFS"), false).unwrap_err(),
        "Disk Atlas cannot write to a Fusion Drive yet"
    );

    members.remove(&DiskId(2));
    let wanted = wanted_sets(&members, &disks);
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
    assert_eq!(
        missing_text(&set).as_deref(),
        Some("1 of 2 members missing")
    );
    assert!(prepared.volumes.is_empty());
    assert!(prepared.whole.is_some());
}

#[test]
fn a_simple_dynamic_volume_on_images_can_be_written() {
    use atlas_ldm::testing::{Group, Vol, part};
    let dir = scratch("ldm");
    let group = Group::new(
        2,
        vec![Vol::concat(
            "Volume1",
            vec![part(0, 0, 40, 0), part(1, 0, 16, 40)],
        )],
    );
    let images: Vec<(PathBuf, Vec<u8>)> = group
        .filled()
        .into_iter()
        .enumerate()
        .map(|(n, image)| {
            let path = dir.join(format!("dyn{n}.img"));
            std::fs::write(&path, &image).unwrap();
            (path, image)
        })
        .collect();
    let (prepared, set) = scanned(&images);
    assert_eq!(prepared.volumes.len(), 1);
    assert_eq!(set.key.kind, LayerKind::Ldm);
    let (target, offset) = write_in(&set, 0, Some("NTFS"), false).unwrap();
    assert_eq!((target.volume.as_str(), offset), ("Volume1", 0));
    let volume = target.open_writable().unwrap();
    volume.write_at(0, &[0x5A; 512]).unwrap();
    volume.flush().unwrap();
    drop(volume);
    let mut back = [0u8; 512];
    target.open_read().unwrap().read_at(0, &mut back).unwrap();
    assert_eq!(back, [0x5A; 512]);
    // Only the first disk holds that sector.
    let (path, before) = &images[1];
    assert!(&std::fs::read(path).unwrap() == before);
}

#[test]
fn a_second_writer_never_opens_an_image_that_is_being_written() {
    let dir = scratch("shared");
    let images = image_group(&dir);
    let (_, set) = scanned(&images);
    let on = |id: u32, group: SourceGroup, path: &Path, set: Option<DiskSet>| {
        let mut disk = disk(id, group, set);
        disk.path = path.to_path_buf();
        disk
    };
    let image = SourceGroup::DiskImages;
    let group = on(9, image, Path::new("layer://lvm/a"), Some(set.clone()));
    let second = on(10, image, Path::new("layer://md/b"), Some(set));
    let member = on(1, image, &images[0].0, None);
    let elsewhere = on(3, image, &dir.join("other.img"), None);
    let physical = on(4, SourceGroup::Disks, &images[0].0, None);
    let twice = |mine, theirs| opens_an_image_twice(mine, theirs);
    assert!(twice((&group, None), (&second, None)));
    assert!(twice((&group, None), (&member, None)));
    assert!(twice((&member, None), (&group, None)));
    assert!(!twice((&group, None), (&elsewhere, None)));
    assert!(!twice((&physical, None), (&physical, None)));
    // Two partitions of a qcow2 or sparse image, and two APFS containers on it, are two writers.
    let (hfs, later) = (Some((40, false)), Some((4096, false)));
    let (apfs, other_apfs) = (Some((40, true)), Some((4096, true)));
    assert!(twice((&member, hfs), (&member, later)));
    assert!(twice((&member, apfs), (&member, other_apfs)));
    assert!(twice((&member, apfs), (&member, later)));
    // The volumes of one APFS container share theirs.
    assert!(!twice((&member, apfs), (&member, apfs)));
    // Two partitions of a raw image or fixed VHD share the file and move nothing.
    let mut plain = on(5, image, &images[0].0, None);
    plain.in_place = true;
    assert!(!twice((&plain, hfs), (&plain, later)));
    assert!(!twice((&plain, apfs), (&plain, other_apfs)));
    // The same bytes, a source that is not one volume, or a set over the image: still two.
    assert!(twice((&plain, hfs), (&plain, hfs)));
    assert!(twice((&plain, None), (&plain, later)));
    assert!(twice((&plain, hfs), (&group, None)));
    assert!(twice((&group, None), (&plain, hfs)));
}

#[test]
fn a_mirror_on_images_is_written_into_both_and_an_unclean_one_says_why_not() {
    let dir = scratch("mirror");
    let make = |clean: bool| -> Vec<(PathBuf, Vec<u8>)> {
        (0..2u8)
            .map(|n| {
                let mut sb = Sb::new(Version::V12);
                sb.number = u32::from(n);
                sb.role = u16::from(n);
                sb.device = [n + 1; 16];
                sb.clean = clean;
                let path = dir.join(format!("leg{n}-{clean}.img"));
                let image = sb.image();
                std::fs::write(&path, &image).unwrap();
                (path, image)
            })
            .collect()
    };
    let clean = make(true);
    let (_, set) = scanned(&clean);
    let (target, offset) = write_in(&set, 0, Some("ext"), false).unwrap();
    assert_eq!((target.volume.as_str(), offset), ("", 0));
    let bytes = target.open_writable().unwrap();
    bytes.write_at(4096, b"both legs").unwrap();
    bytes.flush().unwrap();
    drop(bytes);
    for (path, _) in &clean {
        let leg = std::fs::read(path).unwrap();
        let start = 64 * 512 + 4096;
        assert_eq!(&leg[start..start + 9], b"both legs");
    }

    let (_, dirty) = scanned(&make(false));
    let why = write_in(&dirty, 0, Some("ext"), false).unwrap_err();
    assert!(why.contains("not shut down cleanly"), "{why}");
}

#[test]
fn a_zfs_pool_lists_its_vdevs_with_what_is_missing() {
    use atlas_zfs::testing::{Device, group};
    let tree = group("mirror", 0, 0, 100, &[1, 2]);
    let source: Arc<dyn BlockSource> =
        Arc::new(MemSource::new(Device::new(1, 1, tree).image(2 << 20)));
    let member = layer::probe(&source).unwrap().unwrap();
    assert!(member_text(&member).contains("ZFS pool \u{201c}tank\u{201d}"));
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![(member, source, 0)]);
    let disks = [disk(1, SourceGroup::DiskImages, None)];
    let wanted = wanted_sets(&members, &disks);
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
    assert_eq!(prepared.found.label, "tank (ZFS pool, degraded)");
    assert_eq!(set.state, SetState::Degraded);
    assert!(prepared.volumes.is_empty());
    let Some(Availability::Failed(why)) = &prepared.whole else {
        panic!("a pool is not read");
    };
    assert!(
        why.contains("mirror-0: /dev/disk1, /dev/disk2 (missing)"),
        "{why}"
    );
    assert!(why.starts_with("ZFS datasets are not read yet."), "{why}");
    assert!(write_in(&set, 0, None, false).unwrap_err().contains("ZFS"));
}

/// LVM inside LUKS: the group is written only through LUKS, so opening it without the password
/// is refused and nothing is opened for writing on the ciphertext.
#[test]
fn a_set_on_an_unlocked_volume_is_opened_only_with_the_password() {
    let disks = [
        disk(1, SourceGroup::DiskImages, None),
        disk(2, SourceGroup::DiskImages, None),
    ];
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![pv(PV0, 0xA1)]);
    members.insert(DiskId(2), vec![pv(PV1, 0xB2)]);
    let mut wanted = wanted_sets(&members, &disks);
    for part in &mut wanted[0].parts {
        part.sealed = true;
    }
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
    assert_eq!(prepared.found.label, "vg (LVM)");
    let (target, _) = target_in(&set, 0).expect("a volume at the start");
    assert!(target.sealed());
    assert!(target.open_read().is_err() && target.open_writable().is_err());
}

/// A device of the kernel-made Btrfs volume of two devices that keeps both copies of everything.
fn btrfs(devid: usize) -> MemberAt {
    let source: Arc<dyn BlockSource> = atlas_btrfs::test_image::multi("raid1", devid);
    (layer::probe(&source).unwrap().expect("a member"), source, 0)
}

#[test]
fn btrfs_devices_make_one_volume_that_says_what_is_missing_or_behind() {
    // A filesystem on one device is no set.
    let alone: Arc<dyn BlockSource> = atlas_btrfs::test_image::load("tiny");
    assert!(layer::probe(&alone).unwrap().is_none());
    let disks = [
        disk(1, SourceGroup::DiskImages, None),
        disk(2, SourceGroup::DiskImages, None),
    ];
    let mut members = HashMap::new();
    members.insert(DiskId(1), vec![btrfs(1)]);
    members.insert(DiskId(2), vec![btrfs(2)]);
    let wanted = wanted_sets(&members, &disks);
    assert_eq!(wanted.len(), 1);
    let (prepared, mut set) = scan_set(&wanted[0], &no_cache());
    assert_eq!(prepared.found.label, "raid1 (Btrfs)");
    assert_eq!((set.present, set.stale, set.slots), (2, 0, 2));
    assert_eq!(missing_text(&set), None);
    let [row] = prepared.volumes.as_slice() else {
        panic!("one volume, got {}", prepared.volumes.len());
    };
    assert_eq!(
        (row.plan.label.as_str(), row.plan.format),
        ("raid1", "Btrfs")
    );
    assert!(row.fs.is_some() && row.availability.is_browsable());
    assert!(write_in(&set, 0, Some("Btrfs"), false).is_err());

    // Behind rather than missing is said as such.
    (set.present, set.stale) = (1, 1);
    assert_eq!(
        missing_text(&set).as_deref(),
        Some("1 of 2 members out of date")
    );

    members.remove(&DiskId(2));
    let wanted = wanted_sets(&members, &disks);
    let (prepared, set) = scan_set(&wanted[0], &no_cache());
    assert_eq!(prepared.found.label, "raid1 (Btrfs, degraded)");
    assert_eq!(
        missing_text(&set).as_deref(),
        Some("1 of 2 members missing")
    );
    assert!(prepared.volumes[0].availability.is_browsable());
}
