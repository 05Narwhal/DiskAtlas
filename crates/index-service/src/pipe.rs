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
//! at most [`MAX_CLIENTS`] at once.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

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

use crate::engine::log;
use crate::session;
use crate::state::Service;

/// The service's pipe.
pub const PIPE_NAME: &str = r"\\.\pipe\DiskAtlasIndex";
/// Z3: SYSTEM full control; interactive users read and write data, nobody else
/// has access. Interactive users get `0x0012019B` (`FILE_GENERIC_READ |
/// FILE_WRITE_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES`), not `GW`:
/// `FILE_GENERIC_WRITE` includes `FILE_APPEND_DATA`, which on a pipe is
/// `FILE_CREATE_PIPE_INSTANCE` and would let any user serve under this name.
pub const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;0x0012019b;;;IU)";
/// Clients at once: the pipe's instance limit.
pub const MAX_CLIENTS: u32 = 4;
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

fn create_instance(first: bool, sd: &Descriptor) -> io::Result<OwnedHandle> {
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
    let name = wide(PIPE_NAME);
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
    let first = {
        let sd = Descriptor::from_sddl(PIPE_SDDL)?;
        create_instance(true, &sd)?
    };
    let service = Arc::clone(service);
    let stop = Arc::clone(stop);
    std::thread::Builder::new()
        .name("index-accept".into())
        .spawn(move || accept_loop(first, &service, &stop))
        .map(|_| ())
}

fn accept_loop(first: OwnedHandle, service: &Arc<Service>, stop: &AtomicBool) {
    let sd = match Descriptor::from_sddl(PIPE_SDDL) {
        Ok(sd) => sd,
        Err(e) => return log(&format!("pipe security descriptor: {e}")),
    };
    let mut next = Some(first);
    while !stop.load(Ordering::SeqCst) {
        let pipe = match next.take() {
            Some(p) => p,
            None => match create_instance(false, &sd) {
                Ok(p) => p,
                Err(e) => {
                    // All instances busy (MAX_CLIENTS served) is the normal
                    // way a fifth client waits.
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
            .spawn(move || serve_file(File::from(pipe), &service));
        if let Err(e) = spawned {
            log(&format!("could not start a client thread: {e}"));
        }
    }
}

struct Watch {
    hello: bool,
    closed: bool,
}

/// Serves one client, with a handshake timeout: when `Hello` has not arrived
/// within `HELLO_TIMEOUT` the blocked read is cancelled and the client dropped,
/// so an idle connection cannot hold one of the few slots.
fn serve_file(mut file: File, service: &Service) {
    let watch = Arc::new(Mutex::new(Watch {
        hello: false,
        closed: false,
    }));
    let raw = file.as_raw_handle() as usize;
    let dog = Arc::clone(&watch);
    let _ = std::thread::Builder::new()
        .name("index-hello-timeout".into())
        .spawn(move || {
            std::thread::sleep(HELLO_TIMEOUT);
            loop {
                {
                    let w = lock(&dog);
                    if w.hello || w.closed {
                        return;
                    }
                    // SAFETY: `closed` is false under the lock, so the owner has
                    // not dropped the file and `raw` is still its handle.
                    unsafe { CancelIoEx(raw as RawHandle, ptr::null()) };
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    let done = Arc::clone(&watch);
    // A protocol or transport error only ends this client.
    let _ = session::serve(&mut file, service, &move || lock(&done).hello = true);
    lock(&watch).closed = true;
    drop(file);
}
