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

//! Reader plumbing for archives: a buffered `Read + Seek` over a block
//! source, the decompressor constructors, and the guard that enforces the
//! output caps (declared size, zip-bomb ratio, cancellation).

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Limits, ProgressFn};
use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::io::block::BlockSource;

/// Size of the read-ahead buffer of [`SourceReader`] and of the copy buffer.
pub(crate) const CHUNK: usize = 64 * 1024;

/// How often (in output bytes) the progress callback is called.
const REPORT_EVERY: u64 = 256 * 1024;

fn to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// `Read + Seek` over a [`BlockSource`] with a read-ahead buffer.
///
/// `consumed` counts the bytes handed to the reader, which is the "input"
/// side of the zip-bomb ratio when a decompressor sits on top.
pub(crate) struct SourceReader {
    source: Arc<dyn BlockSource>,
    pos: u64,
    buf: Vec<u8>,
    buf_start: u64,
    consumed: Arc<AtomicU64>,
}

impl SourceReader {
    pub(crate) fn new(source: Arc<dyn BlockSource>) -> Self {
        Self {
            source,
            pos: 0,
            buf: Vec::new(),
            buf_start: 0,
            consumed: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The running count of bytes read, shared with the guard.
    pub(crate) fn consumed(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.consumed)
    }
}

impl Read for SourceReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let len = self.source.len();
        if out.is_empty() || self.pos >= len {
            return Ok(0);
        }
        let buffered_end = self.buf_start.saturating_add(to_u64(self.buf.len()));
        if self.pos < self.buf_start || self.pos >= buffered_end {
            let want = usize::try_from(len.saturating_sub(self.pos))
                .unwrap_or(CHUNK)
                .min(CHUNK);
            self.buf.clear();
            self.buf.resize(want, 0);
            self.source
                .read_bulk(self.pos, &mut self.buf)
                .map_err(io::Error::other)?;
            self.buf_start = self.pos;
        }
        let skip = usize::try_from(self.pos.saturating_sub(self.buf_start)).unwrap_or(0);
        let available = self.buf.get(skip..).unwrap_or(&[]);
        let n = available.len().min(out.len());
        if let (Some(dst), Some(src)) = (out.get_mut(..n), available.get(..n)) {
            dst.copy_from_slice(src);
        }
        self.pos = self.pos.saturating_add(to_u64(n));
        self.consumed.fetch_add(to_u64(n), Ordering::Relaxed);
        Ok(n)
    }
}

impl Seek for SourceReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.source.len().checked_add_signed(d),
        };
        let Some(target) = target else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before the start of the archive",
            ));
        };
        self.pos = target;
        Ok(target)
    }
}

/// Why a [`Guard`] (or the cache writer) stopped a stream. Carried inside an
/// `io::Error` and turned back into an [`Error`] by [`from_io`].
#[derive(Debug, Clone, Copy)]
pub(crate) enum Trip {
    /// Output passed the bomb threshold at a ratio past the limit.
    Bomb { limit: u64 },
    /// The stream produced more than the entry declared.
    Exceeds { declared: u64 },
    /// The progress callback returned `false`.
    Cancelled,
    /// A file would be larger than the whole extraction cache.
    TooLarge { limit: u64 },
}

impl std::fmt::Display for Trip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("archive output stopped by a limit")
    }
}

impl std::error::Error for Trip {}

impl Trip {
    pub(crate) fn into_error(self) -> Error {
        match self {
            Self::Bomb { limit } => Corruption::new(
                "archive",
                Location::Unspecified,
                CorruptKind::LimitExceeded {
                    what: "decompressed size at a ratio past 1000:1 (decompression bomb)",
                    limit,
                },
            )
            .into(),
            Self::Exceeds { declared } => Corruption::new(
                "archive entry",
                Location::Unspecified,
                CorruptKind::LimitExceeded {
                    what: "decompressed size past the size the entry declares",
                    limit: declared,
                },
            )
            .into(),
            Self::Cancelled => Error::Cancelled,
            Self::TooLarge { limit } => Corruption::new(
                "extraction cache",
                Location::Unspecified,
                CorruptKind::LimitExceeded {
                    what: "extracted size past the extraction cache",
                    limit,
                },
            )
            .into(),
        }
    }
}

/// Turns an `io::Error` that came out of a reader stack back into the
/// engine error it carries, or into a corruption or I/O error.
pub(crate) fn from_io(e: io::Error) -> Error {
    let trip = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Trip>())
        .copied();
    if let Some(trip) = trip {
        return trip.into_error();
    }
    if e.get_ref().is_some_and(|inner| inner.is::<Error>()) {
        if let Some(inner) = e.into_inner()
            && let Ok(error) = inner.downcast::<Error>()
        {
            return *error;
        }
        return Error::unsupported("archive read failed");
    }
    match e.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => {
            Corruption::new(
                "archive",
                Location::Unspecified,
                CorruptKind::Other("the compressed data is damaged or cut short"),
            )
            .into()
        }
        _ => Error::io(IoContext::Read { offset: 0, len: 0 }, e),
    }
}

/// Where the "input" count of the ratio rule comes from.
pub(crate) enum Input {
    /// A known compressed size (a zip entry).
    Fixed(u64),
    /// The consumed-bytes counter of the [`SourceReader`] under a decoder.
    Counter(Arc<AtomicU64>),
}

impl Input {
    fn get(&self) -> u64 {
        match self {
            Self::Fixed(n) => *n,
            Self::Counter(c) => c.load(Ordering::Relaxed),
        }
    }
}

/// Wraps a decompressed stream and enforces the output caps.
///
/// * Output may never pass `declared` (when set): one more byte is an error.
/// * Once output passes `limits.bomb_output` the output/input ratio must not
///   exceed `limits.bomb_ratio`.
/// * The progress callback sees the output count and can cancel.
pub(crate) struct Guard<R> {
    inner: R,
    out: u64,
    input: Input,
    declared: Option<u64>,
    limits: Limits,
    progress: Option<ProgressFn>,
    total: Option<u64>,
    reported: u64,
}

impl<R: Read> Guard<R> {
    pub(crate) fn new(
        inner: R,
        input: Input,
        declared: Option<u64>,
        limits: Limits,
        progress: Option<ProgressFn>,
        total: Option<u64>,
    ) -> Self {
        Self {
            inner,
            out: 0,
            input,
            declared,
            limits,
            progress,
            total,
            reported: 0,
        }
    }

    /// Continues a count: `out` is the output so far (a folder read entry by entry).
    pub(crate) fn resume(mut self, out: u64) -> Self {
        self.out = out;
        self.reported = out;
        self
    }

    /// Bytes produced so far, including those passed to [`Guard::resume`].
    pub(crate) fn produced(&self) -> u64 {
        self.out
    }
}

impl<R: Read> Read for Guard<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let want = match self.declared {
            // At the declared size, probe for one more byte: any is an error.
            Some(d) => usize::try_from(d.saturating_sub(self.out))
                .unwrap_or(usize::MAX)
                .clamp(1, buf.len()),
            None => buf.len(),
        };
        let slice = buf.get_mut(..want).unwrap_or(&mut []);
        let n = self.inner.read(slice)?;
        if n == 0 {
            return Ok(0);
        }
        if let Some(declared) = self.declared
            && self.out >= declared
        {
            return Err(io::Error::other(Trip::Exceeds { declared }));
        }
        self.out = self.out.saturating_add(to_u64(n));
        if self.out > self.limits.bomb_output {
            let input = self.input.get().max(1);
            if self
                .out
                .checked_div(input)
                .is_none_or(|r| r > self.limits.bomb_ratio)
            {
                return Err(io::Error::other(Trip::Bomb {
                    limit: self.limits.bomb_output,
                }));
            }
        }
        if let Some(progress) = &self.progress
            && self.out.saturating_sub(self.reported) >= REPORT_EVERY
        {
            self.reported = self.out;
            if !progress(self.out, self.total) {
                return Err(io::Error::other(Trip::Cancelled));
            }
        }
        Ok(n)
    }
}

/// The codecs behind `.gz`, `.bz2`, `.xz` and `.zst`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Codec {
    Gzip,
    Bzip2,
    Xz,
    Zstd,
}

/// A decoder over `reader`. Memory is bounded: the xz dictionary by
/// `limits.xz_memory_kib`, zstd by its default window limit.
pub(crate) fn decoder<'a, R: Read + 'a>(
    codec: Codec,
    reader: R,
    limits: &Limits,
) -> io::Result<Box<dyn Read + 'a>> {
    Ok(match codec {
        Codec::Gzip => Box::new(flate2::read::MultiGzDecoder::new(reader)),
        Codec::Bzip2 => Box::new(bzip2::read::MultiBzDecoder::new(reader)),
        Codec::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(
            reader,
            true,
            limits.xz_memory_kib,
        )),
        Codec::Zstd => Box::new(zstd::stream::read::Decoder::new(reader)?),
    })
}

/// Copies `reader` to `writer` through a reused buffer. Returns the bytes
/// copied.
pub(crate) fn copy_all(reader: &mut dyn Read, writer: &mut dyn io::Write) -> Result<u64> {
    let mut buf = vec![0u8; CHUNK];
    let mut total: u64 = 0;
    loop {
        let n = reader.read(&mut buf).map_err(from_io)?;
        if n == 0 {
            return Ok(total);
        }
        let Some(chunk) = buf.get(..n) else {
            return Ok(total);
        };
        writer.write_all(chunk).map_err(from_io)?;
        total = total.saturating_add(to_u64(n));
    }
}

/// Reads and discards exactly `count` bytes, or fails with a truncation error.
pub(crate) fn skip(reader: &mut dyn Read, count: u64) -> Result<()> {
    let copied = copy_all(&mut reader.take(count), &mut io::sink())?;
    if copied == count {
        Ok(())
    } else {
        Err(Corruption::new(
            "archive",
            Location::Unspecified,
            CorruptKind::Truncated {
                needed: count,
                available: copied,
            },
        )
        .into())
    }
}
