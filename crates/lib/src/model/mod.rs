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

//! 3D model files: STL, OBJ, PLY, glTF/GLB and 3MF, parsed into one welded triangle mesh.
//!
//! The bytes are hostile. Every count and index is checked, sizes are
//! capped by [`MAX_MODEL_FILE`], [`MAX_TRIANGLES`] and [`MAX_VERTICES`], and
//! a parser returns an error rather than panic. Vertices are welded by
//! position (and by texture coordinate and colour where the format has them) so STL's three
//! vertices per triangle become an indexed mesh.
//!
//! OBJ, PLY and glTF may carry colours, texture coordinates and materials. A file that sits
//! next to the model (an MTL, a texture, a glTF `.bin`) is read through [`Sidecars`], which the
//! caller implements; [`parse`] has none.

mod gltf;
mod mtl;
mod obj;
mod ply;
mod stl;
mod textures;
mod threemf;
mod xform;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Largest model file read (design `r1` §7.1).
pub const MAX_MODEL_FILE: u64 = 512 * 1024 * 1024;
/// Most triangles kept.
pub const MAX_TRIANGLES: usize = 20_000_000;
/// Most vertices kept.
pub const MAX_VERTICES: usize = 20_000_000;
/// The watertight check is skipped above this many triangles.
pub const WATERTIGHT_CAP: usize = 2_000_000;
/// Most corners one polygon face may have.
const MAX_POLYGON: usize = 1024;
/// Most materials kept; more are an error.
pub const MAX_MATERIALS: usize = 4096;
/// Most distinct textures kept; a material past this keeps its colour and loses its picture.
pub const MAX_TEXTURES: usize = 64;
/// Most encoded texture bytes kept across all textures.
pub const MAX_TEXTURE_BYTES: usize = 256 * 1024 * 1024;
/// Largest one sidecar file read (a texture, an MTL, a `.bin`).
pub const MAX_SIDECAR: usize = 128 * 1024 * 1024;
/// The material id of a triangle that has none.
pub const NO_MATERIAL: u32 = u32::MAX;

/// A model format this module reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelFormat {
    /// Stereolithography, ASCII or binary.
    Stl,
    /// Wavefront OBJ (geometry only).
    Obj,
    /// Polygon File Format, ASCII or binary.
    Ply,
    /// glTF 2.0 (JSON) or GLB (binary container).
    Gltf,
    /// 3D Manufacturing Format (zip of XML).
    ThreeMf,
}

impl ModelFormat {
    /// The format for a file name's extension, case-insensitive.
    pub fn from_name(name: &str) -> Option<Self> {
        let (_, ext) = name.rsplit_once('.')?;
        match ext.to_ascii_lowercase().as_str() {
            "stl" => Some(Self::Stl),
            "obj" => Some(Self::Obj),
            "ply" => Some(Self::Ply),
            "gltf" | "glb" => Some(Self::Gltf),
            "3mf" => Some(Self::ThreeMf),
            _ => None,
        }
    }

    /// Whether file units are assumed to be millimetres (said in the facts).
    pub fn millimetres(self) -> bool {
        matches!(self, Self::Stl | Self::ThreeMf)
    }
}

/// Why a model could not be read. The text is for the user.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ModelError {
    /// The file is not valid for its format.
    #[error("This model file is damaged: {0}.")]
    Malformed(&'static str),
    /// A limit was passed.
    #[error("This model is too large to preview ({0}).")]
    TooLarge(&'static str),
    /// The model has no triangles.
    #[error("This model has no triangles.")]
    Empty,
    /// The read was cancelled.
    #[error("Cancelled.")]
    Cancelled,
}

/// Files next to a model, read by relative path. The caller decides what that means (a host
/// folder, nothing). The parser never builds a host path itself and never asks for more than
/// `limit` bytes.
pub trait Sidecars {
    /// The bytes of the file at `relative` (forward slashes, no `..`, not absolute), or `None`
    /// when it is missing, unreadable or longer than `limit`.
    fn read(&self, relative: &str, limit: usize) -> Option<Vec<u8>>;
}

/// No sidecars: every read is `None`.
pub struct NoSidecars;

impl Sidecars for NoSidecars {
    fn read(&self, _relative: &str, _limit: usize) -> Option<Vec<u8>> {
        None
    }
}

/// A surface the triangles of a [`Group`] share.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// The name in the file, for the user; may be empty.
    pub name: String,
    /// Red, green, blue (sRGB-encoded, as shown) and alpha. Multiplies the texture.
    pub base_color: [f32; 4],
    /// The encoded picture (PNG, JPEG, ...) the colour is sampled from, if any.
    pub texture: Option<Arc<[u8]>>,
    /// Texels with alpha below this are not drawn (glTF `MASK`).
    pub alpha_cutoff: Option<f32>,
}

impl Material {
    /// A plain white material called `name`.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.chars().take(256).collect(),
            base_color: [1.0; 4],
            texture: None,
            alpha_cutoff: None,
        }
    }
}

/// A run of triangles with one material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    /// Offset into `indices` of the first corner; a multiple of three.
    pub first: u32,
    /// Number of corners; a multiple of three.
    pub count: u32,
    /// Index into `materials`, or [`NO_MATERIAL`].
    pub material: u32,
}

/// A welded triangle mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Unique vertex positions.
    pub positions: Vec<[f32; 3]>,
    /// Three indices into `positions` per triangle, all in range.
    pub indices: Vec<u32>,
    /// Texture coordinates, `u` right and `v` down (image rows run top to bottom). Empty, or one
    /// per vertex.
    pub uvs: Vec<[f32; 2]>,
    /// Vertex colours, sRGB with alpha. Empty, or one per vertex.
    pub colors: Vec<[u8; 4]>,
    /// The materials `groups` refer to.
    pub materials: Vec<Material>,
    /// Triangle runs by material, in index order, covering all of `indices`. Empty when no
    /// triangle has a material.
    pub groups: Vec<Group>,
}

/// What the Properties and preview panels say about a model.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelFacts {
    /// Triangles.
    pub triangles: usize,
    /// Welded vertices.
    pub vertices: usize,
    /// Smallest corner of the bounding box.
    pub min: [f32; 3],
    /// Largest corner of the bounding box.
    pub max: [f32; 3],
    /// Every edge shared by exactly two triangles. `None` when the model
    /// is past [`WATERTIGHT_CAP`] and was not checked.
    pub watertight: Option<bool>,
}

impl ModelFacts {
    /// Box size along each axis.
    pub fn size(&self) -> [f32; 3] {
        [
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
            self.max[2] - self.min[2],
        ]
    }
}

impl Mesh {
    /// Triangle count.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Bounding box and counts. Blocking; the edge check is capped.
    pub fn facts(&self) -> ModelFacts {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for axis in 0..3 {
                if let (Some(lo), Some(hi), Some(v)) =
                    (min.get_mut(axis), max.get_mut(axis), p.get(axis))
                {
                    *lo = lo.min(*v);
                    *hi = hi.max(*v);
                }
            }
        }
        if self.positions.is_empty() {
            min = [0.0; 3];
            max = [0.0; 3];
        }
        let triangles = self.triangle_count();
        ModelFacts {
            triangles,
            vertices: self.positions.len(),
            min,
            max,
            watertight: (triangles <= WATERTIGHT_CAP).then(|| self.is_watertight()),
        }
    }

    fn is_watertight(&self) -> bool {
        // Vertices split by a texture seam or a colour change are one point for this check.
        let split = !self.uvs.is_empty() || !self.colors.is_empty();
        let canonical: Vec<u32> = if split {
            let mut seen: HashMap<[u32; 3], u32> = HashMap::new();
            self.positions
                .iter()
                .enumerate()
                .map(|(n, p)| {
                    let at = u32::try_from(n).unwrap_or(u32::MAX);
                    *seen.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(at)
                })
                .collect()
        } else {
            Vec::new()
        };
        let weld = |i: u32| -> u32 {
            if split {
                usize::try_from(i)
                    .ok()
                    .and_then(|i| canonical.get(i))
                    .copied()
                    .unwrap_or(i)
            } else {
                i
            }
        };
        let mut edges: Vec<u64> = Vec::with_capacity(self.indices.len());
        for tri in self.indices.as_chunks::<3>().0.iter() {
            let (Some(&a), Some(&b), Some(&c)) = (tri.first(), tri.get(1), tri.get(2)) else {
                return false;
            };
            let (a, b, c) = (weld(a), weld(b), weld(c));
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let (lo, hi) = if p < q { (p, q) } else { (q, p) };
                edges.push((u64::from(lo) << 32) | u64::from(hi));
            }
        }
        edges.sort_unstable();
        let mut at = 0;
        while let Some(&edge) = edges.get(at) {
            let run = edges
                .get(at..)
                .map_or(0, |rest| rest.iter().take_while(|e| **e == edge).count());
            if run != 2 {
                return false;
            }
            at = at.saturating_add(run);
        }
        !edges.is_empty()
    }
}

/// Collects triangles, welding equal positions and enforcing the limits.
pub(crate) struct Builder {
    mesh: Mesh,
    /// Welded by position alone (no texture coordinate, no colour).
    seen: HashMap<[u32; 3], u32>,
    /// Welded by position, texture coordinate and colour.
    seen_attr: HashMap<([u32; 3], [u32; 2], u32), u32>,
    /// The material of each triangle; empty until a triangle gets one.
    tri_material: Vec<u32>,
    current: u32,
    texture_bytes: usize,
    textures: usize,
}

impl Builder {
    pub(crate) fn new() -> Self {
        Self {
            mesh: Mesh::default(),
            seen: HashMap::new(),
            seen_attr: HashMap::new(),
            tri_material: Vec::new(),
            current: NO_MATERIAL,
            texture_bytes: 0,
            textures: 0,
        }
    }

    /// The welded index of `p`. Non-finite coordinates are an error.
    pub(crate) fn vertex(&mut self, p: [f32; 3]) -> Result<u32, ModelError> {
        if !p.iter().all(|v| v.is_finite()) {
            return Err(ModelError::Malformed("a coordinate is not a number"));
        }
        // -0.0 and 0.0 are one position.
        let key = p.map(|v| (v + 0.0).to_bits());
        if let Some(&i) = self.seen.get(&key) {
            return Ok(i);
        }
        let i = self.push_vertex(p, None, None)?;
        self.seen.insert(key, i);
        Ok(i)
    }

    /// Like [`Builder::vertex`], welding on the texture coordinate and colour too. A vertex given
    /// neither is the same as `vertex`. Non-finite values are an error.
    pub(crate) fn vertex_attr(
        &mut self,
        p: [f32; 3],
        uv: Option<[f32; 2]>,
        color: Option<[u8; 4]>,
    ) -> Result<u32, ModelError> {
        if uv.is_none() && color.is_none() {
            return self.vertex(p);
        }
        if !p.iter().all(|v| v.is_finite()) || !uv.is_none_or(|t| t.iter().all(|v| v.is_finite())) {
            return Err(ModelError::Malformed("a coordinate is not a number"));
        }
        let key = (
            p.map(|v| (v + 0.0).to_bits()),
            uv.unwrap_or([0.0; 2]).map(|v| (v + 0.0).to_bits()),
            color.map_or(0, u32::from_le_bytes),
        );
        if let Some(&i) = self.seen_attr.get(&key) {
            return Ok(i);
        }
        let i = self.push_vertex(p, uv, color)?;
        self.seen_attr.insert(key, i);
        Ok(i)
    }

    fn push_vertex(
        &mut self,
        p: [f32; 3],
        uv: Option<[f32; 2]>,
        color: Option<[u8; 4]>,
    ) -> Result<u32, ModelError> {
        if self.mesh.positions.len() >= MAX_VERTICES {
            return Err(ModelError::TooLarge("more than 20 million vertices"));
        }
        let i = u32::try_from(self.mesh.positions.len())
            .map_err(|_| ModelError::TooLarge("too many vertices"))?;
        // The per-vertex arrays start at the first vertex that has the attribute; the vertices
        // before it get a neutral value.
        if uv.is_some() || !self.mesh.uvs.is_empty() {
            self.mesh.uvs.resize(self.mesh.positions.len(), [0.0; 2]);
            self.mesh.uvs.push(uv.unwrap_or([0.0; 2]));
        }
        if color.is_some() || !self.mesh.colors.is_empty() {
            self.mesh.colors.resize(self.mesh.positions.len(), [255; 4]);
            self.mesh.colors.push(color.unwrap_or([255; 4]));
        }
        self.mesh.positions.push(p);
        Ok(i)
    }

    /// Registers `material` and returns its id. At most [`MAX_MATERIALS`].
    pub(crate) fn add_material(&mut self, material: Material) -> Result<u32, ModelError> {
        if self.mesh.materials.len() >= MAX_MATERIALS {
            return Err(ModelError::TooLarge("too many materials"));
        }
        let id = u32::try_from(self.mesh.materials.len())
            .map_err(|_| ModelError::TooLarge("too many materials"))?;
        self.mesh.materials.push(material);
        Ok(id)
    }

    /// Counts a texture of `bytes` against [`MAX_TEXTURES`] and [`MAX_TEXTURE_BYTES`]; `false`
    /// means the texture must be dropped (the material keeps its colour). Call once per
    /// distinct texture, not once per material that uses it.
    pub(crate) fn admit_texture(&mut self, bytes: usize) -> bool {
        if self.textures >= MAX_TEXTURES
            || self.texture_bytes.saturating_add(bytes) > MAX_TEXTURE_BYTES
        {
            return false;
        }
        self.textures = self.textures.saturating_add(1);
        self.texture_bytes = self.texture_bytes.saturating_add(bytes);
        true
    }

    /// The material of the triangles added from now on (`None` for none).
    pub(crate) fn use_material(&mut self, id: Option<u32>) {
        self.current = id.unwrap_or(NO_MATERIAL);
    }

    /// Adds a triangle by welded indices; degenerate ones are dropped.
    pub(crate) fn triangle(&mut self, a: u32, b: u32, c: u32) -> Result<(), ModelError> {
        if a == b || b == c || a == c {
            return Ok(());
        }
        if self.mesh.indices.len() / 3 >= MAX_TRIANGLES {
            return Err(ModelError::TooLarge("more than 20 million triangles"));
        }
        // Tracking starts at the first triangle that has a material (including the very first
        // triangle, when `tri_material` is still empty and so is `indices`).
        let done = self.mesh.indices.len() / 3;
        if self.current != NO_MATERIAL && self.tri_material.len() < done {
            self.tri_material.resize(done, NO_MATERIAL);
        }
        if self.current != NO_MATERIAL || !self.tri_material.is_empty() {
            self.tri_material.push(self.current);
        }
        self.mesh.indices.extend_from_slice(&[a, b, c]);
        Ok(())
    }

    pub(crate) fn triangle_points(
        &mut self,
        a: [f32; 3],
        b: [f32; 3],
        c: [f32; 3],
    ) -> Result<(), ModelError> {
        let (a, b, c) = (self.vertex(a)?, self.vertex(b)?, self.vertex(c)?);
        self.triangle(a, b, c)
    }

    pub(crate) fn finish(mut self) -> Result<Mesh, ModelError> {
        if self.mesh.indices.is_empty() {
            return Err(ModelError::Empty);
        }
        if !self.tri_material.is_empty() {
            self.group_by_material();
        }
        Ok(self.mesh)
    }

    /// Reorders the triangles into one run per material (stable within a material) and fills
    /// `groups`. Bounded by the number of materials, not by how often the file switched.
    #[allow(clippy::arithmetic_side_effects)] // counts and offsets are bounded by MAX_TRIANGLES
    fn group_by_material(&mut self) {
        let materials = self.mesh.materials.len();
        // Slot `materials` holds the triangles with no material.
        let slot = |m: u32| {
            usize::try_from(m)
                .ok()
                .filter(|m| *m < materials)
                .unwrap_or(materials)
        };
        let mut counts = vec![0usize; materials + 1];
        for m in &self.tri_material {
            if let Some(c) = counts.get_mut(slot(*m)) {
                *c += 1;
            }
        }
        let mut next = vec![0usize; materials + 1];
        let mut at = 0usize;
        for (n, c) in counts.iter().enumerate() {
            if let Some(s) = next.get_mut(n) {
                *s = at;
            }
            at += c;
        }
        let mut sorted = vec![0u32; self.mesh.indices.len()];
        for (tri, m) in self
            .mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .zip(&self.tri_material)
        {
            if let Some(to) = next.get_mut(slot(*m)) {
                if let Some(out) = sorted.get_mut(*to * 3..*to * 3 + 3) {
                    out.copy_from_slice(tri);
                }
                *to += 1;
            }
        }
        self.mesh.indices = sorted;
        let mut first = 0usize;
        for (n, c) in counts.iter().enumerate() {
            if *c > 0 {
                let material = if n == materials {
                    NO_MATERIAL
                } else {
                    u32::try_from(n).unwrap_or(NO_MATERIAL)
                };
                // Counts are bounded by MAX_TRIANGLES, so the corner offsets fit u32.
                self.mesh.groups.push(Group {
                    first: u32::try_from(first * 3).unwrap_or(u32::MAX),
                    count: u32::try_from(c * 3).unwrap_or(u32::MAX),
                    material,
                });
            }
            first += c;
        }
    }
}

/// Checks `cancel` on every 4096th value of `n`.
pub(crate) fn check_cancel(cancel: &AtomicBool, n: usize) -> Result<(), ModelError> {
    if n.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
        return Err(ModelError::Cancelled);
    }
    Ok(())
}

/// Parses `bytes` as `format`, with no files next to it.
pub fn parse(format: ModelFormat, bytes: &[u8], cancel: &AtomicBool) -> Result<Mesh, ModelError> {
    parse_with(format, bytes, cancel, &NoSidecars)
}

/// Parses `bytes` as `format`; `sidecars` supplies the MTL, textures and glTF buffers that sit
/// next to the file. A missing sidecar is not an error: the model is shown without it.
pub fn parse_with(
    format: ModelFormat,
    bytes: &[u8],
    cancel: &AtomicBool,
    sidecars: &dyn Sidecars,
) -> Result<Mesh, ModelError> {
    if bytes.len() as u64 > MAX_MODEL_FILE {
        return Err(ModelError::TooLarge("over 512 MiB"));
    }
    match format {
        ModelFormat::Stl => stl::parse(bytes, cancel),
        ModelFormat::Obj => obj::parse(bytes, cancel, sidecars),
        ModelFormat::Ply => ply::parse(bytes, cancel, sidecars),
        ModelFormat::Gltf => gltf::parse(bytes, cancel, sidecars),
        ModelFormat::ThreeMf => threemf::parse(bytes, cancel),
    }
}

/// Splits `polygon` (welded indices) into a triangle fan.
pub(crate) fn fan(b: &mut Builder, polygon: &[u32]) -> Result<(), ModelError> {
    if polygon.len() > MAX_POLYGON {
        return Err(ModelError::Malformed("a face has too many corners"));
    }
    let Some((&first, rest)) = polygon.split_first() else {
        return Ok(());
    };
    for pair in rest.windows(2) {
        if let (Some(&p), Some(&q)) = (pair.first(), pair.get(1)) {
            b.triangle(first, p, q)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_formats;

#[cfg(test)]
mod tests_textured;
