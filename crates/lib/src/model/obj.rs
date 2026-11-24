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

//! Wavefront OBJ: vertices, texture coordinates, faces and, through `mtllib` and `usemtl`,
//! materials with a diffuse colour and texture. Normals are ignored. An MTL or texture that
//! cannot be read is skipped; the model is then shown without it.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use super::mtl::{self, MtlDef};
use super::textures::{Textures, clean_path, dir_of};
use super::{
    Builder, MAX_MATERIALS, MAX_SIDECAR, MAX_VERTICES, Material, Mesh, ModelError, Sidecars,
    check_cancel, fan,
};

const UNSET: u32 = u32::MAX;
/// Most MTL files read.
const MAX_MTL_FILES: usize = 16;

/// The materials the `mtllib` lines made known, turned into builder materials on first use.
struct Materials {
    /// Definitions by name, with the folder of the MTL they came from.
    defs: HashMap<String, (MtlDef, String)>,
    ids: HashMap<String, Option<u32>>,
    read: HashSet<String>,
    textures: Textures,
}

impl Materials {
    fn new() -> Self {
        Self {
            defs: HashMap::new(),
            ids: HashMap::new(),
            read: HashSet::new(),
            textures: Textures::default(),
        }
    }

    /// Reads the MTL named `name` (a later definition of a name wins).
    fn load(
        &mut self,
        name: &str,
        sidecars: &dyn Sidecars,
        cancel: &AtomicBool,
    ) -> Result<(), ModelError> {
        if self.read.len() >= MAX_MTL_FILES {
            return Ok(());
        }
        let Some(path) = clean_path(name) else {
            return Ok(());
        };
        if !self.read.insert(path.clone()) {
            return Ok(());
        }
        let Some(bytes) = sidecars.read(&path, MAX_SIDECAR) else {
            return Ok(());
        };
        let dir = dir_of(&path).to_owned();
        for def in mtl::parse(&bytes, cancel)? {
            if self.defs.len() >= MAX_MATERIALS && !self.defs.contains_key(&def.name) {
                break;
            }
            self.defs.insert(def.name.clone(), (def, dir.clone()));
        }
        Ok(())
    }

    /// The builder material for `name`, made (and its texture read) on first use.
    fn resolve(
        &mut self,
        name: &str,
        builder: &mut Builder,
        sidecars: &dyn Sidecars,
    ) -> Option<u32> {
        if let Some(id) = self.ids.get(name) {
            return *id;
        }
        let (def, dir) = self.defs.get(name)?;
        let mut material = Material::new(&def.name);
        material.base_color = [def.color[0], def.color[1], def.color[2], def.alpha];
        if let Some(map) = &def.map_kd {
            material.texture = self.textures.load_near(dir, map, sidecars, builder);
        }
        let id = builder.add_material(material).ok();
        self.ids.insert(name.to_owned(), id);
        id
    }
}

pub(super) fn parse(
    bytes: &[u8],
    cancel: &AtomicBool,
    sidecars: &dyn Sidecars,
) -> Result<Mesh, ModelError> {
    let text = String::from_utf8_lossy(bytes);
    let mut raw: Vec<[f32; 3]> = Vec::new();
    // Texture coordinates with v already flipped; a number that did not parse is NaN.
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    // Welded index of each raw vertex used without a texture coordinate.
    let mut welded: Vec<u32> = Vec::new();
    // Welded index of each (vertex, texture coordinate) pair, to skip rehashing floats.
    let mut paired: HashMap<(u32, u32), u32> = HashMap::new();
    let mut builder = Builder::new();
    let mut materials = Materials::new();
    let mut polygon: Vec<u32> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        check_cancel(cancel, n)?;
        let line = line.trim_start();
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            Some("v") => {
                if raw.len() >= MAX_VERTICES {
                    return Err(ModelError::TooLarge("more than 20 million vertices"));
                }
                let mut p = [0.0f32; 3];
                for value in &mut p {
                    *value = words
                        .next()
                        .and_then(|t| t.parse::<f32>().ok())
                        .ok_or(ModelError::Malformed("a vertex is not three numbers"))?;
                }
                if !p.iter().all(|v| v.is_finite()) {
                    return Err(ModelError::Malformed("a coordinate is not a number"));
                }
                raw.push(p);
                welded.push(UNSET);
            }
            Some("vt") => {
                if uvs.len() >= MAX_VERTICES {
                    return Err(ModelError::TooLarge("too many texture coordinates"));
                }
                let u = words.next().and_then(|t| t.parse::<f32>().ok());
                let v = match words.next() {
                    None => Some(0.0),
                    Some(t) => t.parse::<f32>().ok(),
                };
                uvs.push(match (u, v) {
                    (Some(u), Some(v)) => [u, 1.0 - v],
                    _ => [f32::NAN; 2],
                });
            }
            Some("mtllib") => {
                for name in words {
                    materials.load(name, sidecars, cancel)?;
                }
            }
            Some("usemtl") => {
                let name = line.get("usemtl".len()..).unwrap_or("").trim();
                let id = materials.resolve(name, &mut builder, sidecars);
                builder.use_material(id);
            }
            Some("f") => {
                polygon.clear();
                for word in words {
                    let mut parts = word.split('/');
                    let index = resolve(parts.next().unwrap_or(""), raw.len())?;
                    let p = *raw
                        .get(index)
                        .ok_or(ModelError::Malformed("a face uses a missing vertex"))?;
                    // A missing, out-of-range or unreadable texture coordinate is no coordinate.
                    let uv_at = parts
                        .next()
                        .filter(|t| !t.is_empty())
                        .and_then(|t| resolve(t, uvs.len()).ok())
                        .filter(|t| {
                            uvs.get(*t)
                                .is_some_and(|uv| uv.iter().all(|c| c.is_finite()))
                        });
                    let id = match uv_at {
                        Some(t) => {
                            let key = (
                                u32::try_from(index).unwrap_or(u32::MAX),
                                u32::try_from(t).unwrap_or(u32::MAX),
                            );
                            match paired.get(&key) {
                                Some(id) => *id,
                                None => {
                                    let uv = uvs.get(t).copied();
                                    let id = builder.vertex_attr(p, uv, None)?;
                                    if paired.len() < MAX_VERTICES {
                                        paired.insert(key, id);
                                    }
                                    id
                                }
                            }
                        }
                        None => {
                            let slot = welded
                                .get_mut(index)
                                .ok_or(ModelError::Malformed("a face uses a missing vertex"))?;
                            if *slot == UNSET {
                                *slot = builder.vertex(p)?;
                            }
                            *slot
                        }
                    };
                    polygon.push(id);
                    if polygon.len() > 1024 {
                        return Err(ModelError::Malformed("a face has too many corners"));
                    }
                }
                if polygon.len() < 3 {
                    return Err(ModelError::Malformed("a face has fewer than three corners"));
                }
                fan(&mut builder, &polygon)?;
            }
            _ => {}
        }
    }
    builder.finish()
}

/// The zero-based index an OBJ index (`7`, `-1`) names among `count` items.
fn resolve(token: &str, count: usize) -> Result<usize, ModelError> {
    let value: i64 = token
        .parse()
        .map_err(|_| ModelError::Malformed("a face index is not a number"))?;
    let count = i64::try_from(count).map_err(|_| ModelError::TooLarge("too many vertices"))?;
    let zero_based = match value {
        1.. => value.checked_sub(1),
        0 => None,
        _ => count.checked_add(value),
    };
    zero_based
        .filter(|i| *i >= 0 && *i < count)
        .and_then(|i| usize::try_from(i).ok())
        .ok_or(ModelError::Malformed("a face uses a missing vertex"))
}
