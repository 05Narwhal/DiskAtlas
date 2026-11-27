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

//! The player engine (X2 P3, spec §4.3). No UI types: the Quick Look view polls it.
//!
//! One [`Player`] plays one file. Video comes from an `ffmpeg` child writing raw BGRA frames to a
//! pipe, audio from a second child writing `f32le` samples that a `cpal` output stream drains.
//! When the file has sound the audio clock (samples the device has taken) is the clock; otherwise
//! a wall clock is. Seeking bumps a generation, kills both children and starts two new ones at
//! the new time. Nothing here blocks on a child: reads happen on their own threads.
//!
//! Memory is a budget (Y12): the video queue holds at most [`QUEUE_FRAMES`] frames of at most
//! 1920 x 1080 BGRA (about 8 MB each) and the audio ring at most [`AUDIO_SECONDS`] of samples.
//! Both block their reader, and so ffmpeg through the pipe, when full.

use std::collections::VecDeque;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use super::ffmpeg::{self, Ffmpeg};
use super::job;
use super::probe::Probe;

/// Widest decoded picture. Larger videos are scaled down by ffmpeg.
pub const MAX_VIDEO_WIDTH: u32 = 1920;

/// Frames waiting between the decoder and the screen.
pub const QUEUE_FRAMES: usize = 3;

/// Seconds of sound buffered ahead of the device.
pub const AUDIO_SECONDS: f64 = 1.5;

/// Highest frame rate played; faster videos are thinned to it.
const MAX_FPS: f64 = 60.0;

/// The volume and mute switch last set, kept for the run so the next file starts the same way.
static VOLUME: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32
static MUTED: AtomicBool = AtomicBool::new(false);

/// The volume, 0 to 1.
pub fn volume() -> f32 {
    f32::from_bits(VOLUME.load(Ordering::Relaxed))
}

/// Sets the volume (clamped to 0 to 1).
pub fn set_volume(volume: f32) {
    let volume = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        1.0
    };
    VOLUME.store(volume.to_bits(), Ordering::Relaxed);
}

/// The gain for slider position `p` (0 to 1): `p^(5/3)`. Perceived loudness goes with
/// amplitude^0.6 (Stevens), so loudness is linear in `p`: halfway sounds half as loud (-10 dB).
/// Zero is mute; one is full volume.
pub fn gain_for(p: f32) -> f32 {
    if !p.is_finite() || p <= 0.0 {
        return 0.0;
    }
    p.min(1.0).powf(5.0 / 3.0)
}

/// Whether sound is muted.
pub fn muted() -> bool {
    MUTED.load(Ordering::Relaxed)
}

/// Mutes or unmutes.
pub fn set_muted(muted: bool) {
    MUTED.store(muted, Ordering::Relaxed);
}

/// One decoded picture.
pub struct VideoFrame {
    /// When it is due, in seconds from the start of the file.
    pub pts: f64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes, blue first (what GPUI's textures want).
    pub bgra: Vec<u8>,
}

/// The size ffmpeg is asked to produce: at most [`MAX_VIDEO_WIDTH`] wide, the aspect kept, both
/// sides even and at least 2. `None` for a size that is zero.
pub fn frame_size(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let (w, h) = if width > MAX_VIDEO_WIDTH {
        let h = (u64::from(height) * u64::from(MAX_VIDEO_WIDTH) + u64::from(width) / 2)
            / u64::from(width);
        (MAX_VIDEO_WIDTH, h as u32)
    } else {
        (width, height)
    };
    let even = |n: u32| (n & !1).max(2);
    Some((even(w), even(h)))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The clock and the sound.
struct Av {
    /// Sound waiting for the device, interleaved.
    ring: VecDeque<f32>,
    /// The audio child has written everything.
    audio_done: bool,
    /// Frames of sound the device has taken since the last seek.
    consumed: u64,
    /// The frames the device's last buffer took, and when it took them: the clock runs through
    /// a buffer smoothly instead of jumping a buffer at a time (X7 item 4).
    filled: u64,
    filled_at: Option<Instant>,
    /// The time the last seek went to.
    base: f64,
    /// For the wall clock: when it last started to run.
    wall_start: Option<Instant>,
    /// For the wall clock: the first picture after a seek has arrived.
    wall_ready: bool,
}

/// The pictures.
struct Video {
    frames: VecDeque<VideoFrame>,
    /// The video child has written everything.
    done: bool,
    /// Show the first frame after a seek at once, even paused.
    need_first: bool,
}

struct Shared {
    generation: AtomicU64,
    playing: AtomicBool,
    /// The player is gone: the audio thread ends.
    closed: AtomicBool,
    /// The picture, played from the start, produced no frame at all: ffmpeg could not decode it
    /// (a codec the build lacks, a stream it could not open).
    video_failed: AtomicBool,
    children: Mutex<Vec<Child>>,
    av: Mutex<Av>,
    video: Mutex<Video>,
    /// Signalled when a frame leaves the queue or a seek happens.
    space: Condvar,
}

impl Shared {
    fn current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation && !self.closed.load(Ordering::SeqCst)
    }

    /// Kills every child. They are waited for on a thread of their own.
    fn kill_children(&self) {
        let kids: Vec<Child> = std::mem::take(&mut *lock(&self.children));
        if kids.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            for mut child in kids {
                let _ = child.kill();
                let _ = child.wait();
            }
        });
    }

    /// Starts `command` with its stdout piped and registers the child, unless a seek has made
    /// `generation` old meanwhile.
    fn spawn_child(&self, mut command: Command, generation: u64) -> Option<ChildStdout> {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| tracing::debug!(%error, "media: could not start ffmpeg"))
            .ok()?;
        job::adopt(&child);
        let out = child.stdout.take()?;
        let mut kids = lock(&self.children);
        if !self.current(generation) {
            drop(kids);
            std::thread::spawn(move || {
                let _ = child.kill();
                let _ = child.wait();
            });
            return None;
        }
        kids.push(child);
        Some(out)
    }
}

/// The sound output: the stream lives on its own thread, because `cpal::Stream` is not `Send`.
struct AudioOut {
    rate: u32,
    channels: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A player for one file.
pub struct Player {
    shared: Arc<Shared>,
    ffmpeg: Ffmpeg,
    path: PathBuf,
    duration: Option<f64>,
    /// Size and rate of the decoded pictures; `None` for audio.
    video: Option<(u32, u32, f64)>,
    /// The streams played, by index in the file: ffmpeg is told exactly which, never to choose.
    video_stream: u32,
    audio_stream: u32,
    /// The output device, when the file has sound and a device took it.
    audio: Option<AudioOut>,
    /// The bitmap subtitle stream burned into the picture (W13), -1 for none. Read at each seek:
    /// changing it takes effect at the next one.
    burn_in: AtomicI64,
}

impl Player {
    /// Opens `path` (described by `probe`) paused at 0. Opens the audio device when the file has
    /// sound, which can take tens of milliseconds: call it off the UI thread.
    pub fn new(tools: &Ffmpeg, path: &Path, probe: &Probe) -> Result<Self, String> {
        let video = probe
            .video
            .as_ref()
            .and_then(|v| frame_size(v.width, v.height).map(|(w, h)| (w, h, v.fps)))
            .map(|(w, h, fps)| (w, h, fps.unwrap_or(25.0).clamp(1.0, MAX_FPS)));
        let wants_audio = probe.audio.is_some();
        if video.is_none() && !wants_audio {
            return Err("There is nothing in this file to play.".to_owned());
        }
        let shared = Arc::new(Shared {
            generation: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            video_failed: AtomicBool::new(false),
            children: Mutex::new(Vec::new()),
            av: Mutex::new(Av {
                ring: VecDeque::new(),
                audio_done: true,
                consumed: 0,
                filled: 0,
                filled_at: None,
                base: 0.0,
                wall_start: None,
                wall_ready: false,
            }),
            video: Mutex::new(Video {
                frames: VecDeque::new(),
                done: true,
                need_first: false,
            }),
            space: Condvar::new(),
        });
        let audio = if wants_audio {
            match open_audio(&shared) {
                Ok(out) => Some(out),
                Err(error) => {
                    tracing::debug!(%error, "media: no sound");
                    if video.is_none() {
                        return Err("There is no audio output to play this on.".to_owned());
                    }
                    None
                }
            }
        } else {
            None
        };
        let player = Self {
            shared,
            ffmpeg: tools.clone(),
            path: path.to_owned(),
            duration: probe.duration.filter(|d| d.is_finite() && *d > 0.0),
            video,
            video_stream: probe.video.as_ref().map_or(0, |v| v.index),
            audio_stream: probe.audio.as_ref().map_or(0, |a| a.index),
            audio,
            burn_in: AtomicI64::new(-1),
        };
        player.seek(0.0);
        Ok(player)
    }

    /// Seconds between two pictures, when the file has a picture.
    pub fn frame_period(&self) -> Option<f64> {
        self.video.map(|(_, _, fps)| 1.0 / fps)
    }

    /// The length, when the file says.
    pub fn duration(&self) -> Option<f64> {
        self.duration
    }

    /// The picture could not be decoded: nothing came out of ffmpeg from the start of the file.
    pub fn video_failed(&self) -> bool {
        self.shared.video_failed.load(Ordering::SeqCst)
    }

    /// Burns the picture subtitle stream `stream` into the video, or none. The caller seeks (to
    /// `position()`) for it to take effect.
    pub fn set_burn_in(&self, stream: Option<u32>) {
        self.burn_in
            .store(stream.map_or(-1, i64::from), Ordering::SeqCst);
    }

    /// Whether the sound comes out of a device (false: silent video, or no device).
    pub fn has_sound(&self) -> bool {
        self.audio.is_some()
    }

    /// Whether it is playing (not paused, not ended).
    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::SeqCst)
    }

    /// Where playback is, in seconds.
    pub fn position(&self) -> f64 {
        let av = lock(&self.shared.av);
        let at = match &self.audio {
            Some(out) => {
                let rate = f64::from(out.rate);
                let through = av.filled_at.map_or(0.0, |at| at.elapsed().as_secs_f64());
                let buffer = av.filled as f64 / rate;
                av.base + av.consumed.saturating_sub(av.filled) as f64 / rate + through.min(buffer)
            }
            None => {
                av.base
                    + av.wall_start
                        .map_or(0.0, |start| start.elapsed().as_secs_f64())
            }
        };
        match self.duration {
            Some(duration) => at.min(duration),
            None => at,
        }
    }

    /// Starts or resumes.
    pub fn play(&self) {
        self.shared.playing.store(true, Ordering::SeqCst);
        self.arm_wall(&mut lock(&self.shared.av));
    }

    /// Pauses.
    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::SeqCst);
        if self.audio.is_none() {
            let mut av = lock(&self.shared.av);
            if let Some(start) = av.wall_start.take() {
                av.base += start.elapsed().as_secs_f64();
            }
        }
    }

    /// Play when paused, pause when playing.
    pub fn toggle(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    fn arm_wall(&self, av: &mut Av) {
        if self.audio.is_none()
            && av.wall_ready
            && av.wall_start.is_none()
            && self.shared.playing.load(Ordering::SeqCst)
        {
            av.wall_start = Some(Instant::now());
        }
    }

    /// Goes to `to` seconds (clamped to the file) and shows the picture there. The state of
    /// playing or paused is kept.
    pub fn seek(&self, to: f64) {
        let top = self.duration.map_or(f64::MAX, |d| (d - 0.05).max(0.0));
        let to = if to.is_finite() {
            to.clamp(0.0, top)
        } else {
            0.0
        };
        let generation = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.kill_children();
        {
            let mut av = lock(&self.shared.av);
            av.ring.clear();
            av.audio_done = self.audio.is_none();
            av.consumed = 0;
            av.filled = 0;
            av.base = to;
            av.wall_start = None;
            // Without a picture to wait for, a silent clock has nothing to run on.
            av.wall_ready = self.video.is_none();
            self.arm_wall(&mut av);
        }
        {
            let mut video = lock(&self.shared.video);
            video.frames.clear();
            video.done = self.video.is_none();
            video.need_first = self.video.is_some();
        }
        self.shared.space.notify_all();
        let shared = Arc::clone(&self.shared);
        let tools = self.ffmpeg.clone();
        let path = self.path.clone();
        let video = self.video;
        let (video_stream, audio_stream) = (self.video_stream, self.audio_stream);
        let burn_in = u32::try_from(self.burn_in.load(Ordering::SeqCst)).ok();
        let audio = self.audio.as_ref().map(|out| (out.rate, out.channels));
        std::thread::spawn(move || {
            if let Some((w, h, fps)) = video {
                let mut command = ffmpeg::command(&tools.ffmpeg);
                command
                    .args(["-v", "error", "-ss", &format!("{to:.3}"), "-i"])
                    .arg(&path);
                let tail = format!("fps=fps={fps:.3},scale={w}:{h}:flags=fast_bilinear,setsar=1");
                match burn_in {
                    // The explicit map is what keeps sound out; `-sn` would drop the subtitle
                    // stream the graph reads.
                    Some(sub) => command
                        .args(["-filter_complex"])
                        .arg(burn_in_graph(video_stream, sub, &tail))
                        .args(["-map", "[v]"]),
                    None => command
                        .args(["-map", &format!("0:{video_stream}"), "-an", "-sn", "-vf"])
                        .arg(&tail),
                };
                command.args(["-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"]);
                match shared.spawn_child(command, generation) {
                    Some(out) => {
                        let shared = Arc::clone(&shared);
                        std::thread::spawn(move || {
                            read_video(&shared, generation, out, (w, h), to, fps);
                        });
                    }
                    None => fail_video(&shared, generation, to),
                }
            }
            if let Some((rate, channels)) = audio {
                let mut command = ffmpeg::command(&tools.ffmpeg);
                command
                    .args(["-v", "error", "-ss", &format!("{to:.3}"), "-i"])
                    .arg(&path)
                    .args(["-map", &format!("0:{audio_stream}")])
                    .args(["-vn", "-sn", "-f", "f32le", "-ar"])
                    .arg(rate.to_string())
                    .args(["-ac"])
                    .arg(channels.to_string())
                    .arg("pipe:1");
                match shared.spawn_child(command, generation) {
                    Some(out) => {
                        let shared = Arc::clone(&shared);
                        let cap =
                            (AUDIO_SECONDS * f64::from(rate)) as usize * usize::from(channels);
                        std::thread::spawn(move || read_audio(&shared, generation, out, cap));
                    }
                    None => finish_audio(&shared, generation),
                }
            }
        });
    }

    /// Moves by `seconds` (negative goes back) from where it is.
    pub fn seek_by(&self, seconds: f64) {
        self.seek(self.position() + seconds);
    }

    /// The newest picture that is due, if there is one the screen has not shown: the first one
    /// after a seek shows at once even when paused. Cheap; call it every tick.
    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.take_frame_for(0.0)
    }

    /// [`Self::take_frame`] for the picture that will be on screen `lead` seconds from now.
    pub fn take_frame_for(&self, lead: f64) -> Option<VideoFrame> {
        let now = self.position() + lead;
        let mut video = lock(&self.shared.video);
        let mut out = None;
        if video.need_first {
            out = Some(video.frames.pop_front()?);
            video.need_first = false;
        }
        while video.frames.front().is_some_and(|frame| frame.pts <= now) {
            out = video.frames.pop_front();
        }
        drop(video);
        if out.is_some() {
            self.shared.space.notify_all();
        }
        out
    }

    /// Everything the file had to play has been played.
    pub fn finished(&self) -> bool {
        let pictures = {
            let video = lock(&self.shared.video);
            video.done && video.frames.is_empty()
        };
        let sound = {
            let av = lock(&self.shared.av);
            self.audio.is_none() || (av.audio_done && av.ring.is_empty())
        };
        pictures && sound
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.kill_children();
        self.shared.space.notify_all();
    }
}

/// The filter graph that draws picture subtitle stream `sub` over video stream `video`, then
/// ends in `tail` (the fps and scale filters) as `[v]`.
fn burn_in_graph(video: u32, sub: u32, tail: &str) -> String {
    format!("[0:{video}][0:{sub}]overlay,{tail}[v]")
}

fn finish_video(shared: &Shared, generation: u64) {
    if shared.current(generation) {
        lock(&shared.video).done = true;
        shared.space.notify_all();
    }
}

/// The video child could not give a picture. From the start of the file that is a failure to
/// show the user; after a seek it can be the end of the file.
fn fail_video(shared: &Shared, generation: u64, start: f64) {
    if start < 0.001 && shared.current(generation) {
        shared.video_failed.store(true, Ordering::SeqCst);
    }
    finish_video(shared, generation);
}

fn finish_audio(shared: &Shared, generation: u64) {
    if shared.current(generation) {
        lock(&shared.av).audio_done = true;
    }
}

/// Reads whole frames from `out` into the queue until the pipe ends or a seek replaces this
/// session.
fn read_video(
    shared: &Shared,
    generation: u64,
    mut out: ChildStdout,
    (width, height): (u32, u32),
    start: f64,
    fps: f64,
) {
    let size = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    let mut index = 0u64;
    'frames: loop {
        let mut bgra = vec![0u8; size];
        if out.read_exact(&mut bgra).is_err() {
            break;
        }
        let frame = VideoFrame {
            pts: start + index as f64 / fps,
            width,
            height,
            bgra,
        };
        index += 1;
        let mut video = lock(&shared.video);
        while video.frames.len() >= QUEUE_FRAMES {
            if !shared.current(generation) {
                break 'frames;
            }
            video = shared
                .space
                .wait_timeout(video, Duration::from_millis(50))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        if !shared.current(generation) {
            break;
        }
        video.frames.push_back(frame);
        drop(video);
        let mut av = lock(&shared.av);
        if !av.wall_ready {
            av.wall_ready = true;
            if shared.playing.load(Ordering::SeqCst) && av.wall_start.is_none() {
                // Only a silent video runs on the wall clock; `arm_wall` checks that too, but
                // the reader has no player, so the sound's presence is the audio_done flag.
                if av.audio_done {
                    av.wall_start = Some(Instant::now());
                }
            }
        }
    }
    if index == 0 {
        fail_video(shared, generation, start);
    } else {
        finish_video(shared, generation);
    }
}

/// Reads samples from `out` into the ring, whole samples only, until the pipe ends or a seek
/// replaces this session.
fn read_audio(shared: &Shared, generation: u64, mut out: ChildStdout, cap: usize) {
    let mut chunk = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let n = match out.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        carry.extend_from_slice(&chunk[..n]);
        let whole = carry.len() / 4 * 4;
        let samples: Vec<f32> = carry[..whole]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| {
                let sample = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                // The bytes come from a hostile file: no NaN, no blast.
                if sample.is_finite() {
                    sample.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect();
        carry.drain(..whole);
        let mut at = 0;
        while at < samples.len() {
            if !shared.current(generation) {
                return;
            }
            let mut av = lock(&shared.av);
            let room = cap.saturating_sub(av.ring.len());
            if room == 0 {
                drop(av);
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let take = room.min(samples.len() - at);
            av.ring.extend(&samples[at..at + take]);
            at += take;
        }
    }
    finish_audio(shared, generation);
}

/// Fills one buffer for the device: silence while paused or starved, the ring otherwise.
fn fill(shared: &Shared, channels: usize, data: &mut [f32]) {
    if !shared.playing.load(Ordering::Relaxed) {
        data.fill(0.0);
        // The clock stops where the last buffer ends.
        lock(&shared.av).filled = 0;
        return;
    }
    let gain = if muted() { 0.0 } else { gain_for(volume()) };
    let mut av = lock(&shared.av);
    let before = av.consumed;
    for frame in data.chunks_mut(channels.max(1)) {
        if av.ring.len() >= channels {
            for sample in frame.iter_mut() {
                *sample = av.ring.pop_front().unwrap_or(0.0) * gain;
            }
            av.consumed += 1;
        } else {
            frame.fill(0.0);
            if av.audio_done {
                // The sound is over but the picture may not be: the clock goes on over silence.
                av.consumed += 1;
            }
        }
    }
    av.filled = av.consumed.saturating_sub(before);
    av.filled_at = Some(Instant::now());
}

/// Opens the default output device on a thread that keeps the stream alive.
fn open_audio(shared: &Arc<Shared>) -> Result<AudioOut, String> {
    let (sender, receiver) = mpsc::channel::<Result<(u32, u16), String>>();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let thread_shared = Arc::clone(shared);
    std::thread::Builder::new()
        .name("media-audio".to_owned())
        .spawn(move || {
            // cpal would make this thread single-threaded COM, and this thread parks instead of
            // pumping messages: its apartment window then hangs any program that messages it
            // (X3 S1, the freeze of other apps). In the multithreaded apartment there is none.
            let _mta = crate::platform::com_thread::Mta::enter();
            let stream = match build_stream(&thread_shared) {
                Ok((stream, rate, channels)) => {
                    let _ = sender.send(Ok((rate, channels)));
                    stream
                }
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };
            while !thread_stop.load(Ordering::SeqCst)
                && !thread_shared.closed.load(Ordering::SeqCst)
            {
                std::thread::park_timeout(Duration::from_millis(100));
            }
            drop(stream);
        })
        .map_err(|error| error.to_string())?;
    let (rate, channels) = receiver
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "the audio device did not answer".to_owned())??;
    Ok(AudioOut {
        rate,
        channels,
        stop,
    })
}

fn build_stream(shared: &Arc<Shared>) -> Result<(cpal::Stream, u32, u16), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no output device".to_owned())?;
    let supported = device
        .default_output_config()
        .map_err(|error| error.to_string())?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!(
            "the device wants {:?} samples",
            supported.sample_format()
        ));
    }
    let config = supported.config();
    let (rate, channels) = (config.sample_rate, config.channels);
    let callback_shared = Arc::clone(shared);
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _| fill(&callback_shared, usize::from(channels), data),
            |error| tracing::debug!(%error, "media: audio stream error"),
            None,
        )
        .map_err(|error| error.to_string())?;
    stream.play().map_err(|error| error.to_string())?;
    Ok((stream, rate, channels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_even_and_never_wider_than_the_cap() {
        assert_eq!(frame_size(1920, 1080), Some((1920, 1080)));
        assert_eq!(frame_size(3840, 2160), Some((1920, 1080)));
        assert_eq!(frame_size(1281, 721), Some((1280, 720)));
        assert_eq!(frame_size(1, 1), Some((2, 2)));
        assert_eq!(frame_size(4000, 1), Some((1920, 2)));
        assert_eq!(frame_size(0, 100), None);
        assert_eq!(frame_size(u32::MAX, u32::MAX), Some((1920, 1920)));
    }

    #[test]
    fn the_burn_in_graph_reads_the_streams_by_index() {
        assert_eq!(
            burn_in_graph(0, 3, "fps=fps=25.000,scale=64:64"),
            "[0:0][0:3]overlay,fps=fps=25.000,scale=64:64[v]"
        );
    }

    #[test]
    fn the_volume_curve_is_linear_in_loudness_and_mute_at_zero() {
        assert_eq!(gain_for(0.0), 0.0);
        assert_eq!(gain_for(f32::NAN), 0.0);
        assert!((gain_for(1.0) - 1.0).abs() < 1e-6);
        // Halving the slider from the top is 10 dB down: half as loud.
        assert!((20.0 * gain_for(0.5).log10() + 10.0).abs() < 0.05);
        assert_eq!(gain_for(9.0), 1.0);
    }

    #[test]
    fn volume_is_clamped_and_survives_nonsense() {
        set_volume(7.0);
        assert_eq!(volume(), 1.0);
        set_volume(-1.0);
        assert_eq!(volume(), 0.0);
        set_volume(f32::NAN);
        assert_eq!(volume(), 1.0);
        set_volume(1.0);
    }

    /// With ffmpeg installed: a seek lands on the right picture, frames come in order and a
    /// second seek replaces the first session. Without it the test has nothing to say.
    #[test]
    fn a_session_decodes_from_a_seek_and_replaces_itself() {
        let Some(tools) = ffmpeg::get() else { return };
        let dir = std::env::temp_dir().join(format!("da-player-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let mut make = ffmpeg::command(&tools.ffmpeg);
        make.args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=size=320x180:rate=25:duration=3")
            .args(["-pix_fmt", "yuv420p"])
            .arg(&clip);
        ffmpeg::run_capped(make, 1024, Duration::from_secs(60), None).unwrap();
        let mut probe = tools.probe(&clip, None).unwrap();
        probe.audio = None; // no sound device is needed for this test
        let player = Player::new(tools, &clip, &probe).unwrap();
        let first = wait_for_frame(&player).expect("a first frame");
        assert_eq!((first.width, first.height), (320, 180));
        assert_eq!(first.bgra.len(), 320 * 180 * 4);
        assert!(first.pts < 0.1);
        player.seek(2.0);
        let later = wait_for_frame(&player).expect("a frame after the seek");
        assert!(later.pts >= 1.9, "pts {}", later.pts);
        // Played to the end on the wall clock.
        player.play();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !player.finished() && Instant::now() < deadline {
            let _ = player.take_frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(player.finished(), "playback reached the end");
        drop(player);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn wait_for_frame(player: &Player) -> Option<VideoFrame> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(frame) = player.take_frame() {
                return Some(frame);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn a_junk_file_ends_at_once_instead_of_hanging() {
        let Some(tools) = ffmpeg::get() else { return };
        let dir = std::env::temp_dir().join(format!("da-player-junk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("junk.mp4");
        std::fs::write(&junk, b"definitely not a video").unwrap();
        let probe = Probe {
            video: Some(super::super::probe::VideoInfo {
                index: 0,
                codec: "h264".into(),
                width: 64,
                height: 64,
                fps: Some(25.0),
            }),
            ..Probe::default()
        };
        let player = Player::new(tools, &junk, &probe).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !player.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(player.finished());
        assert!(player.take_frame().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
