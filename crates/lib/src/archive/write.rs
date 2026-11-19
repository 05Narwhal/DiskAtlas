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

//! The archive writer (X2 S4 task B): zip, 7z, tar.gz and tar.zst made from
//! host files, always into a new file.
//!
//! [`create`] walks the sources first (so progress has a total and the entry
//! cap is checked before a byte is written), then streams every file through a
//! metering reader into a temp file next to the destination. At the end the
//! temp file is published under the first free name (`name.zip`,
//! `name (2).zip`, ...) without ever replacing an existing file. Any error or
//! cancel removes the temp file.
//!
//! Levels, `0..=9` (clamped): 0 stores without compression where the format
//! can (zip Stored, 7z Copy, gzip level 0) and uses zstd level 1; 1..=9 are
//! deflate 1..=9 (zip, gzip), LZMA2 preset 1..=9 (7z), and zstd levels
//! 1, 3, 5, 7, 9, 12, 15, 17, 19.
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
use std::io::{self, BufWriter, Read, Write};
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
    TarGz,
    TarZst,
}

impl WriteFormat {
    /// The file extension without the dot: `zip`, `7z`, `tar.gz` or `tar.zst`.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::TarGz => "tar.gz",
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
    /// Encrypts zip and 7z with AES-256. Empty means none. tar.gz and tar.zst refuse one.
    pub password: Option<String>,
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
    if password.is_some() && matches!(format, WriteFormat::TarGz | WriteFormat::TarZst) {
        return Err(Error::unsupported(
            "tar.gz and tar.zst archives cannot be password protected",
        ));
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

    let (temp_path, file) = create_temp(dir, dest_name)?;
    let guard = TempGuard(Some(temp_path));
    if let Err(e) = write_archive(format, level, password, &items, &meter, file) {
        return Err(if meter.cancelled.get() {
            Error::Cancelled
        } else {
            e
        });
    }
    meter.report();
    let path = guard.publish(dest, format)?;
    Ok(CreateResult {
        path,
        files,
        bytes: total,
    })
}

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
                stack.push((path.join(&child), child_name));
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

fn create_temp(dir: &Path, dest_name: &OsStr) -> Result<(PathBuf, File)> {
    for _ in 0..1000 {
        let mut name = OsString::from(".");
        name.push(dest_name);
        name.push(format!(
            ".{}-{}.partial",
            std::process::id(),
            TEMP_N.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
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
struct TempGuard(Option<PathBuf>);

impl TempGuard {
    /// Gives the temp file its final name without replacing anything.
    fn publish(mut self, dest: &Path, format: WriteFormat) -> Result<PathBuf> {
        let Some(temp) = self.0.take() else {
            return Err(Error::unsupported("archive already published"));
        };
        let result = publish(&temp, dest, format);
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

const MAX_CANDIDATES: u32 = 10_000;

fn publish(temp: &Path, dest: &Path, format: WriteFormat) -> Result<PathBuf> {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = format!(".{}", format.extension());
    // ASCII-only comparison on a char boundary: `split_at` below cannot panic.
    let split = name
        .len()
        .checked_sub(ext.len())
        .filter(|&at| {
            name.get(at..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(&ext))
        })
        .unwrap_or(name.len());
    let (base, suffix) = name.split_at(split);
    for n in 1..=MAX_CANDIDATES {
        let candidate = if n == 1 {
            dest.to_owned()
        } else {
            dest.with_file_name(format!("{base} ({n}){suffix}"))
        };
        // A hard link cannot replace a file: it fails when the name is taken.
        match std::fs::hard_link(temp, &candidate) {
            Ok(()) => {
                let _ = std::fs::remove_file(temp);
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => {
                // No hard links on this volume: rename, once the name is seen free.
                if candidate.symlink_metadata().is_ok() {
                    continue;
                }
                match std::fs::rename(temp, &candidate) {
                    Ok(()) => return Ok(candidate),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(path_err("renaming", &candidate, e)),
                }
            }
        }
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

/// Flushes the buffer through to the file and syncs it.
fn finish_file(w: BufWriter<File>) -> Result<()> {
    let here = Path::new("archive");
    let file = w
        .into_inner()
        .map_err(|e| path_err("writing", here, e.into_error()))?;
    file.sync_all().map_err(|e| path_err("writing", here, e))
}

const OUT_BUF: usize = 256 * 1024;

fn write_archive(
    format: WriteFormat,
    level: u32,
    password: Option<&str>,
    items: &[Item],
    meter: &Meter,
    file: File,
) -> Result<()> {
    let out = BufWriter::with_capacity(OUT_BUF, file);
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
    w: zip::ZipWriter<BufWriter<File>>,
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
    w: sevenz_rust2::ArchiveWriter<BufWriter<File>>,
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
