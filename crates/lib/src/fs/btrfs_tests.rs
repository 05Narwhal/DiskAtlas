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
//! Btrfs tests that need the app engine (the probe), so they cannot live in
//! the `atlas-btrfs` crate.

use std::sync::Arc;

use crate::fs::btrfs::test_image::load;
use crate::fs::probe::{self, Content};
use crate::io::block::BlockSource;

#[test]
fn probe_finds_and_mounts_btrfs() {
    let source: Arc<dyn BlockSource> = load("tiny");
    assert_eq!(probe::probe(&*source).unwrap(), Content::Btrfs);
    match probe::mount(source, Content::Btrfs).unwrap() {
        Some(probe::Mount::Volume(fs)) => assert_eq!(fs.info().format, Some("Btrfs")),
        _ => panic!("expected a volume"),
    }
}

#[test]
fn the_write_check_reads_only_and_refuses_what_is_not_btrfs() {
    use crate::fs::writable::btrfs_write_check;
    let zeros: Arc<dyn BlockSource> = Arc::new(crate::io::block::MemTarget::new(vec![0; 1 << 20]));
    assert!(btrfs_write_check(zeros).is_err());
    // A kernel-made fixture passes the check, which never writes (its view has no writable bytes).
    let tiny: Arc<dyn BlockSource> = load("tiny");
    btrfs_write_check(tiny).unwrap();
}

#[test]
fn a_file_written_through_the_app_entry_reads_back_after_a_fresh_mount() {
    use crate::fs::NewTimes;
    use crate::fs::writable::mount_writable;
    use crate::io::block::{BlockTarget, MemTarget};
    use std::ops::ControlFlow;

    let tiny = load("tiny");
    let mut bytes = vec![0u8; tiny.len() as usize];
    tiny.read_at(0, &mut bytes).unwrap();
    let target = Arc::new(MemTarget::new(bytes));
    let fs = mount_writable(target.clone() as Arc<dyn BlockTarget>, Content::Btrfs, 0).unwrap();
    let writer = fs.writer().unwrap();
    let data = crate::fs::btrfs::test_image::pat(5000, 7);
    let node = writer
        .create_file(
            fs.root(),
            "new.bin",
            &mut &data[..],
            data.len() as u64,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
        .unwrap();
    assert!(writer.check().unwrap().is_clean());
    drop(fs);
    // A fresh read-only mount of the same bytes sees the file.
    let again: Arc<dyn BlockSource> = Arc::new(MemTarget::new(target.snapshot()));
    let Some(probe::Mount::Volume(fs)) = probe::mount(again, Content::Btrfs).unwrap() else {
        panic!("expected a volume");
    };
    let _ = node;
    let entry = fs
        .lookup(fs.root(), "new.bin")
        .unwrap()
        .expect("the written file");
    let file = fs.open(entry, crate::fs::Stream::Data).unwrap();
    assert_eq!(file.len(), data.len() as u64);
    let mut back = vec![0u8; data.len()];
    file.read_at(0, &mut back).unwrap();
    assert_eq!(back, data);
}

#[test]
fn a_file_copied_into_a_compressing_folder_through_the_app_entry_is_written_compressed() {
    use crate::fs::NewTimes;
    use crate::fs::writable::mount_writable;
    use crate::io::block::{BlockTarget, MemTarget};
    use std::ops::ControlFlow;

    let tiny = load("tiny");
    let mut bytes = vec![0u8; tiny.len() as usize];
    tiny.read_at(0, &mut bytes).unwrap();
    // The superblock's incompat flags: nothing asks for zstd yet.
    let incompat = |image: &[u8]| {
        u64::from_le_bytes(image[0x1_0000 + 0xBC..0x1_0000 + 0xC4].try_into().unwrap())
    };
    assert_eq!(incompat(&bytes) & 0x10, 0);
    let target = Arc::new(MemTarget::new(bytes));
    let fs = mount_writable(target.clone() as Arc<dyn BlockTarget>, Content::Btrfs, 0).unwrap();
    let writer = fs.writer().unwrap();
    let times = NewTimes::default();
    let folder = writer.create_dir(fs.root(), "squeezed", &times).unwrap();
    writer
        .write_xattr(
            folder,
            "btrfs.compression",
            &mut &b"zstd"[..],
            4,
            &mut |_| ControlFlow::Continue(()),
        )
        .unwrap();
    // 20 000 bytes of text-like data compress to far less than a sector each.
    let data: Vec<u8> = (0..20_000u32)
        .map(|i| b"the quick brown fox "[(i % 20) as usize])
        .collect();
    writer
        .create_file(
            folder,
            "copy.txt",
            &mut &data[..],
            data.len() as u64,
            &times,
            &mut |_| ControlFlow::Continue(()),
        )
        .unwrap();
    assert!(writer.check().unwrap().is_clean());
    drop(fs);
    let image = target.snapshot();
    assert_eq!(
        incompat(&image) & 0x10,
        0x10,
        "the zstd bit is set with the first extent"
    );
    let again: Arc<dyn BlockSource> = Arc::new(MemTarget::new(image));
    let Some(probe::Mount::Volume(fs)) = probe::mount(again, Content::Btrfs).unwrap() else {
        panic!("expected a volume");
    };
    let folder = fs.lookup(fs.root(), "squeezed").unwrap().unwrap();
    let entry = fs.lookup(folder, "copy.txt").unwrap().unwrap();
    let file = fs.open(entry, crate::fs::Stream::Data).unwrap();
    assert_eq!(file.len(), data.len() as u64);
    let mut back = vec![0u8; data.len()];
    file.read_at(0, &mut back).unwrap();
    assert_eq!(back, data);
}
