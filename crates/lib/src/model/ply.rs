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

//! PLY: ASCII, binary little-endian and binary big-endian. Vertex positions, colours and texture
//! coordinates (per vertex, or per face corner in a `texcoord` list) and face lists are used; a
//! `comment TextureFile` line names the picture. Every other element is skipped by reading
//! through it.

use std::sync::atomic::AtomicBool;

use super::textures::{Textures, clean_path};
use super::{Builder, MAX_TRIANGLES, MAX_VERTICES, Material, Mesh, ModelError, check_cancel, fan};

const MAX_HEADER: usize = 64 * 1024;
const MAX_PROPERTIES: usize = 64;
const MAX_ELEMENTS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Ascii,
    Little,
    Big,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}

struct Property {
    name: String,
    ty: Ty,
    /// For a list: the type of its count.
    list: Option<Ty>,
}

struct Element {
    name: String,
    count: usize,
    props: Vec<Property>,
}

/// Reads values in the file's encoding.
struct Reader<'a> {
    format: Format,
    data: &'a [u8],
    at: usize,
    text: std::str::SplitAsciiWhitespace<'a>,
}

impl Reader<'_> {
    fn value(&mut self, ty: Ty) -> Result<f64, ModelError> {
        const SHORT: ModelError = ModelError::Malformed("the file ends early");
        if self.format == Format::Ascii {
            let token = self.text.next().ok_or(SHORT)?;
            return token
                .parse::<f64>()
                .map_err(|_| ModelError::Malformed("a value is not a number"));
        }
        let end = self.at.checked_add(ty.size()).ok_or(SHORT)?;
        let raw = self.data.get(self.at..end).ok_or(SHORT)?;
        self.at = end;
        let mut buf = [0u8; 8];
        let dst = buf.get_mut(..raw.len()).ok_or(SHORT)?;
        dst.copy_from_slice(raw);
        if self.format == Format::Big {
            dst.reverse();
        }
        let b = buf;
        Ok(match ty {
            Ty::I8 => f64::from(i8::from_le_bytes([b[0]])),
            Ty::U8 => f64::from(b[0]),
            Ty::I16 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            Ty::U16 => f64::from(u16::from_le_bytes([b[0], b[1]])),
            Ty::I32 => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Ty::U32 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Ty::F32 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Ty::F64 => f64::from_le_bytes(b),
        })
    }
}

/// A vertex kept as read until a face with its own texture coordinates needs it.
struct RawVertex {
    p: [f32; 3],
    uv: Option<[f32; 2]>,
    color: Option<[u8; 4]>,
}

/// Where a vertex's colour and texture coordinate sit among its properties.
#[derive(Default)]
struct Attrs {
    /// red, green, blue and (optional) alpha.
    color: Option<([usize; 3], Option<usize>)>,
    uv: Option<[usize; 2]>,
}

impl Attrs {
    fn find(element: &Element) -> Self {
        let find = |n: &str| {
            element
                .props
                .iter()
                .position(|p| p.name == n && p.list.is_none())
        };
        let color = match (find("red"), find("green"), find("blue")) {
            (Some(r), Some(g), Some(b)) => Some(([r, g, b], find("alpha"))),
            _ => None,
        };
        let uv = [
            ("s", "t"),
            ("u", "v"),
            ("texture_u", "texture_v"),
            ("texture_s", "texture_t"),
        ]
        .iter()
        .find_map(|(a, b)| Some([find(a)?, find(b)?]));
        Self { color, uv }
    }
}

/// A colour channel as 0 to 255: floats are 0 to 1, 16-bit values scale down, the rest are
/// taken as written.
fn channel(v: f64, ty: Ty) -> u8 {
    let scaled = match ty {
        Ty::F32 | Ty::F64 => v * 255.0,
        Ty::U16 => v / 257.0,
        _ => v,
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped, NaN is 0
    {
        scaled.round().clamp(0.0, 255.0) as u8
    }
}

/// A texture coordinate with `v` turned to run down the image; `None` unless both are finite.
fn flip_uv(u: f64, v: f64) -> Option<[f32; 2]> {
    #[allow(clippy::cast_possible_truncation)] // f32 is the vertex format
    let uv = [u as f32, (1.0 - v) as f32];
    uv.iter().all(|c| c.is_finite()).then_some(uv)
}

pub(super) fn parse(
    bytes: &[u8],
    cancel: &AtomicBool,
    sidecars: &dyn super::Sidecars,
) -> Result<Mesh, ModelError> {
    let Header {
        format,
        elements,
        body_at,
        texture_file,
    } = header(bytes)?;
    let body = bytes
        .get(body_at..)
        .ok_or(ModelError::Malformed("no data after the header"))?;
    let text = if format == Format::Ascii {
        std::str::from_utf8(body)
            .map_err(|_| ModelError::Malformed("ASCII data is not text"))?
            .split_ascii_whitespace()
    } else {
        "".split_ascii_whitespace()
    };
    let mut reader = Reader {
        format,
        data: body,
        at: 0,
        text,
    };
    // Faces that carry their own texture coordinates need the raw vertices, because one vertex
    // can have a different coordinate in each face that uses it.
    let per_face_uv = elements.iter().any(|e| {
        e.name == "face"
            && e.props
                .iter()
                .any(|p| p.list.is_some() && p.name == "texcoord")
    });
    let has_uv = per_face_uv
        || elements
            .iter()
            .any(|e| e.name == "vertex" && Attrs::find(e).uv.is_some());
    let mut builder = Builder::new();
    if has_uv
        && let Some(file) = texture_file.as_deref().and_then(clean_path)
        && let Some(texture) = Textures::default().load(&file, sidecars, &mut builder)
    {
        let mut material = Material::new("");
        material.texture = Some(texture);
        if let Ok(id) = builder.add_material(material) {
            builder.use_material(Some(id));
        }
    }
    let mut welded: Vec<u32> = Vec::new();
    let mut raw: Vec<RawVertex> = Vec::new();
    let mut work = 0usize;
    for element in &elements {
        let is_vertex = element.name == "vertex";
        let is_face = element.name == "face";
        let pos = if is_vertex {
            let find = |n: &str| {
                element
                    .props
                    .iter()
                    .position(|p| p.name == n && p.list.is_none())
            };
            Some([
                find("x").ok_or(ModelError::Malformed("vertices have no x"))?,
                find("y").ok_or(ModelError::Malformed("vertices have no y"))?,
                find("z").ok_or(ModelError::Malformed("vertices have no z"))?,
            ])
        } else {
            None
        };
        let attrs = if is_vertex {
            Attrs::find(element)
        } else {
            Attrs::default()
        };
        let faces = is_face
            .then(|| {
                element.props.iter().position(|p| {
                    p.list.is_some() && (p.name == "vertex_indices" || p.name == "vertex_index")
                })
            })
            .flatten();
        let face_uvs = is_face
            .then(|| {
                element
                    .props
                    .iter()
                    .position(|p| p.list.is_some() && p.name == "texcoord")
            })
            .flatten();
        if is_vertex {
            if element.count > MAX_VERTICES {
                return Err(ModelError::TooLarge("more than 20 million vertices"));
            }
            welded.reserve(element.count.min(1 << 20));
        }
        if is_face && element.count > MAX_TRIANGLES {
            return Err(ModelError::TooLarge("more than 20 million faces"));
        }
        let mut polygon: Vec<u32> = Vec::new();
        let mut corner_uvs: Vec<f64> = Vec::new();
        let mut corners: Vec<u32> = Vec::new();
        let mut values = vec![0.0f64; element.props.len()];
        for _ in 0..element.count {
            work = work.wrapping_add(1);
            check_cancel(cancel, work)?;
            let mut xyz = [0.0f32; 3];
            polygon.clear();
            corner_uvs.clear();
            for (i, prop) in element.props.iter().enumerate() {
                if let Some(count_ty) = prop.list {
                    let n = reader.value(count_ty)?;
                    if !(0.0..=1024.0).contains(&n) {
                        return Err(ModelError::Malformed("a list is too long"));
                    }
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    // range-checked above
                    for _ in 0..(n as usize) {
                        let v = reader.value(prop.ty)?;
                        if Some(i) == faces {
                            if !(0.0..=f64::from(u32::MAX)).contains(&v) {
                                return Err(ModelError::Malformed("a face index is out of range"));
                            }
                            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                            // range-checked above
                            let index = v as usize;
                            if per_face_uv {
                                if index >= raw.len() {
                                    return Err(ModelError::Malformed(
                                        "a face uses a missing vertex",
                                    ));
                                }
                                polygon.push(u32::try_from(index).unwrap_or(u32::MAX));
                            } else {
                                let w = *welded
                                    .get(index)
                                    .ok_or(ModelError::Malformed("a face uses a missing vertex"))?;
                                polygon.push(w);
                            }
                        } else if Some(i) == face_uvs {
                            corner_uvs.push(v);
                        }
                    }
                } else {
                    let v = reader.value(prop.ty)?;
                    if let Some(slot) = values.get_mut(i) {
                        *slot = v;
                    }
                    if let Some(p) = pos {
                        for (axis, slot) in p.iter().enumerate() {
                            if *slot == i
                                && let Some(out) = xyz.get_mut(axis)
                            {
                                #[allow(clippy::cast_possible_truncation)]
                                // f32 is the vertex format
                                {
                                    *out = v as f32;
                                }
                            }
                        }
                    }
                }
            }
            if is_vertex {
                let value = |i: usize| values.get(i).copied().unwrap_or(0.0);
                let ty = |i: usize| element.props.get(i).map_or(Ty::U8, |p| p.ty);
                let color = attrs.color.map(|([r, g, b], a)| {
                    [
                        channel(value(r), ty(r)),
                        channel(value(g), ty(g)),
                        channel(value(b), ty(b)),
                        a.map_or(255, |a| channel(value(a), ty(a))),
                    ]
                });
                let uv = attrs.uv.and_then(|[u, v]| flip_uv(value(u), value(v)));
                if per_face_uv {
                    if !xyz.iter().all(|c| c.is_finite()) {
                        return Err(ModelError::Malformed("a coordinate is not a number"));
                    }
                    raw.push(RawVertex { p: xyz, uv, color });
                } else {
                    welded.push(builder.vertex_attr(xyz, uv, color)?);
                }
            } else if faces.is_some() {
                if per_face_uv {
                    // One coordinate pair per corner, or the vertices' own.
                    let own = corner_uvs.len() == polygon.len().saturating_mul(2);
                    corners.clear();
                    for (k, index) in polygon.iter().enumerate() {
                        let r = usize::try_from(*index)
                            .ok()
                            .and_then(|i| raw.get(i))
                            .ok_or(ModelError::Malformed("a face uses a missing vertex"))?;
                        let face_uv = own
                            .then(|| {
                                let at = k.saturating_mul(2);
                                flip_uv(*corner_uvs.get(at)?, *corner_uvs.get(at.checked_add(1)?)?)
                            })
                            .flatten();
                        corners.push(builder.vertex_attr(r.p, face_uv.or(r.uv), r.color)?);
                    }
                    fan(&mut builder, &corners)?;
                } else {
                    fan(&mut builder, &polygon)?;
                }
            }
        }
    }
    builder.finish()
}

struct Header {
    format: Format,
    elements: Vec<Element>,
    body_at: usize,
    /// The name in a `comment TextureFile` line.
    texture_file: Option<String>,
}

fn header(bytes: &[u8]) -> Result<Header, ModelError> {
    const BAD: ModelError = ModelError::Malformed("the header is not valid");
    let limit = bytes.len().min(MAX_HEADER);
    let head = bytes.get(..limit).ok_or(BAD)?;
    let mut at = 0usize;
    let mut format = None;
    let mut elements: Vec<Element> = Vec::new();
    let mut first = true;
    let mut texture_file = None;
    loop {
        let rest = head.get(at..).ok_or(BAD)?;
        let end = rest.iter().position(|b| *b == b'\n').ok_or(BAD)?;
        let line = std::str::from_utf8(rest.get(..end).ok_or(BAD)?)
            .map_err(|_| BAD)?
            .trim();
        at = at.saturating_add(end).saturating_add(1);
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        if first {
            if words.as_slice() != ["ply"] {
                return Err(BAD);
            }
            first = false;
            continue;
        }
        match words.as_slice() {
            ["format", kind, _] => {
                format = Some(match *kind {
                    "ascii" => Format::Ascii,
                    "binary_little_endian" => Format::Little,
                    "binary_big_endian" => Format::Big,
                    _ => return Err(BAD),
                });
            }
            ["element", name, count] => {
                if elements.len() >= MAX_ELEMENTS {
                    return Err(BAD);
                }
                elements.push(Element {
                    name: (*name).to_string(),
                    count: count.parse().map_err(|_| BAD)?,
                    props: Vec::new(),
                });
            }
            ["property", "list", count_ty, ty, name] => {
                let el = elements.last_mut().ok_or(BAD)?;
                if el.props.len() >= MAX_PROPERTIES {
                    return Err(BAD);
                }
                el.props.push(Property {
                    name: (*name).to_string(),
                    ty: Ty::parse(ty).ok_or(BAD)?,
                    list: Some(Ty::parse(count_ty).ok_or(BAD)?),
                });
            }
            ["property", ty, name] => {
                let el = elements.last_mut().ok_or(BAD)?;
                if el.props.len() >= MAX_PROPERTIES {
                    return Err(BAD);
                }
                el.props.push(Property {
                    name: (*name).to_string(),
                    ty: Ty::parse(ty).ok_or(BAD)?,
                    list: None,
                });
            }
            ["end_header"] => break,
            ["comment", keyword, name @ ..]
                if keyword.eq_ignore_ascii_case("TextureFile") && !name.is_empty() =>
            {
                texture_file = Some(name.join(" "));
            }
            _ => {}
        }
    }
    Ok(Header {
        format: format.ok_or(BAD)?,
        elements,
        body_at: at,
        texture_file,
    })
}
