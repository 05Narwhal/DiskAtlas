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

//! Writes seed inputs for the LUKS fuzz target in `fuzz/`.
//!
//! The real images are 3 to 4 MiB, past the fuzz run's input limit, so the
//! seeds are the same headers and key material with the payload moved down
//! (`test_image::compact`): each still opens and unlocks, then decrypts to
//! noise.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use atlas_bitlocker::bitlocker::{self, Limits};
use atlas_bitlocker::bitlocker_image::{self as img, PASSWORD as BL_PASSWORD, Spec};
use atlas_luks::luks;
use atlas_luks::test_image::{NAMES, PASSWORD, compact};

use crate::fs::probe::{self, Content};
use crate::io::block::MemSource;

/// The largest input the fuzz run accepts (`-max_len=1048576`).
const MAX_SEED: usize = 1 << 20;

/// Writes the seeds into `$DISK_ATLAS_FUZZ_SEEDS/luks_mount` (and heads for
/// `probe`), with a `luks-` prefix so other seeds in those folders stay. Run
/// it with `cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let root = Path::new(&root);
    let mount_dir = root.join("luks_mount");
    let probe_dir = root.join("probe");
    for dir in [&mount_dir, &probe_dir] {
        fs::create_dir_all(dir).expect("create seed directory");
    }
    for name in NAMES {
        let image = compact(name);
        let seed = format!("luks-{name}");
        fs::write(mount_dir.join(&seed), &image).expect("write mount seed");
        let head = &image[..image.len().min(probe::PROBE_BYTES)];
        fs::write(probe_dir.join(&seed), head).expect("write probe seed");
    }
}

/// Every seed fits the run's input limit, is named LUKS by the probe and
/// unlocks with the test password, so the target starts on the valid path.
#[test]
fn mount_seeds_are_valid_and_small() {
    for name in NAMES {
        let image = compact(name);
        assert!(image.len() <= MAX_SEED, "{name}: {} bytes", image.len());
        let head = &image[..image.len().min(probe::PROBE_BYTES)];
        assert_eq!(
            probe::probe_bytes(head, image.len() as u64),
            Content::Luks,
            "{name}"
        );
        let volume =
            luks::open(Arc::new(MemSource::new(image))).unwrap_or_else(|e| panic!("{name}: {e}"));
        volume
            .unlock_source(PASSWORD)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// The stretch rounds the BitLocker fuzz target runs with; its seeds are
/// built with the same number so they unlock.
const BITLOCKER_ROUNDS: u32 = 8;

/// The synthetic BitLocker volumes the fuzz target starts from: each cipher,
/// a volume with 4096-byte sectors and one with the wrapped key inside the
/// stretch entry.
fn bitlocker_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let make = |tweak: &dyn Fn(&mut Spec)| {
        let mut spec = Spec::new(img::METHOD_XTS128);
        spec.rounds = BITLOCKER_ROUNDS;
        tweak(&mut spec);
        img::build(&spec).image
    };
    vec![
        ("xts128", make(&|_| {})),
        ("xts256", make(&|s| s.method = img::METHOD_XTS256)),
        ("cbc128", make(&|s| s.method = img::METHOD_CBC128)),
        (
            "cbc256-4096",
            make(&|s| {
                s.method = img::METHOD_CBC256;
                s.sector = 4096;
            }),
        ),
        ("nested", make(&|s| s.nested = true)),
    ]
}

/// Writes the seeds for the BitLocker fuzz target into
/// `$DISK_ATLAS_FUZZ_SEEDS/bitlocker_mount` (and heads for `probe`).
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_bitlocker_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let root = Path::new(&root);
    let mount_dir = root.join("bitlocker_mount");
    let probe_dir = root.join("probe");
    for dir in [&mount_dir, &probe_dir] {
        fs::create_dir_all(dir).expect("create seed directory");
    }
    for (name, image) in bitlocker_seeds() {
        let seed = format!("bitlocker-{name}");
        fs::write(mount_dir.join(&seed), &image).expect("write mount seed");
        let head = &image[..image.len().min(probe::PROBE_BYTES)];
        fs::write(probe_dir.join(&seed), head).expect("write probe seed");
    }
}

/// Every BitLocker seed fits the run's input limit, is named BitLocker by the
/// probe and unlocks with the password and the recovery password under the
/// fuzz target's limits.
#[test]
fn bitlocker_seeds_are_valid_and_small() {
    let limits = Limits {
        stretch_rounds: BITLOCKER_ROUNDS,
    };
    for (name, image) in bitlocker_seeds() {
        assert!(image.len() <= MAX_SEED, "{name}: {} bytes", image.len());
        let head = &image[..image.len().min(probe::PROBE_BYTES)];
        assert_eq!(
            probe::probe_bytes(head, image.len() as u64),
            Content::BitLocker,
            "{name}"
        );
        let volume = bitlocker::open_with_limits(Arc::new(MemSource::new(image)), limits)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        volume
            .unlock_source(BL_PASSWORD)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        volume
            .unlock_source(&img::recovery_text())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}
