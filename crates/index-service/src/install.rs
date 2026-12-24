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

//! `install` and `uninstall`: register or remove the auto-start service.
//! Run elevated.
//!
//! The service has to be LocalSystem, the only account that can open a volume
//! without being made an administrator by hand, so `install` takes away what
//! it does not need: a write-restricted token (service SID type
//! `Restricted`: it can write only where the service's own SID, `Everyone` or
//! the write-restricted SID is granted), two privileges ([`PRIVILEGES`]) and
//! a log folder of its own that users cannot write to.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceSidType, ServiceStartType,
    ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_sys::Win32::Foundation::{HLOCAL, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, SetKernelObjectSecurity,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING, READ_CONTROL,
    WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::Services::{
    ChangeServiceConfig2W, CloseServiceHandle, OpenSCManagerW, OpenServiceW, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
    SERVICE_REQUIRED_PRIVILEGES_INFOW,
};

use crate::logfile::log_path;
use crate::pipe::SERVICE_SID;
use crate::service::SERVICE_NAME;

/// All the service's token keeps: traverse checking is bypassed as for any
/// user, and folder permissions can be read where SYSTEM is not granted.
pub const PRIVILEGES: [&str; 2] = ["SeChangeNotifyPrivilege", "SeBackupPrivilege"];

const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;
/// Polls while waiting for a state change: 40 steps of 250 ms, 10 seconds.
const WAIT_STEPS: u32 = 40;
const WAIT_STEP: Duration = Duration::from_millis(250);
const DISPLAY_NAME: &str = "Disk Atlas index service";
const DESCRIPTION: &str = "Keeps a read-only index of the NTFS drives from their change journals so Disk Atlas can search them at once. Disk Atlas asks it over a local pipe; it never writes to a disk.";

fn is_missing(e: &windows_service::Error) -> bool {
    matches!(e, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST))
}

fn scm<T>(what: &str, r: windows_service::Result<T>) -> Result<T, String> {
    r.map_err(|e| match e {
        windows_service::Error::Winapi(io) => format!("{what}: {io}"),
        other => format!("{what}: {other}"),
    })
}

fn is_already_running(e: &windows_service::Error) -> bool {
    matches!(e, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(ERROR_SERVICE_ALREADY_RUNNING))
}

#[allow(clippy::print_stderr)]
fn say(msg: &str) {
    eprintln!("disk-atlas-index: {msg}");
}

/// Component-wise, case-insensitive: is `exe` inside one of `roots`? Both sides should be
/// canonical. The roots themselves do not count (an exe is never a folder).
fn is_under_any(exe: &Path, roots: &[PathBuf]) -> bool {
    fn key(c: Component<'_>) -> String {
        c.as_os_str().to_string_lossy().to_lowercase()
    }
    let exe: Vec<String> = exe.components().map(key).collect();
    roots.iter().any(|root| {
        let root: Vec<String> = root.components().map(key).collect();
        !root.is_empty() && exe.len() > root.len() && exe[..root.len()] == root[..]
    })
}

/// The folders only an administrator can write to that the exe may live in.
fn admin_roots() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .collect()
}

/// The service runs as LocalSystem, so an exe a user can replace is a privilege escalation.
fn check_exe_location(exe: &Path) -> Result<(), String> {
    let canonical = std::fs::canonicalize(exe).map_err(|e| format!("own path: {e}"))?;
    if is_under_any(&canonical, &admin_roots()) {
        Ok(())
    } else {
        Err(format!(
            "refusing to install: {} is not under Program Files, so a non-administrator may be able to replace it, \
             and the service runs as LocalSystem. Move the program to Program Files, or pass --allow-any-path \
             (development only).",
            exe.display()
        ))
    }
}

/// Polls up to 10 seconds for the service to reach `want`.
fn wait_for(
    service: &windows_service::service::Service,
    want: ServiceState,
) -> Result<bool, String> {
    for _ in 0..WAIT_STEPS {
        if scm("query service", service.query_status())?.current_state == want {
            return Ok(true);
        }
        std::thread::sleep(WAIT_STEP);
    }
    Ok(scm("query service", service.query_status())?.current_state == want)
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// A service manager handle, closed on drop.
struct Scm(SC_HANDLE);

impl Scm {
    #[allow(unsafe_code)]
    fn new(h: SC_HANDLE) -> io::Result<Self> {
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(h))
    }
}

impl Drop for Scm {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful open and is closed once.
        unsafe { CloseServiceHandle(self.0) };
    }
}

/// Takes every other privilege out of the service's token.
#[allow(unsafe_code)]
fn require_privileges() -> io::Result<()> {
    // SAFETY: null machine and database names mean this machine's active one.
    let manager = Scm::new(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) })?;
    let name = wide(SERVICE_NAME.as_ref());
    // SAFETY: `manager` is open and `name` is NUL-terminated.
    let service =
        Scm::new(unsafe { OpenServiceW(manager.0, name.as_ptr(), SERVICE_CHANGE_CONFIG) })?;
    // A list of NUL-terminated names ending in an empty one.
    let mut list: Vec<u16> = PRIVILEGES
        .iter()
        .flat_map(|p| p.encode_utf16().chain(std::iter::once(0)))
        .chain(std::iter::once(0))
        .collect();
    let info = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: list.as_mut_ptr(),
    };
    // SAFETY: `info` and the list it points at outlive the call.
    let ok = unsafe {
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            std::ptr::from_ref(&info).cast(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Owner Administrators; SYSTEM and Administrators everything, the service may
/// write, users may read. Nothing is inherited from above.
fn folder_sddl() -> String {
    format!(
        "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;{SERVICE_SID})(A;OICI;0x1200a9;;;BU)"
    )
}

/// Creates `dir` if needed and gives it [`folder_sddl`]. `%ProgramData%` lets
/// any user create a folder, so one that is there already may be a user's: a
/// link is refused, and the check and the change are on the same handle.
#[allow(unsafe_code)]
fn secure_folder(dir: &Path) -> io::Result<()> {
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let path = wide(dir.as_os_str());
    // SAFETY: `path` is NUL-terminated; null attributes and template are allowed.
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            READ_CONTROL | WRITE_DAC | WRITE_OWNER,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `h` is a fresh valid handle that nothing else owns.
    let folder = unsafe { OwnedHandle::from_raw_handle(h) };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `folder` is open and `info` is a local of the size written.
    if unsafe { GetFileInformationByHandle(folder.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
    {
        return Err(io::Error::other("it is a link or not a folder"));
    }
    let sddl = wide(folder_sddl().as_ref());
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `sddl` is NUL-terminated; `sd` receives a LocalAlloc'd descriptor.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `folder` has WRITE_DAC and WRITE_OWNER; `sd` is a valid descriptor.
    let ok = unsafe {
        SetKernelObjectSecurity(
            folder.as_raw_handle(),
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            sd,
        )
    };
    let result = if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    // SAFETY: allocated by the conversion above, freed once.
    unsafe { LocalFree(sd as HLOCAL) };
    result
}

/// The service's log folder and the one above it, and no log left from
/// before: an old file keeps its old permissions, which the service's token
/// may not write through.
fn prepare_log_folder() -> Result<(), String> {
    let log = log_path();
    let logs = log.parent().ok_or("the log has no folder")?;
    let top = logs.parent().ok_or("the log folder has no parent")?;
    for dir in [top, logs] {
        secure_folder(dir).map_err(|e| format!("could not secure {}: {e}", dir.display()))?;
    }
    for name in ["index-service.log", "index-service.log.old"] {
        match std::fs::remove_file(logs.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("could not remove the old {name}: {e}")),
        }
    }
    Ok(())
}

/// Creates the service, or updates an existing one to the same settings, then starts it and
/// waits up to 10 seconds for Running (reported, not an error, if it does not get there).
/// Idempotent. Refuses an exe outside Program Files unless `allow_any_path`.
pub fn install(allow_any_path: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("own path: {e}"))?;
    if allow_any_path {
        say(
            "warning: --allow-any-path: the service runs as LocalSystem from a folder that may be user-writable; development only",
        );
    } else {
        check_exe_location(&exe)?;
    }
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec!["run".into()],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let manager = scm(
        "service manager",
        ServiceManager::local_computer(
            None::<&str>,
            ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
        ),
    )?;
    let access = ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => {
            // A running one keeps its old program and token until it restarts.
            if scm("query service", service.query_status())?.current_state != ServiceState::Stopped
            {
                let _ = service.stop();
                if !wait_for(&service, ServiceState::Stopped)? {
                    return Err("the running service did not stop within 10 seconds".into());
                }
            }
            scm("update service", service.change_config(&info))?;
            service
        }
        Err(e) if is_missing(&e) => scm("create service", manager.create_service(&info, access))?,
        Err(e) => return Err(scm::<()>("open service", Err(e)).unwrap_err()),
    };
    scm("set description", service.set_description(DESCRIPTION))?;
    scm(
        "restrict the service's token",
        service.set_config_service_sid_info(ServiceSidType::Restricted),
    )?;
    require_privileges().map_err(|e| format!("limit the service's privileges: {e}"))?;
    prepare_log_folder()?;
    match service.start::<&str>(&[]) {
        Ok(()) => {}
        Err(e) if is_already_running(&e) => {}
        Err(e) => {
            say(&format!("installed, but it could not be started: {e}"));
            return Ok(());
        }
    }
    if wait_for(&service, ServiceState::Running)? {
        say("installed and running");
    } else {
        say(
            r"installed, but it did not reach Running within 10 seconds (see the log in %ProgramData%\DiskAtlas\logs)",
        );
    }
    Ok(())
}

/// Removes the two logs the service writes and then its folders, if nothing else is in them.
/// A link is left alone: `%ProgramData%` lets any user make folders.
fn remove_log_folder(log: &Path) {
    let Some(logs) = log.parent() else {
        return;
    };
    let Some(top) = logs.parent() else {
        return;
    };
    let real = |dir: &Path| std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir());
    if !real(top) || !real(logs) {
        return;
    }
    for name in ["index-service.log", "index-service.log.old"] {
        // The stopped service may hold its log for a moment longer.
        for _ in 0..WAIT_STEPS {
            match std::fs::remove_file(logs.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(WAIT_STEP),
                _ => break,
            }
        }
    }
    // `remove_dir` removes only an empty folder.
    let _ = std::fs::remove_dir(logs);
    let _ = std::fs::remove_dir(top);
}

/// Stops (bounded wait) and deletes the service and its logs. Idempotent.
pub fn uninstall() -> Result<(), String> {
    remove_service()?;
    remove_log_folder(&log_path());
    Ok(())
}

fn remove_service() -> Result<(), String> {
    let manager = scm(
        "service manager",
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT),
    )?;
    let service = match manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
    ) {
        Ok(s) => s,
        Err(e) if is_missing(&e) => return Ok(()),
        Err(e) => return Err(scm::<()>("open service", Err(e)).unwrap_err()),
    };
    if scm("query service", service.query_status())?.current_state != ServiceState::Stopped {
        // It may already be stopping; the wait below decides.
        let _ = service.stop();
        if !wait_for(&service, ServiceState::Stopped)? {
            return Err("the service did not stop within 10 seconds".into());
        }
    }
    match service.delete() {
        Ok(()) => Ok(()),
        Err(e) if is_missing(&e) => Ok(()),
        Err(e) => Err(scm::<()>("delete service", Err(e)).unwrap_err()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_logs_leaves_what_the_service_did_not_write() {
        let base = std::env::temp_dir().join(format!("da-logs-{}", std::process::id()));
        let logs = base.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let log = logs.join("index-service.log");
        std::fs::write(&log, "a").unwrap();
        std::fs::write(logs.join("index-service.log.old"), "b").unwrap();
        std::fs::write(logs.join("keep.txt"), "c").unwrap();
        remove_log_folder(&log);
        assert!(!log.exists() && !logs.join("index-service.log.old").exists());
        assert!(logs.join("keep.txt").exists(), "another file stays");
        std::fs::remove_file(logs.join("keep.txt")).unwrap();
        remove_log_folder(&log);
        assert!(!base.exists(), "the empty folders go");
    }

    #[test]
    fn the_service_sid_is_the_one_windows_derives_from_the_name() {
        let shown = std::process::Command::new("sc.exe")
            .args(["showsid", SERVICE_NAME])
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&shown.stdout);
        assert!(shown.contains(SERVICE_SID), "{shown}");
        assert!(crate::pipe::PIPE_SDDL.contains(SERVICE_SID));
        assert!(folder_sddl().contains(SERVICE_SID));
    }

    #[test]
    fn program_files_is_accepted_and_a_user_folder_refused_ignoring_case() {
        let roots = vec![PathBuf::from(r"\?\C:\Program Files")];
        assert!(is_under_any(
            Path::new(r"\?\C:\PROGRAM FILES\DiskAtlas\disk-atlas-index.exe"),
            &roots
        ));
        assert!(!is_under_any(
            Path::new(r"\?\C:\Users\me\Downloads\disk-atlas-index.exe"),
            &roots
        ));
        // A sibling with the same prefix is not inside it, and neither is the root itself.
        assert!(!is_under_any(
            Path::new(r"\?\C:\Program Files Evil\x.exe"),
            &roots
        ));
        assert!(!is_under_any(Path::new(r"\?\C:\Program Files"), &roots));
        assert!(!is_under_any(Path::new(r"\?\C:\x.exe"), &[]));
    }
}
