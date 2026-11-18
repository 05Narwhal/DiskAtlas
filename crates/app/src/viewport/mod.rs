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

//! The 3D viewer's GPU renderer (design `r1` §7.2, the "readback" presenter).
//!
//! One `wgpu` device is made lazily and shared. A model is uploaded once as
//! an indexed vertex buffer; each frame is drawn offscreen with 4x MSAA and a
//! depth buffer, then copied into a mapped buffer and returned as BGRA pixels,
//! which GPUI shows as an image. No window handle and no `unsafe`.
//!
//! Everything here blocks: call it from the background executor.

pub mod camera;

use std::sync::{Arc, OnceLock};

use disk_atlas_lib::model::Mesh;

pub use camera::Camera;

/// Most renders in flight at once, whoever asks (the viewer, the pane's still, thumbnails): the
/// one shared device is not made to queue a dozen 4x MSAA frames (X2 P6).
const MAX_RENDERS: usize = 2;

/// Counts the renders in flight; `render` waits here when [`MAX_RENDERS`] are running.
static RENDERS: (std::sync::Mutex<usize>, std::sync::Condvar) =
    (std::sync::Mutex::new(0), std::sync::Condvar::new());

/// One slot of [`RENDERS`], given back on drop.
struct Permit;

impl Permit {
    fn take() -> Self {
        let (lock, wake) = &RENDERS;
        let mut running = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *running >= MAX_RENDERS {
            running = wake
                .wait(running)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *running += 1;
        Self
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let (lock, wake) = &RENDERS;
        *lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) -= 1;
        wake.notify_one();
    }
}

/// One still of `mesh` at the fixed three-quarter view, `width` by `height`, as straight RGBA
/// (what the thumbnail pipeline and its disk cache hold). Blocking: uploads, draws, frees.
pub fn still(mesh: Arc<Mesh>, width: u32, height: u32, color: [f32; 3]) -> Result<Vec<u8>, String> {
    let mut scene = Scene::upload(mesh)?;
    let mut pixels = render(&mut scene, &Camera::default(), width, height, false, color)?;
    for pixel in pixels.as_chunks_mut::<4>().0.iter_mut() {
        pixel.swap(0, 2);
    }
    Ok(pixels)
}

const SHADER: &str = r"
struct U {
    mvp: mat4x4<f32>,
    mv: mat4x4<f32>,
    color: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) vpos: vec3<f32>,
};

@vertex
fn vs(@location(0) p: vec3<f32>) -> VO {
    var o: VO;
    o.pos = u.mvp * vec4<f32>(p, 1.0);
    o.vpos = (u.mv * vec4<f32>(p, 1.0)).xyz;
    return o;
}

@fragment
fn fs_fill(in: VO) -> @location(0) vec4<f32> {
    // Flat shading from the screen-space derivatives: no normal buffer.
    let n = normalize(cross(dpdx(in.vpos), dpdy(in.vpos)));
    let key = abs(dot(n, normalize(vec3<f32>(0.35, 0.55, 1.0))));
    let fill = abs(dot(n, normalize(vec3<f32>(-0.6, -0.2, 0.5))));
    let shade = 0.22 + 0.62 * key + 0.16 * fill;
    return vec4<f32>(u.color.rgb * shade, 1.0);
}

@fragment
fn fs_line(in: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(u.color.rgb, 1.0);
}
";

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
/// Pixels past this per side are refused.
pub const MAX_SIDE: u32 = 4096;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    fill: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    /// Bytes one buffer may hold on this adapter.
    max_buffer: u64,
}

static GPU: OnceLock<Result<Arc<Gpu>, String>> = OnceLock::new();

const NO_GPU: &str = "3D previews need a graphics driver.";

fn gpu() -> Result<Arc<Gpu>, String> {
    GPU.get_or_init(|| make_gpu().map(Arc::new)).clone()
}

fn make_gpu() -> Result<Gpu, String> {
    let instance = wgpu::Instance::default();
    let request = |fallback| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: fallback,
            compatible_surface: None,
            ..Default::default()
        }))
    };
    // A real adapter first, then the software one (WARP on Windows).
    let adapter = request(false)
        .or_else(|_| request(true))
        .map_err(|_| NO_GPU.to_string())?;
    let limits = adapter.limits();
    let max_buffer = limits.max_buffer_size;
    let name = adapter.get_info().name;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("model viewer"),
        required_limits: limits,
        ..Default::default()
    }))
    .map_err(|_| NO_GPU.to_string())?;

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("model shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let attributes = [wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    }];
    let buffers = [wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attributes,
    }];
    let pipeline = |entry: &str, topology| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(buffers[0].clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(COLOR_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let fill = pipeline("fs_fill", wgpu::PrimitiveTopology::TriangleList);
    let line = pipeline("fs_line", wgpu::PrimitiveTopology::LineList);
    tracing::info!(adapter = %name, "3D viewer: GPU ready");
    Ok(Gpu {
        device,
        queue,
        fill,
        line,
        max_buffer,
    })
}

/// A model on the GPU, centred and scaled to fit a unit box.
pub struct Scene {
    vertices: wgpu::Buffer,
    triangles: wgpu::Buffer,
    triangle_indices: u32,
    /// Unique edges, made the first time wireframe is drawn.
    edges: Option<(wgpu::Buffer, u32)>,
    mesh: Arc<Mesh>,
}

impl Scene {
    /// Uploads `mesh`. Blocking.
    pub fn upload(mesh: Arc<Mesh>) -> Result<Self, String> {
        let gpu = gpu()?;
        let vertex_bytes = (mesh.positions.len() as u64).saturating_mul(12);
        let index_bytes = (mesh.indices.len() as u64).saturating_mul(4);
        if vertex_bytes.max(index_bytes) > gpu.max_buffer {
            return Err("This model is too large for this graphics card.".to_string());
        }
        // Centre on the bounding box and scale the longest side to 1.
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &mesh.positions {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        let side = (0..3).map(|a| hi[a] - lo[a]).fold(0.0f32, f32::max);
        let scale = if side > 0.0 { 1.0 / side } else { 1.0 };
        let mut bytes = Vec::with_capacity(mesh.positions.len() * 12);
        for p in &mesh.positions {
            for a in 0..3 {
                let v = (p[a] - (lo[a] + hi[a]) * 0.5) * scale;
                bytes.extend_from_slice(&v.to_ne_bytes());
            }
        }
        let vertices = gpu.buffer("vertices", &bytes, wgpu::BufferUsages::VERTEX);
        let mut bytes = Vec::with_capacity(mesh.indices.len() * 4);
        for i in &mesh.indices {
            bytes.extend_from_slice(&i.to_ne_bytes());
        }
        let triangles = gpu.buffer("triangles", &bytes, wgpu::BufferUsages::INDEX);
        let triangle_indices = u32::try_from(mesh.indices.len()).map_err(|_| "Too large.")?;
        Ok(Self {
            vertices,
            triangles,
            triangle_indices,
            edges: None,
            mesh,
        })
    }

    fn ensure_edges(&mut self, gpu: &Gpu) {
        if self.edges.is_none() {
            let mut keys: Vec<u64> = Vec::with_capacity(self.mesh.indices.len());
            for t in self.mesh.indices.as_chunks::<3>().0.iter() {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                    keys.push((u64::from(lo) << 32) | u64::from(hi));
                }
            }
            keys.sort_unstable();
            keys.dedup();
            let mut bytes = Vec::with_capacity(keys.len() * 8);
            for k in &keys {
                bytes.extend_from_slice(&((k >> 32) as u32).to_ne_bytes());
                bytes.extend_from_slice(&((k & 0xFFFF_FFFF) as u32).to_ne_bytes());
            }
            if bytes.len() as u64 > gpu.max_buffer {
                return;
            }
            if let Ok(count) = u32::try_from(keys.len() * 2) {
                let buffer = gpu.buffer("edges", &bytes, wgpu::BufferUsages::INDEX);
                self.edges = Some((buffer, count));
            }
        }
    }
}

impl Gpu {
    fn buffer(&self, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        // Sizes are padded to the 4-byte copy alignment.
        let size = (bytes.len() as u64).div_ceil(4).max(1) * 4;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }
}

/// Draws one frame and returns `width * height * 4` BGRA bytes, premultiplied
/// (the background is transparent). Blocking.
pub fn render(
    scene: &mut Scene,
    camera: &Camera,
    width: u32,
    height: u32,
    wireframe: bool,
    color: [f32; 3],
) -> Result<Vec<u8>, String> {
    let gpu = gpu()?;
    let _permit = Permit::take();
    let (width, height) = (width.clamp(8, MAX_SIDE), height.clamp(8, MAX_SIDE));
    let device = &gpu.device;
    let extent = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = |label, format, samples, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent,
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let msaa = texture(
        "msaa",
        COLOR_FORMAT,
        SAMPLES,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let resolve = texture(
        "resolve",
        COLOR_FORMAT,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let depth = texture(
        "depth",
        DEPTH_FORMAT,
        SAMPLES,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
    let (msaa_view, resolve_view, depth_view) = (view(&msaa), view(&resolve), view(&depth));

    // Uniforms: mvp, mv, colour.
    let (mvp, mv) = camera.matrices(width as f32 / height as f32);
    let mut uniform = Vec::with_capacity(144);
    for m in mvp.iter().chain(mv.iter()) {
        uniform.extend_from_slice(&m.to_ne_bytes());
    }
    for c in [color[0], color[1], color[2], 1.0] {
        uniform.extend_from_slice(&c.to_ne_bytes());
    }
    let ubuf = gpu.buffer("uniforms", &uniform, wgpu::BufferUsages::UNIFORM);
    let pipeline = if wireframe { &gpu.line } else { &gpu.fill };
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("uniforms"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: ubuf.as_entire_binding(),
        }],
    });

    let row = (width * 4).div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    if wireframe {
        scene.ensure_edges(&gpu);
    }
    let scene = &*scene;
    let edges = if wireframe {
        scene.edges.as_ref().map(|(b, n)| (b, *n))
    } else {
        None
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("model"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &msaa_view,
                depth_slice: None,
                resolve_target: Some(&resolve_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.set_vertex_buffer(0, scene.vertices.slice(..));
        match edges {
            Some((buffer, count)) => {
                pass.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..count, 0, 0..1);
            }
            None if !wireframe => {
                pass.set_index_buffer(scene.triangles.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..scene.triangle_indices, 0, 0..1);
            }
            None => {}
        }
    }
    encoder.copy_texture_to_buffer(
        resolve.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        extent,
    );
    gpu.queue.submit([encoder.finish()]);

    let (tx, rx) = std::sync::mpsc::channel();
    readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("The graphics card stopped answering ({e})."))?;
    rx.recv()
        .map_err(|_| "The graphics card stopped answering.".to_string())?
        .map_err(|e| format!("The picture could not be read back ({e})."))?;
    let mapped = readback
        .slice(..)
        .get_mapped_range()
        .map_err(|e| format!("The picture could not be read back ({e})."))?;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for line in mapped.chunks(row as usize).take(height as usize) {
        pixels.extend_from_slice(line.get(..width as usize * 4).unwrap_or(&[]));
    }
    drop(mapped);
    readback.unmap();
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_two_renders_hold_a_permit() {
        let a = Permit::take();
        let b = Permit::take();
        let waiter = std::thread::spawn(|| {
            let _c = Permit::take();
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!waiter.is_finished(), "a third render must wait");
        drop(a);
        waiter
            .join()
            .expect("the waiting render ran once a slot freed");
        drop(b);
        assert_eq!(*RENDERS.0.lock().unwrap(), 0);
    }
}
