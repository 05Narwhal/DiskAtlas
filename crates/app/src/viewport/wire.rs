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

//! The messages between the app and the 3D helper process (Y5 S2).
//!
//! A message is a little-endian `u32` length, a one-byte tag and the payload, over the helper's
//! standard input and output. Every count and length a message carries is checked against the
//! bytes that are left before anything is allocated or indexed: the helper is a separate
//! process that can crash or be corrupted, and what comes back from it is not trusted. Frames
//! do not travel here: the pixels go through a mapped file (`shm`), and `Reply::Frame` only says
//! how many there are.

use std::io::{self, Read, Write};
use std::sync::Arc;

use disk_atlas_lib::model::{Group, Material, Mesh};

use super::{Camera, MAX_SIDE, MAX_TEXTURE_SIDE, TextureImage, Textures};

/// The protocol version; the helper refuses a parent that speaks another.
pub const VERSION: u32 = 1;
/// The largest message either side accepts (a 2-million-triangle scene with its textures fits).
pub const MAX_MESSAGE: usize = 1 << 30;
/// Most levels of detail in one scene.
const MAX_LEVELS: usize = 4;
/// Most materials in one scene.
const MAX_MATERIALS: usize = 1 << 16;

/// A bad or hostile message.
#[derive(Debug, PartialEq, Eq)]
pub struct WireError(pub &'static str);

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for WireError {}

impl From<WireError> for io::Error {
    fn from(error: WireError) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, error)
    }
}

/// What the app asks of the helper.
#[derive(Debug)]
pub enum Request {
    /// Upload this model (a [`Scene`] already encoded by [`encode_scene`]).
    Scene(Vec<u8>),
    /// Draw one frame into the mapped file at `frame_path`.
    Render(RenderRequest),
    /// Exit.
    Quit,
}

/// One frame to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderRequest {
    /// The level of detail (clamped by the helper to the levels it has).
    pub level: u32,
    /// The camera.
    pub camera: Camera,
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Lines instead of filled triangles.
    pub wireframe: bool,
    /// The theme colour of the model.
    pub color: [f32; 3],
    /// The mapped file the pixels go to.
    pub frame_path: String,
}

/// What the helper says back.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// Started; the helper speaks this protocol version.
    Hello { version: u32 },
    /// The scene is on the card, in this many levels.
    SceneReady { levels: u32 },
    /// A frame of `width` by `height` BGRA pixels is in the mapped file.
    Frame {
        width: u32,
        height: u32,
        gpu_ms: f32,
    },
    /// The request failed.
    Failed { kind: FailKind, text: String },
}

/// Why a request failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailKind {
    /// Anything else.
    Other = 0,
    /// The device was lost.
    Lost = 1,
    /// The GPU did not answer in time.
    Timeout = 2,
}

/// Appends little-endian values.
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, v: usize) {
        self.u32(u32::try_from(v).unwrap_or(u32::MAX));
    }
    fn str(&mut self, v: &str) {
        self.len(v.len());
        self.0.extend_from_slice(v.as_bytes());
    }
}

/// Reads little-endian values, never past the end.
struct In<'a> {
    buf: &'a [u8],
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if n > self.buf.len() {
            return Err(WireError("a message ended early"));
        }
        let (head, rest) = self.buf.split_at(n);
        self.buf = rest;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_bits(self.u32()?))
    }
    /// A count of items that each take at least `item` bytes: refused when the bytes left
    /// cannot hold them, so a hostile count never allocates.
    fn count(&mut self, item: usize) -> Result<usize, WireError> {
        let n = self.u32()? as usize;
        if n.checked_mul(item.max(1))
            .is_none_or(|b| b > self.buf.len())
        {
            return Err(WireError("a count is larger than its message"));
        }
        Ok(n)
    }
    fn str(&mut self) -> Result<String, WireError> {
        let n = self.count(1)?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn done(&self) -> Result<(), WireError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(WireError("a message has bytes left over"))
        }
    }
}

const T_SCENE: u8 = 1;
const T_RENDER: u8 = 2;
const T_QUIT: u8 = 3;
const T_HELLO: u8 = 11;
const T_SCENE_READY: u8 = 12;
const T_FRAME: u8 = 13;
const T_FAILED: u8 = 14;

fn write_message(w: &mut impl Write, tag: u8, payload: &[u8]) -> io::Result<()> {
    let total = payload.len() + 1;
    if total > MAX_MESSAGE {
        return Err(WireError("a message is too large").into());
    }
    w.write_all(&(total as u32).to_le_bytes())?;
    w.write_all(&[tag])?;
    w.write_all(payload)?;
    w.flush()
}

fn read_message(r: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 4];
    r.read_exact(&mut head)?;
    let total = u32::from_le_bytes(head) as usize;
    if total == 0 || total > MAX_MESSAGE {
        return Err(WireError("a message has a bad length").into());
    }
    let mut tag = [0u8; 1];
    r.read_exact(&mut tag)?;
    // Read in steps so a length that lies costs what was sent, not what was claimed.
    let mut payload = Vec::new();
    let mut left = total - 1;
    while left > 0 {
        let step = left.min(1 << 20);
        let at = payload.len();
        payload.resize(at + step, 0);
        r.read_exact(&mut payload[at..])?;
        left -= step;
    }
    Ok((tag[0], payload))
}

impl Request {
    /// Sends the request.
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Scene(bytes) => write_message(w, T_SCENE, bytes),
            Self::Quit => write_message(w, T_QUIT, &[]),
            Self::Render(r) => {
                let mut o = Out::default();
                o.u32(r.level);
                for v in [
                    r.camera.yaw,
                    r.camera.pitch,
                    r.camera.zoom,
                    r.camera.pan[0],
                    r.camera.pan[1],
                ] {
                    o.f32(v);
                }
                o.u32(r.width);
                o.u32(r.height);
                o.u8(u8::from(r.wireframe));
                for v in r.color {
                    o.f32(v);
                }
                o.str(&r.frame_path);
                write_message(w, T_RENDER, &o.0)
            }
        }
    }

    /// Reads the next request.
    pub fn read(r: &mut impl Read) -> io::Result<Self> {
        let (tag, payload) = read_message(r)?;
        let mut i = In { buf: &payload };
        let request = match tag {
            T_SCENE => return Ok(Self::Scene(payload)),
            T_QUIT => Self::Quit,
            T_RENDER => {
                let level = i.u32()?;
                let camera = Camera {
                    yaw: i.f32()?,
                    pitch: i.f32()?,
                    zoom: i.f32()?,
                    pan: [i.f32()?, i.f32()?],
                };
                let (width, height) = (i.u32()?, i.u32()?);
                let wireframe = i.u8()? != 0;
                let color = [i.f32()?, i.f32()?, i.f32()?];
                let frame_path = i.str()?;
                Self::Render(RenderRequest {
                    level,
                    camera,
                    width,
                    height,
                    wireframe,
                    color,
                    frame_path,
                })
            }
            _ => return Err(WireError("an unknown request").into()),
        };
        i.done()?;
        Ok(request)
    }
}

impl Reply {
    /// Sends the reply.
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let mut o = Out::default();
        let tag = match self {
            Self::Hello { version } => {
                o.u32(*version);
                T_HELLO
            }
            Self::SceneReady { levels } => {
                o.u32(*levels);
                T_SCENE_READY
            }
            Self::Frame {
                width,
                height,
                gpu_ms,
            } => {
                o.u32(*width);
                o.u32(*height);
                o.f32(*gpu_ms);
                T_FRAME
            }
            Self::Failed { kind, text } => {
                o.u8(*kind as u8);
                o.str(text);
                T_FAILED
            }
        };
        write_message(w, tag, &o.0)
    }

    /// Reads the next reply.
    pub fn read(r: &mut impl Read) -> io::Result<Self> {
        let (tag, payload) = read_message(r)?;
        let mut i = In { buf: &payload };
        let reply = match tag {
            T_HELLO => Self::Hello { version: i.u32()? },
            T_SCENE_READY => Self::SceneReady { levels: i.u32()? },
            T_FRAME => Self::Frame {
                width: i.u32()?,
                height: i.u32()?,
                gpu_ms: i.f32()?,
            },
            T_FAILED => {
                let kind = match i.u8()? {
                    1 => FailKind::Lost,
                    2 => FailKind::Timeout,
                    _ => FailKind::Other,
                };
                Self::Failed {
                    kind,
                    text: i.str()?.chars().take(300).collect(),
                }
            }
            _ => return Err(WireError("an unknown reply").into()),
        };
        i.done()?;
        Ok(reply)
    }
}

/// A scene as the helper decodes it.
pub struct Scene {
    /// The levels of detail, most detailed first, with their materials.
    pub levels: Vec<Arc<Mesh>>,
    /// The pictures of the materials, by material index.
    pub textures: Textures,
}

/// Encodes a model for [`Request::Scene`]: `levels` (most detailed first, sharing one material
/// list) and the `textures` of the materials.
pub fn encode_scene(levels: &[Arc<Mesh>], textures: &Textures) -> Vec<u8> {
    let mut o = Out::default();
    let materials = levels.first().map_or(&[][..], |m| &m.materials[..]);
    // The unique pictures, so a texture used by several materials travels once.
    let mut unique: Vec<&Arc<TextureImage>> = Vec::new();
    let mut slot_of: Vec<Option<u32>> = Vec::with_capacity(materials.len());
    for m in 0..materials.len() {
        slot_of.push(textures.get(m).and_then(Option::as_ref).map(|image| {
            let at = unique
                .iter()
                .position(|u| Arc::ptr_eq(u, image))
                .unwrap_or_else(|| {
                    unique.push(image);
                    unique.len() - 1
                });
            at as u32
        }));
    }
    o.len(materials.len());
    for (material, slot) in materials.iter().zip(&slot_of) {
        for v in material.base_color {
            o.f32(v);
        }
        match material.alpha_cutoff {
            Some(v) => {
                o.u8(1);
                o.f32(v);
            }
            None => {
                o.u8(0);
                o.f32(0.0);
            }
        }
        o.u32(slot.unwrap_or(u32::MAX));
    }
    o.len(unique.len());
    for image in unique {
        o.u32(image.width);
        o.u32(image.height);
        o.0.extend_from_slice(&image.rgba);
    }
    o.len(levels.len());
    for mesh in levels {
        o.len(mesh.positions.len());
        for p in &mesh.positions {
            for v in p {
                o.f32(*v);
            }
        }
        o.len(mesh.indices.len());
        for i in &mesh.indices {
            o.u32(*i);
        }
        o.len(mesh.uvs.len());
        for uv in &mesh.uvs {
            o.f32(uv[0]);
            o.f32(uv[1]);
        }
        o.len(mesh.colors.len());
        for c in &mesh.colors {
            o.0.extend_from_slice(c);
        }
        o.len(mesh.groups.len());
        for g in &mesh.groups {
            o.u32(g.first);
            o.u32(g.count);
            o.u32(g.material);
        }
    }
    o.0
}

/// Decodes and validates a scene: indices in range, runs inside the index buffer, texture sizes
/// that match their bytes.
pub fn decode_scene(bytes: &[u8]) -> Result<Scene, WireError> {
    let mut i = In { buf: bytes };
    let material_count = i.count(21)?;
    if material_count > MAX_MATERIALS {
        return Err(WireError("too many materials"));
    }
    let mut materials = Vec::with_capacity(material_count);
    let mut texture_of = Vec::with_capacity(material_count);
    for _ in 0..material_count {
        let base_color = [i.f32()?, i.f32()?, i.f32()?, i.f32()?];
        let has_cutoff = i.u8()? != 0;
        let cutoff = i.f32()?;
        let mut material = Material::new("");
        material.base_color = base_color;
        material.alpha_cutoff = has_cutoff.then_some(cutoff);
        materials.push(material);
        texture_of.push(i.u32()?);
    }
    let texture_count = i.count(8)?;
    let mut unique: Vec<Arc<TextureImage>> = Vec::with_capacity(texture_count);
    for _ in 0..texture_count {
        let (width, height) = (i.u32()?, i.u32()?);
        if width == 0 || height == 0 || width > MAX_TEXTURE_SIDE || height > MAX_TEXTURE_SIDE {
            return Err(WireError("a texture has a bad size"));
        }
        let len = width as usize * height as usize * 4;
        let rgba = i.take(len)?.to_vec();
        unique.push(Arc::new(TextureImage {
            width,
            height,
            rgba,
        }));
    }
    let textures: Textures = Arc::new(
        texture_of
            .iter()
            .map(|&slot| unique.get(slot as usize).cloned())
            .collect(),
    );
    let level_count = i.count(20)?;
    if level_count == 0 || level_count > MAX_LEVELS {
        return Err(WireError("a bad number of levels"));
    }
    let mut levels = Vec::with_capacity(level_count);
    for _ in 0..level_count {
        let n = i.count(12)?;
        let mut positions = Vec::with_capacity(n);
        for _ in 0..n {
            positions.push([i.f32()?, i.f32()?, i.f32()?]);
        }
        let n = i.count(4)?;
        let mut indices = Vec::with_capacity(n);
        for _ in 0..n {
            indices.push(i.u32()?);
        }
        let n = i.count(8)?;
        let mut uvs = Vec::with_capacity(n);
        for _ in 0..n {
            uvs.push([i.f32()?, i.f32()?]);
        }
        let n = i.count(4)?;
        let mut colors = Vec::with_capacity(n);
        for _ in 0..n {
            let c = i.take(4)?;
            colors.push([c[0], c[1], c[2], c[3]]);
        }
        let n = i.count(12)?;
        let mut groups = Vec::with_capacity(n);
        for _ in 0..n {
            groups.push(Group {
                first: i.u32()?,
                count: i.u32()?,
                material: i.u32()?,
            });
        }
        if indices.len() % 3 != 0
            || indices.iter().any(|&v| v as usize >= positions.len())
            || (!uvs.is_empty() && uvs.len() != positions.len())
            || (!colors.is_empty() && colors.len() != positions.len())
            || groups.iter().any(|g| {
                g.first % 3 != 0
                    || g.count % 3 != 0
                    || (g.first as usize).saturating_add(g.count as usize) > indices.len()
            })
        {
            return Err(WireError("a mesh is not valid"));
        }
        levels.push(Arc::new(Mesh {
            positions,
            indices,
            uvs,
            colors,
            materials: materials.clone(),
            groups,
        }));
    }
    i.done()?;
    Ok(Scene { levels, textures })
}

/// Checks the size a frame request or reply names.
pub fn check_size(width: u32, height: u32) -> Result<usize, WireError> {
    if !(8..=MAX_SIDE).contains(&width) || !(8..=MAX_SIDE).contains(&height) {
        return Err(WireError("a frame has a bad size"));
    }
    Ok(width as usize * height as usize * 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> Arc<Mesh> {
        let mut mesh = Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            uvs: Vec::new(),
            colors: Vec::new(),
            materials: vec![Material::new("m")],
            groups: Vec::new(),
        };
        mesh.groups.push(Group {
            first: 0,
            count: 3,
            material: 0,
        });
        Arc::new(mesh)
    }

    #[test]
    fn a_scene_survives_the_trip_and_requests_replies_round_trip() {
        let image = Arc::new(TextureImage {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        });
        let textures: Textures = Arc::new(vec![Some(image)]);
        let bytes = encode_scene(&[tiny()], &textures);
        let scene = decode_scene(&bytes).expect("valid");
        assert_eq!(scene.levels[0].indices, vec![0, 1, 2]);
        assert_eq!(scene.textures[0].as_ref().unwrap().rgba.len(), 8);

        let request = RenderRequest {
            level: 1,
            camera: Camera::default(),
            width: 640,
            height: 480,
            wireframe: true,
            color: [0.1, 0.2, 0.3],
            frame_path: "x".into(),
        };
        let mut buf = Vec::new();
        Request::Render(request.clone()).write(&mut buf).unwrap();
        match Request::read(&mut buf.as_slice()).unwrap() {
            Request::Render(back) => assert_eq!(back, request),
            other => panic!("{other:?}"),
        }
        let mut buf = Vec::new();
        Reply::Frame {
            width: 9,
            height: 8,
            gpu_ms: 1.5,
        }
        .write(&mut buf)
        .unwrap();
        assert_eq!(
            Reply::read(&mut buf.as_slice()).unwrap(),
            Reply::Frame {
                width: 9,
                height: 8,
                gpu_ms: 1.5
            }
        );
    }

    #[test]
    fn hostile_messages_are_refused_without_allocating_what_they_claim() {
        let good = encode_scene(&[tiny()], &Arc::new(vec![None]));
        // Every truncation fails cleanly.
        for cut in 0..good.len() {
            assert!(decode_scene(&good[..cut]).is_err(), "cut at {cut}");
        }
        // A count far past the bytes that follow it.
        let mut lying = good.clone();
        lying[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_scene(&lying).is_err());
        // An index outside the vertices.
        let mut mesh = (*tiny()).clone();
        mesh.indices[2] = 9;
        assert!(decode_scene(&encode_scene(&[Arc::new(mesh)], &Arc::new(vec![None]))).is_err());
        // A length header that lies is read for what was sent, then fails.
        let mut head = (MAX_MESSAGE as u32).to_le_bytes().to_vec();
        head.push(T_SCENE);
        head.extend_from_slice(&[0; 16]);
        assert!(Request::read(&mut head.as_slice()).is_err());
        assert!(Reply::read(&mut [0u8, 0, 0, 0].as_slice()).is_err());
        assert!(check_size(0, 100).is_err());
        assert!(check_size(8, MAX_SIDE + 1).is_err());
        assert_eq!(check_size(8, 8), Ok(256));
    }
}
