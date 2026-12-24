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

//! The provider protocol (`provider-protocol.md`, version
//! 1): frames, payload encoding and the device-helper messages.
//!
//! Both ends of the pipe treat the other as hostile. Every length, tag and
//! count is checked before use; decoders return [`ProtocolError`] and never
//! panic. Blocking and dependency-free.

use std::io;
use std::time::Duration;

mod client;
mod codec;
mod frame;
mod messages;

#[cfg(unix)]
pub(crate) use client::write_aligned;
pub use client::{Closer, HelperSession, RemoteDevice, RemoteTarget};
pub use codec::{Decoder, Encoder};
pub use frame::{Frame, read_frame, read_frame_capped, write_frame};
pub use messages::{
    CloseDeviceRequest, Device, ErrorPayload, FlushDeviceRequest, Hello, OpenDeviceReply,
    OpenDeviceRequest, OpenDeviceWritableRequest, ReadDeviceRequest, WriteDeviceRequest,
    decode_device_list, decode_empty, encode_device_list,
};

/// Largest `len` field of a frame: 16 MiB plus 64 bytes.
pub const MAX_FRAME: u32 = 16 * 1024 * 1024 + 64;
/// Bytes of a frame that follow the length field before the payload.
pub const FRAME_HEADER_REST: u32 = 8;
/// Most bytes asked for in one read request.
pub const MAX_READ: u32 = 16 * 1024 * 1024;
/// Unanswered requests one side may have outstanding.
pub const MAX_IN_FLIGHT: usize = 64;
/// Open handles of each kind per session.
pub const MAX_HANDLES: usize = 4096;
/// From sending a request to its reply.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// The handshake.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Times the host restarts a dead extension in one app session.
pub const MAX_RESTARTS: u32 = 3;
/// Most bytes in one `WriteDevice` request.
pub const MAX_WRITE: usize = 4 * 1024 * 1024;
/// Devices in one `ListDevices` reply.
pub const MAX_DEVICES: usize = 256;
/// Default limit of a string with no stated maximum.
pub const MAX_STRING: usize = 4096;

/// Hello magic, "DAPP".
pub const MAGIC: [u8; 4] = *b"DAPP";
/// The protocol version this build speaks.
pub const VERSION: u16 = 1;

/// Hello role: the Disk Atlas application.
pub const ROLE_HOST: u8 = 1;
/// Hello role: a filesystem extension.
pub const ROLE_EXTENSION: u8 = 2;
/// Hello role: the device helper.
pub const ROLE_HELPER: u8 = 3;

/// Frame flag: this frame answers a request.
pub const FLAG_REPLY: u16 = 1;
/// Frame flag: the reply is an [`ErrorPayload`].
pub const FLAG_ERROR: u16 = 2;
/// Frame flag: a notification that is never answered.
pub const FLAG_NO_REPLY: u16 = 4;
/// Every flag bit that may be set.
pub const FLAGS_KNOWN: u16 = FLAG_REPLY | FLAG_ERROR | FLAG_NO_REPLY;

/// Message kind: `Hello`.
pub const KIND_HELLO: u16 = 0x0001;
/// Message kind: `Log` notification (never answered).
pub const KIND_LOG: u16 = 0x0002;
/// Message kind: `ListDevices`.
pub const KIND_LIST_DEVICES: u16 = 0x0200;
/// Message kind: `OpenDevice`.
pub const KIND_OPEN_DEVICE: u16 = 0x0201;
/// Message kind: `ReadDevice`.
pub const KIND_READ_DEVICE: u16 = 0x0202;
/// Message kind: `CloseDevice`.
pub const KIND_CLOSE_DEVICE: u16 = 0x0203;
/// Message kind: `OpenDeviceWritable` (X9 C6: a helper built before it answers
/// `UnknownKind`).
pub const KIND_OPEN_DEVICE_WRITABLE: u16 = 0x0204;
/// Message kind: `WriteDevice`.
pub const KIND_WRITE_DEVICE: u16 = 0x0205;
/// Message kind: `FlushDevice`.
pub const KIND_FLUSH_DEVICE: u16 = 0x0206;
/// Message kind: `OpenDeviceWritableContainer` (Y4 C6): `OpenDeviceWritable` for a range whose encrypted
/// volume the host opened with its secret, so the helper's guard skips its content test (VeraCrypt has no
/// signature) and decides everything else as before. A helper built before it answers `UnknownKind`.
pub const KIND_OPEN_DEVICE_WRITABLE_CONTAINER: u16 = 0x0207;

/// Error codes of a `REPLY | ERROR` frame. Codes are stable; unknown ones
/// read as [`ErrorCode::Io`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum ErrorCode {
    /// I/O failure.
    Io = 1,
    /// Access denied.
    AccessDenied = 2,
    /// Read outside the source or stream.
    OutOfBounds = 3,
    /// Damaged structure.
    Corrupt = 4,
    /// Not supported.
    Unsupported = 5,
    /// No such node.
    NotFound = 6,
    /// Not a folder.
    NotADirectory = 7,
    /// Is a folder.
    IsADirectory = 8,
    /// No such stream.
    NoSuchStream = 9,
    /// Malformed request, unknown handle.
    Malformed = 10,
    /// Unknown message kind.
    UnknownKind = 11,
    /// Too many open handles.
    TooManyHandles = 12,
}

impl ErrorCode {
    /// The code for a wire value; an unknown value is [`ErrorCode::Io`].
    pub fn from_u16(value: u16) -> Self {
        match value {
            2 => Self::AccessDenied,
            3 => Self::OutOfBounds,
            4 => Self::Corrupt,
            5 => Self::Unsupported,
            6 => Self::NotFound,
            7 => Self::NotADirectory,
            8 => Self::IsADirectory,
            9 => Self::NoSuchStream,
            10 => Self::Malformed,
            11 => Self::UnknownKind,
            12 => Self::TooManyHandles,
            _ => Self::Io,
        }
    }

    /// The wire value.
    pub fn as_u16(self) -> u16 {
        self as u16
    }
}

/// A frame or payload that breaks the protocol, or a transport failure.
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    /// The transport failed.
    #[error("transport error: {0}")]
    Io(#[from] io::Error),
    /// End of stream in the middle of a frame.
    #[error("end of stream inside a frame")]
    UnexpectedEof,
    /// A frame length outside `8..=MAX_FRAME`.
    #[error("frame length {0} is out of range")]
    BadLength(u32),
    /// An unknown flag bit or a forbidden flag combination.
    #[error("bad frame flags {0:#06x}")]
    BadFlags(u16),
    /// A payload that does not decode.
    #[error("malformed payload: {0}")]
    Malformed(&'static str),
    /// Hello with the wrong magic.
    #[error("bad hello magic")]
    BadMagic,
    /// Hello with a version this build does not speak.
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u16),
    /// Hello with an unexpected role.
    #[error("unexpected peer role {0}")]
    UnexpectedRole(u8),
    /// A frame that is legal in form but not here.
    #[error("unexpected frame: {0}")]
    Unexpected(&'static str),
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod client_tests;
