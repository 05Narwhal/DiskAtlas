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

//! ext4 written through a linear and a striped LVM volume, on groups `lvm` made
//! (`DISK_ATLAS_LVM_FIXTURES`, without it these do nothing). With `DISK_ATLAS_LVM_OUT` the written
//! physical volumes and what they must hold are left there for Linux to check.

use std::path::PathBuf;
use std::sync::Arc;

use atlas_fs_core::testkit::ops::{self, Data, Op, Step};
use atlas_fs_core::testkit::{CutMode, run_crash_cuts};

use super::*;
use crate::fs::probe::Content;
use crate::fs::writable::mount_writable;
use crate::io::block::{MemSource, MemTarget, Slice, WritableSlice};

/// The fixtures' physical volumes are this long, their data starting after the first MiB.
const PV_LEN: u64 = 16 << 20;
const DATA_AT: usize = 1 << 20;

fn fixture(case: &str) -> Option<Vec<Vec<u8>>> {
    let dir = PathBuf::from(std::env::var("DISK_ATLAS_LVM_FIXTURES").ok()?);
    Some(
        (0..2)
            .map(|n| std::fs::read(dir.join(format!("{case}-{n}.img"))).unwrap())
            .collect(),
    )
}

/// The volume `name` of the two physical volumes that lie one after the other on `disk`, put
/// together for writing.
fn assembled_for_writing(disk: &Arc<dyn BlockTarget>, name: &str) -> SetVolume {
    let members: Vec<(Member, Arc<dyn BlockTarget>)> = (0..2)
        .map(|n| {
            let pv: Arc<dyn BlockTarget> =
                Arc::new(WritableSlice::new(Arc::clone(disk), n * PV_LEN, PV_LEN).unwrap());
            (
                probe(&(pv.clone() as Arc<dyn BlockSource>))
                    .unwrap()
                    .expect("a PV"),
                pv,
            )
        })
        .collect();
    let mut members = members;
    adopt_orphans(&mut members.iter_mut().map(|(m, _)| m).collect::<Vec<_>>());
    let set = assemble_writable(&members).unwrap();
    assert_eq!(set.state, SetState::Complete);
    set.volumes.into_iter().find(|v| v.name == name).unwrap()
}

fn writable_volume(disk: &Arc<dyn BlockTarget>, name: &str) -> Arc<dyn BlockTarget> {
    let volume = assembled_for_writing(disk, name);
    assert_eq!(volume.read_only, None, "{name}");
    volume.target.expect("a target")
}

fn readable_volume(image: &[u8], name: &str) -> Arc<dyn BlockSource> {
    let disk: Arc<dyn BlockSource> = Arc::new(MemSource::new(image.to_vec()));
    let members: Vec<(Member, Arc<dyn BlockSource>)> = (0..2)
        .map(|n| {
            let pv: Arc<dyn BlockSource> =
                Arc::new(Slice::new(Arc::clone(&disk), n * PV_LEN, PV_LEN).unwrap());
            (probe(&pv).unwrap().expect("a PV"), pv)
        })
        .collect();
    let mut members = members;
    adopt_orphans(&mut members.iter_mut().map(|(m, _)| m).collect::<Vec<_>>());
    let set = assemble(&members).unwrap();
    let volume = set.volumes.into_iter().find(|v| v.name == name).unwrap();
    volume.source.expect("readable")
}

fn all_of(source: &dyn BlockSource) -> Vec<u8> {
    let mut bytes = vec![0u8; usize::try_from(source.len()).unwrap()];
    source.read_at(0, &mut bytes).unwrap();
    bytes
}

fn writes(big: u64) -> Op {
    let data = |len, seed| Data { len, seed };
    let at = |path: &str| path.to_owned();
    Op {
        name: "through-lvm",
        setup: Vec::new(),
        steps: vec![
            Step::Folder(at("by-atlas")),
            Step::Create(at("by-atlas/one"), data(1, 11)),
            Step::Create(at("by-atlas/stripes"), data(3 * 64 * 1024 + 5, 12)),
            Step::Create(at("by-atlas/big"), data(big, 13)),
            Step::Create(at("by-atlas/goes"), data(300_000, 14)),
            Step::Overwrite(at("by-atlas/one"), data(70_000, 15)),
            Step::Rename(at("by-atlas/stripes"), at("moved")),
            Step::Remove(at("by-atlas/goes")),
        ],
        heavy: false,
    }
}

#[test]
fn ext4_written_through_lvm_reads_back_and_changes_nothing_else() {
    // (case, the other volume of the group, size of the big file)
    for (case, other, big) in [("lin2", "second", 12 << 20), ("str2", "plain", 6 << 20)] {
        let Some(pvs) = fixture(case) else { return };
        let before: Vec<u8> = pvs.concat();
        let target = Arc::new(MemTarget::new(before.clone()));
        let disk: Arc<dyn BlockTarget> = target.clone();
        let volume = writable_volume(&disk, "data");
        let original = all_of(&*volume);
        let neighbour = all_of(&*readable_volume(&before, other));

        let op = writes(big);
        let fs = mount_writable(Arc::clone(&volume), Content::Ext, 0).unwrap();
        let own = ops::top_names(fs.as_ref()).unwrap();
        op.run(fs.as_ref()).unwrap();
        fs.writer().unwrap().close().unwrap();
        drop(fs);

        let after = target.snapshot();
        let read = crate::fs::ext::mount(readable_volume(&after, "data")).unwrap();
        let problems = ops::verify(&read, &op.after(), true, &own);
        assert!(problems.is_empty(), "{case}: {problems:?}");
        assert!(
            all_of(&*readable_volume(&after, other)) == neighbour,
            "{case}: the other volume"
        );
        for n in 0..2 {
            let start = n * PV_LEN as usize;
            assert!(
                after[start..start + DATA_AT] == before[start..start + DATA_AT],
                "{case}: the label and metadata of PV {n}"
            );
        }
        // Both disks were written, so both legs were used.
        for n in 0..2 {
            let range = n * PV_LEN as usize..(n + 1) * PV_LEN as usize;
            assert!(after[range.clone()] != before[range], "{case}: PV {n}");
        }
        if let Ok(out) = std::env::var("DISK_ATLAS_LVM_OUT") {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).unwrap();
            for (n, pv) in after.chunks(PV_LEN as usize).enumerate() {
                std::fs::write(out.join(format!("{case}-{n}.img")), pv).unwrap();
            }
            let absent = ["by-atlas/goes".to_owned(), "by-atlas/stripes".to_owned()];
            std::fs::write(
                out.join(format!("{case}.expect.json")),
                op.after().expect_json(case, "ext", &absent),
            )
            .unwrap();
        }
        // Putting the volume's own bytes back must give the disks back as they were: nothing
        // outside the volume was touched.
        volume.write_at(0, &original).unwrap();
        assert!(
            target.snapshot() == before,
            "{case}: a byte outside the volume moved"
        );
    }
}

/// What a cut volume holds, told apart by how it differs from before and after the operation.
/// Creating a file takes more than one transaction, so a cut can leave states between the two.
fn state(volume: Arc<dyn BlockSource>, op: &Op, own: &[String]) -> Result<String, String> {
    let fs = crate::fs::ext::mount(volume).map_err(|e| format!("mount: {e}"))?;
    let was = ops::verify(&fs, &op.before(), true, own);
    let is = ops::verify(&fs, &op.after(), true, own);
    Ok(format!("{was:?} / {is:?}"))
}

#[test]
fn a_cut_during_a_write_through_a_striped_volume_leaves_no_state_a_plain_disk_does_not() {
    let Some(pvs) = fixture("str2") else { return };
    let base: Vec<u8> = pvs.concat();
    let mut cuts = 0;
    for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
        if op.name == "create-large" {
            continue;
        }
        // The volume with what the operation needs, and the names it already had.
        let ready = Arc::new(MemTarget::new(base.clone()));
        let disk: Arc<dyn BlockTarget> = ready.clone();
        let fs = mount_writable(writable_volume(&disk, "data"), Content::Ext, 0).unwrap();
        // The fixture's own `folder` would collide with the operations' names.
        for gone in ["folder/note.txt", "folder"] {
            ops::perform(fs.as_ref(), &Step::Remove(gone.to_owned())).unwrap();
        }
        let own = ops::top_names(fs.as_ref()).unwrap();
        op.prepare(fs.as_ref()).unwrap();
        fs.writer().unwrap().close().unwrap();
        drop(fs);
        let image = ready.snapshot();
        let plain = all_of(&*readable_volume(&image, "data"));
        let run = |volume: Arc<dyn BlockTarget>| {
            let fs = mount_writable(volume, Content::Ext, 0)?;
            op.run(fs.as_ref())?;
            fs.writer().expect("writable").close()
        };
        for mode in [CutMode::Fail, CutMode::DropSilently, CutMode::TearSector] {
            let tear = matches!(mode, CutMode::TearSector);
            // Every state the writer can be cut into on a disk of its own.
            let mut known = std::collections::BTreeSet::new();
            let report = run_crash_cuts(
                mode,
                &mut || plain.clone(),
                &mut |disk| run(disk),
                &mut |_, left| {
                    let source = Arc::new(MemSource::new(left.to_vec()));
                    known.insert(if tear {
                        state(source, &op, &own).unwrap_or_else(|e| e)
                    } else {
                        state(source, &op, &own)?
                    });
                    Ok(())
                },
            )
            .unwrap_or_else(|e| panic!("{}: {e}", op.name));
            // A torn sector breaks ext's own superblock checksum on a plain disk too: that is
            // the ext writer's, and only the difference through the volume is looked at.
            if !tear {
                assert!(report.is_clean(), "{} ({mode:?}), plain: {report}", op.name);
            }
            // Through the striped volume, where one write can become several.
            let report = run_crash_cuts(
                mode,
                &mut || image.clone(),
                &mut |disk| run(writable_volume(&disk, "data")),
                &mut |_, left| {
                    let got = if tear {
                        state(readable_volume(left, "data"), &op, &own).unwrap_or_else(|e| e)
                    } else {
                        state(readable_volume(left, "data"), &op, &own)?
                    };
                    if known.contains(&got) {
                        Ok(())
                    } else {
                        Err(format!("a state no plain disk shows: {got}"))
                    }
                },
            )
            .unwrap_or_else(|e| panic!("{}: {e}", op.name));
            assert!(report.writes > 0, "{}", op.name);
            assert!(report.is_clean(), "{} ({mode:?}): {report}", op.name);
            cuts += report.points.len();
        }
    }
    assert!(cuts > 100, "{cuts}");
}

/// A physical volume inside a GPT partition: every write goes through the partition's offset, so
/// both copies of the partition table and everything around the partition must stay as they were.
#[test]
fn a_volume_on_a_partition_writes_inside_the_partition_and_nowhere_else() {
    let Ok(dir) = std::env::var("DISK_ATLAS_LVM_FIXTURES") else {
        return;
    };
    let before = std::fs::read(PathBuf::from(dir).join("gptpv-0.img")).unwrap();
    let le64 = |at: usize| u64::from_le_bytes(before[at..at + 8].try_into().unwrap());
    assert_eq!(&before[512..520], b"EFI PART");
    let entries = usize::try_from(le64(512 + 72)).unwrap() * 512;
    let (first, last) = (le64(entries + 32), le64(entries + 40));
    let (start, len) = (first * 512, (last - first + 1) * 512);
    assert!(start > 0 && start + len < before.len() as u64);

    let target = Arc::new(MemTarget::new(before.clone()));
    let disk: Arc<dyn BlockTarget> = target.clone();
    let pv: Arc<dyn BlockTarget> = Arc::new(WritableSlice::new(disk, start, len).unwrap());
    let member = probe(&(pv.clone() as Arc<dyn BlockSource>))
        .unwrap()
        .expect("a PV");
    let set = assemble_writable(&[(member, pv)]).unwrap();
    assert_eq!(set.state, SetState::Complete);
    let volume = set.volumes.into_iter().find(|v| v.name == "data").unwrap();
    assert_eq!(volume.read_only, None);
    let volume = volume.target.expect("a target");
    let original = all_of(&*volume);

    let op = writes(3 << 20);
    let fs = mount_writable(Arc::clone(&volume), Content::Ext, 0).unwrap();
    let own = ops::top_names(fs.as_ref()).unwrap();
    op.run(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);

    let after = target.snapshot();
    let at = usize::try_from(start).unwrap();
    let lv = at + DATA_AT..at + DATA_AT + original.len();
    assert!(after[..lv.start] == before[..lv.start], "before the volume");
    assert!(after[lv.end..] == before[lv.end..], "after the volume");
    assert!(
        after[lv.clone()] != before[lv.clone()],
        "nothing was written"
    );
    let read = crate::fs::ext::mount(Arc::new(
        Slice::new(
            Arc::new(MemSource::new(after.clone())),
            lv.start as u64,
            original.len() as u64,
        )
        .unwrap(),
    ) as Arc<dyn BlockSource>)
    .unwrap();
    let problems = ops::verify(&read, &op.after(), true, &own);
    assert!(problems.is_empty(), "{problems:?}");
    if let Ok(out) = std::env::var("DISK_ATLAS_LVM_OUT") {
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("gptpv-0.img"), &after).unwrap();
    }
    volume.write_at(0, &original).unwrap();
    assert!(
        target.snapshot() == before,
        "a byte outside the volume moved"
    );
}

/// The members of a group that are fixed VHD files: the volume is written through the image
/// stack, and neither footer is ever touched.
#[test]
fn a_group_on_fixed_vhd_members_is_written_through_and_the_footers_stay() {
    use crate::fs::writable::open_image_writable;
    let Some(pvs) = fixture("lin2") else { return };
    let footer = |size: u64| {
        let mut f = vec![0u8; 512];
        f[..8].copy_from_slice(b"conectix");
        f[8..12].copy_from_slice(&2u32.to_be_bytes());
        f[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        f[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        f[40..48].copy_from_slice(&size.to_be_bytes());
        f[48..56].copy_from_slice(&size.to_be_bytes());
        f[60..64].copy_from_slice(&2u32.to_be_bytes());
        let sum = !f.iter().fold(0u32, |s, b| s.wrapping_add(u32::from(*b)));
        f[64..68].copy_from_slice(&sum.to_be_bytes());
        f
    };
    let dir = std::env::temp_dir().join(format!("atlas-lvm-vhd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut paths = Vec::new();
    for (n, pv) in pvs.iter().enumerate() {
        let mut file = pv.clone();
        file.extend_from_slice(&footer(PV_LEN));
        let path = dir.join(format!("pv{n}.vhd"));
        std::fs::write(&path, &file).unwrap();
        paths.push(path);
    }
    let op = writes(2 << 20);
    let own = {
        let members: Vec<(Member, Arc<dyn BlockTarget>)> = paths
            .iter()
            .map(|path| {
                let pv = open_image_writable(path, 0, PV_LEN).unwrap();
                (
                    probe(&(Arc::clone(&pv) as Arc<dyn BlockSource>))
                        .unwrap()
                        .expect("a PV"),
                    pv,
                )
            })
            .collect();
        let set = assemble_writable(&members).unwrap();
        let volume = set.volumes.into_iter().find(|v| v.name == "data").unwrap();
        assert_eq!(volume.read_only, None);
        let volume = volume.target.expect("a target");
        let fs = mount_writable(Arc::clone(&volume), Content::Ext, 0).unwrap();
        let own = ops::top_names(fs.as_ref()).unwrap();
        op.run(fs.as_ref()).unwrap();
        fs.writer().unwrap().close().unwrap();
        drop(fs);
        own
    };

    let files: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
    for (n, file) in files.iter().enumerate() {
        assert_eq!(file.len() as u64, PV_LEN + 512);
        assert!(file[PV_LEN as usize..] == footer(PV_LEN)[..], "footer {n}");
        assert!(
            file[..DATA_AT] == pvs[n][..DATA_AT],
            "label and metadata {n}"
        );
    }
    let flat: Vec<u8> = files
        .iter()
        .flat_map(|f| f[..PV_LEN as usize].to_vec())
        .collect();
    let read = crate::fs::ext::mount(readable_volume(&flat, "data")).unwrap();
    let problems = ops::verify(&read, &op.after(), true, &own);
    assert!(problems.is_empty(), "{problems:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A VHDX (or any format that cannot be written) as a member leaves the whole group refused.
#[test]
fn a_member_in_a_format_that_cannot_be_written_is_refused_before_anything_opens() {
    use crate::fs::writable::image_write_check;
    let dir = std::env::temp_dir().join(format!("atlas-lvm-vhdx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pv.vhdx");
    let mut file = vec![0u8; 1 << 20];
    file[..8].copy_from_slice(b"vhdxfile");
    std::fs::write(&path, &file).unwrap();
    assert!(image_write_check(&path).is_err());
    assert!(crate::fs::writable::open_image_writable(&path, 0, 1 << 20).is_err());
    assert!(std::fs::read(&path).unwrap() == file, "the file changed");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The members of a group are sparse qcow2 files: the writes allocate clusters in each image, and
/// the group reads back through the qcow2 reader (`lin2q-N.qcow2`, made by `qemu-img convert`).
#[test]
fn a_group_on_qcow2_members_is_written_through_and_reads_back() {
    use crate::fs::writable::open_image_writable;
    let Ok(dir) = std::env::var("DISK_ATLAS_LVM_FIXTURES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    if !dir.join("lin2q-0.qcow2").exists() {
        return;
    }
    let work = std::env::temp_dir().join(format!("atlas-lvm-qcow2-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let paths: Vec<PathBuf> = (0..2)
        .map(|n| {
            let path = work.join(format!("lin2q-{n}.qcow2"));
            std::fs::copy(dir.join(format!("lin2q-{n}.qcow2")), &path).unwrap();
            path
        })
        .collect();
    let op = writes(6 << 20);
    let own = {
        let mut members: Vec<(Member, Arc<dyn BlockTarget>)> = paths
            .iter()
            .map(|path| {
                let pv = open_image_writable(path, 0, PV_LEN).unwrap();
                (
                    probe(&(Arc::clone(&pv) as Arc<dyn BlockSource>))
                        .unwrap()
                        .expect("a PV"),
                    pv,
                )
            })
            .collect();
        adopt_orphans(&mut members.iter_mut().map(|(m, _)| m).collect::<Vec<_>>());
        let set = assemble_writable(&members).unwrap();
        let volume = set.volumes.into_iter().find(|v| v.name == "data").unwrap();
        assert_eq!(volume.read_only, None);
        let fs = mount_writable(volume.target.expect("a target"), Content::Ext, 0).unwrap();
        let own = ops::top_names(fs.as_ref()).unwrap();
        op.run(fs.as_ref()).unwrap();
        fs.writer().unwrap().close().unwrap();
        own
    };

    // Read back through the qcow2 reader, whole PVs end to end.
    let flat: Vec<u8> = paths
        .iter()
        .flat_map(|path| {
            let image = crate::image::open(path).unwrap();
            let mut bytes = vec![0u8; usize::try_from(image.source.len()).unwrap()];
            image.source.read_at(0, &mut bytes).unwrap();
            bytes
        })
        .collect();
    assert_eq!(flat.len() as u64, 2 * PV_LEN);
    let read = crate::fs::ext::mount(readable_volume(&flat, "data")).unwrap();
    let problems = ops::verify(&read, &op.after(), true, &own);
    assert!(problems.is_empty(), "{problems:?}");
    if let Ok(out) = std::env::var("DISK_ATLAS_LVM_OUT") {
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        for (n, path) in paths.iter().enumerate() {
            std::fs::copy(path, out.join(format!("lin2q-{n}.qcow2"))).unwrap();
        }
        let absent = ["by-atlas/goes".to_owned(), "by-atlas/stripes".to_owned()];
        std::fs::write(
            out.join("lin2q.expect.json"),
            op.after().expect_json("lin2q", "ext", &absent),
        )
        .unwrap();
    }
    std::fs::remove_dir_all(&work).unwrap();
}

/// The second physical volume keeps no metadata copy: the group reads through the first's text,
/// and none of it is written, since nothing on the second shows that it still belongs there.
#[test]
fn a_group_with_a_pv_that_keeps_no_metadata_reads_and_is_not_written() {
    let Some(pvs) = fixture("nomda") else { return };
    let image = pvs.concat();
    crate::fs::ext::mount(readable_volume(&image, "data")).unwrap();
    let disk: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(image));
    let volume = assembled_for_writing(&disk, "data");
    assert!(volume.target.is_none());
    assert!(volume.read_only.expect("a reason").contains("no copy"));
}

/// The set of the members held by the image files at `paths`, opened as the app opens them.
fn mirror_of(paths: &[PathBuf]) -> Set {
    use crate::fs::writable::open_image_writable;
    let members: Vec<(Member, Arc<dyn BlockTarget>)> = paths
        .iter()
        .map(|path| {
            let len = crate::image::open(path).unwrap().source.len();
            let leg = open_image_writable(path, 0, len).unwrap();
            let member = probe(&(Arc::clone(&leg) as Arc<dyn BlockSource>))
                .unwrap()
                .expect("an MD member");
            (member, leg)
        })
        .collect();
    assemble_writable(&members).unwrap()
}

/// What each image file holds as a disk, read through its own format's reader.
fn disks_of(paths: &[PathBuf]) -> Vec<Vec<u8>> {
    paths
        .iter()
        .map(|path| all_of(crate::image::open(path).unwrap().source.as_ref()))
        .collect()
}

/// A RAID 1 `mdadm` made, its members as fixed VHD files and as sparse qcow2 files
/// (`r1v12wq-N.qcow2`, made by `qemu-img convert`): written through the image stack, the array
/// reads back what was written and both superblocks end clean. With `DISK_ATLAS_MD_OUT` the
/// written members and what they must hold are left there for Linux to check.
#[test]
fn a_mirror_on_vhd_and_qcow2_members_is_written_through() {
    let Ok(dir) = std::env::var("DISK_ATLAS_MD_LEVELS") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let footer = |size: u64| {
        let mut f = vec![0u8; 512];
        f[..8].copy_from_slice(b"conectix");
        f[8..12].copy_from_slice(&2u32.to_be_bytes());
        f[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        f[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        f[40..48].copy_from_slice(&size.to_be_bytes());
        f[48..56].copy_from_slice(&size.to_be_bytes());
        f[60..64].copy_from_slice(&2u32.to_be_bytes());
        let sum = !f.iter().fold(0u32, |s, b| s.wrapping_add(u32::from(*b)));
        f[64..68].copy_from_slice(&sum.to_be_bytes());
        f
    };
    let work = std::env::temp_dir().join(format!("atlas-md-images-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    for (name, ext) in [("mdvhd", "vhd"), ("mdqcow", "qcow2")] {
        let paths: Vec<PathBuf> = (0..2)
            .map(|n| {
                let path = work.join(format!("{name}-{n}.{ext}"));
                if ext == "vhd" {
                    let mut file = std::fs::read(dir.join(format!("r1v12w-{n}.img"))).unwrap();
                    let size = file.len() as u64;
                    file.extend_from_slice(&footer(size));
                    std::fs::write(&path, file).unwrap();
                } else {
                    let from = dir.join(format!("r1v12wq-{n}.qcow2"));
                    std::fs::copy(from, &path).unwrap();
                }
                path
            })
            .collect();
        let mut model = {
            let set = mirror_of(&paths);
            let target = set.target.clone().expect("a target");
            let mut model = all_of(&*(Arc::clone(&target) as Arc<dyn BlockSource>));
            for (k, at) in [0, model.len() / 3, model.len() - 70_000]
                .into_iter()
                .enumerate()
            {
                let data = vec![0xC0 + k as u8; 70_000];
                target.write_at(at as u64, &data).unwrap();
                model[at..at + data.len()].copy_from_slice(&data);
            }
            target.flush().unwrap();
            model
        };
        let again = mirror_of(&paths);
        assert_eq!(again.read_only, None, "{name}: not clean after writing");
        let target = again.target.clone().expect("a target");
        assert!(
            all_of(&*(Arc::clone(&target) as Arc<dyn BlockSource>)) == model,
            "{name}"
        );
        drop((target, again));
        let disks = disks_of(&paths);
        if let Ok(out) = std::env::var("DISK_ATLAS_MD_OUT") {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join(format!("{name}.model")), &model).unwrap();
            for (n, (path, disk)) in paths.iter().zip(&disks).enumerate() {
                if ext == "vhd" {
                    std::fs::write(out.join(format!("{name}-{n}.img")), disk).unwrap();
                } else {
                    // Linux converts this itself, so qemu reads what was written too.
                    std::fs::copy(path, out.join(format!("{name}-{n}.qcow2"))).unwrap();
                }
            }
        }
        model.clear();
    }
    std::fs::remove_dir_all(&work).unwrap();
}
