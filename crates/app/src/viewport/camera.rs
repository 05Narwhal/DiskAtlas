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

//! The viewer's orbit camera: pure maths, tested without a GPU.

/// Column-major 4x4 matrix, as WGSL reads it.
type Mat = [f32; 16];

/// An orbit camera around the model's centre. The model is a unit box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Turn about the vertical axis, radians.
    pub yaw: f32,
    /// Tilt, radians, kept inside (-pi/2, pi/2).
    pub pitch: f32,
    /// 1.0 fits the model; larger is closer.
    pub zoom: f32,
    /// Shift across the screen, in model units.
    pub pan: [f32; 2],
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.45,
            zoom: 1.0,
            pan: [0.0, 0.0],
        }
    }
}

const FOV_Y: f32 = 0.6;
const MIN_ZOOM: f32 = 0.1;
const MAX_ZOOM: f32 = 200.0;
// Far enough that the unit box's bounding sphere (radius 0.87) fits the frame.
const DISTANCE: f32 = 3.0;

impl Camera {
    /// Turns by a drag of `dx`, `dy` pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw += dx * 0.008;
        let limit = std::f32::consts::FRAC_PI_2 - 0.01;
        self.pitch = (self.pitch + dy * 0.008).clamp(-limit, limit);
    }

    /// Zooms by `steps` wheel notches (positive is closer).
    pub fn zoom_by(&mut self, steps: f32) {
        self.zoom = (self.zoom * 1.12f32.powf(steps)).clamp(MIN_ZOOM, MAX_ZOOM);
    }

    /// Moves by a drag of `dx`, `dy` pixels in a viewport `height` pixels high.
    pub fn pan_by(&mut self, dx: f32, dy: f32, height: f32) {
        let per_pixel = DISTANCE / self.zoom * (FOV_Y * 0.5).tan() * 2.0 / height.max(1.0);
        self.pan[0] += dx * per_pixel;
        self.pan[1] -= dy * per_pixel;
    }

    /// (model-view-projection, model-view) for a viewport of this aspect ratio.
    pub fn matrices(&self, aspect: f32) -> (Mat, Mat) {
        // Z is up in most model files: stand it on the screen's vertical.
        let model = mul(
            &rot_x(self.pitch),
            &mul(&rot_y(self.yaw), &rot_x(-std::f32::consts::FRAC_PI_2)),
        );
        let view = mul(
            &translate(self.pan[0], self.pan[1], -DISTANCE / self.zoom),
            &model,
        );
        let proj = perspective(FOV_Y, aspect.max(0.01), 0.01, 100.0);
        (mul(&proj, &view), view)
    }
}

fn identity() -> Mat {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

fn translate(x: f32, y: f32, z: f32) -> Mat {
    let mut m = identity();
    m[12] = x;
    m[13] = y;
    m[14] = z;
    m
}

fn rot_x(a: f32) -> Mat {
    let (s, c) = a.sin_cos();
    let mut m = identity();
    m[5] = c;
    m[6] = s;
    m[9] = -s;
    m[10] = c;
    m
}

fn rot_y(a: f32) -> Mat {
    let (s, c) = a.sin_cos();
    let mut m = identity();
    m[0] = c;
    m[2] = -s;
    m[8] = s;
    m[10] = c;
    m
}

/// Right-handed, depth 0 to 1 (wgpu's clip space).
fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat {
    let f = 1.0 / (fov_y * 0.5).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect;
    m[5] = f;
    m[10] = far / (near - far);
    m[11] = -1.0;
    m[14] = near * far / (near - far);
    m
}

fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(m: &Mat, p: [f32; 3]) -> [f32; 3] {
        let v = |row: usize| m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row];
        let w = v(3);
        [v(0) / w, v(1) / w, v(2) / w]
    }

    #[test]
    fn centre_projects_to_the_middle_in_front() {
        let (mvp, _) = Camera::default().matrices(1.5);
        let c = project(&mvp, [0.0, 0.0, 0.0]);
        assert!(c[0].abs() < 1e-5 && c[1].abs() < 1e-5);
        assert!((0.0..1.0).contains(&c[2]));
    }

    #[test]
    fn the_unit_box_fits_at_zoom_one() {
        let (mvp, _) = Camera::default().matrices(1.0);
        for x in [-0.5, 0.5] {
            for y in [-0.5, 0.5] {
                for z in [-0.5, 0.5] {
                    let p = project(&mvp, [x, y, z]);
                    assert!(p[0].abs() <= 1.0 && p[1].abs() <= 1.0, "{p:?}");
                }
            }
        }
    }

    #[test]
    fn drags_stay_in_range() {
        let mut c = Camera::default();
        c.orbit(0.0, 1.0e6);
        assert!(c.pitch < std::f32::consts::FRAC_PI_2);
        c.zoom_by(1.0e6);
        assert_eq!(c.zoom, MAX_ZOOM);
        c.zoom_by(-1.0e6);
        assert_eq!(c.zoom, MIN_ZOOM);
        c.pan_by(10.0, 10.0, 0.0);
        assert!(c.pan[0].is_finite());
    }
}
