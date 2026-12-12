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
//!
//! A volume that unlocks is also opened for writing on a copy (Y4 C5): a few writes whose offsets
//! and lengths come from the input go through the encryption, and then the header and key slots
//! must be byte for byte as they were, every write that succeeded must read back through a fresh
//! unlock, and every write that was refused must have left the volume as it was.

#![no_main]

use std::sync::Arc;

use disk_atlas_lib::crypt::luks::{self, Limits};
use disk_atlas_lib::error::{Error, Result};
use disk_atlas_lib::fs::FileSystem;
use disk_atlas_lib::fs::probe::{self, Content};
use disk_atlas_lib::io::block::{BlockSource, BlockTarget, MemSource, MemTarget};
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
    write_path(data, &volume, len);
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

/// The write path, on a copy of the input.
fn write_path(data: &[u8], volume: &luks::Luks, len: u64) {
    let payload = volume.payload_offset();
    let target = Arc::new(MemTarget::new(data.to_vec()));
    let Ok(writable) = luks::open_writable_with_limits(Arc::clone(&target) as Arc<dyn BlockTarget>, LIMITS)
    else {
        return;
    };
    let Ok(plain) = writable.unlock_target(PASSWORD) else {
        return;
    };
    // (offset, bytes) of the writes that succeeded, in order.
    let mut done: Vec<(u64, Vec<u8>)> = Vec::new();
    let seed = data.iter().fold(0u64, |h, &b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
    let mut state = seed | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..6u64 {
        let offset = match round {
            0 => 0,
            1 => 511,
            2 => 4095,
            _ => next() % len.max(1),
        };
        let size = (next() % 9000) as usize;
        let bytes: Vec<u8> = (0..size).map(|i| (i as u8).wrapping_add(round as u8)).collect();
        let before = target.snapshot();
        match plain.write_at(offset, &bytes) {
            Ok(()) => done.push((offset, bytes)),
            Err(_) => assert_eq!(before, target.snapshot(), "a refused write changed the volume"),
        }
    }
    let _ = plain.flush();
    let after = target.snapshot();
    let header = usize::try_from(payload).unwrap_or(usize::MAX).min(data.len());
    assert_eq!(after[..header], data[..header], "the header or key slots changed");
    let Ok(fresh) = luks::open_with_limits(Arc::new(MemSource::new(after)), LIMITS)
        .and_then(|v| v.unlock_source(PASSWORD))
    else {
        panic!("a written volume does not unlock");
    };
    // Later writes win where they overlap: replay them into a model of the payload range touched.
    let mut model: std::collections::BTreeMap<u64, u8> = std::collections::BTreeMap::new();
    for (offset, bytes) in &done {
        for (i, b) in bytes.iter().enumerate() {
            model.insert(offset + i as u64, *b);
        }
    }
    for (&at, &b) in model.iter().take(20_000) {
        let mut one = [0u8; 1];
        fresh.read_at(at, &mut one).expect("reads back");
        assert_eq!(one[0], b, "byte {at} reads back wrong");
    }
}
