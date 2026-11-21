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

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::service::SERVICE_NAME;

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
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::QUERY_STATUS | ServiceAccess::START;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => {
            scm("update service", service.change_config(&info))?;
            service
        }
        Err(e) if is_missing(&e) => scm("create service", manager.create_service(&info, access))?,
        Err(e) => return Err(scm::<()>("open service", Err(e)).unwrap_err()),
    };
    scm("set description", service.set_description(DESCRIPTION))?;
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

/// Stops (bounded wait) and deletes the service. Idempotent.
pub fn uninstall() -> Result<(), String> {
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
