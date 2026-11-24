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

//! Wavefront MTL: the diffuse colour, opacity and diffuse texture of each named material.
//! Everything else (specular, bump, illumination model) is skipped.

use std::sync::atomic::AtomicBool;

use super::{MAX_MATERIALS, ModelError, check_cancel};

/// One `newmtl` block.
pub(super) struct MtlDef {
    pub(super) name: String,
    /// `Kd`, 0 to 1, as written.
    pub(super) color: [f32; 3],
    /// `d` (or one minus `Tr`), 0 to 1.
    pub(super) alpha: f32,
    /// The `map_Kd` file name as written (not yet checked).
    pub(super) map_kd: Option<String>,
}

impl MtlDef {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            color: [1.0; 3],
            alpha: 1.0,
            map_kd: None,
        }
    }
}

/// The materials of an MTL file, at most [`MAX_MATERIALS`]. Only a cancel is an error.
pub(super) fn parse(bytes: &[u8], cancel: &AtomicBool) -> Result<Vec<MtlDef>, ModelError> {
    let text = String::from_utf8_lossy(bytes);
    let mut defs: Vec<MtlDef> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        check_cancel(cancel, n)?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (kw, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        if kw.eq_ignore_ascii_case("newmtl") {
            if defs.len() >= MAX_MATERIALS {
                break;
            }
            defs.push(MtlDef::new(rest));
            continue;
        }
        let Some(def) = defs.last_mut() else { continue };
        if kw.eq_ignore_ascii_case("Kd") {
            let mut v = rest
                .split_ascii_whitespace()
                .map(|t| t.parse::<f32>().ok().filter(|f| f.is_finite()));
            if let (Some(Some(r)), Some(Some(g)), Some(Some(b))) = (v.next(), v.next(), v.next()) {
                def.color = [r, g, b].map(|c| c.clamp(0.0, 1.0));
            }
        } else if kw.eq_ignore_ascii_case("d") || kw.eq_ignore_ascii_case("Tr") {
            let value = rest
                .split_ascii_whitespace()
                .next_back()
                .and_then(|t| t.parse::<f32>().ok())
                .filter(|f| f.is_finite());
            if let Some(value) = value {
                let alpha = if kw.eq_ignore_ascii_case("Tr") {
                    1.0 - value
                } else {
                    value
                }
                .clamp(0.0, 1.0);
                // A fully clear material is nearly always an exporter's mistake and would make
                // the model vanish.
                if alpha > 0.0 {
                    def.alpha = alpha;
                }
            }
        } else if kw.eq_ignore_ascii_case("map_Kd") {
            def.map_kd = map_name(rest);
        }
    }
    Ok(defs)
}

/// The file name in a `map_*` statement, after its `-option` words and their arguments.
fn map_name(rest: &str) -> Option<String> {
    let mut words = rest.split_ascii_whitespace().peekable();
    while let Some(word) = words.next_if(|w| w.starts_with('-')) {
        // Options with numeric arguments take up to this many; the others take one word.
        let numbers = match word.to_ascii_lowercase().as_str() {
            "-s" | "-o" | "-t" => 3,
            "-mm" => 2,
            "-bm" | "-boost" | "-texres" => 1,
            _ => 0,
        };
        if numbers == 0 {
            if matches!(
                word.to_ascii_lowercase().as_str(),
                "-clamp" | "-blendu" | "-blendv" | "-cc" | "-imfchan" | "-type"
            ) {
                words.next();
            }
        } else {
            for _ in 0..numbers {
                if words.next_if(|w| w.parse::<f32>().is_ok()).is_none() {
                    break;
                }
            }
        }
    }
    let name = words.collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}
