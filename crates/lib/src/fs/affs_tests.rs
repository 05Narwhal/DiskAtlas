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
