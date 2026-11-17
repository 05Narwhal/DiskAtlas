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

//! Permission to read physical disks: the one helper session for the whole process.
//!
//! The device helper (`platform::device_helper`) reads disks on the app's behalf with
//! administrator rights. Every window shares one session, kept here as a GPUI global. Each
//! method runs its blocking call on the background executor and then updates the global, so
//! `observe_global` fires for whoever shows or uses the permission: the sidebar and explorer
//! notices, Settings, and each `Sources`, which rescans the disks that were waiting.

use std::sync::Arc;

use disk_atlas_lib::ipc::HelperSession;
use gpui::{App, BorrowAppContext, Global, SharedString};

use crate::platform::device_helper::{self, HelperError, ServiceState};

/// Where the live session came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The installed service ("Always allow").
    Service,
    /// A helper started for this run ("Allow once").
    Once,
}

/// The process-wide permission to read disks. Install it once with [`DeviceAccess::start`].
#[derive(Default)]
pub struct DeviceAccess {
    session: Option<(Arc<HelperSession>, Origin)>,
    service: Option<ServiceState>,
    helper_present: bool,
    busy: bool,
    error: Option<SharedString>,
}

impl Global for DeviceAccess {}

/// What the interface needs to draw the permission: which buttons, and what to say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    /// "Allow once" is offered.
    pub allow_once: bool,
    /// "Always allow" is offered.
    pub always: bool,
    /// "Remove permission" is offered.
    pub remove: bool,
    /// A permission prompt is up; the buttons wait.
    pub busy: bool,
    /// What went wrong the last time, for the line under the buttons.
    pub error: Option<SharedString>,
    /// Where the permission stands, for Settings.
    pub state_line: &'static str,
}

impl Offer {
    /// True when the notice has a button to press.
    pub fn any_button(&self) -> bool {
        self.allow_once || self.always
    }
}

/// The offer for these facts. `windows` and `linux` say which system this is.
fn offer_for(
    helper_present: bool,
    service: Option<ServiceState>,
    origin: Option<Origin>,
    busy: bool,
    error: Option<SharedString>,
    (windows, linux): (bool, bool),
) -> Offer {
    let installed = service == Some(ServiceState::Installed);
    let state_line = if installed || origin == Some(Origin::Service) {
        "Always allowed"
    } else if origin == Some(Origin::Once) {
        "Allowed until Disk Atlas closes"
    } else {
        "Not allowed"
    };
    Offer {
        allow_once: helper_present && (windows || linux),
        always: helper_present && windows && !installed,
        remove: windows && installed,
        busy,
        error,
        state_line,
    }
}

/// The line shown for a failure; `None` for a refused prompt, which is not an error.
fn message_for(error: &HelperError) -> Option<SharedString> {
    match error {
        HelperError::Declined => None,
        HelperError::FolderNotAdminOnly => Some(
            "To allow this for good, Disk Atlas must be installed in a folder only \
             administrators can change, such as Program Files. Allow once still works."
                .into(),
        ),
        other => Some(other.to_string().into()),
    }
}

impl DeviceAccess {
    /// Installs the global and, when the service is installed, connects to it quietly. Call
    /// once at startup.
    pub fn start(cx: &mut App) {
        cx.set_global(Self::default());
        cx.spawn(async move |cx| {
            let (present, state) = cx
                .background_executor()
                .spawn(async {
                    (
                        device_helper::helper_exe().is_some(),
                        device_helper::service_state(),
                    )
                })
                .await;
            let session = if state == ServiceState::Installed {
                cx.background_executor()
                    .spawn(async { device_helper::connect_service() })
                    .await
                    .inspect_err(|error| {
                        tracing::warn!(%error, "could not connect to the disk helper service");
                    })
                    .ok()
            } else {
                None
            };
            cx.update_global(|this: &mut Self, _| {
                this.helper_present = present;
                this.service = Some(state);
                if let Some(session) = session {
                    this.session = Some((session, Origin::Service));
                }
            })
            .ok();
        })
        .detach();
    }

    /// The session, when there is one and it is still alive.
    pub fn live_session(cx: &App) -> Option<Arc<HelperSession>> {
        cx.try_global::<Self>()?
            .session
            .as_ref()
            .filter(|(session, _)| session.is_alive())
            .map(|(session, _)| Arc::clone(session))
    }

    /// What to draw for the permission now.
    pub fn offer(cx: &App) -> Offer {
        let system = (cfg!(windows), cfg!(target_os = "linux"));
        match cx.try_global::<Self>() {
            Some(this) => offer_for(
                this.helper_present,
                this.service,
                this.session
                    .as_ref()
                    .filter(|(session, _)| session.is_alive())
                    .map(|(_, origin)| *origin),
                this.busy,
                this.error.clone(),
                system,
            ),
            None => offer_for(false, None, None, false, None, system),
        }
    }

    /// Marks a prompt as up. False when one already is, or the global is missing.
    fn begin(cx: &mut App) -> bool {
        if cx.try_global::<Self>().is_none_or(|this| this.busy) {
            return false;
        }
        cx.update_global(|this: &mut Self, _| {
            this.busy = true;
            this.error = None;
        });
        true
    }

    /// Takes the answer of a start: the session, or the reason there is none.
    fn finish_session(&mut self, result: Result<Arc<HelperSession>, HelperError>, origin: Origin) {
        self.busy = false;
        match result {
            Ok(session) => self.session = Some((session, origin)),
            Err(error) => self.fail(&error),
        }
    }

    fn fail(&mut self, error: &HelperError) {
        if !matches!(error, HelperError::Declined) {
            tracing::warn!(%error, "disk permission did not work");
        }
        self.error = message_for(error);
    }

    /// "Allow once": starts the helper for this run, behind one prompt.
    pub fn allow_once(cx: &mut App) {
        if !Self::begin(cx) {
            return;
        }
        cx.spawn(async move |cx| {
            let result = cx
                .background_executor()
                .spawn(async { device_helper::launch_once() })
                .await;
            cx.update_global(|this: &mut Self, _| this.finish_session(result, Origin::Once))
                .ok();
        })
        .detach();
    }

    /// "Always allow": installs the service, then connects to it.
    pub fn always_allow(cx: &mut App) {
        if !Self::begin(cx) {
            return;
        }
        cx.spawn(async move |cx| {
            let (result, state) = cx
                .background_executor()
                .spawn(async {
                    let result =
                        device_helper::install().and_then(|()| device_helper::connect_service());
                    (result, device_helper::service_state())
                })
                .await;
            cx.update_global(|this: &mut Self, _| {
                this.service = Some(state);
                this.finish_session(result, Origin::Service);
            })
            .ok();
        })
        .detach();
    }

    /// "Remove permission": removes the service and drops its session.
    pub fn remove(cx: &mut App) {
        if !Self::begin(cx) {
            return;
        }
        cx.spawn(async move |cx| {
            let (result, state) = cx
                .background_executor()
                .spawn(async { (device_helper::uninstall(), device_helper::service_state()) })
                .await;
            cx.update_global(|this: &mut Self, _| {
                this.busy = false;
                this.service = Some(state);
                match result {
                    Ok(()) => {
                        let from_service = this
                            .session
                            .as_ref()
                            .is_some_and(|(_, origin)| *origin == Origin::Service);
                        if from_service && let Some((session, _)) = this.session.take() {
                            session.shutdown();
                        }
                    }
                    Err(error) => this.fail(&error),
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_prompt_is_not_an_error_and_the_folder_rule_is_explained() {
        assert!(message_for(&HelperError::Declined).is_none());
        let text = message_for(&HelperError::FolderNotAdminOnly).expect("a message");
        assert!(text.contains("administrators") && text.contains("Allow once"));
        assert!(message_for(&HelperError::Timeout).is_some());
    }

    #[test]
    fn buttons_follow_the_platform_the_helper_and_the_service() {
        let windows = (true, false);
        let o = offer_for(
            true,
            Some(ServiceState::NotInstalled),
            None,
            false,
            None,
            windows,
        );
        assert!(o.allow_once && o.always && !o.remove);
        assert_eq!(o.state_line, "Not allowed");
        let installed = Some(ServiceState::Installed);
        let o = offer_for(true, installed, Some(Origin::Service), false, None, windows);
        assert!(o.allow_once && !o.always && o.remove);
        assert_eq!(o.state_line, "Always allowed");
        let linux = (false, true);
        let o = offer_for(
            true,
            Some(ServiceState::Unsupported),
            Some(Origin::Once),
            false,
            None,
            linux,
        );
        assert!(o.allow_once && !o.always && !o.remove);
        assert_eq!(o.state_line, "Allowed until Disk Atlas closes");
        assert!(!offer_for(false, None, None, false, None, windows).any_button());
        assert!(!offer_for(true, None, None, false, None, (false, false)).any_button());
    }
}
