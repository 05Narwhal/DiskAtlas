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

//! The host side of the device-helper protocol (`provider-protocol.md` §4.4, §7).
//!
//! [`HelperSession`] owns one pipe to the helper: a reader thread that routes
//! replies to the callers waiting for them, and a mutex-guarded write end.
//! [`RemoteDevice`] is a read-only [`BlockSource`] over one device the helper
//! opened. Plain threads; no executor.
//!
//! Everything the helper sends is hostile. Any frame that breaks the protocol
//! ends the session: every waiting and every later call fails with an `Io`
//! error ("the device helper stopped").

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

use crate::error::{Error, IoContext, Result};
use crate::io::block::{BlockSource, check_range};

use super::{
    CloseDeviceRequest, Device, ErrorCode, ErrorPayload, HELLO_TIMEOUT, Hello, KIND_CLOSE_DEVICE,
    KIND_HELLO, KIND_LIST_DEVICES, KIND_LOG, KIND_OPEN_DEVICE, KIND_READ_DEVICE, MAX_IN_FLIGHT,
    MAX_READ, OpenDeviceReply, OpenDeviceRequest, ProtocolError, REQUEST_TIMEOUT, ROLE_HELPER,
    ROLE_HOST, ReadDeviceRequest, decode_device_list, read_frame, write_frame,
};

/// Timed-out ids remembered so a late reply is discarded rather than fatal.
const MAX_TIMED_OUT: usize = 1024;
/// Timeouts in a row that end the session.
const MAX_TIMEOUTS_IN_ROW: u32 = 3;

/// A reply routed to its waiter.
struct Reply {
    error: bool,
    payload: Vec<u8>,
}

/// Why a call produced no reply.
enum Failure {
    /// The session is dead.
    Dead,
    /// No reply within `REQUEST_TIMEOUT`.
    Timeout,
}

struct Waiter {
    kind: u16,
    tx: SyncSender<Reply>,
}

struct State {
    waiters: HashMap<u32, Waiter>,
    timed_out: HashSet<u32>,
    next_id: u32,
    dead: bool,
    timeouts_in_row: u32,
}

/// A hook run once when the session ends (see [`HelperSession::start_with_closer`]).
pub type Closer = Box<dyn Fn() + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    /// Taken and run by the first `kill`.
    closer: Mutex<Option<Closer>>,
    /// Signalled when a waiter is removed or the session dies.
    room: Condvar,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
}

type HelloResult = std::result::Result<Hello, ProtocolError>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn helper_context() -> IoContext {
    IoContext::Path {
        op: "talking to",
        path: PathBuf::from("the device helper"),
    }
}

fn io_error(message: impl Into<String>) -> Error {
    Error::Io {
        context: helper_context(),
        source: io::Error::other(message.into()),
    }
}

fn failure_error(f: Failure) -> Error {
    match f {
        Failure::Dead => io_error("the device helper stopped"),
        Failure::Timeout => io_error("the device helper did not answer"),
    }
}

impl Shared {
    /// Ends the session: wakes every waiter with a failure and closes the
    /// write end, which makes the helper exit. Idempotent. Never blocks on
    /// the writer: a thread that is mid-write notices the end itself.
    fn kill(&self) {
        {
            let mut st = lock(&self.state);
            st.dead = true;
            // Dropping the senders wakes each waiter with `Disconnected`.
            st.waiters.clear();
        }
        self.room.notify_all();
        if let Ok(mut w) = self.writer.try_lock() {
            *w = None;
        }
        // Run outside every lock, once: the first caller takes the hook.
        let closer = lock(&self.closer).take();
        if let Some(close) = closer {
            close();
        }
    }

    fn is_dead(&self) -> bool {
        lock(&self.state).dead
    }

    /// Writes one frame whole, under the write lock. A failure ends the session.
    fn write(&self, id: u32, kind: u16, payload: &[u8]) -> std::result::Result<(), Failure> {
        let mut guard = lock(&self.writer);
        let Some(w) = guard.as_mut() else {
            return Err(Failure::Dead);
        };
        if write_frame(w.as_mut(), id, kind, 0, payload).is_err() {
            *guard = None;
            drop(guard);
            self.kill();
            return Err(Failure::Dead);
        }
        Ok(())
    }

    /// Registers a request, waiting for room under `MAX_IN_FLIGHT` when
    /// `limit` is set. Returns the id and the channel its reply arrives on.
    fn register(
        &self,
        kind: u16,
        limit: bool,
    ) -> std::result::Result<(u32, Receiver<Reply>), Failure> {
        let deadline = Instant::now().checked_add(REQUEST_TIMEOUT);
        let mut st = lock(&self.state);
        loop {
            if st.dead {
                return Err(Failure::Dead);
            }
            if !limit || st.waiters.len() < MAX_IN_FLIGHT {
                break;
            }
            let left = deadline.map_or(REQUEST_TIMEOUT, |d| {
                d.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return Err(Failure::Timeout);
            }
            st = self
                .room
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        // At most `taken` ids are in use, so a free one turns up within
        // `taken + 1` steps.
        let taken = st.waiters.len().saturating_add(st.timed_out.len());
        let mut tries = 0usize;
        let id = loop {
            let id = st.next_id;
            st.next_id = match id.wrapping_add(1) {
                0 => 1,
                n => n,
            };
            if !st.waiters.contains_key(&id) && !st.timed_out.contains(&id) {
                break id;
            }
            tries = tries.saturating_add(1);
            if tries > taken {
                return Err(Failure::Dead);
            }
        };
        let (tx, rx) = mpsc::sync_channel(1);
        st.waiters.insert(id, Waiter { kind, tx });
        Ok((id, rx))
    }

    /// Sends a request and waits for its reply.
    fn request(&self, kind: u16, payload: &[u8]) -> std::result::Result<Reply, Failure> {
        let (id, rx) = self.register(kind, true)?;
        self.write(id, kind, payload)?;
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(reply) => {
                lock(&self.state).timeouts_in_row = 0;
                Ok(reply)
            }
            Err(RecvTimeoutError::Disconnected) => Err(Failure::Dead),
            Err(RecvTimeoutError::Timeout) => {
                let mut st = lock(&self.state);
                if st.waiters.remove(&id).is_none() {
                    // The reply (or the end of the session) raced the timer.
                    drop(st);
                    return rx.try_recv().map_err(|_| Failure::Dead);
                }
                st.timed_out.insert(id);
                st.timeouts_in_row = st.timeouts_in_row.saturating_add(1);
                let end =
                    st.timeouts_in_row >= MAX_TIMEOUTS_IN_ROW || st.timed_out.len() > MAX_TIMED_OUT;
                drop(st);
                self.room.notify_one();
                if end {
                    self.kill();
                }
                Err(Failure::Timeout)
            }
        }
    }

    /// Sends a request and does not wait: the reply, when it comes, is
    /// matched and dropped. Does not wait for room under `MAX_IN_FLIGHT`.
    fn post(&self, kind: u16, payload: &[u8]) {
        if let Ok((id, _rx)) = self.register(kind, false) {
            let _ = self.write(id, kind, payload);
        }
    }

    /// A reply from the reader thread. Returns false on a protocol error.
    fn deliver(&self, id: u32, kind: u16, error: bool, payload: Vec<u8>) -> bool {
        let mut st = lock(&self.state);
        if let Some(w) = st.waiters.remove(&id) {
            drop(st);
            self.room.notify_one();
            if w.kind != kind {
                return false;
            }
            // Capacity 1 and one reply per id: never blocks. A posted close
            // has dropped its receiver, which is fine.
            let _ = w.tx.try_send(Reply { error, payload });
            true
        } else {
            // A reply to a request that timed out earlier is discarded.
            st.timed_out.remove(&id)
        }
    }
}

/// Reads the helper's frames until the pipe ends or breaks the protocol.
fn reader_loop(shared: &Shared, mut r: impl Read, hello_tx: &SyncSender<HelloResult>) {
    let first = match read_frame(&mut r) {
        Ok(Some(f)) if f.id == 0 && f.kind == KIND_HELLO && f.flags == 0 => {
            Hello::decode(&f.payload).and_then(|h| h.check(ROLE_HELPER).map(|()| h))
        }
        Ok(Some(_)) => Err(ProtocolError::Unexpected("first frame is not a Hello")),
        Ok(None) => Err(ProtocolError::UnexpectedEof),
        Err(e) => Err(e),
    };
    let ok = first.is_ok();
    let _ = hello_tx.send(first);
    if !ok {
        shared.kill();
        return;
    }
    while let Ok(Some(f)) = read_frame(&mut r) {
        let fine = if f.is_reply() {
            shared.deliver(f.id, f.kind, f.is_error(), f.payload)
        } else {
            // The only frame the helper may send unprompted is a Log.
            f.is_notification() && f.kind == KIND_LOG
        };
        if !fine {
            break;
        }
    }
    shared.kill();
}

/// One pipe to the device helper, after the handshake.
pub struct HelperSession {
    shared: Arc<Shared>,
}

impl HelperSession {
    /// Sends the host `Hello`, waits at most `HELLO_TIMEOUT` for the helper's
    /// (role 3, version 1) and starts the reader thread.
    ///
    /// A transport that is one duplex handle is passed as a clone for one side.
    pub fn start(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        name: &str,
    ) -> Result<Arc<Self>> {
        Self::start_with_closer(reader, writer, name, None)
    }

    /// Like [`start`](Self::start), with a hook that `shutdown`, `Drop` or any
    /// protocol failure runs exactly once, after the write end is dropped. A
    /// transport whose reader and writer share one handle uses it to wake the
    /// blocked reader (`CancelIoEx`), because dropping the writer closes nothing.
    pub fn start_with_closer(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        name: &str,
        closer: Option<Closer>,
    ) -> Result<Arc<Self>> {
        let hello = Hello::new(ROLE_HOST, name, env!("CARGO_PKG_VERSION"))
            .encode()
            .map_err(|e| io_error(e.to_string()))?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                waiters: HashMap::new(),
                timed_out: HashSet::new(),
                next_id: 1,
                dead: false,
                timeouts_in_row: 0,
            }),
            room: Condvar::new(),
            closer: Mutex::new(closer),
            writer: Mutex::new(Some(Box::new(writer))),
        });
        // From here the session's Drop ends everything on any early return.
        let session = Arc::new(Self {
            shared: Arc::clone(&shared),
        });
        let (hello_tx, hello_rx) = mpsc::sync_channel(1);
        let for_reader = Arc::clone(&shared);
        thread::Builder::new()
            .name("device-helper-reader".into())
            .spawn(move || reader_loop(&for_reader, reader, &hello_tx))
            .map_err(|e| Error::io(helper_context(), e))?;
        shared.write(0, KIND_HELLO, &hello).map_err(failure_error)?;
        match hello_rx.recv_timeout(HELLO_TIMEOUT) {
            Ok(Ok(_)) => Ok(session),
            Ok(Err(e)) => Err(io_error(format!("the device helper handshake failed: {e}"))),
            Err(_) => Err(io_error("the device helper did not say hello")),
        }
    }

    /// False once the session has ended.
    pub fn is_alive(&self) -> bool {
        !self.shared.is_dead()
    }

    /// Ends the session from the host's side: closes the write end.
    pub fn shutdown(&self) {
        self.shared.kill();
    }

    /// The payload of a non-error reply, or the error it carries. An error
    /// payload that does not decode ends the session.
    fn ok_payload(&self, reply: Reply, read: Option<(u64, u64, u64)>) -> Result<Vec<u8>> {
        if !reply.error {
            return Ok(reply.payload);
        }
        match ErrorPayload::decode(&reply.payload) {
            Ok(p) => Err(map_remote_error(&p, read)),
            Err(e) => Err(self.protocol_error(&e.to_string())),
        }
    }

    fn protocol_error(&self, what: &str) -> Error {
        self.shared.kill();
        io_error(format!("the device helper broke the protocol: {what}"))
    }

    /// The devices the helper can see.
    pub fn list_devices(&self) -> Result<Vec<Device>> {
        let reply = self
            .shared
            .request(KIND_LIST_DEVICES, &[])
            .map_err(failure_error)?;
        let payload = self.ok_payload(reply, None)?;
        decode_device_list(&payload).map_err(|e| self.protocol_error(&e.to_string()))
    }

    /// Opens a device by a path from the latest [`list_devices`](Self::list_devices).
    pub fn open_device(self: &Arc<Self>, path: &str) -> Result<RemoteDevice> {
        let payload = OpenDeviceRequest {
            path: path.to_owned(),
        }
        .encode()
        .map_err(|e| io_error(e.to_string()))?;
        let reply = self
            .shared
            .request(KIND_OPEN_DEVICE, &payload)
            .map_err(failure_error)?;
        let payload = self.ok_payload(reply, None)?;
        let open =
            OpenDeviceReply::decode(&payload).map_err(|e| self.protocol_error(&e.to_string()))?;
        let sector_ok =
            (512..=65536).contains(&open.sector_size) && open.sector_size.is_power_of_two();
        if !sector_ok {
            return Err(self.protocol_error("device sector size out of range"));
        }
        Ok(RemoteDevice {
            session: Arc::clone(self),
            handle: open.device,
            size: open.size,
            sector_size: open.sector_size,
        })
    }
}

impl Drop for HelperSession {
    fn drop(&mut self) {
        self.shared.kill();
    }
}

/// Maps an error payload to the engine's `Error` (§3). `read` is the
/// (offset, len, size) of the read it answers, when it answers one.
fn map_remote_error(p: &ErrorPayload, read: Option<(u64, u64, u64)>) -> Error {
    match (p.code, read) {
        (ErrorCode::AccessDenied, Some((offset, len, _))) => Error::AccessDenied {
            context: IoContext::Read { offset, len },
        },
        (ErrorCode::AccessDenied, None) => Error::AccessDenied {
            context: helper_context(),
        },
        (ErrorCode::OutOfBounds, Some((offset, len, size))) => {
            Error::OutOfBounds { offset, len, size }
        }
        _ => io_error(p.message.clone()),
    }
}

/// A read-only block source over one device the helper opened.
///
/// Dropping it asks the helper to close the handle, without waiting.
pub struct RemoteDevice {
    session: Arc<HelperSession>,
    handle: u32,
    size: u64,
    sector_size: u32,
}

impl RemoteDevice {
    /// One `ReadDevice` of exactly `buf.len()` (at most `MAX_READ`) bytes.
    fn read_one(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let wide = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        let len = u32::try_from(buf.len()).map_err(|_| Error::OutOfBounds {
            offset,
            len: wide,
            size: self.size,
        })?;
        let payload = ReadDeviceRequest {
            device: self.handle,
            offset,
            len,
        }
        .encode()
        .map_err(|e| io_error(e.to_string()))?;
        let reply = self
            .session
            .shared
            .request(KIND_READ_DEVICE, &payload)
            .map_err(failure_error)?;
        let data = self
            .session
            .ok_payload(reply, Some((offset, wide, self.size)))?;
        if data.len() != buf.len() {
            return Err(self
                .session
                .protocol_error("read reply has the wrong length"));
        }
        buf.copy_from_slice(&data);
        Ok(())
    }
}

impl BlockSource for RemoteDevice {
    fn len(&self) -> u64 {
        self.size
    }

    fn sector_size(&self) -> u32 {
        self.sector_size
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        check_range(offset, buf.len(), self.size)?;
        let max = usize::try_from(MAX_READ).unwrap_or(usize::MAX);
        let mut at = offset;
        for chunk in buf.chunks_mut(max) {
            self.read_one(at, chunk)?;
            let wide = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
            // In range (checked above), so this cannot overflow.
            at = at.checked_add(wide).ok_or(Error::OutOfBounds {
                offset,
                len: wide,
                size: self.size,
            })?;
        }
        Ok(())
    }
}

impl Drop for RemoteDevice {
    fn drop(&mut self) {
        let payload = CloseDeviceRequest {
            device: self.handle,
        }
        .encode();
        self.session.shared.post(KIND_CLOSE_DEVICE, &payload);
    }
}
