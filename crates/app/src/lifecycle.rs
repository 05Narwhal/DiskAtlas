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

//! The resident process (X4 S1, W2 to W4): whether Disk Atlas keeps running with no window, and
//! what follows the settings while it does.
//!
//! GPUI 0.2.2 on Windows ends its run loop when the last window closes. So a resident process
//! keeps one hidden *keeper window* (1 by 1, never shown, a tool window with no taskbar button)
//! for its whole life. It is not a main or an auxiliary window: `views::aux_window` never sees it,
//! and [`only_keeper_left`] is how the "last window closed" rule ignores it.
//!
//! [`sync`] runs at start and on every settings change. It arms the Win+E and global shortcut
//! chords in the hotkey thread (`platform::resident`), writes or removes the `DiskAtlas` Run
//! value, and opens the keeper when the process becomes resident. The registry work and the
//! migration from the X2 and X3 integrations run on the background executor.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Global, IntoElement, Render, Window,
    WindowBounds, WindowKind, WindowOptions, div, point, px, size,
};

use crate::picker;
use crate::platform::autoplay;
use crate::platform::global_shortcut::{self, Hotkey};
use crate::platform::integration;
use crate::platform::resident;
use crate::platform::single_instance::RequestSender;
use crate::state::settings::{SettingValue, Settings};

/// "Start with Windows and keep running in the background" (Windows).
pub const RESIDENT_SETTING: &str = "general.resident";
/// "Win+E opens Disk Atlas" (Windows).
pub const WIN_E_SETTING: &str = "integration.win_e";
/// The family key the global shortcut chord is kept under.
pub const SHORTCUT_SETTING: &str = "system.global_shortcut";

/// What the process has done about the settings, so [`sync`] acts only on a change.
#[derive(Default)]
struct Lifecycle {
    /// The hotkey thread runs: this process owns the instance and is not the picker.
    hotkeys: bool,
    /// The hidden window that keeps GPUI running with no window of ours.
    keeper: Option<AnyWindowHandle>,
    /// The chords last handed to the hotkey thread.
    chords: Option<(Option<Hotkey>, Option<Hotkey>)>,
    /// The "start with Windows" state last written to the registry.
    run_value: Option<bool>,
}

impl Global for Lifecycle {}

/// The keeper's root view: nothing, drawn never.
struct Keeper;

impl Render for Keeper {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// True on systems where a process can stay running with no window of ours. Linux keeps today's
/// quit on the last close; macOS stays running by itself (the Dock opens a window).
pub const fn supported() -> bool {
    cfg!(windows)
}

/// True when the "start with Windows" setting is on and this platform keeps a resident process.
pub fn wanted(cx: &App) -> bool {
    supported() && Settings::get(cx).bool_of(RESIDENT_SETTING)
}

/// Starts the lifecycle. `sender` is the request channel when this process owns the instance;
/// with `None` (another mode, or no socket) the process is never resident and arms no chords. Call
/// once, after the settings are loaded. Returns whether the process is resident now (its keeper
/// window is open), which a `--background` launch needs: with no window of its own it would
/// otherwise have nothing to wait on.
pub fn init(cx: &mut App, sender: Option<RequestSender>) -> bool {
    cx.set_global(Lifecycle::default());
    let Some(sender) = sender.filter(|_| supported() && picker::active().is_none()) else {
        return false;
    };
    match resident::start(sender) {
        Ok(()) => cx.global_mut::<Lifecycle>().hotkeys = true,
        Err(error) => tracing::warn!(error, "could not start the resident thread"),
    }
    sync(cx);
    migrate(cx);
    cx.observe_global::<Settings>(sync).detach();
    is_resident(cx)
}

/// Whether the process is resident now: the setting is on and the keeper is open. The last main
/// window's close then closes the auxiliary windows and nothing more.
pub fn is_resident(cx: &App) -> bool {
    cx.try_global::<Lifecycle>()
        .is_some_and(|lifecycle| lifecycle.keeper.is_some())
        && wanted(cx)
        && picker::active().is_none()
}

/// True when every open window is the keeper (or there is none): the last window of ours closed.
pub fn only_keeper_left(cx: &App) -> bool {
    let keeper = cx
        .try_global::<Lifecycle>()
        .and_then(|lifecycle| lifecycle.keeper);
    cx.windows().iter().all(|window| Some(*window) == keeper)
}

/// Opens the keeper window, once.
fn open_keeper(cx: &mut App) {
    if cx.global::<Lifecycle>().keeper.is_some() {
        return;
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(1.0), px(1.0)),
        ))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    match cx.open_window(options, |_, cx| cx.new(|_| Keeper)) {
        Ok(handle) => cx.global_mut::<Lifecycle>().keeper = Some(handle.into()),
        Err(error) => tracing::error!(%error, "could not open the keeper window"),
    }
}

/// The chord the setting holds, or the default Win+Shift+E (Y5) when it holds none.
fn shortcut_hotkey(settings: &Settings) -> Option<Hotkey> {
    global_shortcut::parse_chord(global_shortcut::chord_or_default(
        settings.dynamic(SHORTCUT_SETTING),
    ))
}

/// Brings the hotkey thread, the Run value and the keeper in line with the settings.
pub fn sync(cx: &mut App) {
    if !cx.has_global::<Lifecycle>() || !cx.global::<Lifecycle>().hotkeys {
        return;
    }
    let settings = Settings::get(cx);
    let win_e = settings
        .bool_of(WIN_E_SETTING)
        .then(|| global_shortcut::parse_chord("platform-e"))
        .flatten();
    let chords = (win_e, shortcut_hotkey(settings));
    let resident = wanted(cx);
    let lifecycle = cx.global_mut::<Lifecycle>();
    let chords_changed = lifecycle.chords != Some(chords);
    // Only a change made while running (the Settings toggle) writes the Run value; the startup
    // sync never does, so a dev build cannot replace the installer's entry with its own path.
    let run_changed = lifecycle.run_value.is_some_and(|was| was != resident);
    lifecycle.chords = Some(chords);
    lifecycle.run_value = Some(resident);
    if chords_changed {
        resident::set_chords(chords.0, chords.1);
    }
    if resident {
        open_keeper(cx);
    }
    if run_changed {
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = integration::set_resident_run(resident) {
                    tracing::warn!(error, "could not update the sign-in entry");
                }
            })
            .detach();
    }
}

/// The system integrations a running app keeps up (Y5 S4), for the one instance: the folder
/// handler gains what newer versions write, and the AutoPlay choice is applied at start and each
/// time the user changes it.
pub fn keep_integrations(cx: &mut App) {
    let mut wanted = on_arrival(cx);
    let mut earlier = Some(cx.background_spawn(async move {
        integration::refresh_folder_handler();
        autoplay::keep(wanted);
    }));
    cx.observe_global::<Settings>(move |cx| {
        let now = on_arrival(cx);
        if now == wanted {
            return;
        }
        wanted = now;
        // One after the other, in the order the choices were made.
        let before = earlier.take();
        earlier = Some(cx.background_spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            if let Err(error) = autoplay::choose(now) {
                tracing::warn!(error, "could not change what AutoPlay does");
            }
        }));
    })
    .detach();
}

/// The setting "When a phone or drive is connected".
pub fn on_arrival(cx: &App) -> autoplay::OnArrival {
    cx.try_global::<Settings>()
        .map_or(autoplay::OnArrival::Windows, |settings| {
            autoplay::OnArrival::from_setting(settings.choice_of(ON_ARRIVAL_SETTING))
        })
}

/// The settings key of the AutoPlay choice.
pub const ON_ARRIVAL_SETTING: &str = "devices.on_arrival";

/// Undoes the X2 and X3 integrations once (idempotent): Explorer's Win+E redirect goes back as it
/// was and the setting keeps the user's choice, and the old agent's Run value is removed.
fn migrate(cx: &mut App) {
    // A tagged debug instance (scratch profile) leaves the real registry alone.
    if !crate::platform::single_instance::debug_instance_tag().is_empty() {
        return;
    }
    cx.spawn(async move |cx| {
        let migrated = cx
            .background_executor()
            .spawn(async { integration::migrate_legacy() })
            .await;
        if migrated.win_e {
            cx.update(|cx| Settings::set(cx, WIN_E_SETTING, SettingValue::Bool(true)))
                .ok();
        }
    })
    .detach();
}
