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

//! The archive writer (X2 S4 task B, extended by Y5 R1): zip, 7z, tar, tar.gz,
//! tar.xz and tar.zst made from host files, always into a new file (or, with a
//! split size, a new set of volumes).
//!
//! [`create`] walks the sources first (so progress has a total and the entry
//! cap is checked before a byte is written), then streams every file through a
//! metering reader into a temp file next to the destination. At the end the
//! temp file is published under the first free name (`name.zip`,
//! `name (2).zip`, ...) without ever replacing an existing file. Any error or
//! cancel removes the temp file.
//!
//! Levels, `0..=9` (clamped): 0 stores without compression where the format
//! can (zip Stored, 7z Copy, gzip level 0) and uses zstd level 1 and xz preset
//! 0; 1..=9 are deflate 1..=9 (zip, gzip), LZMA2 preset 1..=9 (7z, xz), and
//! zstd levels 1, 3, 5, 7, 9, 12, 15, 17, 19. Plain `tar` ignores the level.
//! tar.xz is compressed in parallel blocks (a standard multi-block xz stream:
//! `xz -d` reads it).
//!
//! A split size cuts the archive into volumes `name.ext.001`, `name.ext.002`,
//! ... of that many bytes (the last one shorter): the convention 7-Zip opens
//! (open the `.001`), and `cat name.ext.* > name.ext` joins them. Volumes are
//! written as they are produced, even for zip and 7z, which seek back to patch
//! their headers: the splitter maps every offset to its volume, so nothing is
//! written twice and no unsplit copy exists on disk.
//!
//! 7z archives are non-solid (one folder per file): the reader opens any entry
//! by decoding only that file, so memory stays bounded by one LZMA2 dictionary
//! whatever the archive size. With a password the 7z content is AES-256
//! encrypted and so is the header, so file names are hidden too. Zip uses
//! AES-256 per entry (names stay visible, as the format has it). Zip times are
//! written in UTC.

use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Limits, ProgressFn};
use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};

/// The formats [`create`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WriteFormat {
    Zip,
    SevenZ,
    /// Plain `.tar`, no compression.
    Tar,
    TarGz,
    TarXz,
    TarZst,
}

impl WriteFormat {
    /// The file extension without the dot: `zip`, `7z`, `tar`, `tar.gz`, `tar.xz` or `tar.zst`.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
        }
    }
}

/// How an archive is made.
#[derive(Clone)]
#[non_exhaustive]
pub struct CreateOptions {
    /// Compression level, 0 (none where the format can) to 9; larger values are clamped.
    pub level: u8,
    /// Encrypts zip and 7z with AES-256. Empty means none. The tar formats refuse one.
    pub password: Option<String>,
    /// Cut the archive into volumes of this many bytes (`name.ext.001`, `.002`, ...).
    /// `None` makes one file. Smaller than [`MIN_SPLIT`] or needing more than
    /// [`MAX_VOLUMES`] volumes is a limit error.
    pub split: Option<u64>,
    /// Bytes read so far and the total; returns `false` to cancel.
    pub progress: Option<ProgressFn>,
    /// Most entries (files and folders); more is a limit error before anything is written.
    pub max_entries: u64,
}

impl Default for CreateOptions {
    fn default() -> Self {
        Self {
            level: 6,
            password: None,
            split: None,
            progress: None,
            max_entries: Limits::default().max_entries,
        }
    }
}

impl std::fmt::Debug for CreateOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateOptions")
            .field("level", &self.level)
            .field("password", &self.password.is_some())
            .field("split", &self.split)
            .field("progress", &self.progress.is_some())
            .field("max_entries", &self.max_entries)
            .finish()
    }
}

/// What [`create`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CreateResult {
    /// The archive's real path (`dest`, or `dest` with " (2)" and so on).
    pub path: PathBuf,
    /// Volumes written: 1 unless a split size was given.
    pub volumes: u32,
    /// Files stored (folders not counted).
    pub files: u64,
    /// Uncompressed bytes stored.
    pub bytes: u64,
}

/// One thing to store.
struct Item {
    path: PathBuf,
    /// Archive name with `/` separators; folders have no trailing slash here.
    name: String,
    dir: bool,
    size: u64,
    mtime: Option<SystemTime>,
    mode: Option<u32>,
}

/// An io error as an engine error; an engine error carried inside (a cancel
/// raised in a reader and passed through an encoder) comes out unchanged.
fn path_err(op: &'static str, path: &Path, e: io::Error) -> Error {
    if e.get_ref().is_some_and(|inner| inner.is::<Error>()) {
        return match e.into_inner().map(|inner| inner.downcast::<Error>()) {
            Some(Ok(error)) => *error,
            _ => Error::unsupported("archive write failed"),
        };
    }
    Error::io(
        IoContext::Path {
            op,
            path: path.to_owned(),
        },
        e,
    )
}

fn limit_err(what: &'static str, limit: u64) -> Error {
    Corruption::new(
        "archive writer",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

/// Makes an archive of `sources` at `dest` (or the first free variant of it).
/// See the module docs for levels, passwords and the no-overwrite rule.
pub fn create(
    format: WriteFormat,
    sources: &[PathBuf],
    dest: &Path,
    opts: &CreateOptions,
) -> Result<CreateResult> {
    let password = opts.password.as_deref().filter(|p| !p.is_empty());
    if password.is_some()
        && matches!(
            format,
            WriteFormat::Tar | WriteFormat::TarGz | WriteFormat::TarXz | WriteFormat::TarZst
        )
    {
        return Err(Error::unsupported(
            "tar archives cannot be password protected",
        ));
    }
    if let Some(size) = opts.split
        && size < MIN_SPLIT
    {
        return Err(limit_err("split size (bytes, at least)", MIN_SPLIT));
    }
    let Some(dest_name) = dest.file_name() else {
        return Err(path_err(
            "creating",
            dest,
            io::Error::new(io::ErrorKind::InvalidInput, "the destination has no name"),
        ));
    };
    let dir = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !dir.is_dir() {
        return Err(path_err(
            "creating",
            dir,
            io::Error::new(io::ErrorKind::NotFound, "the destination folder is missing"),
        ));
    }
    let level = u32::from(opts.level.min(9));

    let items = walk(sources, dir, dest_name, opts.max_entries)?;
    let total: u64 = items.iter().map(|i| i.size).sum();
    let files = items.iter().filter(|i| !i.dir).count() as u64;
    let meter = Meter {
        done: Cell::new(0),
        reported: Cell::new(0),
        total,
        progress: opts.progress.clone(),
        cancelled: Cell::new(false),
    };

    let (temp_path, file) = create_temp(dir, dest_name, opts.split.is_some())?;
    let guard = TempGuard {
        base: Some(temp_path.clone()),
        split: opts.split.is_some(),
    };
    let volumes = Volumes::new(temp_path, file, opts.split);
    let written = match write_archive(format, level, password, &items, &meter, volumes) {
        Ok(n) => n,
        Err(e) => {
            return Err(if meter.cancelled.get() {
                Error::Cancelled
            } else {
                e
            });
        }
    };
    meter.report();
    let path = guard.publish(dest, format, written)?;
    Ok(CreateResult {
        path,
        volumes: written,
        files,
        bytes: total,
    })
}

/// The smallest volume a split may ask for.
pub const MIN_SPLIT: u64 = 64 * 1024;

/// The most volumes one archive may have (`.001` to `.9999`).
pub const MAX_VOLUMES: u32 = 9999;

// ---- walking ----

fn walk(sources: &[PathBuf], dir: &Path, dest_name: &OsStr, max_entries: u64) -> Result<Vec<Item>> {
    // The destination is never stored: the archive may sit inside a source folder.
    let dest_canon = dir.canonicalize().ok().map(|d| d.join(dest_name));
    let dest_lower = dest_name.to_string_lossy().to_lowercase();
    let mut items: Vec<Item> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    // Pre-order depth-first with sorted children; the stack holds what is left.
    let mut roots: Vec<(PathBuf, String)> = Vec::new();
    for source in sources {
        let Some(file_name) = source.file_name() else {
            return Err(path_err(
                "reading",
                source,
                io::Error::new(io::ErrorKind::InvalidInput, "the source has no name"),
            ));
        };
        let md = std::fs::symlink_metadata(source).map_err(|e| path_err("reading", source, e))?;
        let name = unique_root(&mut taken, &file_name.to_string_lossy(), md.is_dir());
        roots.push((source.clone(), name));
    }
    let mut stack: Vec<(PathBuf, String)> = roots.into_iter().rev().collect();
    while let Some((path, name)) = stack.pop() {
        let md = std::fs::symlink_metadata(&path).map_err(|e| path_err("reading", &path, e))?;
        let ft = md.file_type();
        if ft.is_symlink() || !(ft.is_dir() || ft.is_file()) {
            continue;
        }
        if ft.is_file()
            && name.to_lowercase().ends_with(&dest_lower)
            && dest_canon.is_some()
            && path.canonicalize().ok() == dest_canon
        {
            continue;
        }
        if items.len() as u64 >= max_entries {
            return Err(limit_err("entries", max_entries));
        }
        items.push(Item {
            path: path.clone(),
            name: name.clone(),
            dir: ft.is_dir(),
            size: if ft.is_file() { md.len() } else { 0 },
            mtime: md.modified().ok(),
            mode: unix_mode(&md),
        });
        if ft.is_dir() {
            let mut children: Vec<OsString> = Vec::new();
            for entry in std::fs::read_dir(&path).map_err(|e| path_err("listing", &path, e))? {
                let entry = entry.map_err(|e| path_err("listing", &path, e))?;
                children.push(entry.file_name());
            }
            children.sort();
            for child in children.into_iter().rev() {
                let child_name = format!("{name}/{}", child.to_string_lossy());
                stack.push((crate::fs::native::exact_path(path.join(&child)), child_name));
            }
        }
    }
    Ok(items)
}

/// The name a source gets at the archive root: its own, or "name (2).ext".
fn unique_root(taken: &mut HashSet<String>, name: &str, is_dir: bool) -> String {
    let split = if is_dir {
        name.len()
    } else {
        name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len())
    };
    let (base, ext) = name.split_at(split);
    let mut candidate = name.to_owned();
    let mut n = 2u32;
    while !taken.insert(candidate.to_lowercase()) {
        candidate = format!("{base} ({n}){ext}");
        n = n.saturating_add(1);
    }
    candidate
}

#[cfg(unix)]
fn unix_mode(md: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(md.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn unix_mode(_: &std::fs::Metadata) -> Option<u32> {
    None
}

// ---- progress and cancel ----

struct Meter {
    done: Cell<u64>,
    reported: Cell<u64>,
    total: u64,
    progress: Option<ProgressFn>,
    cancelled: Cell<bool>,
}

/// Progress is reported at least every this many bytes.
const REPORT_EVERY: u64 = 256 * 1024;

impl Meter {
    /// Calls the callback; `false` means cancel (and is remembered).
    fn report(&self) -> bool {
        self.reported.set(self.done.get());
        if let Some(p) = &self.progress
            && !p(self.done.get(), Some(self.total))
        {
            self.cancelled.set(true);
            return false;
        }
        true
    }

    fn start_file(&self) -> Result<()> {
        if self.report() {
            Ok(())
        } else {
            Err(Error::Cancelled)
        }
    }
}

/// Reads a source file, counting bytes and reporting progress.
struct MeterReader<'a, R> {
    inner: R,
    meter: &'a Meter,
}

impl<R: Read> Read for MeterReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let m = self.meter;
        if m.cancelled.get() {
            return Err(io::Error::other(Error::Cancelled));
        }
        let n = self.inner.read(buf)?;
        m.done.set(m.done.get().saturating_add(n as u64));
        if m.done.get().saturating_sub(m.reported.get()) >= REPORT_EVERY && !m.report() {
            return Err(io::Error::other(Error::Cancelled));
        }
        Ok(n)
    }
}

// ---- temp file and publishing ----

static TEMP_N: AtomicU32 = AtomicU32::new(0);

/// `base` for a single file, `base.001` ... for volume `n` (1-based) of a split set.
fn volume_path(base: &Path, split: bool, n: u32) -> PathBuf {
    if !split {
        return base.to_owned();
    }
    let mut name = base.as_os_str().to_owned();
    name.push(format!(".{n:03}"));
    PathBuf::from(name)
}

/// Creates the temp file (its first volume when split). Returns the base temp path, which
/// is the file itself unless split.
fn create_temp(dir: &Path, dest_name: &OsStr, split: bool) -> Result<(PathBuf, File)> {
    for _ in 0..1000 {
        let mut name = OsString::from(".");
        name.push(dest_name);
        name.push(format!(
            ".{}-{}.partial",
            std::process::id(),
            TEMP_N.fetch_add(1, Ordering::Relaxed)
        ));
        let base = dir.join(name);
        let path = volume_path(&base, split, 1);
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((base, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(path_err("creating", &path, e)),
        }
    }
    Err(path_err(
        "creating",
        dir,
        io::Error::new(io::ErrorKind::AlreadyExists, "no free temp name"),
    ))
}

/// Removes the temp file unless it was published.
struct TempGuard {
    base: Option<PathBuf>,
    split: bool,
}

impl TempGuard {
    /// Gives the temp file (or every volume) its final name without replacing anything.
    fn publish(mut self, dest: &Path, format: WriteFormat, volumes: u32) -> Result<PathBuf> {
        let Some(mut temp) = self.base.take() else {
            return Err(Error::unsupported("archive already published"));
        };
        if self.split && volumes == 1 {
            // Everything fit in one volume: it is the plain archive, not "name.ext.001".
            temp = volume_path(&temp, true, 1);
            self.split = false;
        }
        let result = publish(&temp, self.split, volumes, dest, format);
        if result.is_err() {
            remove_temps(&temp, self.split);
        }
        result
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(p) = self.base.take() {
            remove_temps(&p, self.split);
        }
    }
}

/// Removes the temp file, or every temp volume (they are numbered without gaps).
fn remove_temps(base: &Path, split: bool) {
    if !split {
        let _ = std::fs::remove_file(base);
        return;
    }
    for n in 1..=MAX_VOLUMES + 1 {
        if std::fs::remove_file(volume_path(base, true, n)).is_err() {
            break;
        }
    }
}

const MAX_CANDIDATES: u32 = 10_000;

/// Links one temp file under `target` without replacing anything. `Ok(false)` when the
/// name is taken.
fn link_new(temp: &Path, target: &Path) -> Result<bool> {
    // A hard link cannot replace a file: it fails when the name is taken.
    match std::fs::hard_link(temp, target) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => {
            // No hard links on this volume: rename, once the name is seen free.
            if target.symlink_metadata().is_ok() {
                return Ok(false);
            }
            match std::fs::rename(temp, target) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
                Err(e) => Err(path_err("renaming", target, e)),
            }
        }
    }
}

/// Takes placed volumes back out: a hard-linked one is just unlinked, a renamed one (no hard
/// links on the volume) goes back to its temp name so a later candidate can still use it.
fn undo_placed(placed: &[(PathBuf, PathBuf)]) {
    for (from, target) in placed {
        if from.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(target);
        } else {
            let _ = std::fs::rename(target, from);
        }
    }
}

/// Publishes the temp file, or the whole set of `volumes` temp volumes, under the first free
/// name. A set is published all or nothing: when a volume name turns out taken (or a link
/// fails) the ones already placed are removed again and the next candidate is tried.
fn publish(
    temp: &Path,
    split: bool,
    volumes: u32,
    dest: &Path,
    format: WriteFormat,
) -> Result<PathBuf> {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = format!(".{}", format.extension());
    // ASCII-only comparison on a char boundary: `split_at` below cannot panic.
    let cut = name
        .len()
        .checked_sub(ext.len())
        .filter(|&at| {
            name.get(at..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(&ext))
        })
        .unwrap_or(name.len());
    let (base, suffix) = name.split_at(cut);
    for n in 1..=MAX_CANDIDATES {
        let candidate = if n == 1 {
            dest.to_owned()
        } else {
            dest.with_file_name(format!("{base} ({n}){suffix}"))
        };
        if !split {
            if link_new(temp, &candidate)? {
                let _ = std::fs::remove_file(temp);
                return Ok(candidate);
            }
            continue;
        }
        // Every name of the set must be free before any is taken.
        if (1..=volumes).any(|v| volume_path(&candidate, true, v).symlink_metadata().is_ok()) {
            continue;
        }
        let mut placed: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut clash = false;
        for v in 1..=volumes {
            let target = volume_path(&candidate, true, v);
            let from = volume_path(temp, true, v);
            match link_new(&from, &target) {
                Ok(true) => placed.push((from, target)),
                Ok(false) => {
                    clash = true;
                    break;
                }
                Err(e) => {
                    undo_placed(&placed);
                    return Err(e);
                }
            }
        }
        if clash {
            undo_placed(&placed);
            continue;
        }
        remove_temps(temp, true);
        return Ok(volume_path(&candidate, true, 1));
    }
    Err(path_err(
        "creating",
        dest,
        io::Error::new(io::ErrorKind::AlreadyExists, "no free archive name"),
    ))
}

// ---- writing ----

/// Where the walked items go.
trait Sink {
    fn dir(&mut self, item: &Item) -> Result<()>;
    fn file(&mut self, item: &Item, data: &mut dyn Read) -> Result<()>;
}

fn drive(items: &[Item], meter: &Meter, sink: &mut dyn Sink) -> Result<()> {
    for item in items {
        if item.dir {
            sink.dir(item)?;
        } else {
            meter.start_file()?;
            let file = File::open(&item.path).map_err(|e| path_err("reading", &item.path, e))?;
            let mut reader = MeterReader { inner: file, meter };
            sink.file(item, &mut reader)?;
        }
    }
    Ok(())
}

/// The archive's output: one file, or a set of equal volumes behind one seekable stream.
///
/// Zip and 7z write their headers by seeking back, so a split cannot simply roll over to the
/// next file: every offset maps to (volume, offset in it) and a seek back lands in the
/// right volume. Only the current volume is open, so thousands of volumes cost no handles.
struct Volumes {
    base: PathBuf,
    /// Volume size; `None` is one file.
    size: Option<u64>,
    /// Volumes created so far.
    count: u32,
    /// The open volume (0-based index) and its handle.
    current: Option<(u32, File)>,
    pos: u64,
    len: u64,
}

impl Volumes {
    fn new(base: PathBuf, first: File, size: Option<u64>) -> Self {
        Self {
            base,
            size,
            count: 1,
            current: Some((0, first)),
            pos: 0,
            len: 0,
        }
    }

    fn split(&self) -> bool {
        self.size.is_some()
    }

    /// The volume holding `pos` and the offset inside it.
    fn locate(&self, pos: u64) -> (u64, u64) {
        match self.size {
            Some(size) => (
                pos.checked_div(size).unwrap_or(0),
                pos.checked_rem(size).unwrap_or(0),
            ),
            None => (0, pos),
        }
    }

    /// Makes `index` the open volume, creating it when it is the next one.
    fn open(&mut self, index: u64) -> io::Result<&mut File> {
        if self
            .current
            .as_ref()
            .is_none_or(|(i, _)| u64::from(*i) != index)
        {
            let n = u32::try_from(index)
                .ok()
                .and_then(|i| i.checked_add(1))
                .filter(|&n| n <= MAX_VOLUMES)
                .ok_or_else(|| io::Error::other(limit_err("volumes", u64::from(MAX_VOLUMES))))?;
            let path = volume_path(&self.base, self.split(), n);
            let mut o = OpenOptions::new();
            o.read(true).write(true);
            let file = if n == self.count.saturating_add(1) {
                self.count = n;
                o.create_new(true).open(&path)?
            } else if n <= self.count {
                o.open(&path)?
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "write past the end of the last volume",
                ));
            };
            // A volume left behind is synced when it is closed, not at the end.
            if let Some((_, old)) = self.current.take() {
                old.sync_all()?;
            }
            self.current = Some((n.saturating_sub(1), file));
        }
        match self.current.as_mut() {
            Some((_, f)) => Ok(f),
            None => Err(io::Error::other("no open volume")),
        }
    }

    /// Syncs the last volume and returns how many there are.
    fn finish(mut self) -> io::Result<u32> {
        if let Some((_, f)) = self.current.take() {
            f.sync_all()?;
        }
        Ok(self.count)
    }
}

impl Write for Volumes {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let (index, offset) = self.locate(self.pos);
        let room = match self.size {
            Some(size) => size.saturating_sub(offset),
            None => u64::MAX,
        };
        let take = usize::try_from(room).map_or(buf.len(), |r| r.min(buf.len()));
        let chunk = buf.get(..take).unwrap_or(buf);
        let file = self.open(index)?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(chunk)?;
        self.pos = self.pos.saturating_add(chunk.len() as u64);
        self.len = self.len.max(self.pos);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.current.as_mut() {
            Some((_, f)) => f.flush(),
            None => Ok(()),
        }
    }
}

impl Seek for Volumes {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let new = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
        };
        match new {
            Some(p) => {
                self.pos = p;
                Ok(p)
            }
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before the start of the archive",
            )),
        }
    }
}

/// Flushes the buffer through to the output and syncs it; returns the volume count.
fn finish_file(w: BufWriter<Volumes>) -> Result<u32> {
    let here = Path::new("archive");
    let out = w
        .into_inner()
        .map_err(|e| path_err("writing", here, e.into_error()))?;
    out.finish().map_err(|e| path_err("writing", here, e))
}

const OUT_BUF: usize = 256 * 1024;

fn write_archive(
    format: WriteFormat,
    level: u32,
    password: Option<&str>,
    items: &[Item],
    meter: &Meter,
    volumes: Volumes,
) -> Result<u32> {
    let out = BufWriter::with_capacity(OUT_BUF, volumes);
    let here = Path::new("archive");
    let io = |e| path_err("writing", here, e);
    match format {
        WriteFormat::Zip => {
            let mut sink = ZipSink {
                w: zip::ZipWriter::new(out),
                level,
                password,
            };
            drive(items, meter, &mut sink)?;
            finish_file(sink.w.finish().map_err(zip_err)?)
        }
        WriteFormat::SevenZ => {
            use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
            use sevenz_rust2::{ArchiveWriter, EncoderConfiguration, EncoderMethod, Password};
            let mut w = ArchiveWriter::new(out).map_err(sevenz_err)?;
            let content: EncoderConfiguration = if level == 0 {
                EncoderMethod::COPY.into()
            } else {
                Lzma2Options::from_level(level).into()
            };
            match password {
                Some(pw) => {
                    w.set_content_methods(vec![
                        AesEncoderOptions::new(Password::new(pw)).into(),
                        content,
                    ]);
                    w.set_encrypt_header(true);
                }
                None => {
                    w.set_content_methods(vec![content]);
                }
            }
            let mut sink = SevenSink { w };
            drive(items, meter, &mut sink)?;
            finish_file(sink.w.finish().map_err(io)?)
        }
        WriteFormat::Tar => {
            let mut sink = TarSink {
                b: tar::Builder::new(out),
            };
            drive(items, meter, &mut sink)?;
            finish_file(sink.b.into_inner().map_err(io)?)
        }
        WriteFormat::TarXz => {
            use lzma_rust2::{XzOptions, XzWriterMt};
            let mut options = XzOptions::with_preset(level);
            // Blocks of three dictionaries (as `xz -T` does), at least 1 MiB: each block is
            // compressed on its own thread, so the memory held is bounded by workers x block.
            let block = (u64::from(options.lzma_options.dict_size) * 3).clamp(1 << 20, 64 << 20);
            options.set_block_size(std::num::NonZeroU64::new(block));
            let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
            let enc =
                XzWriterMt::new(out, options, u32::try_from(workers).unwrap_or(2)).map_err(io)?;
            let mut sink = TarSink {
                b: tar::Builder::new(enc),
            };
            drive(items, meter, &mut sink)?;
            let enc = sink.b.into_inner().map_err(io)?;
            finish_file(enc.finish().map_err(io)?)
        }
        WriteFormat::TarGz => {
            let enc = flate2::write::GzEncoder::new(out, flate2::Compression::new(level));
            let mut sink = TarSink {
                b: tar::Builder::new(enc),
            };
            drive(items, meter, &mut sink)?;
            let enc = sink.b.into_inner().map_err(io)?;
            finish_file(enc.finish().map_err(io)?)
        }
        WriteFormat::TarZst => {
            // Level 0 is zstd 1; 1..=9 spread over zstd's 1..=19.
            const ZSTD: [i32; 10] = [1, 1, 3, 5, 7, 9, 12, 15, 17, 19];
            let enc = zstd::stream::write::Encoder::new(
                out,
                ZSTD.get(level.min(9) as usize).copied().unwrap_or(3),
            )
            .map_err(io)?;
            let mut sink = TarSink {
                b: tar::Builder::new(enc),
            };
            drive(items, meter, &mut sink)?;
            let enc = sink.b.into_inner().map_err(io)?;
            finish_file(enc.finish().map_err(io)?)
        }
    }
}

fn zip_err(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(e) => path_err("writing", Path::new("archive"), e),
        other => Error::unsupported(format!("zip writer: {other}")),
    }
}

fn sevenz_err(e: sevenz_rust2::Error) -> Error {
    match e {
        sevenz_rust2::Error::Io(e, _) => path_err("writing", Path::new("archive"), e),
        other => Error::unsupported(format!("7z writer: {other}")),
    }
}

/// Copies with a big buffer.
fn copy(r: &mut dyn Read, w: &mut dyn Write) -> io::Result<()> {
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        w.write_all(buf.get(..n).unwrap_or_default())?;
    }
}

fn secs(t: Option<SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

// -- zip --

struct ZipSink<'p> {
    w: zip::ZipWriter<BufWriter<Volumes>>,
    level: u32,
    password: Option<&'p str>,
}

/// UTC civil date and time from unix seconds (Howard Hinnant's algorithm).
#[allow(clippy::arithmetic_side_effects)] // bounded calendar math on a u64 of seconds, no disk input
fn civil(secs: u64) -> Option<(u16, u8, u8, u8, u8, u8)> {
    let days = i64::try_from(secs / 86_400).ok()?;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u8::try_from(doy - (153 * mp + 2) / 5 + 1).ok()?;
    let month = u8::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).ok()?;
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some((
        u16::try_from(year).ok()?,
        month,
        day,
        u8::try_from(rem / 3600).ok()?,
        u8::try_from(rem % 3600 / 60).ok()?,
        u8::try_from(rem % 60).ok()?,
    ))
}

impl ZipSink<'_> {
    fn options(item: &Item) -> zip::write::SimpleFileOptions {
        let mut o = zip::write::SimpleFileOptions::default();
        if let Some((y, mo, d, h, mi, s)) = civil(secs(item.mtime))
            && let Ok(t) = zip::DateTime::from_date_and_time(y, mo, d, h, mi, s)
        {
            o = o.last_modified_time(t);
        }
        if let Some(mode) = item.mode {
            o = o.unix_permissions(mode);
        }
        o
    }
}

impl Sink for ZipSink<'_> {
    fn dir(&mut self, item: &Item) -> Result<()> {
        self.w
            .add_directory(&item.name, Self::options(item))
            .map_err(zip_err)
    }

    fn file(&mut self, item: &Item, data: &mut dyn Read) -> Result<()> {
        use zip::CompressionMethod::{Deflated, Stored};
        let mut o = Self::options(item)
            .compression_method(if self.level == 0 { Stored } else { Deflated })
            .large_file(item.size >= 1 << 31);
        if self.level > 0 {
            o = o.compression_level(Some(i64::from(self.level)));
        }
        match self.password {
            Some(pw) => {
                let o = o.with_aes_encryption(zip::AesMode::Aes256, pw);
                self.w.start_file(&item.name, o).map_err(zip_err)?;
            }
            None => self.w.start_file(&item.name, o).map_err(zip_err)?,
        }
        copy(data, &mut self.w).map_err(|e| path_err("writing", &item.path, e))
    }
}

// -- 7z --

struct SevenSink {
    w: sevenz_rust2::ArchiveWriter<BufWriter<Volumes>>,
}

impl SevenSink {
    fn entry(item: &Item) -> sevenz_rust2::ArchiveEntry {
        let mut e = if item.dir {
            sevenz_rust2::ArchiveEntry::new_directory(&item.name)
        } else {
            sevenz_rust2::ArchiveEntry::new_file(&item.name)
        };
        if let Some(t) = item.mtime
            && let Ok(nt) = sevenz_rust2::NtTime::try_from(t)
        {
            e.has_last_modified_date = true;
            e.last_modified_date = nt;
        }
        if let Some(mode) = item.mode {
            // p7zip's convention: unix mode in the high 16 bits, flagged by 0x8000.
            e.has_windows_attributes = true;
            e.windows_attributes = (mode << 16) | 0x8000 | if item.dir { 0x10 } else { 0x20 };
        }
        e
    }
}

impl Sink for SevenSink {
    fn dir(&mut self, item: &Item) -> Result<()> {
        self.w
            .push_archive_entry(Self::entry(item), None::<&[u8]>)
            .map(|_| ())
            .map_err(sevenz_err)
    }

    fn file(&mut self, item: &Item, data: &mut dyn Read) -> Result<()> {
        self.w
            .push_archive_entry(Self::entry(item), Some(data))
            .map(|_| ())
            .map_err(sevenz_err)
    }
}

// -- tar --

struct TarSink<W: Write> {
    b: tar::Builder<W>,
}

impl<W: Write> TarSink<W> {
    fn header(item: &Item, size: u64) -> tar::Header {
        let mut h = tar::Header::new_gnu();
        h.set_size(size);
        h.set_mtime(secs(item.mtime));
        h.set_mode(item.mode.unwrap_or(if item.dir { 0o755 } else { 0o644 }));
        h.set_entry_type(if item.dir {
            tar::EntryType::Directory
        } else {
            tar::EntryType::Regular
        });
        h
    }
}

impl<W: Write> Sink for TarSink<W> {
    fn dir(&mut self, item: &Item) -> Result<()> {
        let mut h = Self::header(item, 0);
        self.b
            .append_data(&mut h, format!("{}/", item.name), io::empty())
            .map_err(|e| path_err("writing", &item.path, e))
    }

    fn file(&mut self, item: &Item, data: &mut dyn Read) -> Result<()> {
        // The header's size is fixed before the bytes are read: a file that
        // changed size meanwhile is an error, never a corrupt archive.
        let mut h = Self::header(item, item.size);
        let mut counted = 0u64;
        let reader = CountRead {
            inner: data.take(item.size),
            n: &mut counted,
        };
        self.b
            .append_data(&mut h, &item.name, reader)
            .map_err(|e| path_err("writing", &item.path, e))?;
        if counted != item.size {
            return Err(path_err(
                "reading",
                &item.path,
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file changed while reading",
                ),
            ));
        }
        Ok(())
    }
}

struct CountRead<'a, R> {
    inner: R,
    n: &'a mut u64,
}

impl<R: Read> Read for CountRead<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        *self.n = self.n.saturating_add(n as u64);
        Ok(n)
    }
}
