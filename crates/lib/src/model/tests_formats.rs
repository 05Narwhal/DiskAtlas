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

//! Tests for glTF/GLB and 3MF.

use std::sync::atomic::AtomicBool;

use base64::Engine as _;

use super::*;

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

/// A triangle (u16 indices) used by a node and by its translated child.
fn tri_glb() -> Vec<u8> {
    let mut bin = Vec::new();
    for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for v in p {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    for i in [0u16, 1, 2] {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    bin.extend_from_slice(&[0, 0]);
    let json = format!(
        r#"{{"scene":0,"scenes":[{{"nodes":[0]}}],
        "nodes":[{{"mesh":0,"children":[1]}},{{"mesh":0,"translation":[10,0,0]}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                     {{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],
        "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],
        "buffers":[{{"byteLength":{}}}]}}"#,
        bin.len()
    );
    let mut json = json.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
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

#[test]
fn glb_reads_nodes_and_transforms() {
    let mesh = parse(ModelFormat::Gltf, &tri_glb(), &no_cancel()).unwrap();
    assert_eq!(mesh.triangle_count(), 2);
    assert_eq!(mesh.facts().size(), [11.0, 1.0, 0.0]);
    assert!(!ModelFormat::Gltf.millimetres());
}

#[test]
fn gltf_data_uri_works_and_a_separate_file_is_refused() {
    let glb = tri_glb();
    let bin = &glb[glb.len() - 44..];
    let b64 = base64::engine::general_purpose::STANDARD.encode(bin);
    let json = |uri: &str| {
        format!(
            r#"{{"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                         {{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],
            "buffers":[{{"byteLength":44,"uri":"{uri}"}}]}}"#
        )
    };
    let ok = json(&format!("data:application/octet-stream;base64,{b64}"));
    let mesh = parse(ModelFormat::Gltf, ok.as_bytes(), &no_cancel()).unwrap();
    assert_eq!(mesh.triangle_count(), 1);
    let outside = json("../secret.bin");
    assert!(parse(ModelFormat::Gltf, outside.as_bytes(), &no_cancel()).is_err());
}

#[test]
fn gltf_hostile_inputs_error_without_panic() {
    let glb = tri_glb();
    for n in 0..glb.len() {
        let _ = parse(ModelFormat::Gltf, &glb[..n], &no_cancel());
    }
    for at in [
        4usize,
        8,
        12,
        16,
        glb.len() - 40,
        glb.len() - 8,
        glb.len() - 3,
    ] {
        let mut b = glb.clone();
        b[at] ^= 0xFF;
        let _ = parse(ModelFormat::Gltf, &b, &no_cancel());
    }
    let huge = r#"{"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":4000000000,"type":"VEC3"}],
        "bufferViews":[{"buffer":0}],"buffers":[{"uri":"data:;base64,AAAA"}]}"#;
    assert!(parse(ModelFormat::Gltf, huge.as_bytes(), &no_cancel()).is_err());
    let looped = r#"{"scenes":[{"nodes":[0]}],"nodes":[{"children":[0]}]}"#;
    assert!(parse(ModelFormat::Gltf, looped.as_bytes(), &no_cancel()).is_err());
}

/// A zip with one stored entry.
fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
    let len = (data.len() as u32).to_le_bytes();
    let nlen = (name.len() as u16).to_le_bytes();
    let mut z = Vec::new();
    z.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    z.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(&len);
    z.extend_from_slice(&len);
    z.extend_from_slice(&nlen);
    z.extend_from_slice(&0u16.to_le_bytes());
    z.extend_from_slice(name.as_bytes());
    z.extend_from_slice(data);
    let cd = z.len();
    z.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    z.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(&len);
    z.extend_from_slice(&len);
    z.extend_from_slice(&nlen);
    z.extend_from_slice(&[0u8; 12]);
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(name.as_bytes());
    let cd_len = z.len() - cd;
    z.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    z.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
    z.extend_from_slice(&(cd_len as u32).to_le_bytes());
    z.extend_from_slice(&(cd as u32).to_le_bytes());
    z.extend_from_slice(&0u16.to_le_bytes());
    z
}

const MODEL_XML: &str = r#"<?xml version="1.0"?>
<model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
<resources>
 <object id="1" type="model"><mesh>
  <vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="1"/></vertices>
  <triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/></triangles>
 </mesh></object>
 <object id="2"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object>
</resources>
<build><item objectid="2"/></build></model>"#;

#[test]
fn threemf_scales_units_and_places_components() {
    let zip = stored_zip("3D/3dmodel.model", MODEL_XML.as_bytes());
    let mesh = parse(ModelFormat::ThreeMf, &zip, &no_cancel()).unwrap();
    let f = mesh.facts();
    assert_eq!((f.triangles, f.vertices), (4, 4));
    assert_eq!(f.watertight, Some(true));
    assert_eq!(f.size(), [10.0, 10.0, 10.0]);
    assert_eq!(f.min, [50.0, 0.0, 0.0]);
    assert!(ModelFormat::ThreeMf.millimetres());
}

#[test]
fn threemf_hostile_inputs_error_without_panic() {
    let zip = stored_zip("3D/3dmodel.model", MODEL_XML.as_bytes());
    for n in (0..zip.len()).step_by(7) {
        let _ = parse(ModelFormat::ThreeMf, &zip[..n], &no_cancel());
    }
    for at in [
        0usize,
        18,
        22,
        26,
        30,
        zip.len() - 22,
        zip.len() - 6,
        zip.len() - 10,
    ] {
        let mut b = zip.clone();
        b[at] ^= 0xFF;
        let _ = parse(ModelFormat::ThreeMf, &b, &no_cancel());
    }
    let bad_tri = MODEL_XML.replace(r#"v3="3""#, r#"v3="99""#);
    let z = stored_zip("3D/3dmodel.model", bad_tri.as_bytes());
    assert!(parse(ModelFormat::ThreeMf, &z, &no_cancel()).is_err());
    let looped = r#"<model><resources><object id="1"><components><component objectid="1"/></components></object></resources><build><item objectid="1"/></build></model>"#;
    let z = stored_zip("3D/3dmodel.model", looped.as_bytes());
    assert!(parse(ModelFormat::ThreeMf, &z, &no_cancel()).is_err());
    assert!(parse(ModelFormat::ThreeMf, b"hello", &no_cancel()).is_err());
}

#[test]
fn extension_lookup_knows_the_new_formats() {
    assert_eq!(ModelFormat::from_name("a.GLB"), Some(ModelFormat::Gltf));
    assert_eq!(ModelFormat::from_name("a.gltf"), Some(ModelFormat::Gltf));
    assert_eq!(ModelFormat::from_name("a.3mf"), Some(ModelFormat::ThreeMf));
}
