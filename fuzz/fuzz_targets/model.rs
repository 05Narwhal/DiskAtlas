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

use disk_atlas_lib::model::{parse, parse_with, Mesh, ModelFormat, Sidecars, NO_MATERIAL};
use libfuzzer_sys::fuzz_target;

/// Answers every name with a few bytes, so each MTL, texture and `.bin` reference is followed.
struct Fixed;

impl Sidecars for Fixed {
    fn read(&self, relative: &str, limit: usize) -> Option<Vec<u8>> {
        // The parser must never ask for an unsafe path.
        assert!(!relative.is_empty() && !relative.starts_with('/') && !relative.contains(".."));
        assert!(!relative.contains(['\\', ':', '\0']));
        let bytes = b"newmtl a\nKd 1 0 0\nmap_Kd a.png\n".to_vec();
        (bytes.len() <= limit).then_some(bytes)
    }
}

fn check(mesh: &Mesh) {
    let n = mesh.positions.len();
    assert!(mesh.indices.len() % 3 == 0);
    assert!(mesh.indices.iter().all(|i| (*i as usize) < n));
    assert!(mesh.uvs.is_empty() || mesh.uvs.len() == n);
    assert!(mesh.colors.is_empty() || mesh.colors.len() == n);
    let mut at = 0u32;
    for g in &mesh.groups {
        assert!(g.first == at && g.count % 3 == 0 && g.count > 0);
        assert!(g.material == NO_MATERIAL || (g.material as usize) < mesh.materials.len());
        at += g.count;
    }
    assert!(mesh.groups.is_empty() || at as usize == mesh.indices.len());
    let _ = mesh.facts();
}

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
            check(&mesh);
        }
        if let Ok(mesh) = parse_with(format, data, &cancel, &Fixed) {
            check(&mesh);
        }
    }
});
