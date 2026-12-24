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

//! The client of the Disk Atlas index service (x3 Z2, Z3, unit S4 slice 3b).
//!
//! The service keeps an NTFS volume's file tree current from its change journal. This module
//! asks it for that tree and keeps a mirror per drive ([`Mirror`], a `UsnTree`): `Snapshot`
//! fills it, `Changes` keeps it current, and `usn::build_index` turns it into the search
//! [`Index`]. Everything here blocks; callers run it on the background executor.
//!
//! Any failure (no service, a different protocol version, a server that is not the service,
//! a bad frame) is a [`Failure`], and the caller falls back to scanning the drive itself.
//!
//! The service is not always there when first asked: after a Windows start it needs minutes to
//! read the drives, and it can be stopped or restarted while the app runs. The caller looks
//! again ([`retry_after`], [`first_build`]) and takes the drive back when the service stays
//! away ([`gone`]).

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use disk_atlas_lib::error::Error;
use disk_atlas_lib::ipc::ProtocolError;
use disk_atlas_lib::search::{Dictionaries, Index};
use disk_atlas_lib::usn::wire::{
    Reply, Request, StreamLimits, StreamOutcome, VolumeInfo, WIRE_VERSION, WireRecord, read_reply,
    read_stream, write_request,
};
use disk_atlas_lib::usn::{self, UsnTree};

/// How long the service gets to answer `Hello` and `Volumes`.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long each read of a `Snapshot` or `Changes` stream may take.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the service may be unreachable before the app watches its drive itself again.
const GIVE_UP_AFTER: Duration = Duration::from_secs(60);
/// The gap between looks for a service that does not serve a drive yet: short while it is
/// likely still reading the drives, long after [`QUICK_TRIES`] looks.
const RETRY_QUICK: Duration = Duration::from_secs(20);
const RETRY_SLOW: Duration = Duration::from_secs(300);
const QUICK_TRIES: u32 = 30;

/// The wait before the look that follows `tries` earlier ones.
pub fn retry_after(tries: u32) -> Duration {
    if tries < QUICK_TRIES {
        RETRY_QUICK
    } else {
        RETRY_SLOW
    }
}

/// Notes whether one ask reached the service. True once it has been unreachable since `since`
/// for so long that the mirror should be given up.
pub fn gone(since: &mut Option<Instant>, unreachable: bool, now: Instant) -> bool {
    if !unreachable {
        *since = None;
        return false;
    }
    now.duration_since(*since.get_or_insert(now)) >= GIVE_UP_AFTER
}

/// A stream whose reads have a bound that the session can change.
pub trait Bounded {
    fn set_read_timeout(&mut self, timeout: Duration);
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Default)]
struct DogState {
    deadline: Option<Instant>,
    fired: bool,
    done: bool,
}

/// A timer thread that calls `cancel` once when an armed deadline passes. `cancel` runs under
/// the state lock, so after `disarm` or `shutdown` returns it can no longer run.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
struct Dog {
    state: Mutex<DogState>,
    wake: Condvar,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl Dog {
    fn spawn(cancel: impl Fn() + Send + 'static) -> Option<Arc<Self>> {
        let dog = Arc::new(Self {
            state: Mutex::new(DogState::default()),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&dog);
        std::thread::Builder::new()
            .name("index-service-watchdog".into())
            .spawn(move || {
                let mut st = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
                while !st.done {
                    match st.deadline {
                        None => {
                            st = worker.wake.wait(st).unwrap_or_else(PoisonError::into_inner);
                        }
                        Some(at) => {
                            let now = Instant::now();
                            if now >= at {
                                st.deadline = None;
                                st.fired = true;
                                cancel();
                            } else {
                                st = worker
                                    .wake
                                    .wait_timeout(st, at - now)
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .0;
                            }
                        }
                    }
                }
            })
            .ok()?;
        Some(dog)
    }

    fn arm(&self, timeout: Duration) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.deadline = Instant::now().checked_add(timeout);
        st.fired = false;
        self.wake.notify_all();
    }

    /// Clears the deadline; true when it had fired.
    fn disarm(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.deadline = None;
        st.fired
    }

    fn shutdown(&self) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.done = true;
        st.deadline = None;
        self.wake.notify_all();
    }
}

/// Bounds every read and write of `S` by a deadline; on expiry the watchdog's `cancel` aborts
/// the blocked call and it returns `TimedOut`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub struct Timed<S> {
    inner: S,
    dog: Arc<Dog>,
    timeout: Duration,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl<S> Timed<S> {
    fn new(inner: S, timeout: Duration, cancel: impl Fn() + Send + 'static) -> Option<Self> {
        Some(Self {
            inner,
            dog: Dog::spawn(cancel)?,
            timeout,
        })
    }

    fn bounded<T>(&mut self, f: impl FnOnce(&mut S) -> std::io::Result<T>) -> std::io::Result<T> {
        self.dog.arm(self.timeout);
        let result = f(&mut self.inner);
        let fired = self.dog.disarm();
        match result {
            Err(_) if fired => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the index service did not answer in time",
            )),
            other => other,
        }
    }
}

impl<S> Drop for Timed<S> {
    fn drop(&mut self) {
        self.dog.shutdown();
    }
}

impl<S: Read> Read for Timed<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.bounded(|s| s.read(buf))
    }
}

impl<S: Write> Write for Timed<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bounded(|s| s.write(buf))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.bounded(|s| s.flush())
    }
}

impl<S> Bounded for Timed<S> {
    fn set_read_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }
}

/// The service's error code for "I do not read that drive" (`ERR_NO_VOLUME` in the service),
/// which it also answers while it is still reading the drive.
const ERR_NO_VOLUME: u16 = 2;

/// The service's error code for "take a snapshot first" (`ERR_NEED_SNAPSHOT` in the service).
const ERR_NEED_SNAPSHOT: u16 = 3;

/// The low 48 bits of a file reference number: the MFT record number.
const RECORD_MASK: u128 = 0xFFFF_FFFF_FFFF;

/// The record number of an NTFS volume's root folder.
const ROOT_RECORD: u128 = 5;

/// Why the service could not give what was asked.
#[derive(Debug)]
pub enum Failure {
    /// The service is not there, not running, not the one serving the pipe, or does not list
    /// the drive. The usual case on a machine without the service: not worth a warning.
    Unavailable(&'static str),
    /// The service said the position is gone: take a snapshot.
    NeedSnapshot,
    /// The caller cancelled.
    Cancelled,
    /// Anything else: a bad frame, a refusal, a mirror that would not take a record.
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "index service unavailable: {why}"),
            Self::NeedSnapshot => f.write_str("the service needs a new snapshot"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

impl From<ProtocolError> for Failure {
    fn from(error: ProtocolError) -> Self {
        Self::Other(error.to_string())
    }
}

/// One conversation with the service, as far as the mirror needs it. The pipe implements it;
/// the tests use a canned one.
pub trait Link: Send {
    /// The NTFS volumes the service reads.
    fn volumes(&mut self) -> Result<Vec<VolumeInfo>, Failure>;

    /// Sends a `Snapshot` or `Changes` request and passes each record to `on_record`, which
    /// returns false to stop. Gives the journal id and next USN of the closing `End`.
    fn stream(
        &mut self,
        request: Request,
        on_record: &mut dyn FnMut(WireRecord) -> bool,
    ) -> Result<(u64, i64), Failure>;
}

/// The protocol over any byte stream: a pipe in the app, memory in tests.
pub struct Session<S> {
    stream: S,
    next_id: u32,
}

impl<S: Read + Write + Send + Bounded> Session<S> {
    /// Sends `Hello`; `None` when the service answers with another version or not at all.
    pub fn start(mut stream: S) -> Option<Self> {
        stream.set_read_timeout(REPLY_TIMEOUT);
        write_request(
            &mut stream,
            1,
            &Request::Hello {
                version: WIRE_VERSION,
            },
        )
        .ok()?;
        stream.flush().ok()?;
        match read_reply(&mut stream).ok()? {
            Some((1, Reply::Hello { version })) if version == WIRE_VERSION => {
                Some(Self { stream, next_id: 2 })
            }
            _ => None,
        }
    }

    fn take_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(2);
        id
    }
}

impl<S: Read + Write + Send + Bounded> Link for Session<S> {
    fn volumes(&mut self) -> Result<Vec<VolumeInfo>, Failure> {
        let id = self.take_id();
        self.stream.set_read_timeout(REPLY_TIMEOUT);
        write_request(&mut self.stream, id, &Request::Volumes)?;
        self.stream
            .flush()
            .map_err(|e| Failure::Other(e.to_string()))?;
        match read_reply(&mut self.stream)? {
            Some((got, Reply::Volumes(list))) if got == id => Ok(list),
            Some((_, Reply::Error { message, .. })) => Err(Failure::Other(message)),
            _ => Err(Failure::Other("unexpected reply to Volumes".into())),
        }
    }

    fn stream(
        &mut self,
        request: Request,
        on_record: &mut dyn FnMut(WireRecord) -> bool,
    ) -> Result<(u64, i64), Failure> {
        let id = self.take_id();
        self.stream.set_read_timeout(CHUNK_TIMEOUT);
        write_request(&mut self.stream, id, &request)?;
        self.stream
            .flush()
            .map_err(|e| Failure::Other(e.to_string()))?;
        match read_stream(&mut self.stream, id, StreamLimits::default(), on_record)? {
            StreamOutcome::End {
                journal_id,
                next_usn,
                ..
            } => Ok((journal_id, next_usn)),
            StreamOutcome::Remote { code, .. } if code == ERR_NEED_SNAPSHOT => {
                Err(Failure::NeedSnapshot)
            }
            StreamOutcome::Remote { code, .. } if code == ERR_NO_VOLUME => {
                Err(Failure::Unavailable("the service is not reading the drive"))
            }
            StreamOutcome::Remote { code, message } => {
                Err(Failure::Other(format!("service error {code}: {message}")))
            }
        }
    }
}

/// Whether the service is registered on this computer, running or not. Blocking.
pub fn installed() -> bool {
    #[cfg(windows)]
    {
        win::installed()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Opens a link to the service. `None` when it is not installed, not running, serves a
/// different protocol version, or the pipe is held by another process. Never on the UI thread:
/// it waits up to 300 ms for the pipe.
pub fn connect() -> Option<Box<dyn Link>> {
    #[cfg(windows)]
    {
        win::connect()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The drive's tree as the service sent it, and where its changes continue.
pub struct Mirror {
    tree: UsnTree,
    /// What the root's children name as their parent.
    root_frn: u128,
    journal_id: u64,
    next_usn: i64,
}

impl Mirror {
    /// The search index of the tree. `None` when `cancel` was set.
    fn index(&self, name: &str, cancel: &AtomicBool) -> Result<Option<Index>, Failure> {
        usn::build_index(&self.tree, self.root_frn, name, cancel)
            .map_err(|e| Failure::Other(e.to_string()))
    }
}

/// Takes a snapshot of `drive` into a new mirror. `progress` counts the records received.
fn snapshot(
    link: &mut dyn Link,
    drive: char,
    cancel: &AtomicBool,
    progress: &AtomicU64,
) -> Result<Mirror, Failure> {
    let mut tree = UsnTree::new();
    let mut root = None;
    let mut broke: Option<String> = None;
    let mut seen: u64 = 0;
    let result = link.stream(Request::Snapshot { volume: drive }, &mut |rec| {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        // The first record under the root names the root's reference number.
        if root.is_none() && rec.parent & RECORD_MASK == ROOT_RECORD {
            root = Some(rec.parent);
        }
        if let Err(error) = tree.apply_wire(&rec) {
            broke = Some(error.to_string());
            return false;
        }
        seen += 1;
        progress.store(seen, Ordering::Relaxed);
        true
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Failure::Cancelled);
    }
    if let Some(why) = broke {
        return Err(Failure::Other(why));
    }
    let (journal_id, next_usn) = result?;
    let root_frn = root.ok_or(Failure::Unavailable("the snapshot had no entries"))?;
    Ok(Mirror {
        tree,
        root_frn,
        journal_id,
        next_usn,
    })
}

/// A finished first build.
pub struct Built {
    /// What the app searches.
    pub index: Index,
    /// Kept for the journal changes that follow.
    pub mirror: Mirror,
}

/// The result of a build job and the mirror it leaves, if the service gave the index.
pub struct Done {
    pub result: Result<Option<(Index, Dictionaries)>, Error>,
    pub mirror: Option<Mirror>,
}

/// Builds the index of `drive` (the letter of a local NTFS drive, `None` for anything else)
/// from the service; when that is not possible for any reason, runs `fallback` (the app's own
/// scan) and logs one line. `name` is the root's name.
pub fn job(
    drive: Option<char>,
    connect: &dyn Fn() -> Option<Box<dyn Link>>,
    name: &str,
    cancel: &AtomicBool,
    progress: &AtomicU64,
    fallback: impl FnOnce() -> Result<Option<(Index, Dictionaries)>, Error>,
) -> Done {
    if let Some(drive) = drive {
        match first_build(connect, drive, name, cancel, progress) {
            Ok(None) => {
                return Done {
                    result: Ok(None),
                    mirror: None,
                };
            }
            Ok(Some(built)) => {
                let dicts = Dictionaries::of(&built.index);
                return Done {
                    result: Ok(Some((built.index, dicts))),
                    mirror: Some(built.mirror),
                };
            }
            Err(Failure::Unavailable(why)) => {
                tracing::debug!(why, "no index service; scanning the drive");
            }
            Err(error) => {
                tracing::warn!(%error, "the index service failed; scanning the drive");
            }
        }
    }
    Done {
        result: fallback(),
        mirror: None,
    }
}

/// The index of `drive` and its mirror, from the service. `Ok(None)` when `cancel` was set;
/// [`Failure::Unavailable`] while the service is not there or does not serve the drive.
pub fn first_build(
    connect: &dyn Fn() -> Option<Box<dyn Link>>,
    drive: char,
    name: &str,
    cancel: &AtomicBool,
    progress: &AtomicU64,
) -> Result<Option<Built>, Failure> {
    let mut link = connect().ok_or(Failure::Unavailable("not installed or not running"))?;
    if !link.volumes()?.iter().any(|v| v.drive == drive) {
        return Err(Failure::Unavailable(
            "the drive is not one the service reads",
        ));
    }
    let mirror = snapshot(link.as_mut(), drive, cancel, progress)?;
    match mirror.index(name, cancel)? {
        Some(index) => Ok(Some(Built { index, mirror })),
        None => Ok(None),
    }
}

/// What one look at the journal found.
pub struct Refreshed {
    /// The mirror, moved back in. `None` when it can no longer be trusted (a stream broke
    /// after records were applied): the caller scans the drive itself instead.
    pub mirror: Option<Mirror>,
    /// A new index and its dictionaries; `Ok(None)` when nothing changed. An error with a
    /// mirror present means "try again at the next interval" (the service was not reachable,
    /// or it is reading the drive again after a restart).
    pub result: Result<Option<(Index, Dictionaries)>, Failure>,
}

/// Asks the service for the changes since `mirror` was last current and, when there are any
/// (or a new snapshot was needed), builds the index again.
pub fn refresh(
    mut mirror: Mirror,
    drive: char,
    name: &str,
    connect: &dyn Fn() -> Option<Box<dyn Link>>,
    cancel: &AtomicBool,
    progress: &AtomicU64,
) -> Refreshed {
    let lost = |error| Refreshed {
        mirror: None,
        result: Err(error),
    };
    let Some(mut link) = connect() else {
        return Refreshed {
            mirror: Some(mirror),
            result: Err(Failure::Unavailable("not installed or not running")),
        };
    };
    let mut changed: u64 = 0;
    let mut broke: Option<String> = None;
    let request = Request::Changes {
        volume: drive,
        journal_id: mirror.journal_id,
        since_usn: mirror.next_usn,
    };
    let outcome = link.stream(request, &mut |rec| {
        if let Err(error) = mirror.tree.apply_wire(&rec) {
            broke = Some(error.to_string());
            return false;
        }
        changed += 1;
        true
    });
    if let Some(why) = broke {
        return lost(Failure::Other(why));
    }
    match outcome {
        Ok((journal_id, next_usn)) if journal_id == mirror.journal_id => {
            mirror.next_usn = next_usn;
            if changed == 0 {
                return Refreshed {
                    mirror: Some(mirror),
                    result: Ok(None),
                };
            }
        }
        // The journal was recreated, or the service no longer holds our position.
        Ok(_) | Err(Failure::NeedSnapshot) => {
            mirror = match snapshot(link.as_mut(), drive, cancel, progress) {
                Ok(fresh) => fresh,
                Err(error @ Failure::Unavailable(_)) => {
                    return Refreshed {
                        mirror: Some(mirror),
                        result: Err(error),
                    };
                }
                Err(error) => return lost(error),
            };
        }
        // Nothing was applied: the mirror is as good as before.
        Err(error @ Failure::Unavailable(_)) if changed == 0 => {
            return Refreshed {
                mirror: Some(mirror),
                result: Err(error),
            };
        }
        Err(error) => return lost(error),
    }
    let index = match mirror.index(name, cancel) {
        Ok(Some(index)) => index,
        Ok(None) => return lost(Failure::Cancelled),
        Err(error) => return lost(error),
    };
    let dicts = Dictionaries::of(&index);
    Refreshed {
        mirror: Some(mirror),
        result: Ok(Some((index, dicts))),
    }
}

/// The drive letter of a whole-drive host root such as `C:\`.
pub fn drive_letter(root: &std::path::Path) -> Option<char> {
    let text = root.to_str()?;
    let mut chars = text.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    (letter.is_ascii_uppercase() && chars.next() == Some(':')).then_some(letter)
}

#[cfg(windows)]
mod win {
    #![allow(unsafe_code)]

    use std::ffi::OsStr;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::time::{Duration, Instant};

    use windows_service::service::{ServiceAccess, ServiceState};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::IO::CancelIoEx;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

    use super::{Link, REPLY_TIMEOUT, Session, Timed};

    const PIPE_NAME: &str = r"\\.\pipe\DiskAtlasIndex";
    const SERVICE_NAME: &str = "DiskAtlasIndex";
    /// How long to wait for a busy pipe.
    const PIPE_WAIT: Duration = Duration::from_millis(300);
    /// FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES | FILE_WRITE_EA: what the
    /// service's pipe grants interactive users. Not GENERIC_WRITE: that asks for
    /// FILE_CREATE_PIPE_INSTANCE, which the pipe denies.
    const PIPE_ACCESS: u32 = 0x0012_019b;

    /// The process id of the service while it is running (asked of the service manager; the
    /// handles it opens close on drop inside `windows-service`).
    fn running_service_pid() -> Option<u32> {
        let manager =
            ServiceManager::local_computer(None::<&OsStr>, ServiceManagerAccess::CONNECT).ok()?;
        let service = manager
            .open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)
            .ok()?;
        let status = service.query_status().ok()?;
        (status.current_state == ServiceState::Running)
            .then_some(status.process_id)
            .flatten()
    }

    /// Whether the service manager knows the service.
    pub(super) fn installed() -> bool {
        ServiceManager::local_computer(None::<&OsStr>, ServiceManagerAccess::CONNECT)
            .and_then(|manager| manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS))
            .is_ok()
    }

    /// Opens the pipe for blocking reads and writes, waiting up to [`PIPE_WAIT`] while every
    /// instance is busy. Any other error, such as "no such pipe", is final.
    fn open_pipe() -> Option<File> {
        let deadline = Instant::now() + PIPE_WAIT;
        loop {
            let opened = OpenOptions::new()
                .access_mode(PIPE_ACCESS)
                // Identification level: a squatter on the name cannot impersonate us.
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(PIPE_NAME);
            match opened {
                Ok(file) => return Some(file),
                Err(e) if e.raw_os_error() == i32::try_from(ERROR_PIPE_BUSY).ok() => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => return None,
            }
        }
    }

    /// The process id of the server end of `pipe`.
    fn server_pid(pipe: &File) -> io::Result<u32> {
        let mut pid = 0u32;
        // SAFETY: the handle belongs to `pipe`, which is open for the whole call; `pid` is a
        // live, writable u32.
        let ok = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(pid)
        }
    }

    /// Connects, but only to the process the service manager says is the running service.
    /// Nothing is sent before that check; on any failure every handle is closed (the `File`
    /// drops) and the answer is `None`.
    pub(super) fn connect() -> Option<Box<dyn Link>> {
        let expected = running_service_pid()?;
        let pipe = open_pipe()?;
        if server_pid(&pipe).ok()? != expected {
            return None;
        }
        // The handle's value, for the watchdog; `Timed` owns the `File` and stops the
        // watchdog (under its lock) before the handle closes.
        let raw = pipe.as_raw_handle() as usize;
        let timed = Timed::new(pipe, REPLY_TIMEOUT, move || {
            tracing::warn!("index service: a read timed out, cancelling it");
            // SAFETY: `raw` is the pipe's handle, which stays open until the `Timed` is
            // dropped, and `Timed::drop` stops the watchdog before that; a null overlapped
            // pointer cancels every pending call on the handle.
            unsafe { CancelIoEx(raw as HANDLE, std::ptr::null()) };
        })?;
        Some(Box::new(Session::start(timed)?))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use disk_atlas_lib::search::Query;
    use disk_atlas_lib::usn::wire::write_reply;

    use super::*;

    /// A service that answers from a fixed snapshot and then a fixed change batch.
    struct Canned {
        snapshot: Vec<WireRecord>,
        changes: Vec<WireRecord>,
        journal_id: u64,
        asked: Vec<Request>,
    }

    fn rec(frn: u128, parent: u128, name: &str, dir: bool, deleted: bool) -> WireRecord {
        WireRecord {
            frn,
            parent,
            name: name.to_owned(),
            dir,
            deleted,
            hidden: false,
        }
    }

    // Reference numbers: record number in the low 48 bits, a sequence number above them.
    const ROOT: u128 = (1 << 48) | 5;
    const fn frn(n: u128) -> u128 {
        (1 << 48) | n
    }

    impl Link for Canned {
        fn volumes(&mut self) -> Result<Vec<VolumeInfo>, Failure> {
            Ok(vec![VolumeInfo {
                drive: 'C',
                journal_id: self.journal_id,
                next_usn: 10,
            }])
        }

        fn stream(
            &mut self,
            request: Request,
            on_record: &mut dyn FnMut(WireRecord) -> bool,
        ) -> Result<(u64, i64), Failure> {
            let (list, next) = match &request {
                Request::Snapshot { .. } => (self.snapshot.clone(), 10),
                _ => (self.changes.clone(), 20),
            };
            self.asked.push(request);
            for r in list {
                if !on_record(r) {
                    return Err(Failure::Other("refused".into()));
                }
            }
            Ok((self.journal_id, next))
        }
    }

    fn canned() -> Canned {
        Canned {
            snapshot: vec![
                rec(frn(30), ROOT, "docs", true, false),
                rec(frn(31), frn(30), "report.txt", false, false),
                rec(frn(32), ROOT, "old.log", false, false),
            ],
            changes: vec![
                rec(frn(33), frn(30), "budget.xlsx", false, false),
                rec(frn(32), ROOT, "old.log", false, true),
            ],
            journal_id: 7,
            asked: Vec::new(),
        }
    }

    fn hits(index: &Index, text: &str) -> usize {
        let query = Query {
            text: text.to_owned(),
            ..Query::default()
        };
        index
            .search(&query, None, &AtomicBool::new(false))
            .unwrap()
            .len()
    }

    #[test]
    fn a_mirror_from_a_snapshot_and_a_changes_batch_gives_the_expected_hits() {
        let cancel = AtomicBool::new(false);
        let progress = AtomicU64::new(0);
        let mut link = canned();
        let mirror = snapshot(&mut link, 'C', &cancel, &progress).unwrap();
        assert_eq!(mirror.root_frn, ROOT);
        assert_eq!(progress.load(Ordering::Relaxed), 3);
        let index = mirror.index("C:", &cancel).unwrap().unwrap();
        assert_eq!(hits(&index, "report"), 1);
        assert_eq!(hits(&index, "old.log"), 1);
        assert_eq!(hits(&index, "budget"), 0);

        let connect = || Some(Box::new(canned()) as Box<dyn Link>);
        let done = refresh(mirror, 'C', "C:", &connect, &cancel, &progress);
        let (fresh, _) = done.result.unwrap().unwrap();
        assert_eq!(hits(&fresh, "budget"), 1);
        assert_eq!(hits(&fresh, "report"), 1);
        assert_eq!(hits(&fresh, "old.log"), 0, "the deletion was applied");
        assert_eq!(done.mirror.unwrap().next_usn, 20);
    }

    #[test]
    fn the_scan_is_the_fallback_when_there_is_no_service() {
        let cancel = AtomicBool::new(false);
        let progress = AtomicU64::new(0);
        let mut ran = false;
        let done = job(Some('C'), &|| None, "C:", &cancel, &progress, || {
            ran = true;
            Ok(None)
        });
        assert!(ran, "the fallback ran");
        assert!(done.mirror.is_none());
        // A drive the service does not list falls back too, and so does a non-drive source.
        let mut ran = false;
        let other = job(
            Some('D'),
            &|| Some(Box::new(canned()) as Box<dyn Link>),
            "D:",
            &cancel,
            &progress,
            || {
                ran = true;
                Ok(None)
            },
        );
        assert!(ran && other.mirror.is_none());
        let mut ran = false;
        let _ = job(None, &|| None, "x", &cancel, &progress, || {
            ran = true;
            Ok(None)
        });
        assert!(ran);
    }

    #[test]
    fn a_service_answer_with_no_root_children_is_refused() {
        let mut link = canned();
        link.snapshot.clear();
        let cancel = AtomicBool::new(false);
        let progress = AtomicU64::new(0);
        assert!(snapshot(&mut link, 'C', &cancel, &progress).is_err());
    }

    /// A pipe whose far end has already written its replies.
    struct Scripted(std::io::Cursor<Vec<u8>>);

    impl Read for Scripted {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Scripted {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Bounded for Scripted {
        fn set_read_timeout(&mut self, _timeout: Duration) {}
    }

    /// A service after a restart: it answers, and says it does not read the drive (yet).
    fn still_reading() -> Option<Box<dyn Link>> {
        let mut replies = Vec::new();
        let hello = Reply::Hello {
            version: WIRE_VERSION,
        };
        write_reply(&mut replies, 1, &hello).ok()?;
        let refusal = Reply::Error {
            code: ERR_NO_VOLUME,
            message: "volume is not indexed".into(),
        };
        write_reply(&mut replies, 2, &refusal).ok()?;
        let session = Session::start(Scripted(std::io::Cursor::new(replies)))?;
        Some(Box::new(session))
    }

    #[test]
    fn a_service_still_reading_the_drive_keeps_the_mirror_and_is_asked_again() {
        let cancel = AtomicBool::new(false);
        let progress = AtomicU64::new(0);
        let mirror = snapshot(&mut canned(), 'C', &cancel, &progress).unwrap();
        let done = refresh(mirror, 'C', "C:", &still_reading, &cancel, &progress);
        assert!(matches!(done.result, Err(Failure::Unavailable(_))));
        let mirror = done.mirror.expect("the mirror stays");
        // It has read the drive: the changes come.
        let connect = || Some(Box::new(canned()) as Box<dyn Link>);
        let done = refresh(mirror, 'C', "C:", &connect, &cancel, &progress);
        assert!(done.result.unwrap().is_some());
    }

    #[test]
    fn a_drive_listed_late_is_built_on_a_later_look() {
        let cancel = AtomicBool::new(false);
        let progress = AtomicU64::new(0);
        let later = || Some(Box::new(canned()) as Box<dyn Link>);
        let early = first_build(&|| None, 'C', "C:", &cancel, &progress);
        assert!(matches!(early, Err(Failure::Unavailable(_))));
        let built = first_build(&later, 'C', "C:", &cancel, &progress);
        assert_eq!(hits(&built.unwrap().unwrap().index, "report"), 1);
        assert!(retry_after(0) < retry_after(1000));
    }

    #[test]
    fn only_a_service_that_stays_unreachable_is_given_up() {
        let start = Instant::now();
        let mut since = None;
        assert!(!gone(&mut since, true, start));
        assert!(!gone(&mut since, true, start + GIVE_UP_AFTER / 2));
        // One answer in between starts the count again.
        assert!(!gone(&mut since, false, start + GIVE_UP_AFTER));
        assert!(!gone(&mut since, true, start + GIVE_UP_AFTER * 2));
        assert!(gone(&mut since, true, start + GIVE_UP_AFTER * 3));
    }

    #[test]
    fn drive_letters_come_from_whole_drive_roots_only() {
        assert_eq!(drive_letter(Path::new(r"c:\")), Some('C'));
        assert_eq!(drive_letter(Path::new("/")), None);
        assert_eq!(drive_letter(Path::new(r"\\server\share")), None);
    }

    /// A reader that blocks until `cancel` is signalled, as a stalled pipe read does until
    /// `CancelIoEx`.
    struct Stalled(std::sync::mpsc::Receiver<()>);

    impl Read for Stalled {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            let _ = self.0.recv();
            Err(std::io::Error::other("aborted"))
        }
    }

    #[test]
    fn a_read_that_never_gets_data_times_out_instead_of_blocking() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut timed = Timed::new(Stalled(rx), Duration::from_millis(50), move || {
            let _ = tx.send(());
        })
        .expect("watchdog thread");
        let started = Instant::now();
        let err = timed.read(&mut [0u8; 8]).expect_err("must time out");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
