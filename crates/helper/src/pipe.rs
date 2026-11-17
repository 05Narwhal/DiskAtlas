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

//! Windows named-pipe transport: the service's pipe server and the
//! per-launch client connection.
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr;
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
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};

use crate::guards;
use crate::session::{self, SystemDevices};

/// The service's pipe.
pub const PIPE_NAME: &str = r"\\.\pipe\DiskAtlasHelper";
/// Pipe instances at once, so at most this many clients.
const MAX_INSTANCES: u32 = 8;
/// The service stops when no client has connected this long after start.
const FIRST_CLIENT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the per-launch helper retries opening the app's pipe.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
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

/// Why the server returned.
#[derive(Debug)]
pub enum StopReason {
    /// The last client disconnected.
    Idle,
    /// Nobody connected within 10 s of the start.
    NoClient,
    /// [`Control::stop`] was called.
    Requested,
    /// The pipe could not be created or failed (the text says how).
    #[allow(dead_code)] // the text is for a debugger; the service has no log
    Failed(String),
}

#[derive(Default)]
struct Shared {
    active: usize,
    ever_connected: bool,
    stop: bool,
    failed: Option<String>,
}

/// Shared state between the accept thread, the client threads and the owner.
#[derive(Default)]
pub struct Control {
    shared: Mutex<Shared>,
    changed: Condvar,
}

impl Control {
    /// A fresh control block.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Asks the server to return (the service Stop control).
    pub fn stop(&self) {
        lock(&self.shared).stop = true;
        self.changed.notify_all();
    }

    fn stopped(&self) -> bool {
        let g = lock(&self.shared);
        g.stop || g.failed.is_some()
    }

    fn fail(&self, why: String) {
        lock(&self.shared).failed.get_or_insert(why);
        self.changed.notify_all();
    }

    fn client_connected(&self) {
        let mut g = lock(&self.shared);
        g.active = g.active.saturating_add(1);
        g.ever_connected = true;
    }

    fn client_gone(&self) {
        let mut g = lock(&self.shared);
        g.active = g.active.saturating_sub(1);
        drop(g);
        self.changed.notify_all();
    }

    /// Blocks until the server should stop, and says why.
    fn wait(&self) -> StopReason {
        let deadline = Instant::now() + FIRST_CLIENT_TIMEOUT;
        let mut g = lock(&self.shared);
        loop {
            if g.stop {
                return StopReason::Requested;
            }
            if let Some(why) = g.failed.take() {
                return StopReason::Failed(why);
            }
            if g.ever_connected && g.active == 0 {
                return StopReason::Idle;
            }
            if g.ever_connected {
                g = self.changed.wait(g).unwrap_or_else(PoisonError::into_inner);
            } else {
                let now = Instant::now();
                if now >= deadline {
                    return StopReason::NoClient;
                }
                g = self
                    .changed
                    .wait_timeout(g, deadline - now)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }
}

/// A security descriptor from SDDL, freed on drop.
pub struct Descriptor(pub PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is immutable LocalAlloc'd memory only read by
// CreateNamedPipeW; it is moved to the single accept thread.
unsafe impl Send for Descriptor {}

impl Descriptor {
    pub fn from_sddl(sddl: &str) -> io::Result<Self> {
        let w = wide(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `w` is NUL-terminated; `sd` receives a LocalAlloc'd descriptor.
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
        // SAFETY: the pointer came from the SDDL conversion and is freed once.
        unsafe { LocalFree(self.0 as HLOCAL) };
    }
}

/// The pipe's access list: SYSTEM (the service itself, which must be able to
/// create the later instances) and the installing user, read and write only.
pub fn pipe_sddl(user_sid: &str) -> String {
    // 0x12019b = FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES | FILE_WRITE_EA:
    // read and write without FILE_CREATE_PIPE_INSTANCE, so the user cannot add a
    // server instance under this name. The app must open with that exact mask.
    format!("D:P(A;;GA;;;SY)(A;;0x0012019b;;;{user_sid})")
}

fn create_instance(first: bool, sd: &Descriptor) -> io::Result<OwnedHandle> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first {
        // A squatter that already holds the name makes this fail, and the
        // service then refuses to start.
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let name = wide(PIPE_NAME);
    // SAFETY: `name` is NUL-terminated and `sa` outlives the call.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            MAX_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &sa,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `h` is a fresh valid handle with no other owner.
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

fn accept_loop(control: Arc<Control>, user_sid: String, app_exe: PathBuf) {
    let sd = match Descriptor::from_sddl(&pipe_sddl(&user_sid)) {
        Ok(sd) => sd,
        Err(e) => return control.fail(format!("security descriptor: {e}")),
    };
    let mut first = true;
    while !control.stopped() {
        let pipe = match create_instance(first, &sd) {
            Ok(p) => p,
            Err(e) if !first && e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(e) => return control.fail(format!("creating the pipe: {e}")),
        };
        first = false;
        if !connect(&pipe) {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        // The client check: only the installed app may talk to us.
        let allowed = guards::client_image_path(pipe.as_raw_handle())
            .is_ok_and(|image| guards::image_is(&image, &app_exe));
        if !allowed {
            // SAFETY: `pipe` is a live connected server handle; it is closed
            // when dropped below, with nothing sent to the client.
            unsafe { DisconnectNamedPipe(pipe.as_raw_handle()) };
            continue;
        }
        control.client_connected();
        let thread_control = Arc::clone(&control);
        let spawned = std::thread::Builder::new()
            .name("helper-client".into())
            .spawn(move || {
                serve_file(File::from(pipe));
                thread_control.client_gone();
            });
        if spawned.is_err() {
            control.client_gone();
        }
    }
}

/// Runs the pipe server until it should stop. The accept thread may stay
/// blocked in `ConnectNamedPipe`; the process exit abandons it.
pub fn run(control: &Arc<Control>, user_sid: &str, app_exe: &Path) -> StopReason {
    let accept_control = Arc::clone(control);
    let sid = user_sid.to_owned();
    let exe = app_exe.to_owned();
    let spawned = std::thread::Builder::new()
        .name("helper-accept".into())
        .spawn(move || accept_loop(accept_control, sid, exe));
    if let Err(e) = spawned {
        return StopReason::Failed(format!("starting the accept thread: {e}"));
    }
    control.wait()
}

struct Watch {
    hello: bool,
    closed: bool,
}

/// Serves one session on a pipe file, with a handshake timeout: when the
/// host's Hello has not arrived within `HELLO_TIMEOUT`, the blocked read is
/// cancelled and the session ends.
pub fn serve_file(mut file: File) {
    let watch = Arc::new(Mutex::new(Watch {
        hello: false,
        closed: false,
    }));
    let raw = file.as_raw_handle() as usize;
    let dog = Arc::clone(&watch);
    // Failing to start the watchdog is not fatal: the host owns the pipe.
    let _ = std::thread::Builder::new()
        .name("helper-hello-timeout".into())
        .spawn(move || {
            std::thread::sleep(HELLO_TIMEOUT);
            loop {
                {
                    let w = lock(&dog);
                    if w.hello || w.closed {
                        return;
                    }
                    // SAFETY: `closed` is false under the lock, so the owner has
                    // not yet dropped the file and `raw` is still its handle.
                    unsafe { CancelIoEx(raw as RawHandle, ptr::null()) };
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    let done = Arc::clone(&watch);
    // The outcome (clean close or protocol error) only decides to end.
    let _ = session::serve(&mut file, &SystemDevices, &move || lock(&done).hello = true);
    lock(&watch).closed = true;
    drop(file);
}

/// The per-launch client: opens the app's pipe (retrying for 10 s), and
/// checks that the server process is the `--parent` pid running the app exe.
pub fn connect_to_host(name: &str, parent: u32, app_exe: &Path) -> io::Result<File> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let file = loop {
        // Identification level only: this helper is elevated, and the server
        // end is checked below only after the open, so a process squatting on
        // the name must not be able to impersonate it in the meantime.
        match OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)
        {
            Ok(f) => break f,
            Err(e)
                if matches!(
                    e.raw_os_error().and_then(|c| u32::try_from(c).ok()),
                    Some(2 | ERROR_PIPE_BUSY)
                ) && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e),
        }
    };
    let denied = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, why.to_owned());
    let handle = file.as_raw_handle();
    if guards::server_pid(handle)? != parent {
        return Err(denied("the pipe server is not the parent process"));
    }
    if !guards::image_is(&guards::server_image_path(handle)?, app_exe) {
        return Err(denied("the pipe server is not the Disk Atlas executable"));
    }
    Ok(file)
}
