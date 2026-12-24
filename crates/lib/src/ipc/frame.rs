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

//! Frame reading and writing.

use std::io::{self, Read, Write};

use super::{
    FLAG_ERROR, FLAG_NO_REPLY, FLAG_REPLY, FLAGS_KNOWN, FRAME_HEADER_REST, MAX_FRAME, ProtocolError,
};

/// One frame: header fields and the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Request id.
    pub id: u32,
    /// Message kind.
    pub kind: u16,
    /// Flag bits (already validated by [`read_frame`]).
    pub flags: u16,
    /// The payload bytes.
    pub payload: Vec<u8>,
}

impl Frame {
    /// True when the REPLY bit is set.
    pub fn is_reply(&self) -> bool {
        self.flags & FLAG_REPLY != 0
    }

    /// True when the ERROR bit is set.
    pub fn is_error(&self) -> bool {
        self.flags & FLAG_ERROR != 0
    }

    /// True when the NO_REPLY bit is set.
    pub fn is_notification(&self) -> bool {
        self.flags & FLAG_NO_REPLY != 0
    }
}

/// The flag combinations the protocol allows.
fn check_flags(flags: u16) -> Result<(), ProtocolError> {
    let bad = flags & !FLAGS_KNOWN != 0
        || (flags & FLAG_ERROR != 0 && flags & FLAG_REPLY == 0)
        || (flags & FLAG_NO_REPLY != 0 && flags & FLAG_REPLY != 0);
    if bad {
        Err(ProtocolError::BadFlags(flags))
    } else {
        Ok(())
    }
}

/// Fills `buf`, returning how many bytes arrived before end of stream.
fn read_up_to<R: Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0usize;
    while let Some(rest) = buf.get_mut(got..).filter(|rest| !rest.is_empty()) {
        match r.read(rest) {
            Ok(0) => break,
            Ok(n) => got = got.saturating_add(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// Reads one frame. `Ok(None)` is a clean end of stream before the first
/// byte; end of stream anywhere later is [`ProtocolError::UnexpectedEof`].
/// Memory is allocated only after the length passed its check, and grows as
/// bytes actually arrive.
pub fn read_frame<R: Read + ?Sized>(r: &mut R) -> Result<Option<Frame>, ProtocolError> {
    read_frame_capped(r, MAX_FRAME)
}

/// [`read_frame`] for a reader that knows its messages are small: a length over
/// `max_len` (or over [`MAX_FRAME`]) is refused before any payload is read.
pub fn read_frame_capped<R: Read + ?Sized>(
    r: &mut R,
    max_len: u32,
) -> Result<Option<Frame>, ProtocolError> {
    let mut len_bytes = [0u8; 4];
    match read_up_to(r, &mut len_bytes)? {
        0 => return Ok(None),
        4 => {}
        _ => return Err(ProtocolError::UnexpectedEof),
    }
    let len = u32::from_le_bytes(len_bytes);
    if !(FRAME_HEADER_REST..=max_len.min(MAX_FRAME)).contains(&len) {
        return Err(ProtocolError::BadLength(len));
    }
    let mut head = [0u8; 8];
    if read_up_to(r, &mut head)? != head.len() {
        return Err(ProtocolError::UnexpectedEof);
    }
    let [i0, i1, i2, i3, k0, k1, f0, f1] = head;
    let id = u32::from_le_bytes([i0, i1, i2, i3]);
    let kind = u16::from_le_bytes([k0, k1]);
    let flags = u16::from_le_bytes([f0, f1]);
    check_flags(flags)?;
    let want = u64::from(len.saturating_sub(FRAME_HEADER_REST));
    let mut payload = Vec::new();
    let got = Read::take(&mut *r, want).read_to_end(&mut payload)?;
    if u64::try_from(got).ok() != Some(want) {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok(Some(Frame {
        id,
        kind,
        flags,
        payload,
    }))
}

/// Writes one frame as a single buffer, then flushes.
pub fn write_frame<W: Write + ?Sized>(
    w: &mut W,
    id: u32,
    kind: u16,
    flags: u16,
    payload: &[u8],
) -> Result<(), ProtocolError> {
    check_flags(flags)?;
    let len = u32::try_from(payload.len())
        .ok()
        .and_then(|n| n.checked_add(FRAME_HEADER_REST))
        .filter(|&n| n <= MAX_FRAME)
        .ok_or(ProtocolError::Malformed("payload too large for a frame"))?;
    let mut buf = Vec::with_capacity(payload.len().saturating_add(12));
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&kind.to_le_bytes());
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(payload);
    w.write_all(&buf)?;
    w.flush()?;
    Ok(())
}
