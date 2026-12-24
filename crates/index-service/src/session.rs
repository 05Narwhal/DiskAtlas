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
use std::sync::atomic::Ordering;

use disk_atlas_lib::ipc::ProtocolError;
use disk_atlas_lib::usn::wire::{
    ChunkWriter, MAX_MESSAGE, Reply, Request, VolumeInfo, WIRE_VERSION, WireRecord, read_request,
    write_reply,
};

use crate::access::{Access, View, is_metafile};
use crate::state::{
    ERR_INTERNAL, ERR_NEED_SNAPSHOT, ERR_NO_VOLUME, ERR_VERSION, Service, VolumeState,
};

/// Most bytes one reply is buffered to before it is sent. The reply is built
/// in memory so the volume's lock is held for the walk, never for the pipe.
const MAX_REPLY_BYTES: usize = 1 << 30;

/// The buffer of one reply. It refuses to grow past [`MAX_REPLY_BYTES`], or
/// when all replies together would pass the service's budget; what it holds is
/// given back when it is dropped, after it was sent.
struct Capped<'a> {
    bytes: Vec<u8>,
    service: &'a Service,
}

impl<'a> Capped<'a> {
    fn new(service: &'a Service) -> Self {
        Self {
            bytes: Vec::new(),
            service,
        }
    }
}

impl Write for Capped<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.bytes.len().saturating_add(data.len()) > MAX_REPLY_BYTES {
            return Err(io::Error::other("reply too large"));
        }
        let budget = self.service.reply_budget;
        self.service
            .replying
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |held| {
                held.checked_add(data.len()).filter(|&all| all <= budget)
            })
            .map_err(|_| io::Error::other("too many replies at once"))?;
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Capped<'_> {
    fn drop(&mut self) {
        self.service
            .replying
            .fetch_sub(self.bytes.len(), Ordering::SeqCst);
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

/// Serves requests until the client closes the stream. After a good `Hello`,
/// `authenticate` says who the client is; without an answer the session ends.
/// Every name sent is one that client may list. A refused `Hello` is answered
/// with an `Error` and ends the session with `Ok`; a bad frame or a transport
/// error is `Err`, and the caller closes the stream.
pub fn serve<S: Read + Write>(
    stream: &mut S,
    service: &Service,
    authenticate: &mut dyn FnMut() -> Option<Box<dyn Access>>,
) -> Result<(), ProtocolError> {
    let Some((id, first)) = read_request(stream)? else {
        return Ok(());
    };
    match first {
        Request::Hello { version } if version == WIRE_VERSION => {}
        Request::Hello { .. } => {
            return error_reply(stream, id, ERR_VERSION, "unsupported protocol version");
        }
        _ => return error_reply(stream, id, ERR_VERSION, "Hello must come first"),
    }
    let Some(access) = authenticate() else {
        return Ok(());
    };
    let access = access.as_ref();
    write_reply(
        stream,
        id,
        &Reply::Hello {
            version: WIRE_VERSION,
        },
    )?;
    while let Some((id, request)) = read_request(stream)? {
        match request {
            Request::Hello { .. } => {
                return Err(ProtocolError::Unexpected("second Hello"));
            }
            Request::Volumes => {
                write_reply(stream, id, &Reply::Volumes(volumes(service, access)))?;
            }
            Request::Snapshot { volume } => snapshot(stream, id, service, access, volume)?,
            Request::Changes {
                volume,
                journal_id,
                since_usn,
            } => changes(stream, id, service, access, volume, journal_id, since_usn)?,
        }
    }
    Ok(())
}

fn view<'a>(st: &'a VolumeState, access: &'a dyn Access) -> View<'a> {
    View::new(&st.tree, &st.acls, st.root_frn, access)
}

/// The volumes whose root folder the client may list.
fn volumes(service: &Service, access: &dyn Access) -> Vec<VolumeInfo> {
    let mut list = service.list();
    list.retain(|info| {
        service.get(info.drive).is_some_and(|volume| {
            let st = volume.read().unwrap_or_else(PoisonError::into_inner);
            view(&st, access).contents_visible(st.root_frn)
        })
    });
    list
}

fn send<S: Write>(stream: &mut S, buf: &[u8]) -> Result<(), ProtocolError> {
    stream.write_all(buf)?;
    stream.flush()?;
    Ok(())
}

/// Why a stream of records was not built.
enum Refusal {
    NoVolume,
    NeedSnapshot,
    Failed,
}

fn refuse<S: Write>(stream: &mut S, id: u32, why: &Refusal) -> Result<(), ProtocolError> {
    let (code, message) = match why {
        Refusal::NoVolume => (ERR_NO_VOLUME, "volume is not indexed"),
        Refusal::NeedSnapshot => (ERR_NEED_SNAPSHOT, "take a snapshot"),
        Refusal::Failed => (ERR_INTERNAL, "the reply could not be built"),
    };
    error_reply(stream, id, code, message)
}

fn snapshot<S: Write>(
    stream: &mut S,
    id: u32,
    service: &Service,
    access: &dyn Access,
    drive: char,
) -> Result<(), ProtocolError> {
    let Some(volume) = service.get(drive) else {
        return refuse(stream, id, &Refusal::NoVolume);
    };
    let mut buf = Capped::new(service);
    let built = {
        // The read lock covers the walk into memory only.
        let st = volume.read().unwrap_or_else(PoisonError::into_inner);
        build_snapshot(&st, access, ChunkWriter::new(&mut buf, id))
    };
    match built {
        Ok(()) => send(stream, &buf.bytes),
        Err(why) => refuse(stream, id, &why),
    }
}

fn build_snapshot(
    st: &VolumeState,
    access: &dyn Access,
    mut writer: ChunkWriter<'_, Capped<'_>>,
) -> Result<(), Refusal> {
    let mut view = view(st, access);
    if !view.contents_visible(st.root_frn) {
        return Err(Refusal::NoVolume);
    }
    let mut failed = false;
    st.tree.walk(st.root_frn, &mut |e| {
        if !view.contents_visible(e.parent) {
            return ControlFlow::Continue(());
        }
        // Reference numbers, so the app's mirror can apply `Changes`.
        let record = WireRecord {
            frn: e.frn,
            parent: e.parent,
            name: e.name.to_owned(),
            dir: e.dir,
            deleted: false,
            hidden: e.hidden,
        };
        if writer.push(record).is_err() {
            failed = true;
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    });
    if failed {
        return Err(Refusal::Failed);
    }
    writer
        .finish(st.position_id(), st.next_usn)
        .map_err(|_| Refusal::Failed)
}

fn changes<S: Write>(
    stream: &mut S,
    id: u32,
    service: &Service,
    access: &dyn Access,
    drive: char,
    journal_id: u64,
    since_usn: i64,
) -> Result<(), ProtocolError> {
    let Some(volume) = service.get(drive) else {
        return refuse(stream, id, &Refusal::NoVolume);
    };
    let mut buf = Capped::new(service);
    let built = {
        let st = volume.read().unwrap_or_else(PoisonError::into_inner);
        let writer = ChunkWriter::new(&mut buf, id);
        build_changes(&st, access, writer, journal_id, since_usn)
    };
    match built {
        Ok(()) => send(stream, &buf.bytes),
        Err(why) => refuse(stream, id, &why),
    }
}

/// A deletion that says nothing but which entry to drop.
fn tombstone(frn: u128) -> WireRecord {
    WireRecord {
        frn,
        parent: 0,
        name: "-".to_owned(),
        dir: false,
        deleted: true,
        hidden: false,
    }
}

fn build_changes(
    st: &VolumeState,
    access: &dyn Access,
    mut writer: ChunkWriter<'_, Capped<'_>>,
    journal_id: u64,
    since_usn: i64,
) -> Result<(), Refusal> {
    let mut view = view(st, access);
    if !view.contents_visible(st.root_frn) {
        return Err(Refusal::NoVolume);
    }
    let Some(batches) = st.batches_since(journal_id, since_usn) else {
        return Err(Refusal::NeedSnapshot);
    };
    // A folder whose contents came into or went out of the client's sight:
    // changes cannot say that, only a snapshot can.
    for shift in batches.clone().flat_map(|b| b.shifted.iter()) {
        let root = shift.folder == st.root_frn;
        if !root && st.tree.get(shift.folder).is_none() {
            continue;
        }
        let was = view.may_list(shift.acl) && (root || view.contents_visible(shift.parent));
        if was != view.contents_visible(shift.folder) {
            return Err(Refusal::NeedSnapshot);
        }
    }
    for logged in batches.flat_map(|b| b.records.iter()) {
        let record = &logged.record;
        let seen = !is_metafile(record.frn) && view.contents_visible(record.parent);
        // A deletion whose folder is gone too: who may have held the entry
        // can no longer be told, and the nameless drop says nothing.
        let orphaned =
            record.deleted && record.parent != st.root_frn && st.tree.get(record.parent).is_none();
        let out = if seen && !record.deleted {
            record.clone()
        } else if seen || logged.moved || orphaned {
            tombstone(record.frn)
        } else {
            continue;
        };
        writer.push(out).map_err(|_| Refusal::Failed)?;
    }
    writer
        .finish(st.position_id(), st.next_usn)
        .map_err(|_| Refusal::Failed)
}

#[cfg(test)]
pub mod tests {
    use std::collections::{HashMap, HashSet};
    use std::io::Cursor;

    use disk_atlas_lib::usn::UsnTree;
    use disk_atlas_lib::usn::wire::{
        StreamLimits, StreamOutcome, read_reply, read_stream, write_request,
    };

    use super::*;
    use crate::access::DirAcls;
    use crate::state::{Change, note_permissions};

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

    /// Lists folders whose descriptor is `open`, or every folder.
    struct User {
        everything: bool,
    }

    impl Access for User {
        fn may_list(&self, descriptor: &[u8]) -> bool {
            self.everything || descriptor == b"open"
        }
    }

    const ADMIN: User = User { everything: true };
    const LIMITED: User = User { everything: false };

    fn run_as(
        user: &User,
        requests: &[(u32, Request)],
        service: &Service,
    ) -> (Result<(), ProtocolError>, Vec<u8>) {
        let mut input = Vec::new();
        for (id, r) in requests {
            write_request(&mut input, *id, r).unwrap();
        }
        let mut d = Duplex {
            input: Cursor::new(input),
            output: Vec::new(),
        };
        let everything = user.everything;
        let r = serve(&mut d, service, &mut || {
            Some(Box::new(User { everything }) as Box<dyn Access>)
        });
        (r, d.output)
    }

    fn hello() -> Request {
        Request::Hello {
            version: WIRE_VERSION,
        }
    }

    fn entry(frn: u128, parent: u128, name: &str, dir: bool) -> WireRecord {
        WireRecord {
            frn,
            parent,
            name: name.to_owned(),
            dir,
            deleted: false,
            hidden: false,
        }
    }

    /// Under the root (5): `public` (100) with a.txt, `secret` (200, closed)
    /// with hidden.txt and an open folder `nested` (201) with deep.txt.
    fn service() -> Service {
        let mut tree = UsnTree::new();
        for r in [
            entry(100, 5, "public", true),
            entry(101, 100, "a.txt", false),
            entry(200, 5, "secret", true),
            entry(201, 200, "nested", true),
            entry(202, 200, "hidden.txt", false),
            entry(203, 201, "deep.txt", false),
        ] {
            tree.apply_wire(&r).unwrap();
        }
        let mut acls = DirAcls::default();
        for folder in [5, 100, 201] {
            acls.set(folder, Some(b"open"));
        }
        acls.set(200, Some(b"closed"));
        let service = Service::new();
        service.set('C', VolumeState::new(5, 7, 1000, tree, acls));
        service
    }

    fn apply(service: &Service, to: i64, changes: &[(WireRecord, Option<&str>)]) {
        let volume = service.get('C').unwrap();
        let mut st = volume.write().unwrap();
        let mut read = HashMap::new();
        let changes: Vec<Change> = changes
            .iter()
            .map(|(record, descriptor)| {
                if let Some(d) = descriptor {
                    read.insert(record.frn, Some(d.as_bytes().to_vec()));
                }
                Change {
                    record: record.clone(),
                    security: descriptor.is_some(),
                    closed: true,
                }
            })
            .collect();
        st.apply(to, changes, &read).unwrap();
    }

    fn ask(since_usn: i64) -> Request {
        Request::Changes {
            volume: 'C',
            journal_id: 7,
            since_usn,
        }
    }

    /// The records of one request, or the error code.
    fn records(user: &User, service: &Service, request: Request) -> Result<Vec<WireRecord>, u16> {
        let (r, out) = run_as(user, &[(1, hello()), (2, request)], service);
        r.unwrap();
        let mut cur = Cursor::new(out);
        read_reply(&mut cur).unwrap().unwrap();
        let mut got = Vec::new();
        match read_stream(&mut cur, 2, StreamLimits::default(), &mut |r| {
            got.push(r);
            true
        })
        .unwrap()
        {
            StreamOutcome::End { .. } => Ok(got),
            StreamOutcome::Remote { code, .. } => Err(code),
        }
    }

    fn names(records: &[WireRecord]) -> Vec<&str> {
        let mut names: Vec<&str> = records.iter().map(|r| r.name.as_str()).collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn a_snapshot_holds_only_what_the_client_may_list() {
        let service = service();
        let all = records(&ADMIN, &service, Request::Snapshot { volume: 'C' }).unwrap();
        assert_eq!(
            names(&all),
            [
                "a.txt",
                "deep.txt",
                "hidden.txt",
                "nested",
                "public",
                "secret"
            ]
        );
        // `secret` is a name in the root, which the client may list; nothing
        // below it is, not even through the open folder inside.
        let some = records(&LIMITED, &service, Request::Snapshot { volume: 'C' }).unwrap();
        assert_eq!(names(&some), ["a.txt", "public", "secret"]);
        assert_eq!(
            records(&LIMITED, &service, Request::Snapshot { volume: 'Z' }),
            Err(ERR_NO_VOLUME)
        );
    }

    #[test]
    fn a_volume_whose_root_the_client_cannot_list_is_not_offered() {
        let service = service();
        let volume = service.get('C').unwrap();
        volume.write().unwrap().acls.set(5, Some(b"closed"));
        let (r, out) = run_as(&LIMITED, &[(1, hello()), (2, Request::Volumes)], &service);
        r.unwrap();
        let mut cur = Cursor::new(out);
        read_reply(&mut cur).unwrap().unwrap();
        assert_eq!(
            read_reply(&mut cur).unwrap().unwrap().1,
            Reply::Volumes(Vec::new())
        );
        for request in [Request::Snapshot { volume: 'C' }, ask(1000)] {
            assert_eq!(records(&LIMITED, &service, request), Err(ERR_NO_VOLUME));
        }
    }

    #[test]
    fn changes_in_a_closed_folder_are_not_sent() {
        let service = service();
        apply(
            &service,
            1500,
            &[
                (entry(204, 200, "salary.txt", false), None),
                (
                    WireRecord {
                        deleted: true,
                        ..entry(202, 200, "hidden.txt", false)
                    },
                    None,
                ),
                (entry(102, 100, "b.txt", false), None),
            ],
        );
        let got = records(&LIMITED, &service, ask(1000)).unwrap();
        assert_eq!(names(&got), ["b.txt"]);
        let all = records(&ADMIN, &service, ask(1000)).unwrap();
        assert_eq!(names(&all), ["-", "b.txt", "salary.txt"]);
    }

    #[test]
    fn a_deletion_and_a_move_out_of_sight_send_no_name() {
        let service = service();
        apply(
            &service,
            1500,
            &[
                (entry(101, 200, "new name", false), None),
                (
                    WireRecord {
                        deleted: true,
                        ..entry(102, 100, "gone.txt", false)
                    },
                    None,
                ),
            ],
        );
        let got = records(&LIMITED, &service, ask(1000)).unwrap();
        assert_eq!(got, [tombstone(101), tombstone(102)]);
    }

    #[test]
    fn a_folder_deleted_with_its_contents_drops_every_entry() {
        let service = service();
        let deleted = |frn, parent, name: &str, dir| {
            let record = WireRecord {
                deleted: true,
                ..entry(frn, parent, name, dir)
            };
            (record, None)
        };
        apply(
            &service,
            1500,
            &[
                deleted(101, 100, "a.txt", false),
                deleted(100, 5, "public", true),
                deleted(202, 200, "hidden.txt", false),
            ],
        );
        let got = records(&LIMITED, &service, ask(1000)).unwrap();
        // The hidden file's folder is still there, so it is not even named by id.
        assert_eq!(got, [tombstone(101), tombstone(100)]);
    }

    #[test]
    fn a_change_the_journal_does_not_name_asks_for_a_snapshot() {
        let service = service();
        // Permissions changed while a handle stays open.
        let volume = service.get('C').unwrap();
        let open = |to, closed, descriptor: &[u8]| {
            let mut st = volume.write().unwrap();
            let change = Change {
                record: entry(100, 5, "public", true),
                security: true,
                closed,
            };
            let read = HashMap::from([(100u128, Some(descriptor.to_vec()))]);
            st.apply(to, vec![change], &read).unwrap();
        };
        open(1500, false, b"open");
        assert!(records(&LIMITED, &service, ask(1500)).unwrap().is_empty());
        {
            // The next poll: no record, and the folder is read again.
            let mut st = volume.write().unwrap();
            assert_eq!(st.stale_folders(&[]), [100]);
            let read = HashMap::from([(100u128, Some(b"closed".to_vec()))]);
            st.apply(1500, Vec::new(), &read).unwrap();
        }
        assert_eq!(
            records(&LIMITED, &service, ask(1500)),
            Err(ERR_NEED_SNAPSHOT)
        );
        let after = records(&LIMITED, &service, Request::Snapshot { volume: 'C' }).unwrap();
        assert_eq!(names(&after), ["public", "secret"]);
        // The close record ends the watching.
        open(1600, true, b"closed");
        assert!(volume.read().unwrap().stale_folders(&[]).is_empty());
    }

    #[test]
    fn a_change_that_was_open_before_the_volume_was_read_is_still_watched() {
        let mut open = HashSet::new();
        // `public` changed and stays held; `nested` was closed again.
        for (frn, closed) in [(100, false), (201, false), (201, true)] {
            note_permissions(&mut open, frn, true, false, true, closed);
        }
        assert_eq!(open, HashSet::from([100]));
        let service = service();
        let volume = service.get('C').unwrap();
        volume.write().unwrap().watch(open);
        // No record names the next change; the poll reads the folder anyway.
        let mut st = volume.write().unwrap();
        assert_eq!(st.stale_folders(&[]), [100]);
        let read = HashMap::from([(100u128, Some(b"closed".to_vec()))]);
        st.apply(1000, Vec::new(), &read).unwrap();
        drop(st);
        assert_eq!(
            records(&LIMITED, &service, ask(1000)),
            Err(ERR_NEED_SNAPSHOT)
        );
    }

    #[test]
    fn replies_past_the_budget_are_refused_and_given_back() {
        let mut full = service();
        full.reply_budget = 16;
        assert_eq!(
            records(&ADMIN, &full, Request::Snapshot { volume: 'C' }),
            Err(ERR_INTERNAL)
        );
        assert_eq!(full.replying.load(Ordering::SeqCst), 0);
        let roomy = service();
        records(&ADMIN, &roomy, Request::Snapshot { volume: 'C' }).unwrap();
        assert_eq!(roomy.replying.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_folder_entering_or_leaving_sight_needs_a_snapshot() {
        // Its permissions are tightened: a client that saw inside must start over,
        // one that lists everything does not.
        let tightened = service();
        apply(
            &tightened,
            1500,
            &[(entry(100, 5, "public", true), Some("closed"))],
        );
        assert_eq!(
            records(&LIMITED, &tightened, ask(1000)),
            Err(ERR_NEED_SNAPSHOT)
        );
        assert!(records(&ADMIN, &tightened, ask(1000)).is_ok());
        // Nothing left to catch up on afterwards.
        assert!(records(&LIMITED, &tightened, ask(1500)).unwrap().is_empty());

        // Moved out of the closed folder: what is inside becomes visible.
        let moved = service();
        apply(&moved, 1500, &[(entry(201, 5, "nested", true), None)]);
        assert_eq!(records(&LIMITED, &moved, ask(1000)), Err(ERR_NEED_SNAPSHOT));

        // Loosened, the closed folder shows its contents.
        let loosened = service();
        apply(
            &loosened,
            1500,
            &[(entry(200, 5, "secret", true), Some("open"))],
        );
        assert_eq!(
            records(&LIMITED, &loosened, ask(1000)),
            Err(ERR_NEED_SNAPSHOT)
        );

        // The root's own permissions count too.
        let root = service();
        apply(&root, 1500, &[(entry(5, 5, ".", true), Some("closed"))]);
        assert_eq!(records(&LIMITED, &root, ask(1000)), Err(ERR_NO_VOLUME));
    }

    #[test]
    fn a_folder_moved_between_visible_folders_needs_no_snapshot() {
        let service = service();
        apply(
            &service,
            1500,
            &[(entry(300, 5, "work", true), Some("open"))],
        );
        apply(&service, 1600, &[(entry(100, 300, "public", true), None)]);
        let got = records(&LIMITED, &service, ask(1500)).unwrap();
        assert_eq!(got, [entry(100, 300, "public", true)]);
    }

    #[test]
    fn a_new_folder_whose_descriptor_cannot_be_read_keeps_its_contents_hidden() {
        let service = service();
        {
            let volume = service.get('C').unwrap();
            let mut st = volume.write().unwrap();
            let change = |r| Change {
                record: r,
                security: false,
                closed: true,
            };
            let read = HashMap::from([(400u128, None)]);
            st.apply(
                1500,
                vec![
                    change(entry(400, 5, "locked", true)),
                    change(entry(401, 400, "in.txt", false)),
                ],
                &read,
            )
            .unwrap();
        }
        let got = records(&LIMITED, &service, ask(1000)).unwrap();
        assert_eq!(names(&got), ["locked"]);
    }

    #[test]
    fn wrong_hello_version_is_refused() {
        let service = service();
        let bad = Request::Hello {
            version: WIRE_VERSION + 1,
        };
        let (r, out) = run_as(&ADMIN, &[(1, bad), (2, Request::Volumes)], &service);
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
    fn a_client_that_cannot_be_identified_gets_nothing() {
        let service = service();
        let mut input = Vec::new();
        write_request(&mut input, 1, &hello()).unwrap();
        write_request(&mut input, 2, &Request::Volumes).unwrap();
        let mut d = Duplex {
            input: Cursor::new(input),
            output: Vec::new(),
        };
        serve(&mut d, &service, &mut || None).unwrap();
        assert!(d.output.is_empty());
    }

    #[test]
    fn a_position_the_log_does_not_know_asks_for_a_snapshot() {
        let service = service();
        apply(&service, 1500, &[(entry(102, 100, "c.txt", false), None)]);
        assert_eq!(records(&ADMIN, &service, ask(1500)).unwrap(), []);
        assert_eq!(records(&ADMIN, &service, ask(1234)), Err(ERR_NEED_SNAPSHOT));
        let other = Request::Changes {
            volume: 'C',
            journal_id: 8,
            since_usn: 1000,
        };
        assert_eq!(records(&ADMIN, &service, other), Err(ERR_NEED_SNAPSHOT));
    }

    #[test]
    fn a_garbage_or_oversized_frame_ends_the_session_with_an_error() {
        let service = service();
        // A length of 1 MiB: refused before a byte of it is read.
        let mut huge = (1u32 << 20).to_le_bytes().to_vec();
        huge.extend_from_slice(&[0; 64]);
        for bytes in [vec![0xff; 32], huge, vec![3, 0, 0, 0], vec![9]] {
            let mut d = Duplex {
                input: Cursor::new(bytes),
                output: Vec::new(),
            };
            assert!(serve(&mut d, &service, &mut || None).is_err());
            assert!(d.output.is_empty());
        }
    }
}
