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

//! Fuzzes the USN record iterator and the two buffer heads.
//!
//! Input: an arbitrary buffer, read as an enumeration output, a journal output and bare records.

#![no_main]

use disk_atlas_lib::usn::record::{parse_enum_head, parse_journal_head};
use disk_atlas_lib::usn::{Records, UsnTree};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut tree = UsnTree::with_limit(4096);
    let mut feed = |buf: &[u8]| {
        // The iterator ends at the first error and every record consumes at least 8 bytes.
        for rec in Records::new(buf) {
            let Ok(rec) = rec else { break };
            let _ = rec.name();
            let _ = tree.apply(&rec);
        }
    };
    feed(data);
    if let Ok((_, rest)) = parse_enum_head(data) {
        feed(rest);
    }
    if let Ok((_, rest)) = parse_journal_head(data) {
        feed(rest);
    }
    let _ = tree.scan(5, &mut |_| std::ops::ControlFlow::Continue(()));
});
