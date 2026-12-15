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

//! The app's side of the 3D helper (Y5 S2): a [`Session`] owns one helper process, starts it on
//! first use, sends it the model and asks it for frames.
//!
//! Nothing here can hang or crash the app because of the card: every wait on the helper has a
//! deadline enforced by a watchdog thread that kills the process when it passes, a helper that
//! dies or reports a lost device is replaced once by one that uses only the software adapter, and
//! a second failure leaves the session *stopped*: [`ViewError::Stopped`], which the viewer shows
//! as "Preview stopped" with a way to try again.

use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use disk_atlas_lib::model::Mesh;

use super::lod::{self, COARSE_TRIS, DETAIL_TRIS, STILL_TRIS, WIRE_FULL_TRIS};
use super::shm::Frames;
use super::wire::{self, FailKind, RenderRequest, Reply, Request};
use super::{Camera, Textures};

/// How long a helper may take to start and say hello (the first use also builds the pipelines).
const HELLO_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a model may take to reach the card.
const SCENE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long one frame may take, past the helper's own wait on the card.
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// A frame slower than this on the card (milliseconds) counts as slow.
pub const SLOW_FRAME_MS: f32 = 60.0;
/// The frame file grows in steps of this many bytes, so a window being resized reuses it.
const FRAME_STEP: usize = 8 << 20;

/// Why a frame could not be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewError {
    /// The helper stopped (crashed, hung or lost the device) and its replacement did too.
    Stopped(String),
    /// This model cannot be shown on this computer (no graphics driver, too large).
    Unavailable(String),
}

impl std::fmt::Display for ViewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped(why) | Self::Unavailable(why) => f.write_str(why),
        }
    }
}

/// A model prepared for the helper: its levels of detail and pictures.
pub struct Prepared {
    levels: Vec<Arc<Mesh>>,
    textures: Textures,
    /// Triangles of the most detailed level.
    detail_tris: usize,
}

impl Prepared {
    /// The levels the viewer draws: the detailed one within [`DETAIL_TRIS`] and, when that is
    /// still large, a coarse one within [`COARSE_TRIS`] for the moving camera and wireframe.
    /// CPU work (simplification): call from the background executor.
    pub fn viewer(mesh: &Arc<Mesh>, textures: &Textures) -> Self {
        let detail = lod::simplified(mesh, DETAIL_TRIS).map_or_else(|| Arc::clone(mesh), Arc::new);
        let mut levels = vec![Arc::clone(&detail)];
        if let Some(coarse) = lod::simplified(&detail, COARSE_TRIS) {
            levels.push(Arc::new(coarse));
        }
        Self {
            detail_tris: lod::triangles(&detail),
            levels,
            textures: Arc::clone(textures),
        }
    }

    /// One level within [`STILL_TRIS`], for a thumbnail.
    pub fn still(mesh: &Arc<Mesh>, textures: &Textures) -> Self {
        let level = lod::simplified(mesh, STILL_TRIS).map_or_else(|| Arc::clone(mesh), Arc::new);
        Self {
            detail_tris: lod::triangles(&level),
            levels: vec![level],
            textures: Arc::clone(textures),
        }
    }

    /// The level to ask for: the coarse one while the camera moves (and for a big wireframe),
    /// else the detailed one. `degraded` forces the coarse one after slow frames.
    pub fn level(&self, moving: bool, wireframe: bool, degraded: bool) -> u32 {
        let has_coarse = self.levels.len() > 1;
        let coarse =
            has_coarse && (moving || degraded || (wireframe && self.detail_tris > WIRE_FULL_TRIS));
        u32::from(coarse)
    }
}

/// What a frame is drawn with.
pub struct FrameParams {
    /// The level from [`Prepared::level`].
    pub level: u32,
    /// The camera.
    pub camera: Camera,
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Lines instead of triangles.
    pub wireframe: bool,
    /// The theme colour.
    pub color: [f32; 3],
}

/// A finished frame.
pub struct Frame {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// BGRA, premultiplied.
    pub bgra: Vec<u8>,
    /// Milliseconds the card took.
    pub gpu_ms: f32,
}

/// A started helper process and the means to bound each wait on it.
struct Helper {
    child: Arc<Mutex<Child>>,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
    watch: Arc<Watch>,
}

/// The watchdog of one helper: kills it when a deadline passes (or when it idles too long).
struct Watch {
    state: Mutex<WatchState>,
    wake: Condvar,
    closed: AtomicBool,
}

struct WatchState {
    deadline: Option<Instant>,
    last_used: Instant,
    idle: Option<Duration>,
}

impl Watch {
    fn arm(&self, within: Duration) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.deadline = Some(Instant::now() + within);
        self.wake.notify_all();
    }

    fn disarm(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.deadline = None;
        state.last_used = Instant::now();
        self.wake.notify_all();
    }

    fn run(&self, child: &Mutex<Child>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !self.closed.load(Ordering::SeqCst) {
            let now = Instant::now();
            let due = match (state.deadline, state.idle) {
                (Some(deadline), _) => Some(deadline),
                (None, Some(idle)) => Some(state.last_used + idle),
                (None, None) => None,
            };
            match due {
                Some(at) if at <= now => {
                    // A deadline passed, or the helper idled out: end it. A request in flight
                    // sees its pipe close and fails; an idle one is replaced on the next use.
                    child
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .kill()
                        .ok();
                    state.deadline = None;
                    state.idle = None;
                }
                Some(at) => {
                    state = self
                        .wake
                        .wait_timeout(state, at - now)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                None => {
                    state = self
                        .wake
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
        }
    }
}

impl Helper {
    /// Starts the helper and waits for its hello. `idle` ends a helper nobody uses.
    fn start(software: bool, idle: Option<Duration>) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| format!("no program path: {e}"))?;
        let mut command = Command::new(exe);
        command
            .arg(super::helper::FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if software {
            command.arg(super::helper::SOFTWARE_FLAG);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window for the helper.
            command.creation_flags(0x0800_0000);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("the 3D helper did not start: {e}"))?;
        crate::media::job::adopt(&child);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            child.kill().ok();
            return Err("the 3D helper has no pipes".into());
        };
        let child = Arc::new(Mutex::new(child));
        let watch = Arc::new(Watch {
            state: Mutex::new(WatchState {
                deadline: None,
                last_used: Instant::now(),
                idle,
            }),
            wake: Condvar::new(),
            closed: AtomicBool::new(false),
        });
        {
            let (child, watch) = (Arc::clone(&child), Arc::clone(&watch));
            std::thread::Builder::new()
                .name("model-helper-watch".into())
                .spawn(move || watch.run(&child))
                .map_err(|e| format!("no watchdog thread: {e}"))?;
        }
        let mut helper = Self {
            child,
            input: BufWriter::new(stdin),
            output: BufReader::new(stdout),
            watch,
        };
        match helper.reply(HELLO_TIMEOUT)? {
            Reply::Hello { version } if version == wire::VERSION => Ok(helper),
            _ => Err("the 3D helper speaks another version".into()),
        }
    }

    /// Whether the process is no longer running (it crashed, or the watchdog ended it).
    fn is_dead(&mut self) -> bool {
        self.child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_wait()
            .map_or(true, |status| status.is_some())
    }

    /// Reads one reply within `within`; the watchdog kills the process if it is late, which
    /// closes the pipe and ends this read.
    fn reply(&mut self, within: Duration) -> Result<Reply, String> {
        self.watch.arm(within);
        let read = Reply::read(&mut self.output);
        self.watch.disarm();
        read.map_err(|e| format!("the 3D helper stopped ({e})"))
    }

    /// Sends `request`, then reads the reply within `within` (the write is under the same
    /// deadline: a helper that stopped reading cannot block it for long).
    fn ask(&mut self, request: &Request, within: Duration) -> Result<Reply, String> {
        self.watch.arm(within);
        let sent = request.write(&mut self.input);
        if let Err(error) = sent {
            self.watch.disarm();
            return Err(format!("the 3D helper stopped ({error})"));
        }
        let read = Reply::read(&mut self.output);
        self.watch.disarm();
        read.map_err(|e| format!("the 3D helper stopped ({e})"))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.watch.closed.store(true, Ordering::SeqCst);
        self.watch.wake.notify_all();
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        child.kill().ok();
        child.wait().ok();
    }
}

/// The helper, the model on it and the frame file, behind one lock.
struct Link {
    helper: Option<Helper>,
    /// The model on the helper's card is this one (by address of its first level).
    uploaded: Option<usize>,
    frames: Option<Frames>,
    software: bool,
    /// Why the session stopped, and when.
    stopped: Option<(String, Instant)>,
}

/// One user of the helper: a viewer, or the thumbnail pipeline.
pub struct Session {
    link: Mutex<Link>,
    idle: Option<Duration>,
    /// A stopped session starts again after this long (thumbnails); `None`: only on `retry`.
    auto_retry: Option<Duration>,
}

static FRAME_SEQ: AtomicU64 = AtomicU64::new(0);

fn frame_dir() -> PathBuf {
    std::env::temp_dir().join("disk-atlas-3d")
}

/// Removes frame files of earlier runs (the helper of a crashed app never removed its file).
fn sweep_stale() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Ok(entries) = std::fs::read_dir(frame_dir()) else {
            return;
        };
        let day = Duration::from_secs(24 * 3600);
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > day);
            if old {
                std::fs::remove_file(entry.path()).ok();
            }
        }
    });
}

impl Session {
    /// A session for one viewer: the helper lives as long as the session.
    pub fn viewer() -> Self {
        Self::new(None, None)
    }

    /// The session thumbnails share: its helper ends after 30 s of no use, and a stopped
    /// session starts again after a minute.
    pub fn thumbnails() -> Self {
        Self::new(Some(Duration::from_secs(30)), Some(Duration::from_secs(60)))
    }

    fn new(idle: Option<Duration>, auto_retry: Option<Duration>) -> Self {
        let software = std::env::var_os("DISK_ATLAS_MODEL_SOFTWARE").is_some();
        Self {
            link: Mutex::new(Link {
                helper: None,
                uploaded: None,
                frames: None,
                software,
                stopped: None,
            }),
            idle,
            auto_retry,
        }
    }

    /// Lets a stopped session try again, on the software adapter.
    pub fn retry(&self) {
        let mut link = self
            .link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        link.stopped = None;
        link.software = true;
    }

    /// Draws one frame of `prepared`. Blocking: call from the background executor.
    pub fn render(&self, prepared: &Prepared, params: &FrameParams) -> Result<Frame, ViewError> {
        let mut link = self
            .link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((why, at)) = &link.stopped {
            if self.auto_retry.is_some_and(|after| at.elapsed() > after) {
                link.stopped = None;
            } else {
                return Err(ViewError::Stopped(why.clone()));
            }
        }
        let mut last = String::new();
        // The helper of the first try; then one on the software adapter.
        for attempt in 0..2 {
            match self.try_once(&mut link, prepared, params) {
                Ok(frame) => return Ok(frame),
                Err(Attempt::Unavailable(text)) => return Err(ViewError::Unavailable(text)),
                Err(Attempt::Died(why)) => {
                    tracing::warn!(attempt, %why, "3D helper failed");
                    last = why;
                    link.helper = None;
                    link.uploaded = None;
                    link.software = true;
                }
            }
        }
        link.stopped = Some((last.clone(), Instant::now()));
        Err(ViewError::Stopped(last))
    }

    fn try_once(
        &self,
        link: &mut Link,
        prepared: &Prepared,
        params: &FrameParams,
    ) -> Result<Frame, Attempt> {
        let need = wire::check_size(params.width, params.height)
            .map_err(|e| Attempt::Unavailable(e.to_string()))?;
        if link.helper.as_mut().is_some_and(Helper::is_dead) {
            link.helper = None;
            link.uploaded = None;
        }
        if link.helper.is_none() {
            link.helper = Some(Helper::start(link.software, self.idle).map_err(Attempt::Died)?);
            link.uploaded = None;
        }
        // The frame file, sized in steps.
        if link.frames.as_ref().is_none_or(|f| f.len() < need) {
            sweep_stale();
            std::fs::create_dir_all(frame_dir()).ok();
            let size = need.div_ceil(FRAME_STEP) * FRAME_STEP;
            let path = frame_dir().join(format!(
                "frame-{}-{}",
                std::process::id(),
                FRAME_SEQ.fetch_add(1, Ordering::SeqCst)
            ));
            link.frames = Some(
                Frames::create(&path, size)
                    .map_err(|e| Attempt::Unavailable(format!("no room for the picture ({e})")))?,
            );
        }
        let key = prepared
            .levels
            .first()
            .map_or(0, |m| Arc::as_ptr(m) as usize);
        let helper = link
            .helper
            .as_mut()
            .ok_or_else(|| Attempt::Died("no helper".into()))?;
        if link.uploaded != Some(key) {
            let bytes = wire::encode_scene(&prepared.levels, &prepared.textures);
            match helper
                .ask(&Request::Scene(bytes), SCENE_TIMEOUT)
                .map_err(Attempt::Died)?
            {
                Reply::SceneReady { .. } => link.uploaded = Some(key),
                Reply::Failed { kind, text } => return Err(failure(kind, text)),
                _ => return Err(Attempt::Died("the 3D helper answered out of turn".into())),
            }
        }
        let path = link
            .frames
            .as_ref()
            .map(|f| f.path().to_string_lossy().into_owned())
            .unwrap_or_default();
        let request = Request::Render(RenderRequest {
            level: params.level,
            camera: params.camera,
            width: params.width,
            height: params.height,
            wireframe: params.wireframe,
            color: params.color,
            frame_path: path,
        });
        match helper.ask(&request, FRAME_TIMEOUT).map_err(Attempt::Died)? {
            Reply::Frame {
                width,
                height,
                gpu_ms,
            } => {
                if (width, height) != (params.width, params.height) {
                    return Err(Attempt::Died("the 3D helper sent a wrong frame".into()));
                }
                let bgra = link
                    .frames
                    .as_ref()
                    .ok_or_else(|| Attempt::Died("no frame file".into()))?
                    .copy_out(need)
                    .map_err(|e| Attempt::Died(format!("the frame file is unreadable ({e})")))?;
                Ok(Frame {
                    width,
                    height,
                    bgra,
                    gpu_ms,
                })
            }
            Reply::Failed { kind, text } => Err(failure(kind, text)),
            _ => Err(Attempt::Died("the 3D helper answered out of turn".into())),
        }
    }
}

/// How an attempt ended badly.
enum Attempt {
    /// The helper died, hung or lost the device: replace it.
    Died(String),
    /// This model cannot be drawn here: do not retry.
    Unavailable(String),
}

fn failure(kind: FailKind, text: String) -> Attempt {
    match kind {
        FailKind::Lost | FailKind::Timeout => Attempt::Died(text),
        FailKind::Other => Attempt::Unavailable(text),
    }
}

/// The one session thumbnails share.
fn thumbnail_session() -> &'static Session {
    static SESSION: std::sync::OnceLock<Session> = std::sync::OnceLock::new();
    SESSION.get_or_init(Session::thumbnails)
}

/// One still of `mesh` at the fixed three-quarter view, `width` by `height`, as straight RGBA
/// (what the thumbnail pipeline and its disk cache hold). Blocking: simplifies, then asks the
/// shared helper.
pub fn still(
    mesh: &Arc<Mesh>,
    textures: &Textures,
    width: u32,
    height: u32,
    color: [f32; 3],
) -> Result<Vec<u8>, String> {
    let prepared = Prepared::still(mesh, textures);
    let frame = thumbnail_session()
        .render(
            &prepared,
            &FrameParams {
                level: 0,
                camera: Camera::default(),
                width,
                height,
                wireframe: false,
                color,
            },
        )
        .map_err(|e| e.to_string())?;
    let mut pixels = frame.bgra;
    for pixel in pixels.as_chunks_mut::<4>().0.iter_mut() {
        pixel.swap(0, 2);
    }
    Ok(pixels)
}
