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

//! One client's request loop, generic over the stream so it runs on a pipe
//! in the service and on an in-memory duplex in the tests.

use std::io::{self, Read, Write};
use std::ops::ControlFlow;
use std::sync::PoisonError;

use disk_atlas_lib::ipc::ProtocolError;
use disk_atlas_lib::usn::wire::{
    ChunkWriter, MAX_MESSAGE, Reply, Request, WIRE_VERSION, WireRecord, read_request, write_reply,
};

use crate::state::{ERR_INTERNAL, ERR_NEED_SNAPSHOT, ERR_NO_VOLUME, ERR_VERSION, Service};

/// Most bytes one reply is buffered to before it is sent. The reply is built
/// in memory so the volume's lock is held for the walk, never for the pipe.
const MAX_REPLY_BYTES: usize = 1 << 30;

/// A `Vec` that refuses to grow past [`MAX_REPLY_BYTES`].
struct Capped(Vec<u8>);

impl Write for Capped {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.0.len().saturating_add(data.len()) > MAX_REPLY_BYTES {
            return Err(io::Error::other("reply too large"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn error_reply<W: Write>(
    w: &mut W,
    id: u32,
    code: u16,
    message: &str,
) -> Result<(), ProtocolError> {
    let mut message = message.to_owned();
    message.truncate(MAX_MESSAGE);
    write_reply(w, id, &Reply::Error { code, message })
}

/// Serves requests until the client closes the stream. `hello_done` runs once
/// the handshake has succeeded. A refused `Hello` is answered with an `Error`
/// and ends the session with `Ok`; a bad frame or a transport error is `Err`,
/// and the caller closes the stream.
pub fn serve<S: Read + Write>(
    stream: &mut S,
    service: &Service,
    hello_done: &dyn Fn(),
) -> Result<(), ProtocolError> {
    let Some((id, first)) = read_request(stream)? else {
        return Ok(());
    };
    match first {
        Request::Hello { version } if version == WIRE_VERSION => {
            write_reply(
                stream,
                id,
                &Reply::Hello {
                    version: WIRE_VERSION,
                },
            )?;
        }
        Request::Hello { .. } => {
            return error_reply(stream, id, ERR_VERSION, "unsupported protocol version");
        }
        _ => return error_reply(stream, id, ERR_VERSION, "Hello must come first"),
    }
    hello_done();
    while let Some((id, request)) = read_request(stream)? {
        match request {
            Request::Hello { .. } => {
                return Err(ProtocolError::Unexpected("second Hello"));
            }
            Request::Volumes => write_reply(stream, id, &Reply::Volumes(service.list()))?,
            Request::Snapshot { volume } => snapshot(stream, id, service, volume)?,
            Request::Changes {
                volume,
                journal_id,
                since_usn,
            } => changes(stream, id, service, volume, journal_id, since_usn)?,
        }
    }
    Ok(())
}

fn send<S: Write>(stream: &mut S, buf: &[u8]) -> Result<(), ProtocolError> {
    stream.write_all(buf)?;
    stream.flush()?;
    Ok(())
}

fn snapshot<S: Write>(
    stream: &mut S,
    id: u32,
    service: &Service,
    drive: char,
) -> Result<(), ProtocolError> {
    let Some(volume) = service.get(drive) else {
        return error_reply(stream, id, ERR_NO_VOLUME, "volume is not indexed");
    };
    let mut buf = Capped(Vec::new());
    let built = {
        // The read lock covers the walk into memory only.
        let st = volume.read().unwrap_or_else(PoisonError::into_inner);
        let mut writer = ChunkWriter::new(&mut buf, id);
        let mut failed: Option<ProtocolError> = None;
        st.tree.walk(st.root_frn, &mut |e| {
            // Reference numbers, so the app's mirror can apply `Changes`.
            let rec = WireRecord {
                frn: e.frn,
                parent: e.parent,
                name: e.name.to_owned(),
                dir: e.dir,
                deleted: false,
                hidden: e.hidden,
            };
            match writer.push(rec) {
                Ok(()) => ControlFlow::Continue(()),
                Err(e) => {
                    failed = Some(e);
                    ControlFlow::Break(())
                }
            }
        });
        match failed {
            Some(e) => Err(e),
            None => writer.finish(st.journal_id, st.next_usn),
        }
    };
    match built {
        Ok(()) => send(stream, &buf.0),
        Err(_) => error_reply(stream, id, ERR_INTERNAL, "snapshot could not be built"),
    }
}

fn changes<S: Write>(
    stream: &mut S,
    id: u32,
    service: &Service,
    drive: char,
    journal_id: u64,
    since_usn: i64,
) -> Result<(), ProtocolError> {
    let Some(volume) = service.get(drive) else {
        return error_reply(stream, id, ERR_NO_VOLUME, "volume is not indexed");
    };
    let mut buf = Capped(Vec::new());
    let built = {
        let st = volume.read().unwrap_or_else(PoisonError::into_inner);
        match st.changes_since(journal_id, since_usn) {
            None => None,
            Some(records) => {
                let mut writer = ChunkWriter::new(&mut buf, id);
                let mut result = Ok(());
                for r in records {
                    result = writer.push(r.clone());
                    if result.is_err() {
                        break;
                    }
                }
                Some(result.and_then(|()| writer.finish(st.journal_id, st.next_usn)))
            }
        }
    };
    match built {
        None => error_reply(stream, id, ERR_NEED_SNAPSHOT, "take a snapshot"),
        Some(Ok(())) => send(stream, &buf.0),
        Some(Err(_)) => error_reply(stream, id, ERR_INTERNAL, "changes could not be built"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use disk_atlas_lib::usn::UsnTree;
    use disk_atlas_lib::usn::wire::{
        StreamLimits, StreamOutcome, read_reply, read_stream, write_request,
    };

    use super::*;
    use crate::state::VolumeState;

    /// Requests are read from `input`; replies are collected in `output`.
    struct Duplex {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Duplex {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.output.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn run(requests: &[(u32, Request)], service: &Service) -> (Result<(), ProtocolError>, Vec<u8>) {
        let mut input = Vec::new();
        for (id, r) in requests {
            write_request(&mut input, *id, r).unwrap();
        }
        let mut d = Duplex {
            input: Cursor::new(input),
            output: Vec::new(),
        };
        let r = serve(&mut d, service, &|| {});
        (r, d.output)
    }

    fn hello() -> Request {
        Request::Hello {
            version: WIRE_VERSION,
        }
    }

    fn small_service() -> Service {
        let mut tree = UsnTree::new();
        tree.upsert(100, 5, "docs", true).unwrap();
        tree.upsert(101, 100, "a.txt", false).unwrap();
        tree.upsert(102, 5, "b.txt", false).unwrap();
        let service = Service::new();
        service.set('C', VolumeState::new(5, 7, 1000, tree));
        service
    }

    #[test]
    fn wrong_hello_version_is_refused() {
        let service = small_service();
        let bad = Request::Hello {
            version: WIRE_VERSION + 1,
        };
        let (r, out) = run(&[(1, bad), (2, Request::Volumes)], &service);
        assert!(r.is_ok());
        let mut cur = Cursor::new(out);
        let (id, reply) = read_reply(&mut cur).unwrap().unwrap();
        assert_eq!(id, 1);
        assert!(matches!(
            reply,
            Reply::Error {
                code: ERR_VERSION,
                ..
            }
        ));
        // Nothing was served after the refusal.
        assert!(read_reply(&mut cur).unwrap().is_none());
    }

    #[test]
    fn snapshot_round_trips_through_read_stream() {
        let service = small_service();
        let (r, out) = run(
            &[
                (1, hello()),
                (2, Request::Snapshot { volume: 'C' }),
                (3, Request::Snapshot { volume: 'Z' }),
            ],
            &service,
        );
        assert!(r.is_ok());
        let mut cur = Cursor::new(out);
        assert!(matches!(
            read_reply(&mut cur).unwrap().unwrap().1,
            Reply::Hello { .. }
        ));
        let mut names = Vec::new();
        let outcome = read_stream(&mut cur, 2, StreamLimits::default(), &mut |rec| {
            names.push((rec.frn, rec.parent, rec.name, rec.dir));
            true
        })
        .unwrap();
        assert_eq!(
            outcome,
            StreamOutcome::End {
                journal_id: 7,
                next_usn: 1000,
                count: 3
            }
        );
        names.sort();
        // Reference numbers, not scan-local ids: the root's children name
        // the root (5), so `Changes` records apply to a mirror of these.
        assert_eq!(
            names,
            vec![
                (100, 5, "docs".to_owned(), true),
                (101, 100, "a.txt".to_owned(), false),
                (102, 5, "b.txt".to_owned(), false),
            ]
        );
        let outcome = read_stream(&mut cur, 3, StreamLimits::default(), &mut |_| true).unwrap();
        assert!(matches!(
            outcome,
            StreamOutcome::Remote {
                code: ERR_NO_VOLUME,
                ..
            }
        ));
    }

    #[test]
    fn changes_answer_from_a_batch_boundary_or_ask_for_a_snapshot() {
        let service = small_service();
        let new = WireRecord {
            frn: 103,
            parent: 5,
            name: "c.txt".into(),
            dir: false,
            deleted: false,
            hidden: false,
        };
        service
            .get('C')
            .unwrap()
            .write()
            .unwrap()
            .push_batch(1500, vec![new.clone()]);
        let ask = |journal_id, since_usn| Request::Changes {
            volume: 'C',
            journal_id,
            since_usn,
        };
        let (r, out) = run(
            &[
                (1, hello()),
                (2, ask(7, 1000)),
                (3, ask(7, 1500)),
                (4, ask(7, 1234)),
                (5, ask(8, 1000)),
            ],
            &service,
        );
        assert!(r.is_ok());
        let mut cur = Cursor::new(out);
        read_reply(&mut cur).unwrap().unwrap();
        let mut got = Vec::new();
        let o = read_stream(&mut cur, 2, StreamLimits::default(), &mut |r| {
            got.push(r);
            true
        })
        .unwrap();
        assert_eq!(got, vec![new]);
        assert!(matches!(
            o,
            StreamOutcome::End {
                next_usn: 1500,
                count: 1,
                ..
            }
        ));
        let o = read_stream(&mut cur, 3, StreamLimits::default(), &mut |_| true).unwrap();
        assert!(matches!(o, StreamOutcome::End { count: 0, .. }));
        for id in [4, 5] {
            let o = read_stream(&mut cur, id, StreamLimits::default(), &mut |_| true).unwrap();
            assert!(matches!(
                o,
                StreamOutcome::Remote {
                    code: ERR_NEED_SNAPSHOT,
                    ..
                }
            ));
        }
    }

    #[test]
    fn a_garbage_frame_ends_the_session_with_an_error() {
        let service = small_service();
        let mut d = Duplex {
            input: Cursor::new(vec![0xff; 32]),
            output: Vec::new(),
        };
        assert!(serve(&mut d, &service, &|| {}).is_err());
    }
}
