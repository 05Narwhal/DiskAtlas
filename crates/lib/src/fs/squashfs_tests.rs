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

//! SquashFS tests that need the app engine (the probe), so they cannot live in
//! the crate.

use std::sync::Arc;

use atlas_squashfs::testkit::{tiny, tiny_content};

use crate::fs::Stream;
use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn a_squashfs_image_is_probed_mounted_and_read() {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(tiny()));
    assert_eq!(probe::probe(&*source).unwrap(), Content::Squashfs);
    match probe::mount(source, Content::Squashfs).unwrap() {
        Some(probe::Mount::Volume(fs)) => {
            assert_eq!(fs.info().format, Some("SquashFS"));
            let a = fs.lookup(fs.root(), "a.txt").unwrap().unwrap();
            let file = fs.open(a, Stream::Data).unwrap();
            let mut buf = vec![0u8; 5000];
            file.read_at(0, &mut buf).unwrap();
            assert_eq!(buf, tiny_content());
        }
        _ => panic!("not mounted"),
    }
}
