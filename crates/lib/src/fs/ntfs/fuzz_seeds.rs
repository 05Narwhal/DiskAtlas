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

//! Writes seed inputs for the NTFS fuzz target in `fuzz/`.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use super::test_volume::{cyclic, standard};
use crate::fs::FileSystem;
use crate::io::block::MemSource;

/// The largest input the fuzz run accepts (`-max_len=1048576`).
const MAX_SEED: usize = 1 << 20;

/// The standard volume and the one with a looping index, cut after the last
/// cluster in use.
fn volumes() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("ntfs-standard", standard().trimmed()),
        ("ntfs-cyclic", cyclic().trimmed()),
    ]
}

/// Writes the seeds into `$DISK_ATLAS_FUZZ_SEEDS/ntfs_mount`, with an `ntfs-`
/// prefix so other seeds in that folder stay. Run it with
/// `cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let mount_dir = Path::new(&root).join("ntfs_mount");
    fs::create_dir_all(&mount_dir).expect("create seed directory");
    for (name, image) in volumes() {
        fs::write(mount_dir.join(name), &image).expect("write mount seed");
    }
}

/// Every seed fits the run's input limit, mounts and lists its root, so the
/// target starts on the valid path.
#[test]
fn mount_seeds_are_valid_and_small() {
    for (name, image) in volumes() {
        assert!(image.len() <= MAX_SEED, "{name}: {} bytes", image.len());
        let volume =
            super::mount(Arc::new(MemSource::new(image))).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(volume.read_dir(volume.root()).is_ok(), "{name}");
    }
}
