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
//! APFS tests that need the app engine (the probe), so they cannot live in
//! the `atlas-apfs` crate.

use std::sync::Arc;

use crate::fs::VolumeRole;
use crate::fs::apfs::test_container::{ContainerBuilder, VolumeSpec};
use crate::fs::probe::{self, Content, Mount};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn probe_names_and_mounts_a_container() {
    let mut first = VolumeSpec::new("Macintosh HD");
    first.role = 0x40;
    let image = ContainerBuilder::new()
        .volumes(vec![first, VolumeSpec::new("Second")])
        .build()
        .image;
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    assert_eq!(probe::probe(&*source).unwrap(), Content::Apfs);
    let Some(Mount::Container(vols)) = probe::mount(source, Content::Apfs).unwrap() else {
        panic!("expected a container");
    };
    assert_eq!(vols.len(), 2);
    assert_eq!(vols[0].name, "Macintosh HD");
    assert_eq!(vols[0].role, Some(VolumeRole::Data));
    assert_eq!(vols[1].name, "Second");
    assert_eq!(vols[1].role, None);
}
