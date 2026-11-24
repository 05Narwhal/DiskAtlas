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

//! exFAT tests that need the app engine (the probe), so they cannot live in
//! the `atlas-exfat` crate.

use std::sync::Arc;

use crate::fs::exfat::test_volume::standard;
use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn the_probe_mounts_an_exfat_volume() {
    let built = standard();
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(built.trimmed()));
    let content = probe::probe(&*source).unwrap();
    assert_eq!(content, Content::ExFat);
    assert!(probe::mount(source, content).unwrap().is_some());
}
