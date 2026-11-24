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

//! Wavefront OBJ: vertices and faces. Materials, normals and texture
//! coordinates are ignored.

use std::sync::atomic::AtomicBool;

use super::{Builder, MAX_VERTICES, Mesh, ModelError, check_cancel, fan};

const UNSET: u32 = u32::MAX;

pub(super) fn parse(
    bytes: &[u8],
    cancel: &AtomicBool,
    _sidecars: &dyn super::Sidecars,
) -> Result<Mesh, ModelError> {
    let text = String::from_utf8_lossy(bytes);
    let mut raw: Vec<[f32; 3]> = Vec::new();
    // Welded index of each raw vertex, made when a face first uses it.
    let mut welded: Vec<u32> = Vec::new();
    let mut builder = Builder::new();
    let mut polygon: Vec<u32> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        check_cancel(cancel, n)?;
        let line = line.trim_start();
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            Some("v") => {
                if raw.len() >= MAX_VERTICES {
                    return Err(ModelError::TooLarge("more than 20 million vertices"));
                }
                let mut p = [0.0f32; 3];
                for value in &mut p {
                    *value = words
                        .next()
                        .and_then(|t| t.parse::<f32>().ok())
                        .ok_or(ModelError::Malformed("a vertex is not three numbers"))?;
                }
                if !p.iter().all(|v| v.is_finite()) {
                    return Err(ModelError::Malformed("a coordinate is not a number"));
                }
                raw.push(p);
                welded.push(UNSET);
            }
            Some("f") => {
                polygon.clear();
                for word in words {
                    let index = resolve(word, raw.len())?;
                    let slot = welded
                        .get_mut(index)
                        .ok_or(ModelError::Malformed("a face uses a missing vertex"))?;
                    if *slot == UNSET {
                        let p = *raw
                            .get(index)
                            .ok_or(ModelError::Malformed("a face uses a missing vertex"))?;
                        *slot = builder.vertex(p)?;
                    }
                    polygon.push(*slot);
                    if polygon.len() > 1024 {
                        return Err(ModelError::Malformed("a face has too many corners"));
                    }
                }
                if polygon.len() < 3 {
                    return Err(ModelError::Malformed("a face has fewer than three corners"));
                }
                fan(&mut builder, &polygon)?;
            }
            _ => {}
        }
    }
    builder.finish()
}

/// The zero-based vertex a face word (`7`, `7/2`, `7//3`, `-1`) names.
fn resolve(word: &str, count: usize) -> Result<usize, ModelError> {
    let head = word.split('/').next().unwrap_or("");
    let value: i64 = head
        .parse()
        .map_err(|_| ModelError::Malformed("a face index is not a number"))?;
    let count = i64::try_from(count).map_err(|_| ModelError::TooLarge("too many vertices"))?;
    let zero_based = match value {
        1.. => value.checked_sub(1),
        0 => None,
        _ => count.checked_add(value),
    };
    zero_based
        .filter(|i| *i >= 0 && *i < count)
        .and_then(|i| usize::try_from(i).ok())
        .ok_or(ModelError::Malformed("a face uses a missing vertex"))
}
