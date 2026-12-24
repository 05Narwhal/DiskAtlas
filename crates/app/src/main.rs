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
// association or the sign-in entry must not flash a console (Y10). CLI modes attach to the
// parent's console (`platform::console`). A build made with `DISK_ATLAS_CONSOLE=1` keeps the
// console subsystem (build.rs sets the `disk_atlas_console` cfg).
#![cfg_attr(not(disk_atlas_console), windows_subsystem = "windows")]
// Much of the platform layer is Windows-only; on other systems its items are unused (X7 U4).
#![cfg_attr(not(windows), allow(dead_code))]

mod app;
mod assets;
mod components;
mod elevation;
mod file_manager;
mod format;
mod frame_trace;
mod keymap;
mod lifecycle;
mod logging;
mod media;
mod ops;
mod picker;
mod platform;
mod portal;
mod preview;
mod recorder;
mod state;
mod theme;
mod viewport;
mod views;
mod watchdog;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext, Application, Bounds, Pixels, Point, TitlebarOptions, WindowBounds,
    WindowHandle, WindowOptions, point, px, size,
};

use crate::app::Workspace;
use crate::platform::single_instance::{self, Claim, Request, RequestReceiver};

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

/// How far a new main window sits right of and below the active one.
const CASCADE_STEP: f32 = 24.0;

/// The folder a request names: a folder as it is, a file's folder, nothing for a path that is
/// not there. Blocking; runs on the background executor.
fn resolve_folder(path: &Path) -> Option<PathBuf> {
    let canonical = resolve_path(path)?;
    if canonical.is_dir() {
        Some(canonical)
    } else {
        canonical.parent().map(Path::to_path_buf)
    }
}

/// `path` made canonical, with Windows' verbatim prefix removed; `None` when it does not exist.
fn resolve_path(path: &Path) -> Option<PathBuf> {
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
    Some(canonical)
}

/// The main window the user used last, while one is open.
fn active_workspace(cx: &App) -> Option<WindowHandle<Workspace>> {
    views::aux_window::main_window(cx)?.downcast::<Workspace>()
}

/// Opens a main window: the first one at start, another for Ctrl+N or `--new-window`. It takes
/// the size of the first window and the saved sidebar width, and cascades 24 px right and down
/// from the active main window. It shows `folder` (resolved off the UI thread); with none, the
/// folder the active window shows, or else the first source that can be browsed. The picker
/// keeps its one window.
pub(crate) fn open_main_window(
    cx: &mut App,
    folder: Option<PathBuf>,
) -> Option<WindowHandle<Workspace>> {
    open_main_window_seeded(cx, folder, None, None, false)
}

/// A main window for a tab torn off another one (y1 item 14): its top left at `origin` (screen),
/// or cascaded when `None`, showing what the tab showed.
pub(crate) fn open_main_window_with_tab(
    cx: &mut App,
    origin: Option<Point<Pixels>>,
    tab: crate::app::TabSnapshot,
) -> Option<WindowHandle<Workspace>> {
    open_main_window_seeded(cx, None, origin, Some(tab), false)
}

/// The window that will follow the pointer with a dragged tab (`app::tab_carry`): made without
/// being shown or focused, and not yet one of the main windows.
pub(crate) fn open_floating_tab_window(
    cx: &mut App,
    tab: crate::app::TabSnapshot,
) -> Option<WindowHandle<Workspace>> {
    open_main_window_seeded(cx, None, None, Some(tab), true)
}

fn open_main_window_seeded(
    cx: &mut App,
    folder: Option<PathBuf>,
    place: Option<Point<Pixels>>,
    tab: Option<crate::app::TabSnapshot>,
    floating: bool,
) -> Option<WindowHandle<Workspace>> {
    let active = active_workspace(cx);
    if active.is_some() && picker::active().is_some() {
        return None;
    }
    let window_size = size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT));
    let origin = active.and_then(|active| {
        active
            .update(cx, |_, window, _| window.bounds().origin)
            .ok()
    });
    let bounds: Bounds<Pixels> = match (place, origin) {
        (Some(place), _) => Bounds::new(place, window_size),
        (None, Some(origin)) => Bounds::new(
            point(origin.x + px(CASCADE_STEP), origin.y + px(CASCADE_STEP)),
            window_size,
        ),
        (None, None) => Bounds::centered(None, window_size, cx),
    };
    crate::state::index_trace::line(|| "window: bounds known".into());
    // What the active window shows, read before the new window exists.
    let here = match &folder {
        None => active
            .and_then(|active| active.read(cx).ok())
            .and_then(|workspace| workspace.current_location(cx)),
        Some(_) => None,
    };
    let title: gpui::SharedString = picker::active()
        .map_or_else(|| WINDOW_TITLE.to_owned(), |pick| pick.title.clone())
        .into();
    crate::state::index_trace::line(|| "window: here and title known".into());
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            appears_transparent: true,
            traffic_light_position: Some(point(px(TRAFFIC_LIGHT_X), px(TRAFFIC_LIGHT_Y))),
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(WINDOW_MIN_WIDTH), px(WINDOW_MIN_HEIGHT))),
        window_background: theme::window_background(cx),
        focus: !floating && !platform::opens_hidden(),
        show: !floating && !platform::opens_hidden(),
        ..Default::default()
    };
    crate::state::index_trace::line(|| "window: open_window starts".into());
    let main = match cx.open_window(options, |window, cx| {
        crate::state::index_trace::line(|| "window: platform window made".into());
        platform::window_icon::apply_current(window, cx);
        platform::close_filter::allow(window);
        #[cfg(feature = "test-driver")]
        if !floating {
            platform::test_pipe::present_cloaked(window, bounds, cx);
        }
        let workspace = cx.new(|cx| Workspace::new(window, cx));
        crate::state::index_trace::line(|| "window: workspace made".into());
        workspace
    }) {
        Ok(main) => main,
        Err(error) => {
            tracing::error!(%error, "failed to open a Disk Atlas window");
            return None;
        }
    };
    if !floating {
        views::aux_window::register_main(cx, main.into());
    }
    main.update(cx, |_, window, _| {
        window.on_next_frame(|_, _| crate::state::index_trace::first_frame());
    })
    .ok();
    if let Some(tab) = tab {
        main.update(cx, |workspace, _, cx| workspace.seed_tab(tab, cx))
            .ok();
    } else if let Some(folder) = folder {
        cx.spawn(async move |cx| {
            let folder = cx
                .background_executor()
                .spawn(async move { resolve_folder(&folder) })
                .await;
            if let Some(folder) = folder {
                cx.update(|cx| {
                    main.update(cx, |workspace, _, cx| {
                        workspace.open_host_folder(folder, cx)
                    })
                    .ok();
                })
                .ok();
            }
        })
        .detach();
    } else {
        main.update(cx, |workspace, _, cx| workspace.start_window(here, cx))
            .ok();
    }
    Some(main)
}

/// Carries out one request: shows the folder in the active main window and brings it forward, or
/// opens a new window. A resident process with no main window opens one for `Show` and `Open`.
fn serve(cx: &mut App, request: Request) {
    crate::state::index_trace::request_received(match &request {
        Request::Wake => "wake",
        Request::Quit => "quit",
        Request::Show => "show",
        Request::Open(_) => "open",
        Request::Select(_) => "select",
        Request::NewWindow { .. } => "new-window",
        Request::Tab { .. } => "tab",
    });
    match request {
        Request::Wake => {}
        Request::Quit => cx.quit(),
        Request::Show => {
            let main = active_workspace(cx).or_else(|| open_main_window(cx, None));
            if let Some(main) = main {
                main.update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
        }
        Request::Open(path) => {
            if active_workspace(cx).is_none() {
                // The window resolves the path itself, off the UI thread.
                if let Some(main) = open_main_window(cx, Some(path)) {
                    main.update(cx, |_, window, _| window.activate_window())
                        .ok();
                }
                return;
            }
            cx.spawn(async move |cx| {
                let folder = cx
                    .background_executor()
                    .spawn(async move { resolve_folder(&path) })
                    .await;
                cx.update(|cx| {
                    let Some(main) = active_workspace(cx) else {
                        return;
                    };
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
        Request::Select(path) => {
            // A resident process with no window: open one on the folder that holds the item.
            if active_workspace(cx).is_none() {
                open_main_window(cx, path.parent().map(Path::to_path_buf));
            }
            cx.spawn(async move |cx| {
                let path = cx
                    .background_executor()
                    .spawn(async move { resolve_path(&path) })
                    .await;
                cx.update(|cx| {
                    let Some(main) = active_workspace(cx) else {
                        return;
                    };
                    main.update(cx, |workspace, window, cx| {
                        if let Some(path) = path {
                            workspace.show_host_path(&path, cx);
                        }
                        window.activate_window();
                    })
                    .ok();
                })
                .ok();
            })
            .detach();
        }
        Request::Tab { path, search } => serve_tab(cx, path, search, true),
        Request::NewWindow { path } => {
            if picker::active().is_none()
                && let Some(main) = open_main_window(cx, path)
            {
                main.update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
        }
    }
}

/// `atlas [path]` and `atlas search`: a new tab of the active window on `path`, then the search.
/// A launch that has just opened its own window (`new_tab` false) uses that window's first tab.
fn serve_tab(cx: &mut App, path: Option<PathBuf>, search: Option<String>, new_tab: bool) {
    // A resident process with no window opens one; its first tab is the one used.
    let fresh = active_workspace(cx).is_none();
    if fresh && open_main_window(cx, None).is_none() {
        return;
    }
    cx.spawn(async move |cx| {
        let folder = cx
            .background_executor()
            .spawn(async move { path.and_then(|path| resolve_folder(&path)) })
            .await;
        cx.update(|cx| {
            let Some(main) = active_workspace(cx) else {
                return;
            };
            main.update(cx, |workspace, window, cx| {
                workspace.open_from_command_line(folder, search, new_tab && !fresh, new_tab, cx);
                window.activate_window();
            })
            .ok();
        })
        .ok();
    })
    .detach();
}

/// Writers may repair small faults inside a write the user confirmed (Y5 M1): the bytes they
/// change are kept in `repair-backups` in the app's config folder first, one line per repair in
/// the log. Without a config folder nothing is repaired.
fn set_repair_journal() {
    use disk_atlas_lib::fs::repair::{self, FileJournal};
    let journal = state::settings::config_dir(state::settings::Os::current(), |name| {
        std::env::var_os(name)
    })
    .map(|dir| {
        let journal = FileJournal::new(dir.join("repair-backups"), |line| {
            tracing::info!("{line}");
        });
        std::sync::Arc::new(journal) as std::sync::Arc<dyn repair::RepairJournal>
    });
    repair::set_journal(journal);
}

/// Serves the request this launch was given, then every one that arrives on the channel (a later
/// launch, the hotkey thread, the resident window's quit message), each as soon as it is sent.
fn serve_requests(cx: &mut App, first: Request, incoming: RequestReceiver) {
    match first {
        Request::Show | Request::Wake => {}
        Request::Tab { path, search } => serve_tab(cx, path, search, false),
        first => serve(cx, first),
    }
    cx.spawn(async move |cx| {
        while let Ok(request) = incoming.recv().await {
            if cx.update(|cx| serve(cx, request)).is_err() {
                return;
            }
        }
    })
    .detach();
}

fn main() {
    crate::state::index_trace::init();
    // `disk-atlas <path>` and one instance per user. A `--flag` belongs to another mode (the
    // device helper, the agent, the picker), which must not hand over to the running window.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // The 3D helper (Y5 S2): the only process that draws models on the graphics card. No window,
    // no GPUI, no handover; it speaks to the app that started it over its standard input/output.
    if viewport::helper::wanted(&args) {
        std::process::exit(viewport::helper::run(&args));
    }
    // The uninstaller's: the folder handler and AutoPlay go back to what they were (Y5 S4).
    if args.iter().any(|arg| arg == "--undo-integrations") {
        std::process::exit(match platform::integration::undo_for_uninstall() {
            Ok(()) => 0,
            Err(_) => 1,
        });
    }
    // Started by AutoPlay (`--autoplay <drive or device>`, Y5 S4). Before the shell-place bounce
    // below, which would hand a device's `::{...}` name to Explorer.
    let args = platform::autoplay::launch_args(args);
    // Places only Explorer can show (Control Panel, the Recycle Bin, `shell:` folders), handed
    // to it by the default folder handler, go back to Explorer (Y1 V3).
    if cfg!(windows)
        && let Some(place) = args
            .iter()
            .find(|arg| platform::integration::is_shell_place(arg))
    {
        std::process::Command::new("explorer.exe")
            .arg(place)
            .spawn()
            .ok();
        return;
    }
    // A CLI mode prints to the terminal that started it.
    if platform::console::wants_console(&args) {
        platform::console::attach_parent();
    }
    // Debug builds: Ctrl+C in the terminal ends a dev run (Y6).
    platform::console::stop_on_ctrl_c_in_dev_runs();
    // `--background` (and `--agent`, its old name from the X3 sign-in entry): claim the instance
    // and open no window; the resident hotkeys and the indexes run from here.
    let background = args.iter().any(single_instance::is_background_flag);
    // The FileManager1 service ("Show in folder"): no window, no GPUI, no handover (Y2 U3).
    if args.iter().any(|arg| arg == "--file-manager") {
        std::process::exit(file_manager::run());
    }
    // The file-chooser portal backend: no window, no GPUI, no handover to a running window.
    if args.iter().any(|arg| arg == "--portal") {
        std::process::exit(portal::run());
    }
    // `atlas-picker` asks whether the picker is there and on (Y4 U8): no window, no GPUI.
    if picker::is_status_request(&args) {
        picker::answer_status();
    }
    // The file picker: its own window, never the running one. A bad command line is exit code 2
    // with the reason on standard error and nothing on standard output; a pick the user turned
    // off in Settings is exit code 3 (the Linux portal excepted).
    let pick = args.iter().any(|arg| arg == "--pick").then(|| {
        let pick = picker::parse(args.iter().cloned())
            .unwrap_or_else(|message| picker::bad_arguments(&message));
        let enabled = state::settings::Settings::load().bool_of(picker::FOR_APPS_SETTING);
        if !picker::allowed(enabled, std::env::var_os(picker::VIA_PORTAL_ENV).is_some()) {
            picker::refuse_disabled();
        }
        pick
    });
    let own_mode = !args.iter().any(single_instance::is_other_mode_flag);
    let new_window = args
        .iter()
        .any(|arg| arg == single_instance::NEW_WINDOW_FLAG);
    let first = match &pick {
        // The start folder is served like a path argument: resolved off the UI thread.
        Some(pick) => pick
            .start
            .as_ref()
            .map(|start| std::path::absolute(start).unwrap_or_else(|_| start.clone()))
            .map_or(Request::Show, Request::Open),
        None if background => Request::Wake,
        None if single_instance::tab_request(&args).is_some() => {
            single_instance::tab_request(&args).unwrap_or(Request::Show)
        }
        None => {
            let select = args.iter().any(|arg| arg == single_instance::SELECT_FLAG);
            let path = single_instance::path_arg(args)
                .map(|arg| std::path::absolute(&arg).unwrap_or_else(|_| PathBuf::from(arg)));
            if select && !new_window {
                path.map_or(Request::Show, Request::Select)
            } else if new_window {
                Request::NewWindow { path }
            } else {
                path.map_or(Request::Show, Request::Open)
            }
        }
    };
    let parent = pick.as_ref().and_then(|pick| pick.parent);
    if let Some(pick) = pick {
        picker::install(pick);
    }
    let (sender, incoming) = single_instance::channel();
    let primary = own_mode
        && match single_instance::claim(&first, &sender) {
            Claim::Forwarded => {
                return;
            }
            Claim::Primary => true,
            Claim::Unavailable => false,
        };
    // "Show in folder" from a browser or an editor (`SHOpenFolderAndSelectItems`) looks for a
    // window of the folder in the shell's list and tells it what to select: the running program
    // keeps one listed for each folder its windows show, and a call is a `Select` request (Y5 S4).
    #[cfg(windows)]
    if primary && picker::active().is_none() {
        let sender = sender.clone();
        platform::shell_window::start(
            move |item| {
                sender.try_send(Request::Select(item)).ok();
            },
            platform::integration::lists_folder_windows,
        );
    }
    // This process opens the first window itself: `--new-window` is then just a path to show.
    let first = match first {
        Request::NewWindow { path } => path.map_or(Request::Show, Request::Open),
        other => other,
    };

    // Staged copies of media from a previous run are stale.
    media::extract::clear();
    let application = Application::new().with_assets(assets::Assets);
    // macOS: the Dock icon of a running app with no window opens a new one.
    #[cfg(target_os = "macos")]
    application.on_reopen(|cx| {
        if views::aux_window::main_window(cx).is_none() {
            open_main_window(cx, None);
        }
    });
    application.run(move |cx: &mut App| {
        // Standard error, the log file and the ring, and the panic hook.
        logging::init();
        // Archive previews of earlier runs that died before removing their folders (Y1 S2).
        // On a thread of its own: it lists the temp folder.
        std::thread::Builder::new()
            .name("temp-sweep".into())
            .spawn(|| {
                let removed =
                    disk_atlas_lib::archive::sweep_stale_temp_caches(&std::env::temp_dir());
                if removed > 0 {
                    tracing::info!(removed, "removed stale archive extraction folders");
                }
            })
            .ok();

        // One small synchronous read, before the first window opens.
        let settings = state::settings::Settings::load();
        format::set_unit_base(settings.size_unit_base());
        disk_atlas_lib::fs::verify::set_always(settings.bool_of("disks.verify_always"));
        set_repair_journal();
        cx.set_global(settings);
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
        watchdog::start(cx);
        recorder::start();

        if let Err(error) = theme::init(cx) {
            tracing::error!(%error, "failed to initialise the theme");
        }
        keymap::init(cx);
        components::modal::install(cx);
        // The disks, indexes and copy queue every window shares live as long as the process.
        app::init_shared(cx);
        // The test pipe (feature `test-driver`, debug builds only): scripts drive the window.
        #[cfg(feature = "test-driver")]
        platform::test_pipe::start(cx);

        // Closing the last main window closes every auxiliary window; quit when the last window
        // closes. macOS keeps running without a window: the Dock opens a new one. A resident
        // process (Windows, the "keep running in the background" setting) keeps running too; its
        // hidden keeper window is not a window of ours.
        cx.on_window_closed(|cx| {
            let last = views::aux_window::window_closed(cx) || lifecycle::only_keeper_left(cx);
            if last
                && !lifecycle::is_resident(cx)
                && (!cfg!(target_os = "macos") || picker::active().is_some())
            {
                // The picker closed by the system is a cancel, and says so by its exit code.
                if picker::active().is_some() {
                    picker::cancel();
                }
                cx.quit();
            }
        })
        .detach();
        // A settings save still in flight is written before the process ends, and the hotkey
        // thread takes its hook down.
        cx.on_app_quit(|_| async {
            platform::resident::shutdown();
            #[cfg(windows)]
            platform::shell_window::stop();
            state::settings::Settings::flush();
        })
        .detach();

        // The hotkeys and the keeper window, before any window can close.
        let resident = lifecycle::init(cx, primary.then(|| sender.clone()));
        if primary && picker::active().is_none() {
            lifecycle::keep_integrations(cx);
        }
        if background {
            // No window: a launch at sign-in, or a start of the resident process. Without the
            // setting there is nothing for it to stay for.
            if resident {
                serve_requests(cx, first, incoming);
            } else {
                cx.quit();
            }
            return;
        }

        // `--select`: the window opens on the item's folder, not on the start place, whose walk
        // could finish last and leave the window there.
        let start = match &first {
            Request::Select(path) => path.parent().map(Path::to_path_buf),
            // `atlas [path]` as the first launch: the window opens on the folder itself.
            Request::Tab {
                path: Some(path), ..
            } => Some(path.clone()),
            _ => None,
        };
        match open_main_window(cx, start) {
            Some(main) => {
                serve_requests(cx, first, incoming);
                if let Some(parent) = parent {
                    // From a task: the move must not run inside this callback, which holds the
                    // app (spec x8 §1).
                    cx.spawn(async move |cx| {
                        let placement = main
                            .update(cx, |_, window, _| {
                                platform::picker_parent::attach(window, parent)
                            })
                            .ok()
                            .flatten();
                        if let Some(placement) = placement {
                            placement.apply();
                        }
                    })
                    .detach();
                }
                if picker::active().is_none() {
                    // Debug builds: DISK_ATLAS_OPEN_SETTINGS=<section>[:<search>] opens
                    // Settings.
                    views::settings::open_from_env(cx);
                    // Debug builds: DISK_ATLAS_OPEN_LOG=1 opens the log console.
                    views::log_console::open_from_env(cx);
                }
            }
            None => cx.quit(),
        }
    });
}
