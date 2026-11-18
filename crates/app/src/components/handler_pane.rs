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

//! The system's preview handler over the Quick Look body (X2 P5, spec §4.5).
//!
//! On Windows a host file of a type with a registered preview handler (Word, Excel and
//! PowerPoint when Office is installed) is shown by that handler, in an owned popup laid over the
//! body exactly as the HTML page is (`components/html_pane.rs`; GPUI hides child windows). The
//! built-in renderer is drawn underneath at once and stays the answer whenever the handler is
//! missing, fails or does not answer within [`GIVE_UP`]: the popup only appears once the handler
//! has finished `DoPreview`. Elsewhere the pane is always "no handler".

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{App, Bounds, Entity, IntoElement, Pixels, Window, canvas, div, prelude::*};

use crate::components::html_pane::Area;
#[cfg(windows)]
use crate::platform::preview_handler::{Host, Status};
use crate::theme::Theme;

/// How long a handler may take before it is abandoned and the built-in view is the answer.
pub const GIVE_UP: Duration = Duration::from_secs(5);

/// Where the pane has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// No file yet.
    Idle,
    /// The handler is starting; the built-in view is showing.
    Pending,
    /// The handler's window is over the body.
    Handler,
    /// There is no handler, or it failed: the built-in view is the answer.
    Builtin,
}

/// The state behind one handler window, owned by the Office view.
pub struct HandlerPane {
    path: Option<PathBuf>,
    #[cfg(windows)]
    host: Option<Host>,
    started: Option<Instant>,
    shown: Shown,
    area: Option<Area>,
    visible: bool,
    reason: Option<String>,
}

impl HandlerPane {
    /// A pane for `path`; `None` (a file inside a disk) is "no handler".
    pub fn new(path: Option<&Path>) -> Self {
        let wanted = path.filter(|path| has_handler(path));
        Self {
            path: wanted.map(Path::to_path_buf),
            #[cfg(windows)]
            host: None,
            started: None,
            shown: if wanted.is_some() {
                Shown::Idle
            } else {
                Shown::Builtin
            },
            area: None,
            visible: true,
            reason: None,
        }
    }

    pub fn shown(&self) -> Shown {
        self.shown
    }

    /// Why the handler is not showing, when it failed.
    #[allow(dead_code)] // Logged when it fails; kept for the Details tab.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// Hides the handler's window: the host is not showing the preview tab.
    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            #[cfg(windows)]
            if let (Some(host), Shown::Handler) = (&self.host, self.shown) {
                host.set_visible(false);
            }
        }
    }

    /// Gives up on the handler: drops it (which unloads it) and falls back.
    fn fail(&mut self, reason: String) {
        tracing::info!(%reason, "preview handler not used");
        #[cfg(windows)]
        {
            self.host = None;
        }
        self.reason = Some(reason);
        self.shown = Shown::Builtin;
    }

    /// Follows the host element: starts the handler on first use, moves its window to `bounds`.
    /// Returns whether the pane is still waiting (the host keeps repainting until it is not).
    fn sync(&mut self, bounds: Bounds<Pixels>, window: &Window, visuals: (u32, u32)) -> bool {
        if matches!(self.shown, Shown::Builtin) || bounds.size.width <= Pixels::ZERO {
            return false;
        }
        let area = Area {
            x: f64::from(f32::from(bounds.origin.x)),
            y: f64::from(f32::from(bounds.origin.y)),
            width: f64::from(f32::from(bounds.size.width)),
            height: f64::from(f32::from(bounds.size.height)),
            scale: f64::from(window.scale_factor()),
        };
        #[cfg(windows)]
        {
            self.sync_windows(area, window, visuals)
        }
        #[cfg(not(windows))]
        {
            let _ = visuals;
            self.area = Some(area);
            false
        }
    }

    #[cfg(windows)]
    fn sync_windows(&mut self, area: Area, window: &Window, visuals: (u32, u32)) -> bool {
        if self.host.is_none() {
            let Some(path) = self.path.clone() else {
                self.shown = Shown::Builtin;
                return false;
            };
            let started = Host::start(window, area, path, visuals);
            match started {
                Ok(host) => {
                    // Hidden until the handler has drawn its first page.
                    host.set_visible(false);
                    self.host = Some(host);
                    self.started = Some(Instant::now());
                    self.shown = Shown::Pending;
                    self.area = Some(area);
                }
                Err(reason) => {
                    self.fail(reason);
                    return false;
                }
            }
            return true;
        }
        let Some(status) = self.host.as_ref().map(Host::status) else {
            return false;
        };
        match status {
            Status::Failed(reason) => {
                self.fail(reason);
                return false;
            }
            Status::Creating
                if self
                    .started
                    .is_some_and(|started| started.elapsed() > GIVE_UP) =>
            {
                self.fail("The system's preview handler is not responding.".to_owned());
                return false;
            }
            Status::Creating => {}
            Status::Ready => {
                if self.shown == Shown::Pending {
                    self.shown = Shown::Handler;
                    if self.visible
                        && let Some(host) = &self.host
                    {
                        host.set_visible(true);
                    }
                }
            }
        }
        let Some(host) = &self.host else {
            return false;
        };
        if self.area != Some(area) {
            host.set_bounds(area);
            self.area = Some(area);
        }
        if self.shown == Shown::Handler && !self.visible {
            self.visible = true;
            host.set_visible(true);
        }
        self.shown == Shown::Pending
    }
}

/// An empty element that fills its parent and keeps the handler's window on top of it.
pub fn handler_view(pane: &Entity<HandlerPane>) -> impl IntoElement {
    let pane = pane.clone();
    div().size_full().child(
        canvas(
            move |bounds, window: &mut Window, cx: &mut App| {
                let colors = Theme::get(cx).colors;
                let visuals = (colorref(colors.well), colorref(colors.ink));
                let waiting = pane.update(cx, |pane, _| pane.sync(bounds, window, visuals));
                if waiting {
                    // The handler finishing is not a change GPUI sees; keep painting until it
                    // has (and so the five-second limit is noticed).
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .size_full(),
    )
}

/// A theme colour as a Windows `COLORREF` (`0x00BBGGRR`).
fn colorref(colour: gpui::Hsla) -> u32 {
    let rgba = gpui::Rgba::from(colour);
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    byte(rgba.r) | (byte(rgba.g) << 8) | (byte(rgba.b) << 16)
}

/// Set to anything to skip the system's preview handlers and always show the built-in view.
pub const ENV_OFF: &str = "DISK_ATLAS_NO_PREVIEW_HANDLER";

/// Whether the system has a preview handler for this file.
fn has_handler(path: &Path) -> bool {
    #[cfg(windows)]
    {
        std::env::var_os(ENV_OFF).is_none() && crate::platform::preview_handler::has_handler(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_path_or_no_handler_is_the_builtin_view() {
        assert_eq!(HandlerPane::new(None).shown(), Shown::Builtin);
        let pane = HandlerPane::new(Some(Path::new("report.nonsense-extension-xyz")));
        assert_eq!(pane.shown(), Shown::Builtin);
    }

    #[test]
    fn colours_become_colorrefs() {
        assert_eq!(colorref(gpui::rgb(0x112233).into()), 0x0033_2211);
    }
}
