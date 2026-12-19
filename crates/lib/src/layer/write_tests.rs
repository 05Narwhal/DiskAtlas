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

/// The volume `name` of the two physical volumes that lie one after the other on `disk`.
fn writable_volume(disk: &Arc<dyn BlockTarget>, name: &str) -> Arc<dyn BlockTarget> {
    let members: Vec<(Member, Arc<dyn BlockTarget>)> = (0..2)
        .map(|n| {
            let pv: Arc<dyn BlockTarget> =
                Arc::new(WritableSlice::new(Arc::clone(disk), n * PV_LEN, PV_LEN).unwrap());
            (probe(&*pv).unwrap().expect("a PV"), pv)
        })
        .collect();
    let set = assemble_writable(&members).unwrap();
    assert_eq!(set.state, SetState::Complete);
    let volume = set.volumes.into_iter().find(|v| v.name == name).unwrap();
    assert_eq!(volume.read_only, None, "{name}");
    volume.target.expect("a target")
}

fn readable_volume(image: &[u8], name: &str) -> Arc<dyn BlockSource> {
    let disk: Arc<dyn BlockSource> = Arc::new(MemSource::new(image.to_vec()));
    let members: Vec<(Member, Arc<dyn BlockSource>)> = (0..2)
        .map(|n| {
            let pv: Arc<dyn BlockSource> =
                Arc::new(Slice::new(Arc::clone(&disk), n * PV_LEN, PV_LEN).unwrap());
            (probe(&*pv).unwrap().expect("a PV"), pv)
        })
        .collect();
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
        for mode in [CutMode::Fail, CutMode::DropSilently] {
            // Every state the writer can be cut into on a disk of its own.
            let mut known = std::collections::BTreeSet::new();
            let report = run_crash_cuts(
                mode,
                &mut || plain.clone(),
                &mut |disk| run(disk),
                &mut |_, left| {
                    let source = Arc::new(MemSource::new(left.to_vec()));
                    known.insert(state(source, &op, &own)?);
                    Ok(())
                },
            )
            .unwrap_or_else(|e| panic!("{}: {e}", op.name));
            assert!(report.is_clean(), "{} ({mode:?}), plain: {report}", op.name);
            // Through the striped volume, where one write can become several.
            let report = run_crash_cuts(
                mode,
                &mut || image.clone(),
                &mut |disk| run(writable_volume(&disk, "data")),
                &mut |_, left| {
                    let got = state(readable_volume(left, "data"), &op, &own)?;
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
    let member = probe(&*pv).unwrap().expect("a PV");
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
