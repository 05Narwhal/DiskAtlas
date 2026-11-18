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
use std::sync::atomic::AtomicBool;

use super::*;

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn tetra_binary() -> Vec<u8> {
    let p = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let tris = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
    let mut out = vec![0u8; 80];
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        out.extend_from_slice(&[0u8; 12]);
        for i in t {
            for v in p[i] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0u8; 2]);
    }
    out
}

#[test]
fn binary_stl_welds_and_is_watertight() {
    let mesh = parse(ModelFormat::Stl, &tetra_binary(), &no_cancel()).unwrap();
    let facts = mesh.facts();
    assert_eq!((facts.triangles, facts.vertices), (4, 4));
    assert_eq!(facts.watertight, Some(true));
    assert_eq!(facts.size(), [1.0, 1.0, 1.0]);
}

#[test]
fn ascii_stl_and_solid_binary_header() {
    let text = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid";
    let mesh = parse(ModelFormat::Stl, text.as_bytes(), &no_cancel()).unwrap();
    assert_eq!(mesh.triangle_count(), 1);
    assert_eq!(mesh.facts().watertight, Some(false));
    // A binary file whose header starts with "solid" is still binary.
    let mut bin = tetra_binary();
    bin[..5].copy_from_slice(b"solid");
    assert_eq!(
        parse(ModelFormat::Stl, &bin, &no_cancel())
            .unwrap()
            .triangle_count(),
        4
    );
}

#[test]
fn obj_polygons_negative_and_bad_indices() {
    let ok = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1/1 2 3 4\nf -4 -3 -2\n";
    let mesh = parse(ModelFormat::Obj, ok.as_bytes(), &no_cancel()).unwrap();
    assert_eq!(mesh.triangle_count(), 3);
    for bad in [
        "v 0 0 0\nf 1 2 3\n",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 0 1 2\n",
        "v 0 0 nan\n",
    ] {
        assert!(
            parse(ModelFormat::Obj, bad.as_bytes(), &no_cancel()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn ply_ascii_and_both_binary_orders() {
    let ascii = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n";
    assert_eq!(
        parse(ModelFormat::Ply, ascii.as_bytes(), &no_cancel())
            .unwrap()
            .triangle_count(),
        1
    );
    for (name, le) in [("binary_little_endian", true), ("binary_big_endian", false)] {
        let mut f = format!("ply\nformat {name} 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar r\nelement face 1\nproperty list uchar uint vertex_indices\nend_header\n").into_bytes();
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in v {
                f.extend_from_slice(&if le { c.to_le_bytes() } else { c.to_be_bytes() });
            }
            f.push(9);
        }
        f.push(3);
        for i in [0u32, 1, 2] {
            f.extend_from_slice(&if le { i.to_le_bytes() } else { i.to_be_bytes() });
        }
        assert_eq!(
            parse(ModelFormat::Ply, &f, &no_cancel())
                .unwrap()
                .triangle_count(),
            1,
            "{name}"
        );
    }
}

#[test]
fn hostile_inputs_error_without_panic() {
    // Header claims 4 billion triangles; body is empty.
    let mut huge = vec![0u8; 84];
    huge[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse(ModelFormat::Stl, &huge, &no_cancel()).is_err());
    // PLY: huge counts, truncated, huge list length, face index out of range.
    let ply = "ply\nformat binary_little_endian 1.0\nelement vertex 4000000000\nproperty float x\nproperty float y\nproperty float z\nend_header\n";
    assert!(parse(ModelFormat::Ply, ply.as_bytes(), &no_cancel()).is_err());
    // Every truncation and a byte-flip sweep of valid files must not panic.
    let valid = tetra_binary();
    for len in 0..valid.len() {
        let _ = parse(ModelFormat::Stl, &valid[..len], &no_cancel());
    }
    let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    for len in 0..obj.len() {
        let _ = parse(ModelFormat::Obj, &obj[..len], &no_cancel());
    }
    let mut seed = 0x1234_5678u32;
    for _ in 0..2000 {
        let mut data = valid.clone();
        for _ in 0..4 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (seed >> 8) as usize % data.len();
            data[at] = (seed >> 24) as u8;
        }
        let _ = parse(ModelFormat::Stl, &data, &no_cancel());
        let _ = parse(ModelFormat::Ply, &data, &no_cancel());
        let _ = parse(ModelFormat::Obj, &data, &no_cancel());
    }
}

#[test]
fn cancel_stops_a_big_parse() {
    let mut obj = String::from("v 0 0 0\nv 1 0 0\nv 0 1 0\n");
    for _ in 0..10_000 {
        obj.push_str("f 1 2 3\n");
    }
    let cancel = AtomicBool::new(true);
    assert_eq!(
        parse(ModelFormat::Obj, obj.as_bytes(), &cancel),
        Err(ModelError::Cancelled)
    );
}
