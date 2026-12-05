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

//! Writing HFS+ through a Core Storage logical volume (Y4 C4): the release bar's standard
//! operations on a synthetic physical volume with an encrypted logical volume, each cut at every
//! point and in every way, and the ignored runs on scratch copies of the published samples.
//! The outside check of the samples is `y4-c\scripts\c4-check.sh` (libfvde, `fsck.hfsplus`).

use std::sync::Arc;

use atlas_corestorage::testkit::{Spec, build};
use atlas_fs_core::testkit::{CutMode, ops, run_crash_cuts};

use crate::error::Error;
use crate::fs::FileSystem;
use crate::fs::hfsplus::check::check;
use crate::fs::hfsplus::journal;
use crate::fs::hfsplus::test_blank::{Blank, BlankJournal, blank};
use crate::fs::hfsplus::volume_header::read_header;
use crate::fs::writable::{
    corestorage_write_check, mount_corestorage_writable, mount_writable,
    unlock_corestorage_writable,
};
use crate::io::block::{BlockSource, BlockTarget, MemSource, MemTarget};

const PASS: &str = "correct horse";
/// 4 MiB of HFS+ blocks of 4096 bytes.
const HFS_BLOCKS: u32 = 1024;

/// A journaled HFS+ volume holding what `op` sets up, inside a physical volume whose logical
/// volume is encrypted (or not).
fn prepared(op: &ops::Op, blocks: u32, encrypted: bool) -> Vec<u8> {
    let empty = blank(&Blank {
        total_blocks: blocks,
        journal: Some(BlankJournal::default()),
        ..Blank::default()
    });
    let hfs = Arc::new(MemTarget::new(empty));
    let fs = mount_writable(hfs.clone(), crate::fs::probe::Content::HfsPlus, 0).unwrap();
    op.prepare(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);
    build(&Spec {
        payload: hfs.snapshot(),
        lv_blocks: u64::from(blocks),
        encrypted,
        ..Spec::default()
    })
    .image
}

fn mount(
    target: Arc<dyn BlockTarget>,
    encrypted: bool,
) -> crate::error::Result<Arc<dyn FileSystem>> {
    mount_corestorage_writable(target, 0, encrypted.then_some(PASS), 0)
}

/// The bytes of logical volume 0 of the physical volume `image`, decrypted by the reader.
fn logical_bytes(image: &[u8], encrypted: bool) -> Result<Vec<u8>, String> {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image.to_vec()));
    let cs = atlas_corestorage::open(source).map_err(|e| format!("open: {e}"))?;
    let v = cs.volumes().first().ok_or("no volume")?;
    let lv = if encrypted {
        v.unlock(PASS)
    } else {
        v.open_plain()
    }
    .map_err(|e| format!("unlock: {e}"))?;
    let mut out = vec![0u8; usize::try_from(lv.len()).unwrap()];
    lv.read_at(0, &mut out).map_err(|e| format!("read: {e}"))?;
    Ok(out)
}

/// What an image left by a cut must be, as macOS would see it: the physical volume intact, the
/// logical volume's HFS+ sound (journal replayed), and the files from before the operation or
/// from after it.
fn judge(op: &ops::Op, own: &[String], image: &[u8], encrypted: bool) -> Result<(), String> {
    let bytes = logical_bytes(image, encrypted)?;
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes));
    let header = read_header(&*source).map_err(|e| format!("header: {e}"))?;
    let opened = journal::open(Arc::clone(&source), 0, &header).map_err(|e| format!("{e}"))?;
    let report = check(opened.device);
    // A cut volume is still marked mounted, which the checker says.
    if let Some(problem) = report
        .problems
        .iter()
        .find(|problem| !problem.contains("not cleanly unmounted"))
    {
        return Err(format!("check: {problem}"));
    }
    let fs = crate::fs::hfsplus::mount(source).map_err(|e| format!("mount: {e}"))?;
    let before = ops::verify(&fs, &op.before(), true, own);
    let after = ops::verify(&fs, &op.after(), true, own);
    if before.is_empty() || after.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "neither the files before ({before:?}) nor after ({after:?})"
        ))
    }
}

fn own_names(encrypted: bool) -> Vec<String> {
    let nothing = ops::Op {
        name: "nothing",
        setup: Vec::new(),
        steps: Vec::new(),
        heavy: false,
    };
    let fs = mount(
        Arc::new(MemTarget::new(prepared(&nothing, HFS_BLOCKS, encrypted))),
        encrypted,
    )
    .unwrap();
    ops::top_names(fs.as_ref()).unwrap()
}

#[test]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_in_an_encrypted_logical_volume() {
    let own = own_names(true);
    let mut cuts = 0;
    let mut writes = 0;
    for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
        let image = prepared(&op, HFS_BLOCKS, true);
        for mode in [CutMode::Fail, CutMode::DropSilently, CutMode::TearSector] {
            let report = run_crash_cuts(
                mode,
                &mut || image.clone(),
                &mut |target| {
                    let fs = mount(target, true)?;
                    op.run(fs.as_ref())?;
                    fs.writer().expect("writable").close()
                },
                &mut |_, left| judge(&op, &own, left, true),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", op.name));
            assert!(report.writes > 0, "{}", op.name);
            assert!(report.is_clean(), "{} ({mode:?}): {report}", op.name);
            cuts += report.points.len();
            writes += report.writes;
        }
    }
    eprintln!("C4 crash cuts: {cuts} cuts, {writes} writes in the uncut runs");
    assert!(cuts > 100, "{cuts} cuts, {writes} writes");
}

#[test]
fn the_same_through_an_unencrypted_logical_volume() {
    let own = own_names(false);
    for op in ops::standard(4096)
        .into_iter()
        .filter(|op| !op.heavy)
        .filter(|op| {
            matches!(
                op.name,
                "create-one-block" | "rename-in-place" | "overwrite-grow"
            )
        })
    {
        let image = prepared(&op, HFS_BLOCKS, false);
        let report = run_crash_cuts(
            CutMode::TearSector,
            &mut || image.clone(),
            &mut |target| {
                let fs = mount(target, false)?;
                op.run(fs.as_ref())?;
                fs.writer().expect("writable").close()
            },
            &mut |_, left| judge(&op, &own, left, false),
        )
        .unwrap_or_else(|e| panic!("{}: {e}", op.name));
        assert!(report.is_clean(), "{}: {report}", op.name);
    }
}

/// A large file written into an encrypted logical volume: whole runs through the threaded
/// cipher, read back by a fresh reader and checked.
#[test]
fn a_large_file_reads_back_through_a_fresh_unlock() {
    let blocks = 20_000;
    let op = ops::standard(4096)
        .into_iter()
        .find(|op| op.name == "create-large")
        .unwrap();
    let image = prepared(&op, blocks, true);
    let target = Arc::new(MemTarget::new(image.clone()));
    let own = {
        let fs = mount(Arc::new(MemTarget::new(image)), true).unwrap();
        ops::top_names(fs.as_ref()).unwrap()
    };
    let fs = mount(target.clone(), true).unwrap();
    op.run(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);
    let bytes = logical_bytes(&target.snapshot(), true).unwrap();
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes));
    let report = check(Arc::clone(&source));
    assert!(report.is_clean(), "{report}");
    let fs = crate::fs::hfsplus::mount(source).unwrap();
    let wrong = ops::verify(&fs, &op.after(), true, &own);
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn the_api_asks_for_the_secret_and_says_why_a_volume_is_not_written() {
    let op = ops::Op {
        name: "nothing",
        setup: Vec::new(),
        steps: Vec::new(),
        heavy: false,
    };
    let image = prepared(&op, HFS_BLOCKS, true);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image.clone()));
    let seen = corestorage_write_check(source).unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].encrypted && seen[0].refusal.is_none(), "{seen:?}");
    let target = || Arc::new(MemTarget::new(image.clone())) as Arc<dyn BlockTarget>;
    assert!(matches!(
        unlock_corestorage_writable(target(), 0, None),
        Err(Error::WrongPassword)
    ));
    assert!(matches!(
        unlock_corestorage_writable(target(), 0, Some("wrong")),
        Err(Error::WrongPassword)
    ));
    assert!(matches!(
        unlock_corestorage_writable(target(), 7, Some(PASS)),
        Err(Error::ReadOnly { .. })
    ));
    // A volume of something else is not written.
    let other = build(&Spec::default()).image;
    let err = mount_corestorage_writable(Arc::new(MemTarget::new(other)), 0, Some(PASS), 0);
    assert!(
        matches!(err, Err(Error::ReadOnly { .. })),
        "{:?}",
        err.err()
    );
}

// The published samples: scratch copies, never the originals.

const SCRATCH: &str = "X:/disk-atlas-testing/y4-c/c4";
const FILE_VAULT: &str = "X:/disk-atlas-testing/y4-c/images/corestorage/fvde-pv.raw";
const PLAIN: &str =
    "X:/disk-atlas-testing/y4-c/samples/dfvfs-cs_single_volume/cs_single_volume.raw";

/// The steps every sample run does: a folder, files of several sizes, an overwrite, a rename into
/// the folder and a removal.
fn sample_steps() -> (Vec<ops::Step>, Vec<ops::Step>) {
    let data = |len, seed| ops::Data { len, seed };
    let path = String::from;
    let first = vec![
        ops::Step::Folder(path("c4-folder")),
        ops::Step::Create(path("c4-folder/three-megabytes.bin"), data(3 << 20, 11)),
        ops::Step::Create(path("c4-small.txt"), data(100, 12)),
        ops::Step::Create(path("c4-empty"), data(0, 13)),
        ops::Step::Create(path("c4-grows"), data(5000, 14)),
        ops::Step::Create(path("c4-moves"), data(70_000, 15)),
        ops::Step::Create(path("c4-removed"), data(9000, 16)),
    ];
    let second = vec![
        ops::Step::Overwrite(path("c4-grows"), data(1 << 20, 17)),
        ops::Step::Rename(path("c4-moves"), path("c4-folder/moved")),
        ops::Step::Remove(path("c4-removed")),
    ];
    (first, second)
}

/// Writes `sample` (a scratch copy) through a fresh mount, in two sessions, then checks it with
/// our check and a fresh reader, and writes the expect file for the outside check.
fn write_sample(sample: &str, name: &str, secret: Option<&str>) {
    use crate::io::file::FileTarget;
    std::fs::create_dir_all(SCRATCH).unwrap();
    let copy = format!("{SCRATCH}/{name}.raw");
    std::fs::copy(sample, &copy).unwrap();
    let open = || -> Arc<dyn BlockTarget> { Arc::new(FileTarget::open(copy.as_ref()).unwrap()) };
    let (first, second) = sample_steps();
    let all = ops::Op {
        name: "sample",
        setup: Vec::new(),
        steps: first.iter().chain(second.iter()).cloned().collect(),
        heavy: false,
    };
    let tree = all.after();
    for (i, steps) in [first, second].into_iter().enumerate() {
        let fs = mount_corestorage_writable(open(), 0, secret, 0)
            .unwrap_or_else(|e| panic!("mount {name} (session {i}): {e}"));
        for step in &steps {
            ops::perform(fs.as_ref(), step).unwrap_or_else(|e| panic!("{step:?}: {e}"));
        }
        fs.writer().unwrap().close().unwrap();
    }
    // Our check on the logical volume, read by the plain reader after a fresh unlock.
    let source: Arc<dyn BlockSource> = Arc::new(FileTarget::open(copy.as_ref()).unwrap());
    let cs = atlas_corestorage::open(source).unwrap();
    let v = &cs.volumes()[0];
    let lv = match secret {
        Some(s) => v.unlock(s).unwrap(),
        None => v.open_plain().unwrap(),
    };
    let lv: Arc<dyn BlockSource> = Arc::new(lv);
    // Our reader's view of the whole volume, for the byte comparison with libfvde's export.
    let mut whole = vec![0u8; usize::try_from(lv.len()).unwrap()];
    lv.read_at(0, &mut whole).unwrap();
    std::fs::write(format!("{SCRATCH}/{name}.lv"), &whole).unwrap();
    drop(whole);
    let report = check(Arc::clone(&lv));
    assert!(report.is_clean(), "{name}: {report}");
    let fs = crate::fs::hfsplus::mount(lv).unwrap();
    let wrong = ops::verify(&fs, &tree, false, &[]);
    assert!(wrong.is_empty(), "{name}: {wrong:?}");
    std::fs::write(
        format!("{SCRATCH}/{name}.expect.json"),
        tree.expect_json(name, "hfsplus", &["c4-removed".into(), "c4-moves".into()]),
    )
    .unwrap();
}

#[test]
#[ignore = "writes a scratch copy of the FileVault 2 sample, then `y4-c\\scripts\\c4-check.sh`"]
fn file_vault_sample_written_by_us() {
    write_sample(FILE_VAULT, "fvde-written", Some("fvde-TEST"));
}

#[test]
#[ignore = "writes a scratch copy of the unencrypted Core Storage sample"]
fn plain_sample_written_by_us() {
    write_sample(PLAIN, "plain-written", None);
}

/// The cuts of a 64 MiB file, which the cipher writes as runs of 4 MiB: a cut can fall between the
/// runs of one write of the logical volume, a state no other test reaches. Our check judges every
/// cut; every sixth replayed logical volume is also written to `c4/cuts` for the outside check
/// (`y4-c\scripts\c4-cuts-fsck.sh`: `fsck.hfsplus -n -f`).
#[test]
#[allow(clippy::print_stderr)]
#[ignore = "writes about 1 GB of replayed volumes to X:/disk-atlas-testing/y4-c/c4/cuts"]
fn cuts_between_the_runs_of_a_large_write_are_sound() {
    let blocks = 20_000;
    let op = ops::standard(4096)
        .into_iter()
        .find(|op| op.name == "create-large")
        .unwrap();
    let image = prepared(&op, blocks, true);
    let own = {
        let fs = mount(Arc::new(MemTarget::new(image.clone())), true).unwrap();
        ops::top_names(fs.as_ref()).unwrap()
    };
    let dir = format!("{SCRATCH}/cuts");
    std::fs::create_dir_all(&dir).unwrap();
    for mode in [CutMode::Fail, CutMode::TearSector] {
        let mut seen = 0u32;
        let report = run_crash_cuts(
            mode,
            &mut || image.clone(),
            &mut |target| {
                let fs = mount(target, true)?;
                op.run(fs.as_ref())?;
                fs.writer().expect("writable").close()
            },
            &mut |after, left| {
                judge(&op, &own, left, true)?;
                seen += 1;
                if seen % 6 == 1 {
                    let bytes = logical_bytes(left, true)?;
                    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes));
                    let header = read_header(&*source).map_err(|e| format!("header: {e}"))?;
                    let opened = journal::open(source, 0, &header).map_err(|e| format!("{e}"))?;
                    let mut whole = vec![0u8; usize::try_from(opened.device.len()).unwrap()];
                    opened
                        .device
                        .read_at(0, &mut whole)
                        .map_err(|e| format!("{e}"))?;
                    let name = format!("{dir}/{mode:?}-{after:05}.lv");
                    std::fs::write(name, whole).map_err(|e| format!("{e}"))?;
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(report.is_clean(), "{mode:?}: {report}");
        eprintln!(
            "C4 large-write cuts ({mode:?}): {} cuts of {} writes",
            report.points.len(),
            report.writes
        );
    }
}
