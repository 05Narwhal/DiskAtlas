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

//! cramfs tests that need the app engine (the probe), so they cannot live in
//! the crate.

use std::sync::Arc;

use atlas_cramfs::build::Options;
use atlas_cramfs::testkit::image;

use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn a_cramfs_image_is_probed_and_mounted_in_both_byte_orders_and_padded() {
    for options in [
        Options::default(),
        Options {
            order: atlas_cramfs::ByteOrder::Big,
            ..Options::default()
        },
        Options {
            padded: true,
            ..Options::default()
        },
    ] {
        let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image(&options)));
        assert_eq!(probe::probe(&*source).unwrap(), Content::Cramfs);
        match probe::mount(source, Content::Cramfs).unwrap() {
            Some(probe::Mount::Volume(fs)) => {
                assert_eq!(fs.info().format, Some("cramfs"));
                assert!(fs.lookup(fs.root(), "big.bin").unwrap().is_some());
            }
            _ => panic!("not mounted"),
        }
    }
}
