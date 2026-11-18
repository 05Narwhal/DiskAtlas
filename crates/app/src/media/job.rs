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

//! Children of the app die with the app. On Windows every ffmpeg process is
//! assigned to a job object that kills its members when the app's last handle
//! to it closes (which the system does when the app exits or crashes). The
//! `win32job` crate does the Win32 calls, so this file has no `unsafe`. On
//! other systems the callers' own `kill` on drop is all there is.

use std::process::Child;

/// Puts `child` in the app's kill-on-close job. Failure is logged and
/// otherwise ignored: the caller still kills the child itself.
pub fn adopt(child: &Child) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let Some(job) = windows_job() else { return };
        if let Err(error) = job.assign_process(child.as_raw_handle() as isize) {
            tracing::debug!(pid = child.id(), %error, "media: could not adopt child into the job");
        }
    }
    #[cfg(not(windows))]
    let _ = child;
}

#[cfg(windows)]
fn windows_job() -> Option<&'static win32job::Job> {
    use std::sync::OnceLock;
    static JOB: OnceLock<Option<win32job::Job>> = OnceLock::new();
    JOB.get_or_init(|| {
        let job = win32job::Job::create().ok()?;
        let mut info = job.query_extended_limit_info().ok()?;
        info.limit_kill_on_job_close();
        job.set_extended_limit_info(&info).ok()?;
        Some(job)
    })
    .as_ref()
}
