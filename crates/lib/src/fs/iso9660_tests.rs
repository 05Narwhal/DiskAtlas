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

//! ISO 9660 tests that need the app engine (the probe), so they cannot live
//! in the `atlas-iso9660` crate.

use std::sync::Arc;

use crate::fs::iso9660::test_image::{Entry, Opts, build};
use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn probe_mounts_iso() {
    let image = build(
        &[
            Entry::file("readme.txt", b"hello disc"),
            Entry::dir("Docs", vec![Entry::file("Report.txt", &[7u8; 3000])]),
        ],
        &Opts::default(),
    );
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    assert_eq!(probe::probe(&*source).unwrap(), Content::Iso9660);
    match probe::mount(source, Content::Iso9660).unwrap() {
        Some(probe::Mount::Volume(fs)) => assert_eq!(fs.info().format, Some("ISO 9660")),
        _ => panic!("not mounted"),
    }
}
