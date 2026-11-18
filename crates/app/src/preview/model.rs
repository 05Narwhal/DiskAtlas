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

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::bail;
use disk_atlas_lib::io::block::BlockSource;
use disk_atlas_lib::model::{self, MAX_MODEL_FILE, Mesh, ModelError, ModelFacts, ModelFormat};

use super::{Content, PreviewProvider, Sniff, Subject, read_prefix};

/// A parsed model and what is known about it.
#[derive(Clone)]
pub struct ModelPreview {
    /// The welded triangles.
    pub mesh: Arc<Mesh>,
    /// Counts, box and the watertight check.
    pub facts: ModelFacts,
    /// Which format it was read as.
    pub format: ModelFormat,
}

impl ModelPreview {
    pub(super) fn cost(&self) -> u64 {
        (self.mesh.positions.len() as u64) * 12 + (self.mesh.indices.len() as u64) * 4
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
        match model::parse(format, &bytes, cancel) {
            Ok(mesh) => {
                let facts = mesh.facts();
                Ok(Some(Content::Model(ModelPreview {
                    mesh: Arc::new(mesh),
                    facts,
                    format,
                })))
            }
            Err(ModelError::Cancelled) => Ok(None),
            Err(error) => bail!("{error}"),
        }
    }
}
