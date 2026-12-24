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
//! `open_with` and `DragOut`, which need the UI thread. COM is initialised per thread inside the
//! module. Off Windows each returns its empty value (`Vec::new()`, `None`, `false`,
//! `DragOutcome::Cancelled`) unless noted.
//!
//! The window-bound calls (`share`, `open_with`, `DragOut`) take the HWND from the GPUI window;
//! `share` and `open_with` finish on their own threads and return at once, `DragOut::run` runs
//! the OLE drag loop on the UI thread, from a task, outside GPUI's dispatch (spec x8 §3).
//! `set_wallpaper` blocks and belongs on the background executor.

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
    #[cfg(windows)]
    {
        // A hung shell extension must not hold the caller: an empty list after the limit.
        super::guarded::run(
            super::guarded::Class::Shell,
            super::guarded::SHELL_LIMIT,
            win::quick_access,
        )
        .done()
        .unwrap_or_default()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// A known folder by `shell:` name (`"shell:Downloads"`) or `KNOWNFOLDERID` string.
pub fn known_folder(id: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let id = id.to_string();
        super::guarded::run(
            super::guarded::Class::Shell,
            super::guarded::SHELL_LIMIT,
            move || win::known_folder(&id),
        )
        .done()
        .flatten()
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        None
    }
}

/// An icon at `edge` pixels from a resource (`"C:\x.dll,-12"`) or a file path.
pub fn icon(resource: &str, edge: u32) -> Option<image::RgbaImage> {
    #[cfg(windows)]
    return {
        let resource = resource.to_owned();
        let edge = edge.clamp(1, 256);
        super::guarded::run(
            super::guarded::Class::Shell,
            super::guarded::SHELL_LIMIT,
            move || win::icon(&resource, edge),
        )
        .done()
        .flatten()
    };
    #[cfg(not(windows))]
    {
        let _ = (resource, edge);
        None
    }
}

/// The icon Windows shows for files ending in `extension` (no dot), at about `edge` pixels. No
/// file is touched: the shell answers from its file-type registry.
pub fn extension_icon(extension: &str, edge: u32) -> Option<image::RgbaImage> {
    #[cfg(windows)]
    return {
        let extension = extension.to_owned();
        let edge = edge.clamp(1, 256);
        super::guarded::run(
            super::guarded::Class::Shell,
            super::guarded::SHELL_LIMIT,
            move || win::extension_icon(&extension, edge),
        )
        .done()
        .flatten()
    };
    #[cfg(not(windows))]
    {
        let _ = (extension, edge);
        None
    }
}

/// The shell's thumbnail for a host file, at most `edge` pixels on its long side.
pub fn thumbnail(path: &Path, edge: u32) -> Option<image::RgbaImage> {
    #[cfg(windows)]
    return {
        let path = path.to_path_buf();
        let edge = edge.clamp(1, 1024);
        super::guarded::run(
            super::guarded::Class::Shell,
            super::guarded::SHELL_LIMIT,
            move || win::thumbnail(&path, edge),
        )
        .done()
        .flatten()
    };
    #[cfg(not(windows))]
    {
        let _ = (path, edge);
        None
    }
}

/// What `decode_image` reads: a host file, or bytes already in memory (a file inside a disk).
#[derive(Clone, Copy)]
pub enum ImageSource<'a> {
    Path(&'a Path),
    Bytes(&'a [u8]),
}

/// Largest input `decode_image` hands to the codecs: 256 MB. A longer slice or file returns
/// `None` before Windows Imaging Component sees it.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_DECODE_INPUT: u64 = 256 * 1024 * 1024;

/// True when an input of `len` bytes is within [`MAX_DECODE_INPUT`].
#[cfg_attr(not(windows), allow(dead_code))]
fn within_input_cap(len: u64) -> bool {
    len <= MAX_DECODE_INPUT
}

/// Size to decode a `w` by `h` frame at so its long side is at most `max_edge`: unchanged when it
/// already fits, otherwise scaled with the aspect kept and each side at least 1. `None` for a
/// zero side.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_dims(w: u32, h: u32, max_edge: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 {
        return None;
    }
    let long = w.max(h);
    if long <= max_edge {
        return Some((w, h));
    }
    let scale = |side: u32| {
        ((u64::from(side) * u64::from(max_edge) + u64::from(long) / 2) / u64::from(long)).max(1)
            as u32
    };
    Some((scale(w), scale(h)))
}

/// Decodes through Windows Imaging Component (HEIC, AVIF, JXL, camera RAW with installed codecs).
/// Blocking. Frame 0 only, at most `max_edge` (1 to 16384) pixels on the long side, 256 MB of
/// input at most. `None` on any failure.
pub fn decode_image(source: ImageSource<'_>, max_edge: u32) -> Option<image::RgbaImage> {
    #[cfg(windows)]
    return match source {
        // A file on disk (maybe on a dead share) can hang the codec; bytes in memory cannot.
        ImageSource::Path(path) => {
            let path = path.to_path_buf();
            let max_edge = max_edge.clamp(1, 16384);
            super::guarded::run(
                super::guarded::Class::Shell,
                super::guarded::DECODE_LIMIT,
                move || win::decode_image(ImageSource::Path(&path), max_edge),
            )
            .done()
            .flatten()
        }
        ImageSource::Bytes(_) => {
            super::com_thread::run(|| win::decode_image(source, max_edge.clamp(1, 16384)))
        }
    };
    #[cfg(not(windows))]
    {
        let _ = (source, max_edge);
        None
    }
}

/// Most paths the share sheet takes in one call.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_SHARE: usize = 512;
/// Most paths one OLE drag takes.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_DRAG: usize = 4096;

/// `paths` when there is at least one, no more than `max`, and each is absolute and exists.
/// `None` otherwise. Stats each path, so it costs one metadata call per path.
#[cfg_attr(not(windows), allow(dead_code))]
fn checked_paths(paths: &[PathBuf], max: usize) -> Option<&[PathBuf]> {
    if paths.is_empty() || paths.len() > max {
        return None;
    }
    paths
        .iter()
        .all(|p| p.is_absolute() && p.exists())
        .then_some(paths)
}

/// Maps the effect `SHDoDragDrop` reports to what happened. No effect means the drop was
/// refused or the drag cancelled.
#[cfg_attr(not(windows), allow(dead_code))]
fn outcome_from_effect(effect: u32) -> DragOutcome {
    match effect & 7 {
        2 => DragOutcome::Moved,
        1 => DragOutcome::Copied,
        4 => DragOutcome::Linked,
        _ => DragOutcome::Cancelled,
    }
}

/// A `file://` URI for an absolute Unix path: every byte but unreserved characters and `/` is
/// percent-encoded.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn file_uri(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    out.push_str("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Opens the system share sheet for `paths` (files and folders, at most 512, all absolute and
/// existing; otherwise nothing is shared). False when it could not be shown. The sheet asks for
/// its data later, on this thread; the files are resolved on a worker so the UI never blocks.
pub fn share(window: &Window, paths: &[PathBuf]) -> bool {
    #[cfg(windows)]
    {
        let (Some(hwnd), Some(paths)) = (win::hwnd(window), checked_paths(paths, MAX_SHARE)) else {
            return false;
        };
        win::share(hwnd, paths)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, paths);
        false
    }
}

/// Opens the system "Open with" chooser for `path`. False when it could not be shown. The dialog
/// is modal and runs on its own thread, so true means only that it was started.
pub fn open_with(window: &Window, path: &Path) -> bool {
    #[cfg(windows)]
    {
        let Some(hwnd) = win::hwnd(window) else {
            return false;
        };
        path.is_absolute() && path.is_file() && win::open_with(hwnd, path)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, path);
        false
    }
}

/// Sets the desktop background to the image at `path` (an absolute path to an existing file).
/// Blocks: run it on the background executor.
pub fn set_wallpaper(path: &Path) -> std::io::Result<()> {
    if !path.is_absolute() || !path.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the wallpaper must be an existing file with a full path",
        ));
    }
    #[cfg(windows)]
    {
        let path = path.to_path_buf();
        match super::guarded::run(
            super::guarded::Class::Shell,
            super::guarded::SHELL_LIMIT,
            move || win::set_wallpaper(&path),
        ) {
            super::guarded::Outcome::Done(result) => result,
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Windows did not answer when asked to change the wallpaper",
            )),
        }
    }
    #[cfg(target_os = "linux")]
    return linux_set_wallpaper(path);
    #[cfg(not(any(windows, target_os = "linux")))]
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "setting the wallpaper is not supported on this system",
    ))
}

#[cfg(target_os = "linux")]
fn linux_set_wallpaper(path: &Path) -> std::io::Result<()> {
    let uri = file_uri(path.to_str().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "the path is not UTF-8")
    })?);
    for key in ["picture-uri", "picture-uri-dark"] {
        let status = std::process::Command::new("gsettings")
            .args(["set", "org.gnome.desktop.background", key, &uri])
            .status()
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    format!("gsettings is not available: {e}"),
                )
            })?;
        // GNOME before 42 has no `picture-uri-dark`; the light key alone is then enough.
        if !status.success() && key == "picture-uri" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "gsettings refused the wallpaper",
            ));
        }
    }
    Ok(())
}

/// Set from the hand-over to the end of an OLE drag out (one per app: there is one pointer).
static DRAGGING_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether an OLE drag out of the app is pending or running. Nothing may post mouse messages to
/// the app's windows meanwhile: the drag loop reads them from the thread's queue, and a move
/// without the button ends the drag as a drop (spec x8 §3; `hover_guard` posts such moves).
pub fn dragging_out() -> bool {
    DRAGGING_OUT.load(std::sync::atomic::Ordering::Relaxed)
}

/// An OLE drag of host paths to other apps (spec x8 §3), made inside the GPUI handler that
/// hands the drag over, prepared off the UI thread ([`DragOut::prepare`]) and run on it after
/// that handler has returned ([`DragOut::run`]). From [`DragOut::new`] until it is dropped,
/// [`dragging_out`] is true.
pub struct DragOut {
    #[cfg_attr(not(windows), allow(dead_code))]
    hwnd: isize,
    #[cfg_attr(not(windows), allow(dead_code))]
    paths: Vec<PathBuf>,
    /// The shell's item IDs for `paths`, from `prepare`; `None` until then or when it failed.
    #[cfg(windows)]
    ids: Option<win::ItemIds>,
    /// The ghost to paint as the drag image, until `prepare` paints it into `picture`.
    #[cfg(windows)]
    look: Option<crate::components::drag_ghost::Look>,
    /// The drag image; without one the shell shows a blank box (A2c).
    #[cfg(windows)]
    picture: Option<crate::components::drag_ghost::Picture>,
}

impl DragOut {
    /// `None` off Windows, with no paths, or when the window has no Win32 handle. `look` is the
    /// ghost the OS shows under the pointer (spec x8 §3, A3).
    pub fn new(
        window: &Window,
        paths: Vec<PathBuf>,
        look: Option<crate::components::drag_ghost::Look>,
    ) -> Option<DragOut> {
        #[cfg(windows)]
        {
            let hwnd = win::hwnd(window)?;
            if paths.is_empty() {
                return None;
            }
            DRAGGING_OUT.store(true, std::sync::atomic::Ordering::Relaxed);
            Some(DragOut {
                hwnd,
                paths,
                ids: None,
                look,
                picture: None,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (window, paths, look);
            None
        }
    }

    /// Checks the paths (at most 4096, all absolute and existing) and makes the shell's item IDs
    /// for them, on a short-lived COM thread. It touches the disk (about 0.1 ms a file), so call
    /// it on the background executor, never on the UI thread (spec x8 §3, A2b: 1,000 files
    /// took 4.3 s there before).
    pub fn prepare(self) -> DragOut {
        #[cfg(windows)]
        {
            let mut this = self;
            let started = std::time::Instant::now();
            this.ids = checked_paths(&this.paths, MAX_DRAG).and_then(|paths| {
                let paths = paths.to_vec();
                super::guarded::run(
                    super::guarded::Class::Shell,
                    super::guarded::DECODE_LIMIT,
                    move || win::item_ids(&paths),
                )
                .done()
                .flatten()
            });
            tracing::debug!(
                items = this.paths.len(),
                ready = this.ids.is_some(),
                took = ?started.elapsed(),
                "drag out: item ids"
            );
            if this.ids.is_some() {
                let started = std::time::Instant::now();
                this.picture = this
                    .look
                    .take()
                    .and_then(|look| crate::components::drag_ghost::picture(&look));
                tracing::debug!(
                    painted = this.picture.is_some(),
                    took = ?started.elapsed(),
                    "drag out: image"
                );
            }
            this
        }
        #[cfg(not(windows))]
        self
    }

    /// Runs the drag of the prepared paths and waits for the drop. Not prepared, or no drop, is
    /// `Cancelled`.
    ///
    /// This blocks in the OLE modal loop until the user drops or cancels, and that loop
    /// dispatches messages to GPUI's windows. So it must run on the UI thread (the one that got
    /// the press, so the loop sees the button) but **never inside a GPUI update or event
    /// handler** (spec x8 §1): end GPUI's drag in the handler and call this from a foreground
    /// task, outside any `update`. GPUI runs those tasks from a posted message with nothing
    /// borrowed. The loop takes the mouse capture, so GPUI never sees the mouse-up. The shell
    /// cannot tell a cancelled drag from a refused drop, so both come back as `Cancelled`.
    pub fn run(self) -> DragOutcome {
        #[cfg(windows)]
        {
            let Some(ids) = &self.ids else {
                return DragOutcome::Cancelled;
            };
            win::drag_out(self.hwnd, ids, self.picture.as_ref())
        }
        #[cfg(not(windows))]
        DragOutcome::Cancelled
    }
}

impl Drop for DragOut {
    fn drop(&mut self) {
        DRAGGING_OUT.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// An OLE drag of rows with no host path (a disk, an image, an archive) to other apps (x9 D1).
/// Like [`DragOut`], but the rows are copied into a stage folder in the app's cache while the
/// user drags (`state::drag_stage`), and the drop waits for that copy. Made in the handler,
/// prepared on the background executor, run on the UI thread outside any update.
pub struct StagedDragOut {
    #[cfg_attr(not(windows), allow(dead_code))]
    hwnd: isize,
    #[cfg(windows)]
    selection: Option<crate::state::transfers::Selection>,
    #[cfg(windows)]
    look: Option<crate::components::drag_ghost::Look>,
    #[cfg(windows)]
    picture: Option<crate::components::drag_ghost::Picture>,
    #[cfg(windows)]
    staging: Option<std::sync::Arc<crate::state::drag_stage::Staging>>,
    #[cfg(windows)]
    predicted: Vec<PathBuf>,
    /// The rows as virtual files (Y1 T1 slice 3), when the flatten fits: no stage is made.
    #[cfg(windows)]
    virtuals: Option<(
        crate::platform::virtual_files::Virtuals,
        std::sync::Arc<crate::platform::virtual_files::ole::Plan>,
    )>,
    /// The drag's entry in `drag_stage`'s live slot: a drop inside the app claims the rows.
    #[cfg(windows)]
    live: Option<u64>,
    /// Why the drag cannot start, from `prepare`.
    #[cfg(windows)]
    error: Option<String>,
}

impl StagedDragOut {
    /// `None` off Windows or when the window has no Win32 handle.
    pub fn new(
        window: &Window,
        selection: crate::state::transfers::Selection,
        look: Option<crate::components::drag_ghost::Look>,
    ) -> Option<StagedDragOut> {
        #[cfg(windows)]
        {
            let hwnd = win::hwnd(window)?;
            DRAGGING_OUT.store(true, std::sync::atomic::Ordering::Relaxed);
            Some(StagedDragOut {
                hwnd,
                selection: Some(selection),
                look,
                picture: None,
                staging: None,
                predicted: Vec::new(),
                virtuals: None,
                live: None,
                error: None,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (window, selection, look);
            None
        }
    }

    /// Makes the stage folder, starts the copy into it and paints the drag image. It touches
    /// the disk: call it on the background executor.
    pub fn prepare(self) -> StagedDragOut {
        #[cfg(windows)]
        {
            use crate::state::drag_stage;
            let mut this = self;
            let Some(selection) = this.selection.take() else {
                return this;
            };
            // Rows that fit as virtual files need no stage: Explorer and the like pull them from
            // the engine at the drop. The verdict is awaited here, on the background executor;
            // when it is no or late, the stage below goes as before.
            if let Some(root) = drag_stage::root() {
                use crate::platform::drag_virtual::READ_CAP;
                use crate::platform::virtual_files::{VirtualSource, Virtuals};
                let began = std::time::Instant::now();
                let files = Virtuals::with_read_cap(
                    VirtualSource {
                        fs: std::sync::Arc::clone(&selection.fs),
                        items: selection.items.clone(),
                        options: selection.options,
                    },
                    READ_CAP,
                );
                let plan = files.verdict(DRAG_VERDICT_WAIT);
                tracing::info!(
                    offered = plan.is_some(),
                    ms = began.elapsed().as_millis() as u64,
                    "drag out: virtual files verdict"
                );
                if let Some(plan) = plan {
                    // A folder name that is never made: a drop inside the app claims the rows
                    // by their predicted paths, as for a stage.
                    let dir = drag_stage::virtual_dir(&root);
                    this.predicted = drag_stage::predicted(&dir, &selection.items);
                    let pending = drag_stage::Staging::pending(dir.clone());
                    this.live = Some(drag_stage::begin_live(&dir, &selection, &pending));
                    this.virtuals = Some((files, plan));
                    this.picture = this
                        .look
                        .take()
                        .and_then(|look| crate::components::drag_ghost::picture(&look));
                    return this;
                }
            }
            let folder = drag_stage::root()
                .ok_or_else(|| "the app's cache folder is not known".to_owned())
                .and_then(|root| drag_stage::new_folder(&root).map_err(|e| e.to_string()));
            match folder {
                Ok(dir) => {
                    this.predicted = drag_stage::predicted(&dir, &selection.items);
                    tracing::info!(dir = %dir.display(), items = selection.items.len(), "drag out: stage folder made");
                    let live_selection = selection.clone();
                    let staging = drag_stage::Staging::start(selection, dir.clone());
                    this.live = Some(drag_stage::begin_live(&dir, &live_selection, &staging));
                    this.staging = Some(staging);
                    this.picture = this
                        .look
                        .take()
                        .and_then(|look| crate::components::drag_ghost::picture(&look));
                }
                Err(error) => this.error = Some(error),
            }
            this
        }
        #[cfg(not(windows))]
        self
    }

    /// Runs the drag and waits for the drop: what the target did, and words for the user when
    /// something went wrong or was left out.
    #[cfg_attr(not(windows), allow(unused_mut))]
    pub fn run(mut self) -> (DragOutcome, Option<String>) {
        #[cfg(windows)]
        {
            if let Some((files, plan)) = self.virtuals.take() {
                return win::drag_out_virtual(
                    self.hwnd,
                    files,
                    plan,
                    &self.predicted,
                    self.picture.as_ref(),
                );
            }
            if let Some(error) = &self.error {
                return (
                    DragOutcome::Cancelled,
                    Some(format!("The items could not be prepared: {error}.")),
                );
            }
            let Some(staging) = &self.staging else {
                return (DragOutcome::Cancelled, None);
            };
            win::drag_out_staged(self.hwnd, &self.predicted, staging, self.picture.as_ref())
        }
        #[cfg(not(windows))]
        (DragOutcome::Cancelled, None)
    }
}

impl Drop for StagedDragOut {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(seq) = self.live.take() {
            crate::state::drag_stage::end_live(seq);
        }
        DRAGGING_OUT.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// How long a drag of disk rows waits for the verdict on virtual files before it stages instead.
/// The drag starts only after this wait, so it is short: 2,000 rows are judged in about 20 ms.
#[cfg(windows)]
const DRAG_VERDICT_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

/// Largest bitmap edge accepted from the shell.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_EDGE: i64 = 4096;

/// Expands `%NAME%` against the environment. An unknown name or a lone `%` stays as written.
#[cfg_attr(not(windows), allow(dead_code))]
fn expand_env(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Trims whitespace and one pair of quotes from a path, then expands `%VAR%`. `None` for an
/// empty path, an unbalanced quote, or a quote left inside.
#[cfg_attr(not(windows), allow(dead_code))]
fn clean_path(text: &str) -> Option<String> {
    let text = text.trim();
    let inner = if let Some(rest) = text.strip_prefix('"') {
        rest.strip_suffix('"')?
    } else {
        text
    };
    let inner = inner.trim();
    if inner.is_empty() || inner.contains('"') || inner.contains('\0') {
        return None;
    }
    Some(expand_env(inner))
}

/// Splits an icon resource such as `C:\x.dll,-12` or `"%SystemRoot%\System32\shell32.dll", 3`
/// into the file and the icon index. `None` when there is no comma, the index is not a 32-bit
/// integer, or the path is empty or malformed; the caller then treats the text as a plain path.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_resource(resource: &str) -> Option<(PathBuf, i32)> {
    let (path, index) = resource.rsplit_once(',')?;
    let index: i32 = index.trim().parse().ok()?;
    Some((PathBuf::from(clean_path(path)?), index))
}

/// Turns the bytes of a 32-bit BGRA bitmap with premultiplied alpha into straight RGBA. When
/// every alpha byte is zero the bitmap carried no alpha at all, so it becomes opaque. `None`
/// when the size is not positive, exceeds [`MAX_EDGE`], or `bgra` is not exactly `w * h * 4`.
#[cfg_attr(not(windows), allow(dead_code))]
fn bgra_premultiplied_to_rgba(bgra: &[u8], width: i64, height: i64) -> Option<image::RgbaImage> {
    if width <= 0 || height <= 0 || width > MAX_EDGE || height > MAX_EDGE {
        return None;
    }
    let len = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)?;
    if bgra.len() != len {
        return None;
    }
    let opaque = bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 0);
    let mut out = Vec::with_capacity(len);
    for px in bgra.as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        if opaque {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        } else if a == 0 || a == 255 {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        } else {
            let un = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
            out.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), px[3]]);
        }
    }
    image::RgbaImage::from_raw(u32::try_from(width).ok()?, u32::try_from(height).ok()?, out)
}

/// True when the picture's visible part spans at least half of its canvas on one side. An icon
/// the shell draws as a small picture in a corner of a big transparent canvas does not.
#[cfg_attr(not(windows), allow(dead_code))]
fn fills_canvas(img: &image::RgbaImage) -> bool {
    let (mut right, mut bottom) = (0_u32, 0_u32);
    for (x, y, pixel) in img.enumerate_pixels() {
        if pixel.0[3] > 16 {
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    right.max(bottom).saturating_mul(2) >= img.width().max(img.height())
}

/// The most a small type icon is enlarged to: past this the picture is only blur.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_ICON_GROWTH: u32 = 3;

/// A type icon at `edge` on its long side: shrunk, or enlarged (at most [`MAX_ICON_GROWTH`]
/// times) when the type ships no picture that big, so that it is not drawn smaller than its
/// neighbours (Java's .jar in the icon view, Y6 BG2). Not for thumbnails.
#[cfg_attr(not(windows), allow(dead_code))]
fn fill_edge(img: image::RgbaImage, edge: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    let long = w.max(h);
    let target = edge.min(long.saturating_mul(MAX_ICON_GROWTH));
    if long == 0 || long >= target {
        return fit(img, edge);
    }
    let scale = |side: u32| {
        ((u64::from(side) * u64::from(target) + u64::from(long) / 2) / u64::from(long)).max(1)
            as u32
    };
    image::imageops::resize(
        &img,
        scale(w),
        scale(h),
        image::imageops::FilterType::CatmullRom,
    )
}

/// Shrinks `img` to at most `edge` on its long side, keeping the aspect.
#[cfg_attr(not(windows), allow(dead_code))]
fn fit(img: image::RgbaImage, edge: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    let long = w.max(h);
    if long <= edge || long == 0 {
        return img;
    }
    let scale = |side: u32| {
        ((u64::from(side) * u64::from(edge) + u64::from(long) / 2) / u64::from(long)).max(1) as u32
    };
    image::imageops::resize(
        &img,
        scale(w),
        scale(h),
        image::imageops::FilterType::Triangle,
    )
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

    use gpui::{RenderImage, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::ApplicationModel::DataTransfer::{
        DataPackage, DataRequestedEventArgs, DataTransferManager,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Foundation::{COLORREF, POINT, PROPERTYKEY, RPC_E_CHANGED_MODE, SIZE};
    use windows::Win32::Foundation::{E_FAIL, ERROR_CANCELLED, HWND};
    use windows::Win32::Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
        GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICBitmapSource,
        IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, IDataObject,
    };
    use windows::Win32::System::Com::{
        CLSIDFromString, COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        IBindCtx,
    };
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::{
        DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropSource, OleInitialize,
        OleUninitialize, ReleaseStgMedium,
    };
    use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory,
        KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHDefExtractIconW, SHGetKnownFolderPath,
        SIGDN, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SIIGBF, SIIGBF_BIGGERSIZEOK,
        SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY,
    };
    use windows::Win32::UI::Shell::{CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT};
    use windows::Win32::UI::Shell::{
        CLSID_DragDropHelper, DSH_ALLOWDROPDESCRIPTIONTEXT, IDragSourceHelper2, SHDRAGIMAGE,
    };
    use windows::Win32::UI::Shell::{
        DesktopWallpaper, IDataTransferManagerInterop, IDesktopWallpaper, ILCombine, IShellFolder,
        OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO, SHBindToObject,
        SHCreateDataObject, SHCreateMemStream, SHDoDragDrop, SHGetDesktopFolder, SHOpenWithDialog,
        SHParseDisplayName,
    };

    use crate::components::drag_ghost::Picture;
    use windows::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList,
        SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE, SHIL_SMALL,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
    };
    use windows::core::{GUID, Interface, PCWSTR, PWSTR};
    use windows::core::{HRESULT, HSTRING};
    use windows_collections::IIterable;

    use super::{
        DragOutcome, ImageSource, ShellPlace, bgra_premultiplied_to_rgba, clean_path, decode_dims,
        fit, outcome_from_effect, parse_resource, within_input_cap,
    };

    /// Quick access (Home) namespace.
    const QUICK_ACCESS: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
    /// Items read from the Quick access enumeration at most.
    const MAX_PLACES: usize = 256;
    /// `System.Home.IsPinned`, defined here to avoid the EnhancedStorage feature.
    const PKEY_HOME_IS_PINNED: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x30c8eef4_a832_41e2_ab32_e3c3ca28fd29),
        pid: 4,
    };

    /// COM initialisation of one thread, undone when the thread exits.
    struct ComGuard {
        uninit: bool,
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.uninit {
                // SAFETY: balances the successful `CoInitializeEx` this guard made on this same
                // thread (thread-local drop runs on the owning thread).
                unsafe { CoUninitialize() };
            }
        }
    }

    thread_local! {
        static COM: ComGuard = {
            // SAFETY: plain call with no pointers; the apartment is per thread and this runs
            // once per thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            // RPC_E_CHANGED_MODE: COM is already up in the other mode; use it, never undo it.
            ComGuard { uninit: hr.is_ok() && hr != RPC_E_CHANGED_MODE }
        };
    }

    fn ensure_com() {
        // `try_with` fails only while the thread is shutting down; then there is nothing to do.
        let _ = COM.try_with(|_| ());
    }

    /// A `PWSTR` the shell allocated, freed with `CoTaskMemFree`.
    struct CoString(PWSTR);

    impl CoString {
        fn to_path(&self) -> Option<PathBuf> {
            if self.0.is_null() {
                return None;
            }
            // SAFETY: the shell returned a valid NUL-terminated string that this guard owns and
            // frees only in `drop`, so it is alive for this borrow.
            let wide = unsafe { self.0.as_wide() };
            if wide.is_empty() {
                return None;
            }
            Some(PathBuf::from(OsString::from_wide(wide)))
        }

        fn to_text(&self) -> Option<String> {
            self.to_path()?.into_os_string().into_string().ok()
        }
    }

    impl Drop for CoString {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer came from a shell call documented to need `CoTaskMemFree`
                // and is freed exactly once, here.
                unsafe { CoTaskMemFree(Some(self.0.0 as *const _)) };
            }
        }
    }

    /// A GDI bitmap, deleted on drop.
    struct Bitmap(HBITMAP);

    impl Drop for Bitmap {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: this guard owns the bitmap and deletes it once; it is not selected
                // into any DC.
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    /// An icon handle, destroyed on drop.
    struct Icon(HICON);

    impl Drop for Icon {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: this guard owns an icon created by the shell for us and destroys it
                // once.
                unsafe {
                    let _ = DestroyIcon(self.0);
                }
            }
        }
    }

    fn wide(text: &str) -> Option<Vec<u16>> {
        if text.contains('\0') {
            return None;
        }
        Some(text.encode_utf16().chain(std::iter::once(0)).collect())
    }

    fn item_from(text: &str) -> Option<IShellItem> {
        ensure_com();
        let wide = wide(text)?;
        // SAFETY: `wide` is NUL-terminated and outlives the call; no bind context is passed.
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>).ok() }
    }

    fn fs_path(item: &IShellItem) -> Option<PathBuf> {
        // SAFETY: plain COM call on a live item; the result is owned by `CoString`.
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
        CoString(name).to_path()
    }

    fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
        // SAFETY: as in `fs_path`.
        let name = unsafe { item.GetDisplayName(kind) }.ok()?;
        CoString(name).to_text()
    }

    pub(super) fn known_folder(id: &str) -> Option<PathBuf> {
        ensure_com();
        let id = id.trim();
        if id.starts_with('{') {
            let wide = wide(id)?;
            // SAFETY: `wide` is NUL-terminated and outlives both calls; the returned string is
            // owned by `CoString`; `guid` is a local the call reads.
            let path = unsafe {
                let guid = CLSIDFromString(PCWSTR(wide.as_ptr())).ok()?;
                SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()?
            };
            return CoString(path).to_path();
        }
        fs_path(&item_from(id)?)
    }

    pub(super) fn quick_access() -> Vec<ShellPlace> {
        let Some(root) = item_from(QUICK_ACCESS) else {
            return Vec::new();
        };
        // SAFETY: plain COM call on a live item with no bind context; the GUID is a constant.
        let bound =
            unsafe { root.BindToHandler::<_, IEnumShellItems>(None::<&IBindCtx>, &BHID_EnumItems) };
        let Ok(items) = bound else {
            return Vec::new();
        };
        // Each place with whether it is pinned; `None` when the property cannot be read.
        let mut found: Vec<(ShellPlace, Option<bool>)> = Vec::new();
        for _ in 0..MAX_PLACES {
            let mut slot = [None::<IShellItem>];
            let mut fetched = 0u32;
            // SAFETY: `slot` holds one slot and `fetched` is a live local, as `Next` requires.
            let step = unsafe { items.Next(&mut slot, Some(&mut fetched)) };
            let ([Some(item)], Ok(()), 1) = (&slot, step, fetched) else {
                break;
            };
            let want = SFGAO_FOLDER | SFGAO_FILESYSTEM;
            // SAFETY: plain COM call on a live item.
            let attrs = unsafe { item.GetAttributes(want) };
            if !matches!(attrs, Ok(a) if a.0 & want.0 == want.0) {
                continue;
            }
            let (Some(path), Some(name)) = (fs_path(item), display_name(item, SIGDN_NORMALDISPLAY))
            else {
                continue;
            };
            let pinned = item.cast::<IShellItem2>().ok().and_then(|item2| {
                // SAFETY: `PKEY_HOME_IS_PINNED` is a live constant the call reads.
                unsafe { item2.GetBool(&PKEY_HOME_IS_PINNED) }
                    .ok()
                    .map(|b| b.as_bool())
            });
            let icon = path
                .to_str()
                .and_then(|p| icon(p, 16))
                .and_then(render_image);
            found.push((ShellPlace { name, path, icon }, pinned));
        }
        // Keep only pinned folders when the build tells pinned-ness; otherwise all of them.
        let known = found.iter().any(|(_, pinned)| pinned.is_some());
        found
            .into_iter()
            .filter(|(_, pinned)| !known || *pinned == Some(true))
            .map(|(place, _)| place)
            .collect()
    }

    /// Mirrors `state::thumbnails::render_image`: GPUI draws BGRA.
    fn render_image(small: image::RgbaImage) -> Option<Arc<RenderImage>> {
        let (width, height) = (small.width(), small.height());
        let mut pixels = small.into_raw();
        for pixel in pixels.as_chunks_mut::<4>().0.iter_mut() {
            pixel.swap(0, 2);
        }
        let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
    }

    pub(super) fn icon(resource: &str, edge: u32) -> Option<image::RgbaImage> {
        ensure_com();
        let img = match parse_resource(resource) {
            Some((path, index)) => extract_icon(&path, index, edge)?,
            None => shell_image(&clean_path(resource)?, edge, SIIGBF_ICONONLY)?,
        };
        Some(fit(img, edge))
    }

    /// Windows Imaging Component decode of frame 0, scaled down to `max_edge`.
    pub(super) fn decode_image(source: ImageSource<'_>, max_edge: u32) -> Option<image::RgbaImage> {
        match source {
            ImageSource::Bytes(bytes) if !within_input_cap(bytes.len() as u64) => return None,
            ImageSource::Path(path) if !within_input_cap(std::fs::metadata(path).ok()?.len()) => {
                return None;
            }
            _ => {}
        }
        ensure_com();
        // SAFETY: plain COM creation of the in-process WIC factory.
        let factory: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .ok()?;
        let decoder = match source {
            ImageSource::Path(path) => {
                let mut name: Vec<u16> = path.as_os_str().encode_wide().collect();
                if name.contains(&0) {
                    return None;
                }
                name.push(0);
                // SAFETY: `name` is NUL-terminated and outlives the call; the vendor GUID may be
                // null.
                unsafe {
                    factory.CreateDecoderFromFilename(
                        PCWSTR(name.as_ptr()),
                        None,
                        GENERIC_READ,
                        WICDecodeMetadataCacheOnDemand,
                    )
                }
                .ok()?
            }
            ImageSource::Bytes(bytes) => {
                // SAFETY: `SHCreateMemStream` copies `bytes` before it returns.
                let stream = unsafe { SHCreateMemStream(Some(bytes)) }?;
                // SAFETY: `stream` is a live IStream for the duration of the call.
                unsafe {
                    factory.CreateDecoderFromStream(
                        &stream,
                        std::ptr::null(),
                        WICDecodeMetadataCacheOnDemand,
                    )
                }
                .ok()?
            }
        };
        // SAFETY: COM calls on live objects; every out value is a live local.
        unsafe {
            let frame = decoder.GetFrame(0).ok()?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h).ok()?;
            let (out_w, out_h) = decode_dims(w, h, max_edge)?;
            let mut stage: IWICBitmapSource = frame.cast().ok()?;
            if (out_w, out_h) != (w, h) {
                let scaler = factory.CreateBitmapScaler().ok()?;
                scaler
                    .Initialize(&stage, out_w, out_h, WICBitmapInterpolationModeFant)
                    .ok()?;
                stage = scaler.cast().ok()?;
            }
            let converter = factory.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &stage,
                    &GUID_WICPixelFormat32bppRGBA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            // Trust what the converter reports, not what the frame said.
            let (mut cw, mut ch) = (0u32, 0u32);
            converter.GetSize(&mut cw, &mut ch).ok()?;
            if cw == 0 || ch == 0 || cw > max_edge || ch > max_edge {
                return None;
            }
            let stride = cw.checked_mul(4)?;
            let len = (stride as usize).checked_mul(ch as usize)?;
            let mut pixels = vec![0u8; len];
            converter
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .ok()?;
            image::RgbaImage::from_raw(cw, ch, pixels)
        }
    }

    pub(super) fn extension_icon(extension: &str, edge: u32) -> Option<image::RgbaImage> {
        // A bounded, plain extension: the name is only a key into the registry.
        if extension.is_empty()
            || extension.len() > 16
            || !extension
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return None;
        }
        ensure_com();
        // One at a time, process-wide. Eight threads asking for the first icons of different
        // types together made `SHGetFileInfoW` answer 0 for most of them (the system image list
        // is built by the first caller); the pipeline's workers all start together on a new
        // folder, so zip, jar, rar, dll and plain text files stayed without an icon until the
        // app was restarted (Y5 S3, 5,000-file folder: 2,361 of 4,928 files empty, none after).
        // The calls are a millisecond each and every answer is kept per type.
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        // A call stuck in the shell must not hold everyone else: wait at most two seconds for
        // the turn, then go on without it.
        let mut _one = None;
        for _ in 0..2_000 {
            match ONE_AT_A_TIME.try_lock() {
                Ok(guard) => _one = Some(guard),
                Err(std::sync::TryLockError::Poisoned(p)) => _one = Some(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
            }
            break;
        }
        let mut name: Vec<u16> = format!("x.{extension}").encode_utf16().collect();
        name.push(0);
        let mut info = SHFILEINFOW::default();
        // SAFETY: `name` is NUL-terminated and outlives the call; `info` is a live local whose size
        // is passed. With USEFILEATTRIBUTES the shell does not touch the file system.
        let ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(name.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX,
            )
        };
        if ok == 0 {
            return None;
        }
        // The list of the size asked for, then each smaller one: a type whose icon file has no
        // large picture (Java's .jar has only a 16 px one) comes back from the jumbo list as a
        // 16 px picture in the corner of an empty 256 px canvas, which drew as a speck.
        let kinds: &[u32] = match edge {
            0..=16 => &[SHIL_SMALL],
            17..=32 => &[SHIL_LARGE, SHIL_SMALL],
            33..=48 => &[SHIL_EXTRALARGE, SHIL_LARGE, SHIL_SMALL],
            _ => &[SHIL_JUMBO, SHIL_EXTRALARGE, SHIL_LARGE, SHIL_SMALL],
        };
        let mut best = None;
        for &kind in kinds {
            let Some(image) = icon_in_list(kind, info.iIcon) else {
                continue;
            };
            let fills = super::fills_canvas(&image);
            best = Some(image);
            if fills {
                break;
            }
        }
        Some(super::fill_edge(best?, edge))
    }

    /// The icon `index` of the system image list of `kind` (`SHIL_*`).
    fn icon_in_list(kind: u32, index: i32) -> Option<image::RgbaImage> {
        // SAFETY: plain call; the interface is released by the `windows` crate on drop.
        let list: IImageList = unsafe { SHGetImageList(kind as i32) }.ok()?;
        // SAFETY: `index` came from the shell for the system list; the icon is ours and `Icon`
        // destroys it.
        let icon = Icon(unsafe { list.GetIcon(index, ILD_TRANSPARENT.0) }.ok()?);
        if icon.0.is_invalid() {
            return None;
        }
        let mut icon_info = ICONINFO::default();
        // SAFETY: `icon.0` is a live icon and `icon_info` a live local the call fills.
        unsafe { GetIconInfo(icon.0, &mut icon_info) }.ok()?;
        let color = Bitmap(icon_info.hbmColor);
        let _mask = Bitmap(icon_info.hbmMask);
        hbitmap_to_rgba(color.0)
    }

    pub(super) fn thumbnail(path: &Path, edge: u32) -> Option<image::RgbaImage> {
        ensure_com();
        let img = shell_image(
            path.to_str()?,
            edge,
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
        )?;
        Some(fit(img, edge))
    }

    fn shell_image(path: &str, edge: u32, flags: SIIGBF) -> Option<image::RgbaImage> {
        let item = item_from(path)?;
        let factory = item.cast::<IShellItemImageFactory>().ok()?;
        let side = i32::try_from(edge).ok()?;
        let size = SIZE { cx: side, cy: side };
        // SAFETY: plain COM call on a live factory; the returned bitmap is owned by `Bitmap`.
        let bitmap = Bitmap(unsafe { factory.GetImage(size, flags) }.ok()?);
        hbitmap_to_rgba(bitmap.0)
    }

    fn extract_icon(path: &Path, index: i32, edge: u32) -> Option<image::RgbaImage> {
        let mut file: Vec<u16> = path.as_os_str().encode_wide().collect();
        if file.contains(&0) {
            return None;
        }
        file.push(0);
        let mut large = HICON::default();
        // SAFETY: `file` is NUL-terminated and outlives the call; `large` is a live local that
        // receives the icon, which `Icon` then owns. The low word of the size is the large size.
        let hr = unsafe {
            SHDefExtractIconW(
                PCWSTR(file.as_ptr()),
                index,
                0,
                Some(&mut large),
                None,
                edge,
            )
        };
        let icon = Icon(large);
        if hr.is_err() || icon.0.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        // SAFETY: `icon.0` is a live icon and `info` a live local the call fills.
        unsafe { GetIconInfo(icon.0, &mut info) }.ok()?;
        // Both bitmaps in `info` are ours to delete.
        let color = Bitmap(info.hbmColor);
        let _mask = Bitmap(info.hbmMask);
        hbitmap_to_rgba(color.0)
    }

    /// Reads a shell or icon bitmap as straight RGBA. Does not free `hbitmap`.
    fn hbitmap_to_rgba(hbitmap: HBITMAP) -> Option<image::RgbaImage> {
        if hbitmap.is_invalid() {
            return None;
        }
        let mut bm = BITMAP::default();
        // SAFETY: `bm` is a live BITMAP and the size passed is its size.
        let got = unsafe {
            GetObjectW(
                HGDIOBJ(hbitmap.0),
                size_of::<BITMAP>() as i32,
                Some((&raw mut bm).cast()),
            )
        };
        if got == 0 {
            return None;
        }
        let (width, height) = (i64::from(bm.bmWidth), i64::from(bm.bmHeight));
        if width <= 0 || height <= 0 || width > super::MAX_EDGE || height > super::MAX_EDGE {
            return None;
        }
        let len = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        let mut buf = vec![0u8; len];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bm.bmWidth,
                // Negative height: top-down rows.
                biHeight: -bm.bmHeight,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the screen DC is released below on every path after this call.
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() {
            return None;
        }
        // SAFETY: `buf` holds exactly width * height * 4 bytes, the size a 32 bpp top-down DIB
        // of these dimensions needs; `info` is a fully initialised header; `hbitmap` is live and
        // not selected into a DC.
        let lines = unsafe {
            GetDIBits(
                dc,
                hbitmap,
                0,
                bm.bmHeight as u32,
                Some(buf.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: `dc` came from `GetDC(None)` above and is released once.
        unsafe { ReleaseDC(None, dc) };
        if lines == 0 {
            return None;
        }
        bgra_premultiplied_to_rgba(&buf, width, height)
    }

    // ---- W7: share, open with, wallpaper, drag out -------------------------------------------

    /// The Win32 handle of a GPUI window, as an integer so it can cross threads.
    pub(super) fn hwnd(window: &Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get())
    }

    fn hwnd_of(raw: isize) -> HWND {
        HWND(raw as *mut c_void)
    }

    /// The path as NUL-terminated UTF-16; `None` when it holds a NUL.
    fn wide_path(path: &Path) -> Option<Vec<u16>> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return None;
        }
        wide.push(0);
        Some(wide)
    }

    pub(super) fn open_with(hwnd: isize, path: &Path) -> bool {
        let Some(file) = wide_path(path) else {
            return false;
        };
        std::thread::Builder::new()
            .name("shell-open-with".into())
            .spawn(move || {
                ensure_com();
                let info = OPENASINFO {
                    pcszFile: PCWSTR(file.as_ptr()),
                    pcszClass: PCWSTR::null(),
                    oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
                };
                // SAFETY: `info` and `file` (NUL-terminated) outlive the call, which returns only
                // when the dialog closes; `pcszClass` is null as documented when a file is given.
                // The owner handle came from a live GPUI window; if it has died since, the call
                // fails with an error rather than touching memory.
                let result = unsafe { SHOpenWithDialog(Some(hwnd_of(hwnd)), &info) };
                match result {
                    Err(e) if e.code() != HRESULT::from_win32(ERROR_CANCELLED.0) => {
                        tracing::warn!("Open with failed: {e}");
                    }
                    _ => {}
                }
            })
            .is_ok()
    }

    thread_local! {
        /// The share handler registered per window on the UI thread: at most one each.
        static SHARES: RefCell<HashMap<isize, (DataTransferManager, i64)>> =
            RefCell::new(HashMap::new());
    }

    /// Fills `data` with the storage items for `items` (a path and whether it is a folder).
    /// Runs on a worker thread; skips what the shell cannot resolve.
    fn fill_package(data: &DataPackage, items: &[(HSTRING, bool)]) -> windows::core::Result<()> {
        let mut list: Vec<Option<IStorageItem>> = Vec::with_capacity(items.len());
        for (path, is_dir) in items {
            let item = if *is_dir {
                StorageFolder::GetFolderFromPathAsync(path)
                    .and_then(|op| op.get())
                    .and_then(|f| f.cast::<IStorageItem>())
            } else {
                StorageFile::GetFileFromPathAsync(path)
                    .and_then(|op| op.get())
                    .and_then(|f| f.cast::<IStorageItem>())
            };
            if let Ok(item) = item {
                list.push(Some(item));
            }
        }
        if list.is_empty() {
            return Err(E_FAIL.into());
        }
        let iterable = IIterable::<IStorageItem>::from(list);
        data.SetStorageItems(&iterable, true)
    }

    pub(super) fn share(hwnd: isize, paths: &[PathBuf]) -> bool {
        ensure_com();
        let mut items: Vec<(HSTRING, bool)> = Vec::with_capacity(paths.len());
        for path in paths {
            let Some(mut wide) = wide_path(path) else {
                return false;
            };
            wide.pop();
            items.push((HSTRING::from_wide(&wide), path.is_dir()));
        }
        let title = match paths {
            [one] => one
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| one.display().to_string()),
            many => format!("{} items", many.len()),
        };
        let title = HSTRING::from(title.as_str());
        let items = Arc::new(items);

        let Ok(interop) =
            windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()
        else {
            return false;
        };
        // SAFETY: `interop` is a live factory object and the handle came from a live GPUI window;
        // the call has no other pointer arguments.
        let Ok(manager) = (unsafe { interop.GetForWindow::<DataTransferManager>(hwnd_of(hwnd)) })
        else {
            return false;
        };
        // One handler per window: drop a handler an earlier share left behind.
        let stale = SHARES.with(|m| m.borrow_mut().remove(&hwnd));
        if let Some((old, token)) = stale {
            let _ = old.RemoveDataRequested(token);
        }

        let token = Arc::new(AtomicI64::new(0));
        let fired = Arc::new(AtomicBool::new(false));
        let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new({
            let (token, fired) = (token.clone(), fired.clone());
            move |sender, args| {
                // One request per sheet: unregister at once.
                fired.store(true, Ordering::SeqCst);
                if let Some(manager) = sender.as_ref() {
                    let _ = manager.RemoveDataRequested(token.load(Ordering::SeqCst));
                }
                SHARES.with(|m| m.borrow_mut().remove(&hwnd));
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let request = args.Request()?;
                let data = request.Data()?;
                data.Properties()?.SetTitle(&title)?;
                let deferral = request.GetDeferral()?;
                // Resolving files is asynchronous; wait for it off this thread.
                let spare = deferral.clone();
                let items = items.clone();
                let spawned = std::thread::Builder::new()
                    .name("shell-share-items".into())
                    .spawn(move || {
                        if let Err(e) = fill_package(&data, &items) {
                            tracing::warn!("Share: no items could be attached: {e}");
                        }
                        let _ = deferral.Complete();
                    });
                if spawned.is_err() {
                    let _ = spare.Complete();
                }
                Ok(())
            }
        });
        let Ok(registered) = manager.DataRequested(&handler) else {
            return false;
        };
        token.store(registered, Ordering::SeqCst);
        // SAFETY: plain call with a live window handle and no pointers.
        let shown = unsafe { interop.ShowShareUIForWindow(hwnd_of(hwnd)) };
        if shown.is_err() {
            if !fired.load(Ordering::SeqCst) {
                let _ = manager.RemoveDataRequested(registered);
            }
            return false;
        }
        if !fired.load(Ordering::SeqCst) {
            SHARES.with(|m| m.borrow_mut().insert(hwnd, (manager, registered)));
        }
        true
    }

    pub(super) fn set_wallpaper(path: &Path) -> std::io::Result<()> {
        ensure_com();
        let invalid = || {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the wallpaper path is not valid",
            )
        };
        let wide = wide_path(path).ok_or_else(invalid)?;
        // SAFETY: plain activation of a system class; the out pointer is managed by the binding.
        let service: windows::core::Result<IDesktopWallpaper> = unsafe {
            CoCreateInstance(
                &DesktopWallpaper,
                None::<&windows::core::IUnknown>,
                CLSCTX_LOCAL_SERVER,
            )
        };
        let first = service.and_then(|service| {
            // SAFETY: `wide` is NUL-terminated and outlives the call; a null monitor id means
            // every monitor, as documented.
            unsafe { service.SetWallpaper(PCWSTR::null(), PCWSTR(wide.as_ptr())) }
        });
        let Err(first) = first else {
            return Ok(());
        };
        // SAFETY: SPI_SETDESKWALLPAPER reads (does not write) a NUL-terminated string through
        // `pvparam`; `wide` is one and outlives the call.
        let fallback = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(wide.as_ptr().cast_mut().cast()),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        fallback.map_err(|second| {
            std::io::Error::other(format!(
                "Windows refused the wallpaper ({}; {})",
                first.message().trim(),
                second.message().trim()
            ))
        })
    }

    /// Item IDs (PIDLs) the shell allocated with `CoTaskMemAlloc`, none null, each freed once on
    /// drop. They are plain memory blocks with no apartment, so they may cross threads.
    pub(super) struct ItemIds(Vec<*mut ITEMIDLIST>);

    // SAFETY: every pointer is a `CoTaskMemAlloc` block this list alone owns (it is never
    // copied out except as a borrow for a call that copies it). An item ID is plain bytes with no
    // thread or apartment affinity, and `CoTaskMemFree` may run on any thread.
    unsafe impl Send for ItemIds {}

    impl ItemIds {
        /// Takes ownership of `id`; `None` (and nothing kept) when it is null.
        fn push(&mut self, id: *mut ITEMIDLIST) -> Option<*const ITEMIDLIST> {
            if id.is_null() {
                return None;
            }
            self.0.push(id);
            Some(id.cast_const())
        }
    }

    impl Drop for ItemIds {
        fn drop(&mut self) {
            for pidl in self.0.drain(..) {
                // SAFETY: each pointer came from the shell (`SHParseDisplayName`,
                // `IShellFolder::ParseDisplayName` or `ILCombine`), which allocate with
                // `CoTaskMemAlloc`, and `drain` hands it out exactly once.
                unsafe { CoTaskMemFree(Some(pidl as *const c_void)) };
            }
        }
    }

    /// Item IDs for `paths` (absolute, existing), all or nothing. Touches the disk: call it on a
    /// COM worker thread (`com_thread::run`), never on the UI thread (spec x8 §3, A2b). Each
    /// name is parsed relative to its folder, bound once per folder: a full-path parse costs
    /// about 3 ms a file, a relative one about 0.1 ms.
    pub(super) fn item_ids(paths: &[PathBuf]) -> Option<ItemIds> {
        ensure_com();
        // SAFETY: plain call; the desktop folder comes back as an owned interface.
        let desktop: IShellFolder = unsafe { SHGetDesktopFolder() }.ok()?;
        let mut parents = ItemIds(Vec::new());
        // Folder path → (its item ID, owned by `parents`; its bound folder).
        let mut folders: HashMap<&Path, (*const ITEMIDLIST, IShellFolder)> = HashMap::new();
        let mut ids = ItemIds(Vec::with_capacity(paths.len()));
        for path in paths {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                // A drive root has no folder above it: parse it whole.
                ids.push(parse_absolute(path)?)?;
                continue;
            };
            if !folders.contains_key(parent) {
                let parent_id = parents.push(parse_absolute(parent)?)?;
                // SAFETY: `parent_id` is a live absolute item ID owned by `parents`, which
                // outlives the call; no bind context is passed.
                let folder: IShellFolder =
                    unsafe { SHBindToObject(&desktop, parent_id, None::<&IBindCtx>) }.ok()?;
                folders.insert(parent, (parent_id, folder));
            }
            let (parent_id, folder) = folders.get(parent)?;
            let wide = wide_path(Path::new(name))?;
            let mut child = ItemIds(Vec::with_capacity(1));
            let mut relative: *mut ITEMIDLIST = std::ptr::null_mut();
            let mut attributes = 0u32;
            // SAFETY: `wide` is NUL-terminated and outlives the call; `relative` and
            // `attributes` are live locals; `child` then owns the allocation.
            let parsed = unsafe {
                folder.ParseDisplayName(
                    HWND::default(),
                    None::<&IBindCtx>,
                    PCWSTR(wide.as_ptr()),
                    None,
                    &mut relative,
                    &mut attributes,
                )
            };
            let relative = child.push(relative)?;
            parsed.ok()?;
            // SAFETY: both are live item IDs (the parent owned by `parents`, the child by
            // `child`); `ILCombine` returns a new allocation that `ids` then owns.
            ids.push(unsafe { ILCombine(Some(*parent_id), Some(relative)) })?;
        }
        Some(ids)
    }

    /// The absolute item ID of `path`, or null. The caller owns it.
    fn parse_absolute(path: &Path) -> Option<*mut ITEMIDLIST> {
        let wide = wide_path(path)?;
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; `pidl` is a live local that
        // receives an allocation the caller then owns.
        let parsed = unsafe {
            SHParseDisplayName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>, &mut pidl, 0, None)
        };
        if parsed.is_err() {
            if !pidl.is_null() {
                // SAFETY: a shell allocation nobody else holds.
                unsafe { CoTaskMemFree(Some(pidl as *const c_void)) };
            }
            return None;
        }
        Some(pidl)
    }

    /// A successful `OleInitialize`, balanced on drop.
    struct OleGuard;

    impl OleGuard {
        fn new() -> Option<OleGuard> {
            // SAFETY: plain call on this thread; it initialises COM itself when needed. S_FALSE
            // (already initialised) is still a success that must be balanced, which `Drop` does.
            // A failure (such as RPC_E_CHANGED_MODE) creates no guard, so nothing is undone.
            unsafe { OleInitialize(None) }.ok().map(|()| OleGuard)
        }
    }

    impl Drop for OleGuard {
        fn drop(&mut self) {
            // SAFETY: balances the successful `OleInitialize` in `new` on this same thread.
            unsafe { OleUninitialize() };
        }
    }

    /// A shell data object for absolute item IDs. No disk access: it copies the IDs, and the
    /// file list (CF_HDROP) is made only when a drop target asks for it. Rooted at the desktop,
    /// so items from different folders (search results) travel together; a null root would
    /// give no CF_HDROP. Wrapped so its CF_HDROP comes back movable: GPUI reads the handle as a
    /// pointer, and only a movable block survives that when we drop on our own window (A2c).
    fn data_object_for(ids: &ItemIds) -> Option<IDataObject> {
        // The desktop's own item ID is the empty list: a zero `cb`, two zero bytes (four here).
        let desktop = [0u16; 2];
        let raw: Vec<*const ITEMIDLIST> = ids.0.iter().map(|p| p.cast_const()).collect();
        // SAFETY: `desktop` is a valid empty item ID list and every pointer in `raw` is a live
        // absolute item ID owned by `ids`; both outlive the call, which copies them.
        unsafe {
            SHCreateDataObject(
                Some(desktop.as_ptr().cast::<ITEMIDLIST>()),
                Some(&raw),
                None::<&IDataObject>,
            )
        }
        .ok()
        .map(crate::platform::drop_data::movable_hdrop)
    }

    /// Gives `data` our ghost as its drag image (A3), so `SHDoDragDrop` does not ask the window
    /// for one (GPUI never answers, and the shell then draws a blank box). The shell still draws
    /// a target's drop description ("Move to Desktop") under it. False when the shell refused;
    /// the drag then goes on with the blank box.
    fn set_drag_image(data: &IDataObject, picture: &Picture) -> bool {
        let (Ok(width), Ok(height)) = (i32::try_from(picture.width), i32::try_from(picture.height))
        else {
            return false;
        };
        let Some(len) = (picture.width as usize)
            .checked_mul(picture.height as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return false;
        };
        if width == 0 || height == 0 || picture.bgra.len() != len {
            return false;
        }
        // SAFETY: plain COM creation on this thread, where OLE is initialised (`drag_out`).
        let Ok(helper) = (unsafe {
            CoCreateInstance::<_, IDragSourceHelper2>(
                &CLSID_DragDropHelper,
                None,
                CLSCTX_INPROC_SERVER,
            )
        }) else {
            return false;
        };
        // SAFETY: plain call on a live helper. Without this flag the shell leaves out the
        // target's drop description under a custom image.
        let _ = unsafe { helper.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32) };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height: top-down rows, as `Picture` holds them.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `info` describes a 32-bit top-down DIB and outlives the call; `bits` is a live
        // local that receives the section's memory. No DC is needed for DIB_RGB_COLORS.
        let Ok(bitmap) =
            (unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            return false;
        };
        if bits.is_null() {
            // SAFETY: a bitmap this function created and nobody else holds.
            let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
            return false;
        }
        // SAFETY: the section holds `width * height * 4` bytes (32 bpp, rows of `width * 4`
        // bytes, no padding at 32 bpp), which is `len`, checked equal to the source's length.
        unsafe { std::ptr::copy_nonoverlapping(picture.bgra.as_ptr(), bits.cast::<u8>(), len) };
        let image = SHDRAGIMAGE {
            sizeDragImage: SIZE {
                cx: width,
                cy: height,
            },
            ptOffset: POINT {
                x: picture.pointer.0,
                y: picture.pointer.1,
            },
            hbmpDragImage: bitmap,
            // CLR_NONE: per-pixel alpha, no colour key.
            crColorKey: COLORREF(0xFFFF_FFFF),
        };
        // SAFETY: `image` and `data` are live for the call. On success the helper owns the
        // bitmap; on failure it is still ours, so it is deleted here.
        match unsafe { helper.InitializeFromBitmap(&image, data) } {
            Ok(()) => true,
            Err(error) => {
                tracing::debug!(%error, "drag out: image refused");
                // SAFETY: the helper did not take the bitmap; nobody else holds it.
                let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
                false
            }
        }
    }

    pub(super) fn drag_out(hwnd: isize, ids: &ItemIds, picture: Option<&Picture>) -> DragOutcome {
        ensure_com();
        let Some(_ole) = OleGuard::new() else {
            return DragOutcome::Cancelled;
        };
        let started = std::time::Instant::now();
        let Some(data) = data_object_for(ids) else {
            return DragOutcome::Cancelled;
        };
        let built = started.elapsed();
        let imaged = picture.is_some_and(|picture| set_drag_image(&data, picture));
        tracing::debug!(
            items = ids.0.len(),
            imaged,
            took = ?started.elapsed(),
            ?built,
            "drag out: data object"
        );
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        // SAFETY: `data` is a live data object and OLE is initialised on this thread; a null drop
        // source selects the shell's default. The call runs the modal loop and returns the effect.
        let result =
            unsafe { SHDoDragDrop(Some(hwnd_of(hwnd)), &data, None::<&IDropSource>, allowed) };
        tracing::debug!(?result, "drag out: loop ended");
        match result {
            Ok(effect) if effect.0 & 7 != 0 => outcome_from_effect(effect.0),
            // An optimised move (Explorer on the same volume) moves the files itself and ends
            // the loop with no effect; the move is reported on the data object (x8 A3b).
            Ok(_) => outcome_from_effect(stored_effect(&data)),
            Err(_) => DragOutcome::Cancelled,
        }
    }

    /// The drag of staged rows (x9 D1): an empty shell data object holds the drag image and our
    /// CF_HDROP (the predicted paths, then the real ones once the copy has ended), and our drop
    /// source holds the drop until then. Copy only: the source volume is only read, and the
    /// target's "Move" would read as moving off the disk. A drag that ends with no drop throws
    /// the stage folder away.
    pub(super) fn drag_out_staged(
        hwnd: isize,
        predicted: &[PathBuf],
        staging: &std::sync::Arc<crate::state::drag_stage::Staging>,
        picture: Option<&Picture>,
    ) -> (DragOutcome, Option<String>) {
        use crate::platform::drop_data::{Handover, StagedSource, set_hdrop, staged_hdrop};
        ensure_com();
        let Some(_ole) = OleGuard::new() else {
            staging.discard();
            return (DragOutcome::Cancelled, None);
        };
        // SAFETY: no folder and no items: the shell makes an empty data object, a store for
        // the formats set on it. OLE is initialised on this thread.
        let inner = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>) };
        let Ok(inner) = inner else {
            staging.discard();
            return (DragOutcome::Cancelled, None);
        };
        let handover = std::sync::Arc::new(Handover::new(std::sync::Arc::clone(staging)));
        let data: IDataObject = staged_hdrop(inner, std::sync::Arc::clone(&handover));
        if let Err(error) = set_hdrop(&data, predicted) {
            tracing::debug!(%error, "drag out: file list refused");
            staging.discard();
            return (DragOutcome::Cancelled, None);
        }
        let imaged = picture.is_some_and(|picture| set_drag_image(&data, picture));
        let source: IDropSource = StagedSource {
            handover: std::sync::Arc::clone(&handover),
        }
        .into();
        tracing::debug!(
            items = predicted.len(),
            imaged,
            "drag out: staged data object"
        );
        // SAFETY: `data` and `source` are live COM objects and OLE is initialised on this
        // thread. The call runs the modal loop and returns the effect.
        let result = unsafe { SHDoDragDrop(Some(hwnd_of(hwnd)), &data, &source, DROPEFFECT_COPY) };
        tracing::debug!(?result, "drag out: staged loop ended");
        let outcome = match result {
            Ok(effect) if effect.0 & 7 != 0 => outcome_from_effect(effect.0),
            Ok(_) => outcome_from_effect(stored_effect(&data)),
            Err(_) => DragOutcome::Cancelled,
        };
        if outcome == DragOutcome::Cancelled {
            staging.discard();
        }
        (outcome, handover.take_notice())
    }

    /// The drag of rows as virtual files (Y1 T1 slice 3): the target pulls their bytes from the
    /// engine, so no stage is made. Copy only, as for a stage. The shell's default drop source
    /// serves: there is nothing to hold at the release. The data object outlives this call
    /// while an asynchronous target (Explorer) still pulls.
    pub(super) fn drag_out_virtual(
        hwnd: isize,
        files: crate::platform::virtual_files::Virtuals,
        plan: std::sync::Arc<crate::platform::virtual_files::ole::Plan>,
        predicted: &[PathBuf],
        picture: Option<&Picture>,
    ) -> (DragOutcome, Option<String>) {
        use crate::platform::drag_virtual::virtual_drag;
        use crate::platform::drop_data::cursor_over_own_window;
        ensure_com();
        let Some(_ole) = OleGuard::new() else {
            return (DragOutcome::Cancelled, None);
        };
        // SAFETY: no folder and no items: the shell makes an empty data object, a store for the
        // formats set on it (the drag image, the target's effect). OLE is initialised here.
        let Ok(inner) = (unsafe { SHCreateDataObject(None, None, None::<&IDataObject>) }) else {
            return (DragOutcome::Cancelled, None);
        };
        let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let Some(data) = virtual_drag(
            inner,
            files,
            plan,
            predicted.to_vec(),
            std::sync::Arc::clone(&running),
            Box::new(cursor_over_own_window),
        ) else {
            return (DragOutcome::Cancelled, None);
        };
        let imaged = picture.is_some_and(|picture| set_drag_image(&data, picture));
        tracing::debug!(
            items = predicted.len(),
            imaged,
            "drag out: virtual data object"
        );
        // SAFETY: `data` is a live data object and OLE is initialised on this thread; a null
        // drop source selects the shell's default. The call runs the modal loop.
        let result = unsafe {
            SHDoDragDrop(
                Some(hwnd_of(hwnd)),
                &data,
                None::<&IDropSource>,
                DROPEFFECT_COPY,
            )
        };
        running.store(false, std::sync::atomic::Ordering::Release);
        tracing::debug!(?result, "drag out: virtual loop ended");
        let outcome = match result {
            Ok(effect) if effect.0 & 7 != 0 => outcome_from_effect(effect.0),
            Ok(_) => outcome_from_effect(stored_effect(&data)),
            Err(_) => DragOutcome::Cancelled,
        };
        (outcome, None)
    }

    /// The effect a target stored on `data` once the loop ended: "Logical Performed DropEffect"
    /// when it is set to an effect, else "Performed DropEffect", else none (0).
    fn stored_effect(data: &IDataObject) -> u32 {
        let logical = effect_in_format(data, CFSTR_LOGICALPERFORMEDDROPEFFECT).unwrap_or(0);
        if logical & 7 != 0 {
            return logical;
        }
        effect_in_format(data, CFSTR_PERFORMEDDROPEFFECT).unwrap_or(0)
    }

    /// The DWORD stored on `data` under the clipboard format `name`, if there is one. The block
    /// is the target's, possibly another process's: only one of at least 4 bytes is read.
    fn effect_in_format(data: &IDataObject, name: PCWSTR) -> Option<u32> {
        // SAFETY: `name` is one of the shell's constant, NUL-terminated format names.
        let format = unsafe { RegisterClipboardFormatW(name) };
        let format = u16::try_from(format).ok().filter(|format| *format != 0)?;
        let etc = FORMATETC {
            cfFormat: format,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        // SAFETY: `data` is a live data object and `etc` lives for the call.
        let mut medium = unsafe { data.GetData(&etc) }.ok()?;
        let value = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            // SAFETY: the medium holds an HGLOBAL (its tymed says so). The read happens only
            // under a successful lock, of a block `GlobalSize` reports at least 4 bytes long,
            // unaligned; the lock is matched by one unlock.
            unsafe {
                let block = medium.u.hGlobal;
                let bytes = GlobalLock(block);
                if bytes.is_null() {
                    None
                } else {
                    let value =
                        (GlobalSize(block) >= 4).then(|| bytes.cast::<u32>().read_unaligned());
                    let _ = GlobalUnlock(block);
                    value
                }
            }
        } else {
            None
        };
        // SAFETY: `medium` came from `GetData` above and is released exactly once.
        unsafe { ReleaseStgMedium(&mut medium) };
        value
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

        /// The file list a drop target reads from the data object.
        fn dropped_files(data: &IDataObject) -> Vec<PathBuf> {
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            // SAFETY: test-only reads of a live data object; the medium is released below.
            unsafe {
                let mut medium = data.GetData(&format).expect("CF_HDROP");
                let drop = HDROP(medium.u.hGlobal.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                let mut files = Vec::new();
                for index in 0..count {
                    let mut name = [0u16; 1024];
                    let len = DragQueryFileW(drop, index, Some(&mut name)) as usize;
                    files.push(PathBuf::from(OsString::from_wide(&name[..len])));
                }
                ReleaseStgMedium(&mut medium);
                files
            }
        }

        /// A2b: item IDs made on a COM worker thread, for files in two folders, give a data
        /// object whose file list names every file in order; one missing file fails the lot.
        #[test]
        fn a_drag_of_many_files_from_two_folders_lists_them_all() {
            let root =
                std::env::temp_dir().join(format!("da-drag-out-test-{}", std::process::id()));
            let mut paths = Vec::new();
            for folder in ["a", "b"] {
                let dir = root.join(folder);
                std::fs::create_dir_all(&dir).unwrap();
                for n in 0..150 {
                    let path = dir.join(format!("f{n}.txt"));
                    std::fs::write(&path, b"x").unwrap();
                    paths.push(path);
                }
            }
            let ids = crate::platform::com_thread::run(|| item_ids(&paths)).expect("item ids");
            ensure_com();
            let data = data_object_for(&ids).expect("data object");
            assert_eq!(dropped_files(&data), paths);

            paths.push(root.join("a").join("gone.txt"));
            assert!(crate::platform::com_thread::run(|| item_ids(&paths)).is_none());
            let _ = std::fs::remove_dir_all(&root);
        }

        /// A2c: GPUI's `DragEnter` reads CF_HDROP as `*(hGlobal as *mut HDROP)`. On the shell's
        /// own fixed block that read crashed the app (a drop on a second Disk Atlas window); the
        /// data object now hands out a movable block, where the read finds the file list.
        #[test]
        fn our_own_window_reads_the_drag_out_file_list_the_way_gpui_does() {
            let root =
                std::env::temp_dir().join(format!("da-drag-own-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let paths: Vec<PathBuf> = (0..3)
                .map(|n| {
                    let path = root.join(format!("g{n}.txt"));
                    std::fs::write(&path, b"x").unwrap();
                    path
                })
                .collect();
            let ids = crate::platform::com_thread::run(|| item_ids(&paths)).expect("item ids");
            ensure_com();
            let data = data_object_for(&ids).expect("data object");
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            // SAFETY: test-only; the medium is released below. The deref is GPUI's own read
            // (`window.rs` `DragEnter`), valid only on a movable block, which is the point.
            let seen = unsafe {
                let mut medium = data.GetData(&format).expect("CF_HDROP");
                let hdrop = *(medium.u.hGlobal.0 as *mut HDROP);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                let mut files = Vec::new();
                for index in 0..count {
                    let mut name = [0u16; 1024];
                    let len = DragQueryFileW(hdrop, index, Some(&mut name)) as usize;
                    files.push(PathBuf::from(OsString::from_wide(&name[..len])));
                }
                ReleaseStgMedium(&mut medium);
                files
            };
            assert_eq!(seen, paths);
            // A normal target (GlobalLock on the handle) still reads the same list.
            assert_eq!(dropped_files(&data), paths);
            let _ = std::fs::remove_dir_all(&root);
        }

        /// x9 D1: the staged drag's empty shell data object keeps the file list set on it, a
        /// second list replaces the first (predicted, then real), and both readers see it, GPUI's
        /// pointer read included. The paths need not exist.
        #[test]
        fn a_staged_drag_hands_out_the_file_list_set_on_it() {
            use crate::platform::drop_data::{movable_hdrop, set_hdrop};
            ensure_com();
            // SAFETY: test-only; an empty shell data object.
            let inner = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>) }
                .expect("empty data object");
            let data = movable_hdrop(inner);
            let first = vec![PathBuf::from(r"C:\stage\a.txt")];
            set_hdrop(&data, &first).expect("first list");
            assert_eq!(dropped_files(&data), first);
            let real = vec![
                PathBuf::from(r"C:\stage\a.txt"),
                PathBuf::from(r"C:\stage\._a.txt"),
                PathBuf::from(r"C:\stage\Folder"),
            ];
            set_hdrop(&data, &real).expect("real list");
            assert_eq!(dropped_files(&data), real);
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            // SAFETY: test-only, as in the test above: GPUI's own read on a movable block.
            let count = unsafe {
                let mut medium = data.GetData(&format).expect("CF_HDROP");
                let hdrop = *(medium.u.hGlobal.0 as *mut HDROP);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                ReleaseStgMedium(&mut medium);
                count
            };
            assert_eq!(count, 3);
        }

        /// x9 A1: a drop of staged rows is handed over at the release, whatever the copy's
        /// state. Before it the data object gives the predicted list; after it, a request for
        /// the files waits (on the target's call) for the copy and gets the real list.
        #[test]
        fn a_staged_drop_is_not_held_at_the_release_and_the_request_waits_for_the_files() {
            use crate::platform::drop_data::{Handover, StagedSource, set_hdrop, staged_hdrop};
            use crate::state::drag_stage::{Staged, Staging};
            use std::time::{Duration, Instant};
            use windows::Win32::Foundation::DRAGDROP_S_DROP;
            use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
            ensure_com();
            let staging = Staging::pending(PathBuf::from(r"C:\stage"));
            let handover = std::sync::Arc::new(Handover::new(std::sync::Arc::clone(&staging)));
            // SAFETY: test-only; an empty shell data object.
            let inner = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>) }
                .expect("empty data object");
            let data = staged_hdrop(inner, std::sync::Arc::clone(&handover));
            let predicted = vec![PathBuf::from(r"C:\stage.txt")];
            set_hdrop(&data, &predicted).expect("predicted list");
            assert_eq!(dropped_files(&data), predicted);
            let source: IDropSource = StagedSource {
                handover: std::sync::Arc::clone(&handover),
            }
            .into();
            let started = Instant::now();
            // SAFETY: test-only; a plain call on a live drop source.
            let verdict = unsafe { source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)) };
            assert_eq!(verdict, DRAGDROP_S_DROP);
            assert!(
                started.elapsed() < Duration::from_millis(50),
                "{:?}",
                started.elapsed()
            );
            let real = vec![
                PathBuf::from(r"C:\stage.txt"),
                PathBuf::from(r"C:\stage\._a.txt"),
            ];
            let finisher = {
                let staging = std::sync::Arc::clone(&staging);
                let real = real.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    staging.finish(Ok(Staged {
                        paths: real,
                        failed: 2,
                    }));
                })
            };
            let asked = Instant::now();
            assert_eq!(dropped_files(&data), real);
            assert!(
                asked.elapsed() >= Duration::from_millis(250),
                "{:?}",
                asked.elapsed()
            );
            finisher.join().expect("finisher");
            assert_eq!(
                handover.take_notice().as_deref(),
                Some("2 items could not be read and were left out.")
            );
        }

        /// Stores `bytes` on `data` under the format `name`, the way a drop target does.
        fn store(data: &IDataObject, name: PCWSTR, bytes: &[u8]) {
            use windows::Win32::System::Com::{STGMEDIUM, STGMEDIUM_0};
            use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
            // SAFETY: test-only; a fresh block of `bytes.len()` bytes is filled under its lock,
            // and `SetData` with release takes it over.
            unsafe {
                let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).expect("block");
                let to = GlobalLock(block);
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
                let _ = GlobalUnlock(block);
                let format = FORMATETC {
                    cfFormat: RegisterClipboardFormatW(name) as u16,
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                };
                let medium = STGMEDIUM {
                    tymed: TYMED_HGLOBAL.0 as u32,
                    u: STGMEDIUM_0 { hGlobal: block },
                    pUnkForRelease: std::mem::ManuallyDrop::new(None),
                };
                data.SetData(&format, &medium, true).expect("SetData");
            }
        }

        /// A3b: Explorer's optimised move (same volume) moves the files itself, ends the loop
        /// with no effect, and stores "performed: none, logical: move" on the data object. That
        /// reads as Moved, so the source folder lists again; with nothing stored it stays
        /// Cancelled.
        #[test]
        fn an_optimised_move_into_explorer_counts_as_moved() {
            let root =
                std::env::temp_dir().join(format!("da-drag-move-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let path = root.join("m.txt");
            std::fs::write(&path, b"x").unwrap();
            let paths = vec![path];
            let ids = crate::platform::com_thread::run(|| item_ids(&paths)).expect("item ids");
            ensure_com();
            let data = data_object_for(&ids).expect("data object");
            assert_eq!(
                outcome_from_effect(stored_effect(&data)),
                DragOutcome::Cancelled
            );

            store(&data, CFSTR_PERFORMEDDROPEFFECT, &0u32.to_le_bytes());
            store(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT, &2u32.to_le_bytes());
            assert_eq!(
                outcome_from_effect(stored_effect(&data)),
                DragOutcome::Moved
            );
            let _ = std::fs::remove_dir_all(&root);
        }

        /// A3: the shell takes our painted ghost as the drag image of the wrapped data object
        /// (its `SetData` reaches the shell's object), and refuses nothing it should keep; a
        /// picture whose bytes do not match its size is not handed over.
        #[test]
        fn the_shell_takes_our_ghost_as_the_drag_image() {
            let root =
                std::env::temp_dir().join(format!("da-drag-image-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let path = root.join("a.txt");
            std::fs::write(&path, b"x").unwrap();
            let paths = vec![path];
            let ids = crate::platform::com_thread::run(|| item_ids(&paths)).expect("item ids");
            ensure_com();
            let _ole = OleGuard::new().expect("ole");
            let data = data_object_for(&ids).expect("data object");
            let mut picture = Picture {
                width: 40,
                height: 20,
                bgra: vec![200; 40 * 20 * 4],
                pointer: (2, 10),
            };
            assert!(set_drag_image(&data, &picture));
            assert_eq!(dropped_files(&data), paths);
            picture.bgra.pop();
            assert!(!set_drag_image(&data, &picture));
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_type_icon_grows_to_the_edge_but_not_without_bound() {
        let square = |side| image::RgbaImage::new(side, side);
        assert_eq!(fill_edge(square(48), 96).dimensions(), (96, 96));
        assert_eq!(fill_edge(square(256), 96).dimensions(), (96, 96));
        assert_eq!(fill_edge(square(16), 256).dimensions(), (48, 48));
        assert_eq!(fill_edge(square(0), 96).dimensions(), (0, 0));
    }

    #[test]
    fn decode_dims_and_cap() {
        assert_eq!(decode_dims(3000, 1000, 300), Some((300, 100)));
        assert_eq!(decode_dims(100, 50, 300), Some((100, 50)));
        assert_eq!(decode_dims(10000, 1, 100), Some((100, 1)));
        assert_eq!(decode_dims(0, 5, 100), None);
        assert!(within_input_cap(MAX_DECODE_INPUT));
        assert!(!within_input_cap(MAX_DECODE_INPUT + 1));
    }

    #[cfg(windows)]
    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 200, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[cfg(windows)]
    #[test]
    fn decode_image_bytes_and_path() {
        let png = png_bytes(40, 20);
        let img = decode_image(ImageSource::Bytes(&png), 256).expect("bytes decode");
        assert_eq!((img.width(), img.height()), (40, 20));
        assert_eq!(img.get_pixel(5, 5).0, [10, 200, 30, 255]);
        let path =
            std::env::temp_dir().join(format!("disk-atlas-decode-{}.png", std::process::id()));
        std::fs::write(&path, &png).unwrap();
        let from_path = decode_image(ImageSource::Path(&path), 256);
        let _ = std::fs::remove_file(&path);
        let from_path = from_path.expect("path decode");
        assert_eq!((from_path.width(), from_path.height()), (40, 20));
    }

    #[cfg(windows)]
    #[test]
    fn decode_image_scales_and_rejects_garbage() {
        let img = decode_image(ImageSource::Bytes(&png_bytes(3000, 1000)), 300).expect("decode");
        assert_eq!((img.width(), img.height()), (300, 100));
        assert!(decode_image(ImageSource::Bytes(b"not an image at all"), 300).is_none());
        assert!(decode_image(ImageSource::Bytes(&[]), 300).is_none());
        assert!(decode_image(ImageSource::Path(Path::new("C:/no/such/file.heic")), 300).is_none());
    }

    #[test]
    fn file_uri_encodes() {
        assert_eq!(file_uri("/home/a b/c.png"), "file:///home/a%20b/c.png");
        assert_eq!(file_uri("/x/#1?.png"), "file:///x/%231%3F.png");
        assert_eq!(file_uri("/x/\u{e9}.png"), "file:///x/%C3%A9.png");
        assert_eq!(file_uri("/a-b_c.d~e"), "file:///a-b_c.d~e");
    }

    #[test]
    fn checked_paths_rejects_bad_input() {
        let here = std::env::current_dir().expect("cwd");
        assert!(checked_paths(std::slice::from_ref(&here), 4).is_some());
        assert!(checked_paths(&[], 4).is_none());
        assert!(checked_paths(&[PathBuf::from("relative/x")], 4).is_none());
        assert!(checked_paths(&[here.join("no-such-file-xyz")], 4).is_none());
        assert!(checked_paths(&[here.clone(), here.clone()], 1).is_none());
        let mixed = vec![here.clone(), here.join("no-such-file-xyz")];
        assert!(checked_paths(&mixed, 4).is_none());
    }

    #[test]
    fn drop_effect_maps_to_outcome() {
        assert_eq!(outcome_from_effect(1), DragOutcome::Copied);
        assert_eq!(outcome_from_effect(2), DragOutcome::Moved);
        assert_eq!(outcome_from_effect(4), DragOutcome::Linked);
        assert_eq!(outcome_from_effect(0), DragOutcome::Cancelled);
        assert_eq!(outcome_from_effect(0x8000_0000), DragOutcome::Cancelled);
    }

    #[test]
    fn parse_resource_cases() {
        assert_eq!(
            parse_resource(r"C:\x.dll,-12"),
            Some((PathBuf::from(r"C:\x.dll"), -12))
        );
        assert_eq!(
            parse_resource(r#" "C:\a b\x.dll" , 3 "#),
            Some((PathBuf::from(r"C:\a b\x.dll"), 3))
        );
        assert_eq!(parse_resource(r"C:\plain.png"), None);
        // Hostile input.
        assert_eq!(parse_resource(""), None);
        assert_eq!(parse_resource(","), None);
        assert_eq!(parse_resource(",x"), None);
        assert_eq!(parse_resource(",5"), None);
        assert_eq!(parse_resource(r"C:\x.dll,99999999999999"), None);
        assert_eq!(parse_resource(r#""C:\x.dll,1"#), None);
        assert_eq!(parse_resource(r#"C:\x.dll",1"#), None);
        assert_eq!(parse_resource("a\0b,1"), None);
    }

    #[test]
    fn parse_resource_expands_environment() {
        let path = std::env::var("PATH").unwrap_or_default();
        if !path.is_empty() && !path.contains('%') {
            let (got, index) = parse_resource("%PATH%,7").expect("parses");
            assert_eq!(got, PathBuf::from(path));
            assert_eq!(index, 7);
        }
        assert_eq!(expand_env("%NO_SUCH_VAR_XYZ%"), "%NO_SUCH_VAR_XYZ%");
        assert_eq!(expand_env("50%"), "50%");
    }

    #[test]
    fn premultiplied_bgra_to_rgba() {
        // Half-transparent red, premultiplied: R=64 A=128 becomes R about 127.
        let img = bgra_premultiplied_to_rgba(&[0, 0, 64, 128, 1, 2, 3, 255], 2, 1).expect("ok");
        assert_eq!(img.get_pixel(0, 0).0, [128, 0, 0, 128]);
        assert_eq!(img.get_pixel(1, 0).0, [3, 2, 1, 255]);
        // No alpha anywhere: opaque.
        let img = bgra_premultiplied_to_rgba(&[10, 20, 30, 0, 40, 50, 60, 0], 2, 1).expect("ok");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        // A fully transparent pixel among visible ones stays transparent.
        let img = bgra_premultiplied_to_rgba(&[9, 9, 9, 0, 0, 0, 0, 255], 2, 1).expect("ok");
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        // Short, long and out-of-range inputs.
        assert!(bgra_premultiplied_to_rgba(&[0; 7], 2, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[0; 12], 2, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[], 0, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[], 5000, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[], -1, 1).is_none());
    }

    #[test]
    fn an_icon_in_a_corner_of_a_big_canvas_does_not_fill_it() {
        let mut corner = image::RgbaImage::new(256, 256);
        for y in 0..16 {
            for x in 0..16 {
                corner.put_pixel(x, y, image::Rgba([10, 20, 30, 255]));
            }
        }
        assert!(!fills_canvas(&corner));
        let mut full = image::RgbaImage::new(256, 256);
        for y in 20..236 {
            full.put_pixel(128, y, image::Rgba([10, 20, 30, 255]));
        }
        assert!(fills_canvas(&full));
        assert!(!fills_canvas(&image::RgbaImage::new(64, 64)));
    }

    #[test]
    fn fit_keeps_aspect() {
        let small = fit(image::RgbaImage::new(200, 100), 50);
        assert_eq!((small.width(), small.height()), (50, 25));
        let same = fit(image::RgbaImage::new(10, 10), 50);
        assert_eq!((same.width(), same.height()), (10, 10));
    }

    #[cfg(windows)]
    #[test]
    fn live_shell_calls() {
        let downloads = known_folder("shell:Downloads").expect("Downloads known");
        assert!(downloads.is_dir(), "{downloads:?}");
        assert!(known_folder("shell:NoSuchFolderXyz").is_none());
        assert!(known_folder("{00000000-0000-0000-0000-000000000000}").is_none());

        let dir = std::env::temp_dir().join(format!("disk-atlas-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let png = dir.join("t.png");
        image::RgbaImage::from_pixel(300, 150, image::Rgba([200, 30, 30, 255]))
            .save(&png)
            .expect("write png");
        // The shell may have no thumbnail in a bare test environment; then only "no panic".
        if let Some(thumb) = thumbnail(&png, 64) {
            assert!(thumb.width().max(thumb.height()) <= 64);
        }
        assert!(thumbnail(&dir.join("missing.png"), 64).is_none());
        let _ = icon(r"%SystemRoot%\System32\shell32.dll,3", 32);
        let _ = quick_access();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Y5 S3: the first icon requests of many types, made together by the thumbnail workers, must
    /// all be answered (they were not: `SHGetFileInfoW` returned 0 for most of them).
    #[cfg(windows)]
    #[test]
    fn extension_icons_asked_together_are_all_answered() {
        let types = [
            "zip", "jar", "rar", "dll", "txt", "bat", "json", "xml", "md", "ps1",
        ];
        let answers: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = types
                .iter()
                .map(|ext| scope.spawn(move || (*ext, extension_icon(ext, 64).is_some())))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("no panic"))
                .collect()
        });
        let missing: Vec<_> = answers
            .iter()
            .filter(|(_, ok)| !ok)
            .map(|(e, _)| *e)
            .collect();
        assert!(missing.is_empty(), "no icon for {missing:?}");
    }

    /// What the shell gives on this machine. `cargo test -p disk-atlas shell_live_report -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore]
    #[allow(clippy::print_stderr)]
    fn shell_live_report() {
        for place in quick_access() {
            eprintln!(
                "quick access: {} = {} icon={}",
                place.name,
                place.path.display(),
                place.icon.is_some()
            );
        }
        eprintln!("downloads: {:?}", known_folder("shell:Downloads"));
        eprintln!(
            "documents guid: {:?}",
            known_folder("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}")
        );
        let dims = |i: Option<image::RgbaImage>| i.map(|i| (i.width(), i.height()));
        eprintln!(
            "icon shell32,3: {:?}",
            dims(icon(r"%SystemRoot%\System32\shell32.dll,3", 32))
        );
        eprintln!(
            "icon file: {:?}",
            dims(icon(r"C:\Windows\explorer.exe", 48))
        );
        let png = std::env::temp_dir().join("disk-atlas-shell-live.png");
        let _ = image::RgbaImage::from_pixel(640, 320, image::Rgba([200, 30, 30, 255])).save(&png);
        eprintln!("thumbnail png: {:?}", dims(thumbnail(&png, 128)));
    }
}
