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

#![no_main]

use std::sync::atomic::AtomicBool;

use disk_atlas_lib::model::{parse, ModelFormat};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let cancel = AtomicBool::new(false);
    for format in [
        ModelFormat::Stl,
        ModelFormat::Obj,
        ModelFormat::Ply,
        ModelFormat::Gltf,
        ModelFormat::ThreeMf,
    ] {
        if let Ok(mesh) = parse(format, data, &cancel) {
            let n = mesh.positions.len();
            assert!(mesh.indices.len() % 3 == 0);
            assert!(mesh.indices.iter().all(|i| (*i as usize) < n));
            let _ = mesh.facts();
        }
    }
});
