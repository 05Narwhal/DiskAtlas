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

//! The service entry (`--service --user <SID>`): the Service Control Manager
//! dispatcher around the pipe server. No console output.

use std::ffi::OsString;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::guards;
use crate::pipe::{self, Control, StopReason};

/// The service's name in the Service Control Manager.
pub const SERVICE_NAME: &str = "DiskAtlasHelper";

/// Service-specific exit codes the SCM shows when the service stops itself.
const EXIT_FOLDER_GUARD: u32 = 1;
const EXIT_BAD_SID: u32 = 2;
const EXIT_PIPE: u32 = 3;

static USER_SID: OnceLock<String> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

/// Hands the process to the service dispatcher; returns when the service
/// has stopped.
pub fn run(user_sid: String) -> Result<(), windows_service::Error> {
    let _ = USER_SID.set(user_sid);
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
}

fn service_main(_arguments: Vec<OsString>) {
    // Nowhere to report to: the exit code in the final status says how it went.
    let _ = run_service();
}

fn status(state: ServiceState, exit: ServiceExitCode, hint: Duration) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP
        } else {
            ServiceControlAccept::empty()
        },
        exit_code: exit,
        checkpoint: 0,
        wait_hint: hint,
        process_id: None,
    }
}

fn run_service() -> windows_service::Result<()> {
    let control = Control::new();
    let handler_control = Arc::clone(&control);
    let handle = service_control_handler::register(SERVICE_NAME, move |event| match event {
        ServiceControl::Stop => {
            handler_control.stop();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    handle.set_service_status(status(
        ServiceState::StartPending,
        ServiceExitCode::Win32(0),
        Duration::from_secs(10),
    ))?;
    let stopped = |code: ServiceExitCode| {
        handle.set_service_status(status(ServiceState::Stopped, code, Duration::ZERO))
    };

    // The guards run again at every start: the folder may have changed since
    // the install.
    let Ok(exe) = std::env::current_exe() else {
        return stopped(ServiceExitCode::ServiceSpecific(EXIT_FOLDER_GUARD));
    };
    if guards::folder_is_admin_only(&exe).is_err() {
        return stopped(ServiceExitCode::ServiceSpecific(EXIT_FOLDER_GUARD));
    }
    let (Some(sid), Some(app)) = (
        USER_SID.get().and_then(|s| guards::canonical_sid(s)),
        guards::app_exe_next_to(&exe),
    ) else {
        return stopped(ServiceExitCode::ServiceSpecific(EXIT_BAD_SID));
    };

    handle.set_service_status(status(
        ServiceState::Running,
        ServiceExitCode::Win32(0),
        Duration::ZERO,
    ))?;
    let code = match pipe::run(&control, &sid, &app) {
        StopReason::Failed(_) => ServiceExitCode::ServiceSpecific(EXIT_PIPE),
        StopReason::Idle | StopReason::NoClient | StopReason::Requested => {
            ServiceExitCode::Win32(0)
        }
    };
    stopped(code)
}
