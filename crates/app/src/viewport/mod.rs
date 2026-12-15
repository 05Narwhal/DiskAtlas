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
//! Since Y5 S2 this runs only inside the model helper process (`helper.rs`), never in the app:
//! a driver crash or a device reset there leaves Disk Atlas running. One `wgpu` device is made
//! lazily. A model is uploaded once as indexed vertex buffers, one per level of detail; each
//! frame is drawn offscreen with 4x MSAA and a depth buffer, then copied into a mapped buffer
//! and written as BGRA pixels into the caller's slice. No window handle and no `unsafe`.
//!
//! The GPU work is bounded: the triangle budgets of [`lod`], an edge cap for wireframe, a wait
//! with a deadline for each frame, and device-loss detection.
//!
//! Everything here blocks.

pub mod camera;
pub mod client;
pub mod helper;
pub mod lod;
pub mod shm;
pub mod wire;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use disk_atlas_lib::model::Mesh;

pub use camera::Camera;

/// The longest the renderer waits for one frame's GPU work. Past it the frame is abandoned and
/// the helper reports a timeout: the card is not answering.
const FRAME_TIMEOUT: Duration = Duration::from_secs(4);
/// Most line indices the wireframe of one level may hold; past it edges are thinned evenly.
const MAX_EDGE_INDICES: usize = 1_500_000;

/// Why a frame or an upload failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The device was lost (a driver reset or crash); a software device may still work.
    Lost(String),
    /// The GPU did not finish within [`FRAME_TIMEOUT`].
    Timeout,
    /// Anything else, in words for the user.
    Other(String),
}

impl Failure {
    fn other(message: impl Into<String>) -> Self {
        Self::Other(message.into())
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lost(why) => write!(f, "The graphics device was lost ({why})."),
            Self::Timeout => f.write_str("The graphics card stopped answering."),
            Self::Other(message) => f.write_str(message),
        }
    }
}

/// Use only the software adapter (WARP on Windows, lavapipe on Linux). Set before the first use.
static SOFTWARE: AtomicBool = AtomicBool::new(false);
/// The reason the device reported it was lost, when it did.
static LOST: Mutex<Option<String>> = Mutex::new(None);

/// Makes the renderer use the software adapter only; call before any other function here.
pub fn use_software(on: bool) {
    SOFTWARE.store(on, Ordering::SeqCst);
}

/// The text the device gave when it was lost, if it was.
fn lost() -> Option<String> {
    LOST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

const SHADER: &str = r"
struct U {
    mvp: mat4x4<f32>,
    mv: mat4x4<f32>,
    // The theme colour for triangles with no material.
    color: vec4<f32>,
    // x: the mesh has vertex colours.
    flags: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;

// One per material. x: has a texture, y: use the theme colour instead of `base`,
// z: alpha cut-off (negative: none).
struct M {
    base: vec4<f32>,
    params: vec4<f32>,
};
@group(1) @binding(0) var<uniform> m: M;
@group(1) @binding(1) var tex: texture_2d<f32>;
@group(1) @binding(2) var samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) vpos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) vcol: vec4<f32>,
};

@vertex
fn vs(
    @location(0) p: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) vcol: vec4<f32>,
) -> VO {
    var o: VO;
    o.pos = u.mvp * vec4<f32>(p, 1.0);
    o.vpos = (u.mv * vec4<f32>(p, 1.0)).xyz;
    o.uv = uv;
    o.vcol = vcol;
    return o;
}

// The texture is sampled as sRGB (filtered in linear light); the colours the rest of the
// shader mixes with are in display space, like the theme colour, so encode it back.
fn encode_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_fill(in: VO) -> @location(0) vec4<f32> {
    // Flat shading from the screen-space derivatives: no normal buffer.
    let n = normalize(cross(dpdx(in.vpos), dpdy(in.vpos)));
    let key = abs(dot(n, normalize(vec3<f32>(0.35, 0.55, 1.0))));
    let fill = abs(dot(n, normalize(vec3<f32>(-0.6, -0.2, 0.5))));
    let shade = 0.22 + 0.62 * key + 0.16 * fill;
    // Sampled before any branch: sampling needs uniform control flow.
    let texel = textureSample(tex, samp, in.uv);
    var albedo = select(m.base.rgb, u.color.rgb, m.params.y > 0.5);
    if (m.params.x > 0.5) {
        albedo = albedo * encode_srgb(texel.rgb);
    }
    if (u.flags.x > 0.5) {
        albedo = albedo * in.vcol.rgb;
    }
    if (m.params.z >= 0.0 && texel.a * m.base.a < m.params.z) {
        discard;
    }
    return vec4<f32>(albedo * shade, 1.0);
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

/// Bytes per vertex: position (3 x f32), texture coordinate (2 x f32), colour (4 x u8).
const VERTEX_STRIDE: u64 = 24;
/// Most pixels per side a texture keeps on the GPU (bigger ones are scaled down before upload).
pub const MAX_TEXTURE_SIDE: u32 = 2048;

/// A decoded texture: straight RGBA, 8 bits per channel, sRGB-encoded.
pub struct TextureImage {
    /// Pixels per row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl TextureImage {
    /// Bytes this texture holds in memory (the GPU copy with mip levels is a third more).
    pub fn cost(&self) -> u64 {
        self.rgba.len() as u64
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    fill: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    /// Bytes one buffer may hold on this adapter.
    max_buffer: u64,
    /// Filters and repeats a texture; shared by every material.
    sampler: wgpu::Sampler,
    /// What a material with no texture binds.
    white: wgpu::TextureView,
}

static GPU: OnceLock<Result<Arc<Gpu>, String>> = OnceLock::new();

const NO_GPU: &str = "3D previews need a graphics driver.";

fn gpu() -> Result<Arc<Gpu>, Failure> {
    if let Some(why) = lost() {
        return Err(Failure::Lost(why));
    }
    GPU.get_or_init(|| make_gpu().map(Arc::new))
        .clone()
        .map_err(Failure::Other)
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
    // A real adapter first, then the software one (WARP on Windows); only the software one when
    // the app asked for it (after a failure on the real card).
    let adapter = if SOFTWARE.load(Ordering::SeqCst) {
        request(true)
    } else {
        request(false).or_else(|_| request(true))
    }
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

    device.set_device_lost_callback(|reason, message| {
        tracing::error!(?reason, %message, "3D viewer: device lost");
        *LOST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(format!("{reason:?}: {message}"));
    });

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("model shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let attributes = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 12,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: 20,
            shader_location: 2,
        },
    ];
    let buffers = [wgpu::VertexBufferLayout {
        array_stride: VERTEX_STRIDE,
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
    // Trilinear with anisotropy: a texture seen at a slant over 4x MSAA stays sharp without
    // shimmering. Repeat, as OBJ and glTF both default to.
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("model texture sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: 8,
        ..Default::default()
    });
    let white = texture_view(
        &device,
        &queue,
        &TextureImage {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        },
    );
    tracing::info!(adapter = %name, "3D viewer: GPU ready");
    Ok(Gpu {
        device,
        queue,
        fill,
        line,
        max_buffer,
        sampler,
        white,
    })
}

/// Uploads `image` as an sRGB texture with a full mip chain (each level a 2x2 average of the
/// one above) and returns a view of it. `image.rgba` must hold `width * height * 4` bytes and
/// both sides must be at least 1 and at most [`MAX_TEXTURE_SIDE`].
fn texture_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &TextureImage,
) -> wgpu::TextureView {
    let levels = 32 - image.width.max(image.height).max(1).leading_zeros();
    let size = wgpu::Extent3d {
        width: image.width,
        height: image.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("model texture"),
        size,
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut level: std::borrow::Cow<[u8]> = std::borrow::Cow::Borrowed(&image.rgba);
    let (mut w, mut h) = (image.width, image.height);
    for mip in 0..levels {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &level,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        if mip + 1 < levels {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            level = std::borrow::Cow::Owned(halve(&level, w, h, nw, nh));
            (w, h) = (nw, nh);
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// The next mip level: each texel is the average of the (up to) 2x2 texels it covers.
fn halve(src: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    let texel = |x: u32, y: u32| -> [u32; 4] {
        let at = (y.min(h - 1) as usize * w as usize + x.min(w - 1) as usize) * 4;
        match src.get(at..at + 4) {
            Some(p) => [p[0].into(), p[1].into(), p[2].into(), p[3].into()],
            None => [0; 4],
        }
    };
    for y in 0..nh {
        for x in 0..nw {
            let samples = [
                texel(x * 2, y * 2),
                texel(x * 2 + 1, y * 2),
                texel(x * 2, y * 2 + 1),
                texel(x * 2 + 1, y * 2 + 1),
            ];
            for channel in 0..4 {
                let sum: u32 = samples.iter().map(|s| s[channel]).sum();
                out.push(u8::try_from((sum + 2) / 4).unwrap_or(255));
            }
        }
    }
    out
}

/// One material's textures as the viewer gets them, by material index; equal pictures share an
/// `Arc`, so a texture used by several materials is uploaded once.
pub type Textures = Arc<Vec<Option<Arc<TextureImage>>>>;

/// A run of triangles drawn with one material.
struct Draw {
    first: u32,
    count: u32,
    /// Index into [`Scene::materials`]; `None` draws with the plain material.
    material: Option<usize>,
}

/// One level of detail of a model on the GPU.
struct Level {
    vertices: wgpu::Buffer,
    triangles: wgpu::Buffer,
    /// What to draw in what order.
    draws: Vec<Draw>,
    /// Unique edges, made the first time wireframe is drawn.
    edges: Option<(wgpu::Buffer, u32)>,
    mesh: Arc<Mesh>,
}

/// A model on the GPU, centred and scaled to fit a unit box, in one or more levels of detail
/// (the first is the most detailed; every level comes from the same model).
pub struct Scene {
    levels: Vec<Level>,
    /// The uniforms, texture and sampler of each material of the model.
    materials: Vec<wgpu::BindGroup>,
    /// The theme colour, or the vertex colours, with no texture.
    plain: wgpu::BindGroup,
    /// The mesh has vertex colours.
    has_colors: bool,
}

impl Scene {
    /// Uploads `levels` (all of one model, most detailed first) and the `textures` of its
    /// materials (by material index). Blocking.
    pub fn upload(levels: &[Arc<Mesh>], textures: &Textures) -> Result<Self, Failure> {
        let gpu = gpu()?;
        let first = levels
            .first()
            .ok_or_else(|| Failure::other("There is nothing to show."))?;
        // Centre on the bounding box and scale the longest side to 1.
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &first.positions {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        let side = (0..3).map(|a| hi[a] - lo[a]).fold(0.0f32, f32::max);
        let scale = if side > 0.0 { 1.0 / side } else { 1.0 };
        let has_colors = !first.colors.is_empty() && first.colors.len() == first.positions.len();

        // One bind group per material; a texture shared by several materials is uploaded once.
        let layout = gpu.fill.get_bind_group_layout(1);
        let mut views: Vec<(*const TextureImage, wgpu::TextureView)> = Vec::new();
        let mut material =
            |base: [f32; 4], theme: bool, cutoff: Option<f32>, tex: Option<&Arc<TextureImage>>| {
                let view = tex.map(|image| {
                    let key = Arc::as_ptr(image);
                    match views.iter().find(|(k, _)| *k == key) {
                        Some((_, view)) => view.clone(),
                        None => {
                            let view = texture_view(&gpu.device, &gpu.queue, image);
                            views.push((key, view.clone()));
                            view
                        }
                    }
                });
                let mut uniform = Vec::with_capacity(32);
                for v in base.into_iter().chain([
                    f32::from(u8::from(view.is_some())),
                    f32::from(u8::from(theme)),
                    cutoff.unwrap_or(-1.0),
                    0.0,
                ]) {
                    uniform.extend_from_slice(&v.to_ne_bytes());
                }
                let ubuf = gpu.buffer("material", &uniform, wgpu::BufferUsages::UNIFORM);
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("material"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(
                                view.as_ref().unwrap_or(&gpu.white),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                        },
                    ],
                })
            };
        let plain = material([1.0; 4], !has_colors, None, None);
        let materials: Vec<wgpu::BindGroup> = first
            .materials
            .iter()
            .enumerate()
            .map(|(m, mat)| {
                let tex = textures.get(m).and_then(Option::as_ref);
                material(mat.base_color, false, mat.alpha_cutoff, tex)
            })
            .collect();

        let mut out = Vec::with_capacity(levels.len());
        for mesh in levels {
            let vertex_bytes = (mesh.positions.len() as u64).saturating_mul(VERTEX_STRIDE);
            let index_bytes = (mesh.indices.len() as u64).saturating_mul(4);
            if vertex_bytes.max(index_bytes) > gpu.max_buffer {
                return Err(Failure::other(
                    "This model is too large for this graphics card.",
                ));
            }
            let has_uvs = mesh.uvs.len() == mesh.positions.len();
            let level_colors = mesh.colors.len() == mesh.positions.len() && !mesh.colors.is_empty();
            let mut bytes = Vec::with_capacity(mesh.positions.len() * VERTEX_STRIDE as usize);
            for (n, p) in mesh.positions.iter().enumerate() {
                for a in 0..3 {
                    let v = (p[a] - (lo[a] + hi[a]) * 0.5) * scale;
                    bytes.extend_from_slice(&v.to_ne_bytes());
                }
                let uv = if has_uvs { mesh.uvs[n] } else { [0.0; 2] };
                for v in uv {
                    bytes.extend_from_slice(&v.to_ne_bytes());
                }
                let color = if level_colors {
                    mesh.colors[n]
                } else {
                    [255; 4]
                };
                bytes.extend_from_slice(&color);
            }
            let vertices = gpu.buffer("vertices", &bytes, wgpu::BufferUsages::VERTEX);
            let mut bytes = Vec::with_capacity(mesh.indices.len() * 4);
            for i in &mesh.indices {
                bytes.extend_from_slice(&i.to_ne_bytes());
            }
            let triangles = gpu.buffer("triangles", &bytes, wgpu::BufferUsages::INDEX);
            let total = u32::try_from(mesh.indices.len())
                .map_err(|_| Failure::other("This model is too large."))?;
            let draws = if mesh.groups.is_empty() {
                vec![Draw {
                    first: 0,
                    count: total,
                    material: None,
                }]
            } else {
                mesh.groups
                    .iter()
                    .map(|group| Draw {
                        first: group.first,
                        count: group.count,
                        material: usize::try_from(group.material)
                            .ok()
                            .filter(|&m| m < materials.len()),
                    })
                    .collect()
            };
            out.push(Level {
                vertices,
                triangles,
                draws,
                edges: None,
                mesh: Arc::clone(mesh),
            });
        }
        Ok(Self {
            levels: out,
            materials,
            plain,
            has_colors,
        })
    }

    /// How many levels of detail there are.
    pub fn level_count(&self) -> usize {
        self.levels.len()
    }
}

impl Level {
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
            // Past the cap, keep every n-th edge: a thinner wire, never a stalled card.
            let step = (keys.len() * 2).div_ceil(MAX_EDGE_INDICES).max(1);
            let mut bytes = Vec::with_capacity(keys.len() / step * 8 + 8);
            let mut count = 0usize;
            for k in keys.iter().step_by(step) {
                bytes.extend_from_slice(&((k >> 32) as u32).to_ne_bytes());
                bytes.extend_from_slice(&((k & 0xFFFF_FFFF) as u32).to_ne_bytes());
                count += 2;
            }
            if bytes.len() as u64 > gpu.max_buffer {
                return;
            }
            if let Ok(count) = u32::try_from(count) {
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

/// Draws one frame of `level` (clamped to the levels there are) into `out`, which must hold
/// exactly `width * height * 4` bytes after both sides are clamped to `8..=MAX_SIDE`: BGRA,
/// premultiplied (the background is transparent). Returns the milliseconds the GPU took, from
/// submit to the pixels being readable. Blocking, for at most [`FRAME_TIMEOUT`] on the GPU.
#[allow(clippy::too_many_arguments)]
pub fn render(
    scene: &mut Scene,
    level: usize,
    camera: &Camera,
    width: u32,
    height: u32,
    wireframe: bool,
    color: [f32; 3],
    out: &mut [u8],
) -> Result<f32, Failure> {
    let gpu = gpu()?;
    let (width, height) = (width.clamp(8, MAX_SIDE), height.clamp(8, MAX_SIDE));
    if out.len() != width as usize * height as usize * 4 {
        return Err(Failure::other("The picture does not fit its buffer."));
    }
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

    // Uniforms: mvp, mv, theme colour, flags.
    let has_colors = scene.has_colors;
    let (mvp, mv) = camera.matrices(width as f32 / height as f32);
    let mut uniform = Vec::with_capacity(160);
    for m in mvp.iter().chain(mv.iter()) {
        uniform.extend_from_slice(&m.to_ne_bytes());
    }
    for c in [
        color[0],
        color[1],
        color[2],
        1.0,
        f32::from(u8::from(has_colors)),
        0.0,
        0.0,
        0.0,
    ] {
        uniform.extend_from_slice(&c.to_ne_bytes());
    }
    let level = level.min(scene.levels.len().saturating_sub(1));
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

    let Some(lvl) = scene.levels.get_mut(level) else {
        return Err(Failure::other("There is nothing to show."));
    };
    if wireframe {
        lvl.ensure_edges(&gpu);
    }
    let lvl = &*lvl;
    let edges = if wireframe {
        lvl.edges.as_ref().map(|(b, n)| (b, *n))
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
        pass.set_vertex_buffer(0, lvl.vertices.slice(..));
        match edges {
            Some((buffer, count)) => {
                pass.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..count, 0, 0..1);
            }
            None if !wireframe => {
                pass.set_index_buffer(lvl.triangles.slice(..), wgpu::IndexFormat::Uint32);
                for draw in &lvl.draws {
                    let bind = draw
                        .material
                        .and_then(|m| scene.materials.get(m))
                        .unwrap_or(&scene.plain);
                    pass.set_bind_group(1, bind, &[]);
                    let end = draw.first.saturating_add(draw.count);
                    pass.draw_indexed(draw.first..end, 0, 0..1);
                }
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
    let started = Instant::now();
    gpu.queue.submit([encoder.finish()]);

    let (tx, rx) = std::sync::mpsc::channel();
    readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let polled = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(FRAME_TIMEOUT),
    });
    if let Some(why) = lost() {
        return Err(Failure::Lost(why));
    }
    match polled {
        Ok(_) => {}
        Err(wgpu::PollError::Timeout) => return Err(Failure::Timeout),
        Err(error) => {
            return Err(Failure::other(format!(
                "The graphics card failed ({error})."
            )));
        }
    }
    rx.recv()
        .map_err(|_| Failure::Timeout)?
        .map_err(|e| Failure::other(format!("The picture could not be read back ({e}).")))?;
    let gpu_ms = started.elapsed().as_secs_f32() * 1000.0;
    let mapped = readback
        .slice(..)
        .get_mapped_range()
        .map_err(|e| Failure::other(format!("The picture could not be read back ({e}).")))?;
    let line = width as usize * 4;
    for (dst, src) in out.chunks_exact_mut(line).zip(mapped.chunks(row as usize)) {
        if let Some(src) = src.get(..line) {
            dst.copy_from_slice(src);
        }
    }
    drop(mapped);
    readback.unmap();
    Ok(gpu_ms)
}
