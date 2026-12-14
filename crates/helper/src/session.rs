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

//! One helper session over any duplex byte stream: the handshake, then
//! `ListDevices`, `OpenDevice`, `ReadDevice` and `CloseDevice`, answered one
//! at a time, and (X9 C6) `OpenDeviceWritable`, `WriteDevice` and
//! `FlushDevice`. A write handle exists only for a range the engine's write
//! guard accepted (`io::device::write_guard`): one Apple HFS partition, or a
//! whole HFS disk with no partition map, with no Windows volume on the disk.
//! `WriteDevice` is refused on a read handle.
//!
//! The host is hostile: every field is validated, and a protocol error ends
//! the session. `OpenDevice` and `OpenDeviceWritable` open only a path the
//! helper itself listed in its most recent `ListDevices` reply on this
//! session.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;

use disk_atlas_lib::error::Error;
use disk_atlas_lib::io::block::{BlockSource, BlockTarget};
use disk_atlas_lib::io::device;
use disk_atlas_lib::ipc::{
    self, CloseDeviceRequest, Device, ErrorCode, ErrorPayload, FLAG_ERROR, FLAG_REPLY,
    FlushDeviceRequest, Frame, Hello, KIND_CLOSE_DEVICE, KIND_FLUSH_DEVICE, KIND_HELLO,
    KIND_LIST_DEVICES, KIND_LOG, KIND_OPEN_DEVICE, KIND_OPEN_DEVICE_WRITABLE,
    KIND_OPEN_DEVICE_WRITABLE_CONTAINER, KIND_READ_DEVICE, KIND_WRITE_DEVICE, MAX_DEVICES,
    MAX_HANDLES, OpenDeviceReply, OpenDeviceRequest, OpenDeviceWritableRequest, ProtocolError,
    ROLE_HELPER, ROLE_HOST, ReadDeviceRequest, WriteDeviceRequest,
};

/// Where the session gets its disks. The real one is [`SystemDevices`];
/// tests use a fake.
pub trait Devices {
    /// The disks the system reports.
    fn list(&self) -> Result<Vec<Device>, Error>;
    /// Opens one disk read-only.
    fn open(&self, path: &str) -> Result<Box<dyn BlockSource + Send>, Error>;
    /// Opens `len` bytes at `start` of one disk for reading and writing, when
    /// the write guard accepts the range (`Error::ReadOnly` with the reason
    /// when it does not). Offsets of the result start at 0 at `start`, and its
    /// length is `len`.
    fn open_writable(
        &self,
        path: &str,
        start: u64,
        len: u64,
    ) -> Result<Box<dyn BlockTarget + Send>, Error> {
        let _ = (path, start, len);
        Err(Error::unsupported("this source cannot be written"))
    }

    /// [`Devices::open_writable`] for a range whose encrypted volume the host opened with its secret
    /// (Y4 C6): the guard skips the content test only. A source that does not know the flag refuses.
    fn open_writable_container(
        &self,
        path: &str,
        start: u64,
        len: u64,
    ) -> Result<Box<dyn BlockTarget + Send>, Error> {
        let _ = (path, start, len);
        Err(Error::unsupported("this source cannot be written"))
    }
}

/// The real disks, through `io::device`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDevices;

impl Devices for SystemDevices {
    fn list(&self) -> Result<Vec<Device>, Error> {
        Ok(device::list()?
            .into_iter()
            .filter_map(|d| {
                let path = d.path.to_str()?.to_owned();
                if path.len() > 1024 {
                    return None;
                }
                Some(Device {
                    path,
                    model: d.model.filter(|m| m.len() <= 256),
                    size: d.size,
                    sector_size: d.sector_size,
                    removable: d.removable,
                })
            })
            .collect())
    }

    fn open(&self, path: &str) -> Result<Box<dyn BlockSource + Send>, Error> {
        Ok(Box::new(device::open(Path::new(path))?))
    }

    fn open_writable(
        &self,
        path: &str,
        start: u64,
        len: u64,
    ) -> Result<Box<dyn BlockTarget + Send>, Error> {
        Ok(Box::new(device::open_writable(
            Path::new(path),
            start,
            len,
        )?))
    }

    fn open_writable_container(
        &self,
        path: &str,
        start: u64,
        len: u64,
    ) -> Result<Box<dyn BlockTarget + Send>, Error> {
        Ok(Box::new(device::open_writable_container(
            Path::new(path),
            start,
            len,
        )?))
    }
}

/// One open handle: a read-only disk, or a range opened for writing.
enum Handle {
    Read(Box<dyn BlockSource + Send>),
    Write(Box<dyn BlockTarget + Send>),
}

impl Handle {
    fn len(&self) -> u64 {
        match self {
            Self::Read(s) => s.len(),
            Self::Write(t) => t.len(),
        }
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), Error> {
        match self {
            Self::Read(s) => s.read_at(offset, buf),
            Self::Write(t) => t.read_at(offset, buf),
        }
    }
}

type Reply = Result<Vec<u8>, (ErrorCode, String)>;

fn fail<T>(code: ErrorCode, text: &str) -> Result<T, (ErrorCode, String)> {
    Err((code, text.to_owned()))
}

fn from_engine(e: &Error) -> (ErrorCode, String) {
    // A refusal to write carries its reason for the user, as it is.
    if let Error::ReadOnly { reason } = e {
        return (ErrorCode::Unsupported, reason.to_string());
    }
    let code = match e {
        Error::AccessDenied { .. } => ErrorCode::AccessDenied,
        Error::OutOfBounds { .. } => ErrorCode::OutOfBounds,
        _ => ErrorCode::Io,
    };
    (code, e.to_string())
}

/// The state of one session.
struct State<'d> {
    devices: &'d dyn Devices,
    /// Paths of the latest `ListDevices` reply; `None` before the first.
    listed: Option<Vec<String>>,
    handles: HashMap<u32, Handle>,
    /// The next handle number; `None` once the counter is exhausted.
    next: Option<u32>,
}

impl State<'_> {
    fn list(&mut self, payload: &[u8]) -> Reply {
        ipc::decode_empty(payload)
            .or_else(|_| fail(ErrorCode::Malformed, "ListDevices takes no payload"))?;
        let mut devices = self.devices.list().map_err(|e| from_engine(&e))?;
        devices.truncate(MAX_DEVICES);
        let bytes =
            ipc::encode_device_list(&devices).map_err(|e| (ErrorCode::Io, e.to_string()))?;
        self.listed = Some(devices.into_iter().map(|d| d.path).collect());
        Ok(bytes)
    }

    fn open(&mut self, payload: &[u8]) -> Reply {
        let Ok(req) = OpenDeviceRequest::decode(payload) else {
            return fail(ErrorCode::Malformed, "bad OpenDevice request");
        };
        // The guard: only a path this session listed, byte for byte.
        let listed = self
            .listed
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|p| p == &req.path));
        if !listed {
            return fail(
                ErrorCode::Malformed,
                "path was not in the latest device list",
            );
        }
        if self.handles.len() >= MAX_HANDLES {
            return fail(ErrorCode::TooManyHandles, "too many open devices");
        }
        let Some(handle) = self.next else {
            return fail(ErrorCode::TooManyHandles, "handle numbers exhausted");
        };
        let source = self.devices.open(&req.path).map_err(|e| from_engine(&e))?;
        let reply = OpenDeviceReply {
            device: handle,
            size: source.len(),
            sector_size: source.sector_size(),
        };
        self.next = handle.checked_add(1);
        self.handles.insert(handle, Handle::Read(source));
        Ok(reply.encode())
    }

    fn open_writable(&mut self, payload: &[u8], container: bool) -> Reply {
        let Ok(req) = OpenDeviceWritableRequest::decode(payload) else {
            return fail(ErrorCode::Malformed, "bad OpenDeviceWritable request");
        };
        let listed = self
            .listed
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|p| p == &req.path));
        if !listed {
            return fail(
                ErrorCode::Malformed,
                "path was not in the latest device list",
            );
        }
        if self.handles.len() >= MAX_HANDLES {
            return fail(ErrorCode::TooManyHandles, "too many open devices");
        }
        let Some(handle) = self.next else {
            return fail(ErrorCode::TooManyHandles, "handle numbers exhausted");
        };
        let opened = if container {
            self.devices
                .open_writable_container(&req.path, req.start, req.len)
        } else {
            self.devices.open_writable(&req.path, req.start, req.len)
        };
        let target = opened.map_err(|e| from_engine(&e))?;
        // The reply says what the host gets: exactly the range it asked for.
        if target.len() != req.len {
            return fail(ErrorCode::Io, "the opened range has the wrong length");
        }
        let reply = OpenDeviceReply {
            device: handle,
            size: target.len(),
            sector_size: target.sector_size(),
        };
        self.next = handle.checked_add(1);
        self.handles.insert(handle, Handle::Write(target));
        Ok(reply.encode())
    }

    fn write(&mut self, payload: &[u8]) -> Reply {
        let Ok(req) = WriteDeviceRequest::decode(payload) else {
            return fail(ErrorCode::Malformed, "bad WriteDevice request");
        };
        let Some(handle) = self.handles.get(&req.device) else {
            return fail(ErrorCode::Malformed, "unknown device handle");
        };
        let Handle::Write(target) = handle else {
            return fail(ErrorCode::Malformed, "the device is not open for writing");
        };
        let sector = u64::from(target.sector_size());
        let len = u64::try_from(req.bytes.len()).unwrap_or(u64::MAX);
        if sector == 0 || req.offset % sector != 0 || len % sector != 0 {
            return fail(ErrorCode::Malformed, "write is not sector-aligned");
        }
        match req.offset.checked_add(len) {
            Some(end) if end <= target.len() => {}
            _ => return fail(ErrorCode::OutOfBounds, "write outside the device range"),
        }
        target
            .write_at(req.offset, &req.bytes)
            .map_err(|e| from_engine(&e))?;
        Ok(Vec::new())
    }

    fn flush(&mut self, payload: &[u8]) -> Reply {
        let Ok(req) = FlushDeviceRequest::decode(payload) else {
            return fail(ErrorCode::Malformed, "bad FlushDevice request");
        };
        match self.handles.get(&req.device) {
            Some(Handle::Write(target)) => {
                target.flush().map_err(|e| from_engine(&e))?;
                Ok(Vec::new())
            }
            Some(Handle::Read(_)) => {
                fail(ErrorCode::Malformed, "the device is not open for writing")
            }
            None => fail(ErrorCode::Malformed, "unknown device handle"),
        }
    }

    fn read(&mut self, payload: &[u8]) -> Reply {
        let Ok(req) = ReadDeviceRequest::decode(payload) else {
            return fail(ErrorCode::Malformed, "bad ReadDevice request");
        };
        let Some(source) = self.handles.get(&req.device) else {
            return fail(ErrorCode::Malformed, "unknown device handle");
        };
        let size = source.len();
        let len = u64::from(req.len);
        match req.offset.checked_add(len) {
            Some(end) if end <= size => {}
            _ => return fail(ErrorCode::OutOfBounds, "read outside the device"),
        }
        let mut buf =
            vec![0u8; usize::try_from(req.len).map_err(|_| (ErrorCode::Malformed, String::new()))?];
        source
            .read_at(req.offset, &mut buf)
            .map_err(|e| from_engine(&e))?;
        Ok(buf)
    }

    fn close(&mut self, payload: &[u8]) -> Reply {
        let Ok(req) = CloseDeviceRequest::decode(payload) else {
            return fail(ErrorCode::Malformed, "bad CloseDevice request");
        };
        match self.handles.remove(&req.device) {
            Some(_) => Ok(Vec::new()),
            None => fail(ErrorCode::Malformed, "unknown device handle"),
        }
    }
}

fn send_reply<W: Write>(w: &mut W, frame: &Frame, reply: Reply) -> Result<(), ProtocolError> {
    match reply {
        Ok(payload) => ipc::write_frame(w, frame.id, frame.kind, FLAG_REPLY, &payload),
        Err((code, message)) => {
            let payload = ErrorPayload { code, message }.encode();
            ipc::write_frame(w, frame.id, frame.kind, FLAG_REPLY | FLAG_ERROR, &payload)
        }
    }
}

/// Runs one session to its end. `Ok(())` is a clean close by the host; an
/// error is a protocol or transport failure. `hello_done` is called once the
/// host's Hello has been accepted (the pipe code uses it to disarm its
/// handshake timeout).
pub fn serve<S: Read + Write>(
    stream: &mut S,
    devices: &dyn Devices,
    hello_done: &dyn Fn(),
) -> Result<(), ProtocolError> {
    let build = env!("CARGO_PKG_VERSION");
    let ours = Hello::new(ROLE_HELPER, "Disk Atlas helper", build).encode()?;
    ipc::write_frame(stream, 0, KIND_HELLO, 0, &ours)?;
    let first = ipc::read_frame(stream)?.ok_or(ProtocolError::UnexpectedEof)?;
    if first.kind != KIND_HELLO || first.id != 0 || first.flags != 0 {
        return Err(ProtocolError::Unexpected("first frame is not a Hello"));
    }
    Hello::decode(&first.payload)?.check(ROLE_HOST)?;
    hello_done();

    let mut state = State {
        devices,
        listed: None,
        handles: HashMap::new(),
        next: Some(1),
    };
    while let Some(frame) = ipc::read_frame(stream)? {
        if frame.is_reply() {
            return Err(ProtocolError::Unexpected("reply from the host"));
        }
        if frame.is_notification() {
            if frame.kind == KIND_LOG {
                continue;
            }
            return Err(ProtocolError::Unexpected("notification of a request kind"));
        }
        let reply = match frame.kind {
            KIND_LIST_DEVICES => state.list(&frame.payload),
            KIND_OPEN_DEVICE => state.open(&frame.payload),
            KIND_READ_DEVICE => state.read(&frame.payload),
            KIND_CLOSE_DEVICE => state.close(&frame.payload),
            KIND_OPEN_DEVICE_WRITABLE => state.open_writable(&frame.payload, false),
            KIND_OPEN_DEVICE_WRITABLE_CONTAINER => state.open_writable(&frame.payload, true),
            KIND_WRITE_DEVICE => state.write(&frame.payload),
            KIND_FLUSH_DEVICE => state.flush(&frame.payload),
            KIND_HELLO => return Err(ProtocolError::Unexpected("second Hello")),
            _ => fail(ErrorCode::UnknownKind, "unknown message kind"),
        };
        send_reply(stream, &frame, reply)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use disk_atlas_lib::ipc::{FLAG_NO_REPLY, read_frame, write_frame};

    use super::*;

    struct Mem(Vec<u8>);

    impl BlockSource for Mem {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn sector_size(&self) -> u32 {
            512
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), Error> {
            let start = usize::try_from(offset).unwrap();
            buf.copy_from_slice(&self.0[start..start + buf.len()]);
            Ok(())
        }
    }

    struct Fake;

    impl Devices for Fake {
        fn list(&self) -> Result<Vec<Device>, Error> {
            Ok(vec![Device {
                path: "disk0".into(),
                model: None,
                size: 1024,
                sector_size: 512,
                removable: false,
            }])
        }
        fn open(&self, path: &str) -> Result<Box<dyn BlockSource + Send>, Error> {
            assert_eq!(path, "disk0", "the guard let an unlisted path through");
            Ok(Box::new(Mem((0..1024u32).map(|i| i as u8).collect())))
        }
        fn open_writable(
            &self,
            path: &str,
            start: u64,
            len: u64,
        ) -> Result<Box<dyn BlockTarget + Send>, Error> {
            assert_eq!(path, "disk0", "the guard let an unlisted path through");
            if start != 512 {
                // The engine's guard said no.
                return Err(Error::ReadOnly {
                    reason: "not an Apple partition".into(),
                });
            }
            Ok(Box::new(MemW(std::sync::Mutex::new(vec![
                0u8;
                usize::try_from(
                    len
                )
                .unwrap()
            ]))))
        }
        fn open_writable_container(
            &self,
            path: &str,
            _start: u64,
            len: u64,
        ) -> Result<Box<dyn BlockTarget + Send>, Error> {
            assert_eq!(path, "disk0", "the guard let an unlisted path through");
            // The guard's content test is skipped for a volume the host proved: a range at 0 opens.
            Ok(Box::new(MemW(std::sync::Mutex::new(vec![
                0u8;
                usize::try_from(
                    len
                )
                .unwrap()
            ]))))
        }
    }

    /// A writable range of `len` zero bytes, sector size 512.
    struct MemW(std::sync::Mutex<Vec<u8>>);

    impl BlockSource for MemW {
        fn len(&self) -> u64 {
            self.0.lock().unwrap().len() as u64
        }
        fn sector_size(&self) -> u32 {
            512
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), Error> {
            let start = usize::try_from(offset).unwrap();
            buf.copy_from_slice(&self.0.lock().unwrap()[start..start + buf.len()]);
            Ok(())
        }
    }

    impl BlockTarget for MemW {
        fn write_at(&self, offset: u64, buf: &[u8]) -> Result<(), Error> {
            let start = usize::try_from(offset).unwrap();
            self.0.lock().unwrap()[start..start + buf.len()].copy_from_slice(buf);
            Ok(())
        }
        fn flush(&self) -> Result<(), Error> {
            Ok(())
        }
    }

    /// Host side of a script: Hello first, then the given requests.
    fn script(requests: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        let hello = Hello::new(ROLE_HOST, "test", "0").encode().unwrap();
        write_frame(&mut out, 0, KIND_HELLO, 0, &hello).unwrap();
        for (i, (kind, payload)) in requests.iter().enumerate() {
            write_frame(&mut out, i as u32 + 1, *kind, 0, payload).unwrap();
        }
        out
    }

    struct Duplex {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Runs a session; returns the result and the reply frames after the helper's Hello.
    fn run(input: Vec<u8>) -> (Result<(), ProtocolError>, Vec<Frame>) {
        let mut s = Duplex {
            input: Cursor::new(input),
            output: Vec::new(),
        };
        let result = serve(&mut s, &Fake, &|| {});
        let mut replies = Vec::new();
        let mut out = &s.output[..];
        while let Some(f) = read_frame(&mut out).unwrap() {
            replies.push(f);
        }
        assert_eq!(replies.remove(0).kind, KIND_HELLO);
        (result, replies)
    }

    fn code(f: &Frame) -> ErrorCode {
        assert!(f.is_reply() && f.is_error(), "expected an error reply");
        ErrorPayload::decode(&f.payload).unwrap().code
    }

    fn open_req(path: &str) -> Vec<u8> {
        OpenDeviceRequest { path: path.into() }.encode().unwrap()
    }

    #[test]
    fn open_needs_a_listing_and_an_exact_listed_path() {
        let (res, r) = run(script(&[
            (KIND_OPEN_DEVICE, open_req("disk0")), // before any list
            (KIND_LIST_DEVICES, vec![]),
            (KIND_OPEN_DEVICE, open_req("disk0 ")), // not byte for byte
            (KIND_OPEN_DEVICE, open_req("DISK0")),
            (KIND_OPEN_DEVICE, open_req("disk0")),
        ]));
        assert!(res.is_ok());
        assert_eq!(code(&r[0]), ErrorCode::Malformed);
        assert!(!r[1].is_error());
        assert_eq!(code(&r[2]), ErrorCode::Malformed);
        assert_eq!(code(&r[3]), ErrorCode::Malformed);
        let ok = OpenDeviceReply::decode(&r[4].payload).unwrap();
        assert_eq!((ok.device, ok.size, ok.sector_size), (1, 1024, 512));
    }

    #[test]
    fn reads_are_bounded_and_handles_checked() {
        let read = |device, offset, len| {
            (
                KIND_READ_DEVICE,
                ReadDeviceRequest {
                    device,
                    offset,
                    len,
                }
                .encode()
                .unwrap(),
            )
        };
        let (res, r) = run(script(&[
            (KIND_LIST_DEVICES, vec![]),
            (KIND_OPEN_DEVICE, open_req("disk0")),
            read(1, 1000, 25),    // past the end
            read(1, u64::MAX, 2), // overflow
            read(9, 0, 1),        // unknown handle
            read(1, 4, 3),        // fine
            (KIND_CLOSE_DEVICE, CloseDeviceRequest { device: 1 }.encode()),
            read(1, 0, 1), // closed
        ]));
        assert!(res.is_ok());
        assert_eq!(code(&r[2]), ErrorCode::OutOfBounds);
        assert_eq!(code(&r[3]), ErrorCode::OutOfBounds);
        assert_eq!(code(&r[4]), ErrorCode::Malformed);
        assert_eq!(r[5].payload, vec![4, 5, 6]);
        assert!(!r[6].is_error());
        assert_eq!(code(&r[7]), ErrorCode::Malformed);
    }

    fn open_w(path: &str, start: u64, len: u64) -> (u16, Vec<u8>) {
        (
            KIND_OPEN_DEVICE_WRITABLE,
            OpenDeviceWritableRequest {
                path: path.into(),
                start,
                len,
            }
            .encode()
            .unwrap(),
        )
    }

    fn write_req(device: u32, offset: u64, bytes: Vec<u8>) -> (u16, Vec<u8>) {
        (
            KIND_WRITE_DEVICE,
            WriteDeviceRequest {
                device,
                offset,
                bytes,
            }
            .encode()
            .unwrap(),
        )
    }

    #[test]
    fn writable_open_needs_a_listing_and_the_engine_guard() {
        let (res, r) = run(script(&[
            open_w("disk0", 512, 2048), // before any list
            (KIND_LIST_DEVICES, vec![]),
            open_w("disk1", 512, 2048), // not listed
            open_w("disk0", 0, 2048),   // the guard refuses
            open_w("disk0", 512, 2048),
        ]));
        assert!(res.is_ok());
        assert_eq!(code(&r[0]), ErrorCode::Malformed);
        assert_eq!(code(&r[2]), ErrorCode::Malformed);
        assert_eq!(code(&r[3]), ErrorCode::Unsupported);
        assert_eq!(
            ErrorPayload::decode(&r[3].payload).unwrap().message,
            "not an Apple partition"
        );
        let ok = OpenDeviceReply::decode(&r[4].payload).unwrap();
        assert_eq!((ok.device, ok.size, ok.sector_size), (1, 2048, 512));
    }

    #[test]
    fn the_container_kind_reaches_the_guard_with_the_flag_and_only_after_a_listing() {
        let open_c = |path: &str, start, len| {
            (
                KIND_OPEN_DEVICE_WRITABLE_CONTAINER,
                OpenDeviceWritableRequest {
                    path: path.into(),
                    start,
                    len,
                }
                .encode()
                .unwrap(),
            )
        };
        let (res, r) = run(script(&[
            open_c("disk0", 0, 2048), // before any list
            (KIND_LIST_DEVICES, vec![]),
            open_c("disk1", 0, 2048), // not listed
            open_w("disk0", 0, 2048), // the plain kind: the guard refuses (no recognised content)
            open_c("disk0", 0, 2048), // the container kind: a volume the host proved, accepted
        ]));
        assert!(res.is_ok());
        assert_eq!(code(&r[0]), ErrorCode::Malformed);
        assert_eq!(code(&r[2]), ErrorCode::Malformed);
        assert_eq!(code(&r[3]), ErrorCode::Unsupported);
        let ok = OpenDeviceReply::decode(&r[4].payload).unwrap();
        assert_eq!((ok.size, ok.sector_size), (2048, 512));
    }

    #[test]
    fn writes_are_aligned_bounded_and_only_on_a_write_handle() {
        let flush = |device| (KIND_FLUSH_DEVICE, FlushDeviceRequest { device }.encode());
        let (res, r) = run(script(&[
            (KIND_LIST_DEVICES, vec![]),
            open_w("disk0", 512, 2048),            // handle 1, writable
            (KIND_OPEN_DEVICE, open_req("disk0")), // handle 2, read-only
            write_req(2, 0, vec![1; 512]),         // on a read handle
            flush(2),                              // flush of a read handle
            write_req(1, 1, vec![1; 512]),         // unaligned offset
            write_req(1, 0, vec![1; 100]),         // unaligned length
            write_req(1, 1536, vec![1; 1024]),     // past the range
            write_req(1, u64::MAX - 511, vec![1; 512]), // overflow
            write_req(1, 0, vec![1; 4 * 1024 * 1024]), // over the range (and a full MAX_WRITE)
            write_req(9, 0, vec![1; 512]),         // unknown handle
            write_req(1, 512, vec![7; 512]),       // fine
            flush(1),
            (
                KIND_READ_DEVICE,
                ReadDeviceRequest {
                    device: 1,
                    offset: 512,
                    len: 2,
                }
                .encode()
                .unwrap(),
            ),
        ]));
        assert!(res.is_ok());
        assert_eq!(code(&r[3]), ErrorCode::Malformed);
        assert_eq!(code(&r[4]), ErrorCode::Malformed);
        assert_eq!(code(&r[5]), ErrorCode::Malformed);
        assert_eq!(code(&r[6]), ErrorCode::Malformed);
        assert_eq!(code(&r[7]), ErrorCode::OutOfBounds);
        assert_eq!(code(&r[8]), ErrorCode::OutOfBounds);
        assert_eq!(code(&r[9]), ErrorCode::OutOfBounds);
        assert_eq!(code(&r[10]), ErrorCode::Malformed);
        assert!(!r[11].is_error() && r[11].payload.is_empty());
        assert!(!r[12].is_error() && r[12].payload.is_empty());
        assert_eq!(r[13].payload, vec![7, 7]);
    }

    #[test]
    fn an_oversized_write_is_malformed_and_ends_nothing() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&0u64.to_le_bytes());
        raw.extend_from_slice(&(4u32 * 1024 * 1024 + 512).to_le_bytes());
        raw.extend_from_slice(&vec![0u8; 4 * 1024 * 1024 + 512]);
        let (res, r) = run(script(&[
            (KIND_LIST_DEVICES, vec![]),
            open_w("disk0", 512, 2048),
            (KIND_WRITE_DEVICE, raw),
            (KIND_WRITE_DEVICE, vec![1, 2, 3]), // truncated
            (KIND_FLUSH_DEVICE, vec![]),        // truncated
        ]));
        assert!(res.is_ok());
        assert_eq!(code(&r[2]), ErrorCode::Malformed);
        assert_eq!(code(&r[3]), ErrorCode::Malformed);
        assert_eq!(code(&r[4]), ErrorCode::Malformed);
    }

    #[test]
    fn unknown_kind_is_code_11_and_the_session_goes_on() {
        let (res, r) = run(script(&[(0x0300, vec![]), (KIND_LIST_DEVICES, vec![])]));
        assert!(res.is_ok());
        assert_eq!(code(&r[0]), ErrorCode::UnknownKind);
        assert_eq!((r[0].id, r[0].kind), (1, 0x0300));
        assert!(!r[1].is_error());
    }

    #[test]
    fn protocol_errors_end_the_session() {
        // Truncated frame after a valid request.
        let mut bytes = script(&[(KIND_LIST_DEVICES, vec![])]);
        bytes.extend_from_slice(&[9, 0, 0]);
        let (res, r) = run(bytes);
        assert!(res.is_err());
        assert_eq!(r.len(), 1);
        // A reply frame from the host, then a request that must not be answered.
        let mut bytes = script(&[]);
        write_frame(&mut bytes, 1, KIND_LIST_DEVICES, FLAG_REPLY, &[]).unwrap();
        write_frame(&mut bytes, 2, KIND_LIST_DEVICES, 0, &[]).unwrap();
        let (res, r) = run(bytes);
        assert!(res.is_err() && r.is_empty());
        // A NO_REPLY frame of a request kind ends it; a Log does not.
        let mut bytes = script(&[]);
        write_frame(&mut bytes, 1, KIND_LOG, FLAG_NO_REPLY, b"x").unwrap();
        write_frame(&mut bytes, 2, KIND_READ_DEVICE, FLAG_NO_REPLY, &[]).unwrap();
        assert!(run(bytes).0.is_err());
        // Wrong role in Hello.
        let mut bytes = Vec::new();
        let hello = Hello::new(ROLE_HELPER, "x", "0").encode().unwrap();
        write_frame(&mut bytes, 0, KIND_HELLO, 0, &hello).unwrap();
        assert!(run(bytes).0.is_err());
        // Malformed payload of a known kind is code 10, not the end.
        let (res, r) = run(script(&[(KIND_READ_DEVICE, vec![1, 2, 3])]));
        assert!(res.is_ok());
        assert_eq!(code(&r[0]), ErrorCode::Malformed);
    }
}
