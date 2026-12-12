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

//! littlefs tests that need the app engine (the probe), so they cannot live in the crate.

use std::sync::Arc;

use atlas_littlefs::testkit::SAMPLE;

use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn a_littlefs_image_is_probed_and_mounted() {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(SAMPLE.to_vec()));
    assert_eq!(probe::probe(&*source).unwrap(), Content::Littlefs);
    match probe::mount(source, Content::Littlefs).unwrap() {
        Some(probe::Mount::Volume(fs)) => {
            assert_eq!(fs.info().format, Some("littlefs"));
            assert_eq!(fs.info().name, "littlefs 2.1");
            assert!(fs.lookup(fs.root(), "docs").unwrap().is_some());
        }
        _ => panic!("not mounted"),
    }
}

#[test]
fn the_probe_finds_the_superblock_in_block_one_when_block_zero_is_gone() {
    // 128-byte blocks: block 0 erased, the superblock still in block 1.
    let mut bytes = SAMPLE.to_vec();
    bytes[..128].fill(0xff);
    let source = MemSource::new(bytes);
    assert_eq!(probe::probe(&source).unwrap(), Content::Littlefs);
}

#[test]
fn a_littlefs_volume_is_written_through_the_app_row() {
    use crate::fs::writable::{mount_writable, writable_formats};
    use crate::io::block::{BlockTarget, MemTarget};
    use atlas_fs_core::fs::{NewTimes, Stream};

    assert!(writable_formats().contains(&"littlefs"));
    let image = atlas_littlefs::testkit::blank(512, 64, 0x0002_0001);
    assert_eq!(
        probe::probe(&MemSource::new(image.clone())).unwrap(),
        Content::Littlefs
    );
    let target = Arc::new(MemTarget::new(image));
    let fs = mount_writable(target.clone() as Arc<dyn BlockTarget>, Content::Littlefs, 0).unwrap();
    let w = fs.writer().expect("a writer");
    let times = NewTimes::default();
    let dir = w.create_dir(fs.root(), "d", &times).unwrap();
    let data = vec![7u8; 1500];
    let node = w
        .create_file(dir, "f", &mut &data[..], 1500, &times, &mut |_| {
            std::ops::ControlFlow::Continue(())
        })
        .unwrap();
    assert!(w.check().unwrap().is_clean());
    w.close().unwrap();
    // A fresh read-only mount sees it.
    let again = match probe::mount(
        Arc::new(MemSource::new(target.snapshot())),
        Content::Littlefs,
    )
    .unwrap()
    {
        Some(probe::Mount::Volume(fs)) => fs,
        _ => panic!("not mounted"),
    };
    let d = again.lookup(again.root(), "d").unwrap().unwrap();
    let f = again.lookup(d, "f").unwrap().unwrap();
    let src = again.open(f, Stream::Data).unwrap();
    let mut buf = vec![0u8; 1500];
    src.read_at(0, &mut buf).unwrap();
    assert_eq!(buf, data);
    let _ = node;
}
