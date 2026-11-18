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

//! STL, binary and ASCII.

use std::sync::atomic::AtomicBool;

use super::{Builder, MAX_TRIANGLES, Mesh, ModelError, check_cancel};

const HEADER: usize = 84;
const RECORD: usize = 50;

pub(super) fn parse(bytes: &[u8], cancel: &AtomicBool) -> Result<Mesh, ModelError> {
    if is_binary(bytes) {
        binary(bytes, cancel)
    } else {
        ascii(bytes, cancel)
    }
}

/// A binary STL's count matches its length exactly. Some ASCII files also
/// start with "solid", so that word alone decides nothing.
fn is_binary(bytes: &[u8]) -> bool {
    let Some(count) = bytes.get(80..HEADER).and_then(|c| c.try_into().ok()) else {
        return false;
    };
    let count = u32::from_le_bytes(count) as usize;
    let exact = count
        .checked_mul(RECORD)
        .and_then(|n| n.checked_add(HEADER))
        .is_some_and(|n| n == bytes.len());
    if exact {
        return true;
    }
    // Not "solid": binary with trailing bytes or a short count is still binary.
    let starts_solid = bytes
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case(b"solid"));
    !starts_solid
        && count
            .checked_mul(RECORD)
            .and_then(|n| n.checked_add(HEADER))
            .is_some_and(|n| n <= bytes.len())
}

fn float(bytes: &[u8], at: usize) -> Result<f32, ModelError> {
    let end = at
        .checked_add(4)
        .ok_or(ModelError::Malformed("truncated"))?;
    let raw: [u8; 4] = bytes
        .get(at..end)
        .and_then(|b| b.try_into().ok())
        .ok_or(ModelError::Malformed("truncated"))?;
    Ok(f32::from_le_bytes(raw))
}

fn binary(bytes: &[u8], cancel: &AtomicBool) -> Result<Mesh, ModelError> {
    let count = bytes
        .get(80..HEADER)
        .and_then(|c| c.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(ModelError::Malformed("truncated header"))? as usize;
    if count > MAX_TRIANGLES {
        return Err(ModelError::TooLarge("more than 20 million triangles"));
    }
    let body = bytes
        .get(HEADER..)
        .ok_or(ModelError::Malformed("truncated header"))?;
    if count > body.len() / RECORD {
        return Err(ModelError::Malformed(
            "fewer triangles than the header says",
        ));
    }
    let mut builder = Builder::new();
    for (n, record) in body.as_chunks::<RECORD>().0.iter().take(count).enumerate() {
        check_cancel(cancel, n)?;
        let mut p = [[0.0f32; 3]; 3];
        for (v, point) in p.iter_mut().enumerate() {
            for (axis, value) in point.iter_mut().enumerate() {
                // Skip the 12-byte normal: 12 + v*12 + axis*4.
                let at = 12usize
                    .saturating_add(v.saturating_mul(12))
                    .saturating_add(axis.saturating_mul(4));
                *value = float(record, at)?;
            }
        }
        builder.triangle_points(p[0], p[1], p[2])?;
    }
    builder.finish()
}

fn ascii(bytes: &[u8], cancel: &AtomicBool) -> Result<Mesh, ModelError> {
    let text = String::from_utf8_lossy(bytes);
    let mut tokens = text.split_ascii_whitespace();
    let mut builder = Builder::new();
    let mut corners: Vec<[f32; 3]> = Vec::with_capacity(3);
    let mut n = 0usize;
    while let Some(token) = tokens.next() {
        if !token.eq_ignore_ascii_case("vertex") {
            continue;
        }
        let mut p = [0.0f32; 3];
        for value in &mut p {
            *value = tokens
                .next()
                .and_then(|t| t.parse::<f32>().ok())
                .ok_or(ModelError::Malformed("a vertex is not three numbers"))?;
        }
        corners.push(p);
        if let &[a, b, c] = corners.as_slice() {
            n = n.wrapping_add(1);
            check_cancel(cancel, n)?;
            builder.triangle_points(a, b, c)?;
            corners.clear();
        }
    }
    builder.finish()
}
