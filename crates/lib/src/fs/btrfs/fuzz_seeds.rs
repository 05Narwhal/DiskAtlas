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

//! Writes seed inputs for the Btrfs fuzz target in `fuzz/`.
//!
//! A real image keeps its trees megabytes in, past the fuzz run's input limit,
//! so the seeds are the small volumes `synth` builds: a valid one, and one
//! whose file data is zlib compressed.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use super::synth::{self, Volume};
use crate::fs::FileSystem;
use crate::io::block::MemSource;

/// The largest input the fuzz run accepts (`-max_len=1048576`).
const MAX_SEED: usize = 1 << 20;

fn volumes() -> Vec<(&'static str, Vec<u8>)> {
    let plain = Volume::new().image();
    // `data.bin` as a compressed extent: a zlib stream of 4096 zeros.
    let mut zlib = Volume::new();
    zlib.data[0].1 = miniz_oxide::deflate::compress_to_vec_zlib(&[0u8; 4096], 6);
    for (key, data) in &mut zlib.fs_items {
        if *key == super::tree::Key::new(258, super::tree::EXTENT_DATA, 0) {
            *data = synth::regular_extent(1, 4096, synth::DATA, 4096, 0, 4096);
        }
    }
    vec![("btrfs-synth", plain), ("btrfs-synth-zlib", zlib.image())]
}

/// Writes the seeds into `$DISK_ATLAS_FUZZ_SEEDS/btrfs_mount` (and heads for
/// `probe`), with a `btrfs-` prefix so other seeds in those folders stay. Run
/// it with `cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let root = Path::new(&root);
    let mount_dir = root.join("btrfs_mount");
    let probe_dir = root.join("probe");
    for dir in [&mount_dir, &probe_dir] {
        fs::create_dir_all(dir).expect("create seed directory");
    }
    for (name, image) in volumes() {
        fs::write(mount_dir.join(name), &image).expect("write mount seed");
        let head = &image[..image.len().min(crate::fs::probe::PROBE_BYTES)];
        fs::write(probe_dir.join(name), head).expect("write probe seed");
    }
}

/// Every seed fits the run's input limit, mounts and lists its root, so the
/// target starts on the valid path.
#[test]
fn mount_seeds_are_valid_and_small() {
    for (name, image) in volumes() {
        assert!(image.len() <= MAX_SEED, "{name}: {} bytes", image.len());
        let head = &image[..image.len().min(crate::fs::probe::PROBE_BYTES)];
        assert_eq!(
            crate::fs::probe::probe_bytes(head, image.len() as u64),
            crate::fs::probe::Content::Btrfs,
            "{name}"
        );
        let volume =
            super::mount(Arc::new(MemSource::new(image))).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(volume.read_dir(volume.root()).is_ok(), "{name}");
    }
}
