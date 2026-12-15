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

//! A search inside a host folder that does not wait for the index of its drive (X3 Z1).
//!
//! While the drive's index is not ready, the folder is walked on its own, in foreground mode,
//! and a small index of it is built. Its tree starts at the drive root and runs down the names
//! of the folders to the one searched, so a hit's path resolves from the source's root exactly
//! as a hit of the full index does, and the scope is found by the same names.

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use disk_atlas_lib::error::Result;
use disk_atlas_lib::fs::native::NativeFs;
use disk_atlas_lib::fs::{
    DirStream, EntryFlags, FileSystem, Metadata, NodeId, NodeKind, ScanEntry, ScanSummary,
    VolumeInfo,
};
use disk_atlas_lib::search::{Index, build};

use super::sources::SourceId;

/// The first id of the folders above the searched one: counted down from the top so they never
/// meet the scan-local ids, which count up from `FIRST_SCAN_ID`.
const CHAIN_TOP: u64 = u64::MAX;

/// A host folder seen as the folder at `names` below a root called `root_name`: the scan reports
/// those folders first, then the entries of the real one inside the last.
struct ScopedFs {
    inner: NativeFs,
    root_name: String,
    names: Vec<String>,
}

impl FileSystem for ScopedFs {
    fn info(&self) -> VolumeInfo {
        let mut info = self.inner.info();
        info.name.clone_from(&self.root_name);
        info
    }

    fn root(&self) -> NodeId {
        self.inner.root()
    }

    fn volume_uuid(&self) -> Option<disk_atlas_lib::fs::VolumeUuid> {
        self.inner.volume_uuid()
    }

    fn health(&self) -> disk_atlas_lib::fs::VolumeHealth {
        self.inner.health()
    }

    fn capabilities(&self) -> Option<&'static disk_atlas_lib::fs::capabilities::Capabilities> {
        self.inner.capabilities()
    }

    fn link_count(&self, node: NodeId) -> Result<Option<u32>> {
        self.inner.link_count(node)
    }

    fn metadata(&self, node: NodeId) -> Result<Metadata> {
        self.inner.metadata(node)
    }

    fn lookup(&self, dir: NodeId, name: &str) -> Result<Option<NodeId>> {
        self.inner.lookup(dir, name)
    }

    fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
        self.inner.read_dir(dir)
    }

    fn scan(&self, visit: &mut dyn FnMut(ScanEntry<'_>) -> ControlFlow<()>) -> Result<ScanSummary> {
        let top = self.inner.root();
        let mut parent = top;
        for (depth, name) in (0_u64..).zip(&self.names) {
            let node = NodeId(CHAIN_TOP - depth);
            let flow = visit(ScanEntry {
                node,
                parent,
                name,
                kind: NodeKind::Directory,
                size: None,
                resource_size: None,
                modified: None,
                flags: EntryFlags::default(),
                finder_type: None,
            });
            if flow.is_break() {
                return Ok(ScanSummary::default());
            }
            parent = node;
        }
        self.inner.scan(&mut |mut entry| {
            if entry.parent == top {
                entry.parent = parent;
            }
            visit(entry)
        })
    }
}

/// Walks `folder` (foreground priority, every core) and builds the index of it as the folder at
/// `names` below the root `root_name`. `Ok(None)` when `cancel` was set. Blocking: run it on the
/// background executor.
pub(super) fn build_scoped(
    folder: &Path,
    root_name: &str,
    names: &[String],
    cancel: &AtomicBool,
    hang_prone: bool,
) -> Result<Option<Index>> {
    let label = names.last().map_or(root_name, String::as_str);
    let mut inner = NativeFs::new(folder, label)?.with_foreground_scan();
    if hang_prone {
        inner = inner.with_scan_stall(disk_atlas_lib::fs::native::REMOTE_SCAN_STALL);
    }
    let fs = ScopedFs {
        inner,
        root_name: root_name.to_owned(),
        names: names.to_vec(),
    };
    build(&fs, cancel, &mut |_| {})
}

/// The small index of one folder, kept while the index of its source is not ready.
pub(super) struct ScopedSearch {
    pub(super) source: SourceId,
    pub(super) folder: std::path::PathBuf,
    pub(super) state: ScopedState,
    /// Stops the walk; set when this is dropped (the folder changed, the search ended, or the
    /// full index arrived).
    cancel: Arc<AtomicBool>,
    /// Tells a finished walk from one of a scope since dropped.
    pub(super) serial: u64,
    pub(super) _task: Option<gpui::Task<()>>,
}

/// Where the walk of a [`ScopedSearch`] stands.
pub(super) enum ScopedState {
    Scanning,
    Ready(Arc<Index>),
    /// The folder could not be read: no hits until the full index arrives.
    Failed,
}

impl ScopedSearch {
    pub(super) fn new(
        source: SourceId,
        folder: std::path::PathBuf,
        serial: u64,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            source,
            folder,
            state: ScopedState::Scanning,
            cancel,
            serial,
            _task: None,
        }
    }
}

impl Drop for ScopedSearch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
