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

//! Thumbnails for the file list and the icon view (`r1-redesign.md` 1.7).
//!
//! The views say which rows are on screen ([`Thumbnails::want`]); nothing is read until the
//! scrolling has stopped for [`SETTLE`]. Pictures are decoded and shrunk on the background
//! executor, at most [`thumb_jobs`] at a time, and kept in a cache bounded by [`THUMB_CACHE`]
//! entries and [`THUMB_BYTES`] bytes, least recently used out first. A file that cannot be
//! shown (damaged, too large, not a picture after all) is remembered and not tried again.
//!
//! Pictures and custom icons are done here (R17b): a folder's `Icon\r` and a package's
//! `CFBundleIconFile`. A volume's `.VolumeIcon.icns` waits for icons in the sidebar. A custom icon that cannot be read or
//! decoded is remembered as absent and the row keeps its kind's glyph, without a message. Other
//! kinds keep their glyph; PDF, fonts and 3D models are later work on the same pipeline.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use disk_atlas_lib::fs::{FileSystem, NodeId, NodeKind, Stream};
use disk_atlas_lib::mac::bundle;
use disk_atlas_lib::mac::icns::{Icns, IconImage, MAX_ICNS};
use disk_atlas_lib::model::{self, ModelFormat};
use gpui::{Context, RenderImage, SharedString, Task};
use image::{DynamicImage, Frame, ImageFormat, ImageReader, Limits, imageops::FilterType};

use super::sources::SourceId;
use super::thumb_cache;
use crate::media::{extract, ffmpeg};
use crate::preview::media::MediaKind;
use crate::preview::{MAX_IMAGE_FILE, exif, read_prefix};
use crate::theme::motion;

/// Fewest and most pictures decoded at the same time.
pub const THUMB_JOBS_MIN: usize = 4;
pub const THUMB_JOBS_MAX: usize = 8;

/// Pictures decoded at the same time: half the logical cores, within the two bounds above.
/// Measured (1,000 1080p JPEGs, edge 128, release): 1 worker 11.7 s, 4 workers 4.3 s, 8 workers
/// 2.45 s, 12 workers 1.9 s, so four left most of a many-core machine idle. Eight 1080p decodes
/// in flight hold about 64 MB of RGBA, then shrink.
pub fn thumb_jobs() -> usize {
    static JOBS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *JOBS.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(THUMB_JOBS_MIN, usize::from);
        (cores / 2).clamp(THUMB_JOBS_MIN, THUMB_JOBS_MAX)
    })
}
/// Most thumbnails kept.
pub const THUMB_CACHE: usize = 512;
/// Most pixel bytes kept (48 MiB).
pub const THUMB_BYTES: u64 = 48 * 1024 * 1024;
/// How long the wanted set must stay unchanged before decoding starts.
pub const SETTLE: Duration = Duration::from_millis(60);
/// Pictures with more pixels than this are not thumbnailed: the decode alone would be 100 MB.
const MAX_PIXELS: u64 = 24_000_000;
/// Most memory the decoder may allocate for one picture.
const MAX_ALLOC: u64 = 160 * 1024 * 1024;

/// What a thumbnail is of: the file, the edge it was made for and the time it was modified, so a
/// changed file gets a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub source: SourceId,
    pub node: NodeId,
    /// Longest side, 64, 128 or 256.
    pub edge: u32,
    pub modified: Option<i64>,
    /// A folder tile that may show its pictures fanned (icon view, 96 px and up).
    pub fan: bool,
}

/// The bit of a [`Key::node`] that marks a search hit on the host: the hit's index id is not the
/// filesystem's, so the key is made from the file's path and the file is read by that path.
const HIT_BIT: u64 = 1 << 62;

/// The key node of the search hit at `path`: [`HIT_BIT`] and a hash of the path, apart from every
/// id the host filesystem hands out (they count up from 1, scans from 1 << 63).
pub fn hit_node(path: &std::path::Path) -> NodeId {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    NodeId(HIT_BIT | (hasher.finish() & (HIT_BIT - 1)))
}

/// The data of the file `want` is for: by its path for a search hit, else by its node.
fn open_data(want: &Want) -> Option<Arc<dyn disk_atlas_lib::io::block::BlockSource>> {
    if want.key.node.0 & (HIT_BIT | (1 << 63)) == HIT_BIT
        && let Some(path) = want.path.as_deref()
    {
        let file = disk_atlas_lib::io::file::FileSource::open(path).ok()?;
        return Some(Arc::new(file));
    }
    want.fs.open(want.key.node, Stream::Data).ok()
}

/// How long a thumbnail counts as new, for its fade in.
pub const FRESH: Duration = Duration::from_millis(400);

/// Where a thumbnail comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Origin {
    /// The file is a picture.
    #[default]
    Picture,
    /// A folder's own icon: the `icns` resource of its `Icon\r` file.
    FolderIcon,
    /// A package's icon: `CFBundleIconFile` of `Contents/Info.plist`.
    PackageIcon,
    /// The icon Windows shows for the file's type (X3 L2), or for the file itself (`.exe` and
    /// the like).
    ShellIcon,
}

/// True for a file Windows draws on its own icon, not its type's: programs and shortcuts.
pub fn own_icon(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "exe" | "lnk" | "ico" | "url" | "msc" | "scr" | "cpl"
        )
    })
}

/// True when a plain file (not a picture, not a folder) should show the shell's icon.
pub fn shell_icon_eligible(name: &str, kind: NodeKind) -> bool {
    cfg!(windows)
        && kind == NodeKind::File
        && name.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty())
}

/// One file the views want a thumbnail of.
#[derive(Clone)]
pub struct Want {
    pub key: Key,
    pub fs: Arc<dyn FileSystem>,
    pub name: SharedString,
    pub origin: Origin,
    /// Where the file is on this computer, for the disk cache and the shell. `None` inside a disk
    /// or image, and for rows that are already cached (they are not made again).
    pub path: Option<PathBuf>,
    /// The file's size, part of the disk cache's key.
    pub size: u64,
}

/// The longest side to make for a tile or glyph box `side` pixels across.
pub fn edge_for(side: f32) -> u32 {
    if side <= 40.0 {
        64
    } else if side <= 100.0 {
        128
    } else {
        256
    }
}

/// True when `name` and its size say the file is a picture worth asking for.
pub fn eligible(name: &str, kind: NodeKind, size: Option<u64>) -> bool {
    kind == NodeKind::File
        && size.is_some_and(|size| size > 0 && size <= MAX_IMAGE_FILE)
        && name
            .rsplit_once('.')
            .is_some_and(|(_, extension)| decoder_of(extension).is_some())
}

/// Largest video copied out of a disk just to take its thumbnail (up to `SLOW_JOBS` copies exist
/// at once, so the temporary folder holds at most four times this).
const MAX_VIDEO_THUMB_FILE: u64 = 128 * 1024 * 1024;

/// True for a video the ffmpeg sidecar can take a poster of: it is installed, the file is not
/// empty and small enough to copy out of a disk (X2 P3). On a Windows host file the shell's
/// thumbnail comes first; this is what is left when it has none.
pub fn video_eligible(name: &str, kind: NodeKind, size: Option<u64>) -> bool {
    kind == NodeKind::File
        && size.is_some_and(|size| size > 0 && size <= MAX_VIDEO_THUMB_FILE)
        && MediaKind::of_name(name) == Some(MediaKind::Video)
        && ffmpeg::get().is_some()
}

/// Largest 3D model parsed just for its thumbnail (the file is read whole, then dropped once
/// parsed). Sketchfab-style GLBs with embedded textures run 60 to 70 MB; the 3D parsers took
/// about 0.5 s on a 70 MB one. Past this, or past the engine's own cap, the file keeps its icon.
const MAX_MODEL_THUMB_FILE: u64 = 128 * 1024 * 1024;

/// The model's colour in a thumbnail: thumbnails are cached on disk and shared by both themes, so
/// it is a mid grey that reads on the light and the dark tile.
const MODEL_THUMB_COLOR: [f32; 3] = [0.62, 0.64, 0.68];
/// Longest side of a texture decoded for a thumbnail.
const MODEL_THUMB_TEXTURE_SIDE: u32 = 256;

/// True for an STL, OBJ, PLY, glTF/GLB or 3MF small enough to draw a still of (X2 P6).
pub fn model_eligible(name: &str, kind: NodeKind, size: Option<u64>) -> bool {
    kind == NodeKind::File
        && size.is_some_and(|size| size > 0 && size <= MAX_MODEL_THUMB_FILE)
        && ModelFormat::from_name(name).is_some()
}

/// Files the shell can draw a thumbnail of that no in-app decoder reads: video, PDF, Office,
/// HEIF. Windows host files only.
pub fn shell_eligible(name: &str, kind: NodeKind) -> bool {
    cfg!(windows)
        && kind == NodeKind::File
        && name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4"
                    | "m4v"
                    | "mov"
                    | "mkv"
                    | "avi"
                    | "wmv"
                    | "webm"
                    | "mpg"
                    | "mpeg"
                    | "pdf"
                    | "doc"
                    | "docx"
                    | "xls"
                    | "xlsx"
                    | "ppt"
                    | "pptx"
                    | "odt"
                    | "ods"
                    | "odp"
                    | "psd"
                    | "heic"
                    | "heif"
                    | "avif"
                    | "jxl"
                    | "xps"
            )
        })
}

/// How a picture is read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decoder {
    Raster(ImageFormat),
    Svg,
    Icns,
    /// A camera RAW file (TIFF container): only its embedded JPEG is used.
    Raw,
    /// HEIC, HEIF or AVIF, by the ffmpeg sidecar.
    Heif,
}

fn decoder_of(extension: &str) -> Option<Decoder> {
    let lower = extension.to_ascii_lowercase();
    match lower.as_str() {
        "svg" => Some(Decoder::Svg),
        "icns" => Some(Decoder::Icns),
        "heic" | "heif" | "avif" => ffmpeg::get().map(|_| Decoder::Heif),
        "cr2" | "nef" | "nrw" | "arw" | "dng" | "orf" | "pef" | "srw" => Some(Decoder::Raw),
        _ => format_of(&lower).map(Decoder::Raster),
    }
}

fn format_of(extension: &str) -> Option<ImageFormat> {
    match extension.to_ascii_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" | "jpe" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "bmp" => Some(ImageFormat::Bmp),
        "webp" => Some(ImageFormat::WebP),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        "ico" | "cur" => Some(ImageFormat::Ico),
        _ => None,
    }
}

/// What a thumbnail that is not simply "there" looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wait {
    /// Nothing to show: made long ago, a cache hit, or not coming.
    #[default]
    None,
    /// Being made: the spinner, after [`motion::THUMB_SPINNER_DELAY`].
    Making,
    /// Just arrived after the spinner was up: it fades out as the picture fades in.
    Arrived,
}

/// The thumbnails of one batch of work, for the status line: from the first wanted picture to
/// the moment nothing is waiting or running.
#[derive(Debug, Default)]
struct Batch {
    done: usize,
    since: Option<Instant>,
}

impl Batch {
    /// Takes in the pictures now waiting or running. An idle batch ends.
    fn note(&mut self, left: usize, now: Instant) -> bool {
        if left == 0 {
            *self = Self::default();
            return false;
        }
        let began = self.since.is_none();
        self.since.get_or_insert(now);
        began
    }

    /// `(done, total)` once the batch has lasted long enough to be worth saying.
    fn progress(&self, left: usize, now: Instant) -> Option<(usize, usize)> {
        let since = self.since?;
        (left > 0 && now.saturating_duration_since(since) >= motion::THUMB_SPINNER_DELAY)
            .then_some((self.done, self.done + left))
    }
}

enum Slot {
    /// A decode is queued or running.
    Pending,
    /// Tried once, cannot be made.
    Absent,
    /// The shell did not answer in time (or its pool was busy): asked again after this moment.
    Retry(Instant),
    Ready {
        image: Arc<RenderImage>,
        bytes: u64,
        used: u64,
        since: Instant,
        /// The spinner was up while it was made.
        spun: bool,
    },
}

/// A decode that is running.
struct Job {
    key: Key,
    /// [`Thumbnails::times_forgotten`] of its source when it started.
    times: u32,
    is_picture: bool,
    slow: bool,
}

/// The thumbnail cache and the work that fills it.
pub struct Thumbnails {
    slots: HashMap<Key, Slot>,
    /// Counts uses, for least-recently-used.
    clock: u64,
    bytes: u64,
    /// Wanted and not started.
    queue: VecDeque<Want>,
    running: usize,
    settle: Option<Task<()>>,
    /// Keys queued since the settle timer was armed: only a key outside it (the user scrolled to
    /// something new) restarts the wait. Two render passes a frame ask for different sets, and
    /// restarting on each call kept the timer from ever firing.
    armed_for: HashSet<Key>,
    /// Pictures (not icons) being decoded now.
    pictures_running: usize,
    /// Video posters being made now (each can copy a whole video out of a disk and run ffmpeg
    /// for seconds); at most [`SLOW_JOBS`] at once, so pictures always get a slot (X9 item 15).
    slow_running: usize,
    /// When each picture still to come was first asked for.
    asked: HashMap<Key, Instant>,
    batch: Batch,
    /// Repaints the status line once the batch is old enough to show.
    announce: Option<Task<()>>,
    /// How often each source was forgotten: a job started before the latest time is dropped.
    forgotten: HashMap<SourceId, u32>,
}

impl Thumbnails {
    pub fn new() -> Self {
        Self {
            slots: HashMap::new(),
            clock: 0,
            bytes: 0,
            queue: VecDeque::new(),
            running: 0,
            settle: None,
            armed_for: HashSet::new(),
            pictures_running: 0,
            slow_running: 0,
            asked: HashMap::new(),
            batch: Batch::default(),
            announce: None,
            forgotten: HashMap::new(),
        }
    }

    /// Drops all that was made or waits to be made from the files of `source`, which read
    /// differently now: the next pass asks for them again.
    pub fn forget(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let times = self.forgotten.entry(source).or_default();
        *times = times.wrapping_add(1);
        self.queue.retain(|want| want.key.source != source);
        self.asked.retain(|key, _| key.source != source);
        self.armed_for.retain(|key| key.source != source);
        let bytes_held = &mut self.bytes;
        self.slots.retain(|key, slot| {
            if key.source != source {
                return true;
            }
            if let Slot::Ready { image, bytes, .. } = slot {
                *bytes_held = bytes_held.saturating_sub(*bytes);
                cx.drop_image(Arc::clone(image), None);
            }
            false
        });
        self.note_batch(cx);
        cx.notify();
    }

    fn times_forgotten(&self, source: SourceId) -> u32 {
        self.forgotten.get(&source).copied().unwrap_or_default()
    }

    /// What to draw for a picture's thumbnail besides the picture itself.
    pub fn wait(&self, key: &Key) -> Wait {
        match self.slots.get(key) {
            Some(Slot::Ready { since, spun, .. }) if *spun && since.elapsed() < FRESH => {
                Wait::Arrived
            }
            Some(Slot::Ready { .. } | Slot::Absent | Slot::Retry(_)) => Wait::None,
            Some(Slot::Pending) | None => Wait::Making,
        }
    }

    /// `(done, total)` of the batch of pictures being made, once it has run for a moment.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.batch.progress(self.pictures_left(), Instant::now())
    }

    /// Pictures waiting or being decoded.
    fn pictures_left(&self) -> usize {
        self.pictures_running
            + self
                .queue
                .iter()
                .filter(|want| want.origin == Origin::Picture)
                .count()
    }

    /// Starts or ends the batch after the queue changed.
    fn note_batch(&mut self, cx: &mut Context<Self>) {
        let left = self.pictures_left();
        // Only a batch old enough to have been on the status line needs it repainted away. A
        // batch that ends at once (a render pass asking for nothing, between two that ask for
        // pictures) must not notify: the repaint asks again, and the two would never stop.
        let was_shown = self
            .batch
            .since
            .is_some_and(|since| since.elapsed() >= motion::THUMB_SPINNER_DELAY);
        if self.batch.note(left, Instant::now()) {
            self.announce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(motion::THUMB_SPINNER_DELAY)
                    .await;
                this.update(cx, |_, cx| cx.notify()).ok();
            }));
        } else if left == 0 {
            self.announce = None;
            self.asked.clear();
            if was_shown {
                cx.notify();
            }
        }
    }

    /// The thumbnail for `key`, when it is made.
    pub fn image(&self, key: &Key) -> Option<Arc<RenderImage>> {
        match self.slots.get(key) {
            Some(Slot::Ready { image, .. }) => Some(Arc::clone(image)),
            _ => None,
        }
    }

    /// True when the thumbnail for `key` arrived a moment ago: its row fades it in.
    pub fn is_fresh(&self, key: &Key) -> bool {
        matches!(self.slots.get(key), Some(Slot::Ready { since, .. }) if since.elapsed() < FRESH)
    }

    /// The views' answer to "what is on screen now": replaces what was waiting, marks what is
    /// cached as used and, once the set has stayed the same for [`SETTLE`], decodes the rest.
    pub fn want(&mut self, wants: Vec<Want>, cx: &mut Context<Self>) {
        // Entries whose job never started are off screen now: forgotten, so they can be asked
        // for again.
        for stale in self.queue.drain(..) {
            if matches!(self.slots.get(&stale.key), Some(Slot::Pending)) {
                self.slots.remove(&stale.key);
            }
        }
        let mut fresh = false;
        for want in wants {
            self.clock += 1;
            match self.slots.get_mut(&want.key) {
                Some(Slot::Ready { used, .. }) => *used = self.clock,
                Some(Slot::Pending | Slot::Absent) => {}
                Some(Slot::Retry(at)) if *at > Instant::now() => {}
                Some(Slot::Retry(_)) | None => {
                    self.slots.insert(want.key, Slot::Pending);
                    fresh |= self.armed_for.insert(want.key);
                    if want.origin == Origin::Picture {
                        self.asked.entry(want.key).or_insert_with(Instant::now);
                    }
                    self.queue.push_back(want);
                }
            }
        }
        self.note_batch(cx);
        // A pass that asks for nothing (or only for rows already made) must not cancel the timer:
        // the views render the list in several passes a frame, and while a spinner animates there
        // is a frame every 16 ms, so a timer cancelled by the pass that comes first never reached
        // its 60 ms (Y1 item 15: pictures made only once something else changed the frames). A
        // timer that fires on an empty queue pumps nothing.
        if self.queue.is_empty() {
            return;
        }
        if self.settle.is_some() && !fresh {
            return;
        }
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| {
                this.settle = None;
                this.armed_for.clear();
                this.pump(cx);
            })
            .ok();
        }));
    }

    /// Starts as many jobs as there are free slots.
    fn pump(&mut self, cx: &mut Context<Self>) {
        while self.running < thumb_jobs() {
            let slow_full = self.slow_running >= SLOW_JOBS;
            let Some(at) = self
                .queue
                .iter()
                .position(|want| !(slow_full && is_slow(want)))
            else {
                break;
            };
            let Some(want) = self.queue.remove(at) else {
                break;
            };
            self.running += 1;
            let key = want.key;
            let slow = is_slow(&want);
            self.slow_running += usize::from(slow);
            let is_picture = want.origin == Origin::Picture;
            let retry_when_empty = want.origin == Origin::ShellIcon && want.path.is_some();
            self.pictures_running += usize::from(is_picture);
            let job = Job {
                key,
                times: self.times_forgotten(key.source),
                is_picture,
                slow,
            };
            cx.spawn(async move |this, cx| {
                let made = cx
                    .background_executor()
                    .spawn(async move {
                        // A panic in a decoder must not take the executor's worker (and, on
                        // Windows, the process) with it: the picture is just not made.
                        crate::platform::guarded::take_gave_up();
                        let _job =
                            disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::Thumbnail);
                        let made =
                            crate::platform::guarded::catch("thumbnail", || make(&want)).flatten();
                        // A shell call that timed out or found its pool busy is worth another
                        // try later; a decoder that returned nothing is not.
                        // An icon from the shell that came back empty was a failed call (see
                        // `shell_icon`), so it is asked again too.
                        let gave_up = crate::platform::guarded::take_gave_up();
                        let retry = made.is_none() && (gave_up || retry_when_empty);
                        (made, retry)
                    })
                    .await;
                let (made, retry) = made;
                this.update(cx, |this, cx| this.finish(job, made, retry, cx))
                    .ok();
            })
            .detach();
        }
    }

    fn finish(
        &mut self,
        job: Job,
        made: Option<(Arc<RenderImage>, u64)>,
        retry: bool,
        cx: &mut Context<Self>,
    ) {
        let Job {
            key,
            times,
            is_picture,
            slow,
        } = job;
        self.running = self.running.saturating_sub(1);
        self.slow_running = self.slow_running.saturating_sub(usize::from(slow));
        if is_picture {
            self.pictures_running = self.pictures_running.saturating_sub(1);
            self.batch.done += 1;
        }
        // Made from what the source read before it was forgotten: not kept.
        if times != self.times_forgotten(key.source) {
            self.pump(cx);
            self.note_batch(cx);
            return;
        }
        let spun = self
            .asked
            .remove(&key)
            .is_some_and(|asked| asked.elapsed() >= motion::THUMB_SPINNER_DELAY);
        match made {
            Some((image, bytes)) => {
                self.clock += 1;
                self.bytes += bytes;
                self.slots.insert(
                    key,
                    Slot::Ready {
                        image,
                        bytes,
                        used: self.clock,
                        since: Instant::now(),
                        spun,
                    },
                );
                self.evict(cx);
                cx.notify();
            }
            None => {
                self.slots.insert(
                    key,
                    if retry {
                        Slot::Retry(Instant::now() + RETRY_AFTER)
                    } else {
                        Slot::Absent
                    },
                );
                // The spinner and the count go on without it.
                if is_picture {
                    cx.notify();
                }
            }
        }
        self.pump(cx);
        self.note_batch(cx);
    }

    /// Drops least recently used thumbnails until the cache is inside its limits, and their
    /// textures with them.
    fn evict(&mut self, cx: &mut Context<Self>) {
        loop {
            let ready = self
                .slots
                .values()
                .filter(|slot| matches!(slot, Slot::Ready { .. }))
                .count();
            if ready <= THUMB_CACHE && self.bytes <= THUMB_BYTES {
                return;
            }
            let oldest = self
                .slots
                .iter()
                .filter_map(|(key, slot)| match slot {
                    Slot::Ready { used, .. } => Some((*used, *key)),
                    _ => None,
                })
                .min_by_key(|(used, _)| *used);
            let Some((_, key)) = oldest else {
                return;
            };
            if let Some(Slot::Ready { image, bytes, .. }) = self.slots.remove(&key) {
                self.bytes = self.bytes.saturating_sub(bytes);
                cx.drop_image(image, None);
            }
        }
    }
}

/// How long a thumbnail the shell did not answer for waits before it is asked for again.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

/// Most video posters made at once: they stage a whole file and wait on ffmpeg, so a folder of
/// videos must not hold every one of the [`thumb_jobs`] slots while its pictures wait.
const SLOW_JOBS: usize = 1;

/// True for a job that takes seconds rather than milliseconds: a video's poster.
fn is_slow(want: &Want) -> bool {
    want.origin == Origin::Picture && MediaKind::of_name(&want.name) == Some(MediaKind::Video)
}

/// Reads, decodes and shrinks one picture. Blocking; `None` for anything that cannot be shown.
fn make(want: &Want) -> Option<(Arc<RenderImage>, u64)> {
    if want.origin == Origin::ShellIcon {
        return render_image(shell_icon(want)?);
    }
    if want.origin != Origin::Picture {
        if let Some(icns) = custom_icns(want) {
            return render_image(icns_image(&icns, want.key.edge)?);
        }
        if want.origin == Origin::FolderIcon && want.key.fan {
            return render_image(fan(want)?);
        }
        return None;
    }
    let cache = want.path.as_deref().zip(thumb_cache::dir());
    let cache_name = cache
        .as_ref()
        .map(|(path, _)| thumb_cache::name(path, want.key.edge, want.key.modified, want.size));
    if let (Some((_, dir)), Some(name)) = (&cache, &cache_name)
        && let Some(hit) = thumb_cache::load(dir, name, want.key.edge)
    {
        return render_image(hit);
    }
    if let Some(path) = want.path.as_deref()
        && let Some(hit) = freedesktop(path, want)
    {
        return render_image(hit);
    }
    let small = open_data(want)
        .and_then(|source| picture_from(source, &want.name, want.key.edge))
        .or_else(|| model_still(want))
        .or_else(|| shell(want))
        .or_else(|| video_poster(want));
    let Some(small) = small else {
        // A PDF, Office file or video the shell has no picture of keeps its type's icon; that
        // is not saved as the file's thumbnail. Not when the shell gave up: that file may well
        // have a picture, and is asked again later.
        let none_to_have = !crate::platform::guarded::gave_up();
        return (none_to_have && shell_eligible(&want.name, NodeKind::File))
            .then(|| shell_icon(want))
            .flatten()
            .and_then(render_image);
    };
    if let (Some((_, dir)), Some(name)) = (&cache, &cache_name) {
        thumb_cache::store(dir, name, &small);
        if STORES
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(thumb_cache::SWEEP_EVERY)
        {
            thumb_cache::sweep(dir);
        }
    }
    render_image(small)
}

/// Stores written since start, to sweep the cache folder now and then.
static STORES: AtomicU32 = AtomicU32::new(0);
/// Most entries looked at when a folder is scanned for its fan.
const FAN_SCAN: usize = 256;
/// Most pictures in a folder's fan.
const FAN_CARDS: usize = 3;
/// Most bytes of a picture read to find an embedded thumbnail.
const EMBEDDED_PREFIX: usize = 256 * 1024;
/// Most bytes of an SVG file that is drawn.
const MAX_SVG: usize = 4 * 1024 * 1024;

/// Icons already fetched per file type and edge (`None`: the shell has none).
static TYPE_ICONS: std::sync::Mutex<Option<TypeIcons>> = std::sync::Mutex::new(None);

/// Icons by (extension, edge); `None` when the shell has none for the type.
type TypeIcons = std::collections::HashMap<(String, u32), Option<image::RgbaImage>>;

/// True for a web shortcut whose own icon file no longer exists (a game Steam removed): the
/// shell draws a blank page for it, so the type's icon is shown instead.
fn url_icon_is_gone(name: &str, path: &std::path::Path) -> bool {
    use crate::platform::guarded;
    use std::io::Read as _;
    let is_url = name
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("url"));
    if !is_url {
        return false;
    }
    // Guarded like the shell's own icon calls: the file chooses the path, and it may name a
    // server that no longer answers.
    let path = path.to_path_buf();
    guarded::run(guarded::Class::Shell, guarded::SHELL_LIMIT, move || {
        let mut head = Vec::new();
        let read = std::fs::File::open(path).and_then(|f| f.take(8 * 1024).read_to_end(&mut head));
        read.is_ok()
            && url_icon_file(&head).is_some_and(|icon| matches!(icon.try_exists(), Ok(false)))
    })
    .done()
    .unwrap_or(false)
}

/// The `IconFile` a web shortcut names, when it is a full path written plainly. Anything else
/// (a bare DLL name, a `%variable%`, text in another encoding) is left to the shell.
fn url_icon_file(bytes: &[u8]) -> Option<PathBuf> {
    let line = bytes.split(|&b| b == b'\n').find_map(|line| {
        let line = std::str::from_utf8(line).ok()?.trim();
        let (key, value) = line.split_once('=')?;
        key.eq_ignore_ascii_case("IconFile").then(|| value.trim())
    })?;
    let path = PathBuf::from(line);
    (!line.contains('%') && path.is_absolute()).then_some(path)
}

/// Windows' icon for the file: its own for a program or shortcut on this computer, else its
/// type's, remembered per extension.
fn shell_icon(want: &Want) -> Option<image::RgbaImage> {
    let edge = want.key.edge;
    if own_icon(&want.name)
        && let Some(path) = want.path.as_deref()
        && !url_icon_is_gone(&want.name, path)
        && let Some(found) = crate::platform::shell::icon(path.to_str()?, edge)
    {
        return Some(found);
    }
    let extension = want.name.rsplit_once('.')?.1.to_ascii_lowercase();
    let key = (extension, edge);
    if let Ok(guard) = TYPE_ICONS.lock()
        && let Some(hit) = guard.as_ref().and_then(|map| map.get(&key))
    {
        return hit.clone();
    }
    let made = crate::platform::shell::extension_icon(&key.0, edge);
    // Only an icon is remembered. The shell has an icon for every type (a plain one at worst),
    // so an empty answer is a failed call, never "no icon": remembering it left that type
    // without an icon for the rest of the session (Y5 S3).
    if made.is_some()
        && let Ok(mut guard) = TYPE_ICONS.lock()
    {
        let map = guard.get_or_insert_with(Default::default);
        if map.len() < 512 {
            map.insert(key, made.clone());
        }
    }
    made
}

/// The shell's thumbnail (video, PDF, Office, ...), for a Windows host file.
fn shell(want: &Want) -> Option<image::RgbaImage> {
    let edge = want.key.edge;
    let path = want.path.as_deref()?;
    let found = crate::platform::shell::thumbnail(path, edge)?;
    Some(if found.width() > edge || found.height() > edge {
        DynamicImage::ImageRgba8(found)
            .resize(edge, edge, FilterType::Triangle)
            .into_rgba8()
    } else {
        found
    })
}

/// A still of a 3D model at the fixed three-quarter view, on the shared GPU device (at most two
/// renders in flight, see `viewport`). `None` when the file is not a model, is damaged or there
/// is no usable GPU.
fn model_still(want: &Want) -> Option<image::RgbaImage> {
    let format = ModelFormat::from_name(&want.name)?;
    if want.size > MAX_MODEL_THUMB_FILE {
        return None;
    }
    let never = AtomicBool::new(false);
    let source = open_data(want)?;
    let bytes = read_prefix(
        source.as_ref(),
        usize::try_from(MAX_MODEL_THUMB_FILE).ok()?,
        &never,
    )
    .ok()??;
    let mesh = model::parse(format, &bytes, &never).ok()?;
    drop(bytes);
    let edge = want.key.edge;
    // Pictures only where the file carries them (a GLB); small, as the thumbnail is.
    let textures = crate::preview::decode_textures(&mesh, MODEL_THUMB_TEXTURE_SIDE);
    let pixels =
        crate::viewport::client::still(&Arc::new(mesh), &textures, edge, edge, MODEL_THUMB_COLOR)
            .ok()?;
    image::RgbaImage::from_raw(edge, edge, pixels)
}

/// A frame at 10% of a video, by the ffmpeg sidecar. A file inside a disk is copied to the
/// extraction cache first, and the copy is removed again.
fn video_poster(want: &Want) -> Option<image::RgbaImage> {
    if MediaKind::of_name(&want.name) != Some(MediaKind::Video) || want.size > MAX_VIDEO_THUMB_FILE
    {
        return None;
    }
    let tools = ffmpeg::get()?;
    let never = AtomicBool::new(false);
    let host = want.path.as_deref().filter(|path| path.is_file());
    let staged = match host {
        Some(_) => None,
        None => {
            let source = open_data(want)?;
            extract::stage(source.as_ref(), &want.name, &never)
                .ok()??
                .into()
        }
    };
    let path = host.or(staged.as_deref())?;
    let made = (|| {
        let at = tools
            .probe(path, Some(&never))
            .ok()
            .and_then(|probe| probe.duration)
            .map_or(0.0, |duration| duration * 0.1);
        let jpeg = tools
            .poster(path, at, want.key.edge, false, Some(&never))
            .ok()?;
        shrink(&jpeg, ImageFormat::Jpeg, want.key.edge)
    })();
    if let Some(copy) = &staged {
        let _ = std::fs::remove_file(copy);
    }
    made
}

/// The freedesktop thumbnail of a host file (Linux only).
fn freedesktop(path: &Path, want: &Want) -> Option<image::RgbaImage> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    let root = std::env::var_os("XDG_CACHE_HOME")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| PathBuf::from(home).join(".cache"), PathBuf::from)
        .join("thumbnails");
    let secs = want.key.modified?.div_euclid(1_000_000_000);
    thumb_cache::load_freedesktop(&root, path, want.key.edge, secs)
}

/// One picture of any kind this reads, shrunk to `edge`: the embedded thumbnail when the file
/// has one and it is big enough, else the decoder for its type.
fn picture(fs: &dyn FileSystem, node: NodeId, name: &str, edge: u32) -> Option<image::RgbaImage> {
    picture_from(fs.open(node, Stream::Data).ok()?, name, edge)
}

/// [`picture`] for a file already open.
fn picture_from(
    source: Arc<dyn disk_atlas_lib::io::block::BlockSource>,
    name: &str,
    edge: u32,
) -> Option<image::RgbaImage> {
    let decoder = decoder_of(name.rsplit_once('.')?.1)?;
    let never = AtomicBool::new(false);
    let limit = usize::try_from(MAX_IMAGE_FILE).ok()?;
    match decoder {
        Decoder::Raster(format) => {
            if format == ImageFormat::Jpeg && edge <= 128 {
                let head = read_prefix(source.as_ref(), EMBEDDED_PREFIX, &never).ok()??;
                if let Some(small) = exif::embedded_thumbnail(&head)
                    .and_then(|jpeg| shrink(jpeg, ImageFormat::Jpeg, edge))
                    // Under three quarters of the edge it would look soft.
                    .filter(|small| small.width().max(small.height()) * 4 >= edge * 3)
                {
                    // The embedded thumbnail is stored unturned; the file's own tag says how.
                    return Some(turn(small, exif::orientation(&head)));
                }
            }
            let bytes = read_prefix(source.as_ref(), limit, &never).ok()??;
            let small = shrink(&bytes, format, edge)?;
            Some(if matches!(format, ImageFormat::Jpeg | ImageFormat::Tiff) {
                turn(small, exif::orientation(&bytes))
            } else {
                small
            })
        }
        Decoder::Raw => {
            let head = read_prefix(source.as_ref(), exif::MAX_BYTES, &never).ok()??;
            let small = shrink(exif::embedded_thumbnail(&head)?, ImageFormat::Jpeg, edge)?;
            Some(turn(small, exif::orientation(&head)))
        }
        Decoder::Heif => {
            let jpeg = ffmpeg::still_of(source.as_ref(), name, edge.max(64), &never).ok()??;
            shrink(&jpeg, ImageFormat::Jpeg, edge)
        }
        Decoder::Icns => {
            if source.len() > MAX_ICNS as u64 {
                return None;
            }
            let bytes = read_prefix(source.as_ref(), MAX_ICNS, &never).ok()??;
            icns_image(&Icns::parse(&bytes).ok()?, edge)
        }
        Decoder::Svg => {
            if source.len() > MAX_SVG as u64 {
                return None;
            }
            let bytes = read_prefix(source.as_ref(), MAX_SVG, &never).ok()??;
            rasterize_svg(&bytes, edge)
        }
    }
}

/// The best picture in an icon file for `edge`, shrunk to fit.
fn icns_image(icns: &Icns, edge: u32) -> Option<image::RgbaImage> {
    Some(match icns.best(edge)? {
        IconImage::Png(bytes) => shrink(&bytes, ImageFormat::Png, edge)?,
        IconImage::Rgba(rgba) => {
            let image = image::RgbaImage::from_raw(rgba.width, rgba.height, rgba.pixels)?;
            if image.width() > edge || image.height() > edge {
                DynamicImage::ImageRgba8(image)
                    .resize(edge, edge, FilterType::Triangle)
                    .into_rgba8()
            } else {
                image
            }
        }
    })
}

/// Draws an SVG document inside `edge` x `edge`, keeping its shape. Nothing outside the
/// document is loaded; `None` for a document that does not parse or has no size.
pub(crate) fn rasterize_svg(bytes: &[u8], edge: u32) -> Option<image::RgbaImage> {
    rasterize_svg_sized(bytes, edge).map(|(image, _)| image)
}

/// [`rasterize_svg`], with the size the file says it is.
pub(crate) fn rasterize_svg_sized(
    bytes: &[u8],
    edge: u32,
) -> Option<(image::RgbaImage, (u32, u32))> {
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let scale = edge as f32 / w.max(h);
    let width = ((w * scale).round() as u32).clamp(1, edge);
    let height = ((h * scale).round() as u32).clamp(1, edge);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(width as f32 / w, height as f32 / h),
        &mut pixmap.as_mut(),
    );
    // tiny-skia keeps premultiplied alpha; the textures want straight alpha.
    let mut raw = pixmap.take();
    for px in raw.as_chunks_mut::<4>().0.iter_mut() {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    // `as` saturates; both are finite and above zero.
    let stated = ((w.round() as u32).max(1), (h.round() as u32).max(1));
    image::RgbaImage::from_raw(width, height, raw).map(|image| (image, stated))
}

/// A folder's fan: up to [`FAN_CARDS`] of its pictures, each a little rotated, on one tile.
/// `None` when the folder holds no picture.
fn fan(want: &Want) -> Option<image::RgbaImage> {
    let fs = want.fs.as_ref();
    let edge = want.key.edge;
    let mut stream = fs.read_dir(want.key.node).ok()?;
    let mut seen = 0usize;
    let mut cards = Vec::new();
    let card_edge = (edge * 3 / 5).max(16);
    while cards.len() < FAN_CARDS && seen < FAN_SCAN {
        let mut batch = disk_atlas_lib::fs::DirBatch::new();
        let progress = stream.next_batch(&mut batch, 32);
        for entry in batch.iter() {
            seen += 1;
            if cards.len() < FAN_CARDS
                && eligible(entry.name, entry.kind, entry.size)
                && let Some(card) = picture(fs, entry.node, entry.name, card_edge)
            {
                cards.push(card);
            }
        }
        if batch.is_empty() || !matches!(progress, Ok(disk_atlas_lib::fs::DirProgress::More)) {
            break;
        }
    }
    compose_fan(&cards, edge)
}

/// Lays `cards` on an `edge` square, fanned about the bottom centre; the last is on top.
fn compose_fan(cards: &[image::RgbaImage], edge: u32) -> Option<image::RgbaImage> {
    if cards.is_empty() || edge == 0 {
        return None;
    }
    let mut canvas = image::RgbaImage::new(edge, edge);
    let angles: &[f32] = match cards.len() {
        1 => &[0.0],
        2 => &[-8.0, 8.0],
        _ => &[-11.0, 11.0, 0.0],
    };
    for (card, angle) in cards.iter().zip(angles) {
        // A white mount round each picture, like a print.
        let mut mounted = image::RgbaImage::from_pixel(
            card.width() + 4,
            card.height() + 4,
            image::Rgba([255, 255, 255, 255]),
        );
        image::imageops::overlay(&mut mounted, card, 2, 2);
        blit_rotated(&mut canvas, &mounted, angle.to_radians());
    }
    Some(canvas)
}

/// Draws `card` rotated by `angle` about its own bottom centre, which sits near the canvas's
/// bottom centre. Nearest neighbour, alpha over.
fn blit_rotated(canvas: &mut image::RgbaImage, card: &image::RgbaImage, angle: f32) {
    let (cw, ch) = (canvas.width() as f32, canvas.height() as f32);
    let (w, h) = (card.width() as f32, card.height() as f32);
    let pivot = (cw / 2.0, ch * 0.92);
    let (sin, cos) = angle.sin_cos();
    for y in 0..canvas.height() {
        for x in 0..canvas.width() {
            // Back to the card's own frame: undo the rotation about the pivot.
            let (dx, dy) = (x as f32 + 0.5 - pivot.0, y as f32 + 0.5 - pivot.1);
            let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
            let (px, py) = (u + w / 2.0, v + h);
            if px < 0.0 || py < 0.0 || px >= w || py >= h {
                continue;
            }
            let src = card.get_pixel(px as u32, py as u32).0;
            if src[3] == 255 {
                canvas.put_pixel(x, y, image::Rgba(src));
            }
        }
    }
}

/// The icon file of a custom-icon `want`, parsed. Blocking; `None` for anything missing,
/// unreadable or damaged.
fn custom_icns(want: &Want) -> Option<Icns> {
    let fs = want.fs.as_ref();
    let never = AtomicBool::new(false);
    let node = want.key.node;
    match want.origin {
        Origin::Picture | Origin::ShellIcon => None,
        Origin::FolderIcon => {
            let icon = fs.lookup(node, "Icon\r").ok()??;
            let fork = fs.open(icon, Stream::Resource).ok()?;
            Icns::from_resource_fork(fork.as_ref()).ok()?
        }
        Origin::PackageIcon => {
            let contents = fs.lookup(node, "Contents").ok()??;
            let plist = fs.lookup(contents, "Info.plist").ok()??;
            let source = fs.open(plist, Stream::Data).ok()?;
            // One byte over the limit is read, so that a bigger file is refused, not cut.
            let bytes = read_prefix(source.as_ref(), bundle::MAX_INFO_PLIST + 1, &never).ok()??;
            let name = bundle::icon_file_name(&bytes)?;
            let resources = fs.lookup(contents, "Resources").ok()??;
            let file = fs.lookup(resources, &name).ok()??;
            read_icns(fs, file, &never)
        }
    }
}

fn read_icns(fs: &dyn FileSystem, file: NodeId, never: &AtomicBool) -> Option<Icns> {
    let source = fs.open(file, Stream::Data).ok()?;
    if source.len() > MAX_ICNS as u64 {
        return None;
    }
    let bytes = read_prefix(source.as_ref(), MAX_ICNS, never).ok()??;
    Icns::parse(&bytes).ok()
}

/// Turns a shrunk picture into the texture GPUI draws, and its cost in bytes.
pub(crate) fn render_image(small: image::RgbaImage) -> Option<(Arc<RenderImage>, u64)> {
    let (width, height) = (small.width(), small.height());
    let mut pixels = small.into_raw();
    // GPUI draws BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0.iter_mut() {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
    let cost = u64::from(width) * u64::from(height) * 4;
    Some((Arc::new(RenderImage::new(vec![Frame::new(buffer)])), cost))
}

/// `image` turned as EXIF orientation `orientation` (1 to 8) says; 1 and anything else leave
/// it alone.
fn turn(image: image::RgbaImage, orientation: u16) -> image::RgbaImage {
    use image::imageops;
    match orientation {
        2 => imageops::flip_horizontal(&image),
        3 => imageops::rotate180(&image),
        4 => imageops::flip_vertical(&image),
        5 => imageops::flip_horizontal(&imageops::rotate90(&image)),
        6 => imageops::rotate90(&image),
        7 => imageops::flip_horizontal(&imageops::rotate270(&image)),
        8 => imageops::rotate270(&image),
        _ => image,
    }
}

/// Decodes `bytes` and shrinks the picture to at most `edge` on its longest side. `None` for a
/// picture that is damaged, or has more than [`MAX_PIXELS`] pixels.
fn shrink(bytes: &[u8], format: ImageFormat, edge: u32) -> Option<image::RgbaImage> {
    // The size comes from the header, before any pixel is decoded.
    let (width, height) = ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .ok()?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return None;
    }
    let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let decoded: DynamicImage = reader.decode().ok()?;
    let fitted = if decoded.width() > edge || decoded.height() > edge {
        decoded.resize(edge, edge, FilterType::Triangle)
    } else {
        decoded
    };
    Some(fitted.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_web_shortcut_gives_up_only_on_a_full_icon_path() {
        let text =
            b"[InternetShortcut]\r\nURL=steam://x\r\nIconFile=C:\\Games\\a.ico\r\nIconIndex=0\r\n";
        assert_eq!(url_icon_file(text), Some(PathBuf::from(r"C:\Games\a.ico")));
        for other in [
            &b"URL=https://example.com/"[..],
            b"IconFile=shell32.dll",
            b"IconFile=%SystemRoot%\\x.ico",
            b"IconFile=C:\\\xff\xfe.ico",
            b"IconFile=",
            b"\xff\xfeI\x00c\x00",
        ] {
            assert_eq!(url_icon_file(other), None, "{other:?}");
        }
    }

    /// Y1 S4 timing, not a check: `DA_BENCH_PHOTOS=<folder of JPEGs> cargo test -p disk-atlas
    /// --release --bin disk-atlas thumbnail_throughput -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing; needs DA_BENCH_PHOTOS"]
    #[allow(clippy::print_stdout)]
    fn thumbnail_throughput() {
        let Some(dir) = std::env::var_os("DA_BENCH_PHOTOS") else {
            println!("skipped: DA_BENCH_PHOTOS unset");
            return;
        };
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .expect("folder")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
            .collect();
        files.sort();
        files.truncate(1000);
        for workers in [1usize, THUMB_JOBS_MIN, thumb_jobs()] {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let made = std::sync::atomic::AtomicUsize::new(0);
            let started = std::time::Instant::now();
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        loop {
                            let at = next.fetch_add(1, Ordering::Relaxed);
                            let Some(path) = files.get(at) else { break };
                            let file =
                                disk_atlas_lib::io::file::FileSource::open(path).expect("open");
                            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("x.jpg");
                            if picture_from(Arc::new(file), name, 128).is_some() {
                                made.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    });
                }
            });
            let secs = started.elapsed().as_secs_f64();
            println!(
                "thumbnails edge 128, {workers} workers: {} of {} in {:.2} s ({:.1} ms per picture)",
                made.load(Ordering::Relaxed),
                files.len(),
                secs,
                secs * 1e3 / files.len().max(1) as f64
            );
        }
    }

    /// Y5 S3 timing and failure report, not a check: `DA_MIXED=<folder> cargo test -p disk-atlas
    /// --release --bin disk-atlas mixed_folder_icons -- --ignored --nocapture`. Makes the shell
    /// icon of every file in the folder with `thumb_jobs()` workers, as the pipeline would, and
    /// says which ones came back empty and how many a second were made.
    #[cfg(windows)]
    #[test]
    #[ignore = "timing; needs DA_MIXED"]
    #[allow(clippy::print_stdout)]
    fn mixed_folder_icons() {
        let Some(dir) = std::env::var_os("DA_MIXED") else {
            println!("skipped: DA_MIXED unset");
            return;
        };
        let dir = PathBuf::from(dir);
        let fs: Arc<dyn FileSystem> =
            Arc::new(disk_atlas_lib::fs::native::NativeFs::new(&dir, "mixed").expect("opens"));
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .expect("folder")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        let edge: u32 = std::env::var("DA_EDGE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(64);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let failed = std::sync::Mutex::new(Vec::<(String, u128)>::new());
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..thumb_jobs() {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = files.get(at) else { break };
                        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                        let size = std::fs::metadata(path).map_or(0, |m| m.len());
                        // What the explorer's row decides: a picture or a file icon.
                        let origin = if eligible(name, NodeKind::File, Some(size))
                            || shell_eligible(name, NodeKind::File)
                        {
                            Origin::Picture
                        } else if shell_icon_eligible(name, NodeKind::File) {
                            Origin::ShellIcon
                        } else {
                            continue;
                        };
                        let want = Want {
                            key: Key {
                                source: SourceId::for_test(1),
                                node: NodeId(at as u64 + 1),
                                edge,
                                modified: None,
                                fan: false,
                            },
                            fs: Arc::clone(&fs),
                            name: SharedString::from(name.to_owned()),
                            origin,
                            path: Some(path.clone()),
                            size,
                        };
                        let one = std::time::Instant::now();
                        crate::platform::guarded::take_gave_up();
                        let got =
                            crate::platform::guarded::catch("thumbnail", || make(&want)).flatten();
                        let gave = crate::platform::guarded::take_gave_up();
                        if got.is_none() || gave {
                            failed.lock().unwrap().push((
                                format!("{name}{}", if gave { " (gave up)" } else { "" }),
                                one.elapsed().as_millis(),
                            ));
                        }
                    }
                });
            }
        });
        let secs = started.elapsed().as_secs_f64();
        let failed = failed.into_inner().unwrap();
        println!(
            "{} files, edge {edge}, {} workers: {:.2} s ({:.0} per second), {} without an icon",
            files.len(),
            thumb_jobs(),
            secs,
            files.len() as f64 / secs,
            failed.len()
        );
        let mut by_ext = std::collections::BTreeMap::<String, usize>::new();
        for (name, _) in &failed {
            *by_ext
                .entry(
                    name.rsplit_once('.')
                        .map_or(String::new(), |(_, e)| e.to_owned()),
                )
                .or_default() += 1;
        }
        println!("failed by extension: {by_ext:?}");
        for (name, ms) in failed.iter().take(15) {
            println!("  {name}: {ms} ms");
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut out, ImageFormat::Png)
            .expect("encodes");
        out.into_inner()
    }

    #[test]
    fn only_small_model_files_get_a_still() {
        let file = NodeKind::File;
        assert!(model_eligible("part.STL", file, Some(1000)));
        assert!(model_eligible("scene.glb", file, Some(1000)));
        assert!(!model_eligible("part.stl", file, Some(0)));
        assert!(!model_eligible(
            "part.stl",
            file,
            Some(MAX_MODEL_THUMB_FILE + 1)
        ));
        assert!(!model_eligible("part.stl", file, None));
        assert!(!model_eligible("part.stl", NodeKind::Directory, Some(10)));
        assert!(!model_eligible("notes.txt", file, Some(10)));
    }

    #[test]
    fn a_damaged_model_gives_no_still_and_no_panic() {
        let mesh = model::parse(ModelFormat::Stl, &[7u8; 90], &AtomicBool::new(false));
        assert!(mesh.is_err());
    }

    #[test]
    fn a_large_picture_is_shrunk_to_the_edge_keeping_its_shape() {
        let small = shrink(&png(400, 100), ImageFormat::Png, 128).expect("decodes");
        assert_eq!((small.width(), small.height()), (128, 32));
        // A picture already inside the edge is not enlarged.
        let kept = shrink(&png(20, 10), ImageFormat::Png, 128).expect("decodes");
        assert_eq!((kept.width(), kept.height()), (20, 10));
    }

    #[test]
    fn damaged_or_wrong_bytes_give_nothing() {
        let mut bytes = png(64, 64);
        bytes.truncate(bytes.len() / 2);
        assert!(shrink(&bytes, ImageFormat::Png, 64).is_none());
        assert!(shrink(b"not a picture", ImageFormat::Jpeg, 64).is_none());
        assert!(shrink(&[], ImageFormat::Png, 64).is_none());
    }

    #[test]
    fn only_picture_files_are_asked_for() {
        let file = NodeKind::File;
        assert!(eligible("holiday.JPG", file, Some(10)));
        assert!(eligible("a.b.png", file, Some(10)));
        assert!(!eligible("notes.txt", file, Some(10)));
        assert!(!eligible("png", file, Some(10)));
        assert!(!eligible("empty.png", file, Some(0)));
        assert!(!eligible("huge.png", file, Some(MAX_IMAGE_FILE + 1)));
        assert!(!eligible("folder.png", NodeKind::Directory, Some(10)));
        assert!(!eligible("unknown-size.png", file, None));
    }

    mod custom {
        use super::*;
        use disk_atlas_lib::error::{Error, Result};
        use disk_atlas_lib::fs::native::NativeFs;
        use disk_atlas_lib::fs::{DirStream, Metadata, VolumeInfo};
        use disk_atlas_lib::io::block::{BlockSource, check_range};

        struct Bytes(Vec<u8>);

        impl BlockSource for Bytes {
            fn len(&self) -> u64 {
                self.0.len() as u64
            }
            fn sector_size(&self) -> u32 {
                512
            }
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
                check_range(offset, buf.len(), self.len())?;
                let start = offset as usize;
                buf.copy_from_slice(&self.0[start..start + buf.len()]);
                Ok(())
            }
        }

        /// Folders by name, files by node.
        #[derive(Default)]
        struct Tree {
            names: HashMap<(u64, String), u64>,
            files: HashMap<u64, Vec<u8>>,
        }

        impl Tree {
            fn add(&mut self, parent: u64, name: &str, node: u64, data: Option<Vec<u8>>) {
                self.names.insert((parent, name.to_owned()), node);
                if let Some(data) = data {
                    self.files.insert(node, data);
                }
            }
        }

        impl FileSystem for Tree {
            fn info(&self) -> VolumeInfo {
                NativeFs::new(std::env::temp_dir(), "test")
                    .expect("temp dir opens")
                    .info()
            }
            fn root(&self) -> NodeId {
                NodeId(1)
            }
            fn metadata(&self, node: NodeId) -> Result<Metadata> {
                Err(Error::NotFound { node: node.0 })
            }
            fn lookup(&self, dir: NodeId, name: &str) -> Result<Option<NodeId>> {
                Ok(self
                    .names
                    .get(&(dir.0, name.to_owned()))
                    .map(|n| NodeId(*n)))
            }
            fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
                Err(Error::NotADirectory { node: dir.0 })
            }
            fn open(&self, node: NodeId, _stream: Stream) -> Result<Arc<dyn BlockSource>> {
                match self.files.get(&node.0) {
                    Some(data) => Ok(Arc::new(Bytes(data.clone()))),
                    None => Err(Error::NotFound { node: node.0 }),
                }
            }
        }

        fn icns() -> Vec<u8> {
            let png = png(32, 32);
            let mut body = b"ic08".to_vec();
            body.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
            body.extend(png);
            let mut out = b"icns".to_vec();
            out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
            out.extend(body);
            out
        }

        fn plist(icon: &str) -> Vec<u8> {
            format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIconFile</key>                 <string>{icon}</string></dict></plist>"
            )
            .into_bytes()
        }

        /// A package at node 10 with its plist and an icon `App.icns`.
        fn package(info: Vec<u8>) -> Want {
            let mut tree = Tree::default();
            tree.add(10, "Contents", 11, None);
            tree.add(11, "Info.plist", 12, Some(info));
            tree.add(11, "Resources", 13, None);
            tree.add(13, "App.icns", 14, Some(icns()));
            Want {
                key: Key {
                    source: SourceId::for_test(1),
                    node: NodeId(10),
                    edge: 64,
                    modified: None,
                    fan: false,
                },
                fs: Arc::new(tree),
                name: SharedString::from("Thing.app"),
                origin: Origin::PackageIcon,
                path: None,
                size: 0,
            }
        }

        #[test]
        fn a_hit_is_keyed_by_its_path_apart_from_every_filesystem_id() {
            let a = hit_node(std::path::Path::new("C:/x/a.png"));
            let b = hit_node(std::path::Path::new("C:/x/b.png"));
            assert_ne!(a, b);
            assert_eq!(a, hit_node(std::path::Path::new("C:/x/a.png")));
            // Past every id the host hands out (counting up from 1), before scan ids (1 << 63).
            assert!(a.0 >= HIT_BIT && a.0 < 1 << 63);
        }

        #[test]
        fn a_package_icon_is_found_through_its_info_plist() {
            let (_, cost) = make(&package(plist("App"))).expect("icon is made");
            assert_eq!(cost, 32 * 32 * 4);
        }

        #[test]
        fn a_bad_plist_or_icon_name_gives_the_glyph() {
            assert!(make(&package(plist("Other"))).is_none());
            assert!(make(&package(plist("../App"))).is_none());
            assert!(make(&package(plist("Resources/App"))).is_none());
            let mut big = plist("App");
            big.resize(2 << 20, b' ');
            assert!(make(&package(big)).is_none());
            assert!(make(&package(b"junk".to_vec())).is_none());
        }

        #[test]
        fn a_folder_without_an_icon_file_gives_the_glyph() {
            let mut want = package(plist("App"));
            want.origin = Origin::FolderIcon;
            assert!(make(&want).is_none());
        }
    }

    #[test]
    fn svg_is_drawn_inside_the_edge_and_hostile_svg_is_refused() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="red"/></svg>"#;
        let small = rasterize_svg(svg, 64).expect("draws");
        assert_eq!((small.width(), small.height()), (64, 32));
        assert_eq!(small.get_pixel(10, 10).0, [255, 0, 0, 255]);
        assert!(rasterize_svg(b"<svg", 64).is_none());
        assert!(rasterize_svg(b"", 64).is_none());
        assert!(rasterize_svg(&[0xFF; 64], 64).is_none());
        // No size at all.
        assert!(
            rasterize_svg(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"#,
                64
            )
            .is_none()
        );
    }

    #[test]
    fn the_new_kinds_are_asked_for() {
        let file = NodeKind::File;
        for name in ["a.svg", "a.ICO", "a.icns", "a.CR2", "a.dng"] {
            assert!(eligible(name, file, Some(10)), "{name}");
        }
        // HEIC and AVIF go through the ffmpeg sidecar: asked for only where it is installed.
        assert_eq!(eligible("a.heic", file, Some(10)), ffmpeg::get().is_some());
    }

    #[test]
    fn the_fan_stays_inside_the_tile_and_needs_a_picture() {
        let card = image::RgbaImage::from_pixel(30, 20, image::Rgba([9, 9, 9, 255]));
        assert!(compose_fan(&[], 64).is_none());
        for n in 1..=3 {
            let cards = vec![card.clone(); n];
            let tile = compose_fan(&cards, 64).expect("composes");
            assert_eq!((tile.width(), tile.height()), (64, 64));
            assert!(tile.pixels().any(|p| p.0[3] == 255), "{n} cards drawn");
            // The corner above the pivot stays clear.
            assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        }
    }

    #[test]
    fn a_batch_is_counted_only_after_a_moment_and_ends_when_idle() {
        let start = Instant::now();
        let later = start + motion::THUMB_SPINNER_DELAY;
        let mut batch = Batch::default();
        assert!(batch.note(40, start));
        assert!(!batch.note(40, later), "one batch, begun once");
        assert_eq!(batch.progress(40, start), None);
        batch.done = 12;
        assert_eq!(batch.progress(28, later), Some((12, 40)));
        assert_eq!(batch.progress(0, later), None);
        assert!(!batch.note(0, later));
        assert_eq!(batch.done, 0);
        assert!(batch.note(3, later), "the next one starts from nothing");
    }

    #[test]
    fn edges_follow_the_box() {
        assert_eq!(edge_for(24.0), 64);
        assert_eq!(edge_for(80.0), 128);
        assert_eq!(edge_for(112.0), 256);
    }

    /// Y1 item 15: the views ask in several passes a frame, one of which asks for nothing new.
    /// That pass used to cancel the settle timer, so at 60 frames a second (a spinner animating)
    /// the 60 ms never passed and nothing was made until the frames stopped.
    #[gpui::test]
    fn an_empty_pass_each_frame_does_not_keep_the_settle_timer_from_firing(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::AppContext as _;
        let fs: Arc<dyn FileSystem> = Arc::new(
            disk_atlas_lib::fs::native::NativeFs::new(std::env::temp_dir(), "test")
                .expect("temp dir opens"),
        );
        let thumbnails = cx.new(|_| Thumbnails::new());
        let want = |node: u64| Want {
            key: Key {
                source: SourceId::for_test(1),
                node: NodeId(node),
                edge: 64,
                modified: None,
                fan: false,
            },
            fs: Arc::clone(&fs),
            name: SharedString::from("a.jpg"),
            origin: Origin::Picture,
            path: None,
            size: 1,
        };
        for _ in 0..20 {
            thumbnails.update(cx, |t, cx| t.want(vec![want(7)], cx));
            thumbnails.update(cx, |t, cx| t.want(Vec::new(), cx));
            thumbnails.update(cx, |t, cx| t.want(vec![want(7)], cx));
            cx.executor().advance_clock(Duration::from_millis(16));
        }
        cx.run_until_parked();
        thumbnails.read_with(cx, |t, _| {
            assert!(
                !matches!(t.slots.get(&want(7).key), Some(Slot::Pending) | None),
                "the job never started"
            );
        });
    }

    /// A source that reads differently now (another realtime device) loses what was made from it,
    /// a refusal included, and what a job already running comes back with. Others keep theirs.
    #[gpui::test]
    fn a_forgotten_source_is_asked_for_again(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        let key = |source: u32| Key {
            source: SourceId::for_test(source),
            node: NodeId(7),
            edge: 64,
            modified: None,
            fan: false,
        };
        let thumbnails = cx.new(|_| Thumbnails::new());
        thumbnails.update(cx, |t, cx| {
            t.slots.insert(key(1), Slot::Absent);
            t.slots.insert(key(2), Slot::Absent);
            let before = t.times_forgotten(key(1).source);
            t.forget(key(1).source, cx);
            assert!(!t.slots.contains_key(&key(1)));
            assert!(t.slots.contains_key(&key(2)));
            t.running = 1;
            let job = Job {
                key: key(1),
                times: before,
                is_picture: false,
                slow: false,
            };
            t.finish(job, None, false, cx);
            assert!(!t.slots.contains_key(&key(1)), "a stale job left a slot");
            assert_eq!(t.running, 0);
        });
    }
}
