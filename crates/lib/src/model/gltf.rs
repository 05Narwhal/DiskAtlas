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

//! glTF 2.0 and GLB: triangle geometry of the default scene, with node
//! transforms. Materials and textures are ignored. Buffers come from the
//! GLB binary chunk or from `data:` URIs; a buffer in a separate file is
//! reported (never a host path, never a URL).

use std::sync::atomic::AtomicBool;

use base64::Engine as _;
use serde_json::Value;

use super::xform::Xform;
use super::{Builder, MAX_VERTICES, Mesh, ModelError, check_cancel};

/// Deepest node nesting followed.
const MAX_DEPTH: usize = 32;
/// Most node visits (a node reached through many parents counts each time).
const MAX_VISITS: usize = 100_000;
/// Most buffers read.
const MAX_BUFFERS: usize = 256;
const GLB_MAGIC: &[u8; 4] = b"glTF";

fn bad(why: &'static str) -> ModelError {
    ModelError::Malformed(why)
}

pub(super) fn parse(
    bytes: &[u8],
    cancel: &AtomicBool,
    _sidecars: &dyn super::Sidecars,
) -> Result<Mesh, ModelError> {
    let (json_bytes, bin) = if bytes.starts_with(GLB_MAGIC) {
        split_glb(bytes)?
    } else {
        (bytes, None)
    };
    let root: Value =
        serde_json::from_slice(json_bytes).map_err(|_| bad("the glTF JSON is not valid"))?;
    let doc = Doc {
        buffers: load_buffers(&root, bin)?,
        root: &root,
    };
    let mut builder = Builder::new();
    let mut visits = 0usize;
    for node in doc.scene_roots() {
        doc.visit(node, &Xform::IDENTITY, 0, &mut visits, &mut builder, cancel)?;
    }
    builder.finish()
}

/// The JSON chunk and the optional BIN chunk of a GLB container.
fn split_glb(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), ModelError> {
    let u32_at = |at: usize| -> Option<usize> {
        let b = bytes.get(at..at.checked_add(4)?)?;
        usize::try_from(u32::from_le_bytes(b.try_into().ok()?)).ok()
    };
    if u32_at(4) != Some(2) {
        return Err(bad("only GLB version 2 is supported"));
    }
    let total = u32_at(8).ok_or(bad("the GLB header is cut short"))?;
    let end = total.min(bytes.len());
    let mut at = 12usize;
    let mut json = None;
    let mut bin = None;
    // Two chunks matter; the loop is bounded all the same.
    for _ in 0..64 {
        if at >= end {
            break;
        }
        let len = u32_at(at).ok_or(bad("a GLB chunk header is cut short"))?;
        let start = at.checked_add(8).ok_or(bad("a GLB chunk is cut short"))?;
        let kind = bytes
            .get(at.checked_add(4).ok_or(bad("cut short"))?..start)
            .ok_or(bad("a GLB chunk header is cut short"))?;
        let stop = start
            .checked_add(len)
            .filter(|s| *s <= end)
            .ok_or(bad("a GLB chunk runs past the file"))?;
        let body = bytes
            .get(start..stop)
            .ok_or(bad("a GLB chunk is cut short"))?;
        match kind {
            b"JSON" if json.is_none() => json = Some(body),
            b"BIN\0" if bin.is_none() => bin = Some(body),
            _ => {}
        }
        // Chunks are padded to four bytes.
        at = stop
            .checked_add(3)
            .map(|v| v & !3)
            .ok_or(bad("a GLB chunk runs past the file"))?;
    }
    Ok((json.ok_or(bad("the GLB has no JSON chunk"))?, bin))
}

fn load_buffers(root: &Value, bin: Option<&[u8]>) -> Result<Vec<Vec<u8>>, ModelError> {
    let Some(list) = root.get("buffers").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    if list.len() > MAX_BUFFERS {
        return Err(bad("too many buffers"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (n, buffer) in list.iter().enumerate() {
        let data = match buffer.get("uri").and_then(Value::as_str) {
            None if n == 0 => bin
                .map(<[u8]>::to_vec)
                .ok_or(bad("the model has no binary data"))?,
            None => return Err(bad("a buffer has no data")),
            Some(uri) => {
                let rest = uri
                    .strip_prefix("data:")
                    .ok_or(bad("the geometry is in a separate file"))?;
                let (_, b64) = rest
                    .split_once(";base64,")
                    .ok_or(bad("a data URI is not base64"))?;
                base64::engine::general_purpose::STANDARD
                    .decode(b64.trim())
                    .map_err(|_| bad("a data URI is not valid base64"))?
            }
        };
        out.push(data);
    }
    Ok(out)
}

struct Doc<'a> {
    root: &'a Value,
    buffers: Vec<Vec<u8>>,
}

/// An accessor whose element range was checked against its buffer.
struct Layout<'a> {
    data: &'a [u8],
    start: usize,
    stride: usize,
    count: usize,
    component: u64,
}

impl Layout<'_> {
    /// The `size` bytes of element `n`.
    fn element(&self, n: usize, size: usize) -> Result<&[u8], ModelError> {
        n.checked_mul(self.stride)
            .and_then(|v| v.checked_add(self.start))
            .and_then(|at| self.data.get(at..at.checked_add(size)?))
            .ok_or(bad("an accessor runs past its buffer"))
    }
}

impl Doc<'_> {
    fn list(&self, key: &str) -> &[Value] {
        self.root
            .get(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    fn scene_roots(&self) -> Vec<usize> {
        let scenes = self.list("scenes");
        let chosen = self
            .root
            .get("scene")
            .and_then(index_of)
            .and_then(|i| scenes.get(i))
            .or_else(|| scenes.first());
        match chosen {
            Some(scene) => scene
                .get("nodes")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(index_of).collect())
                .unwrap_or_default(),
            // No scene: every node (a child is then drawn twice, which only
            // matters for a file that breaks the spec).
            None => (0..self.list("nodes").len()).collect(),
        }
    }

    fn visit(
        &self,
        index: usize,
        parent: &Xform,
        depth: usize,
        visits: &mut usize,
        out: &mut Builder,
        cancel: &AtomicBool,
    ) -> Result<(), ModelError> {
        if depth > MAX_DEPTH {
            return Err(bad("the node tree is too deep"));
        }
        *visits = visits.saturating_add(1);
        if *visits > MAX_VISITS {
            return Err(ModelError::TooLarge("too many nodes"));
        }
        check_cancel(cancel, *visits)?;
        let node = self
            .list("nodes")
            .get(index)
            .ok_or(bad("a scene uses a missing node"))?;
        let world = parent.then_inside(&node_transform(node)?);
        if let Some(mesh) = node.get("mesh").and_then(index_of) {
            self.add_mesh(mesh, &world, out, cancel)?;
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children.iter().filter_map(index_of) {
                self.visit(child, &world, depth.saturating_add(1), visits, out, cancel)?;
            }
        }
        Ok(())
    }

    fn add_mesh(
        &self,
        mesh: usize,
        world: &Xform,
        out: &mut Builder,
        cancel: &AtomicBool,
    ) -> Result<(), ModelError> {
        let mesh = self
            .list("meshes")
            .get(mesh)
            .ok_or(bad("a node uses a missing mesh"))?;
        let flip = world.mirrors();
        let primitives = mesh
            .get("primitives")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for prim in primitives {
            let mode = prim.get("mode").and_then(Value::as_u64).unwrap_or(4);
            if !(4..=6).contains(&mode) {
                continue; // points and lines have no triangles
            }
            let Some(pos) = prim
                .get("attributes")
                .and_then(|a| a.get("POSITION"))
                .and_then(index_of)
            else {
                continue;
            };
            let welded: Vec<u32> = self
                .read_positions(pos)?
                .into_iter()
                .map(|p| out.vertex(world.apply(p)))
                .collect::<Result<_, _>>()?;
            let indices: Vec<usize> = match prim.get("indices").and_then(index_of) {
                Some(acc) => self.read_indices(acc)?,
                None => (0..welded.len()).collect(),
            };
            let at = |i: usize| -> Result<u32, ModelError> {
                indices
                    .get(i)
                    .and_then(|v| welded.get(*v))
                    .copied()
                    .ok_or(bad("an index is outside the vertices"))
            };
            let mut tri = |n: usize, a: usize, b: usize, c: usize| -> Result<(), ModelError> {
                check_cancel(cancel, n)?;
                let (a, b, c) = (at(a)?, at(b)?, at(c)?);
                if flip {
                    out.triangle(a, c, b)
                } else {
                    out.triangle(a, b, c)
                }
            };
            let count = indices.len();
            match mode {
                4 => {
                    for n in 0..count / 3 {
                        let base = n.saturating_mul(3);
                        tri(n, base, base.saturating_add(1), base.saturating_add(2))?;
                    }
                }
                5 => {
                    for n in 0..count.saturating_sub(2) {
                        let (b, c) = (n.saturating_add(1), n.saturating_add(2));
                        // Every second triangle of a strip is reversed.
                        if n % 2 == 0 {
                            tri(n, n, b, c)?;
                        } else {
                            tri(n, b, n, c)?;
                        }
                    }
                }
                _ => {
                    for n in 1..count.saturating_sub(1) {
                        tri(n, 0, n, n.saturating_add(1))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Resolves accessor `acc` and checks that every element lies inside its
    /// buffer. `scalar` selects SCALAR, otherwise VEC3.
    fn accessor(&self, acc: usize, scalar: bool) -> Result<(Layout<'_>, usize), ModelError> {
        let a = self
            .list("accessors")
            .get(acc)
            .ok_or(bad("a primitive uses a missing accessor"))?;
        let want = if scalar { "SCALAR" } else { "VEC3" };
        if a.get("type").and_then(Value::as_str) != Some(want) {
            return Err(bad("an accessor has the wrong type"));
        }
        if a.get("sparse").is_some() {
            return Err(bad("sparse accessors are not supported"));
        }
        let count = a
            .get("count")
            .and_then(index_of)
            .ok_or(bad("an accessor has no count"))?;
        if count > MAX_VERTICES {
            return Err(ModelError::TooLarge("an accessor is too large"));
        }
        let component = a
            .get("componentType")
            .and_then(Value::as_u64)
            .ok_or(bad("an accessor has no component type"))?;
        let width: usize = match component {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(bad("an accessor has an unknown component type")),
        };
        let size = if scalar {
            width
        } else {
            width.saturating_mul(3)
        };
        let view = self
            .list("bufferViews")
            .get(
                a.get("bufferView")
                    .and_then(index_of)
                    .ok_or(bad("an accessor has no buffer view"))?,
            )
            .ok_or(bad("an accessor uses a missing buffer view"))?;
        let data = self
            .buffers
            .get(
                view.get("buffer")
                    .and_then(index_of)
                    .ok_or(bad("a buffer view has no buffer"))?,
            )
            .ok_or(bad("a buffer view uses a missing buffer"))?;
        let off = |v: &Value, k: &str| v.get(k).and_then(index_of).unwrap_or(0);
        let start = off(view, "byteOffset")
            .checked_add(off(a, "byteOffset"))
            .ok_or(bad("an accessor offset overflows"))?;
        let stride = match off(view, "byteStride") {
            0 => size,
            s if (size..=252).contains(&s) => s,
            _ => return Err(bad("a buffer view has a bad stride")),
        };
        let layout = Layout {
            data,
            start,
            stride,
            count,
            component,
        };
        // The last element must lie wholly inside the buffer; the rest then do.
        if let Some(last) = count.checked_sub(1) {
            layout.element(last, size)?;
        }
        Ok((layout, width))
    }

    fn read_positions(&self, acc: usize) -> Result<Vec<[f32; 3]>, ModelError> {
        let (l, _) = self.accessor(acc, false)?;
        if l.component != 5126 {
            return Err(bad("positions are not floating point"));
        }
        let mut out = Vec::with_capacity(l.count);
        for n in 0..l.count {
            let (chunks, _) = l.element(n, 12)?.as_chunks::<4>();
            let mut p = [0.0f32; 3];
            for (slot, c) in p.iter_mut().zip(chunks) {
                *slot = f32::from_le_bytes(*c);
            }
            out.push(p);
        }
        Ok(out)
    }

    fn read_indices(&self, acc: usize) -> Result<Vec<usize>, ModelError> {
        let (l, width) = self.accessor(acc, true)?;
        if !matches!(l.component, 5121 | 5123 | 5125) {
            return Err(bad("indices are not unsigned integers"));
        }
        let mut out = Vec::with_capacity(l.count);
        for n in 0..l.count {
            let b = l.element(n, width)?;
            let mut four = [0u8; 4];
            four.get_mut(..width)
                .ok_or(bad("an index is cut short"))?
                .copy_from_slice(b);
            out.push(
                usize::try_from(u32::from_le_bytes(four)).map_err(|_| bad("an index is huge"))?,
            );
        }
        Ok(out)
    }
}

fn index_of(v: &Value) -> Option<usize> {
    v.as_u64().and_then(|i| usize::try_from(i).ok())
}

fn floats<const N: usize>(v: Option<&Value>) -> Result<Option<[f32; N]>, ModelError> {
    let Some(list) = v.and_then(Value::as_array) else {
        return Ok(None);
    };
    if list.len() != N {
        return Err(bad("a node transform has the wrong length"));
    }
    let mut out = [0.0f32; N];
    for (slot, value) in out.iter_mut().zip(list) {
        let f = value
            .as_f64()
            .ok_or(bad("a node transform is not numbers"))?;
        #[allow(clippy::cast_possible_truncation)] // f64 to f32 is the point; checked finite below
        let f = f as f32;
        if !f.is_finite() {
            return Err(bad("a node transform is not finite"));
        }
        *slot = f;
    }
    Ok(Some(out))
}

fn node_transform(node: &Value) -> Result<Xform, ModelError> {
    if let Some(m) = floats::<16>(node.get("matrix"))? {
        return Xform::from_column_major(&m).ok_or(bad("a node matrix is cut short"));
    }
    let t = floats::<3>(node.get("translation"))?.unwrap_or([0.0; 3]);
    let r = floats::<4>(node.get("rotation"))?.unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let s = floats::<3>(node.get("scale"))?.unwrap_or([1.0; 3]);
    Ok(Xform::from_trs(t, r, s))
}
