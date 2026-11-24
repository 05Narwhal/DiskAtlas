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

//! Tests for textures, colours and materials in OBJ+MTL, PLY and glTF, and for the sidecar path
//! rules.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::textures::{clean_path, uri_path};
use super::*;

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

/// Files by name, and a log of every name asked for.
#[derive(Default)]
struct Fake {
    files: HashMap<String, Vec<u8>>,
    /// Answer every name with these bytes.
    any: Option<Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl Fake {
    fn with(files: &[(&str, &[u8])]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(n, b)| ((*n).to_owned(), b.to_vec()))
                .collect(),
            ..Self::default()
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Sidecars for Fake {
    fn read(&self, relative: &str, limit: usize) -> Option<Vec<u8>> {
        self.asked.lock().unwrap().push(relative.to_owned());
        let bytes = self.files.get(relative).or(self.any.as_ref())?;
        (bytes.len() <= limit).then(|| bytes.clone())
    }
}

/// The invariants of every mesh a parser returns.
fn check(mesh: &Mesh) {
    let n = mesh.positions.len();
    assert!(mesh.uvs.is_empty() || mesh.uvs.len() == n);
    assert!(mesh.colors.is_empty() || mesh.colors.len() == n);
    assert_eq!(mesh.indices.len() % 3, 0);
    assert!(mesh.indices.iter().all(|i| (*i as usize) < n));
    assert!(mesh.uvs.iter().flatten().all(|c| c.is_finite()));
    let mut at = 0u32;
    for g in &mesh.groups {
        assert_eq!(g.first, at, "groups run in order without gaps");
        assert!(g.count > 0 && g.count % 3 == 0 && g.first % 3 == 0);
        assert!(g.material == NO_MATERIAL || (g.material as usize) < mesh.materials.len());
        at += g.count;
    }
    if !mesh.groups.is_empty() {
        assert_eq!(at as usize, mesh.indices.len(), "groups cover all indices");
    }
}

fn parse_obj(obj: &str, side: &Fake) -> Mesh {
    let mesh = parse_with(ModelFormat::Obj, obj.as_bytes(), &no_cancel(), side).unwrap();
    check(&mesh);
    mesh
}

const QUAD: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n";

#[test]
fn obj_with_mtl_makes_groups_flips_v_and_attaches_the_texture() {
    let mtl = "# two\nnewmtl red\nKd 1 0 0\nnewmtl tex\nKd 1 1 1\nd 0.5\nmap_Kd -clamp on -s 1 1 1 pics/wall.png\n";
    let side = Fake::with(&[("m.mtl", mtl.as_bytes()), ("pics/wall.png", &[1, 2, 3])]);
    let obj = format!(
        "mtllib m.mtl\n{QUAD}usemtl red\nf 1/1 2/2 3/3\nusemtl tex\nf 1/1/1 3/3/1 4/4/1\nusemtl nothing\nf 1 2 3\n"
    );
    let mesh = parse_obj(&obj, &side);
    assert_eq!(mesh.materials.len(), 2);
    assert_eq!(mesh.groups.len(), 3);
    assert_eq!(mesh.groups.iter().map(|g| g.count).sum::<u32>(), 9);
    assert_eq!(mesh.groups.last().unwrap().material, NO_MATERIAL);
    assert_eq!(mesh.materials[0].base_color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(mesh.materials[1].base_color, [1.0, 1.0, 1.0, 0.5]);
    assert_eq!(mesh.materials[1].texture.as_deref(), Some(&[1u8, 2, 3][..]));
    assert!(mesh.materials[0].texture.is_none());
    // (v1,vt1) and (v3,vt3) are shared by both textured triangles.
    let at = |p: [f32; 3]| mesh.positions.iter().position(|q| *q == p).unwrap();
    assert_eq!(mesh.uvs[at([0.0, 0.0, 0.0])], [0.0, 1.0]);
    assert_eq!(mesh.uvs[at([0.0, 1.0, 0.0])], [0.0, 0.0]);
    assert!(side.asked().contains(&"pics/wall.png".to_owned()));
}

#[test]
fn obj_without_vt_keeps_plain_geometry_and_no_sidecars_means_no_materials() {
    let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nmtllib m.mtl\nusemtl a\nf 1 2 3\n";
    let mesh = parse_obj(obj, &Fake::default());
    assert!(mesh.uvs.is_empty() && mesh.colors.is_empty());
    assert!(mesh.materials.is_empty() && mesh.groups.is_empty());
    let plain = parse(ModelFormat::Obj, obj.as_bytes(), &no_cancel()).unwrap();
    assert_eq!(plain, mesh);
}

#[test]
fn obj_bad_vt_indices_mean_no_uv_for_that_corner() {
    let side = Fake::default();
    // Out of range, zero, not a number, negative-in-range, empty.
    let obj = format!("{QUAD}f 1/9 2/9 3/9\nf 1/0 2/x 3/-2\nf 1//1 2// 3\n");
    let mesh = parse_obj(&obj, &side);
    // Only the one corner with vt -2 (the third, `1 1`, so v 0) has a coordinate.
    assert_eq!(mesh.uvs.iter().filter(|uv| **uv == [1.0, 0.0]).count(), 1);
    let none = parse_obj(&format!("{QUAD}f 1/9 2/9 3/9\n"), &side);
    assert!(none.uvs.is_empty());
    // A vertex index out of range is still an error.
    let bad = format!("{QUAD}f 1/1 2/2 9/3\n");
    assert!(parse_with(ModelFormat::Obj, bad.as_bytes(), &no_cancel(), &side).is_err());
}

#[test]
fn obj_unsafe_sidecar_paths_are_never_asked_for() {
    let side = Fake {
        any: Some(vec![9, 9, 9]),
        ..Fake::default()
    };
    let hostile = [
        "../x.png",
        "a/../../x.png",
        "/abs.png",
        "C:\\x.png",
        "c:/x.png",
        "\\\\server\\share\\x.png",
        "..\\x.png",
        "a/.. /x.png",
        "a/.../x.png",
    ];
    for name in hostile {
        let obj = format!("mtllib {name}\n{QUAD}usemtl m\nf 1/1 2/2 3/3\n");
        parse_obj(&obj, &side);
        let mtl = format!("newmtl m\nmap_Kd {name}\n");
        let with_mtl = Fake::with(&[("m.mtl", mtl.as_bytes())]);
        let obj = format!("mtllib m.mtl\n{QUAD}usemtl m\nf 1/1 2/2 3/3\n");
        let mesh = parse_obj(&obj, &with_mtl);
        assert_eq!(mesh.materials.len(), 1, "{name}");
        assert!(mesh.materials[0].texture.is_none(), "{name}");
        // Only the MTL was read; neither the hostile MTL nor texture name was asked for.
        assert_eq!(with_mtl.asked(), ["m.mtl"], "{name}");
    }
    assert!(side.asked().is_empty());
}

#[test]
fn obj_reads_each_texture_once_and_caps_mtl_files() {
    let mtl = "newmtl a\nmap_Kd t.png\nnewmtl b\nmap_Kd t.png\n";
    let side = Fake::with(&[("m.mtl", mtl.as_bytes()), ("t.png", &[7])]);
    let obj =
        format!("mtllib m.mtl m.mtl\n{QUAD}usemtl a\nf 1/1 2/2 3/3\nusemtl b\nf 1/1 3/3 4/4\n");
    let mesh = parse_obj(&obj, &side);
    assert_eq!(mesh.materials.len(), 2);
    assert!(Arc::ptr_eq(
        mesh.materials[0].texture.as_ref().unwrap(),
        mesh.materials[1].texture.as_ref().unwrap()
    ));
    assert_eq!(side.asked().iter().filter(|n| *n == "t.png").count(), 1);
    assert_eq!(side.asked().iter().filter(|n| *n == "m.mtl").count(), 1);
    // A hundred distinct MTL names: no more than sixteen are read.
    let side = Fake {
        any: Some(b"newmtl z\n".to_vec()),
        ..Fake::default()
    };
    let names: Vec<String> = (0..100).map(|n| format!("f{n}.mtl")).collect();
    let obj = format!(
        "mtllib {}\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        names.join(" ")
    );
    parse_obj(&obj, &side);
    let mtls = side.asked().iter().filter(|n| n.starts_with('f')).count();
    assert_eq!(mtls, 16);
}

#[test]
fn clean_path_rules() {
    assert_eq!(clean_path("a.png").as_deref(), Some("a.png"));
    assert_eq!(clean_path(".\\a\\b.png").as_deref(), Some("a/b.png"));
    assert_eq!(clean_path("a//b/./c").as_deref(), Some("a/b/c"));
    for bad in [
        "", "/a", "\\a", "..", "a/..", "a\0b", "C:\\a", "a:b", "\\\\s\\x", "./",
    ] {
        assert!(clean_path(bad).is_none(), "{bad:?}");
    }
    assert!(clean_path(&"a".repeat(261)).is_none());
    assert!(clean_path(&"a".repeat(260)).is_some());
    assert_eq!(uri_path("my%20tex.png").as_deref(), Some("my tex.png"));
    for bad in [
        "%2e%2e/x",
        "a%00b",
        "%5c%5cserver",
        "%zz",
        "%2",
        "http://x/y.png",
    ] {
        assert!(uri_path(bad).is_none(), "{bad:?}");
    }
}

// PLY

fn ply_ascii(vertex_props: &str, vertices: &[&str], faces: &[&str], comment: &str) -> Vec<u8> {
    let mut s = format!(
        "ply\nformat ascii 1.0\n{comment}element vertex {}\n{vertex_props}element face {}\nproperty list uchar int vertex_indices\nproperty list uchar float texcoord\nend_header\n",
        vertices.len(),
        faces.len()
    );
    for v in vertices.iter().chain(faces) {
        s.push_str(v);
        s.push('\n');
    }
    s.into_bytes()
}

#[test]
fn ply_ascii_per_face_texcoord_welds_per_corner_and_attaches_the_texture() {
    let props = "property float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\n";
    let bytes = ply_ascii(
        props,
        &[
            "0 0 0 255 0 0",
            "1 0 0 0 255 0",
            "1 1 0 0 0 255",
            "0 1 0 9 9 9",
        ],
        // Vertex 0 has a different coordinate in each face; vertex 2 has the same in both.
        &["3 0 1 2 6 0 0 1 0 1 1", "3 0 2 3 6 0.5 0.5 1 1 0 1"],
        "comment made by hand\ncomment textureFILE wall.png\n",
    );
    let side = Fake::with(&[("wall.png", &[5, 6])]);
    let mesh = parse_with(ModelFormat::Ply, &bytes, &no_cancel(), &side).unwrap();
    check(&mesh);
    assert_eq!(mesh.triangle_count(), 2);
    assert_eq!(
        mesh.positions.len(),
        5,
        "vertex 0 is split by its coordinate"
    );
    assert_eq!(mesh.colors.len(), 5);
    assert_eq!(mesh.materials.len(), 1);
    assert_eq!(mesh.materials[0].texture.as_deref(), Some(&[5u8, 6][..]));
    assert_eq!(mesh.groups.len(), 1);
    // v is flipped: the first corner's (0, 0) is (0, 1).
    assert!(mesh.uvs.contains(&[0.0, 1.0]));
    assert!(mesh.colors.contains(&[255, 0, 0, 255]));
    // A list that is not two numbers per corner is ignored.
    let bytes = ply_ascii(
        props,
        &["0 0 0 1 1 1", "1 0 0 1 1 1", "1 1 0 1 1 1"],
        &["3 0 1 2 4 0 0 1 1"],
        "",
    );
    let mesh = parse_with(ModelFormat::Ply, &bytes, &no_cancel(), &side).unwrap();
    check(&mesh);
    assert_eq!(mesh.positions.len(), 3);
    assert!(mesh.uvs.is_empty());
}

#[test]
fn ply_missing_texture_file_and_hostile_names_leave_no_material() {
    let props = "property float x\nproperty float y\nproperty float z\n";
    let faces = ["3 0 1 2 6 0 0 1 0 1 1"];
    let verts = ["0 0 0", "1 0 0", "1 1 0"];
    for name in ["gone.png", "../x.png", "/x.png", "C:\\x.png"] {
        let bytes = ply_ascii(
            props,
            &verts,
            &faces,
            &format!("comment TextureFile {name}\n"),
        );
        let side = Fake::default();
        let mesh = parse_with(ModelFormat::Ply, &bytes, &no_cancel(), &side).unwrap();
        check(&mesh);
        assert!(
            mesh.materials.is_empty() && mesh.groups.is_empty(),
            "{name}"
        );
        assert!(side.asked().iter().all(|n| n == "gone.png"), "{name}");
    }
}

#[test]
fn ply_vertex_colours_by_type_and_vertex_uv_without_faces_texcoord() {
    let bytes = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty float red\nproperty ushort green\nproperty char blue\nproperty uchar alpha\nproperty float s\nproperty float t\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 1.0 65535 -5 128 0 0.25\n1 0 0 0.5 0 300 255 1 0.25\n0 1 0 0 0 0 0 0.5 2\n3 0 1 2\n";
    let mesh = parse(ModelFormat::Ply, bytes, &no_cancel()).unwrap();
    check(&mesh);
    assert_eq!(mesh.colors[0], [255, 255, 0, 128]);
    assert_eq!(mesh.colors[1], [128, 0, 255, 255]);
    assert_eq!(mesh.uvs[0], [0.0, 0.75]);
    assert!(mesh.materials.is_empty());
    // No colours or coordinates: the output is the old plain mesh.
    let plain = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n";
    let mesh = parse(ModelFormat::Ply, plain, &no_cancel()).unwrap();
    assert!(mesh.uvs.is_empty() && mesh.colors.is_empty());
}

fn ply_binary() -> Vec<u8> {
    let mut b = b"ply\nformat binary_little_endian 1.0\ncomment TextureFile t.png\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\nelement face 2\nproperty list uchar uint vertex_indices\nproperty list uchar float texcoord\nend_header\n".to_vec();
    for (p, c) in [
        ([0.0f32, 0.0, 0.0], [255u8, 0, 0, 255]),
        ([1.0, 0.0, 0.0], [0, 255, 0, 255]),
        ([1.0, 1.0, 0.0], [0, 0, 255, 255]),
        ([0.0, 1.0, 0.0], [1, 2, 3, 4]),
    ] {
        for v in p {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&c);
    }
    for (idx, uv) in [
        ([0u32, 1, 2], [0.0f32, 0.0, 1.0, 0.0, 1.0, 1.0]),
        ([0, 2, 3], [0.5, 0.5, 1.0, 1.0, 0.0, 1.0]),
    ] {
        b.push(3);
        for i in idx {
            b.extend_from_slice(&i.to_le_bytes());
        }
        b.push(6);
        for v in uv {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    b
}

#[test]
fn ply_binary_per_face_texcoord_and_every_truncation_is_safe() {
    let bytes = ply_binary();
    let side = Fake::with(&[("t.png", &[1])]);
    let mesh = parse_with(ModelFormat::Ply, &bytes, &no_cancel(), &side).unwrap();
    check(&mesh);
    assert_eq!(mesh.positions.len(), 5);
    assert!(mesh.uvs.contains(&[0.5, 0.5]));
    assert_eq!(mesh.materials.len(), 1);
    for n in 0..bytes.len() {
        if let Ok(m) = parse_with(ModelFormat::Ply, &bytes[..n], &no_cancel(), &side) {
            check(&m);
        }
    }
    // Flip every byte of the body in turn.
    let body = bytes.len() - 70;
    for at in body..bytes.len() {
        let mut b = bytes.clone();
        b[at] ^= 0xFF;
        if let Ok(m) = parse_with(ModelFormat::Ply, &b, &no_cancel(), &side) {
            check(&m);
        }
    }
    // A face index past the vertices is an error in this mode too.
    let mut b = bytes;
    let at = b.len() - (1 + 12 + 1 + 24) + 1;
    b[at..at + 4].copy_from_slice(&99u32.to_le_bytes());
    assert!(parse_with(ModelFormat::Ply, &b, &no_cancel(), &side).is_err());
}

// glTF

/// A GLB around `json` and `bin`.
fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(json).unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut bin = bin.to_vec();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = b"glTF".to_vec();
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

/// Positions at 0 (36 bytes), UVs at 36 (24), u16 indices at 60 (6, padded to 8) and eight
/// image bytes at 68.
fn tri_bin() -> Vec<u8> {
    let mut bin = Vec::new();
    for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for v in p {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    for uv in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
        for v in uv {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    for i in [0u16, 1, 2, 0] {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    bin.extend_from_slice(&[0x89, b'P', b'N', b'G', 1, 2, 3, 4]);
    bin
}

fn textured_json(image: &Value) -> Value {
    json!({
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        // Node 0 and its translated child use the same mesh.
        "nodes": [{"mesh": 0, "children": [1]}, {"mesh": 0, "translation": [10, 0, 0]}],
        "meshes": [{"primitives": [
            {"attributes": {"POSITION": 0, "TEXCOORD_0": 1}, "indices": 2, "material": 0},
            {"attributes": {"POSITION": 0, "TEXCOORD_0": 1}, "indices": 2, "material": 1},
            {"attributes": {"POSITION": 0}, "indices": 2}
        ]}],
        "materials": [
            {"name": "skin", "pbrMetallicRoughness": {"baseColorFactor": [0.5, 0.5, 0.5, 0.8],
                "baseColorTexture": {"index": 0}}, "alphaMode": "MASK"},
            {"pbrMetallicRoughness": {"baseColorFactor": [1, 0, 0, 1]}}
        ],
        "textures": [{"source": 0}],
        "images": [image],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"},
            {"bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR"}
        ],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 36},
            {"buffer": 0, "byteOffset": 36, "byteLength": 24},
            {"buffer": 0, "byteOffset": 60, "byteLength": 6},
            {"buffer": 0, "byteOffset": 68, "byteLength": 8}
        ],
        "buffers": [{"byteLength": 76}]
    })
}

fn parse_gltf(bytes: &[u8], side: &Fake) -> Result<Mesh, ModelError> {
    let mesh = parse_with(ModelFormat::Gltf, bytes, &no_cancel(), side)?;
    check(&mesh);
    Ok(mesh)
}

#[test]
fn glb_with_uvs_materials_and_an_embedded_image() {
    let json = textured_json(&json!({"bufferView": 3, "mimeType": "image/png"}));
    let mesh = parse_gltf(&glb(&json, &tri_bin()), &Fake::default()).unwrap();
    // Two visits of the mesh add the two materials once.
    assert_eq!(mesh.materials.len(), 2);
    assert_eq!(
        mesh.groups.len(),
        3,
        "two materials and the plain primitive"
    );
    assert_eq!(mesh.triangle_count(), 6);
    let skin = &mesh.materials[0];
    assert_eq!(skin.name, "skin");
    assert_eq!(skin.texture.as_deref().map(<[u8]>::len), Some(8));
    assert_eq!(skin.alpha_cutoff, Some(0.5));
    // 0.5 linear is about 0.735 as sRGB; alpha is untouched.
    assert!(
        (skin.base_color[0] - 0.7354).abs() < 1e-3,
        "{:?}",
        skin.base_color
    );
    assert!((skin.base_color[3] - 0.8).abs() < 1e-6);
    assert_eq!(mesh.materials[1].base_color, [1.0, 0.0, 0.0, 1.0]);
    assert!(mesh.materials[1].texture.is_none());
    // The glTF v is already image-space.
    assert!(mesh.uvs.contains(&[0.0, 1.0]));
    // Each visit: three vertices with coordinates, three without (the plain primitive).
    assert_eq!(mesh.positions.len(), 12);
}

#[test]
fn glb_hostile_image_references_cost_only_the_texture() {
    let bin = tri_bin();
    let views = [
        json!({"bufferView": 9}),
        json!({"uri": "../x.png"}),
        json!({"uri": "/x.png"}),
        json!({"uri": "%2e%2e/x.png"}),
        json!({"uri": "data:image/png;base64,@@@"}),
        json!({"uri": "http://example.com/x.png"}),
        json!({}),
    ];
    let side = Fake::default();
    for image in views {
        let json = textured_json(&image);
        let mesh = parse_gltf(&glb(&json, &bin), &side).unwrap();
        assert!(mesh.materials[0].texture.is_none(), "{image}");
    }
    assert!(side.asked().is_empty(), "{:?}", side.asked());
    // A view that runs past its buffer, or past u64 arithmetic.
    for (offset, len) in [
        (70u64, 8u64),
        (68, 9),
        (0, u64::MAX),
        (u64::MAX, 8),
        (1 << 40, 1),
    ] {
        let mut json = textured_json(&json!({"bufferView": 3}));
        json["bufferViews"][3]["byteOffset"] = json!(offset);
        json["bufferViews"][3]["byteLength"] = json!(len);
        let mesh = parse_gltf(&glb(&json, &bin), &side).unwrap();
        assert!(mesh.materials[0].texture.is_none(), "{offset} {len}");
    }
    // A texture index or source that does not exist.
    let mut json = textured_json(&json!({"bufferView": 3}));
    json["textures"][0]["source"] = json!(7);
    let mesh = parse_gltf(&glb(&json, &bin), &side).unwrap();
    assert!(mesh.materials[0].texture.is_none());
    // texCoord 1 is not read.
    let mut json = textured_json(&json!({"bufferView": 3}));
    json["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["texCoord"] = json!(1);
    let mesh = parse_gltf(&glb(&json, &bin), &side).unwrap();
    assert!(mesh.materials[0].texture.is_none());
}

#[test]
fn gltf_external_files_go_through_sidecars_and_read_once() {
    let bin = tri_bin();
    let mut json = textured_json(&json!({"uri": "my%20tex.png"}));
    json["images"] = json!([{"uri": "my%20tex.png"}, {"uri": "my tex.png"}]);
    json["textures"] = json!([{"source": 0}, {"source": 1}]);
    json["materials"][1]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 1});
    json["buffers"] = json!([{"byteLength": 76, "uri": "geo/m.bin"}]);
    let side = Fake::with(&[("geo/m.bin", &bin), ("my tex.png", &[4, 4, 4])]);
    let mesh = parse_gltf(json.to_string().as_bytes(), &side).unwrap();
    assert_eq!(mesh.materials.len(), 2);
    assert!(mesh.materials.iter().all(|m| m.texture.is_some()));
    assert!(Arc::ptr_eq(
        mesh.materials[0].texture.as_ref().unwrap(),
        mesh.materials[1].texture.as_ref().unwrap()
    ));
    assert_eq!(
        side.asked().iter().filter(|n| *n == "my tex.png").count(),
        1
    );
    // A hostile buffer path is an error and is never asked for.
    for uri in [
        "../m.bin",
        "/m.bin",
        "%2e%2e%2fm.bin",
        "C:\\m.bin",
        "http://h/m.bin",
    ] {
        let mut json = textured_json(&json!({"bufferView": 3}));
        json["buffers"] = json!([{"byteLength": 76, "uri": uri}]);
        let any = Fake {
            any: Some(bin.clone()),
            ..Fake::default()
        };
        assert!(
            parse_with(
                ModelFormat::Gltf,
                json.to_string().as_bytes(),
                &no_cancel(),
                &any
            )
            .is_err(),
            "{uri}"
        );
        assert!(any.asked().is_empty(), "{uri}: {:?}", any.asked());
    }
}

#[test]
fn gltf_normalized_integer_uvs_and_unusable_uvs() {
    let mut bin = tri_bin();
    // Three u8 pairs, padded to a four byte stride, at the end of the buffer.
    let at = bin.len();
    bin.extend_from_slice(&[0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0]);
    let mut json = textured_json(&json!({"bufferView": 3}));
    json["accessors"][1] = json!({"bufferView": 4, "componentType": 5121, "normalized": true, "count": 3, "type": "VEC2"});
    json["bufferViews"]
        .as_array_mut()
        .unwrap()
        .push(json!({"buffer": 0, "byteOffset": at, "byteLength": 12, "byteStride": 4}));
    json["buffers"][0]["byteLength"] = json!(bin.len());
    let mesh = parse_gltf(&glb(&json, &bin), &Fake::default()).unwrap();
    assert!(mesh.uvs.contains(&[1.0, 0.0]));
    // Not normalized, a wrong count and an accessor outside the buffer: the model has no uvs.
    for edit in [
        json!({"bufferView": 4, "componentType": 5121, "count": 3, "type": "VEC2"}),
        json!({"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC2"}),
        json!({"bufferView": 1, "componentType": 5126, "count": 900, "type": "VEC2"}),
        json!({"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"}),
        json!({"bufferView": 77, "componentType": 5126, "count": 3, "type": "VEC2"}),
    ] {
        let mut j = json.clone();
        j["accessors"][1] = edit;
        let mesh = parse_gltf(&glb(&j, &bin), &Fake::default()).unwrap();
        assert!(mesh.uvs.is_empty());
    }
}

#[test]
fn glb_every_truncation_and_flip_keeps_the_invariants() {
    let json = textured_json(&json!({"bufferView": 3}));
    let bytes = glb(&json, &tri_bin());
    let side = Fake::default();
    for n in (0..bytes.len()).step_by(3) {
        if let Ok(m) = parse_with(ModelFormat::Gltf, &bytes[..n], &no_cancel(), &side) {
            check(&m);
        }
    }
    for at in (0..bytes.len()).step_by(5) {
        let mut b = bytes.clone();
        b[at] ^= 0x55;
        if let Ok(m) = parse_with(ModelFormat::Gltf, &b, &no_cancel(), &side) {
            check(&m);
        }
    }
}

/// A texture seam splits vertices; the closed solid must still count as watertight.
#[test]
fn a_closed_solid_split_by_uv_seams_is_still_watertight() {
    // A tetrahedron whose corner 0 is split in two (two uvs), the faces sharing the points.
    let positions = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
    ];
    let mut mesh = Mesh {
        positions,
        indices: vec![0, 2, 1, 4, 1, 3, 0, 3, 2, 1, 2, 3],
        ..Mesh::default()
    };
    assert_eq!(mesh.facts().watertight, Some(false));
    mesh.uvs = vec![[0.0; 2]; 5];
    assert_eq!(mesh.facts().watertight, Some(true));
}
