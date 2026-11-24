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

//! Fuzzes mounting a LUKS volume and unlocking it.
//!
//! The input is the whole source. It is mounted (header parsing only), then
//! opened and unlocked with a fixed password under small cost caps, so a header
//! that asks for a huge key derivation is refused instead of run, which is the
//! behaviour the real caps give at their larger values. A volume that unlocks
//! is probed and read at a few offsets. Errors are fine; a panic, a hang or a
//! huge allocation is the bug.

#![no_main]

use std::sync::Arc;

use disk_atlas_lib::crypt::luks::{self, Limits};
use disk_atlas_lib::error::{Error, Result};
use disk_atlas_lib::fs::FileSystem;
use disk_atlas_lib::fs::probe::{self, Content};
use disk_atlas_lib::io::block::{BlockSource, MemSource};
use libfuzzer_sys::fuzz_target;

const PASSWORD: &str = "atlas-test";
const LIMITS: Limits = Limits {
    pbkdf2_iterations: 20_000,
    pbkdf2_total: 100_000,
    argon2_memory_kib: 16 * 1024,
    argon2_time: 6,
    argon2_cpus: 4,
    argon2_total: 6 * 16 * 1024,
};

/// `mount` only builds the locked volume here; nothing unlocks it.
fn no_mounter(_: Arc<dyn BlockSource>) -> Result<Arc<dyn FileSystem>> {
    Err(Error::unsupported("not mounted in the fuzz target"))
}

fuzz_target!(|data: &[u8]| {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(data));
    let _ = luks::mount(Arc::clone(&source), no_mounter);
    let Ok(volume) = luks::open_with_limits(Arc::clone(&source), LIMITS) else {
        return;
    };
    let _ = volume.version();
    let _ = volume.unlock_source("not the password");
    let Ok(plain) = volume.unlock_source(PASSWORD) else {
        return;
    };
    let len = plain.len();
    let mut buf = vec![0u8; 8192];
    for offset in [0, 1, 511, 4095, 4096, len / 2, len.saturating_sub(100), len] {
        let take = (len.saturating_sub(offset)).min(buf.len() as u64) as usize;
        let _ = plain.read_at(offset, &mut buf[..take]);
    }
    // Reads that fail the range check.
    let _ = plain.read_at(len, &mut buf[..1]);
    let _ = plain.read_at(u64::MAX, &mut buf[..1]);
    if let Ok(content) = probe::probe(&*plain) {
        if content != Content::Luks {
            let _ = probe::mount(plain, content);
        }
    }
});
