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

//! EROFS tests that need the app engine (the probe), so they cannot live in
//! the crate. The image is one `mkfs.erofs` made (LZ4 clusters), kept in the crate.

use std::sync::Arc;

use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

/// A copy of `tests/fixtures/images/lz4.erofs` of `atlas-erofs`, so the test needs no checkout of it.
const IMAGE: &[u8] = include_bytes!("fixtures/lz4.erofs");

#[test]
fn an_erofs_image_is_probed_and_mounted_and_a_cut_one_is_an_error() {
    let bytes = IMAGE.to_vec();
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes.clone()));
    assert_eq!(probe::probe(&*source).unwrap(), Content::Erofs);
    match probe::mount(source, Content::Erofs).unwrap() {
        Some(probe::Mount::Volume(fs)) => {
            assert_eq!(fs.info().format, Some("EROFS"));
            assert!(fs.lookup(fs.root(), "hello.txt").unwrap().is_some());
        }
        _ => panic!("not mounted"),
    }
    let cut: Arc<dyn BlockSource> = Arc::new(MemSource::new(bytes[..1100].to_vec()));
    assert!(probe::mount(cut, Content::Erofs).is_err());
}
