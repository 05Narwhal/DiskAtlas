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

//! Host-side client tests against a fake helper thread.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use super::*;
use crate::error::Error;
use crate::io::block::BlockSource;

struct ChanReader {
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for ChanReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(b) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

struct ChanWriter(Sender<Vec<u8>>);

impl Write for ChanWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0
            .send(b.to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn pipe() -> (ChanWriter, ChanReader) {
    let (tx, rx) = channel();
    (
        ChanWriter(tx),
        ChanReader {
            rx,
            buf: Vec::new(),
            pos: 0,
        },
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Good,
    ShortRead,
    WrongRole,
    /// A helper that predates writing: every unknown kind is `UnknownKind`.
    OldHelper,
    /// The helper's guard refuses every writable open.
    RefuseWrite,
}

struct Fake {
    reads: Arc<AtomicUsize>,
    closes: Arc<AtomicUsize>,
    writes: Arc<AtomicUsize>,
    flushes: Arc<AtomicUsize>,
}

const DEV_SIZE: u64 = 20 * 1024 * 1024;

fn pattern(offset: u64, i: usize) -> u8 {
    (offset as usize).wrapping_add(i) as u8
}

/// Starts a fake helper; returns the host's reader and writer ends.
fn spawn_fake(mode: Mode) -> (ChanReader, ChanWriter, Fake) {
    let (host_w, mut helper_r) = pipe();
    let (mut helper_w, host_r) = pipe();
    let fake = Fake {
        reads: Arc::new(AtomicUsize::new(0)),
        closes: Arc::new(AtomicUsize::new(0)),
        writes: Arc::new(AtomicUsize::new(0)),
        flushes: Arc::new(AtomicUsize::new(0)),
    };
    let (reads, closes) = (Arc::clone(&fake.reads), Arc::clone(&fake.closes));
    let (writes, flushes) = (Arc::clone(&fake.writes), Arc::clone(&fake.flushes));
    thread::spawn(move || {
        let role = if mode == Mode::WrongRole {
            ROLE_EXTENSION
        } else {
            ROLE_HELPER
        };
        let hello = Hello::new(role, "fake", "0").encode().unwrap();
        write_frame(&mut helper_w, 0, KIND_HELLO, 0, &hello).unwrap();
        while let Ok(Some(f)) = read_frame(&mut helper_r) {
            let (kind, payload) = match f.kind {
                KIND_HELLO => continue,
                KIND_LIST_DEVICES => {
                    let d = Device {
                        path: "/dev/x".into(),
                        model: None,
                        size: DEV_SIZE,
                        sector_size: 512,
                        removable: false,
                    };
                    (f.kind, encode_device_list(&[d]).unwrap())
                }
                KIND_OPEN_DEVICE => {
                    let r = OpenDeviceReply {
                        device: 7,
                        size: DEV_SIZE,
                        sector_size: 512,
                    };
                    (f.kind, r.encode())
                }
                KIND_READ_DEVICE => {
                    reads.fetch_add(1, Ordering::SeqCst);
                    let r = ReadDeviceRequest::decode(&f.payload).unwrap();
                    let mut n = r.len as usize;
                    if mode == Mode::ShortRead {
                        n -= 1;
                    }
                    let data: Vec<u8> = (0..n).map(|i| pattern(r.offset, i)).collect();
                    (f.kind, data)
                }
                KIND_CLOSE_DEVICE => {
                    closes.fetch_add(1, Ordering::SeqCst);
                    (f.kind, Vec::new())
                }
                KIND_OPEN_DEVICE_WRITABLE if mode != Mode::OldHelper => {
                    let req = OpenDeviceWritableRequest::decode(&f.payload).unwrap();
                    if mode == Mode::RefuseWrite {
                        let e = ErrorPayload {
                            code: ErrorCode::Unsupported,
                            message: "not an Apple partition".into(),
                        };
                        let flags = FLAG_REPLY | FLAG_ERROR;
                        write_frame(&mut helper_w, f.id, f.kind, flags, &e.encode()).unwrap();
                        continue;
                    }
                    let r = OpenDeviceReply {
                        device: 8,
                        size: req.len,
                        sector_size: 512,
                    };
                    (f.kind, r.encode())
                }
                KIND_WRITE_DEVICE => {
                    let r = WriteDeviceRequest::decode(&f.payload).unwrap();
                    assert_eq!(r.offset % 512, 0, "unaligned offset reached the helper");
                    assert_eq!(
                        r.bytes.len() % 512,
                        0,
                        "unaligned length reached the helper"
                    );
                    writes.fetch_add(1, Ordering::SeqCst);
                    (f.kind, Vec::new())
                }
                KIND_FLUSH_DEVICE => {
                    flushes.fetch_add(1, Ordering::SeqCst);
                    (f.kind, Vec::new())
                }
                _ if mode == Mode::OldHelper => {
                    let e = ErrorPayload {
                        code: ErrorCode::UnknownKind,
                        message: "unknown message kind".into(),
                    };
                    let flags = FLAG_REPLY | FLAG_ERROR;
                    write_frame(&mut helper_w, f.id, f.kind, flags, &e.encode()).unwrap();
                    continue;
                }
                _ => return,
            };
            if write_frame(&mut helper_w, f.id, kind, FLAG_REPLY, &payload).is_err() {
                return;
            }
        }
    });
    (host_r, host_w, fake)
}

#[test]
fn list_open_and_read_across_the_split() {
    let (r, w, fake) = spawn_fake(Mode::Good);
    let session = HelperSession::start(r, w, "test").unwrap();
    let devs = session.list_devices().unwrap();
    assert_eq!(devs.len(), 1);
    let dev = session.open_device(&devs[0].path).unwrap();
    assert_eq!((dev.len(), dev.sector_size()), (DEV_SIZE, 512));
    let n = MAX_READ as usize + 4096;
    let mut buf = vec![0u8; n];
    dev.read_at(1, &mut buf).unwrap();
    assert_eq!(fake.reads.load(Ordering::SeqCst), 2);
    for i in [0, 1000, MAX_READ as usize - 1, MAX_READ as usize, n - 1] {
        assert_eq!(buf[i], pattern(1 + i as u64, 0), "byte {i}");
    }
    drop(dev);
    // The close is fire-and-forget; give the fake a moment to see it.
    for _ in 0..200 {
        if fake.closes.load(Ordering::SeqCst) == 1 {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(fake.closes.load(Ordering::SeqCst), 1);
    assert!(session.is_alive());
}

#[test]
fn wrong_length_reply_kills_the_session() {
    let (r, w, _fake) = spawn_fake(Mode::ShortRead);
    let session = HelperSession::start(r, w, "test").unwrap();
    let dev = session.open_device("/dev/x").unwrap();
    let mut buf = [0u8; 512];
    assert!(matches!(dev.read_at(0, &mut buf), Err(Error::Io { .. })));
    assert!(!session.is_alive());
    assert!(matches!(session.list_devices(), Err(Error::Io { .. })));
    assert!(matches!(dev.read_at(0, &mut buf), Err(Error::Io { .. })));
}

#[test]
fn wrong_peer_role_is_refused() {
    let (r, w, _fake) = spawn_fake(Mode::WrongRole);
    assert!(HelperSession::start(r, w, "test").is_err());
}

#[test]
fn read_past_the_end_fails_locally() {
    let (r, w, fake) = spawn_fake(Mode::Good);
    let session = HelperSession::start(r, w, "test").unwrap();
    let dev = session.open_device("/dev/x").unwrap();
    let mut two = [0u8; 2];
    assert!(matches!(
        dev.read_at(DEV_SIZE - 1, &mut two),
        Err(Error::OutOfBounds { .. })
    ));
    assert!(matches!(
        dev.read_at(u64::MAX, &mut two),
        Err(Error::OutOfBounds { .. })
    ));
    dev.read_at(DEV_SIZE, &mut []).unwrap();
    assert_eq!(fake.reads.load(Ordering::SeqCst), 0);
    assert!(session.is_alive());
}

#[test]
fn shutdown_runs_the_closer_exactly_once() {
    let (r, w, _fake) = spawn_fake(Mode::Good);
    let count = Arc::new(AtomicUsize::new(0));
    let hook = Arc::clone(&count);
    let closer: Closer = Box::new(move || {
        hook.fetch_add(1, Ordering::SeqCst);
    });
    let session = HelperSession::start_with_closer(r, w, "test", Some(closer)).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 0);
    session.shutdown();
    session.shutdown();
    drop(session);
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn a_writable_target_reads_writes_through_alignment_and_flushes() {
    use crate::io::block::BlockTarget;
    let (r, w, fake) = spawn_fake(Mode::Good);
    let session = HelperSession::start(r, w, "test").unwrap();
    let len = 4096 * 512;
    let target = session.open_device_writable("/dev/x", 512, len).unwrap();
    assert_eq!((target.len(), target.sector_size()), (len, 512));
    // Reads are relative to the range, through ReadDevice.
    let mut two = [0u8; 2];
    target.read_at(10, &mut two).unwrap();
    assert_eq!(two[0], pattern(10, 0));
    // An unaligned write inside one sector: one read, one aligned write.
    let reads_before = fake.reads.load(Ordering::SeqCst);
    target.write_at(700, b"hello").unwrap();
    assert_eq!(fake.reads.load(Ordering::SeqCst), reads_before + 1);
    assert_eq!(fake.writes.load(Ordering::SeqCst), 1);
    // Past the range fails locally, writing nothing.
    assert!(matches!(
        target.write_at(len - 1, &[0; 2]),
        Err(Error::OutOfBounds { .. })
    ));
    assert_eq!(fake.writes.load(Ordering::SeqCst), 1);
    target.flush().unwrap();
    assert_eq!(fake.flushes.load(Ordering::SeqCst), 1);
    assert!(session.is_alive());
}

#[test]
fn an_old_helper_and_a_refusing_guard_map_to_engine_errors() {
    let (r, w, _fake) = spawn_fake(Mode::OldHelper);
    let session = HelperSession::start(r, w, "test").unwrap();
    let Err(Error::Unsupported(what)) = session.open_device_writable("/dev/x", 0, 512) else {
        panic!("an old helper was not Unsupported");
    };
    assert_eq!(what, "the disk helper needs updating to write");
    assert!(session.is_alive());

    let (r, w, _fake) = spawn_fake(Mode::RefuseWrite);
    let session = HelperSession::start(r, w, "test").unwrap();
    let Err(Error::ReadOnly { reason }) = session.open_device_writable("/dev/x", 0, 512) else {
        panic!("a refusal was not ReadOnly");
    };
    assert_eq!(reason, "not an Apple partition");
}

#[test]
fn a_writable_reply_for_the_wrong_range_kills_the_session() {
    // The fake answers `len` as asked; ask for a length that is not a sector
    // multiple and the host side refuses the reply.
    let (r, w, _fake) = spawn_fake(Mode::Good);
    let session = HelperSession::start(r, w, "test").unwrap();
    assert!(session.open_device_writable("/dev/x", 0, 700).is_err());
    assert!(!session.is_alive());
}
