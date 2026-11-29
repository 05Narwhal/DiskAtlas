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

//! `--install --user <SID>` and `--uninstall`: register or remove the
//! demand-start service. Run elevated, once, by the app.
#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
use windows_sys::Win32::System::Services::{
    ChangeServiceConfig2W, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
    SERVICE_REQUIRED_PRIVILEGES_INFOW, SetServiceObjectSecurity,
};

use crate::Exit;
use crate::guards;
use crate::pipe::Descriptor;
use crate::service::SERVICE_NAME;

const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const DESCRIPTION: &str = "Gives Disk Atlas read access to disks, and write access to Apple disks, and to NTFS, BitLocker and APFS volumes Windows has not mounted, that you enable writing for. Starts when Disk Atlas asks and stops when it closes.";

/// The service's own access list: SYSTEM and Administrators full, interactive
/// and service logons may query, and the installing user may start it (and
/// read its status), nothing more.
fn service_sddl(user_sid: &str) -> String {
    format!(
        "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)(A;;LCRP;;;{user_sid})"
    )
}

fn scm<T>(r: windows_service::Result<T>) -> Result<T, Exit> {
    r.map_err(|_| Exit::ScmFailure)
}

fn is_missing(e: &windows_service::Error) -> bool {
    matches!(e, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST))
}

/// Creates or updates the service. Idempotent.
pub fn install(user_sid: &str, helper_exe: &Path) -> Result<(), Exit> {
    let sid = guards::canonical_sid(user_sid).ok_or(Exit::BadSid)?;
    let app = guards::app_exe_next_to(helper_exe).ok_or(Exit::AppMissing)?;
    if !app.is_file() {
        return Err(Exit::AppMissing);
    }
    guards::folder_is_admin_only(helper_exe).map_err(|_| Exit::FolderNotAdminOnly)?;
    let exe = guards::canonical_string(helper_exe).ok_or(Exit::ScmFailure)?;

    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from("Disk Atlas disk access"),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::OnDemand,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe.into(),
        // The SID rides on the command line, which only administrators can read
        // or change; there are no registry values to tamper with.
        launch_arguments: vec!["--service".into(), "--user".into(), sid.clone().into()],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let manager = scm(ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    ))?;
    let access =
        ServiceAccess::CHANGE_CONFIG | ServiceAccess::QUERY_STATUS | ServiceAccess::WRITE_DAC;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => {
            scm(service.change_config(&info))?;
            service
        }
        Err(e) if is_missing(&e) => scm(manager.create_service(&info, access))?,
        Err(_) => return Err(Exit::ScmFailure),
    };
    scm(service.set_description(DESCRIPTION))?;

    // Only the one privilege every process needs; nothing else is granted to
    // the process even though it runs as LocalSystem.
    let mut privileges: Vec<u16> = OsStr::new("SeChangeNotifyPrivilege")
        .encode_wide()
        .chain([0, 0])
        .collect();
    let required = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: privileges.as_mut_ptr(),
    };
    // SAFETY: the handle is the open service; `required` points at a
    // double-NUL-terminated list that outlives the call.
    let ok = unsafe {
        ChangeServiceConfig2W(
            service.raw_handle(),
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            (&required as *const SERVICE_REQUIRED_PRIVILEGES_INFOW).cast(),
        )
    };
    if ok == 0 {
        return Err(Exit::ScmFailure);
    }

    let descriptor = Descriptor::from_sddl(&service_sddl(&sid)).map_err(|_| Exit::ScmFailure)?;
    // SAFETY: the handle was opened with WRITE_DAC; the descriptor is valid
    // until `descriptor` drops after the call.
    let ok = unsafe {
        SetServiceObjectSecurity(
            service.raw_handle(),
            DACL_SECURITY_INFORMATION,
            descriptor.0,
        )
    };
    if ok == 0 {
        return Err(Exit::ScmFailure);
    }
    Ok(())
}

/// Stops (bounded wait) and deletes the service. Idempotent.
pub fn uninstall() -> Result<(), Exit> {
    let manager = scm(ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT,
    ))?;
    let service = match manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
    ) {
        Ok(s) => s,
        Err(e) if is_missing(&e) => return Ok(()),
        Err(_) => return Err(Exit::ScmFailure),
    };
    if scm(service.query_status())?.current_state != ServiceState::Stopped {
        // The service may already be stopping; the wait below decides.
        let _ = service.stop();
        let mut stopped = false;
        for _ in 0..50 {
            if scm(service.query_status())?.current_state == ServiceState::Stopped {
                stopped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if !stopped {
            return Err(Exit::ScmFailure);
        }
    }
    match service.delete() {
        Ok(()) => Ok(()),
        Err(e) if is_missing(&e) => Ok(()),
        Err(_) => Err(Exit::ScmFailure),
    }
}
