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

//! A 4x4 transform shared by glTF nodes and 3MF build items.

// Fixed 4x4 arrays walked with loop bounds that are constants, and small
// index arithmetic on those constants: no disk value is ever an index here.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

/// Column-vector affine transform, row-major `m[row][col]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Xform(pub [[f32; 4]; 4]);

impl Xform {
    pub(crate) const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// `self * other`: `other` is applied first.
    pub(crate) fn then_inside(&self, other: &Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for (r, row) in out.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[r][k] * other.0[k][c]).sum();
            }
        }
        Self(out)
    }

    pub(crate) fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        let at = |r: usize| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3];
        [at(0), at(1), at(2)]
    }

    /// Whether the transform mirrors (negative determinant), which flips winding.
    pub(crate) fn mirrors(&self) -> bool {
        let m = &self.0;
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        det < 0.0
    }

    /// From a glTF column-major array of 16.
    pub(crate) fn from_column_major(v: &[f32]) -> Option<Self> {
        let v: &[f32; 16] = v.try_into().ok()?;
        let mut m = [[0.0f32; 4]; 4];
        for c in 0..4 {
            for r in 0..4 {
                m[r][c] = v[c * 4 + r];
            }
        }
        Some(Self(m))
    }

    /// From a 3MF `m00 m01 m02 m10 ... m30 m31 m32` (row-vector convention:
    /// the translation is the last three numbers).
    pub(crate) fn from_3mf(v: &[f32]) -> Option<Self> {
        let v: &[f32; 12] = v.try_into().ok()?;
        let mut m = Self::IDENTITY.0;
        for r in 0..4 {
            for c in 0..3 {
                m[c][r] = v[r * 3 + c];
            }
        }
        Some(Self(m))
    }

    /// glTF translation, rotation (quaternion x y z w) and scale.
    pub(crate) fn from_trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Self {
        let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        let [x, y, z, w] = if n > 0.0 && n.is_finite() {
            q.map(|v| v / n)
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let r = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        let mut m = Self::IDENTITY.0;
        for row in 0..3 {
            for col in 0..3 {
                m[row][col] = r[row][col] * s[col];
            }
            m[row][3] = t[row];
        }
        Self(m)
    }
}
