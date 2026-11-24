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
