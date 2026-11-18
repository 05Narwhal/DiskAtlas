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
//! position so STL's three vertices per triangle become an indexed mesh.

mod gltf;
mod obj;
mod ply;
mod stl;
mod threemf;
mod xform;

use std::collections::HashMap;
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

/// A welded triangle mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Unique vertex positions.
    pub positions: Vec<[f32; 3]>,
    /// Three indices into `positions` per triangle, all in range.
    pub indices: Vec<u32>,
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
        let mut edges: Vec<u64> = Vec::with_capacity(self.indices.len());
        for tri in self.indices.as_chunks::<3>().0.iter() {
            let (Some(&a), Some(&b), Some(&c)) = (tri.first(), tri.get(1), tri.get(2)) else {
                return false;
            };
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
    seen: HashMap<[u32; 3], u32>,
}

impl Builder {
    pub(crate) fn new() -> Self {
        Self {
            mesh: Mesh::default(),
            seen: HashMap::new(),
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
        if self.mesh.positions.len() >= MAX_VERTICES {
            return Err(ModelError::TooLarge("more than 20 million vertices"));
        }
        let i = u32::try_from(self.mesh.positions.len())
            .map_err(|_| ModelError::TooLarge("too many vertices"))?;
        self.mesh.positions.push(p);
        self.seen.insert(key, i);
        Ok(i)
    }

    /// Adds a triangle by welded indices; degenerate ones are dropped.
    pub(crate) fn triangle(&mut self, a: u32, b: u32, c: u32) -> Result<(), ModelError> {
        if a == b || b == c || a == c {
            return Ok(());
        }
        if self.mesh.indices.len() / 3 >= MAX_TRIANGLES {
            return Err(ModelError::TooLarge("more than 20 million triangles"));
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

    pub(crate) fn finish(self) -> Result<Mesh, ModelError> {
        if self.mesh.indices.is_empty() {
            return Err(ModelError::Empty);
        }
        Ok(self.mesh)
    }
}

/// Checks `cancel` on every 4096th value of `n`.
pub(crate) fn check_cancel(cancel: &AtomicBool, n: usize) -> Result<(), ModelError> {
    if n.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
        return Err(ModelError::Cancelled);
    }
    Ok(())
}

/// Parses `bytes` as `format`.
pub fn parse(format: ModelFormat, bytes: &[u8], cancel: &AtomicBool) -> Result<Mesh, ModelError> {
    if bytes.len() as u64 > MAX_MODEL_FILE {
        return Err(ModelError::TooLarge("over 512 MiB"));
    }
    match format {
        ModelFormat::Stl => stl::parse(bytes, cancel),
        ModelFormat::Obj => obj::parse(bytes, cancel),
        ModelFormat::Ply => ply::parse(bytes, cancel),
        ModelFormat::Gltf => gltf::parse(bytes, cancel),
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
