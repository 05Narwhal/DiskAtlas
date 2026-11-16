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

//! Where log lines go (spec x1 §2.1): standard error as before, plus a file in the cache folder
//! (`<cache>/logs/disk-atlas.log`, rotated at 2 MB, three files kept) and an in-memory ring of the
//! last 5,000 lines that the log console reads. A panic hook writes the panic and its backtrace to
//! both before the default hook runs.
//!
//! The file and the ring take `info` and the app's own `debug` lines unless `RUST_LOG` says
//! otherwise; standard error takes `RUST_LOG` or `info`.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// The log file's name; rotated copies add `.1` and `.2`.
const FILE_NAME: &str = "disk-atlas.log";
/// Size at which the file is rotated.
const ROTATE_BYTES: u64 = 2 * 1024 * 1024;
/// Files kept: the current one and this many minus one rotated copies.
const FILES_KEPT: usize = 3;
/// Lines the in-memory ring holds.
const RING_LINES: usize = 5_000;
/// What the file and ring record when `RUST_LOG` is not set.
const SINK_DEFAULT: &str = "info,disk_atlas=debug,disk_atlas_lib=debug";

/// One recorded line, for the log console.
#[allow(dead_code)] // The log console (x1 §2.1, unit W2) reads the ring and the folder.
#[derive(Clone, Debug)]
pub struct LogLine {
    pub level: Level,
    /// The formatted line, without its trailing newline.
    pub text: String,
}

/// The last lines logged, oldest first, and how many lines were ever pushed (so a reader can tell
/// what is new since it last looked).
pub struct Ring {
    lines: VecDeque<LogLine>,
    capacity: usize,
    pushed: u64,
}

#[allow(dead_code)] // Read by the log console (W2).
impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            capacity,
            pushed: 0,
        }
    }

    fn push(&mut self, line: LogLine) {
        if self.capacity == 0 {
            return;
        }
        while self.lines.len() >= self.capacity {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        self.pushed = self.pushed.saturating_add(1);
    }

    /// The lines held, oldest first.
    pub fn lines(&self) -> &VecDeque<LogLine> {
        &self.lines
    }

    /// Lines ever pushed; grows by one per line, including those since dropped.
    pub fn pushed(&self) -> u64 {
        self.pushed
    }
}

static RING: OnceLock<Mutex<Ring>> = OnceLock::new();
static FILE: OnceLock<Mutex<RotatingFile>> = OnceLock::new();
static LOG_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// A poisoned lock still holds usable log state; logging never panics over it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The ring of recent lines. Hold the guard briefly: every log line waits on it.
pub fn ring() -> MutexGuard<'static, Ring> {
    lock(RING.get_or_init(|| Mutex::new(Ring::new(RING_LINES))))
}

/// The folder the log files are in, for "Open log folder"; `None` when there is no cache folder.
pub fn log_dir() -> Option<PathBuf> {
    LOG_DIR
        .get_or_init(|| logs_dir(|name| std::env::var_os(name)))
        .clone()
}

/// `<cache>/logs`, from the same variables as the search-index cache.
fn logs_dir(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| env(name).filter(|value| !value.is_empty());
    let cache = if cfg!(windows) {
        PathBuf::from(var("LOCALAPPDATA")?).join("DiskAtlas")
    } else if cfg!(target_os = "macos") {
        PathBuf::from(var("HOME")?)
            .join("Library")
            .join("Caches")
            .join("DiskAtlas")
    } else {
        let xdg = var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        match xdg {
            Some(xdg) => xdg,
            None => PathBuf::from(var("HOME")?).join(".cache"),
        }
        .join("disk-atlas")
    };
    Some(cache.join("logs"))
}

/// Installs the subscriber and the panic hook. Called once, first thing in `main`.
pub fn init() {
    // Reported once the subscriber is up, to standard error and the ring.
    let mut file_error = None;
    if let Some(dir) = log_dir() {
        match RotatingFile::open(&dir, ROTATE_BYTES, FILES_KEPT) {
            Ok(file) => {
                let _ = FILE.set(Mutex::new(file));
            }
            Err(error) => file_error = Some((dir, error)),
        }
    }

    let stderr_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let sink_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(SINK_DEFAULT));
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_filter(stderr_filter);
    let sink = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        // GPUI's `log_err` lines have no target; the call site is what identifies them.
        .with_file(true)
        .with_line_number(true)
        .with_writer(Sink)
        .with_filter(sink_filter);
    // A subscriber may already be installed; that is fine.
    let _ = tracing_subscriber::registry()
        .with(stderr)
        .with(sink)
        .try_init();

    if let Some((dir, error)) = file_error {
        tracing::warn!(?dir, %error, "cannot open the log file; logging to standard error only");
    }
    install_panic_hook();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Disk Atlas starting");
}

/// Logs a panic, with its backtrace, to the file and the ring, then runs the default hook.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("unnamed");
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        let location = info
            .location()
            .map(|at| format!("{}:{}:{}", at.file(), at.line(), at.column()))
            .unwrap_or_default();
        tracing::error!(
            target: "panic",
            "thread '{thread}' panicked at {location}: {message}\n{backtrace}"
        );
        default(info);
    }));
}

/// The `MakeWriter` behind the file and the ring: one `LineWriter` per event, which knows the
/// event's level.
struct Sink;

impl<'a> MakeWriter<'a> for Sink {
    type Writer = LineWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LineWriter::new(Level::INFO)
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
        LineWriter::new(*meta.level())
    }
}

/// Collects one formatted event and hands it to the file and the ring when dropped.
struct LineWriter {
    level: Level,
    buf: Vec<u8>,
}

impl LineWriter {
    fn new(level: Level) -> Self {
        Self {
            level,
            buf: Vec::new(),
        }
    }
}

impl Write for LineWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LineWriter {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        if let Some(file) = FILE.get() {
            // A failed write has nowhere to be reported; the ring still has the line.
            let _ = lock(file).write(&self.buf);
        }
        let text = String::from_utf8_lossy(&self.buf);
        let text = text.trim_end_matches(['\r', '\n']).to_owned();
        ring().push(LogLine {
            level: self.level,
            text,
        });
    }
}

/// An append-only file that moves itself to `.1` (and `.1` to `.2`, and so on) when it would pass
/// `limit` bytes, keeping `kept` files in all.
struct RotatingFile {
    dir: PathBuf,
    /// `None` only while rotating, or after a reopen failed.
    file: Option<File>,
    len: u64,
    limit: u64,
    kept: usize,
}

impl RotatingFile {
    fn open(dir: &Path, limit: u64, kept: usize) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let file = Self::open_current(dir)?;
        let len = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            file: Some(file),
            len,
            limit,
            kept: kept.max(1),
        })
    }

    fn open_current(dir: &Path) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(FILE_NAME))
    }

    fn path(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.dir.join(FILE_NAME)
        } else {
            self.dir.join(format!("{FILE_NAME}.{index}"))
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let incoming = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if self.len > 0 && self.len.saturating_add(incoming) > self.limit {
            // A failed rotation (another instance holds the file, say) keeps appending to the
            // current file and tries again after another `limit` bytes.
            if self.rotate().is_err() {
                self.len = 0;
            }
        }
        if self.file.is_none() {
            self.file = Some(Self::open_current(&self.dir)?);
        }
        if let Some(file) = self.file.as_mut() {
            file.write_all(bytes)?;
        }
        self.len = self.len.saturating_add(incoming);
        Ok(())
    }

    /// Shifts `.n` to `.n+1` (dropping the oldest) and the current file to `.1`. The handle is
    /// closed first, as Windows will not rename a file another handle may block.
    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        if self.kept == 1 {
            fs::remove_file(self.path(0))?;
        } else {
            match fs::remove_file(self.path(self.kept - 1)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            for index in (0..self.kept - 1).rev() {
                let from = self.path(index);
                if from.exists() {
                    fs::rename(&from, self.path(index + 1))?;
                }
            }
        }
        self.len = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("disk-atlas-logging-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap_or_default()
    }

    #[test]
    fn rotation_keeps_three_files_and_drops_the_oldest() {
        let dir = scratch("rotate");
        let mut file = RotatingFile::open(&dir, 10, 3).expect("opens");
        for line in ["aaaaaaaa\n", "bbbbbbbb\n", "cccccccc\n", "dddddddd\n"] {
            file.write(line.as_bytes()).expect("writes");
        }
        drop(file);
        assert_eq!(read(&dir, "disk-atlas.log"), "dddddddd\n");
        assert_eq!(read(&dir, "disk-atlas.log.1"), "cccccccc\n");
        assert_eq!(read(&dir, "disk-atlas.log.2"), "bbbbbbbb\n");
        assert!(!dir.join("disk-atlas.log.3").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reopening_counts_the_existing_size() {
        let dir = scratch("reopen");
        let mut file = RotatingFile::open(&dir, 10, 3).expect("opens");
        file.write(b"12345678\n").expect("writes");
        drop(file);
        let mut file = RotatingFile::open(&dir, 10, 3).expect("reopens");
        file.write(b"abc\n").expect("writes");
        drop(file);
        assert_eq!(read(&dir, "disk-atlas.log.1"), "12345678\n");
        assert_eq!(read(&dir, "disk-atlas.log"), "abc\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ring_drops_the_oldest_and_counts_every_push() {
        let mut ring = Ring::new(2);
        for text in ["one", "two", "three"] {
            ring.push(LogLine {
                level: Level::INFO,
                text: text.into(),
            });
        }
        let held: Vec<&str> = ring.lines().iter().map(|line| line.text.as_str()).collect();
        assert_eq!(held, ["two", "three"]);
        assert_eq!(ring.pushed(), 3);
    }
}
