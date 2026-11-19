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

//! RAR 4 and RAR 5 reader on a vendored libarchive (BSD licensed; never
//! unrar). Read-only: libarchive's RAR readers cannot write.
//!
//! One libarchive handle walks the headers to build the tree; opening an entry
//! uses a fresh handle that walks to that entry by its header ordinal and
//! streams its data through the shared [`Guard`] into the extraction cache. A
//! handle is used by one thread for one operation and is freed by the
//! [`Handle`] guard; the callback state is owned on the Rust side and outlives
//! the handle. Every callback is wrapped in `catch_unwind` and reports a
//! failure to libarchive; nothing unwinds across the FFI boundary.
//!
//! What libarchive 3.8.11 allocates from values in an archive, and what bounds
//! it (audited 2026-11-19; line numbers are in the vendored sources):
//!
//! * RAR4, `archive_read_support_format_rar.c`: a PPMd block sets the model
//!   size to `(byte + 1) << 20`, at most 256 MiB (2334), allocated at 2377. The
//!   value comes from the compressed stream, so it cannot be checked before
//!   libarchive sees it, and `Limits::xz_memory_kib` does not bound it. The
//!   LZSS window is at most 4 MiB (`DICTIONARY_MAX_SIZE`, 2559-2568). The
//!   output buffer is 128 KiB (`UNP_BUFFER_SIZE`, 3192). A file name is at most
//!   128 KiB (1543-1545, the name size is a 16-bit field); a symbolic link
//!   target at most 1 MiB (1974). A VM filter program is at most 64 KiB (3353)
//!   plus 8 KiB of globals (3378). The per-part offset table (1701) grows by
//!   one small record per split header.
//! * RAR5, `archive_read_support_format_rar5.c`: the window is
//!   `128 KiB << (0..15)` but a header declaring more than 64 MiB is refused
//!   (1977-1983, so RAR7 dictionaries beyond 64 MiB are an error); the window
//!   and the filter output buffer are one `calloc` of that size each (2736,
//!   2739), 128 MiB at most. A filter block is at most 4 MiB (3221, 685). A
//!   block spanning volumes allocates its 24-bit size + 8 (3112, 3710), 16 MiB
//!   at most. A header is at most 2 MiB (`MAX_HEADER_SIZE`, 2459, 1883) and a
//!   name at most 8 KiB (101).
//!
//! So a hostile archive makes libarchive allocate about 260 MiB at most (RAR4
//! PPMd) or 150 MiB (RAR5) per open handle. Neither can be lowered from here.
//!
//! Not bounded by libarchive and bounded here: the decoded output (every byte
//! read goes through a [`Guard`]), the number of entries (`max_entries`), the
//! sum of declared sizes (checked as the headers go by, because walking the
//! headers of a *solid* RAR5 archive decodes the data of every entry), and every
//! name (`index.rs`).
//!
//! Known limits of libarchive's readers, reported rather than worked around:
//! RAR4 solid archives fail at the first solid entry ("RAR solid archive
//! support unavailable", rar.c 1432-1437); RAR5 solid archives work (their data
//! is decoded in skip mode); encrypted entries are listed but cannot be read;
//! encrypted headers cannot be listed; only the first volume of a multi-volume
//! set is opened, so an entry that continues in the next volume fails.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::{self, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use disk_atlas_libarchive_sys as ffi;

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::stream::{CHUNK, Guard, Input, SourceReader, copy_all, from_io};
use super::{Backend, Opened, Rec, Shared};
use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::fs::{NodeKind, Timestamp};
use crate::io::block::BlockSource;

fn corrupt(what: &'static str) -> Error {
    Corruption::new(
        "RAR archive",
        Location::Unspecified,
        CorruptKind::Other(what),
    )
    .into()
}

fn limit_error(what: &'static str, limit: u64) -> Error {
    Corruption::new(
        "RAR archive",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

fn encrypted_error() -> Error {
    Error::unsupported("encrypted RAR archives and entries (the RAR reader cannot decrypt)")
}

/// State the callbacks of one handle work on. Owned by [`Handle`].
struct CbState {
    reader: SourceReader,
    /// Length of the archive, for the skip callback.
    len: u64,
    /// The block handed to libarchive; valid until the next read callback.
    buf: Vec<u8>,
    /// The first failure a callback met (a read error from the source).
    error: Option<Error>,
}

/// Runs `f` on the callback state behind `data`; a panic or a null pointer is a failure.
///
/// # Safety
///
/// `data` is null or the pointer [`Handle::open`] passed to libarchive: a live
/// `CbState` that only this handle's callbacks touch while libarchive runs.
unsafe fn guarded<T>(data: *mut c_void, failure: T, f: impl FnOnce(&mut CbState) -> T) -> T {
    let state = data.cast::<CbState>();
    if state.is_null() {
        return failure;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: see the function's contract; libarchive does not run two callbacks at once.
        f(unsafe { &mut *state })
    }));
    match outcome {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: same pointer, no other reference is live after the unwind.
            let state = unsafe { &mut *state };
            state
                .error
                .get_or_insert_with(|| Error::unsupported("reading the RAR source panicked"));
            failure
        }
    }
}

/// libarchive asks for the next block of the archive.
unsafe extern "C" fn read_cb(
    _a: *mut ffi::archive,
    data: *mut c_void,
    out: *mut *const c_void,
) -> ffi::la_ssize_t {
    // SAFETY: `data` is the state pointer libarchive was given.
    unsafe {
        guarded(data, -1, |state| {
            let CbState {
                reader, buf, error, ..
            } = state;
            match reader.read(buf) {
                Ok(n) => {
                    if !out.is_null() {
                        // `out` is libarchive's out-pointer (in the caller's unsafe block);
                        // `buf` stays alive and untouched until the next callback.
                        *out = buf.as_ptr().cast::<c_void>();
                    }
                    isize::try_from(n).unwrap_or(-1)
                }
                Err(e) => {
                    error.get_or_insert_with(|| from_io(e));
                    -1
                }
            }
        })
    }
}

/// libarchive skips forward; the reader seeks, never past the end.
unsafe extern "C" fn skip_cb(
    _a: *mut ffi::archive,
    data: *mut c_void,
    request: ffi::la_int64_t,
) -> ffi::la_int64_t {
    // SAFETY: `data` is the state pointer libarchive was given.
    unsafe {
        guarded(data, 0, |state| {
            let Ok(want) = u64::try_from(request) else {
                return 0;
            };
            let Ok(here) = state.reader.stream_position() else {
                return 0;
            };
            let room = state.len.saturating_sub(here);
            let Ok(delta) = i64::try_from(want.min(room)) else {
                return 0;
            };
            match state.reader.seek(SeekFrom::Current(delta)) {
                Ok(_) => delta,
                Err(_) => 0,
            }
        })
    }
}

/// One libarchive read handle plus the callback state behind it.
struct Handle {
    archive: *mut ffi::archive,
    state: *mut CbState,
    consumed: Arc<AtomicU64>,
}

/// What a header says about one entry.
struct Meta {
    path: String,
    size: Option<u64>,
    kind: NodeKind,
    modified: Option<Timestamp>,
    link: Option<String>,
    encrypted: bool,
}

impl Handle {
    /// A handle reading the RAR archive in `source`.
    fn open(source: Arc<dyn BlockSource>) -> Result<Self> {
        let len = source.len();
        let reader = SourceReader::new(source);
        let consumed = reader.consumed();
        let state = Box::into_raw(Box::new(CbState {
            reader,
            len,
            buf: vec![0u8; CHUNK],
            error: None,
        }));
        // SAFETY: plain constructor call; the result is checked for null.
        let archive = unsafe { ffi::archive_read_new() };
        // From here on the guard frees both on every path.
        let mut handle = Self {
            archive,
            state,
            consumed,
        };
        if handle.archive.is_null() {
            return Err(Error::unsupported("libarchive could not allocate a reader"));
        }
        // SAFETY: `archive` is a live handle from archive_read_new.
        let formats = unsafe {
            ffi::archive_read_support_format_rar(handle.archive)
                | ffi::archive_read_support_format_rar5(handle.archive)
        };
        if formats != ffi::ARCHIVE_OK {
            return Err(Error::unsupported(
                "libarchive was built without RAR support",
            ));
        }
        // SAFETY: `archive` is live; `state` is a live heap `CbState` that stays alive
        // until `Drop`, which frees the archive first; the callbacks match the
        // declared types and only touch `state`.
        let status = unsafe {
            ffi::archive_read_open2(
                handle.archive,
                handle.state.cast::<c_void>(),
                None,
                Some(read_cb),
                Some(skip_cb),
                None,
            )
        };
        if status != ffi::ARCHIVE_OK {
            return Err(handle.failure(status));
        }
        Ok(handle)
    }

    /// The engine error for a failed libarchive call.
    fn failure(&mut self, status: c_int) -> Error {
        // SAFETY: `state` is live (see `open`); no callback is running.
        if let Some(error) = unsafe { (*self.state).error.take() } {
            return error;
        }
        // SAFETY: `archive` is a live handle.
        let encrypted = unsafe { ffi::archive_read_has_encrypted_entries(self.archive) } == 1;
        if encrypted {
            return encrypted_error();
        }
        let text = self.error_text();
        let lower = text.to_ascii_lowercase();
        if lower.contains("not supported")
            || lower.contains("unsupported")
            || lower.contains("unavailable")
        {
            return Error::unsupported(format!("RAR: {text}"));
        }
        let text = if text.is_empty() {
            format!("libarchive failed with status {status}")
        } else {
            text
        };
        Error::io(
            IoContext::Read { offset: 0, len: 0 },
            io::Error::new(io::ErrorKind::InvalidData, format!("RAR: {text}")),
        )
    }

    fn error_text(&self) -> String {
        // SAFETY: `archive` is a live handle; the string, when not null, is
        // NUL-terminated and valid until the next call on the handle, and is copied here.
        unsafe {
            let p: *const c_char = ffi::archive_error_string(self.archive);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    /// The next header, or `None` at the end of the archive.
    fn next_header(&mut self) -> Result<Option<Meta>> {
        let mut entry: *mut ffi::archive_entry = std::ptr::null_mut();
        // SAFETY: `archive` is live and `entry` a valid out-pointer.
        let status = unsafe { ffi::archive_read_next_header(self.archive, &mut entry) };
        match status {
            ffi::ARCHIVE_EOF => return Ok(None),
            // A warning still yields a valid entry (an encrypted one, for instance).
            ffi::ARCHIVE_OK | ffi::ARCHIVE_WARN => {}
            other => return Err(self.failure(other)),
        }
        if entry.is_null() {
            return Err(corrupt("libarchive returned no entry"));
        }
        // SAFETY: `entry` is the live entry of the handle, valid until the next call.
        Ok(Some(unsafe { read_meta(entry) }))
    }

    /// Reads decoded bytes of the current entry.
    fn read_data(&mut self, buf: &mut [u8]) -> Result<usize> {
        // SAFETY: `archive` is live; `buf` is valid for `buf.len()` bytes.
        let n = unsafe {
            ffi::archive_read_data(self.archive, buf.as_mut_ptr().cast::<c_void>(), buf.len())
        };
        match usize::try_from(n) {
            Ok(n) => Ok(n),
            Err(_) => {
                let status = c_int::try_from(n).unwrap_or(ffi::ARCHIVE_FATAL);
                Err(self.failure(status))
            }
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.archive.is_null() {
            // SAFETY: the handle is live and freed once; this may still call the
            // callbacks, so the state is freed after it.
            unsafe { ffi::archive_read_free(self.archive) };
        }
        // SAFETY: `state` came from `Box::into_raw` in `open` and is freed once, after the handle.
        drop(unsafe { Box::from_raw(self.state) });
    }
}

/// Copies what the engine needs out of a header.
///
/// # Safety
///
/// `entry` is a live `archive_entry` from `archive_read_next_header`.
#[allow(clippy::useless_conversion)] // `time_t` is `i64` on Windows and `c_long` elsewhere
unsafe fn read_meta(entry: *mut ffi::archive_entry) -> Meta {
    // SAFETY: `entry` is live (function contract); every string is copied before the next call.
    unsafe {
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut path = c_string(ffi::archive_entry_pathname_utf8(entry));
        #[cfg(windows)]
        if path.is_none() {
            let wide = ffi::archive_entry_pathname_w(entry);
            if !wide.is_null() {
                let mut len = 0usize;
                // libarchive caps a name at 8 KiB; the bound guards a missing terminator.
                while len < 1 << 20 && *wide.add(len) != 0 {
                    len = len.saturating_add(1);
                }
                path = Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                    wide, len,
                )));
            }
        }
        let link = c_string(ffi::archive_entry_symlink_utf8(entry));
        let filetype = ffi::archive_entry_filetype(entry) & ffi::AE_IFMT;
        let kind = if filetype == ffi::AE_IFDIR {
            NodeKind::Directory
        } else if filetype == ffi::AE_IFLNK || link.is_some() {
            NodeKind::Symlink
        } else if filetype == ffi::AE_IFREG {
            NodeKind::File
        } else {
            NodeKind::Other
        };
        let size = (ffi::archive_entry_size_is_set(entry) != 0)
            .then(|| u64::try_from(ffi::archive_entry_size(entry)).ok())
            .flatten();
        let modified = (ffi::archive_entry_mtime_is_set(entry) != 0).then(|| {
            let nanos = u32::try_from(ffi::archive_entry_mtime_nsec(entry))
                .ok()
                .filter(|&n| n < 1_000_000_000)
                .unwrap_or(0);
            Timestamp::from_unix(i64::from(ffi::archive_entry_mtime(entry)), nanos)
        });
        Meta {
            path: path.unwrap_or_default(),
            size,
            kind,
            modified,
            link,
            encrypted: ffi::archive_entry_is_encrypted(entry) != 0,
        }
    }
}

/// An owned copy of a C string, or `None` for null.
///
/// # Safety
///
/// `p` is null or points at a NUL-terminated string.
unsafe fn c_string(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: function contract.
    Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

pub(crate) struct RarBackend;

pub(crate) fn list(shared: &Shared) -> Result<Opened> {
    let limits = shared.opts.limits;
    let len = shared.source.len();
    let min_len = u64::try_from(super::RAR4_MAGIC.len()).unwrap_or(7);
    if len < min_len {
        return Err(Corruption::new(
            "RAR archive",
            Location::Unspecified,
            CorruptKind::Truncated {
                needed: min_len,
                available: len,
            },
        )
        .into());
    }
    let cap = limits
        .min_total_declared
        .max(limits.bomb_ratio.saturating_mul(len));
    let mut handle = Handle::open(Arc::clone(&shared.source))?;
    let mut builder = IndexBuilder::new(limits);
    let mut recs: Vec<Rec> = Vec::new();
    let mut ordinal: u64 = 0;
    let mut declared: u64 = 0;
    while let Some(meta) = handle.next_header()? {
        if ordinal >= limits.max_entries {
            return Err(limit_error("entries in the archive", limits.max_entries));
        }
        let id = ordinal;
        ordinal = ordinal.saturating_add(1);
        let is_file = meta.kind == NodeKind::File;
        if is_file {
            // Checked as the headers go by: skipping a solid RAR5 entry decodes it.
            declared = declared.saturating_add(meta.size.unwrap_or(0));
            if declared > cap {
                return Err(limit_error("total declared uncompressed size", cap));
            }
        }
        let rec = if is_file {
            let index =
                u32::try_from(recs.len()).map_err(|_| Error::unsupported("too many entries"))?;
            recs.push(Rec {
                id,
                size: meta.size,
                encrypted: meta.encrypted,
            });
            index
        } else {
            NO_REC
        };
        builder.add(EntryInfo {
            path: &meta.path,
            kind: meta.kind,
            size: if is_file { meta.size } else { None },
            modified: meta.modified,
            owner: None,
            link: meta.link,
            rec,
        })?;
    }
    drop(handle);
    let index = builder.finish(len)?;
    Ok(Opened {
        index,
        recs,
        backend: Box::new(RarBackend),
    })
}

/// `Read` over the data of the current entry of a handle.
struct EntryReader<'a> {
    handle: &'a mut Handle,
}

impl Read for EntryReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.handle.read_data(buf).map_err(io::Error::other)
    }
}

impl Backend for RarBackend {
    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        if rec.encrypted {
            return Err(encrypted_error());
        }
        let limits = shared.opts.limits;
        let progress = shared.opts.progress.clone();
        shared.materialize(rec.id, rec.size, &mut |out| {
            let mut handle = Handle::open(Arc::clone(&shared.source))?;
            // Header ordinals match the listing: the walk is the same.
            let mut seen: u64 = 0;
            let meta = loop {
                let Some(meta) = handle.next_header()? else {
                    return Err(corrupt("the RAR entry was not found in the archive"));
                };
                if seen == rec.id {
                    break meta;
                }
                seen = seen.saturating_add(1);
            };
            if meta.encrypted {
                return Err(encrypted_error());
            }
            let counter = Arc::clone(&handle.consumed);
            let mut guard = Guard::new(
                EntryReader {
                    handle: &mut handle,
                },
                Input::Counter(counter),
                rec.size,
                limits,
                progress.clone(),
                rec.size,
            );
            let copied = copy_all(&mut guard, out)?;
            match rec.size {
                Some(size) if size != copied => {
                    Err(corrupt("the RAR entry is shorter than it declares"))
                }
                _ => Ok(()),
            }
        })
    }
}
