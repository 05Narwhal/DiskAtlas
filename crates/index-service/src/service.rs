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

//! `run` (the Service Control Manager dispatcher) and `console` (the same
//! loop in the foreground until Ctrl+C).
#![allow(unsafe_code)]

use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

use crate::engine::{Engine, log};
use crate::pipe;
use crate::state::Service;

/// The service's name in the Service Control Manager.
pub const SERVICE_NAME: &str = "DiskAtlasIndex";

/// Longest the workers get to wind down on Stop.
const STOP_BOUND: Duration = Duration::from_secs(5);
/// Service-specific exit code: the pipe could not be created.
const EXIT_PIPE: u32 = 1;

define_windows_service!(ffi_service_main, service_main);

/// Hands the process to the service dispatcher; returns when the service has stopped.
pub fn run() -> Result<(), String> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .map_err(|e| format!("the service dispatcher could not start (not run by the SCM?): {e}"))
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

/// Pipe first (a squatter on the name is an error), then the workers.
fn start(stop: &Arc<AtomicBool>) -> Result<Engine, String> {
    // Without it, a folder that grants SYSTEM nothing stays hidden.
    if let Err(e) = crate::winacl::enable_privilege("SeBackupPrivilege") {
        log(&format!("SeBackupPrivilege could not be enabled: {e}"));
    }
    let service = Arc::new(Service::new());
    pipe::start(&service, stop).map_err(|e| format!("could not create the pipe: {e}"))?;
    Ok(Engine::start(&service, stop))
}

fn run_service() -> windows_service::Result<()> {
    // A log that cannot be opened must not stop the service.
    let _ = crate::logfile::init();
    log("service starting");
    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = Arc::clone(&stop);
    let handle = service_control_handler::register(SERVICE_NAME, move |event| match event {
        ServiceControl::Stop => {
            handler_stop.store(true, Ordering::SeqCst);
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
    let engine = match start(&stop) {
        Ok(e) => e,
        Err(why) => {
            log(&format!("could not start: {why}"));
            return handle.set_service_status(status(
                ServiceState::Stopped,
                ServiceExitCode::ServiceSpecific(EXIT_PIPE),
                Duration::ZERO,
            ));
        }
    };
    handle.set_service_status(status(
        ServiceState::Running,
        ServiceExitCode::Win32(0),
        Duration::ZERO,
    ))?;
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    handle.set_service_status(status(
        ServiceState::StopPending,
        ServiceExitCode::Win32(0),
        STOP_BOUND + Duration::from_secs(2),
    ))?;
    engine.stop_and_join(STOP_BOUND);
    handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceExitCode::Win32(0),
        Duration::ZERO,
    ))
}

static CONSOLE_STOP: AtomicBool = AtomicBool::new(false);

extern "system" fn ctrl_handler(_ctrl_type: u32) -> i32 {
    CONSOLE_STOP.store(true, Ordering::SeqCst);
    1
}

/// Runs in the foreground until Ctrl+C. Needs the same rights as the service.
pub fn console() -> Result<(), String> {
    // SAFETY: `ctrl_handler` is a valid handler routine for the life of the
    // process and only stores to an atomic.
    if unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), 1) } == 0 {
        return Err(format!(
            "could not install the Ctrl+C handler: {}",
            std::io::Error::last_os_error()
        ));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let engine = start(&stop)?;
    log("running, Ctrl+C to stop");
    while !CONSOLE_STOP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    engine.stop_and_join(STOP_BOUND);
    Ok(())
}
