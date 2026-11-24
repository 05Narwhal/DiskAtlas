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
//! Writes the `dc42` and `probe` fuzz seeds for the classic HFS volume. The
//! mount and record seeds are written by the `atlas-hfs` crate.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use crate::fs::hfs::test_volume::standard_volume;
use crate::fs::probe::{Content, PROBE_BYTES, probe_bytes};
use crate::image::dc42;
use crate::io::block::{BlockSource, MemSource};

/// Writes the DiskCopy 4.2 and probe seeds into
/// `$DISK_ATLAS_FUZZ_SEEDS`, with an `hfs-` prefix so the other seeds in
/// those folders stay. Run it with
/// `cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let root = Path::new(&root);
    let dc42_dir = root.join("dc42");
    let probe_dir = root.join("probe");
    for dir in [&dc42_dir, &probe_dir] {
        fs::create_dir_all(dir).expect("create seed directory");
    }
    let image = standard_volume().image;
    let wrapped = dc42::fixtures::build(b"Atlas HD", &image, &[]);
    fs::write(dc42_dir.join("hfs-standard.dc42"), wrapped).expect("write dc42 seed");
    // The probe reads only the first 64 KiB.
    let head = &image[..image.len().min(PROBE_BYTES)];
    fs::write(probe_dir.join("hfs-standard"), head).expect("write probe seed");
}

/// The DiskCopy 4.2 and probe seeds are what the targets expect.
#[test]
fn wrapper_and_probe_seeds_are_recognised() {
    let image = standard_volume().image;
    let wrapped = dc42::fixtures::build(b"Atlas HD", &image, &[]);
    let (header, disk) =
        dc42::open_source(Arc::new(MemSource::new(wrapped))).expect("dc42 seed opens");
    assert_eq!(disk.len(), image.len() as u64);
    assert_eq!(header.name, b"Atlas HD");
    let head = &image[..image.len().min(PROBE_BYTES)];
    assert_eq!(probe_bytes(head, image.len() as u64), Content::Hfs);
}
