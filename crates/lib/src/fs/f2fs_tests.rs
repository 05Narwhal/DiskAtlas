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
//! F2FS tests that need the app engine (the probe), so they cannot live in
//! the `atlas-f2fs` crate.

use std::sync::Arc;

use crate::fs::f2fs::test_image::load;
use crate::fs::probe::{self, Content};
use crate::io::block::BlockSource;

#[test]
fn probe_finds_and_mounts_f2fs() {
    for name in ["x5-extra", "x5-dirty", "x5-zstd"] {
        let source: Arc<dyn BlockSource> = load(name);
        assert_eq!(probe::probe(&*source).unwrap(), Content::F2fs, "{name}");
        match probe::mount(source, Content::F2fs).unwrap() {
            Some(probe::Mount::Volume(fs)) => assert_eq!(fs.info().format, Some("F2FS")),
            _ => panic!("expected a volume"),
        }
    }
}
