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

//! Triangle budgets for the 3D preview (Y5 S2).
//!
//! A model of millions of triangles must not keep the graphics card busy for seconds: a driver
//! reset (TDR) on Windows takes every program that uses the card with it. The preview draws a
//! simplified copy instead: [`simplified`] reduces a mesh to a triangle budget, group by group so
//! each material keeps its own run, and drops the vertices nothing uses. Pure CPU work, no GPU.

use disk_atlas_lib::model::{Group, Mesh};
use meshopt::{SimplifyOptions, VertexDataAdapter};

/// Triangles of the detailed level the viewer draws when the camera rests.
pub const DETAIL_TRIS: usize = 400_000;
/// Triangles of the coarse level drawn while the camera moves, and in wireframe past
/// [`WIRE_FULL_TRIS`].
pub const COARSE_TRIS: usize = 50_000;
/// Wireframe draws the detailed level only up to this many triangles (a line list of about one
/// and a half edges per triangle).
pub const WIRE_FULL_TRIS: usize = 120_000;
/// Triangles of a thumbnail's mesh.
pub const STILL_TRIS: usize = 60_000;

/// Triangles in `mesh`.
pub fn triangles(mesh: &Mesh) -> usize {
    mesh.indices.len() / 3
}

/// `mesh` reduced to about `budget` triangles, or `None` when it already fits. The result keeps
/// the materials, the colours and the texture coordinates of the vertices it still uses.
pub fn simplified(mesh: &Mesh, budget: usize) -> Option<Mesh> {
    let total = triangles(mesh);
    if total <= budget || budget == 0 || mesh.positions.is_empty() {
        return None;
    }
    let ratio = budget as f64 / total as f64;
    let bytes = meshopt::typed_to_bytes(&mesh.positions);
    let adapter = VertexDataAdapter::new(bytes, 12, 0).ok()?;
    // The runs to reduce: the groups, or the whole index buffer when there are none.
    let whole = [Group {
        first: 0,
        count: u32::try_from(mesh.indices.len()).ok()?,
        material: disk_atlas_lib::model::NO_MATERIAL,
    }];
    let runs: &[Group] = if mesh.groups.is_empty() {
        &whole
    } else {
        &mesh.groups
    };
    let mut indices: Vec<u32> = Vec::with_capacity(budget.saturating_mul(3).min(1 << 26));
    let mut groups: Vec<Group> = Vec::with_capacity(runs.len());
    for run in runs {
        let from = run.first as usize;
        let to = from.saturating_add(run.count as usize);
        let Some(slice) = mesh.indices.get(from..to) else {
            continue;
        };
        if slice.is_empty() {
            continue;
        }
        // Each run gets its share, never fewer than a handful of triangles.
        let want = (((slice.len() as f64 * ratio) as usize) / 3 * 3)
            .max(9)
            .min(slice.len());
        let reduced = reduce(slice, &adapter, want);
        let first = u32::try_from(indices.len()).ok()?;
        let count = u32::try_from(reduced.len()).ok()?;
        indices.extend_from_slice(&reduced);
        groups.push(Group {
            first,
            count,
            material: run.material,
        });
    }
    if indices.is_empty() {
        return None;
    }
    // Compact the vertices: map each used vertex to a new slot in order of first use.
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    let has_uvs = mesh.uvs.len() == mesh.positions.len();
    let has_colors = mesh.colors.len() == mesh.positions.len();
    for index in &mut indices {
        let old = *index as usize;
        let slot = remap.get_mut(old)?;
        if *slot == u32::MAX {
            *slot = u32::try_from(positions.len()).ok()?;
            positions.push(mesh.positions[old]);
            if has_uvs {
                uvs.push(mesh.uvs[old]);
            }
            if has_colors {
                colors.push(mesh.colors[old]);
            }
        }
        *index = *slot;
    }
    Some(Mesh {
        positions,
        indices,
        uvs,
        colors,
        materials: mesh.materials.clone(),
        groups: if mesh.groups.is_empty() {
            Vec::new()
        } else {
            groups
        },
    })
}

/// One run of indices reduced to about `want` indices: a normal pass that keeps the run's
/// border in place, then, when that stops well short of the goal, the sloppy pass.
fn reduce(slice: &[u32], adapter: &VertexDataAdapter<'_>, want: usize) -> Vec<u32> {
    let mut error = 0.0f32;
    let mut out = meshopt::simplify(
        slice,
        adapter,
        want,
        0.25,
        SimplifyOptions::LockBorder | SimplifyOptions::Sparse,
        Some(&mut error),
    );
    if out.len() > want.saturating_mul(3) / 2 {
        out = meshopt::simplify_sloppy(slice, adapter, want, 1.0, None);
    }
    out.truncate(out.len() / 3 * 3);
    if out.is_empty() {
        // Nothing survived (a run of slivers): keep its first triangles rather than a hole.
        return slice[..want.min(slice.len()) / 3 * 3].to_vec();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat grid of `n` by `n` quads (2 n^2 triangles), the lower half in group 0 and the rest
    /// in group 1.
    fn grid(n: u32) -> Mesh {
        let mut positions = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                let z = ((x * 7 + y * 13) % 5) as f32 * 0.01;
                positions.push([x as f32, y as f32, z]);
            }
        }
        let mut indices = Vec::new();
        let at = |x: u32, y: u32| y * (n + 1) + x;
        for y in 0..n {
            for x in 0..n {
                indices.extend_from_slice(&[at(x, y), at(x + 1, y), at(x + 1, y + 1)]);
                indices.extend_from_slice(&[at(x, y), at(x + 1, y + 1), at(x, y + 1)]);
            }
        }
        let half = (indices.len() / 6 * 3) as u32;
        let total = indices.len() as u32;
        Mesh {
            uvs: positions.iter().map(|p| [p[0], p[1]]).collect(),
            colors: Vec::new(),
            positions,
            indices,
            materials: vec![
                disk_atlas_lib::model::Material::new("a"),
                disk_atlas_lib::model::Material::new("b"),
            ],
            groups: vec![
                Group {
                    first: 0,
                    count: half,
                    material: 0,
                },
                Group {
                    first: half,
                    count: total - half,
                    material: 1,
                },
            ],
        }
    }

    #[test]
    fn a_mesh_over_budget_is_reduced_with_valid_indices_and_covering_groups() {
        let mesh = grid(100);
        assert_eq!(triangles(&mesh), 20_000);
        let small = simplified(&mesh, 2_000).expect("over budget");
        let tris = triangles(&small);
        assert!((300..=3_000).contains(&tris), "got {tris} triangles");
        assert!(
            small
                .indices
                .iter()
                .all(|&i| (i as usize) < small.positions.len())
        );
        assert_eq!(small.uvs.len(), small.positions.len());
        assert_eq!(small.indices.len() % 3, 0);
        let covered: u32 = small.groups.iter().map(|g| g.count).sum();
        assert_eq!(covered as usize, small.indices.len());
        let mut next = 0;
        for group in &small.groups {
            assert_eq!(group.first, next, "groups follow each other");
            next += group.count;
        }
        assert!(
            small.positions.len() < mesh.positions.len(),
            "unused vertices are dropped"
        );
    }

    #[test]
    fn a_mesh_within_budget_is_left_alone_and_hostile_groups_are_skipped() {
        let mesh = grid(10);
        assert!(simplified(&mesh, 1_000).is_none());
        let mut bad = grid(100);
        bad.groups.push(Group {
            first: u32::MAX - 2,
            count: 9,
            material: 0,
        });
        let small = simplified(&bad, 2_000).expect("reduces the sane groups");
        assert!(
            small
                .indices
                .iter()
                .all(|&i| (i as usize) < small.positions.len())
        );
    }
}
