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

//! The messages of the handshake, errors and the device-helper requests.

use super::codec::{Decoder, Encoder};
use super::{
    ErrorCode, MAGIC, MAX_DEVICES, MAX_READ, MAX_STRING, MAX_WRITE, ProtocolError, VERSION,
};

fn bad(what: &'static str) -> ProtocolError {
    ProtocolError::Malformed(what)
}

/// Fails unless `payload` is empty (`ListDevices` request, `CloseDevice`
/// reply).
pub fn decode_empty(payload: &[u8]) -> Result<(), ProtocolError> {
    Decoder::new(payload).finish()
}

/// The first frame each side sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    /// Protocol version the sender speaks.
    pub version: u16,
    /// 1 host, 2 extension, 3 device helper.
    pub role: u8,
    /// For logs, at most 256 bytes.
    pub name: String,
    /// The sender's own version text, at most 64 bytes.
    pub build: String,
}

impl Hello {
    /// A hello at the version this build speaks.
    pub fn new(role: u8, name: &str, build: &str) -> Self {
        Self {
            version: VERSION,
            role,
            name: name.to_owned(),
            build: build.to_owned(),
        }
    }

    /// Encodes the payload.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        // The magic is a fixed array, not length-prefixed.
        let mut out = MAGIC.to_vec();
        let mut rest = Encoder::new();
        rest.u16(self.version).u8(self.role);
        rest.string(&self.name, 256)?;
        rest.string(&self.build, 64)?;
        out.extend_from_slice(&rest.finish());
        Ok(out)
    }

    /// Decodes the payload. Checks the magic only; use
    /// [`Hello::check`] for version and role.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let magic = payload.get(..4).ok_or(bad("truncated payload"))?;
        if magic != MAGIC {
            return Err(ProtocolError::BadMagic);
        }
        let mut d = Decoder::new(payload.get(4..).ok_or(bad("truncated payload"))?);
        let version = d.u16()?;
        let role = d.u8()?;
        let name = d.string(256)?.to_owned();
        let build = d.string(64)?.to_owned();
        d.finish()?;
        Ok(Self {
            version,
            role,
            name,
            build,
        })
    }

    /// Fails unless the version is spoken here and the role is `role`.
    pub fn check(&self, role: u8) -> Result<(), ProtocolError> {
        if self.version != VERSION {
            return Err(ProtocolError::UnsupportedVersion(self.version));
        }
        if self.role != role {
            return Err(ProtocolError::UnexpectedRole(self.role));
        }
        Ok(())
    }
}

/// The payload of a `REPLY | ERROR` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorPayload {
    /// What went wrong.
    pub code: ErrorCode,
    /// Free text, at most 4096 bytes.
    pub message: String,
}

impl ErrorPayload {
    /// Encodes the payload. An over-long message is cut at a character
    /// boundary rather than refused: a reply must always be sendable.
    pub fn encode(&self) -> Vec<u8> {
        let mut end = self.message.len().min(MAX_STRING);
        while !self.message.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        let text = self.message.get(..end).unwrap_or("");
        let mut e = Encoder::new();
        e.u16(self.code.as_u16());
        // Cannot fail: `text` is within the limit.
        let _ = e.string(text, MAX_STRING);
        e.finish()
    }

    /// Decodes the payload; an unknown code reads as `Io`.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let code = ErrorCode::from_u16(d.u16()?);
        let message = d.string(MAX_STRING)?.to_owned();
        d.finish()?;
        Ok(Self { code, message })
    }
}

/// One entry of a `ListDevices` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// The path `OpenDevice` takes, at most 1024 bytes.
    pub path: String,
    /// Vendor and product, at most 256 bytes.
    pub model: Option<String>,
    /// Size in bytes.
    pub size: u64,
    /// Logical sector size.
    pub sector_size: u32,
    /// Removable or USB-attached.
    pub removable: bool,
}

impl Device {
    fn encode_into(&self, e: &mut Encoder) -> Result<(), ProtocolError> {
        e.string(&self.path, 1024)?;
        match &self.model {
            Some(m) => {
                e.u8(1);
                e.string(m, 256)?;
            }
            None => {
                e.u8(0);
            }
        }
        e.u64(self.size).u32(self.sector_size).bool(self.removable);
        Ok(())
    }

    fn decode_from(d: &mut Decoder<'_>) -> Result<Self, ProtocolError> {
        let path = d.string(1024)?.to_owned();
        let model = if d.option_tag()? {
            Some(d.string(256)?.to_owned())
        } else {
            None
        };
        let size = d.u64()?;
        let sector_size = d.u32()?;
        let removable = d.bool()?;
        Ok(Self {
            path,
            model,
            size,
            sector_size,
            removable,
        })
    }

    /// Encodes one device (used on its own by tests; the reply is a list).
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut e = Encoder::new();
        self.encode_into(&mut e)?;
        Ok(e.finish())
    }

    /// Decodes one device.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let dev = Self::decode_from(&mut d)?;
        d.finish()?;
        Ok(dev)
    }
}

/// Encodes a `ListDevices` reply: `list<Device>(256)`.
pub fn encode_device_list(devices: &[Device]) -> Result<Vec<u8>, ProtocolError> {
    let mut e = Encoder::new();
    e.list_len(devices.len(), MAX_DEVICES)?;
    for dev in devices {
        dev.encode_into(&mut e)?;
    }
    Ok(e.finish())
}

/// Decodes a `ListDevices` reply.
pub fn decode_device_list(payload: &[u8]) -> Result<Vec<Device>, ProtocolError> {
    let mut d = Decoder::new(payload);
    let n = d.list_len(MAX_DEVICES)?;
    let mut out = Vec::with_capacity(n.min(MAX_DEVICES));
    for _ in 0..n {
        out.push(Device::decode_from(&mut d)?);
    }
    d.finish()?;
    Ok(out)
}

/// `OpenDevice` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDeviceRequest {
    /// A path from the helper's latest device list.
    pub path: String,
}

impl OpenDeviceRequest {
    /// Encodes the payload.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut e = Encoder::new();
        e.string(&self.path, 1024)?;
        Ok(e.finish())
    }

    /// Decodes the payload.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let path = d.string(1024)?.to_owned();
        d.finish()?;
        Ok(Self { path })
    }
}

/// `OpenDevice` reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenDeviceReply {
    /// The handle for later reads.
    pub device: u32,
    /// Size in bytes.
    pub size: u64,
    /// Logical sector size.
    pub sector_size: u32,
}

impl OpenDeviceReply {
    /// Encodes the payload.
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Encoder::new();
        e.u32(self.device).u64(self.size).u32(self.sector_size);
        e.finish()
    }

    /// Decodes the payload.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let device = d.u32()?;
        let size = d.u64()?;
        let sector_size = d.u32()?;
        d.finish()?;
        Ok(Self {
            device,
            size,
            sector_size,
        })
    }
}

/// `ReadDevice` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadDeviceRequest {
    /// The handle from `OpenDevice`.
    pub device: u32,
    /// Byte offset.
    pub offset: u64,
    /// Bytes wanted, at most `MAX_READ`.
    pub len: u32,
}

impl ReadDeviceRequest {
    /// Encodes the payload.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.len > MAX_READ {
            return Err(bad("read length over MAX_READ"));
        }
        let mut e = Encoder::new();
        e.u32(self.device).u64(self.offset).u32(self.len);
        Ok(e.finish())
    }

    /// Decodes the payload; a length over `MAX_READ` is malformed.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let device = d.u32()?;
        let offset = d.u64()?;
        let len = d.u32()?;
        d.finish()?;
        if len > MAX_READ {
            return Err(bad("read length over MAX_READ"));
        }
        Ok(Self {
            device,
            offset,
            len,
        })
    }
}

/// `CloseDevice` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseDeviceRequest {
    /// The handle to close.
    pub device: u32,
}

impl CloseDeviceRequest {
    /// Encodes the payload.
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Encoder::new();
        e.u32(self.device);
        e.finish()
    }

    /// Decodes the payload.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let device = d.u32()?;
        d.finish()?;
        Ok(Self { device })
    }
}

/// `OpenDeviceWritable` request: a writable handle on a byte range of a disk.
/// The reply is an [`OpenDeviceReply`] whose `size` is `len`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDeviceWritableRequest {
    /// A path from the helper's latest device list, at most 1024 bytes.
    pub path: String,
    /// First byte of the range on the disk.
    pub start: u64,
    /// Length of the range in bytes.
    pub len: u64,
}

impl OpenDeviceWritableRequest {
    /// Encodes the payload.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut e = Encoder::new();
        e.string(&self.path, 1024)?;
        e.u64(self.start).u64(self.len);
        Ok(e.finish())
    }

    /// Decodes the payload.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let path = d.string(1024)?.to_owned();
        let start = d.u64()?;
        let len = d.u64()?;
        d.finish()?;
        Ok(Self { path, start, len })
    }
}

/// `WriteDevice` request. The reply is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteDeviceRequest {
    /// The handle from `OpenDeviceWritable`.
    pub device: u32,
    /// Byte offset, relative to the start of the handle's range.
    pub offset: u64,
    /// The bytes, at most `MAX_WRITE`.
    pub bytes: Vec<u8>,
}

impl WriteDeviceRequest {
    /// Encodes the payload; more than `MAX_WRITE` bytes is refused.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut e = Encoder::new();
        e.u32(self.device).u64(self.offset);
        e.bytes(&self.bytes, MAX_WRITE)?;
        Ok(e.finish())
    }

    /// Decodes the payload; a length over `MAX_WRITE` is malformed.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let device = d.u32()?;
        let offset = d.u64()?;
        let bytes = d.bytes(MAX_WRITE)?.to_vec();
        d.finish()?;
        Ok(Self {
            device,
            offset,
            bytes,
        })
    }
}

/// `FlushDevice` request. The reply is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlushDeviceRequest {
    /// The handle to flush.
    pub device: u32,
}

impl FlushDeviceRequest {
    /// Encodes the payload.
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Encoder::new();
        e.u32(self.device);
        e.finish()
    }

    /// Decodes the payload.
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut d = Decoder::new(payload);
        let device = d.u32()?;
        d.finish()?;
        Ok(Self { device })
    }
}
