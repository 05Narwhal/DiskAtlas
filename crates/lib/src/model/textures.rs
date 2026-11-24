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

//! Shared by the OBJ, PLY and glTF readers: which sidecar names are safe to ask for, and a
//! cache so one texture file is read, counted and kept once however many materials use it.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Builder, MAX_SIDECAR, MAX_TEXTURES, Sidecars};

/// Longest sidecar path accepted.
pub(super) const MAX_PATH: usize = 260;

/// `name` as a safe relative path with forward slashes, or `None` when it is empty, absolute
/// (a leading slash, a drive letter, UNC), holds a `..` component, a NUL or other control
/// character, or is longer than [`MAX_PATH`]. Empty and `.` components are dropped.
pub(super) fn clean_path(name: &str) -> Option<String> {
    if name.is_empty()
        || name.len() > MAX_PATH
        || name.contains(':')
        || name.chars().any(char::is_control)
    {
        return None;
    }
    let norm = name.replace('\\', "/");
    if norm.starts_with('/') {
        return None;
    }
    let mut out = String::with_capacity(norm.len());
    for part in norm.split('/') {
        match part {
            "" | "." => {}
            // Windows trims trailing dots and spaces, so `.. ` and `...` are `..` there.
            p if p.chars().all(|c| c == '.' || c == ' ') => return None,
            p => {
                if !out.is_empty() {
                    out.push('/');
                }
                out.push_str(p);
            }
        }
    }
    (!out.is_empty() && out.len() <= MAX_PATH).then_some(out)
}

/// The path a glTF URI names: percent-decoded, then [`clean_path`]d.
pub(super) fn uri_path(uri: &str) -> Option<String> {
    if uri.len() > MAX_PATH * 3 {
        return None;
    }
    let hex = |c: u8| char::from(c).to_digit(16);
    let mut bytes = Vec::with_capacity(uri.len());
    let mut it = uri.bytes();
    while let Some(c) = it.next() {
        if c == b'%' {
            let hi = hex(it.next()?)?;
            let lo = hex(it.next()?)?;
            bytes.push(u8::try_from(hi.checked_mul(16)?.checked_add(lo)?).ok()?);
        } else {
            bytes.push(c);
        }
    }
    clean_path(&String::from_utf8(bytes).ok()?)
}

/// The folder part of a cleaned path (`""` for a bare file name).
pub(super) fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Texture files read so far, by cleaned path. A file that is missing, too big or over the
/// texture budget is remembered as `None`, so it is not asked for twice.
#[derive(Default)]
pub(super) struct Textures {
    by_path: HashMap<String, Option<Arc<[u8]>>>,
    admitted: usize,
}

impl Textures {
    /// The bytes of the texture at cleaned path `path`, counted against the builder's budget.
    pub(super) fn load(
        &mut self,
        path: &str,
        sidecars: &dyn Sidecars,
        builder: &mut Builder,
    ) -> Option<Arc<[u8]>> {
        if let Some(hit) = self.by_path.get(path) {
            return hit.clone();
        }
        // Past the texture budget nothing more is kept, so do not read it either.
        let got = if self.admitted >= MAX_TEXTURES {
            None
        } else {
            sidecars
                .read(path, MAX_SIDECAR)
                .filter(|b| !b.is_empty() && b.len() <= MAX_SIDECAR)
                .filter(|b| builder.admit_texture(b.len()))
                .map(|b| {
                    self.admitted = self.admitted.saturating_add(1);
                    Arc::<[u8]>::from(b)
                })
        };
        self.by_path.insert(path.to_owned(), got.clone());
        got
    }

    /// Like [`Textures::load`] for a name written in a file in folder `dir`: the folder-relative
    /// path is tried first, then the name from the model's own folder.
    pub(super) fn load_near(
        &mut self,
        dir: &str,
        name: &str,
        sidecars: &dyn Sidecars,
        builder: &mut Builder,
    ) -> Option<Arc<[u8]>> {
        let clean = clean_path(name)?;
        if !dir.is_empty() {
            let joined = format!("{dir}/{clean}");
            if joined.len() <= MAX_PATH
                && let Some(hit) = self.load(&joined, sidecars, builder)
            {
                return Some(hit);
            }
        }
        self.load(&clean, sidecars, builder)
    }
}
