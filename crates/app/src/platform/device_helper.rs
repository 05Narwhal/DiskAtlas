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

//! The app's side of the device helper (`provider-protocol.md` §8.2, decision X5).
//!
//! Two ways to reach the helper: the installed Windows service (permanent,
//! no prompt) and one elevated launch per app run ("Allow once", one UAC or
//! pkexec prompt). Both end in a [`HelperSession`] over a pipe. Everything
//! here blocks; callers run it on a background executor.
//!
//! Nothing the helper or the pipe says is trusted: before a byte is sent, the
//! process on the other end of the pipe must be the `disk-atlas-helper`
//! executable next to this one.

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use disk_atlas_lib::ipc::HelperSession;

/// The name sent in the host `Hello`.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const HOST_NAME: &str = "Disk Atlas";

/// Why a helper operation did not work. The texts are meant for the user.
#[derive(Debug)]
pub enum HelperError {
    /// The user closed or refused the permission prompt.
    Declined,
    /// This system has no way to do it.
    Unsupported,
    /// `disk-atlas-helper` is not next to the app.
    HelperMissing,
    /// The helper service is not installed.
    NotInstalled,
    /// The install folder can be changed by non-administrators.
    FolderNotAdminOnly,
    /// `disk-atlas` itself is not next to the helper.
    AppMissing,
    /// The program on the other end of the pipe is not the Disk Atlas helper.
    NotHelper,
    /// The helper did not answer in time.
    Timeout,
    /// The helper exited with this code.
    Helper(u32),
    /// The system refused a call.
    Io(io::Error),
    /// The session did not start (the handshake failed).
    Session(disk_atlas_lib::error::Error),
}

impl fmt::Display for HelperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declined => f.write_str("Permission was not given."),
            Self::Unsupported => f.write_str("This computer cannot do that yet."),
            Self::HelperMissing => f.write_str(
                "The Disk Atlas helper program is missing. Reinstall Disk Atlas to restore it.",
            ),
            Self::NotInstalled => f.write_str("Permanent access has not been set up."),
            Self::FolderNotAdminOnly => f.write_str(
                "Disk Atlas must be installed in a folder only administrators can change \
                 (such as Program Files) to allow this permanently.",
            ),
            Self::AppMissing => f.write_str(
                "The Disk Atlas program is missing from the folder of its helper. \
                 Reinstall Disk Atlas and try again.",
            ),
            Self::NotHelper => f.write_str(
                "Another program answered instead of the Disk Atlas helper, so it was not used.",
            ),
            Self::Timeout => f.write_str("The Disk Atlas helper did not answer in time."),
            Self::Helper(code) => {
                write!(
                    f,
                    "The Disk Atlas helper stopped with an error (code {code})."
                )
            }
            Self::Io(e) => write!(f, "Windows or the system refused the request: {e}"),
            Self::Session(e) => write!(f, "The Disk Atlas helper could not be used: {e}"),
        }
    }
}

impl std::error::Error for HelperError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Session(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for HelperError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<disk_atlas_lib::error::Error> for HelperError {
    fn from(e: disk_atlas_lib::error::Error) -> Self {
        Self::Session(e)
    }
}

/// Whether the permanent helper service exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    /// Not installed (or not visible to this user).
    NotInstalled,
    /// Installed. It may be stopped: it starts on demand.
    Installed,
    /// This platform has no helper service.
    #[cfg_attr(windows, allow(dead_code))] // Only non-Windows systems report it.
    Unsupported,
}

/// The helper program next to the running executable, when it is there.
pub fn helper_exe() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "disk-atlas-helper.exe"
    } else {
        "disk-atlas-helper"
    };
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.is_file().then_some(path)
}

/// Whether the helper service is installed.
pub fn service_state() -> ServiceState {
    #[cfg(windows)]
    {
        win::service_state()
    }
    #[cfg(not(windows))]
    {
        ServiceState::Unsupported
    }
}

/// Connects to the installed service, starting it when it is stopped.
pub fn connect_service() -> Result<Arc<HelperSession>, HelperError> {
    #[cfg(windows)]
    {
        win::connect_service()
    }
    #[cfg(not(windows))]
    {
        Err(HelperError::Unsupported)
    }
}

/// Starts the helper for this run only, behind one permission prompt.
pub fn launch_once() -> Result<Arc<HelperSession>, HelperError> {
    #[cfg(windows)]
    {
        win::launch_once()
    }
    #[cfg(target_os = "linux")]
    {
        pkexec::launch_once()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(HelperError::Unsupported)
    }
}

/// Installs the helper service for the current user, behind one UAC prompt.
pub fn install() -> Result<(), HelperError> {
    #[cfg(windows)]
    {
        win::install()
    }
    #[cfg(not(windows))]
    {
        Err(HelperError::Unsupported)
    }
}

/// The signed-in Windows account's SID as text (`S-1-5-21-...`), which names a Recycle Bin's
/// folder. `None` off Windows or when the token cannot be read.
pub fn current_user_sid() -> Option<String> {
    #[cfg(windows)]
    {
        win::current_user_sid().ok()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Removes the helper service, behind one UAC prompt.
pub fn uninstall() -> Result<(), HelperError> {
    #[cfg(windows)]
    {
        win::uninstall()
    }
    #[cfg(not(windows))]
    {
        Err(HelperError::Unsupported)
    }
}

/// The helper's exit code after `--install` or `--uninstall` (the numbers are
/// the helper's `Exit` enum and stay stable).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn map_exit(code: u32) -> Result<(), HelperError> {
    match code {
        0 => Ok(()),
        3 => Err(HelperError::FolderNotAdminOnly),
        4 => Err(HelperError::AppMissing),
        other => Err(HelperError::Helper(other)),
    }
}

/// The per-launch pipe name for 16 random bytes: `\\.\pipe\disk-atlas-` and
/// 32 lowercase hex digits.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn pipe_name_from(bytes: &[u8; 16]) -> String {
    use fmt::Write as _;
    let mut name = String::from(r"\\.\pipe\disk-atlas-");
    for b in bytes {
        // Writing to a String cannot fail.
        let _ = write!(name, "{b:02x}");
    }
    name
}

/// pkexec runs the helper with its stdin and stdout as the transport.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod pkexec {
    use std::io;
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use disk_atlas_lib::ipc::HelperSession;

    use super::{HOST_NAME, HelperError, helper_exe};

    /// pkexec exits with 126 when the dialog was dismissed and 127 when the
    /// user is not authorized (or cancelled authentication).
    pub(super) fn declined(code: Option<i32>) -> bool {
        matches!(code, Some(126 | 127))
    }

    pub(super) fn launch_once() -> Result<Arc<HelperSession>, HelperError> {
        let exe = helper_exe().ok_or(HelperError::HelperMissing)?;
        let mut child = match Command::new("pkexec")
            .arg(&exe)
            .arg("--device-helper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(HelperError::Unsupported),
            Err(e) => return Err(HelperError::Io(e)),
        };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            reap(child);
            return Err(HelperError::Io(io::Error::other("no pipes to the helper")));
        };
        match HelperSession::start(stdout, stdin, HOST_NAME) {
            Ok(session) => {
                reap(child);
                Ok(session)
            }
            Err(e) => {
                // The pipes are closed now. A dismissed prompt shows up as
                // pkexec's own exit code; give it a moment to exit.
                let deadline = Instant::now() + Duration::from_millis(500);
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            return Err(if declined(status.code()) {
                                HelperError::Declined
                            } else {
                                HelperError::Session(e)
                            });
                        }
                        Ok(None) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        _ => {
                            reap(child);
                            return Err(HelperError::Session(e));
                        }
                    }
                }
            }
        }
    }

    /// Waits for the child on a thread, so it never stays a zombie. The
    /// helper exits when its stdin closes.
    fn reap(mut child: Child) {
        let _ = std::thread::Builder::new()
            .name("device-helper-reaper".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

#[cfg(windows)]
mod win {
    #![allow(unsafe_code)]

    use std::ffi::{OsStr, OsString};
    use std::fs::OpenOptions;
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use disk_atlas_lib::ipc::{Closer, HelperSession};
    use windows_service::service::{ServiceAccess, ServiceState as ScmState};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_sys::Win32::Foundation::{
        ERROR_BROKEN_PIPE, ERROR_CANCELLED, ERROR_IO_PENDING, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile,
        SECURITY_IDENTIFICATION, WriteFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
        GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, GetProcessId,
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW, WaitForMultipleObjects, WaitForSingleObject,
    };

    use super::{HOST_NAME, HelperError, ServiceState, helper_exe, map_exit, pipe_name_from};
    use crate::elevation::run_elevated;

    /// The installed service's pipe (the helper's `pipe::PIPE_NAME`).
    const SERVICE_PIPE: &str = r"\\.\pipe\DiskAtlasHelper";
    /// The service's name (the helper's `service::SERVICE_NAME`).
    const SERVICE_NAME: &str = "DiskAtlasHelper";
    /// FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES | FILE_WRITE_EA.
    /// Not GENERIC_WRITE: the service's pipe denies FILE_CREATE_PIPE_INSTANCE.
    const SERVICE_PIPE_ACCESS: u32 = 0x0012_019b;
    const SERVICE_PIPE_WAIT: Duration = Duration::from_secs(5);
    const CLIENT_WAIT_MS: u32 = 10_000;
    const INSTALL_WAIT_MS: u32 = 60_000;
    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
    const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;
    const BUFFER: u32 = 64 * 1024;

    // ---- the pipe -------------------------------------------------------

    /// One pipe handle opened for overlapped I/O. A synchronous handle
    /// serialises a blocked read against a write from another thread, which
    /// would deadlock the session, so every call here is its own overlapped
    /// request that waits for completion. `&self` calls may overlap.
    pub(super) struct Pipe(OwnedHandle, AtomicBool);

    pub(super) fn new_event() -> io::Result<OwnedHandle> {
        // SAFETY: plain call; null attributes and name; the result is checked.
        let h = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` is a new event handle with no other owner.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }

    fn os_code(e: &io::Error) -> Option<u32> {
        e.raw_os_error().and_then(|c| u32::try_from(c).ok())
    }

    impl Pipe {
        /// Waits for the overlapped request `ov` started with result `started`.
        /// The caller's buffer and `ov` stay alive until this returns, and it
        /// returns only after the request completed (the wait is blocking).
        fn finish(&self, started: i32, ov: *mut OVERLAPPED, read: bool) -> io::Result<usize> {
            let ended = |e: io::Error| match os_code(&e) {
                Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED) if read => Ok(0),
                _ => Err(e),
            };
            if started == 0 {
                let e = io::Error::last_os_error();
                if os_code(&e) != Some(ERROR_IO_PENDING) {
                    return ended(e);
                }
            }
            // `cancel` sets the flag before it cancels. A request started
            // after that cancel ran sees the flag here and cancels itself, so
            // a close that lands between two requests is never lost.
            if self.1.load(Ordering::SeqCst) {
                // SAFETY: the handle is open; `ov` is this handle's request
                // (cancelling one that already completed is a no-op).
                unsafe { CancelIoEx(self.0.as_raw_handle(), ov) };
            }
            let mut n = 0u32;
            // SAFETY: the handle is open for the life of `self`; `ov` is the
            // request this handle started; bWait is TRUE so the request has
            // completed (and no longer touches the buffer) on return.
            let ok = unsafe { GetOverlappedResult(self.0.as_raw_handle(), ov, &mut n, 1) };
            if ok == 0 {
                return ended(io::Error::last_os_error());
            }
            Ok(usize::try_from(n).unwrap_or(usize::MAX))
        }

        pub(super) fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() || self.1.load(Ordering::SeqCst) {
                return Ok(0);
            }
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            let event = new_event()?;
            let mut ov = OVERLAPPED {
                hEvent: event.as_raw_handle(),
                ..OVERLAPPED::default()
            };
            // One raw pointer for the request's life: no reference to `ov`
            // exists while the kernel writes to it.
            let ov: *mut OVERLAPPED = &mut ov;
            // SAFETY: the handle is open; `buf` is writable for `len` bytes and
            // `ov` lives until `finish` has waited for completion.
            let started = unsafe {
                ReadFile(
                    self.0.as_raw_handle(),
                    buf.as_mut_ptr().cast(),
                    len,
                    ptr::null_mut(),
                    ov,
                )
            };
            self.finish(started, ov, true)
        }

        pub(super) fn write(&self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            if self.1.load(Ordering::SeqCst) {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            let event = new_event()?;
            let mut ov = OVERLAPPED {
                hEvent: event.as_raw_handle(),
                ..OVERLAPPED::default()
            };
            let ov: *mut OVERLAPPED = &mut ov;
            // SAFETY: as in `read`; `buf` is readable for `len` bytes.
            let started = unsafe {
                WriteFile(
                    self.0.as_raw_handle(),
                    buf.as_ptr().cast(),
                    len,
                    ptr::null_mut(),
                    ov,
                )
            };
            self.finish(started, ov, false)
        }

        /// Closes the pipe for I/O: cancels every pending request (a blocked
        /// reader wakes with an error), and every later request ends at once,
        /// including one that starts while this runs (see `finish`).
        pub(super) fn cancel(&self) {
            self.1.store(true, Ordering::SeqCst);
            // SAFETY: the handle is open for the life of `self`; null
            // OVERLAPPED cancels all this process's requests on it.
            unsafe { CancelIoEx(self.0.as_raw_handle(), ptr::null()) };
        }
    }

    /// One end of the shared [`Pipe`]. The handle closes when the reader, the
    /// writer and the session's closer have all been dropped, so `cancel`
    /// never meets a closed (or reused) handle.
    struct End(Arc<Pipe>);

    impl Read for End {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for End {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn start_session(pipe: Pipe) -> Result<Arc<HelperSession>, HelperError> {
        let pipe = Arc::new(pipe);
        let for_closer = Arc::clone(&pipe);
        let closer: Closer = Box::new(move || for_closer.cancel());
        Ok(HelperSession::start_with_closer(
            End(Arc::clone(&pipe)),
            End(pipe),
            HOST_NAME,
            Some(closer),
        )?)
    }

    // ---- who is on the other end -----------------------------------------

    fn image_path_of_pid(pid: u32) -> io::Result<String> {
        // SAFETY: plain call; the result is checked for null below.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a new process handle with no other owner.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut buf = vec![0u16; 32_768];
        let mut size = u32::try_from(buf.len()).unwrap_or(0);
        // SAFETY: `process` is a live handle; `buf` holds `size` units.
        let ok = unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut size)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let n = usize::try_from(size).unwrap_or(0).min(buf.len());
        String::from_utf16(buf.get(..n).unwrap_or(&[]))
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "image path is not UTF-16"))
    }

    /// True when two Win32 image paths name the same file: a `\\?\` prefix is
    /// ignored and case is not significant (the helper's `guards::same_image`).
    pub(super) fn same_image(a: &str, b: &str) -> bool {
        fn norm(s: &str) -> String {
            s.strip_prefix(r"\\?\").unwrap_or(s).to_lowercase()
        }
        !a.is_empty() && norm(a) == norm(b)
    }

    fn canonical(path: &Path) -> Option<String> {
        let p = std::fs::canonicalize(path).ok()?;
        Some(p.to_str()?.to_owned())
    }

    /// Requires process `pid` to be running the helper executable `exe`.
    pub(super) fn require_helper(pid: u32, exe: &Path) -> Result<(), HelperError> {
        let image = image_path_of_pid(pid).map_err(|_| HelperError::NotHelper)?;
        match (canonical(Path::new(&image)), canonical(exe)) {
            (Some(got), Some(want)) if same_image(&got, &want) => Ok(()),
            _ => Err(HelperError::NotHelper),
        }
    }

    // ---- the service -------------------------------------------------------

    fn scm_io(e: windows_service::Error) -> HelperError {
        match e {
            windows_service::Error::Winapi(io) => match io.raw_os_error() {
                Some(ERROR_SERVICE_DOES_NOT_EXIST) => HelperError::NotInstalled,
                _ => HelperError::Io(io),
            },
            other => HelperError::Io(io::Error::other(other.to_string())),
        }
    }

    pub(super) fn service_state() -> ServiceState {
        let open = || -> Result<(), windows_service::Error> {
            let manager =
                ServiceManager::local_computer(None::<&OsStr>, ServiceManagerAccess::CONNECT)?;
            manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)?;
            Ok(())
        };
        match open() {
            Ok(()) => ServiceState::Installed,
            Err(e) => {
                if !matches!(scm_io(e), HelperError::NotInstalled) {
                    tracing::warn!("could not ask the service manager about the device helper");
                }
                ServiceState::NotInstalled
            }
        }
    }

    /// Starts the service. Already running is fine.
    fn start_service() -> Result<(), HelperError> {
        let manager = ServiceManager::local_computer(None::<&OsStr>, ServiceManagerAccess::CONNECT)
            .map_err(scm_io)?;
        let service = manager
            .open_service(
                SERVICE_NAME,
                ServiceAccess::START | ServiceAccess::QUERY_STATUS,
            )
            .map_err(scm_io)?;
        match service.start::<&OsStr>(&[]) {
            Ok(()) => Ok(()),
            Err(windows_service::Error::Winapi(e))
                if e.raw_os_error() == Some(ERROR_SERVICE_ALREADY_RUNNING) =>
            {
                Ok(())
            }
            Err(e) => Err(scm_io(e)),
        }
    }

    fn open_service_pipe(name: &str) -> io::Result<Pipe> {
        let file = OpenOptions::new()
            .access_mode(SERVICE_PIPE_ACCESS)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            // Identification level: a squatter on the name cannot impersonate us.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)?;
        Ok(Pipe(OwnedHandle::from(file), AtomicBool::new(false)))
    }

    pub(super) fn connect_service() -> Result<Arc<HelperSession>, HelperError> {
        let exe = helper_exe().ok_or(HelperError::HelperMissing)?;
        connect_at(SERVICE_PIPE, &exe)
    }

    /// Opens the service pipe `name` and starts a session, but only when the
    /// process serving it runs `exe`. Split out so a test can serve a squatter.
    pub(super) fn connect_at(name: &str, exe: &Path) -> Result<Arc<HelperSession>, HelperError> {
        let deadline = Instant::now() + SERVICE_PIPE_WAIT;
        let mut started = false;
        let pipe = loop {
            match open_service_pipe(name) {
                Ok(p) => break p,
                Err(e) => {
                    let code = os_code(&e);
                    // 2: not there yet. Busy: every instance is taken for the moment.
                    let missing = code == Some(2);
                    if !missing && code != Some(ERROR_PIPE_BUSY) {
                        return Err(HelperError::Io(e));
                    }
                    if missing && !started {
                        start_service()?;
                        started = true;
                    }
                    if Instant::now() >= deadline {
                        return Err(HelperError::Timeout);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        // A squatter can hold the name before the service starts: check the
        // server before sending anything.
        let mut pid = 0u32;
        // SAFETY: the pipe handle is open; `pid` is a live u32.
        if unsafe { GetNamedPipeServerProcessId(pipe.0.as_raw_handle(), &mut pid) } == 0 {
            return Err(HelperError::Io(io::Error::last_os_error()));
        }
        require_helper(pid, exe)?;
        start_session(pipe)
    }

    /// Whether the service reports `Running` (for tests and the UI to ask).
    #[allow(dead_code)]
    pub(super) fn service_running() -> bool {
        let query = || -> Result<bool, windows_service::Error> {
            let manager =
                ServiceManager::local_computer(None::<&OsStr>, ServiceManagerAccess::CONNECT)?;
            let service = manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)?;
            Ok(service.query_status()?.current_state == ScmState::Running)
        };
        query().unwrap_or(false)
    }

    // ---- allow once --------------------------------------------------------

    /// A security descriptor from SDDL, freed on drop.
    struct Descriptor(PSECURITY_DESCRIPTOR);

    impl Descriptor {
        fn from_sddl(sddl: &str) -> io::Result<Self> {
            let w: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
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

    /// The current user's SID as text (`S-1-5-21-...`).
    pub(super) fn current_user_sid() -> io::Result<String> {
        let mut raw = ptr::null_mut();
        // SAFETY: GetCurrentProcess is a pseudo-handle; `raw` is a live HANDLE.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a new token handle with no other owner.
        let token = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut needed = 0u32;
        // SAFETY: a zero-length query only reports the size needed.
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        let bytes = usize::try_from(needed).unwrap_or(0);
        if bytes < size_of::<TOKEN_USER>() || bytes > 64 * 1024 {
            return Err(io::Error::other("unexpected token user size"));
        }
        // u64 elements: TOKEN_USER needs pointer alignment.
        let mut buf = vec![0u64; bytes.div_ceil(8)];
        let mut got = 0u32;
        // SAFETY: `buf` is writable for at least `needed` bytes and aligned.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut got,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call filled `buf` with a TOKEN_USER whose SID pointer
        // points into the same buffer, which is alive and aligned here.
        let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let mut text: *mut u16 = ptr::null_mut();
        // SAFETY: `sid` is a valid SID inside `buf`; `text` receives a
        // LocalAlloc'd NUL-terminated string.
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `text` is NUL-terminated; the scan stops at the NUL, and is
        // capped so a missing one cannot run on (a SID string is < 200 units).
        let units = unsafe {
            let mut n = 0usize;
            while n < 512 && *text.add(n) != 0 {
                n += 1;
            }
            std::slice::from_raw_parts(text, n)
        };
        let result = String::from_utf16(units)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "SID is not UTF-16"));
        // SAFETY: `text` came from ConvertSidToStringSidW and is freed once;
        // `units` is not used after this.
        unsafe { LocalFree(text as HLOCAL) };
        result
    }

    pub(super) fn random_pipe_name() -> io::Result<String> {
        let mut bytes = [0u8; 16];
        // SAFETY: null algorithm with the system-preferred RNG flag; the
        // buffer is writable for the 16 bytes asked for.
        let status = unsafe {
            BCryptGenRandom(
                ptr::null_mut(),
                bytes.as_mut_ptr(),
                16,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status != 0 {
            return Err(io::Error::other("the system random source failed"));
        }
        Ok(pipe_name_from(&bytes))
    }

    /// The per-launch pipe's access list: this user and the administrators
    /// (an administrator account entered at the prompt runs the helper).
    pub(super) fn launch_sddl(user_sid: &str) -> String {
        format!("D:P(A;;GA;;;{user_sid})(A;;GA;;;BA)")
    }

    pub(super) fn create_launch_pipe(name: &str, sddl: &str) -> io::Result<Pipe> {
        let sd = Descriptor::from_sddl(sddl)?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated; `sa` and the descriptor it points
        // to outlive the call.
        let h = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                BUFFER,
                BUFFER,
                0,
                &sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` is a new valid handle with no other owner.
        let handle = unsafe { OwnedHandle::from_raw_handle(h) };
        Ok(Pipe(handle, AtomicBool::new(false)))
    }

    fn exit_code(process: &OwnedHandle) -> Option<u32> {
        let mut code = 0u32;
        // SAFETY: the process handle is open; `code` is a live u32.
        (unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } != 0).then_some(code)
    }

    /// Waits for a client on the server pipe: at most `CLIENT_WAIT_MS`, and
    /// not past the helper process exiting.
    pub(super) fn wait_for_client(pipe: &Pipe, process: &OwnedHandle) -> Result<(), HelperError> {
        let event = new_event()?;
        let mut ov = OVERLAPPED {
            hEvent: event.as_raw_handle(),
            ..OVERLAPPED::default()
        };
        let ov: *mut OVERLAPPED = &mut ov;
        // SAFETY: the pipe is an open server handle; `ov` lives until the
        // request has completed (waited for below on every path).
        let ok = unsafe { ConnectNamedPipe(pipe.0.as_raw_handle(), ov) };
        if ok != 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        match os_code(&err) {
            Some(ERROR_PIPE_CONNECTED) => return Ok(()),
            Some(ERROR_IO_PENDING) => {}
            _ => return Err(HelperError::Io(err)),
        }
        let handles = [event.as_raw_handle(), process.as_raw_handle()];
        // SAFETY: two open handles in a live array.
        let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, CLIENT_WAIT_MS) };
        if woke == WAIT_OBJECT_0 {
            let mut n = 0u32;
            // SAFETY: the request signalled completion; no wait needed.
            let done = unsafe { GetOverlappedResult(pipe.0.as_raw_handle(), ov, &mut n, 0) };
            return if done != 0 {
                Ok(())
            } else {
                Err(HelperError::Io(io::Error::last_os_error()))
            };
        }
        // Timeout or the helper exited: cancel, and wait until the request no
        // longer references `ov` before it goes out of scope.
        let mut n = 0u32;
        // SAFETY: the handle and `ov` are the pending request's; the blocking
        // GetOverlappedResult returns only once the cancel has completed.
        unsafe {
            CancelIoEx(pipe.0.as_raw_handle(), ov);
            GetOverlappedResult(pipe.0.as_raw_handle(), ov, &mut n, 1);
        }
        if woke == WAIT_OBJECT_0 + 1 {
            Err(exit_code(process).map_or(HelperError::Timeout, HelperError::Helper))
        } else {
            debug_assert!(woke == WAIT_TIMEOUT || woke != WAIT_OBJECT_0);
            Err(HelperError::Timeout)
        }
    }

    pub(super) fn declined_or_io(e: io::Error) -> HelperError {
        if os_code(&e) == Some(ERROR_CANCELLED) {
            HelperError::Declined
        } else {
            HelperError::Io(e)
        }
    }

    pub(super) fn launch_once() -> Result<Arc<HelperSession>, HelperError> {
        let exe = helper_exe().ok_or(HelperError::HelperMissing)?;
        let name = random_pipe_name()?;
        let pipe = create_launch_pipe(&name, &launch_sddl(&current_user_sid()?))?;
        // SAFETY: plain call, no arguments.
        let own_pid = unsafe { GetCurrentProcessId() };
        let args: Vec<OsString> = vec![
            "--device-helper".into(),
            "--pipe".into(),
            name.into(),
            "--parent".into(),
            own_pid.to_string().into(),
        ];
        let process = run_elevated(exe.as_os_str(), &args).map_err(declined_or_io)?;
        wait_for_client(&pipe, &process)?;
        let mut client = 0u32;
        // SAFETY: the pipe is an open, connected server handle.
        if unsafe { GetNamedPipeClientProcessId(pipe.0.as_raw_handle(), &mut client) } == 0 {
            return Err(HelperError::Io(io::Error::last_os_error()));
        }
        // SAFETY: the process handle is open.
        let launched = unsafe { GetProcessId(process.as_raw_handle()) };
        if launched == 0 || client != launched {
            return Err(HelperError::NotHelper);
        }
        require_helper(client, &exe)?;
        start_session(pipe)
    }

    // ---- install / uninstall -----------------------------------------------

    fn run_helper_elevated(args: &[&str]) -> Result<(), HelperError> {
        let exe = helper_exe().ok_or(HelperError::HelperMissing)?;
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let process = run_elevated(exe.as_os_str(), &args).map_err(declined_or_io)?;
        // SAFETY: the process handle is open.
        let woke = unsafe { WaitForSingleObject(process.as_raw_handle(), INSTALL_WAIT_MS) };
        if woke != WAIT_OBJECT_0 {
            return Err(HelperError::Timeout);
        }
        match exit_code(&process) {
            Some(code) => map_exit(code),
            None => Err(HelperError::Io(io::Error::last_os_error())),
        }
    }

    pub(super) fn install() -> Result<(), HelperError> {
        let sid = current_user_sid()?;
        run_helper_elevated(&["--install", "--user", &sid])
    }

    pub(super) fn uninstall() -> Result<(), HelperError> {
        run_helper_elevated(&["--uninstall"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helper's `guards::valid_pipe_name` rule, copied (the helper crate
    /// is not a dependency of the app).
    fn valid_pipe_name(name: &str) -> bool {
        match name.strip_prefix(r"\\.\pipe\disk-atlas-") {
            Some(hex) => {
                hex.len() == 32
                    && hex
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }
            None => false,
        }
    }

    #[test]
    fn pipe_names_pass_the_helpers_rule() {
        assert!(valid_pipe_name(&pipe_name_from(&[0; 16])));
        assert!(valid_pipe_name(&pipe_name_from(&[0xff; 16])));
        let name = pipe_name_from(&[0x0a, 0xbc, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
        assert_eq!(
            name,
            r"\\.\pipe\disk-atlas-0abc0102030405060708090a0b0c0d0e"
        );
        assert!(valid_pipe_name(&name));
    }

    #[test]
    fn exit_codes_map_to_errors() {
        assert!(map_exit(0).is_ok());
        assert!(matches!(map_exit(3), Err(HelperError::FolderNotAdminOnly)));
        assert!(matches!(map_exit(4), Err(HelperError::AppMissing)));
        assert!(matches!(map_exit(6), Err(HelperError::Helper(6))));
        assert!(matches!(map_exit(u32::MAX), Err(HelperError::Helper(_))));
    }

    #[test]
    fn pkexec_dismissal_codes_are_declined() {
        assert!(pkexec::declined(Some(126)));
        assert!(pkexec::declined(Some(127)));
        assert!(!pkexec::declined(Some(1)));
        assert!(!pkexec::declined(None));
    }

    /// A pipe served by anything but the helper image is refused before a byte
    /// is sent: here the test process squats the name, as malware could before
    /// the service starts.
    #[cfg(windows)]
    #[test]
    fn squatted_service_pipe_is_refused() {
        let name = win::random_pipe_name().unwrap();
        let sid = win::current_user_sid().unwrap();
        let _squatter = win::create_launch_pipe(&name, &win::launch_sddl(&sid)).unwrap();
        // The expected image is a real executable, just not the one serving.
        let helper = std::path::Path::new(r"C:\Windows\System32\cmd.exe");
        assert!(matches!(
            win::connect_at(&name, helper),
            Err(HelperError::NotHelper)
        ));
        // The same check accepts the process that really serves the pipe.
        let me = std::env::current_exe().unwrap();
        assert!(win::require_helper(std::process::id(), &me).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn a_dismissed_prompt_is_declined() {
        let cancelled = std::io::Error::from_raw_os_error(1223); // ERROR_CANCELLED
        assert!(matches!(
            win::declined_or_io(cancelled),
            HelperError::Declined
        ));
        let denied = std::io::Error::from_raw_os_error(5);
        assert!(matches!(win::declined_or_io(denied), HelperError::Io(_)));
    }

    #[cfg(windows)]
    #[test]
    fn image_paths_compare_like_the_helper() {
        assert!(win::same_image(r"\\?\C:\A\Helper.exe", r"c:\a\helper.EXE"));
        assert!(!win::same_image("", ""));
        assert!(!win::same_image(r"C:\a\x.exe", r"C:\a\y.exe"));
    }

    /// A blocked read must not stop a write on the same pipe (a synchronous
    /// handle would), and `cancel` must wake the blocked read.
    #[cfg(windows)]
    #[test]
    fn overlapped_pipe_reads_and_writes_at_once() {
        use std::io::{Read, Write};
        use std::sync::Arc;
        let name = win::random_pipe_name().unwrap();
        let sid = win::current_user_sid().unwrap();
        let server = Arc::new(win::create_launch_pipe(&name, &win::launch_sddl(&sid)).unwrap());
        let mut client = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        // Never signalled: stands in for the helper process.
        let never = win::new_event().unwrap();
        win::wait_for_client(&server, &never).unwrap();

        let reader = Arc::clone(&server);
        let blocked = std::thread::spawn(move || {
            let mut b = [0u8; 4];
            let first = reader.read(&mut b).map(|n| (n, b));
            let second = reader.read(&mut b);
            (first, second)
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        // The reader is blocked now; this write must still go through.
        assert_eq!(server.write(b"ping").unwrap(), 4);
        let mut got = [0u8; 4];
        client.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        client.write_all(b"pong").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        server.cancel();
        let (first, second) = blocked.join().unwrap();
        assert_eq!(first.unwrap(), (4, *b"pong"));
        // Cancelled while pending (an error) or before it started (end of stream).
        assert!(!matches!(second, Ok(n) if n > 0));
        // A request after the close must not block, even with data waiting.
        client.write_all(b"late").unwrap();
        let mut b = [0u8; 4];
        assert_eq!(server.read(&mut b).unwrap(), 0);
        assert!(server.write(b"x").is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "asks the service manager; run by hand"]
    fn service_state_answers() {
        let state = service_state();
        assert_ne!(state, ServiceState::Unsupported);
    }
}
