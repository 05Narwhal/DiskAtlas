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

//! Fuzzes the index-service wire decoders.
//!
//! Input: a byte stream of frames, read as requests, as replies and as a record stream.

#![no_main]

use disk_atlas_lib::ipc;
use disk_atlas_lib::usn::wire::{Reply, Request, StreamLimits, read_stream};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut stream = data;
    // Each frame consumes at least 12 bytes, so the loop is bounded.
    while let Ok(Some(frame)) = ipc::read_frame(&mut stream) {
        let _ = Request::decode(frame.kind, frame.flags, &frame.payload);
        if let Ok(reply) = Reply::decode(frame.kind, frame.flags, &frame.payload) {
            // What decodes must encode again.
            let _ = reply.encode();
        }
    }
    let limits = StreamLimits {
        max_records: 1 << 16,
        max_bytes: 1 << 24,
    };
    let mut n = 0u64;
    let mut input = data;
    let _ = read_stream(&mut input, 1, limits, &mut |_| {
        n += 1;
        n < (1 << 16)
    });
});
