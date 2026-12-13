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

//! Amiga tests that need the app engine (the probe), so they cannot live in the crate.

use std::sync::Arc;

use atlas_affs::testkit::SAMPLE;

use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn an_amiga_image_is_probed_and_mounted() {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(SAMPLE.to_vec()));
    assert_eq!(probe::probe(&*source).unwrap(), Content::Amiga);
    match probe::mount(source, Content::Amiga).unwrap() {
        Some(probe::Mount::Volume(fs)) => {
            assert_eq!(fs.info().format, Some("AFFS"));
            assert_eq!(fs.info().name, "Sample");
            assert!(fs.lookup(fs.root(), "small.txt").unwrap().is_some());
        }
        _ => panic!("not mounted"),
    }
}

#[test]
fn a_dos_boot_block_on_a_tiny_source_fails_to_mount() {
    let source: Arc<dyn BlockSource> =
        Arc::new(MemSource::new(b"DOS\x03 and nothing else".to_vec()));
    assert!(probe::mount(source, Content::Amiga).is_err());
}

#[test]
fn an_amiga_volume_is_written_through_the_app_rows() {
    use crate::fs::writable::{affs_write_check, mount_writable, writable_formats};
    use crate::io::block::{BlockTarget, MemTarget};
    use atlas_fs_core::fs::{NewTimes, Stream};

    assert!(writable_formats().contains(&"AFFS") && writable_formats().contains(&"OFS"));
    for dos in [0u8, 1] {
        let image = atlas_affs::testkit::blank(dos, 2000);
        assert_eq!(
            probe::probe(&MemSource::new(image.clone())).unwrap(),
            Content::Amiga
        );
        affs_write_check(Arc::new(MemSource::new(image.clone()))).unwrap();
        let target = Arc::new(MemTarget::new(image));
        let fs = mount_writable(target.clone() as Arc<dyn BlockTarget>, Content::Amiga, 0).unwrap();
        assert_eq!(
            fs.info().format,
            Some(if dos == 0 { "OFS" } else { "AFFS" })
        );
        let w = fs.writer().expect("a writer");
        let times = NewTimes::default();
        let dir = w.create_dir(fs.root(), "d", &times).unwrap();
        let data = vec![7u8; 1500];
        w.create_file(dir, "f", &mut &data[..], 1500, &times, &mut |_| {
            std::ops::ControlFlow::Continue(())
        })
        .unwrap();
        assert!(w.check().unwrap().is_clean());
        w.close().unwrap();
        let again = match probe::mount(Arc::new(MemSource::new(target.snapshot())), Content::Amiga)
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
    }
}
