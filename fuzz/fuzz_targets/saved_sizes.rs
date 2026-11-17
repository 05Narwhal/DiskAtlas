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

//! Fuzzes reading a saved folder-size tree, then seeds a tree from what loaded.
//!
//! The expected identity and the clock are taken from the input's own header (bytes 32..48 and
//! the saved-at time at 48..56) so the fuzzer gets past the "not current" checks. A tree that
//! loads is seeded into a fresh `HostSizes` and saved again, which touches every array and every
//! sum. Errors are fine; a panic is the bug.

#![no_main]

use std::path::PathBuf;

use disk_atlas_lib::sizes::{HostSizes, SavedTree};
use libfuzzer_sys::fuzz_target;

fn field(data: &[u8], at: usize) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (dst, src) in out.iter_mut().zip(data.iter().skip(at)) {
        *dst = *src;
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let mut stamp = [0u8; 8];
    for (dst, src) in stamp.iter_mut().zip(data.iter().skip(48)) {
        *dst = *src;
    }
    let now = u64::from_le_bytes(stamp);
    let Ok(Some(tree)) = SavedTree::read(&mut &data[..], data.len() as u64, field(data, 32), now)
    else {
        return;
    };
    let sizes = HostSizes::new(PathBuf::from("."), Box::new(|| {}));
    if sizes.seed(&tree) {
        let again = sizes.snapshot();
        let mut out = Vec::new();
        let _ = again.write(&mut out, [0; 16], now);
    }
    sizes.shutdown();
});
