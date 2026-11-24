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

//! 3D models (STL, OBJ, PLY): parsed on the background executor, drawn by
//! the viewer. The parsers and their limits live in `disk_atlas_lib::model`.

use std::io::Cursor;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::bail;
use disk_atlas_lib::io::block::BlockSource;
use disk_atlas_lib::model::{
    self, MAX_MODEL_FILE, Mesh, ModelError, ModelFacts, ModelFormat, Sidecars,
};

use super::{Content, PreviewProvider, Sniff, Subject, read_prefix};
use crate::viewport::{self, TextureImage, Textures};

/// Decoded texture bytes kept for one model, across all its textures.
const MAX_DECODED_TEXTURES: u64 = 256 * 1024 * 1024;
/// A texture's side past this is refused before any pixel is decoded.
const MAX_TEXTURE_DECODE_SIDE: u32 = 16_384;

/// A parsed model and what is known about it.
#[derive(Clone)]
pub struct ModelPreview {
    /// The welded triangles.
    pub mesh: Arc<Mesh>,
    /// Counts, box and the watertight check.
    pub facts: ModelFacts,
    /// Which format it was read as.
    pub format: ModelFormat,
    /// The decoded picture of each material (by material index), when it has one.
    pub textures: Textures,
}

impl ModelPreview {
    pub(super) fn cost(&self) -> u64 {
        let mesh = &*self.mesh;
        let mut seen: Vec<*const TextureImage> = Vec::new();
        let mut textures = 0u64;
        for image in self.textures.iter().flatten() {
            let key = Arc::as_ptr(image);
            if !seen.contains(&key) {
                seen.push(key);
                textures += image.cost();
            }
        }
        (mesh.positions.len() as u64) * 12
            + (mesh.indices.len() as u64) * 4
            + (mesh.uvs.len() as u64) * 8
            + (mesh.colors.len() as u64) * 4
            + textures
    }
}

/// Decodes the picture of each material of `mesh`, scaled down so no side passes `max_side`
/// (at most [`viewport::MAX_TEXTURE_SIDE`]). A picture that cannot be decoded, or that would
/// pass the memory budget, leaves its material with just its colour. Blocking.
pub fn decode_textures(mesh: &Mesh, max_side: u32) -> Textures {
    let max_side = max_side.clamp(1, viewport::MAX_TEXTURE_SIDE);
    let mut done: Vec<(*const u8, Option<Arc<TextureImage>>)> = Vec::new();
    let mut spent = 0u64;
    let out = mesh
        .materials
        .iter()
        .map(|material| {
            let bytes = material.texture.as_ref()?;
            let key = bytes.as_ptr();
            if let Some((_, found)) = done.iter().find(|(k, _)| *k == key) {
                return found.clone();
            }
            let image = (spent < MAX_DECODED_TEXTURES)
                .then(|| decode_texture(bytes, max_side))
                .flatten()
                .map(Arc::new);
            if let Some(image) = &image {
                spent += image.cost();
            }
            done.push((key, image.clone()));
            image
        })
        .collect();
    Arc::new(out)
}

fn decode_texture(bytes: &[u8], max_side: u32) -> Option<TextureImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_TEXTURE_DECODE_SIDE);
    limits.max_image_height = Some(MAX_TEXTURE_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODED_TEXTURES);
    reader.limits(limits);
    let mut rgba = reader.decode().ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    if w.max(h) > max_side {
        let scale = f64::from(max_side) / f64::from(w.max(h));
        let nw = ((f64::from(w) * scale).round() as u32).clamp(1, max_side);
        let nh = ((f64::from(h) * scale).round() as u32).clamp(1, max_side);
        rgba = image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Triangle);
    }
    let (width, height) = rgba.dimensions();
    Some(TextureImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

/// Files in the folder of a model on this computer: an MTL, textures, a glTF `.bin`. A name that
/// is not a plain relative path inside the folder, or that leads outside it (a link), is not read.
pub struct HostSidecars {
    /// The model's folder, resolved.
    dir: PathBuf,
}

impl HostSidecars {
    /// The sidecars of the model file at `model_path`, or `None` when it has no folder.
    pub fn next_to(model_path: &Path) -> Option<Self> {
        let dir = model_path.parent()?.canonicalize().ok()?;
        Some(Self { dir })
    }
}

impl Sidecars for HostSidecars {
    fn read(&self, relative: &str, limit: usize) -> Option<Vec<u8>> {
        let relative = Path::new(relative);
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        let path = self.dir.join(relative).canonicalize().ok()?;
        if !path.starts_with(&self.dir) {
            return None;
        }
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > limit as u64 {
            return None;
        }
        std::fs::read(path).ok()
    }
}

/// Previews 3D models by extension.
pub struct ModelProvider;

impl PreviewProvider for ModelProvider {
    fn name(&self) -> &'static str {
        "model"
    }

    fn accepts(&self, subject: &Subject, sniff: &Sniff) -> bool {
        sniff.len <= MAX_MODEL_FILE && ModelFormat::from_name(&subject.name).is_some()
    }

    fn load(
        &self,
        subject: &Subject,
        _sniff: &Sniff,
        source: &dyn BlockSource,
        cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        let Some(format) = ModelFormat::from_name(&subject.name) else {
            return Ok(None);
        };
        let limit = usize::try_from(MAX_MODEL_FILE).unwrap_or(usize::MAX);
        let Some(bytes) = read_prefix(source, limit, cancel)? else {
            return Ok(None);
        };
        let host = subject.host_path.as_deref().and_then(HostSidecars::next_to);
        let parsed = match &host {
            Some(sidecars) => model::parse_with(format, &bytes, cancel, sidecars),
            None => model::parse(format, &bytes, cancel),
        };
        match parsed {
            Ok(mesh) => {
                let facts = mesh.facts();
                let textures = decode_textures(&mesh, viewport::MAX_TEXTURE_SIDE);
                Ok(Some(Content::Model(ModelPreview {
                    mesh: Arc::new(mesh),
                    facts,
                    format,
                    textures,
                })))
            }
            Err(ModelError::Cancelled) => Ok(None),
            Err(error) => bail!("{error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_sidecars_stay_inside_the_models_folder() {
        let root = std::env::temp_dir().join(format!("da-p4-sidecars-{}", std::process::id()));
        let inside = root.join("m");
        std::fs::create_dir_all(inside.join("tex")).unwrap();
        std::fs::write(root.join("secret.txt"), b"secret").unwrap();
        std::fs::write(inside.join("tex").join("a.png"), b"png").unwrap();
        std::fs::write(inside.join("model.obj"), b"v").unwrap();
        let sidecars = HostSidecars::next_to(&inside.join("model.obj")).unwrap();
        assert_eq!(sidecars.read("tex/a.png", 16).as_deref(), Some(&b"png"[..]));
        assert!(sidecars.read("tex/a.png", 2).is_none(), "over the limit");
        assert!(sidecars.read("../secret.txt", 16).is_none());
        assert!(sidecars.read("tex/../../secret.txt", 16).is_none());
        let absolute = root.join("secret.txt");
        assert!(sidecars.read(&absolute.to_string_lossy(), 16).is_none());
        assert!(sidecars.read("", 16).is_none());
        assert!(sidecars.read("tex", 16).is_none(), "a folder is not a file");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn textures_are_scaled_down_and_garbage_is_dropped() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(600, 300, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let decoded = decode_texture(&png, 256).unwrap();
        assert_eq!((decoded.width, decoded.height), (256, 128));
        assert_eq!(decoded.rgba.len(), 256 * 128 * 4);
        assert!(decode_texture(b"not a picture", 256).is_none());
        assert!(decode_texture(&png[..png.len() / 2], 256).is_none());
    }
}
