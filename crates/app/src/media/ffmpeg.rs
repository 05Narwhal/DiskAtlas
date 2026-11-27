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

//! The ffmpeg sidecar: finding it, running it with limits, taking a frame.
//!
//! Port of Lumen's `Ffmpeg` handle, cut to what a preview needs. Lookup order:
//! `DISK_ATLAS_FFMPEG_DIR`, the directory of the executable, `DiskAtlas\ffmpeg` in the user's
//! local app data, `PATH`, then the usual install places (WinGet, Chocolatey, Scoop, `C:\ffmpeg`).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, ensure};

use super::{job, probe, subtitles};

/// Names a directory that holds `ffmpeg` and `ffprobe`.
pub const ENV_DIR: &str = "DISK_ATLAS_FFMPEG_DIR";

/// Longest an embedded subtitle track may take to extract: ffmpeg reads the whole file for it.
pub const SUBTITLE_TIMEOUT: Duration = Duration::from_secs(180);

/// Most bytes of ffprobe's JSON read. Tags are the only unbounded part.
pub const PROBE_CAP: usize = 256 * 1024;

/// How long ffprobe may run on one file.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Most bytes of one poster frame (a JPEG) read.
pub const POSTER_CAP: usize = 8 * 1024 * 1024;

/// How long a poster frame may take.
pub const POSTER_TIMEOUT: Duration = Duration::from_secs(15);

const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

/// The two programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ffmpeg {
    /// The `ffmpeg` executable.
    pub ffmpeg: PathBuf,
    /// The `ffprobe` executable.
    pub ffprobe: PathBuf,
}

/// The sidecar, found once per run. `None` when it is not installed.
pub fn get() -> Option<&'static Ffmpeg> {
    static FOUND: OnceLock<Option<Ffmpeg>> = OnceLock::new();
    FOUND.get_or_init(locate).as_ref()
}

/// Whether the build in use is older than [`MIN_LIBAVCODEC`]: it plays H.264 and little else
/// (X5 P1, item 10). Set once by [`get`].
static OUTDATED: AtomicBool = AtomicBool::new(false);

/// The ffmpeg in use is too old to decode HEVC, VP9 or AV1, and no current one was found.
pub fn is_outdated() -> bool {
    get();
    OUTDATED.load(Ordering::Relaxed)
}

fn locate() -> Option<Ffmpeg> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os(ENV_DIR) {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        dirs.push(dir);
    }
    // A Linux package keeps what it bundles in `/usr/lib/disk-atlas`, beside `/usr/bin`.
    #[cfg(unix)]
    if let Some(dir) = packaged_lib_dir() {
        dirs.push(dir);
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    if let Some(local) = &local {
        dirs.push(local.join("DiskAtlas").join("ffmpeg"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.extend(install_places(local.as_deref()));
    // The first build that is recent enough wins over an earlier one that is not: a 2013 build
    // earlier on the PATH (an old Python package ships one) cannot decode HEVC, VP9 or AV1, and
    // the player showed a black picture for such an MKV (X4 item 24, X5 item 10). With no recent
    // build the first found is still used, for what it can play (H.264).
    let mut found = dirs.iter().filter_map(|dir| in_dir(dir));
    let first = found.next()?;
    if is_recent(&first) {
        return Some(first);
    }
    let recent = found.find(is_recent);
    if recent.is_none() {
        OUTDATED.store(true, Ordering::Relaxed);
        tracing::warn!(
            ffmpeg = %first.ffmpeg.display(),
            "media: ffmpeg is older than libavcodec {MIN_LIBAVCODEC} and cannot decode current codecs"
        );
    }
    Some(recent.unwrap_or(first))
}

/// `<prefix>/lib/disk-atlas` for an executable in `<prefix>/bin`: where the Linux packages
/// put `ffmpeg`, `ffprobe` and `libpdfium.so` so `/usr/bin` holds only Disk Atlas's own programs.
#[cfg(unix)]
pub fn packaged_lib_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.parent()?.join("lib").join("disk-atlas"))
}

/// Most package folders and version folders looked into under one package manager.
const MAX_PACKAGE_DIRS: usize = 32;

/// Where a person's ffmpeg usually is when it is not on the PATH of a program started from an
/// explorer window: WinGet (`Gyan.FFmpeg`, `BtbN.FFmpeg`), Chocolatey, Scoop and the folders the
/// ffmpeg download page suggests. Directories that do not exist cost one failed lookup each.
fn install_places(local: Option<&Path>) -> Vec<PathBuf> {
    let mut places = Vec::new();
    if let Some(local) = local {
        let packages = local.join("Microsoft").join("WinGet").join("Packages");
        let names = std::fs::read_dir(&packages)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                name.contains("ffmpeg")
            })
            .take(MAX_PACKAGE_DIRS);
        for package in names {
            let dir = package.path();
            places.push(dir.clone());
            places.push(dir.join("bin"));
            // The zip unpacks to `ffmpeg-<version>-full_build\bin`.
            for build in std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .take(MAX_PACKAGE_DIRS)
            {
                places.push(build.path().join("bin"));
            }
        }
    }
    if let Some(program_data) = std::env::var_os("ProgramData") {
        places.push(PathBuf::from(program_data).join("chocolatey").join("bin"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        places.push(PathBuf::from(home).join("scoop").join("shims"));
    }
    if let Some(files) = std::env::var_os("ProgramFiles") {
        places.push(PathBuf::from(files).join("ffmpeg").join("bin"));
    }
    if cfg!(windows) {
        places.push(PathBuf::from(r"C:\ffmpeg\bin"));
    }
    places
}

/// The oldest libavcodec major version believed to decode what files use now (FFmpeg 4.0).
const MIN_LIBAVCODEC: u32 = 58;

/// The libavcodec major version in the text of `ffmpeg -version`.
fn libavcodec_major(version: &str) -> Option<u32> {
    let line = version
        .lines()
        .find(|line| line.trim_start().starts_with("libavcodec"))?;
    let digits: String = line
        .trim_start()
        .trim_start_matches("libavcodec")
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// A HEIC, HEIF or AVIF file read from `source` (a disk, an image or the host) as JPEG bytes, its
/// longest side at most `edge` (X9 item 6). ffmpeg needs a seekable file, so the picture is
/// copied to the extraction cache for the call and removed again. `Ok(None)`: cancelled, or
/// ffmpeg is not installed.
pub fn still_of(
    source: &dyn disk_atlas_lib::io::block::BlockSource,
    name: &str,
    edge: u32,
    cancel: &AtomicBool,
) -> anyhow::Result<Option<Vec<u8>>> {
    let Some(tools) = get() else { return Ok(None) };
    let Some(staged) = super::extract::stage(source, name, cancel)? else {
        return Ok(None);
    };
    let made = tools.still(&staged, edge, Some(cancel));
    let _ = std::fs::remove_file(&staged);
    made.map(Some)
}

/// Whether `tools` is a build that decodes current codecs. A build that will not say counts as
/// recent: the check must never take away a working ffmpeg.
fn is_recent(tools: &Ffmpeg) -> bool {
    let mut command = command(&tools.ffmpeg);
    command.arg("-version");
    match run_capped(command, 8 * 1024, Duration::from_secs(5), None) {
        Ok(text) => libavcodec_major(&String::from_utf8_lossy(&text))
            .is_none_or(|major| major >= MIN_LIBAVCODEC),
        Err(_) => true,
    }
}

fn in_dir(dir: &Path) -> Option<Ffmpeg> {
    let ffmpeg = dir.join(format!("ffmpeg{EXE}"));
    let ffprobe = dir.join(format!("ffprobe{EXE}"));
    (ffmpeg.is_file() && ffprobe.is_file()).then_some(Ffmpeg { ffmpeg, ffprobe })
}

/// A command for `program` with no console window and nothing on stdin.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Runs `command` and returns what it wrote to stdout, at most `cap` bytes,
/// within `timeout`. The child is in the job object and is killed when the
/// time or the cap runs out, or `cancel` is set. Blocking.
pub fn run_capped(
    mut command: Command,
    cap: usize,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> anyhow::Result<Vec<u8>> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            anyhow!(
                "could not start {}: {error}",
                command.get_program().to_string_lossy()
            )
        })?;
    job::adopt(&child);
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut stdout).take(cap as u64 + 1).read_to_end(&mut bytes);
        bytes
    });
    let started = Instant::now();
    let mut gave_up = false;
    while !reader.is_finished() {
        if started.elapsed() > timeout || cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            gave_up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // The reader is done (end of output or the cap) or we are giving up.
    if gave_up {
        let _ = child.kill();
    }
    let bytes = reader.join().map_err(|_| anyhow!("reader panicked"))?;
    if bytes.len() > cap {
        let _ = child.kill();
    }
    // Closed output is not yet an exit: give the child the rest of the time to end by itself,
    // else a clean run is killed half way through leaving and reported as a failure.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > timeout || cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            gave_up = true;
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    ensure!(!gave_up, "ffmpeg took too long");
    ensure!(bytes.len() <= cap, "ffmpeg wrote more than {cap} bytes");
    ensure!(status.success(), "ffmpeg failed");
    Ok(bytes)
}

impl Ffmpeg {
    /// What `ffprobe` says about `path`.
    pub fn probe(&self, path: &Path, cancel: Option<&AtomicBool>) -> anyhow::Result<probe::Probe> {
        let mut command = command(&self.ffprobe);
        command
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg("-i")
            .arg(path);
        let json = run_capped(command, PROBE_CAP, PROBE_TIMEOUT, cancel)?;
        probe::parse(&json)
    }

    /// The text of subtitle stream `stream` as SRT, or ASS when `ass` (it keeps position and
    /// style). At most [`subtitles::MAX_INPUT`] bytes; blocking, and slow on a big file.
    pub fn extract_subtitle(
        &self,
        path: &Path,
        stream: u32,
        ass: bool,
        cancel: Option<&AtomicBool>,
    ) -> anyhow::Result<Vec<u8>> {
        let format = if ass { "ass" } else { "srt" };
        let mut command = command(&self.ffmpeg);
        command
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", &format!("0:{stream}"), "-vn", "-an", "-c:s", format])
            .args(["-f", format, "pipe:1"]);
        run_capped(command, subtitles::MAX_INPUT, SUBTITLE_TIMEOUT, cancel)
    }

    /// A still picture (HEIC, HEIF, AVIF) as JPEG bytes, its longest side at most `edge`, turned
    /// as the file says. A tiled picture (an iPhone photo) is joined by ffmpeg's tile-grid
    /// group; a single-image file has none, so it falls back to its first video stream.
    pub fn still(
        &self,
        path: &Path,
        edge: u32,
        cancel: Option<&AtomicBool>,
    ) -> anyhow::Result<Vec<u8>> {
        ensure!(edge > 0, "bad picture size");
        // The longest side shrinks to `edge`; a smaller picture is left alone.
        let scale = format!(
            "scale=w='if(gt(iw,ih),min(iw,{edge}),-2)':h='if(gt(iw,ih),-2,min(ih,{edge}))'"
        );
        let run = |grid: bool| {
            let mut command = command(&self.ffmpeg);
            command.args(["-v", "error", "-i"]).arg(path);
            if grid {
                // A tile grid is a stream group: it takes a complex filter graph, not `-vf`.
                command.args([
                    "-filter_complex",
                    &format!("[0:g:0]{scale}[o]"),
                    "-map",
                    "[o]",
                ]);
            } else {
                command.args(["-map", "0:v:0", "-vf", &scale]);
            }
            command.args([
                "-frames:v",
                "1",
                "-q:v",
                "3",
                "-f",
                "image2pipe",
                "-c:v",
                "mjpeg",
            ]);
            command.arg("pipe:1");
            run_capped(command, POSTER_CAP, POSTER_TIMEOUT, cancel)
        };
        let bytes = match run(true) {
            Ok(bytes) if !bytes.is_empty() => bytes,
            _ => run(false)?,
        };
        ensure!(!bytes.is_empty(), "no picture");
        Ok(bytes)
    }

    /// One frame at `at` seconds as JPEG bytes, scaled down to `max_width`.
    /// `cover` takes the attached picture of an audio file instead.
    pub fn poster(
        &self,
        path: &Path,
        at: f64,
        max_width: u32,
        cover: bool,
        cancel: Option<&AtomicBool>,
    ) -> anyhow::Result<Vec<u8>> {
        ensure!(at.is_finite() && at >= 0.0, "bad poster time");
        let mut command = command(&self.ffmpeg);
        command.args(["-v", "error", "-an", "-sn"]);
        if !cover {
            command.args(["-ss", &format!("{at:.3}")]);
        }
        command.arg("-i").arg(path);
        if cover {
            command.args(["-map", "0:v:0"]);
        }
        // `-2` for the height would be shorter, but old builds refuse it.
        // `dar` is the shape as shown (it includes the sample aspect ratio), `sar` the stretch.
        let scale =
            format!("scale=w='min(trunc(iw*sar),{max_width})':h='trunc(ow/dar/2)*2',setsar=1");
        command.args([
            "-frames:v",
            "1",
            "-vf",
            &scale,
            "-q:v",
            "3",
            "-f",
            "image2pipe",
            "-c:v",
            "mjpeg",
            "pipe:1",
        ]);
        let bytes = run_capped(command, POSTER_CAP, POSTER_TIMEOUT, cancel)?;
        if bytes.is_empty() && at > 0.0 && !cover {
            // A seek past the end gives no frame; the first one does.
            return self.poster(path, 0.0, max_width, cover, cancel);
        }
        if bytes.is_empty() {
            bail!("no frame");
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_libavcodec_version_is_read_from_the_banner() {
        let old = "ffmpeg version N-55702
libavutil      52. 42.100 / 52. 42.100
libavcodec     55. 29.100 / 55. 29.100
";
        let new = "ffmpeg version 9.1
libavcodec     62.  3.101 / 62.  3.101
";
        assert_eq!(libavcodec_major(old), Some(55));
        assert_eq!(libavcodec_major(new), Some(62));
        assert_eq!(libavcodec_major("libavcodec garbage"), None);
        assert_eq!(libavcodec_major(""), None);
    }

    /// With ffmpeg installed: makes a two-second test clip, probes it and takes a poster. Without
    /// it the test has nothing to say and passes.
    #[test]
    fn probes_and_posters_a_real_clip() {
        let Some(tools) = get() else { return };
        let dir = std::env::temp_dir().join(format!("da-ffmpeg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let mut make = command(&tools.ffmpeg);
        make.args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=25:duration=2",
        ])
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&clip);
        run_capped(make, 1024, Duration::from_secs(60), None).unwrap();
        let probe = tools.probe(&clip, None).unwrap();
        let video = probe.video.unwrap();
        assert_eq!((video.width, video.height), (320, 180));
        assert!(probe.audio.is_some());
        assert!(probe.duration.unwrap() > 1.5);
        // A child that closes its output a moment before it exits is not a failure.
        for _ in 0..20 {
            tools.probe(&clip, None).unwrap();
        }
        let jpeg = tools.poster(&clip, 0.2, 160, false, None).unwrap();
        assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
        // Not a media file: refused with a sentence, not a hang or a panic.
        let junk = dir.join("junk.mp4");
        std::fs::write(&junk, b"definitely not a video").unwrap();
        assert!(tools.probe(&junk, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_runaway_child_is_cut_off_by_the_cap_and_the_clock() {
        let Some(tools) = get() else { return };
        // ffmpeg's null source writes forever to a pipe.
        let mut endless = command(&tools.ffmpeg);
        endless.args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=64x64:rate=1000",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        assert!(run_capped(endless, 4096, Duration::from_secs(20), None).is_err());
    }

    /// With ffmpeg installed: a subtitle track muxed into a clip comes back out as text that the
    /// parser reads, as SRT and as ASS. Without it the test has nothing to say.
    #[test]
    fn an_embedded_subtitle_track_is_extracted() {
        let Some(tools) = get() else { return };
        let dir = std::env::temp_dir().join(format!("da-ffmpeg-subs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let srt = dir.join("in.srt");
        std::fs::write(
            &srt,
            "1
00:00:00,500 --> 00:00:01,500
Hello there
",
        )
        .unwrap();
        let clip = dir.join("clip.mkv");
        let mut make = command(&tools.ffmpeg);
        make.args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=size=64x64:rate=10:duration=2")
            .arg("-i")
            .arg(&srt)
            .args(["-map", "0", "-map", "1", "-c:s", "srt"])
            .arg(&clip);
        if run_capped(make, 1024, Duration::from_secs(60), None).is_err() {
            return;
        }
        let probe = tools.probe(&clip, None).unwrap();
        let track = &probe.subtitles[0];
        for ass in [false, true] {
            let bytes = tools
                .extract_subtitle(&clip, track.index, ass, None)
                .unwrap();
            let cues = subtitles::parse(&bytes);
            assert_eq!(cues.len(), 1, "ass: {ass}");
            assert_eq!(cues[0].text, "Hello there");
            // Some ffmpeg builds shift a muxed subtitle packet by a fraction of a
            // second (a git build puts this one at 0.7), so the start gets a window
            // and the cue's length is the exact check.
            assert!(
                (0.5..1.0).contains(&cues[0].start),
                "start {} ass {ass}",
                cues[0].start
            );
            assert!(
                (cues[0].end - cues[0].start - 1.0).abs() < 0.01,
                "ass {ass}"
            );
        }
        // A stream that is not there is an error, not an empty success.
        assert!(tools.extract_subtitle(&clip, 9, false, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
