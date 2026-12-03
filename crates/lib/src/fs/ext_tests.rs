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

use crate::fs::ext::test_image::{Item, build};
use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn probe_finds_and_mounts_ext() {
    let image = build(&[Item::File("readme.txt", b"hello".to_vec())]);
    let head = &image[..image.len().min(probe::PROBE_BYTES)];
    assert_eq!(probe::probe_bytes(head, image.len() as u64), Content::Ext);
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    match probe::mount(source, Content::Ext).unwrap() {
        Some(probe::Mount::Volume(fs)) => assert_eq!(fs.info().format, Some("ext")),
        _ => panic!("expected a volume"),
    }
}
