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
//! Xfs tests that need the app engine (the probe), so they cannot live in
//! the `atlas-xfs` crate.

use std::sync::Arc;

use crate::fs::probe::{self, Content};
use crate::fs::xfs::test_image::load;
use crate::io::block::BlockSource;

#[test]
fn probe_finds_and_mounts_xfs() {
    let source: Arc<dyn BlockSource> = load("v5_tiny");
    assert_eq!(probe::probe(&*source).unwrap(), Content::Xfs);
    match probe::mount(source, Content::Xfs).unwrap() {
        Some(probe::Mount::Volume(fs)) => assert_eq!(fs.info().format, Some("XFS")),
        _ => panic!("expected a volume"),
    }
}
