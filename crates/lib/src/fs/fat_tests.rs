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

//! FAT tests that need the app engine (the probe), so they cannot live in
//! the `atlas-fat` crate.

use std::sync::Arc;

use crate::fs::fat::boot::FatKind;
use crate::fs::fat::test_volume::standard;
use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn the_probe_mounts_a_fat_volume() {
    for kind in [FatKind::Fat12, FatKind::Fat16, FatKind::Fat32] {
        let built = standard(kind);
        let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(built.trimmed()));
        let content = probe::probe(&*source).unwrap();
        assert_eq!(content, Content::Fat, "{kind:?}");
        let mount = probe::mount(source, content).unwrap();
        assert!(mount.is_some(), "{kind:?}");
    }
}
