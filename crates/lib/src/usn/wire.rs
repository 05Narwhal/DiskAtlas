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

//! The messages between the app and the index service, on the provider
//! protocol's frames and payload codec (`crate::ipc`).
//!
//! A `Snapshot` or `Changes` request is answered by `Chunk` replies and then
//! one `End`, all with the request's id. The reading side caps the running
//! totals and checks `End.count`; any violation is a [`ProtocolError`] and
//! the caller closes the pipe. Requests carry flags 0, replies `FLAG_REPLY`,
//! an `Error` reply `FLAG_REPLY | FLAG_ERROR`.

use std::io::{Read, Write};

use crate::ipc::{
    Decoder, Encoder, FLAG_ERROR, FLAG_REPLY, FRAME_HEADER_REST, ProtocolError, read_frame,
    read_frame_capped, write_frame,
};

use super::{MAX_ENTRIES, MAX_NAME_UNITS};

/// The service protocol version. Bumped on any change a peer must notice.
pub const WIRE_VERSION: u8 = 2;
/// Largest payload of one `Chunk` frame (the ipc cap is far higher).
pub const MAX_CHUNK_PAYLOAD: usize = 1024 * 1024;
/// Most records in one `Chunk`.
pub const MAX_CHUNK_RECORDS: usize = 32 * 1024;
/// Largest payload of a request: the longest (`Changes`) takes 17 bytes.
pub const MAX_REQUEST_PAYLOAD: u32 = 32;
/// Most volumes in a `Volumes` reply: one per drive letter.
pub const MAX_VOLUMES: usize = 26;
/// Longest `Error` message, in bytes.
pub const MAX_MESSAGE: usize = 256;
/// Longest name in a record, in bytes: 255 UTF-16 units of at most 3 bytes.
pub const MAX_NAME_BYTES: usize = MAX_NAME_UNITS * 3;
/// Most bytes of payload one reply stream may carry.
pub const MAX_STREAM_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Message kind: `Hello`.
pub const KIND_HELLO: u16 = 0x0300;
/// Message kind: `Volumes`.
pub const KIND_VOLUMES: u16 = 0x0301;
/// Message kind: `Snapshot`.
pub const KIND_SNAPSHOT: u16 = 0x0302;
/// Message kind: `Changes`.
pub const KIND_CHANGES: u16 = 0x0303;
/// Message kind: `Chunk` reply.
pub const KIND_CHUNK: u16 = 0x0310;
/// Message kind: `End` reply.
pub const KIND_END: u16 = 0x0311;
/// Message kind: `Error` reply.
pub const KIND_ERROR: u16 = 0x0312;

const FLAG_DIR: u8 = 1;
const FLAG_DELETED: u8 = 2;
const FLAG_HIDDEN: u8 = 4;

/// Bytes of a record besides its name: two ids, flags, name length prefix.
const RECORD_FIXED: usize = 16 + 16 + 1 + 4;

fn bad(what: &'static str) -> ProtocolError {
    ProtocolError::Malformed(what)
}

/// A request from the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// The app's protocol version.
    Hello {
        /// [`WIRE_VERSION`] of the sender.
        version: u8,
    },
    /// Which NTFS volumes the service can read.
    Volumes,
    /// Every entry of a volume.
    Snapshot {
        /// Drive letter, `A` to `Z`.
        volume: char,
    },
    /// Journal records since a saved position.
    Changes {
        /// Drive letter, `A` to `Z`.
        volume: char,
        /// The journal the position belongs to.
        journal_id: u64,
        /// Where to continue.
        since_usn: i64,
    },
}

/// One volume in a `Volumes` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    /// Drive letter, `A` to `Z`.
    pub drive: char,
    /// Journal id.
    pub journal_id: u64,
    /// The journal's next USN.
    pub next_usn: i64,
}

/// One entry or change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireRecord {
    /// File reference number.
    pub frn: u128,
    /// The folder's reference number.
    pub parent: u128,
    /// File name, 1 to 255 UTF-16 units.
    pub name: String,
    /// A folder.
    pub dir: bool,
    /// The change is a deletion.
    pub deleted: bool,
    /// `FILE_ATTRIBUTE_HIDDEN` was set.
    pub hidden: bool,
}

/// A reply from the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The service's protocol version.
    Hello {
        /// [`WIRE_VERSION`] of the sender.
        version: u8,
    },
    /// The readable volumes (at most [`MAX_VOLUMES`]).
    Volumes(Vec<VolumeInfo>),
    /// Part of a snapshot or change stream.
    Chunk(Vec<WireRecord>),
    /// The stream is complete.
    End {
        /// Journal id at the time.
        journal_id: u64,
        /// Position to save and ask `Changes` from next time.
        next_usn: i64,
        /// Records sent in all chunks.
        count: u64,
    },
    /// The request failed.
    Error {
        /// A code the app maps to a message.
        code: u16,
        /// Short text for the log.
        message: String,
    },
}

fn drive(d: &mut Decoder<'_>) -> Result<char, ProtocolError> {
    let b = d.u8()?;
    if b.is_ascii_uppercase() {
        Ok(char::from(b))
    } else {
        Err(bad("drive letter is not A to Z"))
    }
}

fn put_drive(e: &mut Encoder, c: char) -> Result<(), ProtocolError> {
    match u8::try_from(c) {
        Ok(b) if b.is_ascii_uppercase() => {
            e.u8(b);
            Ok(())
        }
        _ => Err(bad("drive letter is not A to Z")),
    }
}

fn put_u128(e: &mut Encoder, v: u128) {
    let [a, b, c, d, f, g, h, i, j, k, l, m, n, o, p, q] = v.to_le_bytes();
    e.u64(u64::from_le_bytes([a, b, c, d, f, g, h, i]));
    e.u64(u64::from_le_bytes([j, k, l, m, n, o, p, q]));
}

fn get_u128(d: &mut Decoder<'_>) -> Result<u128, ProtocolError> {
    let lo = d.u64()?;
    let hi = d.u64()?;
    Ok(u128::from(lo) | (u128::from(hi) << 64))
}

/// A name: non-empty, at most 255 UTF-16 units.
fn check_name(name: &str) -> Result<(), ProtocolError> {
    let units = name
        .encode_utf16()
        .take(MAX_NAME_UNITS.saturating_add(1))
        .count();
    if units == 0 || units > MAX_NAME_UNITS {
        return Err(bad("file name length"));
    }
    Ok(())
}

impl WireRecord {
    fn encoded_len(&self) -> usize {
        RECORD_FIXED.saturating_add(self.name.len())
    }

    fn encode(&self, e: &mut Encoder) -> Result<(), ProtocolError> {
        check_name(&self.name)?;
        put_u128(e, self.frn);
        put_u128(e, self.parent);
        let dir = if self.dir { FLAG_DIR } else { 0 };
        let deleted = if self.deleted { FLAG_DELETED } else { 0 };
        let hidden = if self.hidden { FLAG_HIDDEN } else { 0 };
        e.u8(dir | deleted | hidden);
        e.string(&self.name, MAX_NAME_BYTES)?;
        Ok(())
    }

    fn decode(d: &mut Decoder<'_>) -> Result<Self, ProtocolError> {
        let frn = get_u128(d)?;
        let parent = get_u128(d)?;
        let flags = d.u8()?;
        if flags & !(FLAG_DIR | FLAG_DELETED | FLAG_HIDDEN) != 0 {
            return Err(bad("unknown record flags"));
        }
        let name = d.string(MAX_NAME_BYTES)?;
        check_name(name)?;
        Ok(Self {
            frn,
            parent,
            name: name.to_owned(),
            dir: flags & FLAG_DIR != 0,
            deleted: flags & FLAG_DELETED != 0,
            hidden: flags & FLAG_HIDDEN != 0,
        })
    }
}

impl Request {
    /// The frame fields: kind, flags and payload.
    pub fn encode(&self) -> Result<(u16, u16, Vec<u8>), ProtocolError> {
        let mut e = Encoder::new();
        let kind = match self {
            Self::Hello { version } => {
                e.u8(*version);
                KIND_HELLO
            }
            Self::Volumes => KIND_VOLUMES,
            Self::Snapshot { volume } => {
                put_drive(&mut e, *volume)?;
                KIND_SNAPSHOT
            }
            Self::Changes {
                volume,
                journal_id,
                since_usn,
            } => {
                put_drive(&mut e, *volume)?;
                e.u64(*journal_id).i64(*since_usn);
                KIND_CHANGES
            }
        };
        Ok((kind, 0, e.finish()))
    }

    /// Decodes a request frame.
    pub fn decode(kind: u16, flags: u16, payload: &[u8]) -> Result<Self, ProtocolError> {
        if flags != 0 {
            return Err(bad("request with flags"));
        }
        let mut d = Decoder::new(payload);
        let r = match kind {
            KIND_HELLO => Self::Hello { version: d.u8()? },
            KIND_VOLUMES => Self::Volumes,
            KIND_SNAPSHOT => Self::Snapshot {
                volume: drive(&mut d)?,
            },
            KIND_CHANGES => Self::Changes {
                volume: drive(&mut d)?,
                journal_id: d.u64()?,
                since_usn: d.i64()?,
            },
            _ => return Err(bad("unknown request kind")),
        };
        d.finish()?;
        Ok(r)
    }
}

impl Reply {
    /// The frame fields: kind, flags and payload. A chunk over
    /// [`MAX_CHUNK_PAYLOAD`] or [`MAX_CHUNK_RECORDS`] is an error (use [`ChunkWriter`]).
    pub fn encode(&self) -> Result<(u16, u16, Vec<u8>), ProtocolError> {
        let mut e = Encoder::new();
        let (kind, flags) = match self {
            Self::Hello { version } => {
                e.u8(*version);
                (KIND_HELLO, FLAG_REPLY)
            }
            Self::Volumes(list) => {
                e.list_len(list.len(), MAX_VOLUMES)?;
                for v in list {
                    put_drive(&mut e, v.drive)?;
                    e.u64(v.journal_id).i64(v.next_usn);
                }
                (KIND_VOLUMES, FLAG_REPLY)
            }
            Self::Chunk(records) => {
                e.list_len(records.len(), MAX_CHUNK_RECORDS)?;
                for r in records {
                    r.encode(&mut e)?;
                }
                (KIND_CHUNK, FLAG_REPLY)
            }
            Self::End {
                journal_id,
                next_usn,
                count,
            } => {
                e.u64(*journal_id).i64(*next_usn).u64(*count);
                (KIND_END, FLAG_REPLY)
            }
            Self::Error { code, message } => {
                e.u16(*code);
                e.string(message, MAX_MESSAGE)?;
                (KIND_ERROR, FLAG_REPLY | FLAG_ERROR)
            }
        };
        let payload = e.finish();
        if payload.len() > MAX_CHUNK_PAYLOAD {
            return Err(bad("payload over the chunk limit"));
        }
        Ok((kind, flags, payload))
    }

    /// Decodes a reply frame.
    pub fn decode(kind: u16, flags: u16, payload: &[u8]) -> Result<Self, ProtocolError> {
        if flags & FLAG_REPLY == 0 || (flags & FLAG_ERROR != 0) != (kind == KIND_ERROR) {
            return Err(bad("reply flags do not fit the kind"));
        }
        if payload.len() > MAX_CHUNK_PAYLOAD {
            return Err(bad("payload over the chunk limit"));
        }
        let mut d = Decoder::new(payload);
        let r = match kind {
            KIND_HELLO => Self::Hello { version: d.u8()? },
            KIND_VOLUMES => {
                let n = d.list_len(MAX_VOLUMES)?;
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(VolumeInfo {
                        drive: drive(&mut d)?,
                        journal_id: d.u64()?,
                        next_usn: d.i64()?,
                    });
                }
                Self::Volumes(list)
            }
            KIND_CHUNK => {
                let n = d.list_len(MAX_CHUNK_RECORDS)?;
                // Every record takes at least RECORD_FIXED + 1 bytes: bound the allocation by that.
                let mut list = Vec::with_capacity(n.min(payload.len() / (RECORD_FIXED + 1)));
                for _ in 0..n {
                    list.push(WireRecord::decode(&mut d)?);
                }
                Self::Chunk(list)
            }
            KIND_END => Self::End {
                journal_id: d.u64()?,
                next_usn: d.i64()?,
                count: d.u64()?,
            },
            KIND_ERROR => Self::Error {
                code: d.u16()?,
                message: d.string(MAX_MESSAGE)?.to_owned(),
            },
            _ => return Err(bad("unknown reply kind")),
        };
        d.finish()?;
        Ok(r)
    }
}

/// Writes a request frame.
pub fn write_request<W: Write + ?Sized>(
    w: &mut W,
    id: u32,
    r: &Request,
) -> Result<(), ProtocolError> {
    let (kind, flags, payload) = r.encode()?;
    write_frame(w, id, kind, flags, &payload)
}

/// Writes a reply frame.
pub fn write_reply<W: Write + ?Sized>(w: &mut W, id: u32, r: &Reply) -> Result<(), ProtocolError> {
    let (kind, flags, payload) = r.encode()?;
    write_frame(w, id, kind, flags, &payload)
}

/// Reads one request; `Ok(None)` at a clean end of stream.
pub fn read_request<R: Read + ?Sized>(r: &mut R) -> Result<Option<(u32, Request)>, ProtocolError> {
    match read_frame_capped(r, FRAME_HEADER_REST + MAX_REQUEST_PAYLOAD)? {
        None => Ok(None),
        Some(f) => Ok(Some((f.id, Request::decode(f.kind, f.flags, &f.payload)?))),
    }
}

/// Reads one reply; `Ok(None)` at a clean end of stream.
pub fn read_reply<R: Read + ?Sized>(r: &mut R) -> Result<Option<(u32, Reply)>, ProtocolError> {
    match read_frame(r)? {
        None => Ok(None),
        Some(f) => Ok(Some((f.id, Reply::decode(f.kind, f.flags, &f.payload)?))),
    }
}

/// Sends records as `Chunk` frames, each within [`MAX_CHUNK_PAYLOAD`], then `End`.
pub struct ChunkWriter<'w, W: Write + ?Sized> {
    w: &'w mut W,
    id: u32,
    pending: Vec<WireRecord>,
    /// Payload bytes the pending records will take, the count prefix included.
    size: usize,
    count: u64,
}

impl<'w, W: Write + ?Sized> ChunkWriter<'w, W> {
    /// A stream answering request `id`.
    pub fn new(w: &'w mut W, id: u32) -> Self {
        Self {
            w,
            id,
            pending: Vec::new(),
            size: 4,
            count: 0,
        }
    }

    /// Queues a record, sending the pending chunk first when it would not fit.
    pub fn push(&mut self, r: WireRecord) -> Result<(), ProtocolError> {
        check_name(&r.name)?;
        let need = r.encoded_len();
        if self.size.saturating_add(need) > MAX_CHUNK_PAYLOAD
            || self.pending.len() >= MAX_CHUNK_RECORDS
        {
            self.flush()?;
        }
        self.size = self.size.saturating_add(need);
        self.pending.push(r);
        self.count = self.count.saturating_add(1);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), ProtocolError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let chunk = Reply::Chunk(std::mem::take(&mut self.pending));
        self.size = 4;
        write_reply(self.w, self.id, &chunk)
    }

    /// Sends what is left and the closing `End`.
    pub fn finish(mut self, journal_id: u64, next_usn: i64) -> Result<(), ProtocolError> {
        self.flush()?;
        let end = Reply::End {
            journal_id,
            next_usn,
            count: self.count,
        };
        write_reply(self.w, self.id, &end)
    }
}

/// Totals a reply stream may not exceed.
#[derive(Debug, Clone, Copy)]
pub struct StreamLimits {
    /// Records over all chunks.
    pub max_records: u64,
    /// Payload bytes over all chunks.
    pub max_bytes: u64,
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            max_records: u64::try_from(MAX_ENTRIES).unwrap_or(u64::MAX),
            max_bytes: MAX_STREAM_BYTES,
        }
    }
}

/// How a reply stream ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamOutcome {
    /// `End` arrived and its count matched.
    End {
        /// Journal id.
        journal_id: u64,
        /// Position to save.
        next_usn: i64,
        /// Records received.
        count: u64,
    },
    /// The service answered with an `Error`.
    Remote {
        /// The code.
        code: u16,
        /// The message.
        message: String,
    },
}

/// Reads the reply to request `id`: chunks to `on_record`, then `End`.
///
/// `on_record` returns false to refuse a record (the stream then fails).
/// Fails on an end of stream before `End`, a foreign id, an unexpected
/// message, a total over `limits`, or an `End.count` that differs from the
/// records received. The caller closes the pipe on any error.
pub fn read_stream<R: Read + ?Sized>(
    r: &mut R,
    id: u32,
    limits: StreamLimits,
    on_record: &mut dyn FnMut(WireRecord) -> bool,
) -> Result<StreamOutcome, ProtocolError> {
    let mut records: u64 = 0;
    let mut bytes: u64 = 0;
    loop {
        let frame = read_frame(r)?.ok_or(ProtocolError::UnexpectedEof)?;
        if frame.id != id {
            return Err(bad("reply for another request"));
        }
        bytes = bytes.saturating_add(u64::try_from(frame.payload.len()).unwrap_or(u64::MAX));
        if bytes > limits.max_bytes {
            return Err(bad("reply stream over its byte limit"));
        }
        match Reply::decode(frame.kind, frame.flags, &frame.payload)? {
            Reply::Chunk(list) => {
                records = records.saturating_add(u64::try_from(list.len()).unwrap_or(u64::MAX));
                if records > limits.max_records {
                    return Err(bad("reply stream over its record limit"));
                }
                for rec in list {
                    if !on_record(rec) {
                        return Err(bad("record refused"));
                    }
                }
            }
            Reply::End {
                journal_id,
                next_usn,
                count,
            } => {
                if count != records {
                    return Err(bad("End count differs from the records received"));
                }
                return Ok(StreamOutcome::End {
                    journal_id,
                    next_usn,
                    count,
                });
            }
            Reply::Error { code, message } => return Ok(StreamOutcome::Remote { code, message }),
            _ => return Err(bad("unexpected message in a record stream")),
        }
    }
}
