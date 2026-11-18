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

//! 3MF: a zip holding `3D/3dmodel.model`, an XML mesh description. Reads the
//! mesh objects, components and the build list with their transforms, and
//! scales the model's unit to millimetres. Colours, materials and the other
//! parts of the package are ignored. A tiny in-house zip reader is enough:
//! stored and deflated entries, no encryption, no zip64.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use super::xform::Xform;
use super::{Builder, MAX_TRIANGLES, MAX_VERTICES, Mesh, ModelError, check_cancel};

/// Largest model XML read after decompression.
const MAX_XML: usize = 512 * 1024 * 1024;
/// Most central directory entries read.
const MAX_ENTRIES: usize = 20_000;
/// Deepest component nesting followed.
const MAX_DEPTH: usize = 8;
/// Most object instances made (components multiply).
const MAX_INSTANCES: usize = 20_000;
const EOCD: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

fn bad(why: &'static str) -> ModelError {
    ModelError::Malformed(why)
}

fn le16(b: &[u8], at: usize) -> Option<usize> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes(s.try_into().ok()?)))
}

fn le32(b: &[u8], at: usize) -> Option<usize> {
    let s = b.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes(s.try_into().ok()?)).ok()
}

/// The decompressed bytes of the model part of the package.
fn model_part(zip: &[u8]) -> Result<Vec<u8>, ModelError> {
    // The end-of-central-directory record sits in the last 64 KiB + 22.
    let tail_from = zip.len().saturating_sub(65_557);
    let eocd = (tail_from..zip.len().saturating_sub(21))
        .rev()
        .find(|&at| le32(zip, at) == Some(EOCD as usize))
        .ok_or(bad("this is not a zip package"))?;
    let entries = le16(zip, eocd.saturating_add(10)).ok_or(bad("the zip is cut short"))?;
    let mut at = le32(zip, eocd.saturating_add(16)).ok_or(bad("the zip is cut short"))?;
    if entries == 0xFFFF || at == 0xFFFF_FFFF {
        return Err(bad("zip64 packages are not supported"));
    }
    let mut best: Option<(usize, usize, usize, usize, usize)> = None; // rank, method, csize, usize, local
    for _ in 0..entries.min(MAX_ENTRIES) {
        if le32(zip, at) != Some(CENTRAL as usize) {
            return Err(bad("the zip directory is damaged"));
        }
        let name_len = le16(zip, at.saturating_add(28)).ok_or(bad("the zip is cut short"))?;
        let extra = le16(zip, at.saturating_add(30)).ok_or(bad("the zip is cut short"))?;
        let comment = le16(zip, at.saturating_add(32)).ok_or(bad("the zip is cut short"))?;
        let name_at = at.saturating_add(46);
        let name = zip
            .get(name_at..name_at.saturating_add(name_len))
            .ok_or(bad("the zip is cut short"))?;
        let lower = String::from_utf8_lossy(name).to_ascii_lowercase();
        let rank = if lower == "3d/3dmodel.model" {
            2
        } else if lower.ends_with(".model") {
            1
        } else {
            0
        };
        if rank > 0 && best.is_none_or(|b| rank > b.0) {
            best = Some((
                rank,
                le16(zip, at.saturating_add(10)).ok_or(bad("the zip is cut short"))?,
                le32(zip, at.saturating_add(20)).ok_or(bad("the zip is cut short"))?,
                le32(zip, at.saturating_add(24)).ok_or(bad("the zip is cut short"))?,
                le32(zip, at.saturating_add(42)).ok_or(bad("the zip is cut short"))?,
            ));
        }
        at = name_at
            .saturating_add(name_len)
            .saturating_add(extra)
            .saturating_add(comment);
    }
    let (_, method, csize, usize_, local) = best.ok_or(bad("the package has no model part"))?;
    if usize_ > MAX_XML {
        return Err(ModelError::TooLarge("the model part is over 512 MiB"));
    }
    if le32(zip, local) != Some(LOCAL as usize) {
        return Err(bad("a zip entry header is damaged"));
    }
    let skip = le16(zip, local.saturating_add(26))
        .zip(le16(zip, local.saturating_add(28)))
        .ok_or(bad("the zip is cut short"))?;
    let data_at = local
        .saturating_add(30)
        .saturating_add(skip.0)
        .saturating_add(skip.1);
    let data = zip
        .get(data_at..data_at.saturating_add(csize))
        .ok_or(bad("a zip entry runs past the file"))?;
    match method {
        0 => Ok(data.to_vec()),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, usize_.min(MAX_XML))
            .map_err(|_| bad("the model part does not decompress")),
        _ => Err(bad("the package uses an unsupported compression")),
    }
}

#[derive(Default)]
struct Object {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    components: Vec<(u64, Xform)>,
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        (a.key.local_name().as_ref() == name.as_bytes())
            .then(|| String::from_utf8_lossy(&a.value).into_owned())
    })
}

fn number<T: std::str::FromStr>(e: &BytesStart<'_>, name: &str) -> Option<T> {
    attr(e, name)?.trim().parse().ok()
}

fn transform(e: &BytesStart<'_>) -> Result<Xform, ModelError> {
    let Some(text) = attr(e, "transform") else {
        return Ok(Xform::IDENTITY);
    };
    let values: Vec<f32> = text
        .split_ascii_whitespace()
        .map(|t| t.parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()
        .ok_or(bad("a transform is not numbers"))?;
    Xform::from_3mf(&values).ok_or(bad("a transform does not have twelve numbers"))
}

/// Millimetres per model unit.
fn unit_scale(unit: &str) -> f32 {
    match unit {
        "micron" => 0.001,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        _ => 1.0,
    }
}

pub(super) fn parse(bytes: &[u8], cancel: &AtomicBool) -> Result<Mesh, ModelError> {
    let xml = model_part(bytes)?;
    let mut reader = Reader::from_reader(xml.as_slice());
    let mut objects: HashMap<u64, Object> = HashMap::new();
    let mut build: Vec<(u64, Xform)> = Vec::new();
    let mut current: Option<(u64, Object)> = None;
    let mut scale = 1.0f32;
    let (mut vertex_total, mut triangle_total) = (0usize, 0usize);
    let mut events = 0usize;
    loop {
        events = events.saturating_add(1);
        check_cancel(cancel, events)?;
        let event = reader
            .read_event()
            .map_err(|_| bad("the model XML is not valid"))?;
        match event {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => match e.local_name().as_ref() {
                b"model" => scale = unit_scale(attr(e, "unit").as_deref().unwrap_or("millimeter")),
                b"object" => {
                    if let Some((id, obj)) = current.take() {
                        objects.insert(id, obj);
                    }
                    let id = number::<u64>(e, "id").ok_or(bad("an object has no id"))?;
                    current = Some((id, Object::default()));
                    if matches!(event, Event::Empty(_))
                        && let Some((id, obj)) = current.take()
                    {
                        objects.insert(id, obj);
                    }
                }
                b"vertex" => {
                    let Some((_, obj)) = current.as_mut() else {
                        continue;
                    };
                    vertex_total = vertex_total.saturating_add(1);
                    if vertex_total > MAX_VERTICES {
                        return Err(ModelError::TooLarge("more than 20 million vertices"));
                    }
                    let p = [
                        number::<f32>(e, "x"),
                        number::<f32>(e, "y"),
                        number::<f32>(e, "z"),
                    ];
                    let [Some(x), Some(y), Some(z)] = p else {
                        return Err(bad("a vertex is not three numbers"));
                    };
                    obj.vertices.push([x, y, z]);
                }
                b"triangle" => {
                    let Some((_, obj)) = current.as_mut() else {
                        continue;
                    };
                    triangle_total = triangle_total.saturating_add(1);
                    if triangle_total > MAX_TRIANGLES {
                        return Err(ModelError::TooLarge("more than 20 million triangles"));
                    }
                    let t = [
                        number::<u32>(e, "v1"),
                        number::<u32>(e, "v2"),
                        number::<u32>(e, "v3"),
                    ];
                    let [Some(a), Some(b), Some(c)] = t else {
                        return Err(bad("a triangle is not three indices"));
                    };
                    obj.triangles.push([a, b, c]);
                }
                b"component" => {
                    if let Some((_, obj)) = current.as_mut() {
                        let id =
                            number::<u64>(e, "objectid").ok_or(bad("a component has no object"))?;
                        obj.components.push((id, transform(e)?));
                    }
                }
                b"item" => {
                    let id =
                        number::<u64>(e, "objectid").ok_or(bad("a build item has no object"))?;
                    if build.len() >= MAX_INSTANCES {
                        return Err(ModelError::TooLarge("too many build items"));
                    }
                    build.push((id, transform(e)?));
                }
                _ => {}
            },
            Event::End(ref e) if e.local_name().as_ref() == b"object" => {
                if let Some((id, obj)) = current.take() {
                    objects.insert(id, obj);
                }
            }
            _ => {}
        }
    }
    if let Some((id, obj)) = current.take() {
        objects.insert(id, obj);
    }
    if build.is_empty() {
        // No build list: show every object that has a mesh, in id order.
        let mut ids: Vec<u64> = objects
            .iter()
            .filter(|(_, o)| !o.triangles.is_empty())
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        build = ids.into_iter().map(|id| (id, Xform::IDENTITY)).collect();
    }
    let unit = Xform::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [scale; 3]);
    let mut out = Builder::new();
    let mut instances = 0usize;
    for (id, x) in build {
        instantiate(
            &objects,
            id,
            &unit.then_inside(&x),
            0,
            &mut instances,
            &mut out,
            cancel,
        )?;
    }
    out.finish()
}

fn instantiate(
    objects: &HashMap<u64, Object>,
    id: u64,
    xform: &Xform,
    depth: usize,
    instances: &mut usize,
    out: &mut Builder,
    cancel: &AtomicBool,
) -> Result<(), ModelError> {
    if depth > MAX_DEPTH {
        return Err(bad("components are nested too deeply"));
    }
    *instances = instances.saturating_add(1);
    if *instances > MAX_INSTANCES {
        return Err(ModelError::TooLarge("too many object instances"));
    }
    check_cancel(cancel, *instances)?;
    let obj = objects
        .get(&id)
        .ok_or(bad("an item uses a missing object"))?;
    if !obj.triangles.is_empty() {
        let welded: Vec<u32> = obj
            .vertices
            .iter()
            .map(|p| out.vertex(xform.apply(*p)))
            .collect::<Result<_, _>>()?;
        let flip = xform.mirrors();
        for (n, t) in obj.triangles.iter().enumerate() {
            check_cancel(cancel, n)?;
            let pick = |i: u32| -> Result<u32, ModelError> {
                usize::try_from(i)
                    .ok()
                    .and_then(|i| welded.get(i))
                    .copied()
                    .ok_or(bad("a triangle uses a missing vertex"))
            };
            let [t0, t1, t2] = *t;
            let [a, b, c] = [pick(t0)?, pick(t1)?, pick(t2)?];
            if flip {
                out.triangle(a, c, b)?;
            } else {
                out.triangle(a, b, c)?;
            }
        }
    }
    for (child, local) in &obj.components {
        instantiate(
            objects,
            *child,
            &xform.then_inside(local),
            depth.saturating_add(1),
            instances,
            out,
            cancel,
        )?;
    }
    Ok(())
}
