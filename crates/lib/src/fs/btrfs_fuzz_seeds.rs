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
//! Writes the `probe` fuzz seeds for the btrfs images. The mount seeds are
//! written by the `atlas-btrfs` crate.

use std::fs;
use std::path::Path;

use crate::fs::btrfs::fuzz_seeds::volumes;
use crate::fs::probe::PROBE_BYTES;

/// Writes the first `PROBE_BYTES` of each btrfs seed volume into
/// `$DISK_ATLAS_FUZZ_SEEDS/probe`, keeping the seeds the crate names them by.
/// Run it with `cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let probe_dir = Path::new(&root).join("probe");
    fs::create_dir_all(&probe_dir).expect("create seed directory");
    for (name, image) in volumes() {
        let head = &image[..image.len().min(PROBE_BYTES)];
        fs::write(probe_dir.join(name), head).expect("write probe seed");
    }
}

/// Every seed is recognised by the probe, so the `probe` target starts on a
/// valid path.
#[test]
fn probe_seeds_are_recognised() {
    for (name, image) in volumes() {
        let head = &image[..image.len().min(PROBE_BYTES)];
        assert_eq!(
            crate::fs::probe::probe_bytes(head, image.len() as u64),
            crate::fs::probe::Content::Btrfs,
            "{name}"
        );
    }
}
