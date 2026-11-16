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

//! The Windows shell, behind safe functions (spec x1 §6.6, decision X6). All COM and its `unsafe`
//! live here; other modules call only these functions.
//!
//! Every function blocks. Callers run them on the background executor, except `share`,
//! `open_with` and `drag_out`, which need the UI thread and return quickly. COM is initialised per
//! thread inside the module. Off Windows each returns its empty value (`Vec::new()`, `None`,
//! `false`, `DragOutcome::Cancelled`) unless noted.
//!
//! Stubs for now: lane W fills `quick_access`, `known_folder`, `icon` and `thumbnail` in W3 and
//! `share`, `open_with`, `set_wallpaper` and `drag_out` in W7. The signatures are fixed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{RenderImage, Window};

/// A place the shell knows about: one of Explorer's pinned folders, say.
#[derive(Clone)]
pub struct ShellPlace {
    pub name: String,
    pub path: PathBuf,
    pub icon: Option<Arc<RenderImage>>,
}

/// What the drop target did with an OLE drag that left the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragOutcome {
    Copied,
    Moved,
    Linked,
    /// Dropped nowhere, refused, or not supported on this platform.
    Cancelled,
}

/// Explorer's pinned folders (Quick access), in Explorer's order.
pub fn quick_access() -> Vec<ShellPlace> {
    Vec::new()
}

/// A known folder by `shell:` name (`"shell:Downloads"`) or `KNOWNFOLDERID` string.
pub fn known_folder(id: &str) -> Option<PathBuf> {
    let _ = id;
    None
}

/// An icon at `edge` pixels from a resource (`"C:\x.dll,-12"`) or a file path.
pub fn icon(resource: &str, edge: u32) -> Option<image::RgbaImage> {
    let _ = (resource, edge);
    None
}

/// The shell's thumbnail for a host file, at most `edge` pixels on its long side.
pub fn thumbnail(path: &Path, edge: u32) -> Option<image::RgbaImage> {
    let _ = (path, edge);
    None
}

/// Opens the system share sheet for `paths`. False when it could not be shown.
pub fn share(window: &Window, paths: &[PathBuf]) -> bool {
    let _ = (window, paths);
    false
}

/// Opens the system "Open with" chooser for `path`. False when it could not be shown.
pub fn open_with(window: &Window, path: &Path) -> bool {
    let _ = (window, path);
    false
}

/// Sets the desktop background to the image at `path`.
pub fn set_wallpaper(path: &Path) -> std::io::Result<()> {
    let _ = path;
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "setting the wallpaper is not built yet",
    ))
}

/// Starts an OLE drag of `paths` to other apps and waits for the drop.
pub fn drag_out(window: &Window, paths: &[PathBuf]) -> DragOutcome {
    let _ = (window, paths);
    DragOutcome::Cancelled
}
