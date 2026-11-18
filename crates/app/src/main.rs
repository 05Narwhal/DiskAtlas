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

// Every build is a GUI program on Windows, debug included: a start from Win+E, a folder
// association or the sign-in agent must not flash a console (Y10). CLI modes attach to the
// parent's console (`platform::console`). A build made with `DISK_ATLAS_CONSOLE=1` keeps the
// console subsystem (build.rs sets the `disk_atlas_console` cfg).
#![cfg_attr(not(disk_atlas_console), windows_subsystem = "windows")]

mod app;
mod assets;
mod components;
mod elevation;
mod format;
mod frame_trace;
mod keymap;
mod logging;
mod media;
mod ops;
mod picker;
mod platform;
mod portal;
mod preview;
mod state;
mod theme;
mod viewport;
mod views;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    App, AppContext, Application, Bounds, Pixels, Size, TitlebarOptions, WindowBounds,
    WindowHandle, WindowOptions, point, px, size,
};

use crate::app::Workspace;
use crate::platform::single_instance::{self, Claim, Request};

/// Window title.
const WINDOW_TITLE: &str = "Disk Atlas";
/// Initial window size, in pixels.
const WINDOW_WIDTH: f32 = 1180.0;
const WINDOW_HEIGHT: f32 = 760.0;
/// Smallest size the window can be resized to.
const WINDOW_MIN_WIDTH: f32 = 760.0;
const WINDOW_MIN_HEIGHT: f32 = 440.0;
/// Where macOS places the traffic lights inside the app-drawn top bar.
const TRAFFIC_LIGHT_X: f32 = 14.0;
const TRAFFIC_LIGHT_Y: f32 = 15.0;

/// How often the main window looks for a request from a second launch.
const REQUEST_POLL: Duration = Duration::from_millis(250);

/// The folder a request names: a folder as it is, a file's folder, nothing for a path that is
/// not there. Blocking; runs on the background executor.
fn resolve_folder(path: &Path) -> Option<PathBuf> {
    let canonical = match std::fs::canonicalize(path) {
        Ok(canonical) => canonical,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "cannot open the requested path");
            return None;
        }
    };
    // Windows gives a verbatim `\\?\C:\...` path; the rest of the app matches plain drive paths.
    let text = canonical.to_string_lossy();
    let canonical = match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => canonical,
    };
    if canonical.is_dir() {
        Some(canonical)
    } else {
        canonical.parent().map(Path::to_path_buf)
    }
}

/// Carries out one request on the main window: shows the folder, brings the window forward.
fn serve(cx: &mut App, main: WindowHandle<Workspace>, request: Request) {
    match request {
        Request::Show => {
            main.update(cx, |_, window, _| window.activate_window())
                .ok();
        }
        Request::Open(path) => {
            cx.spawn(async move |cx| {
                let folder = cx
                    .background_executor()
                    .spawn(async move { resolve_folder(&path) })
                    .await;
                cx.update(|cx| {
                    main.update(cx, |workspace, window, cx| {
                        if let Some(folder) = folder {
                            workspace.open_host_folder(folder, cx);
                        }
                        window.activate_window();
                    })
                    .ok();
                })
                .ok();
            })
            .detach();
        }
    }
}

/// Serves the request this launch was given, then every one a later launch sends.
fn serve_requests(
    cx: &mut App,
    main: WindowHandle<Workspace>,
    first: Request,
    incoming: Option<Receiver<Request>>,
) {
    if first != Request::Show {
        serve(cx, main, first);
    }
    let Some(incoming) = incoming else { return };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(REQUEST_POLL).await;
            while let Ok(request) = incoming.try_recv() {
                if cx.update(|cx| serve(cx, main, request)).is_err() {
                    return;
                }
            }
        }
    })
    .detach();
}

fn main() {
    // `disk-atlas <path>` and one instance per user. A `--flag` belongs to another mode (the
    // device helper, the agent, the picker), which must not hand over to the running window.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // A CLI mode prints to the terminal that started it.
    if platform::console::wants_console(&args) {
        platform::console::attach_parent();
    }
    // The shortcut agent: no window, no GPUI. A missing or refused chord is exit code 2.
    if platform::global_shortcut::is_agent_mode(&args) {
        let code = match platform::global_shortcut::agent_chord(args.iter().cloned()) {
            Some(chord) => platform::global_shortcut::run_agent(&chord),
            None => 2,
        };
        std::process::exit(code);
    }
    // The file-chooser portal backend: no window, no GPUI, no handover to a running window.
    if args.iter().any(|arg| arg == "--portal") {
        std::process::exit(portal::run());
    }
    // The file picker: its own window, never the running one. A bad command line is exit code 2
    // with the reason on standard error and nothing on standard output.
    let pick = args.iter().any(|arg| arg == "--pick").then(|| {
        picker::parse(args.iter().cloned())
            .unwrap_or_else(|message| picker::bad_arguments(&message))
    });
    let own_mode = !args.iter().any(single_instance::is_flag);
    let first = match &pick {
        // The start folder is served like a path argument: resolved off the UI thread.
        Some(pick) => pick
            .start
            .as_ref()
            .map(|start| std::path::absolute(start).unwrap_or_else(|_| start.clone()))
            .map_or(Request::Show, Request::Open),
        None => single_instance::path_arg(args)
            .map(|arg| std::path::absolute(&arg).unwrap_or_else(|_| PathBuf::from(arg)))
            .map_or(Request::Show, Request::Open),
    };
    let parent = pick.as_ref().and_then(|pick| pick.parent);
    let title: gpui::SharedString = pick
        .as_ref()
        .map_or_else(|| WINDOW_TITLE.to_owned(), |pick| pick.title.clone())
        .into();
    if let Some(pick) = pick {
        picker::install(pick);
    }
    let incoming = if own_mode {
        match single_instance::claim(&first) {
            Claim::Forwarded => return,
            Claim::Primary(incoming) => Some(incoming),
            Claim::Unavailable => None,
        }
    } else {
        None
    };

    // Staged copies of media from a previous run are stale.
    media::extract::clear();
    Application::new()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            // Standard error, the log file and the ring, and the panic hook.
            logging::init();

            // One small synchronous read, before the first window opens.
            cx.set_global(state::settings::Settings::load());
            state::meta::register_builtin(cx);
            state::device_access::DeviceAccess::start(cx);
            state::labels::load();
            state::labels::sync_names(state::settings::Settings::get(cx));
            cx.observe_global::<state::settings::Settings>(|cx| {
                state::labels::sync_names(state::settings::Settings::get(cx));
                state::labels::touch(cx);
            })
            .detach();
            // Reduced motion: the environment variable now, the system's answer shortly after.
            theme::motion::init(cx);
            frame_trace::init(cx);

            if let Err(error) = theme::init(cx) {
                tracing::error!(%error, "failed to initialise the theme");
            }
            keymap::init(cx);

            // Closing the main window closes every auxiliary window; quit when the last window
            // closes.
            cx.on_window_closed(|cx| {
                if views::aux_window::window_closed(cx) {
                    // The picker closed by the system is a cancel, and says so by its exit code.
                    if picker::active().is_some() {
                        picker::cancel();
                    }
                    cx.quit();
                }
            })
            .detach();
            // A settings save still in flight is written before the process ends.
            cx.on_app_quit(|_| async { state::settings::Settings::flush() })
                .detach();

            let bounds: Bounds<Pixels> =
                Bounds::centered(None, size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
            let min_size: Size<Pixels> = size(px(WINDOW_MIN_WIDTH), px(WINDOW_MIN_HEIGHT));

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(title.clone()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(TRAFFIC_LIGHT_X), px(TRAFFIC_LIGHT_Y))),
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(min_size),
                window_background: theme::window_background(cx),
                ..Default::default()
            };

            match cx.open_window(options, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            }) {
                Ok(main) => {
                    views::aux_window::register_main(cx, main.into());
                    serve_requests(cx, main, first, incoming);
                    if let Some(parent) = parent {
                        main.update(cx, |_, window, _| {
                            platform::picker_parent::attach(window, parent);
                        })
                        .ok();
                    }
                    if picker::active().is_none() {
                        // Debug builds: DISK_ATLAS_OPEN_SETTINGS=<section>[:<search>] opens
                        // Settings.
                        views::settings::open_from_env(cx);
                        // Debug builds: DISK_ATLAS_OPEN_LOG=1 opens the log console.
                        views::log_console::open_from_env(cx);
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "failed to open the Disk Atlas window");
                    cx.quit();
                }
            }
        });
}
