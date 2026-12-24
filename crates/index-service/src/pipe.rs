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

//! The named pipe server: `\\.\pipe\DiskAtlasIndex`, one thread per client,
//! at most [`MAX_CLIENTS`] at once. Only signed-in local users get in, each is
//! identified by its token, and no client can hold a thread for ever: the
//! handshake, the wait for a request and each block of a reply have a deadline.
#![allow(unsafe_code)]

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use disk_atlas_lib::ipc::HELLO_TIMEOUT;
use windows_sys::Win32::Foundation::{
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};

use crate::access::Access;
use crate::engine::log;
use crate::session;
use crate::state::Service;
use crate::winacl::ClientToken;

/// The service's pipe.
pub const PIPE_NAME: &str = r"\\.\pipe\DiskAtlasIndex";
/// The service's own SID, `S-1-5-80-` and the SHA-1 of its upper-case name
/// (`sc showsid DiskAtlasIndex`).
pub const SERVICE_SID: &str = "S-1-5-80-1711559055-2549642513-4119525104-2722357063-273748504";
/// Z3: SYSTEM and the service itself have full control; interactive users read
/// and write data, nobody else has access. The service's own entry is for its
/// write-restricted token, which would otherwise be refused the second and
/// later instances. Interactive users get `0x0012019B` (`FILE_GENERIC_READ |
/// FILE_WRITE_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES`), not `GW`:
/// `FILE_GENERIC_WRITE` includes `FILE_APPEND_DATA`, which on a pipe is
/// `FILE_CREATE_PIPE_INSTANCE` and would let any user serve under this name.
pub const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;0x0012019b;;;IU)(A;;GA;;;S-1-5-80-1711559055-2549642513-4119525104-2722357063-273748504)";
/// Clients at once: the pipe's instance limit.
pub const MAX_CLIENTS: u32 = 8;
/// Longest wait for a client's next request.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest a client may take to read one block of a reply.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Largest block of a reply that gets one deadline.
const WRITE_BLOCK: usize = 1024 * 1024;
/// How often a cancelled call is cancelled again, in case it had not started.
const CANCEL_AGAIN: Duration = Duration::from_millis(250);

/// The deadlines of one client's connection.
#[derive(Debug, Clone, Copy)]
struct Limits {
    hello: Duration,
    idle: Duration,
    write: Duration,
}

const LIMITS: Limits = Limits {
    hello: HELLO_TIMEOUT,
    idle: IDLE_TIMEOUT,
    write: WRITE_TIMEOUT,
};

const BUFFER: u32 = 64 * 1024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// A security descriptor from SDDL, freed on drop. Not `Send`: each thread
/// that needs one builds its own.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let w = wide(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `w` is NUL-terminated and outlives the call; `sd` receives a
        // LocalAlloc'd descriptor that `Drop` frees.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(sd))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the pointer came from the SDDL conversion above, is owned by
        // this guard and is freed exactly once.
        unsafe { LocalFree(self.0 as HLOCAL) };
    }
}

fn create_instance(path: &str, first: bool, sd: &Descriptor) -> io::Result<OwnedHandle> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first {
        // Fails when another process already holds the name.
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let name = wide(path);
    // SAFETY: `name` is NUL-terminated and `sa` (with the descriptor it
    // points at, owned by `sd`) outlives the call.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            MAX_CLIENTS,
            BUFFER,
            BUFFER,
            0,
            &sa,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `h` is a fresh valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Waits for a client on `pipe`; true when one is connected.
fn connect(pipe: &OwnedHandle) -> bool {
    // SAFETY: `pipe` is a live server pipe handle; no OVERLAPPED, so it blocks.
    if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), ptr::null_mut()) } != 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32)
}

/// Creates the first pipe instance (so a squatter on the name is an error
/// here) and starts the accept thread. The thread may stay blocked in
/// `ConnectNamedPipe` after `stop`; the process exit ends it.
pub fn start(service: &Arc<Service>, stop: &Arc<AtomicBool>) -> io::Result<()> {
    start_at(PIPE_NAME, PIPE_SDDL, LIMITS, service, stop)
}

fn start_at(
    name: &'static str,
    sddl: &'static str,
    limits: Limits,
    service: &Arc<Service>,
    stop: &Arc<AtomicBool>,
) -> io::Result<()> {
    let first = {
        let sd = Descriptor::from_sddl(sddl)?;
        create_instance(name, true, &sd)?
    };
    let service = Arc::clone(service);
    let stop = Arc::clone(stop);
    std::thread::Builder::new()
        .name("index-accept".into())
        .spawn(move || accept_loop(name, sddl, limits, first, &service, &stop))
        .map(|_| ())
}

fn accept_loop(
    name: &str,
    sddl: &str,
    limits: Limits,
    first: OwnedHandle,
    service: &Arc<Service>,
    stop: &AtomicBool,
) {
    let sd = match Descriptor::from_sddl(sddl) {
        Ok(sd) => sd,
        Err(e) => return log(&format!("pipe security descriptor: {e}")),
    };
    let mut next = Some(first);
    while !stop.load(Ordering::SeqCst) {
        let pipe = match next.take() {
            Some(p) => p,
            None => match create_instance(name, false, &sd) {
                Ok(p) => p,
                Err(e) => {
                    // All instances busy (MAX_CLIENTS served) is the normal
                    // way one client too many waits.
                    if e.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
                        log(&format!("creating a pipe instance: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
            },
        };
        if !connect(&pipe) {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let service = Arc::clone(service);
        let spawned = std::thread::Builder::new()
            .name("index-client".into())
            .spawn(move || serve_file(File::from(pipe), &service, limits));
        if let Err(e) = spawned {
            log(&format!("could not start a client thread: {e}"));
        }
    }
}

#[derive(Default)]
struct Armed {
    deadline: Option<Instant>,
    done: bool,
}

/// One connection's deadline, watched by a thread of its own.
#[derive(Default)]
struct Clock {
    armed: Mutex<Armed>,
    wake: Condvar,
}

impl Clock {
    /// Calls `cancel` while an armed deadline is past. `cancel` runs under the
    /// lock, so it cannot run after [`set`](Self::set) or [`stop`](Self::stop)
    /// has returned.
    fn watch(&self, cancel: impl Fn()) {
        let mut armed = lock(&self.armed);
        while !armed.done {
            let wait = match armed.deadline {
                None => None,
                Some(at) => match at.checked_duration_since(Instant::now()) {
                    Some(left) if !left.is_zero() => Some(left),
                    _ => {
                        cancel();
                        Some(CANCEL_AGAIN)
                    }
                },
            };
            armed = match wait {
                None => self
                    .wake
                    .wait(armed)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(wait) => {
                    self.wake
                        .wait_timeout(armed, wait)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }

    fn set(&self, deadline: Option<Instant>) {
        lock(&self.armed).deadline = deadline;
        self.wake.notify_all();
    }

    fn stop(&self) {
        lock(&self.armed).done = true;
        self.wake.notify_all();
    }
}

/// The connection with a deadline on every read and write.
struct Timed<'a> {
    file: &'a File,
    clock: &'a Clock,
    limits: Limits,
    /// Set once the client is known; until then one deadline covers the whole
    /// handshake, however slowly the bytes come.
    hello: &'a AtomicBool,
    connected: Instant,
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let deadline = if self.hello.load(Ordering::SeqCst) {
            Instant::now().checked_add(self.limits.idle)
        } else {
            self.connected.checked_add(self.limits.hello)
        };
        self.clock.set(deadline);
        let result = self.file.read(buf);
        self.clock.set(None);
        result
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let block = data.get(..WRITE_BLOCK).unwrap_or(data);
        self.clock
            .set(Instant::now().checked_add(self.limits.write));
        let result = self.file.write(block);
        self.clock.set(None);
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Serves one client. A call past its deadline is cancelled, which ends the
/// session, so no client keeps one of the few slots by doing nothing.
fn serve_file(file: File, service: &Service, limits: Limits) {
    let connected = Instant::now();
    let clock = Arc::new(Clock::default());
    let raw = file.as_raw_handle() as usize;
    let dog = Arc::clone(&clock);
    let watchdog = std::thread::Builder::new()
        .name("index-timeout".into())
        .spawn(move || {
            dog.watch(|| {
                // SAFETY: `watch` calls this under the lock and only before
                // `stop` returned; the file is dropped after the thread was
                // joined, so `raw` is still its handle.
                unsafe { CancelIoEx(raw as RawHandle, ptr::null()) };
            });
        });
    let watchdog = match watchdog {
        Ok(watchdog) => watchdog,
        // Without deadlines the client is not served.
        Err(e) => return log(&format!("could not start a watchdog: {e}")),
    };
    let hello = AtomicBool::new(false);
    let mut stream = Timed {
        file: &file,
        clock: &clock,
        limits,
        hello: &hello,
        connected,
    };
    let pipe = file.as_raw_handle();
    let mut authenticate = || match ClientToken::of_pipe(pipe) {
        Ok(token) => {
            hello.store(true, Ordering::SeqCst);
            Some(Box::new(token) as Box<dyn Access>)
        }
        Err(e) => {
            log(&format!("could not identify a client: {e}"));
            None
        }
    };
    // A protocol or transport error only ends this client.
    let _ = session::serve(&mut stream, service, &mut authenticate);
    clock.stop();
    let _ = watchdog.join();
    drop(file);
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    use disk_atlas_lib::usn::UsnTree;
    use disk_atlas_lib::usn::wire::{
        Request, StreamLimits, WIRE_VERSION, read_reply, read_stream, write_request,
    };
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;

    use super::*;
    use crate::access::DirAcls;
    use crate::state::VolumeState;
    use crate::winacl::tests::descriptor;

    /// Anyone may make instances: the test is not SYSTEM.
    const TEST_SDDL: &str = "D:(A;;GA;;;WD)";

    fn serving(name: &'static str, limits: Limits, files: u128) {
        let mut tree = UsnTree::new();
        tree.upsert(100, 5, "public", true).unwrap();
        tree.upsert(101, 100, "a.txt", false).unwrap();
        tree.upsert(200, 5, "private", true).unwrap();
        tree.upsert(201, 200, "secret.txt", false).unwrap();
        for i in 0..files {
            let name = format!("{i:0200}");
            tree.upsert(1000 + i, 100, &name, false).unwrap();
        }
        let mut acls = DirAcls::default();
        let open = descriptor("O:SYG:SYD:(A;;FA;;;WD)");
        acls.set(5, Some(&open));
        acls.set(100, Some(&open));
        acls.set(200, Some(&descriptor("O:SYG:SYD:(A;;FA;;;SY)")));
        let service = Arc::new(Service::new());
        service.set('C', VolumeState::new(5, 7, 1000, tree, acls));
        let stop = Arc::new(AtomicBool::new(false));
        start_at(name, TEST_SDDL, limits, &service, &stop).unwrap();
    }

    fn open(name: &str) -> File {
        for _ in 0..100 {
            let opened = OpenOptions::new()
                .access_mode(0x0012_019b)
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(name);
            match opened {
                Ok(file) => return file,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        panic!("no pipe {name}");
    }

    fn hello(pipe: &mut File) {
        let request = Request::Hello {
            version: WIRE_VERSION,
        };
        write_request(pipe, 1, &request).unwrap();
        read_reply(pipe).unwrap().unwrap();
    }

    #[test]
    fn a_client_on_a_real_pipe_sees_what_its_own_token_may_list() {
        const NAME: &str = r"\\.\pipe\DiskAtlasIndexTest-token";
        serving(NAME, LIMITS, 0);
        let mut pipe = open(NAME);
        hello(&mut pipe);
        write_request(&mut pipe, 2, &Request::Snapshot { volume: 'C' }).unwrap();
        let mut names = Vec::new();
        read_stream(&mut pipe, 2, StreamLimits::default(), &mut |r| {
            names.push(r.name);
            true
        })
        .unwrap();
        names.sort_unstable();
        assert_eq!(names, ["a.txt", "private", "public"]);
    }

    #[test]
    fn a_silent_client_is_dropped() {
        const NAME: &str = r"\\.\pipe\DiskAtlasIndexTest-silent";
        let limits = Limits {
            hello: Duration::from_millis(200),
            idle: Duration::from_millis(200),
            write: WRITE_TIMEOUT,
        };
        serving(NAME, limits, 0);
        // Before the handshake, and again after it.
        for greet in [false, true] {
            let mut pipe = open(NAME);
            if greet {
                hello(&mut pipe);
            }
            let started = Instant::now();
            let got = pipe.read(&mut [0u8; 16]);
            assert!(
                !matches!(got, Ok(n) if n > 0),
                "the server says nothing more"
            );
            assert!(started.elapsed() < Duration::from_secs(10));
        }
    }

    #[test]
    fn a_client_that_does_not_read_its_reply_is_dropped() {
        const NAME: &str = r"\\.\pipe\DiskAtlasIndexTest-deaf";
        let limits = Limits {
            hello: HELLO_TIMEOUT,
            idle: IDLE_TIMEOUT,
            write: Duration::from_millis(200),
        };
        // Several times the pipe's buffer and one write block.
        serving(NAME, limits, 20_000);
        let mut pipe = open(NAME);
        hello(&mut pipe);
        write_request(&mut pipe, 2, &Request::Snapshot { volume: 'C' }).unwrap();
        std::thread::sleep(Duration::from_secs(2));
        let got = read_stream(&mut pipe, 2, StreamLimits::default(), &mut |_| true);
        assert!(got.is_err(), "the reply was cut off");
    }
}
