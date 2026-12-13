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

/// Enable writing matches the writer rows by the name the sidebar shows. Y4 B6 found in the
/// window that an Amiga volume showed "Amiga FFS/OFS" and FAT showed "FAT", neither a row, so
/// the item was greyed out. Every writable content, mounted from an image through the probe,
/// must show a name that is a writer row.
#[test]
fn the_sidebar_name_of_a_mounted_volume_is_a_writer_row() {
    use crate::fs::writable::writable_formats;
    use atlas_fat::boot::FatKind;

    let images: Vec<(&str, Vec<u8>, &str)> = vec![
        ("AFFS sample", SAMPLE.to_vec(), "AFFS"),
        ("blank FFS", atlas_affs::testkit::blank(1, 2000), "AFFS"),
        ("blank OFS", atlas_affs::testkit::blank(0, 2000), "OFS"),
        (
            "littlefs",
            atlas_littlefs::testkit::SAMPLE.to_vec(),
            "littlefs",
        ),
        (
            "FAT12",
            atlas_fat::test_volume::standard(FatKind::Fat12).image,
            "FAT12",
        ),
        (
            "FAT16",
            atlas_fat::test_volume::standard(FatKind::Fat16).image,
            "FAT16",
        ),
        (
            "FAT32",
            atlas_fat::test_volume::standard(FatKind::Fat32).image,
            "FAT32",
        ),
    ];
    for (label, image, expected) in images {
        let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
        let content = probe::probe(&*source).unwrap();
        let Some(probe::Mount::Volume(fs)) = probe::mount(source, content).unwrap() else {
            panic!("{label}: not mounted");
        };
        let shown = content.mounted_format_name(fs.info().format);
        assert_eq!(shown, expected, "{label}");
        assert!(writable_formats().contains(&shown), "{label}: {shown}");
    }
}

/// An Amiga volume keeps local time. Y4 B6 found in the window that the row dropped the host's
/// offset (a folder made at 16:20 local was stored as 15:20), so the offset must reach the writer.
#[test]
fn the_app_row_stamps_the_hosts_local_time() {
    use crate::fs::writable::mount_writable;
    use crate::io::block::{BlockTarget, MemTarget};
    use atlas_fs_core::fs::NewTimes;

    let stamp = |offset: i32| {
        let target = Arc::new(MemTarget::new(atlas_affs::testkit::blank(1, 2000)));
        let fs = mount_writable(target as Arc<dyn BlockTarget>, Content::Amiga, offset).unwrap();
        let dir = fs
            .writer()
            .unwrap()
            .create_dir(fs.root(), "d", &NewTimes::default())
            .unwrap();
        fs.metadata(dir).unwrap().modified.unwrap().unix_seconds()
    };
    let (utc, east) = (stamp(0), stamp(3600));
    assert!((east - utc - 3600).abs() <= 2, "{utc} {east}");
}
