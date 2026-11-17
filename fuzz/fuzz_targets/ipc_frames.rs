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

//! Fuzzes the provider protocol: frames read back to back, then every
//! payload decoder on each frame's payload.
//!
//! Input: a byte stream of frames.

#![no_main]

use disk_atlas_lib::ipc::{
    self, CloseDeviceRequest, Device, ErrorPayload, Hello, OpenDeviceReply, OpenDeviceRequest,
    ReadDeviceRequest,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut stream = data;
    // Each frame consumes at least 12 bytes, so the loop is bounded.
    while let Ok(Some(frame)) = ipc::read_frame(&mut stream) {
        let p = frame.payload.as_slice();
        let _ = Hello::decode(p);
        let _ = ErrorPayload::decode(p);
        let _ = Device::decode(p);
        let _ = ipc::decode_device_list(p);
        let _ = ipc::decode_empty(p);
        let _ = OpenDeviceRequest::decode(p);
        let _ = OpenDeviceReply::decode(p);
        if let Ok(r) = ReadDeviceRequest::decode(p) {
            assert!(r.len <= ipc::MAX_READ);
        }
        let _ = CloseDeviceRequest::decode(p);
    }
});
