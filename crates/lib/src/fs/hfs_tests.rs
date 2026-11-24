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
//! Classic HFS tests that need the app engine (the probe), so they cannot
//! live in the `atlas-hfs` crate.

use std::sync::Arc;

use crate::fs::hfs::test_volume::standard_volume;
use crate::fs::probe::{self, Content};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn probe_and_mount_the_standard_volume() {
    let built = standard_volume();
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(built.image.clone()));
    let content = probe::probe(&*source).unwrap();
    assert_eq!(content, Content::Hfs);
    let fs = probe::mount(source, content)
        .unwrap()
        .and_then(probe::Mount::into_volume)
        .expect("a mounted volume");
    assert_eq!(fs.info().name, "Atlas HD");
    assert_eq!(fs.info().format, Some("HFS"));
    // A source that probes as HFS but cannot mount is an error.
    let mut bad = vec![0u8; 8192];
    bad[1024..1026].copy_from_slice(b"BD");
    assert!(probe::mount(Arc::new(MemSource::new(bad)), Content::Hfs).is_err());
}
