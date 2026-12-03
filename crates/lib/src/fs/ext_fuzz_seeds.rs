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

use std::fs;
use std::path::Path;

use crate::fs::ext::fuzz_seeds::volumes;
use crate::fs::probe::PROBE_BYTES;

/// The largest input the `ext_mount` fuzz run accepts (`-max_len=4194304`).
const MAX_SEED: usize = 4 << 20;

#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let mount_dir = Path::new(&root).join("ext_mount");
    let probe_dir = Path::new(&root).join("probe");
    for dir in [&mount_dir, &probe_dir] {
        fs::create_dir_all(dir).expect("create seed directory");
    }
    for (name, image) in volumes() {
        assert!(image.len() <= MAX_SEED, "{name}");
        let name = if name.starts_with("ext") {
            name.to_owned()
        } else {
            format!("ext-{name}")
        };
        fs::write(mount_dir.join(&name), &image).expect("write mount seed");
        let head = &image[..image.len().min(PROBE_BYTES)];
        fs::write(probe_dir.join(&name), head).expect("write probe seed");
    }
}

#[test]
fn probe_seeds_are_recognised() {
    for (name, image) in volumes() {
        let head = &image[..image.len().min(PROBE_BYTES)];
        assert_eq!(
            crate::fs::probe::probe_bytes(head, image.len() as u64),
            crate::fs::probe::Content::Ext,
            "{name}"
        );
    }
}
