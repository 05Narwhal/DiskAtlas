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
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::service::SERVICE_NAME;

const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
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

/// Creates the service, or updates an existing one to the same settings.
/// Idempotent. Does not start it (it starts at the next boot or with `sc start`).
pub fn install() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("own path: {e}"))?;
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
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::QUERY_STATUS;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => {
            scm("update service", service.change_config(&info))?;
            service
        }
        Err(e) if is_missing(&e) => scm("create service", manager.create_service(&info, access))?,
        Err(e) => return Err(scm::<()>("open service", Err(e)).unwrap_err()),
    };
    scm("set description", service.set_description(DESCRIPTION))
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
        let mut stopped = false;
        for _ in 0..50 {
            if scm("query service", service.query_status())?.current_state == ServiceState::Stopped
            {
                stopped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if !stopped {
            return Err("the service did not stop within 10 seconds".into());
        }
    }
    match service.delete() {
        Ok(()) => Ok(()),
        Err(e) if is_missing(&e) => Ok(()),
        Err(e) => Err(scm::<()>("delete service", Err(e)).unwrap_err()),
    }
}
