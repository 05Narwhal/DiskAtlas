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

//! Payload encoding: little-endian integers, length-prefixed strings,
//! options and lists, consumed exactly.

use super::ProtocolError;

fn bad(what: &'static str) -> ProtocolError {
    ProtocolError::Malformed(what)
}

/// A cursor over a payload.
#[derive(Debug)]
pub struct Decoder<'a> {
    buf: &'a [u8],
}

impl<'a> Decoder<'a> {
    /// Starts at the first byte of `buf`.
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    /// Takes the next `n` bytes.
    fn take(&mut self, n: usize) -> Result<&'a [u8], ProtocolError> {
        if n > self.buf.len() {
            return Err(bad("truncated payload"));
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        self.take(N)?
            .try_into()
            .map_err(|_| bad("truncated payload"))
    }

    /// One byte.
    pub fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(u8::from_le_bytes(self.array()?))
    }

    /// A little-endian `u16`.
    pub fn u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    /// A little-endian `u32`.
    pub fn u32(&mut self) -> Result<u32, ProtocolError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// A little-endian `u64`.
    pub fn u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A little-endian `i64`.
    pub fn i64(&mut self) -> Result<i64, ProtocolError> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    /// A `bool`: 0 or 1.
    pub fn bool(&mut self) -> Result<bool, ProtocolError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(bad("bool is not 0 or 1")),
        }
    }

    /// A length prefix checked against `max`.
    fn len(&mut self, max: usize) -> Result<usize, ProtocolError> {
        let n = usize::try_from(self.u32()?).map_err(|_| bad("length too large"))?;
        if n > max {
            return Err(bad("length over its limit"));
        }
        Ok(n)
    }

    /// `bytes(max)`.
    pub fn bytes(&mut self, max: usize) -> Result<&'a [u8], ProtocolError> {
        let n = self.len(max)?;
        self.take(n)
    }

    /// `string(max)`: valid UTF-8.
    pub fn string(&mut self, max: usize) -> Result<&'a str, ProtocolError> {
        std::str::from_utf8(self.bytes(max)?).map_err(|_| bad("string is not UTF-8"))
    }

    /// An option tag: 0 absent, 1 present.
    pub fn option_tag(&mut self) -> Result<bool, ProtocolError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(bad("option tag is not 0 or 1")),
        }
    }

    /// A list count checked against `max` and against the bytes left (every
    /// item takes at least one byte).
    pub fn list_len(&mut self, max: usize) -> Result<usize, ProtocolError> {
        let n = self.len(max)?;
        if n > self.buf.len() {
            return Err(bad("list count exceeds the payload"));
        }
        Ok(n)
    }

    /// Fails when bytes are left over.
    pub fn finish(self) -> Result<(), ProtocolError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(bad("trailing bytes"))
        }
    }
}

/// A payload under construction. Over-limit strings are a caller bug and
/// fail rather than truncate.
#[derive(Debug, Default)]
pub struct Encoder {
    buf: Vec<u8>,
}

impl Encoder {
    /// An empty payload.
    pub fn new() -> Self {
        Self::default()
    }

    /// The finished bytes.
    pub fn finish(self) -> Vec<u8> {
        self.buf
    }

    /// One byte.
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }

    /// A little-endian `u16`.
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    /// A little-endian `u32`.
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    /// A little-endian `u64`.
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    /// A little-endian `i64`.
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    /// A `bool` as 0 or 1.
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(u8::from(v))
    }

    /// `bytes(max)`.
    pub fn bytes(&mut self, v: &[u8], max: usize) -> Result<&mut Self, ProtocolError> {
        if v.len() > max {
            return Err(bad("length over its limit"));
        }
        let n = u32::try_from(v.len()).map_err(|_| bad("length too large"))?;
        self.u32(n);
        self.buf.extend_from_slice(v);
        Ok(self)
    }

    /// `string(max)`.
    pub fn string(&mut self, v: &str, max: usize) -> Result<&mut Self, ProtocolError> {
        self.bytes(v.as_bytes(), max)
    }

    /// A list count, checked against `max`.
    pub fn list_len(&mut self, n: usize, max: usize) -> Result<&mut Self, ProtocolError> {
        if n > max {
            return Err(bad("list over its limit"));
        }
        let n = u32::try_from(n).map_err(|_| bad("length too large"))?;
        Ok(self.u32(n))
    }
}
