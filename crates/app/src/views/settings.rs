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

//! The Settings window (`r10-everyday.md` 8.2 and 8.3), in an auxiliary window of its own.
//!
//! Every row is drawn from the [`SETTINGS`] table: a switch for a yes or no, a segmented control
//! for two to four choices, a menu for more, a stepper for a number. A change goes to
//! [`Settings::set`] at once; there is no OK or Cancel. The left column holds the "Find a
//! setting" field and the sections; typing filters the rows of every section by label, help and
//! option names, and the section list then shows only the sections with matches and how many.
//!
//! The row logic ([`matches`], [`rows_of`], [`sections_with_matches`], [`stepped_int`]) is pure
//! and tested without a window. Nothing here touches a disk; the settings save in the
//! background.
//!
//! Sections the table does not fill: Keyboard (a static list of the shortcuts the keymap binds,
//! kept by hand next to `keymap.rs`), Advanced's actions, and About. Extensions appears with M8.

use std::cell::Cell;
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Action, AnimationExt, AnyElement, AnyWindowHandle, App, Bounds, ClickEvent, ClipboardItem,
    Context, Div, FocusHandle, Focusable, Global, IntoElement, KeyDownEvent, Pixels, Render,
    SharedString, Stateful, Subscription, Transformation, WeakEntity, Window, canvas, div, point,
    prelude::*, px, radians, relative, size, svg, transparent_black,
};

use crate::assets::icon;
use crate::components::menu::{CloseReason, MenuItem, MenuSlot};
use crate::keymap;
use crate::keymap::workspace::{FocusNext, FocusPrev};
use crate::keymap::{BUTTON, SETTINGS_SECTIONS, SETTINGS_SEGMENTS, SETTINGS_WINDOW};
use crate::keymap::{controls, settings as keys};
use crate::platform::global_shortcut;
use crate::platform::integration::{self, Toggle};
use crate::platform::resident;
use crate::state::device_access::DeviceAccess;
use crate::state::keybinds::{self, Saved};
use crate::state::settings::{SETTINGS, Section, SettingDef, SettingKind, SettingValue, Settings};
use crate::state::storage::{self, Kind as StorageKind};
use crate::theme::{
    Colors, Glyph, Theme, metrics, motion,
    scale::{radius, size as sizes, space, text},
};
use crate::views::aux_window::{self, AuxOptions};
use crate::views::log_console::mix;

/// The key the window's bounds are saved under.
mod accent;

const BOUNDS_KEY: &str = "window.settings";
/// The environment variable that opens the window on a section at startup (debug builds only):
/// `<section key>[:<search text>]`.
pub const OPEN_ENV: &str = "DISK_ATLAS_OPEN_SETTINGS";

/// Size the window first opens at.
const WINDOW_SIZE: (f32, f32) = (900., 660.);
/// Smallest size of the window.
const MIN_SIZE: (f32, f32) = (640., 420.);
/// Width of the left column.
const LIST_WIDTH: Pixels = px(200.);
/// The narrowest a setting's label and description get before its control wraps below them.
const LABEL_MIN_WIDTH: Pixels = px(180.);

/// Height of one row of settings.
const ROW_HEIGHT: Pixels = px(56.);
/// Width of the switch's track.
const SWITCH_WIDTH: Pixels = px(40.);
/// Height of the switch's track.
const SWITCH_HEIGHT: Pixels = px(22.);
/// Side of the switch's thumb.
const SWITCH_THUMB: Pixels = px(16.);
/// Side of the glyph before a section's name.
const SECTION_GLYPH: Pixels = px(16.);
/// Most bytes the search text holds.
const MAX_QUERY_BYTES: usize = 100;
/// How many steps a stepper takes to cross its range, roughly.
const STEPS_ACROSS: u64 = 32;

// ---------------------------------------------------------------------------------------------
// What the sections hold. Pure.

/// The sections in the window, in order. Extensions is not here: it appears with M8.
///
/// Y1 U1: seven pages and Quick Look. Browsing is "Files and folders" (folder sizes and copying
/// settings moved into it), Advanced is "Storage and cache".
pub const SECTIONS: [Section; 8] = [
    Section::General,
    Section::Appearance,
    Section::Browsing,
    Section::QuickLook,
    Section::Keyboard,
    Section::Disks,
    Section::Advanced,
    Section::About,
];

/// A section's name.
pub const fn section_name(section: Section) -> &'static str {
    match section {
        Section::General => "General",
        Section::Appearance => "Appearance",
        Section::Browsing => "Files and folders",
        Section::FolderSizes => "Folder sizes",
        Section::Disks => "Disks and writing",
        Section::QuickLook => "Quick Look",
        Section::Copying => "Copying",
        Section::Keyboard => "Keyboard",
        Section::Extensions => "Extensions",
        Section::Advanced => "Storage and cache",
        Section::About => "About",
    }
}

/// The word that names a section in `DISK_ATLAS_OPEN_SETTINGS`.
pub const fn section_key(section: Section) -> &'static str {
    match section {
        Section::General => "general",
        Section::Appearance => "appearance",
        Section::Browsing => "browsing",
        Section::FolderSizes => "folder_sizes",
        Section::Disks => "disks",
        Section::QuickLook => "quick_look",
        Section::Copying => "copying",
        Section::Keyboard => "keyboard",
        Section::Extensions => "extensions",
        Section::Advanced => "storage",
        Section::About => "about",
    }
}

/// The section a key word names.
pub fn section_from_key(word: &str) -> Option<Section> {
    let word = word.trim().to_lowercase();
    let word = match word.as_str() {
        "folder_sizes" | "copying" => "browsing".to_owned(),
        "advanced" => "storage".to_owned(),
        _ => word,
    };
    SECTIONS
        .iter()
        .copied()
        .find(|section| section_key(*section) == word)
}

/// The glyph before a section's name. The legend's kind glyphs are the only ones there are
/// today; they are drawn in `ink2`, not in their tints.
const fn section_glyph(section: Section) -> Glyph {
    match section {
        Section::General => Glyph::Application,
        Section::Appearance => Glyph::Picture,
        Section::Browsing => Glyph::Folder,
        Section::FolderSizes => Glyph::Archive,
        Section::Disks => Glyph::DiskImage,
        Section::QuickLook => Glyph::Movie,
        Section::Copying => Glyph::Document,
        Section::Keyboard => Glyph::Code,
        Section::Extensions | Section::Advanced => Glyph::Font,
        Section::About => Glyph::Other,
    }
}

/// Focus-handle ids of the seven label name buttons, by colour number.
const LABEL_IDS: [&str; 8] = [
    "label.0", "label.1", "label.2", "label.3", "label.4", "label.5", "label.6", "label.7",
];

/// One shortcut of the Keyboard section.
struct Shortcut {
    /// The keys, comma separated; "Ctrl" reads "Cmd" on macOS.
    keys: &'static str,
    action: &'static str,
}

/// A group of shortcuts.
struct ShortcutGroup {
    name: &'static str,
    shortcuts: &'static [Shortcut],
}

const fn shortcut(keys: &'static str, action: &'static str) -> Shortcut {
    Shortcut { keys, action }
}

/// The keys that cannot be changed: the arrows and the keys of a panel's own text fields. The
/// keys a person can change are the commands of `state::keybinds`, listed above these.
static KEYBOARD: &[ShortcutGroup] = &[ShortcutGroup {
    name: "Fixed keys",
    shortcuts: &[
        shortcut(
            "Up, Down, Home, End, Page Up, Page Down",
            "Move the selection",
        ),
        shortcut("Backspace", "Go to the enclosing folder"),
        shortcut(
            "Down, Enter",
            "From the search field, go to the first result",
        ),
        shortcut("Escape", "Leave the search"),
        shortcut(
            "Ctrl+Tab, Ctrl+Shift+Tab",
            "Next tab, previous tab (the Quick Look panel's, while it is open)",
        ),
        shortcut("Ctrl+G", "Go to a byte"),
        shortcut(
            "Menu key, Shift+F10",
            "Open the menu of the item under the cursor",
        ),
        shortcut("Escape, Ctrl+W", "Close Settings or Quick Look"),
    ],
}];

/// One of the buttons of the Advanced section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    OpenSettingsFile,
    OpenCacheFolder,
    OpenLog,
    ResetAll,
    SyncPinned,
    Quit,
}

/// An action of the Advanced section: its label, what it does, and its button.
struct ActionDef {
    act: Act,
    section: Section,
    label: &'static str,
    help: &'static str,
    button: &'static str,
}

const ACTIONS: [ActionDef; 6] = [
    ActionDef {
        act: Act::OpenSettingsFile,
        section: Section::Advanced,
        label: "Open the settings file",
        help: "Show the plain-text file these settings are kept in",
        button: "Open",
    },
    ActionDef {
        act: Act::OpenCacheFolder,
        section: Section::Advanced,
        label: "Open the cache folder",
        help: "Show the folder where saved search indexes are kept",
        button: "Open",
    },
    ActionDef {
        act: Act::OpenLog,
        section: Section::Advanced,
        label: "Open the log",
        help: "Show recent log lines, with filters and find",
        button: "Open",
    },
    ActionDef {
        act: Act::ResetAll,
        section: Section::Advanced,
        label: "Reset every setting\u{2026}",
        help: "Put every setting in this window back to its default. Saved places and window positions stay",
        button: "Reset\u{2026}",
    },
    ActionDef {
        act: Act::SyncPinned,
        section: Section::Browsing,
        label: "Sync pinned folders now",
        help: "Add the folders your system's file manager pins and look for cloud places again. Nothing is removed",
        button: "Sync",
    },
    ActionDef {
        act: Act::Quit,
        section: Section::General,
        label: "Quit Disk Atlas\u{2026}",
        help: "Close every window and stop Disk Atlas, including the part that keeps running in the background",
        button: "Quit\u{2026}",
    },
];

/// What Quit asks before it quits.
const QUIT_QUESTION: &str = if cfg!(windows) {
    "Quit Disk Atlas? Indexing stops, and Win+E and the global shortcut do nothing until you start Disk Atlas again."
} else {
    "Quit Disk Atlas? Indexing stops until you start Disk Atlas again."
};

/// The lines of the About section.
fn about_lines() -> [String; 4] {
    [
        format!("Disk Atlas, version {}", env!("CARGO_PKG_VERSION")),
        "Free software, GPL-3.0-or-later.".to_owned(),
        "The text is set in Atkinson Hyperlegible Next, under the SIL Open Font License."
            .to_owned(),
        "Disk Atlas never writes to a disk it reads itself.".to_owned(),
    ]
}

/// True when every word of `query` is somewhere in `haystack`, whatever the case.
fn contains_all(haystack: &str, query: &str) -> bool {
    let haystack = haystack.to_lowercase();
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// True for a setting the window shows on this platform.
fn is_shown(def: &SettingDef) -> bool {
    !matches!(def.kind, SettingKind::Hidden)
        // The accent has a block of its own (`accent.rs`).
        && def.key != "accent"
        && def.platforms.here()
        && def.section != Section::Extensions
}

/// True when `def` answers `query`: every word of it is in the label, the help line or an option
/// name. An empty query matches everything.
pub fn matches(def: &SettingDef, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let mut haystack = format!("{} {}", def.label, def.help);
    if let SettingKind::Choice { options, .. } = def.kind {
        for (_, label) in options {
            haystack.push(' ');
            haystack.push_str(label);
        }
    }
    contains_all(&haystack, query)
}

/// The settings of `section` the window shows for `query`, in table order.
pub fn rows_of(section: Section, query: &str) -> Vec<&'static SettingDef> {
    SETTINGS
        .iter()
        .filter(|def| def.section == section && is_shown(def) && matches(def, query))
        .collect()
}

/// The groups of fixed shortcuts that answer `query`, each with only the shortcuts that do.
fn shortcuts_for(query: &str) -> Vec<(&'static str, Vec<&'static Shortcut>)> {
    KEYBOARD
        .iter()
        .filter_map(|group| {
            let found: Vec<&Shortcut> = group
                .shortcuts
                .iter()
                .filter(|s| contains_all(&format!("{} {} {}", group.name, s.keys, s.action), query))
                .collect();
            (!found.is_empty()).then_some((group.name, found))
        })
        .collect()
}

/// True when `command` answers `query` by its group, its label or any of the chords it has now
/// (`chords`) or ships with.
fn command_matches(command: &keybinds::Command, chords: &[String], query: &str) -> bool {
    let mut haystack = format!("{} {}", command.group, command.label);
    for chord in chords
        .iter()
        .map(String::as_str)
        .chain(
            keybinds::defaults_for(command, keybinds::active())
                .iter()
                .map(String::as_str),
        )
    {
        haystack.push(' ');
        haystack.push_str(&keybinds::display(chord, false));
    }
    contains_all(&haystack, query)
}

/// The commands of each group that answer `query`, in table order.
fn commands_for(
    query: &str,
    saved_of: &dyn Fn(&str) -> keybinds::Saved,
) -> Vec<(&'static str, Vec<&'static keybinds::Command>)> {
    let mut groups: Vec<(&'static str, Vec<&'static keybinds::Command>)> = Vec::new();
    for command in keybinds::COMMANDS {
        let chords = keybinds::chords(command, &saved_of(command.id));
        if !command_matches(command, &chords, query) {
            continue;
        }
        match groups.iter_mut().find(|(name, _)| *name == command.group) {
            Some((_, list)) => list.push(command),
            None => groups.push((command.group, vec![command])),
        }
    }
    groups
}

/// The actions of the Advanced section that answer `query`.
fn actions_for(section: Section, query: &str) -> Vec<&'static ActionDef> {
    ACTIONS
        .iter()
        .filter(|a| a.section == section)
        .filter(|a| contains_all(&format!("{} {}", a.label, a.help), query))
        .collect()
}

/// True when the About text answers `query`.
fn about_matches(query: &str) -> bool {
    contains_all(&about_lines().join(" "), query)
}

/// The words the permission row answers to in the search.
const PERMISSION_WORDS: &str =
    "Permission to read disks Allow Always allow Remove permission administrator";

/// True when the permission row is shown for `query` on this platform.
fn permission_matches(query: &str) -> bool {
    (cfg!(windows) || cfg!(target_os = "linux")) && contains_all(PERMISSION_WORDS, query)
}

/// The id the key recorder uses while it records the global shortcut, and the settings key the
/// chord is kept under (a hidden entry of the `system.` family).
const GLOBAL_SHORTCUT: &str = "system.global_shortcut";

/// The words the global shortcut row answers to in the search.
const SHORTCUT_WORDS: &str = "System integration Global shortcut Bring Disk Atlas forward from any program with a key combination";

/// True on systems that have the global shortcut row (macOS hides it until the agent is signed).
const fn shortcut_available() -> bool {
    cfg!(windows) || cfg!(target_os = "linux")
}

/// True when the global shortcut row is shown for `query`.
fn shortcut_matches(query: &str) -> bool {
    shortcut_available() && contains_all(SHORTCUT_WORDS, query)
}

/// A switch of the "System integration" group. Its state is the system's, not the settings file's.
struct IntegrationDef {
    toggle: Toggle,
    label: &'static str,
    help: &'static str,
}

const INTEGRATIONS: [IntegrationDef; 3] = [
    IntegrationDef {
        toggle: Toggle::Folders,
        label: "Open folders with Disk Atlas",
        help: "Folders that other apps open, and Open on a folder in the system's file manager, open here",
    },
    IntegrationDef {
        toggle: Toggle::WinE,
        label: "Win+E opens Disk Atlas",
        help: "The Windows key and E open Disk Atlas instead of File Explorer",
    },
    IntegrationDef {
        toggle: Toggle::Portal,
        label: "Use Disk Atlas for file dialogs",
        help: "Other apps' Open and Save dialogs use Disk Atlas. Takes effect after you sign out and in",
    },
];

/// The switches of the group that this system has and `query` finds.
fn integration_rows(query: &str) -> Vec<&'static IntegrationDef> {
    INTEGRATIONS
        .iter()
        .filter(|def| def.toggle.available())
        .filter(|def| {
            contains_all(
                &format!("System integration {} {}", def.label, def.help),
                query,
            )
        })
        .collect()
}

/// Whether the "Kept on disk" group answers `query`.
fn storage_matches(query: &str) -> bool {
    contains_all(
        "Kept on disk storage cache temporary files clear thumbnails staged copies saved indexes logs",
        query,
    )
}

/// True when the accent block answers `query`.
fn accent_matches(query: &str) -> bool {
    query.trim().is_empty()
        || contains_all(
            "accent colour color swatch picker hue hex custom selection",
            query,
        )
}

/// How many things of `section` answer `query`.
pub fn count_in(section: Section, query: &str) -> usize {
    let own = rows_of(section, query).len();
    own + match section {
        Section::Keyboard => {
            let defaults = |_: &str| keybinds::Saved::Default;
            shortcuts_for(query)
                .iter()
                .map(|(_, s)| s.len())
                .sum::<usize>()
                + commands_for(query, &defaults)
                    .iter()
                    .map(|(_, c)| c.len())
                    .sum::<usize>()
        }
        Section::Advanced => {
            actions_for(section, query).len() + usize::from(storage_matches(query))
        }
        Section::Browsing => actions_for(section, query).len(),
        Section::About => usize::from(about_matches(query)),
        Section::Appearance => usize::from(accent_matches(query)),
        Section::Disks => usize::from(permission_matches(query)),
        Section::General => {
            integration_rows(query).len()
                + usize::from(shortcut_matches(query))
                + actions_for(Section::General, query).len()
        }
        _ => 0,
    }
}

/// The sections the left column lists for `query`, with how many things of each match. With no
/// query, every section.
pub fn sections_with_matches(query: &str) -> Vec<(Section, usize)> {
    let searching = !query.trim().is_empty();
    SECTIONS
        .iter()
        .map(|section| (*section, count_in(*section, query)))
        .filter(|(_, count)| !searching || *count > 0)
        .collect()
}

/// How far one step of a stepper over `min..=max` goes: about 1/32 of the range, a power of two.
fn step_size(min: i64, max: i64) -> i64 {
    let span = u64::try_from(max.saturating_sub(min)).unwrap_or(0);
    i64::try_from((span / STEPS_ACROSS).max(1).next_power_of_two()).unwrap_or(1)
}

/// `current` moved one step up (`delta` > 0) or down, kept inside `min..=max`.
pub fn stepped_int(min: i64, max: i64, current: i64, delta: i64) -> i64 {
    let step = step_size(min, max);
    current
        .saturating_add(delta.signum().saturating_mul(step))
        .clamp(min, max)
}

/// The section and search text `DISK_ATLAS_OPEN_SETTINGS` asks for: `section[:search text]`.
pub fn parse_request(text: &str) -> (Option<Section>, String) {
    let (word, query) = text.split_once(':').unwrap_or((text, ""));
    (section_from_key(word), query.trim().to_owned())
}

/// `text` as one line of search text, cut to [`MAX_QUERY_BYTES`] on a char boundary.
fn clean_query(text: &str, room: usize) -> String {
    let mut out = String::new();
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        if out.len() + ch.len_utf8() > room {
            break;
        }
        out.push(ch);
    }
    out
}

/// The folder saved search indexes live in, without its `index` leaf; `None` when the variables
/// it comes from are missing.
fn cache_folder() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows) {
        Some(PathBuf::from(var("LOCALAPPDATA")?).join("DiskAtlas"))
    } else if cfg!(target_os = "macos") {
        Some(
            PathBuf::from(var("HOME")?)
                .join("Library")
                .join("Caches")
                .join("DiskAtlas"),
        )
    } else {
        let xdg = var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        let base = match xdg {
            Some(xdg) => xdg,
            None => PathBuf::from(var("HOME")?).join(".cache"),
        };
        Some(base.join("disk-atlas"))
    }
}

/// Puts every setting of `section` that the window shows back to its default.
pub fn reset_section(cx: &mut App, section: Section) {
    for def in SETTINGS
        .iter()
        .filter(|def| def.section == section && is_shown(def))
    {
        Settings::reset(cx, def.key);
    }
}

/// Puts every setting the window shows back to its default.
pub fn reset_all(cx: &mut App) {
    for def in SETTINGS.iter().filter(|def| is_shown(def)) {
        Settings::reset(cx, def.key);
    }
    reset_keys(cx);
}

/// Puts every command back on its own keys.
fn reset_keys(cx: &mut App) {
    for command in keybinds::COMMANDS {
        Settings::set_dynamic(cx, &keybinds::setting_key(command.id), None);
    }
    keymap::reload(cx);
}

// ---------------------------------------------------------------------------------------------
// The one window.

/// Row `index` of a menu was chosen. Dispatched to the control that opened the menu.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = settings_menu, no_json)]
struct Pick {
    index: usize,
}

/// The open Settings window, so a second request brings it forward.
#[derive(Default)]
struct SettingsSlot {
    handle: Option<AnyWindowHandle>,
    view: Option<WeakEntity<SettingsView>>,
}

impl Global for SettingsSlot {}

/// Opens the Settings window, or brings the open one to the front.
pub fn open(cx: &mut App) {
    show(cx, None, "");
}

/// [`open`], on `section` and with `query` in the search field when given.
pub fn show(cx: &mut App, section: Option<Section>, query: &str) {
    let live = cx
        .try_global::<SettingsSlot>()
        .and_then(|slot| slot.handle.zip(slot.view.clone()))
        .filter(|(handle, _)| cx.windows().contains(handle));
    if let Some((handle, view)) = live {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        view.update(cx, |view, cx| view.apply_request(section, query, cx))
            .ok();
        return;
    }
    let options = AuxOptions {
        bounds_key: BOUNDS_KEY,
        title: "Settings".into(),
        size: size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)),
        min_size: size(px(MIN_SIZE.0), px(MIN_SIZE.1)),
        cascade: false,
        minimizable: true,
        pin_setting: None,
        full_screen: false,
    };
    let query = query.to_owned();
    match aux_window::open(options, cx, move |_, cx| {
        let view = cx.new(|cx| SettingsView::new(section, &query, cx));
        cx.default_global::<SettingsSlot>().view = Some(view.downgrade());
        view
    }) {
        Ok(handle) => cx.default_global::<SettingsSlot>().handle = Some(handle),
        Err(error) => tracing::error!(%error, "could not open the Settings window"),
    }
}

/// Debug builds: opens the window as `DISK_ATLAS_OPEN_SETTINGS` asks, for screenshots. Call it
/// once, after the main window is up.
pub fn open_from_env(cx: &mut App) {
    if !cfg!(debug_assertions) {
        return;
    }
    if let Ok(request) = std::env::var(OPEN_ENV) {
        let (section, query) = parse_request(&request);
        show(cx, section, &query);
    }
}

/// The keys the integration switches' transitions are filed under.
const INTEGRATION_KEYS: [&str; 3] = [
    "integration_folders",
    "integration_wine",
    "integration_portal",
];

/// One control's last change, which its transition draws.
#[derive(Clone, Copy)]
struct Moved {
    at: Instant,
    id: u64,
    /// The choice it left; a switch has none.
    from: Option<&'static str>,
}

/// Where one system-integration switch stands.
#[derive(Default)]
struct IntegrationState {
    /// What the system says; `None` until it was asked.
    on: Option<bool>,
    /// A change is being made in the background.
    pending: bool,
    /// Why the last change failed.
    error: Option<SharedString>,
}

/// Where the global shortcut change stands.
#[derive(Default)]
struct ShortcutState {
    /// A change is waiting for the hotkey thread's answer.
    pending: bool,
    /// Why the last change failed.
    error: Option<SharedString>,
}

/// The body of the Settings window.
pub struct SettingsView {
    /// Holds the focus when the window opens; the root's key context lives here.
    focus: FocusHandle,
    search_focus: FocusHandle,
    sections_focus: FocusHandle,
    section_reset_focus: FocusHandle,
    action_focus: [FocusHandle; 6],
    /// Storage and cache: the size of each kind (`None` until counted), the Clear buttons (one
    /// per kind, then Clear all), and the question before Clear all.
    storage: [Option<u64>; 4],
    storage_started: bool,
    storage_busy: bool,
    storage_focus: [FocusHandle; 5],
    confirm_clear_all: bool,
    /// Remove permission and Always allow.
    permission_focus: [FocusHandle; 2],
    /// The switches of "System integration", in [`Toggle::ALL`] order.
    integration: [IntegrationState; 3],
    integration_focus: [FocusHandle; 3],
    /// The global shortcut row.
    shortcut: ShortcutState,
    /// Its Change (or Set), Reset and Copy buttons.
    shortcut_focus: [FocusHandle; 3],
    query: String,
    section: Section,
    /// One tab stop per setting, made when its row is first drawn.
    controls: HashMap<&'static str, FocusHandle>,
    /// The Reset button of each setting.
    resets: HashMap<&'static str, FocusHandle>,
    /// Where each setting's menu button was last drawn, for placing its menu.
    anchors: HashMap<&'static str, Rc<Cell<Bounds<Pixels>>>>,
    menu: MenuSlot,
    /// Whose menu is open.
    menu_key: Option<&'static str>,
    /// "Reset every setting" has been asked once and waits for its answer.
    confirm_reset_all: bool,
    /// "Quit Disk Atlas" has been asked once and waits for its answer.
    confirm_quit: bool,
    /// The last change of each control, for its transition: when, which change, and the choice it
    /// left.
    moved: HashMap<&'static str, Moved>,
    /// Counts changes of a control, so each gets its own animation.
    moves: u64,
    /// What the content area last changed by: when, and whether the section changed (slides)
    /// or only the filter (fades).
    content_moved: Option<(Instant, u64, bool)>,
    /// The command whose new key is being recorded (Keyboard section).
    recording: Option<&'static str>,
    /// Why the last recorded key was refused, and for which command.
    key_notice: Option<(&'static str, SharedString)>,
    /// When the notice or the prompt last changed, for its fade.
    key_moved: Option<(Instant, u64)>,
    /// The Change and Reset button of each command.
    key_focus: HashMap<&'static str, (FocusHandle, FocusHandle)>,
    /// Takes every key while one is being recorded, so a bound key is recorded, not run.
    recorder: Option<Subscription>,
    /// The label whose name is being typed (Appearance), with the text so far.
    label_edit: Option<(u8, crate::state::rename::RenameEdit)>,
    /// Accent picker: the hex being typed, the colour as hue/saturation/value, what is dragged,
    /// and where the square and the strip were last drawn.
    hex_edit: Option<crate::state::rename::RenameEdit>,
    accent_hsv: Option<(f32, f32, f32)>,
    accent_drag: Option<accent::AccentDrag>,
    accent_square: Rc<Cell<Bounds<Pixels>>>,
    accent_strip: Rc<Cell<Bounds<Pixels>>>,
    /// One tab stop per theme card, made when the card is first drawn.
    theme_focus: HashMap<String, FocusHandle>,
    /// The Open themes folder button.
    themes_folder_focus: FocusHandle,
    /// The Choose folder button of the custom start folder.
    start_folder_focus: FocusHandle,
    /// The theme just picked: which, which pick, and when (for the card outline fade).
    theme_picked: Option<(String, u64, Instant)>,
    /// Rows added by tests, to draw kinds the table has none of.
    #[cfg(test)]
    extra: Vec<&'static SettingDef>,
    _settings: Subscription,
    _access: Subscription,
    _themes: Subscription,
}

impl SettingsView {
    fn new(section: Option<Section>, query: &str, cx: &mut Context<Self>) -> Self {
        let this = Self::build(section, query, cx);
        this.read_integration(cx);
        this
    }

    fn build(section: Option<Section>, query: &str, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            search_focus: cx.focus_handle().tab_stop(true),
            sections_focus: cx.focus_handle().tab_stop(true),
            section_reset_focus: cx.focus_handle().tab_stop(true),
            action_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            storage: [None; 4],
            storage_started: false,
            storage_busy: false,
            storage_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            confirm_clear_all: false,
            permission_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            integration: Default::default(),
            integration_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            shortcut: ShortcutState::default(),
            shortcut_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            query: clean_query(query, MAX_QUERY_BYTES),
            section: section.unwrap_or(Section::General),
            controls: HashMap::new(),
            resets: HashMap::new(),
            anchors: HashMap::new(),
            menu: MenuSlot::default(),
            menu_key: None,
            confirm_reset_all: false,
            confirm_quit: false,
            moved: HashMap::new(),
            moves: 0,
            content_moved: None,
            recording: None,
            key_notice: None,
            key_moved: None,
            key_focus: HashMap::new(),
            recorder: None,
            label_edit: None,
            hex_edit: None,
            accent_hsv: None,
            accent_drag: None,
            accent_square: Rc::default(),
            accent_strip: Rc::default(),
            theme_focus: HashMap::new(),
            themes_folder_focus: cx.focus_handle().tab_stop(true),
            start_folder_focus: cx.focus_handle().tab_stop(true),
            theme_picked: None,
            #[cfg(test)]
            extra: Vec::new(),
            _settings: cx.observe_global::<Settings>(|_, cx| cx.notify()),
            _access: cx.observe_global::<DeviceAccess>(|_, cx| cx.notify()),
            _themes: cx.observe_global::<crate::theme::Library>(|_, cx| cx.notify()),
        }
    }

    /// Asks the system, in the background, where each integration switch stands.
    fn read_integration(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let states = cx
                .background_executor()
                .spawn(async { Toggle::ALL.map(integration::is_enabled) })
                .await;
            this.update(cx, |this, cx| {
                for (state, on) in this.integration.iter_mut().zip(states) {
                    if !state.pending {
                        state.on = Some(on);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Flips one integration switch: the change runs in the background, the switch shows it is
    /// waiting, and an error stays under the row.
    fn toggle_integration(&mut self, toggle: Toggle, cx: &mut Context<Self>) {
        let slot = toggle.index();
        let state = &mut self.integration[slot];
        let Some(on) = state.on else { return };
        if state.pending {
            return;
        }
        state.pending = true;
        state.error = None;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let (result, now) = cx
                .background_executor()
                .spawn(async move {
                    let result = integration::set_enabled(toggle, !on);
                    (result, integration::is_enabled(toggle))
                })
                .await;
            this.update(cx, |this, cx| {
                if now != on {
                    this.note_move(INTEGRATION_KEYS[slot], None);
                }
                let state = &mut this.integration[slot];
                state.pending = false;
                state.on = Some(now);
                state.error = result.err().map(SharedString::from);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A second request for the window: moves to `section` and fills the field.
    fn apply_request(&mut self, section: Option<Section>, query: &str, cx: &mut Context<Self>) {
        if let Some(section) = section {
            self.section = section;
        }
        if !query.is_empty() || section.is_some() {
            self.query = clean_query(query, MAX_QUERY_BYTES);
        }
        cx.notify();
    }

    /// The section the right side shows: the chosen one, or the first with a match while it has
    /// none.
    fn current_section(&self) -> Section {
        let shown = sections_with_matches(&self.query);
        if shown.iter().any(|(section, _)| *section == self.section) {
            self.section
        } else {
            shown.first().map_or(self.section, |(section, _)| *section)
        }
    }

    fn control_focus(&mut self, key: &'static str, cx: &mut Context<Self>) -> FocusHandle {
        self.controls
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    fn reset_focus(&mut self, key: &'static str, cx: &mut Context<Self>) -> FocusHandle {
        self.resets
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    fn anchor(&mut self, key: &'static str) -> Rc<Cell<Bounds<Pixels>>> {
        Rc::clone(
            self.anchors
                .entry(key)
                .or_insert_with(|| Rc::new(Cell::new(Bounds::default()))),
        )
    }

    // Changes ----------------------------------------------------------------------------------

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if query != self.query {
            self.moves += 1;
            self.content_moved = Some((Instant::now(), self.moves, false));
        }
        self.query = query;
        cx.notify();
    }

    fn select_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if section != self.section {
            self.moves += 1;
            self.content_moved = Some((Instant::now(), self.moves, true));
        }
        self.section = section;
        cx.notify();
    }

    // Keyboard ---------------------------------------------------------------------------------

    fn saved_keys(cx: &App) -> HashMap<&'static str, Saved> {
        let settings = Settings::get(cx);
        keybinds::COMMANDS
            .iter()
            .map(|c| {
                (
                    c.id,
                    keybinds::read_saved(settings.dynamic(&keybinds::setting_key(c.id))),
                )
            })
            .collect()
    }

    fn stop_recording(&mut self) {
        self.recording = None;
        self.label_edit = None;
        self.hex_edit = None;
        self.recorder = None;
    }

    // Label names ------------------------------------------------------------------------------

    /// Starts typing a new name for `colour`; every key goes to the name until Enter or Escape.
    fn start_label_edit(&mut self, colour: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        let mut edit = crate::state::rename::RenameEdit::new("");
        edit.insert(&crate::state::labels::name(colour));
        edit.select_all();
        self.label_edit = Some((colour, edit));
        let view = cx.entity().downgrade();
        let handle = window.window_handle();
        self.recorder = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            view.update(cx, |this, cx| this.label_key(keystroke, cx))
                .ok();
        }));
        cx.notify();
    }

    /// One key while a label name is being typed.
    fn label_key(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        let Some((colour, edit)) = &mut self.label_edit else {
            return;
        };
        let colour = *colour;
        let plain = !keystroke.modifiers.control && !keystroke.modifiers.platform;
        let extend = keystroke.modifiers.shift;
        match keystroke.key.as_str() {
            "escape" => self.stop_recording(),
            "enter" => {
                let typed = edit.text().to_owned();
                self.stop_recording();
                self.save_label_name(colour, &typed, cx);
            }
            "backspace" => edit.backspace(),
            "delete" => edit.delete(),
            "left" => edit.left(extend),
            "right" => edit.right(extend),
            "home" => edit.home(extend),
            "end" => edit.end(extend),
            "a" if !plain => edit.select_all(),
            _ => {
                // Windows gives Space no `key_char`, so it is read by name.
                let typed = keystroke
                    .key_char
                    .clone()
                    .or_else(|| (keystroke.key == "space").then(|| " ".to_owned()));
                if plain && let Some(typed) = &typed {
                    let selection = edit.selection();
                    if edit.text().chars().count() < crate::state::labels::MAX_NAME
                        || selection.start != selection.end
                    {
                        edit.insert(typed);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Stores `typed` as the name of `colour`; empty or the default goes back to the default.
    fn save_label_name(&mut self, colour: u8, typed: &str, cx: &mut Context<Self>) {
        let name = crate::state::labels::clean_name(typed)
            .filter(|n| Some(n.as_str()) != crate::state::labels::default_name(colour));
        Settings::set_dynamic(cx, &crate::state::labels::name_key(colour), name);
        cx.notify();
    }

    /// Chooses the theme `id` for `slot`. A theme for the other slot also switches the
    /// Light/Dark choice, so the pick shows at once.
    fn pick_theme(&mut self, id: &str, slot: crate::theme::Appearance, cx: &mut Context<Self>) {
        use crate::theme::Appearance;
        Settings::set_dynamic(cx, crate::theme::slot_key(slot), Some(id.to_owned()));
        if crate::theme::Theme::get(cx).appearance != slot {
            let mode = match slot {
                Appearance::Day => "light",
                Appearance::Night => "dark",
            };
            Settings::set(cx, "theme", SettingValue::Choice(mode));
        }
        self.moves += 1;
        self.theme_picked = Some((id.to_owned(), self.moves, Instant::now()));
        cx.notify();
    }

    /// One theme card: a mini window in the theme's own colours, its name, and where it is from.
    fn render_theme_card(
        &mut self,
        index: usize,
        theme: &crate::theme::ThemeData,
        selected: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = theme.meta.id.clone();
        let slot = theme.meta.appearance;
        let focus = self
            .theme_focus
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let t = theme.colors;
        let line = |share: f32| {
            div()
                .h(metrics::THEME_CARD_LINE)
                .w(relative(share))
                .rounded_full()
                .bg(t.ink3)
        };
        let preview = div()
            .flex()
            .flex_row()
            .w_full()
            .h(metrics::THEME_CARD_PREVIEW_HEIGHT)
            .overflow_hidden()
            .rounded(radius::row())
            .border_1()
            .border_color(t.line)
            .bg(t.chrome)
            .child(
                div()
                    .flex_none()
                    .w(metrics::THEME_CARD_SIDEBAR)
                    .h_full()
                    .p(space::S4)
                    .flex()
                    .flex_col()
                    .gap(space::S4)
                    .child(line(0.9))
                    .child(line(0.6))
                    .child(line(0.75)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .m(space::S4)
                    .p(space::S4)
                    .rounded(radius::mark())
                    .bg(t.sheet)
                    .flex()
                    .flex_col()
                    .gap(space::S4)
                    .child(
                        div()
                            .h(metrics::THEME_CARD_ROW)
                            .rounded(radius::mark())
                            .bg(t.mark),
                    )
                    .child(line(0.8))
                    .child(line(0.55)),
            );
        let caption = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink)
                    .truncate()
                    .child(theme.meta.name.clone()),
            )
            .child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(if theme.meta.builtin {
                        "Built in"
                    } else {
                        "Yours"
                    }),
            );
        let pick = {
            let id = id.clone();
            cx.listener(move |this, _: &controls::Press, _, cx| this.pick_theme(&id, slot, cx))
        };
        let click = {
            let id = id.clone();
            cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    this.pick_theme(&id, slot, cx);
                }
            })
        };
        let mark = colors.mark;
        let outline = if selected { mark } else { colors.line };
        let card = div()
            .id(("settings-theme", index))
            .key_context(BUTTON)
            .track_focus(&focus)
            .flex()
            .flex_col()
            .flex_none()
            .w(metrics::THEME_CARD_WIDTH)
            .gap(space::S8)
            .p(space::S8)
            .rounded(radius::well())
            .border_1()
            .border_color(outline)
            .bg(colors.well)
            .cursor_pointer()
            .hover(|style| style.opacity(0.9))
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(colors.ink))
            })
            .on_action(pick)
            .on_click(click)
            .child(preview)
            .child(caption);
        // The outline of a card just picked fades in.
        let reduced = motion::reduced(cx);
        match &self.theme_picked {
            Some((picked, count, at))
                if *picked == id
                    && selected
                    && !reduced
                    && at.elapsed() < motion::QUICK.duration =>
            {
                card.with_animation(
                    ("settings-theme-pick", *count as usize),
                    motion::QUICK.animation(),
                    move |card, delta| {
                        card.border_color(crate::theme::colors::mix(colors.line, mark, delta))
                    },
                )
                .into_any_element()
            }
            _ => card.into_any_element(),
        }
    }

    /// The themes: a row of cards for each slot, the notes on the active theme, and the folder.
    fn render_themes(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        use crate::theme::{Appearance, Library, Theme, data};
        let library = cx
            .try_global::<Library>()
            .cloned()
            .unwrap_or_else(Library::builtins);
        let mut block = div().flex().flex_col();
        let mut slots = div().flex().flex_row().gap(space::S16).items_start();
        let mut index = 0;
        for (slot, heading, builtin) in [
            (
                Appearance::Day,
                "Used when the window is light",
                data::DAY_ID,
            ),
            (
                Appearance::Night,
                "Used when the window is dark",
                data::NIGHT_ID,
            ),
        ] {
            let chosen = Settings::get(cx)
                .dynamic(crate::theme::slot_key(slot))
                .filter(|id| {
                    library
                        .get(id)
                        .is_some_and(|theme| theme.meta.appearance == slot)
                })
                .unwrap_or(builtin)
                .to_owned();
            let mut cards = div().flex().flex_row().flex_wrap().gap(space::S12);
            for theme in library.for_slot(slot) {
                let selected = theme.meta.id == chosen;
                cards = cards.child(self.render_theme_card(index, theme, selected, colors, cx));
                index += 1;
            }
            slots = slots.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .mb(space::S8)
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .child(heading),
                    )
                    .child(cards),
            );
        }
        let active = Theme::get(cx);
        let mut notes: Vec<String> = active
            .warnings
            .iter()
            .map(|warning| format!("{}: {warning}", active.name))
            .collect();
        notes.extend(
            library
                .errors
                .iter()
                .map(|(folder, why)| format!("{folder} was not loaded: {why}")),
        );
        if !notes.is_empty() {
            block = block.child(Self::group_head("Notes on your themes", false, colors));
            for note in notes {
                block = block.child(
                    div()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .pb(space::S4)
                        .child(note),
                );
            }
        }
        let open = Self::text_button(
            "settings-themes-folder",
            "Open themes folder",
            &self.themes_folder_focus,
            colors,
            true,
            false,
        );
        let open = Self::pressable(open, cx, |_, _, cx| {
            let Some(dir) = crate::theme::library::themes_dir() else {
                return;
            };
            cx.spawn(async move |_, cx| {
                let made = dir.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = std::fs::create_dir_all(&made);
                    })
                    .await;
                let _ = cx.update(|cx| cx.open_with_system(&dir));
            })
            .detach();
        });
        // The heading and the folder button share one row; the two slots sit side by side
        // (X3 item 9).
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(Self::group_head("Themes", true, colors))
            .child(open);
        div()
            .flex()
            .flex_col()
            .child(head)
            .child(slots.mb(space::S16))
            .child(block)
    }

    /// The folder new windows open at when "Custom folder" is chosen, and the button that picks it.
    fn render_start_folder(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let label = Settings::get(cx)
            .dynamic("start.custom")
            .map_or_else(|| "No folder chosen: Home opens".to_owned(), str::to_owned);
        let button = Self::text_button(
            "settings-start-folder",
            "Choose folder\u{2026}",
            &self.start_folder_focus,
            colors,
            true,
            false,
        );
        let button = Self::pressable(button, cx, |_, _, cx| {
            let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: None,
            });
            cx.spawn(async move |_, cx| {
                if let Ok(Ok(Some(paths))) = chosen.await
                    && let Some(path) = paths
                        .into_iter()
                        .next()
                        .and_then(|path| path.to_str().map(str::to_owned))
                {
                    cx.update(|cx| Settings::set_dynamic(cx, "start.custom", Some(path)))
                        .ok();
                }
            })
            .detach();
        });
        Self::card(colors).mt(space::S12).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::S12)
                .min_h(ROW_HEIGHT)
                .py(space::S8)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .child(label),
                )
                .child(button),
        )
    }

    /// The seven label names, each a button that turns into a text entry.
    fn render_label_names(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let mut block = Self::card(colors);
        for (at, colour) in crate::state::labels::MENU_ORDER.into_iter().enumerate() {
            let id = LABEL_IDS[usize::from(colour)];
            let (change_focus, reset_focus) = self.key_handles(id, cx);
            let editing =
                self.label_edit
                    .as_ref()
                    .filter(|(c, _)| *c == colour)
                    .map(|(_, edit)| {
                        let at = edit.selection().end.min(edit.text().len());
                        let (before, after) = edit.text().split_at(at);
                        format!("{before}\u{2502}{after}")
                    });
            let custom = Settings::get(cx)
                .dynamic(&crate::state::labels::name_key(colour))
                .is_some();
            let shown = editing
                .clone()
                .unwrap_or_else(|| crate::state::labels::name(colour));
            let change = Self::text_button(
                ("settings-label", usize::from(colour)),
                shown,
                &change_focus,
                colors,
                true,
                editing.is_some(),
            );
            let change = Self::pressable(change, cx, move |this, window, cx| {
                if this.label_edit.as_ref().is_some_and(|(c, _)| *c == colour) {
                    this.stop_recording();
                    cx.notify();
                } else {
                    this.start_label_edit(colour, window, cx);
                }
            });
            let mut side = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::S8)
                .child(change);
            if custom {
                let reset = Self::text_button(
                    ("settings-label-reset", usize::from(colour)),
                    "Reset",
                    &reset_focus,
                    colors,
                    true,
                    false,
                )
                .h(sizes::CONTROL_SEGMENT)
                .bg(transparent_black())
                .border_color(transparent_black())
                .text_size(text::SMALL.size)
                .text_color(colors.ink2);
                side = side.child(Self::pressable(reset, cx, move |this, _, cx| {
                    this.stop_recording();
                    Settings::set_dynamic(cx, &crate::state::labels::name_key(colour), None);
                    cx.notify();
                }));
            }
            let dot = crate::theme::colors::label_colour(colour).unwrap_or(colors.ink3);
            let swatch = div()
                .flex_none()
                .size(crate::theme::metrics::LABEL_DOT)
                .rounded_full()
                .bg(dot)
                .border_1()
                .border_color(colors.line);
            let default = crate::state::labels::default_name(colour).unwrap_or("");
            block = block.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(space::S12)
                    .min_h(ROW_HEIGHT)
                    .py(space::S4)
                    .when(at > 0, |line| line.border_t_1().border_color(colors.line))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(space::S8)
                            .child(swatch)
                            .child(
                                div()
                                    .text_size(text::BODY.size)
                                    .text_color(colors.ink)
                                    .child(default),
                            ),
                    )
                    .child(side),
            );
        }
        div()
            .mt(space::S24)
            .flex()
            .flex_col()
            .child(Self::group_head("Label names", true, colors))
            .child(block)
    }

    fn note_key_move(&mut self) {
        self.moves += 1;
        self.key_moved = Some((Instant::now(), self.moves));
    }

    /// Starts listening for the next key as the new key of command `id`.
    fn start_recording(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        self.recording = Some(id);
        self.key_notice = None;
        self.note_key_move();
        let view = cx.entity().downgrade();
        let handle = window.window_handle();
        self.recorder = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            view.update(cx, |this, cx| this.record(keystroke, cx)).ok();
        }));
        cx.notify();
    }

    /// One key arrived while recording.
    fn record(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(id) = self.recording else { return };
        if id == GLOBAL_SHORTCUT {
            self.record_shortcut(keystroke, cx);
            return;
        }
        let Some(command) = keybinds::command(id) else {
            self.stop_recording();
            return;
        };
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.stop_recording();
            self.key_notice = None;
            self.note_key_move();
            cx.notify();
            return;
        }
        // A modifier pressed on its own is the start of a chord.
        if matches!(
            keystroke.key.as_str(),
            "shift" | "control" | "alt" | "platform" | "function"
        ) {
            return;
        }
        let Some(chord) = keybinds::chord_of(&keystroke) else {
            self.key_notice = Some((
                id,
                "Hold Ctrl, Alt or Cmd with the key, or use a function key. Escape cancels.".into(),
            ));
            self.note_key_move();
            cx.notify();
            return;
        };
        let saved = Self::saved_keys(cx);
        let saved_of = |other: &str| saved.get(other).cloned().unwrap_or(Saved::Default);
        if let Some(other) = keybinds::conflict(command, &chord, &saved_of) {
            self.key_notice = Some((
                id,
                format!(
                    "{} is already used for \u{201c}{}\u{201d}. Press another key, or Escape to cancel.",
                    keybinds::display(&chord, cfg!(target_os = "macos")),
                    other.label
                )
                .into(),
            ));
            self.note_key_move();
            cx.notify();
            return;
        }
        // The shipped key is "no change", not an override.
        let value = if keybinds::defaults_for(command, keybinds::active()) == [chord.as_str()] {
            None
        } else {
            Some(chord)
        };
        self.stop_recording();
        self.key_notice = None;
        self.note_key_move();
        Settings::set_dynamic(cx, &keybinds::setting_key(id), value);
        keymap::reload(cx);
        cx.notify();
    }

    // Global shortcut ---------------------------------------------------------------------------

    /// The chord in force: the saved one, or the default Win+Shift+E (Y5).
    fn shortcut_chord(cx: &App) -> Option<String> {
        Some(
            global_shortcut::chord_or_default(Settings::get(cx).dynamic(GLOBAL_SHORTCUT))
                .to_owned(),
        )
    }

    /// One key arrived while recording the global shortcut. The chord is not checked against the
    /// app's own keys: it works while Disk Atlas is not the active program.
    fn record_shortcut(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.stop_recording();
            self.key_notice = None;
            self.note_key_move();
            cx.notify();
            return;
        }
        if matches!(
            keystroke.key.as_str(),
            "shift" | "control" | "alt" | "platform" | "function"
        ) {
            return;
        }
        let chord = keybinds::chord_of(&keystroke)
            .filter(|chord| global_shortcut::parse_chord(chord).is_some());
        let Some(chord) = chord else {
            self.key_notice = Some((
                GLOBAL_SHORTCUT,
                "Hold Ctrl, Alt or Win with a letter, digit, function or arrow key. Escape cancels."
                    .into(),
            ));
            self.note_key_move();
            cx.notify();
            return;
        };
        self.stop_recording();
        self.key_notice = None;
        self.apply_shortcut(Some(chord), cx);
    }

    /// Sets (`Some`) or clears the global shortcut. The setting is what the resident hotkey thread
    /// arms (`lifecycle::sync`); a moment later the thread's answer is read, and a chord another
    /// program holds is taken back with the reason shown under the row.
    fn apply_shortcut(&mut self, chord: Option<String>, cx: &mut Context<Self>) {
        if self.shortcut.pending {
            return;
        }
        self.shortcut.error = None;
        self.note_key_move();
        let armed = chord.is_some();
        Settings::set_dynamic(cx, GLOBAL_SHORTCUT, chord);
        if !armed || !cfg!(windows) {
            cx.notify();
            return;
        }
        self.shortcut.pending = true;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            // The hotkey thread registers the chord after a posted message; give it a moment.
            let error = cx
                .background_executor()
                .spawn(async {
                    for _ in 0..10 {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        if resident::shortcut_error().is_some() {
                            break;
                        }
                    }
                    resident::shortcut_error()
                })
                .await;
            this.update(cx, |this, cx| {
                this.shortcut.pending = false;
                if error.is_some() {
                    // Back to the default, which the hook always gets.
                    Settings::set_dynamic(cx, GLOBAL_SHORTCUT, None);
                    this.shortcut.error =
                        Some("In use by another app. Back to the default; try another.".into());
                }
                this.note_key_move();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reset_key(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.stop_recording();
        self.key_notice = None;
        self.note_key_move();
        Settings::set_dynamic(cx, &keybinds::setting_key(id), None);
        keymap::reload(cx);
        cx.notify();
    }

    /// Notes that `key` changed, so its control draws the transition.
    fn note_move(&mut self, key: &'static str, from: Option<&'static str>) {
        self.moves += 1;
        self.moved.insert(
            key,
            Moved {
                at: Instant::now(),
                id: self.moves,
                from,
            },
        );
    }

    /// The change of `key` still being drawn, if any, and the timing to draw it with.
    fn moving(&self, key: &'static str, cx: &App) -> Option<(Moved, motion::Timing)> {
        let moved = *self.moved.get(key)?;
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        (moved.at.elapsed() < timing.duration).then_some((moved, timing))
    }

    /// Up and Down in the list of sections.
    fn move_section(&mut self, delta: isize, cx: &mut Context<Self>) {
        let shown = sections_with_matches(&self.query);
        let current = self.current_section();
        let Some(at) = shown.iter().position(|(section, _)| *section == current) else {
            return;
        };
        let to = at
            .saturating_add_signed(delta)
            .min(shown.len().saturating_sub(1));
        self.select_section(shown[to].0, cx);
    }

    /// Left and Right on a segmented control or a stepper.
    fn nudge(&mut self, key: &'static str, delta: i64, cx: &mut Context<Self>) {
        let Some(def) = SETTINGS.iter().find(|def| def.key == key) else {
            return;
        };
        self.nudge_def(def, delta, cx);
    }

    fn nudge_def(&mut self, def: &'static SettingDef, delta: i64, cx: &mut Context<Self>) {
        match def.kind {
            SettingKind::Choice { options, .. } => {
                let current = Settings::get(cx).choice_of(def.key);
                let at = options.iter().position(|(value, _)| *value == current);
                let to = match at {
                    Some(at) => at
                        .saturating_add_signed(delta.signum() as isize)
                        .min(options.len().saturating_sub(1)),
                    None => 0,
                };
                if let Some((value, _)) = options.get(to) {
                    Settings::set(cx, def.key, SettingValue::Choice(value));
                }
            }
            SettingKind::Int { min, max, .. } => {
                let current = Settings::get(cx).int_of(def.key);
                Settings::set(
                    cx,
                    def.key,
                    SettingValue::Int(stepped_int(min, max, current, delta)),
                );
            }
            SettingKind::Bool { .. } | SettingKind::Hidden => {}
        }
    }

    fn set_bool(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        self.note_move(key, None);
        Settings::set(cx, key, SettingValue::Bool(on));
    }

    fn set_choice(&mut self, key: &'static str, value: &'static str, cx: &mut Context<Self>) {
        let from = Settings::get(cx).choice_of(key);
        if from != value {
            self.note_move(key, Some(from));
        }
        Settings::set(cx, key, SettingValue::Choice(value));
        if key == "key_preset" {
            keymap::reload(cx);
        }
    }

    /// The menu chose row `index` for the setting whose menu is open.
    fn pick(&mut self, key: &'static str, index: usize, cx: &mut Context<Self>) {
        let Some(def) = self.known_def(key) else {
            return;
        };
        if let SettingKind::Choice { options, .. } = def.kind
            && let Some((value, _)) = options.get(index)
        {
            Settings::set(cx, key, SettingValue::Choice(value));
            if key == "key_preset" {
                keymap::reload(cx);
            }
        }
    }

    fn known_def(&self, key: &'static str) -> Option<&'static SettingDef> {
        #[cfg(test)]
        if let Some(def) = self.extra.iter().find(|def| def.key == key) {
            return Some(def);
        }
        SETTINGS.iter().find(|def| def.key == key)
    }

    fn open_menu(&mut self, def: &'static SettingDef, window: &mut Window, cx: &mut Context<Self>) {
        let SettingKind::Choice { options, .. } = def.kind else {
            return;
        };
        let current = Settings::get(cx).choice_of(def.key);
        let items: Vec<MenuItem> = options
            .iter()
            .enumerate()
            .map(|(index, (value, label))| {
                MenuItem::action(*label, Pick { index }).checked(*value == current)
            })
            .collect();
        let bounds = self.anchor(def.key).get();
        let position = point(bounds.left(), bounds.bottom() + space::S4);
        let focus = self.control_focus(def.key, cx);
        self.menu_key = Some(def.key);
        self.menu.show(
            items,
            position,
            Some(focus),
            window,
            cx,
            |this, _: CloseReason, _, cx| {
                this.menu.clear();
                this.menu_key = None;
                cx.notify();
            },
        );
    }

    /// Counts the kept data in the background and fills `storage`, clearing first when asked:
    /// `Some(Some(kind))` clears one kind, `Some(None)` all of them, `None` only counts.
    fn refresh_storage(&mut self, clear: Option<Option<StorageKind>>, cx: &mut Context<Self>) {
        if self.storage_busy {
            return;
        }
        self.storage_busy = true;
        self.storage_started = true;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let sizes = cx
                .background_executor()
                .spawn(async move {
                    match clear {
                        Some(Some(kind)) => {
                            storage::clear(kind);
                        }
                        Some(None) => {
                            for kind in StorageKind::ALL {
                                storage::clear(kind);
                            }
                        }
                        None => {}
                    }
                    StorageKind::ALL.map(storage::measure)
                })
                .await;
            this.update(cx, |this, cx| {
                this.storage = sizes.map(Some);
                this.storage_busy = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The "Kept on disk" group of Storage and cache: what each kind holds, with Clear.
    fn render_storage(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        if !self.storage_started {
            self.refresh_storage(None, cx);
        }
        let busy = self.storage_busy;
        let mut list = div().flex().flex_col();
        list = list.child(Self::group_head("Kept on disk", true, colors));
        let mut rows = Self::card(colors);
        let mut total = 0u64;
        for (slot, kind) in StorageKind::ALL.into_iter().enumerate() {
            let size = self.storage[slot];
            total = total.saturating_add(size.unwrap_or(0));
            let text = match size {
                Some(bytes) if !busy => crate::format::size(bytes),
                _ => "Counting\u{2026}".to_owned(),
            };
            let enabled = !busy && size.is_some_and(|bytes| bytes > 0);
            let button = Self::text_button(
                ("settings-storage-clear", slot),
                "Clear",
                &self.storage_focus[slot],
                colors,
                enabled,
                false,
            );
            let button = if enabled {
                Self::pressable(button, cx, move |this, _, cx| {
                    this.refresh_storage(Some(Some(kind)), cx);
                })
            } else {
                button
            };
            rows = rows.child(
                Self::storage_row(kind.label(), kind.help(), &text, button, colors)
                    .when(slot > 0, |row| row.border_t_1().border_color(colors.line)),
            );
        }
        let enabled = !busy && total > 0;
        let side = if self.confirm_clear_all {
            let cancel = Self::pressable(
                Self::text_button(
                    "settings-storage-cancel",
                    "Cancel",
                    &self.storage_focus[4],
                    colors,
                    true,
                    false,
                ),
                cx,
                |this, _, cx| {
                    this.confirm_clear_all = false;
                    cx.notify();
                },
            );
            let really = Self::pressable(
                Self::text_button(
                    "settings-storage-confirm",
                    "Clear all",
                    &self.section_reset_focus,
                    colors,
                    true,
                    true,
                ),
                cx,
                |this, _, cx| {
                    this.confirm_clear_all = false;
                    this.refresh_storage(Some(None), cx);
                },
            );
            div()
                .flex()
                .flex_row()
                .gap(space::S8)
                .child(cancel)
                .child(really)
        } else {
            let button = Self::text_button(
                "settings-storage-clear-all",
                "Clear all\u{2026}",
                &self.storage_focus[4],
                colors,
                enabled,
                false,
            );
            let button = if enabled {
                Self::pressable(button, cx, |this, _, cx| {
                    this.confirm_clear_all = true;
                    cx.notify();
                })
            } else {
                button
            };
            div().flex().flex_row().child(button)
        };
        let total_text = if busy {
            "Counting\u{2026}".to_owned()
        } else {
            crate::format::size(total)
        };
        let help = if self.confirm_clear_all {
            "Clear everything above? Your settings are not touched"
        } else {
            "Everything above. Your settings file is never touched"
        };
        list.child(
            rows.child(
                Self::storage_row("Total", help, &total_text, side, colors)
                    .border_t_1()
                    .border_color(colors.line),
            ),
        )
    }

    /// One soft card holding a group of rows; rows after the first carry a hairline on top.
    fn card(colors: Colors) -> Div {
        div()
            .flex()
            .flex_col()
            .px(space::S16)
            .rounded(radius::well())
            .bg(colors.raised)
            .overflow_hidden()
    }

    /// One line of the storage group: name and help on the left, the size, then a button.
    fn storage_row(
        label: &'static str,
        help: &'static str,
        size: &str,
        button: impl IntoElement,
        colors: Colors,
    ) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .min_h(ROW_HEIGHT)
            .py(space::S8)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .line_clamp(2)
                            .child(help),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(84.0))
                    .text_right()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink2)
                    .child(size.to_owned()),
            )
            .child(div().flex_none().child(button))
    }

    fn run_action(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::OpenSettingsFile => {
                if let Some(path) = Settings::get(cx).file_path().map(PathBuf::from) {
                    cx.reveal_path(&path);
                }
            }
            Act::OpenCacheFolder => {
                if let Some(path) = cache_folder() {
                    cx.open_with_system(&path);
                }
            }
            Act::OpenLog => crate::views::log_console::open(cx),
            Act::ResetAll => {
                self.confirm_reset_all = true;
                cx.notify();
            }
            Act::SyncPinned => crate::state::pins::sync_now(cx),
            Act::Quit => {
                self.confirm_quit = true;
                cx.notify();
            }
        }
    }

    fn escape(&mut self, _: &keys::Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_reset_all || self.confirm_quit {
            self.confirm_reset_all = false;
            self.confirm_quit = false;
            cx.notify();
        } else if !self.query.is_empty() {
            self.set_query(String::new(), cx);
        } else {
            aux_window::close_window(window, cx);
        }
    }

    fn focus_search(&mut self, _: &keys::FocusSearch, window: &mut Window, _: &mut Context<Self>) {
        window.focus(&self.search_focus);
    }

    /// A key typed in the search field.
    fn search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if keystroke.key == "backspace" {
            let mut query = self.query.clone();
            query.pop();
            self.set_query(query, cx);
        } else if keystroke.key == "down" || keystroke.key == "enter" {
            window.focus(&self.sections_focus);
        } else if modifiers.secondary() && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let room = MAX_QUERY_BYTES.saturating_sub(self.query.len());
                let query = format!("{}{}", self.query, clean_query(&pasted, room));
                self.set_query(query, cx);
            }
        } else if !modifiers.control
            && !modifiers.platform
            && let Some(typed) = keystroke
                .key_char
                .as_deref()
                .or_else(|| (keystroke.key == "space").then_some(" "))
            && !typed.chars().any(char::is_control)
        {
            let room = MAX_QUERY_BYTES.saturating_sub(self.query.len());
            let query = format!("{}{}", self.query, clean_query(typed, room));
            self.set_query(query, cx);
        }
    }

    // Drawing ----------------------------------------------------------------------------------

    /// The "Find a setting" field.
    fn render_search(
        &self,
        window: &Window,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = self.search_focus.is_focused(window);
        let empty = self.query.is_empty();
        div()
            .id("settings-search")
            .track_focus(&self.search_focus)
            .on_key_down(cx.listener(Self::search_key))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(sizes::CONTROL)
            .px(space::S8)
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(if focused {
                colors.ink
            } else {
                transparent_black()
            })
            .text_size(text::BODY.size)
            .overflow_hidden()
            .child(if empty {
                div().text_color(colors.ink3).child("Find a setting")
            } else {
                div()
                    .text_color(colors.ink)
                    .whitespace_nowrap()
                    .child(self.query.clone())
            })
            .when(focused, |field| {
                field.child(
                    div()
                        .flex_none()
                        .w(metrics::CARET_WIDTH)
                        .h(text::BODY.size)
                        .bg(colors.ink),
                )
            })
    }

    /// The list of sections.
    fn render_sections(
        &self,
        shown: &[(Section, usize)],
        current: Section,
        window: &Window,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let searching = !self.query.trim().is_empty();
        let list_focused = self.sections_focus.is_focused(window);
        div()
            .id("settings-sections")
            .key_context(SETTINGS_SECTIONS)
            .track_focus(&self.sections_focus)
            .on_action(cx.listener(|this, _: &keys::SectionPrevious, _, cx| {
                this.move_section(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SectionNext, _, cx| {
                this.move_section(1, cx);
            }))
            .flex()
            .flex_col()
            .gap(space::S2)
            .children(shown.iter().enumerate().map(|(index, (section, count))| {
                let section = *section;
                let selected = section == current;
                div()
                    .id(("settings-section", index))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .h(sizes::CONTROL)
                    .px(space::S8)
                    .rounded(radius::row())
                    .border_1()
                    .border_color(
                        if selected && list_focused && crate::theme::keyboard_input() {
                            colors.ink
                        } else {
                            transparent_black()
                        },
                    )
                    .when(selected, |row| row.bg(colors.hover))
                    .when(!selected, |row| row.hover(|style| style.bg(colors.hover)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_section(section, cx);
                    }))
                    .text_size(text::BODY.size)
                    .text_color(if selected { colors.ink } else { colors.ink2 })
                    .child(
                        svg()
                            .path(section_glyph(section).path())
                            .flex_none()
                            .size(SECTION_GLYPH)
                            .text_color(colors.ink2),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(section_name(section)),
                    )
                    .when(searching, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(text::SMALL.size)
                                .text_color(colors.ink3)
                                .child(count.to_string()),
                        )
                    })
            }))
    }

    /// A plain text button.
    fn text_button(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        focus: &FocusHandle,
        colors: Colors,
        enabled: bool,
        filled: bool,
    ) -> Stateful<Div> {
        let (fill, ink) = if filled {
            (colors.ink, colors.sheet)
        } else {
            (
                transparent_black(),
                if enabled { colors.ink } else { colors.ink3 },
            )
        };
        div()
            .id(id)
            .key_context(BUTTON)
            .track_focus(focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(sizes::CONTROL)
            .px(space::S12)
            .rounded(radius::field())
            .border_1()
            .border_color(if filled {
                transparent_black()
            } else {
                colors.line
            })
            .min_w(px(64.))
            .bg(fill)
            .text_size(text::BODY.size)
            .text_color(ink)
            .whitespace_nowrap()
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| {
                        if filled {
                            style.opacity(0.85)
                        } else {
                            style.bg(colors.field)
                        }
                    })
                    .focus(move |style| {
                        crate::theme::keyboard_only(style, |style| style.border_color(colors.ink3))
                    })
            })
            .child(label.into())
    }

    /// Makes a button run `f` on a click or on Enter and Space.
    fn pressable(
        button: Stateful<Div>,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Copy + 'static,
    ) -> Stateful<Div> {
        button
            .on_action(
                cx.listener(move |this, _: &controls::Press, window, cx| f(this, window, cx)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // Enter and Space arrive as `Press`; a keyboard "click" would run `f` twice.
                if !event.is_keyboard() {
                    f(this, window, cx);
                }
            }))
    }

    fn render_switch(
        &mut self,
        def: &'static SettingDef,
        row: usize,
        on: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let focus = self.control_focus(key, cx);
        let moving = self.moving(key, cx);
        let button = Self::switch_button(row, on, &focus, moving, colors);
        Self::pressable(button, cx, move |this, _, cx| {
            let now = Settings::get(cx).bool_of(key);
            this.set_bool(key, !now, cx);
        })
        .into_any_element()
    }

    /// The drawing of a switch: the track, the thumb that slides when the switch just changed
    /// (`moving`), and the focus ring.
    fn switch_button(
        row: usize,
        on: bool,
        focus: &FocusHandle,
        moving: Option<(Moved, motion::Timing)>,
        colors: Colors,
    ) -> Stateful<Div> {
        // The thumb slides along the track; the track keeps its end state, which is drawn at once.
        let travel = SWITCH_WIDTH - SWITCH_THUMB - space::S2 * 4. - px(2.);
        let thumb = div()
            .id(("settings-thumb", row))
            .relative()
            .flex_none()
            .size(SWITCH_THUMB)
            .rounded_full()
            .bg(if on { colors.sheet } else { colors.ink3 });
        let thumb = match moving {
            Some((moved, timing)) => thumb
                .with_animation(
                    ("settings-thumb-move", moved.id as usize),
                    timing.animation(),
                    {
                        move |thumb, delta| thumb.left(travel * if on { delta } else { 1. - delta })
                    },
                )
                .into_any_element(),
            None => thumb
                .left(if on { travel } else { px(0.) })
                .into_any_element(),
        };
        let track = div()
            .flex()
            .flex_row()
            .items_center()
            .w(SWITCH_WIDTH)
            .h(SWITCH_HEIGHT)
            .px(space::S2 + space::S2)
            .rounded_full()
            .border_1()
            .border_color(colors.line)
            .bg(if on { colors.ink } else { colors.field })
            .child(thumb);
        div()
            .id(("settings-control", row))
            .key_context(BUTTON)
            .track_focus(focus)
            .flex()
            .items_center()
            .justify_center()
            .h(sizes::CONTROL)
            .px(space::S4)
            .rounded(radius::field())
            .border_1()
            .border_color(transparent_black())
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(colors.ink))
            })
            .cursor_pointer()
            .child(track)
    }

    fn render_segments(
        &mut self,
        def: &'static SettingDef,
        row: usize,
        options: &'static [(&'static str, &'static str)],
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let focus = self.control_focus(key, cx);
        let current = Settings::get(cx).choice_of(key);
        let moving = self.moving(key, cx);
        div()
            .id(("settings-control", row))
            .key_context(SETTINGS_SEGMENTS)
            .track_focus(&focus)
            .on_action(cx.listener(move |this, _: &keys::Previous, _, cx| this.nudge(key, -1, cx)))
            .on_action(cx.listener(move |this, _: &keys::Next, _, cx| this.nudge(key, 1, cx)))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(sizes::CONTROL)
            .px(space::S2)
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(transparent_black())
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(colors.ink))
            })
            .children(options.iter().enumerate().map(|(index, (value, label))| {
                let value = *value;
                let selected = value == current;
                // The chosen option's fill fades in as the one it left fades out: a GPUI `Div`
                // cannot measure its neighbours to slide one pill between them.
                let fade = moving.and_then(|(moved, timing)| {
                    if selected {
                        Some((moved.id, timing, true))
                    } else if moved.from == Some(value) {
                        Some((moved.id, timing, false))
                    } else {
                        None
                    }
                });
                let segment = div()
                    .id(("settings-segment", row * 8 + index))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(sizes::CONTROL_SEGMENT)
                    .px(space::S12)
                    .rounded(radius::row())
                    .text_size(text::BODY.size)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(selected && fade.is_none(), |segment| {
                        segment.bg(colors.raised).text_color(colors.ink)
                    })
                    .when(!selected, |segment| {
                        segment
                            .text_color(colors.ink2)
                            .hover(|style| style.bg(colors.hover))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_choice(key, value, cx);
                    }))
                    .child(*label);
                match fade {
                    Some((id, timing, entering)) => segment
                        .text_color(if entering { colors.ink } else { colors.ink2 })
                        .with_animation(
                            ("settings-segment-fade", id as usize * 8 + index),
                            timing.animation(),
                            move |segment, delta| {
                                segment.bg(colors.raised.opacity(if entering {
                                    delta
                                } else {
                                    1. - delta
                                }))
                            },
                        )
                        .into_any_element(),
                    None => segment.into_any_element(),
                }
            }))
            .into_any_element()
    }

    fn render_menu_button(
        &mut self,
        def: &'static SettingDef,
        row: usize,
        options: &'static [(&'static str, &'static str)],
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let focus = self.control_focus(key, cx);
        let anchor = self.anchor(key);
        let current = Settings::get(cx).choice_of(key);
        let label = options
            .iter()
            .find(|(value, _)| *value == current)
            .map_or("", |(_, label)| *label);
        let button = Self::text_button(
            ("settings-control", row),
            label,
            &focus,
            colors,
            true,
            false,
        )
        .gap(space::S8)
        .on_action(cx.listener(move |this, pick: &Pick, _, cx| this.pick(key, pick.index, cx)))
        .child(
            svg()
                .path(icon::CHEVRON)
                .flex_none()
                .w(metrics::CHEVRON_WIDTH)
                .h(metrics::CHEVRON_HEIGHT)
                .text_color(colors.ink2)
                .with_transformation(Transformation::rotate(radians(FRAC_PI_2))),
        )
        .child(
            canvas(move |bounds, _, _| anchor.set(bounds), |_, (), _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .relative();
        Self::pressable(button, cx, move |this, window, cx| {
            if let Some(def) = this.known_def(key) {
                this.open_menu(def, window, cx);
            }
        })
        .into_any_element()
    }

    fn render_stepper(
        &mut self,
        def: &'static SettingDef,
        row: usize,
        unit: &'static str,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let focus = self.control_focus(key, cx);
        let value = Settings::get(cx).int_of(key);
        let step = |id: usize, glyph: &'static str, delta: i64, cx: &mut Context<Self>| {
            div()
                .id(("settings-step", row * 2 + id))
                .flex()
                .items_center()
                .justify_center()
                .size(sizes::CONTROL_SEGMENT)
                .rounded(radius::row())
                .text_size(text::BODY.size)
                .text_color(colors.ink)
                .cursor_pointer()
                .hover(|style| style.bg(colors.hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.nudge_def_by_key(key, delta, cx);
                }))
                .child(glyph)
        };
        div()
            .id(("settings-control", row))
            .key_context(SETTINGS_SEGMENTS)
            .track_focus(&focus)
            .on_action(cx.listener(move |this, _: &keys::Previous, _, cx| {
                this.nudge_def_by_key(key, -1, cx);
            }))
            .on_action(cx.listener(move |this, _: &keys::Next, _, cx| {
                this.nudge_def_by_key(key, 1, cx);
            }))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(sizes::CONTROL)
            .px(space::S2)
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(transparent_black())
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(colors.ink))
            })
            .child(step(0, "\u{2212}", -1, cx))
            .child(
                div()
                    .px(space::S8)
                    .min_w(px(72.))
                    .flex()
                    .justify_center()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink)
                    .whitespace_nowrap()
                    .child(format!("{value} {unit}")),
            )
            .child(step(1, "+", 1, cx))
            .into_any_element()
    }

    fn nudge_def_by_key(&mut self, key: &'static str, delta: i64, cx: &mut Context<Self>) {
        if let Some(def) = self.known_def(key) {
            self.nudge_def(def, delta, cx);
        }
    }

    /// One row of settings.
    fn render_row(
        &mut self,
        def: &'static SettingDef,
        row: usize,
        window: &Window,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = def.key;
        let is_default = Settings::get(cx).is_default(key);
        let control_focus = self.control_focus(key, cx);
        let reset_focus = self.reset_focus(key, cx);
        let revealed = control_focus.is_focused(window) || reset_focus.is_focused(window);
        let group: SharedString = format!("settings-row-{row}").into();

        let control = match def.kind {
            SettingKind::Bool { .. } => {
                let on = Settings::get(cx).bool_of(key);
                self.render_switch(def, row, on, colors, cx)
            }
            SettingKind::Choice { options, .. } if options.len() <= 4 => {
                self.render_segments(def, row, options, colors, cx)
            }
            SettingKind::Choice { options, .. } => {
                self.render_menu_button(def, row, options, colors, cx)
            }
            SettingKind::Int { unit, .. } => self.render_stepper(def, row, unit, colors, cx),
            SettingKind::Hidden => div().into_any_element(),
        };

        let reset = Self::text_button(
            ("settings-reset", row),
            "Reset",
            &reset_focus,
            colors,
            true,
            false,
        )
        .h(sizes::CONTROL_SEGMENT)
        .bg(transparent_black())
        .border_color(transparent_black())
        .text_size(text::SMALL.size)
        .text_color(colors.ink2)
        .opacity(if revealed { 1. } else { 0. })
        .group_hover(group.clone(), |style| style.opacity(1.))
        .focus(move |style| {
            crate::theme::keyboard_only(style, |style| style.opacity(1.).border_color(colors.ink))
        });
        let reset = Self::pressable(reset, cx, move |_, _, cx| Settings::reset(cx, key));

        div()
            .id(("settings-row", row))
            .group(group)
            .flex()
            .flex_row()
            // The control drops under the label when the label would get less than
            // `LABEL_MIN_WIDTH` (X4 item 6), so a label wraps by words, never by letters.
            .flex_wrap()
            .items_center()
            .gap(space::S12)
            .min_h(ROW_HEIGHT)
            .py(space::S8)
            .relative()
            // The "changed" dot sits in the card's left gutter, so the label, the help and a
            // control that wrapped under them share one left edge.
            .when(!is_default, |row| {
                row.child(
                    div()
                        .absolute()
                        .left(-(space::S8 + metrics::DOT))
                        .top(space::S16 + space::S2)
                        .size(metrics::DOT)
                        .rounded_full()
                        .bg(colors.ink3),
                )
            })
            .child(
                div()
                    .flex_grow()
                    .flex_basis(LABEL_MIN_WIDTH)
                    .min_w(LABEL_MIN_WIDTH)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child(def.label),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .line_clamp(2)
                            .child(def.help),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .when(!is_default, |side| side.child(reset))
                    .child(control),
            )
    }

    /// "Reset this section".
    fn render_section_reset(
        &self,
        section: Section,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let any_changed = SETTINGS
            .iter()
            .filter(|def| def.section == section && is_shown(def))
            .any(|def| !Settings::get(cx).is_default(def.key));
        let button = Self::text_button(
            "settings-reset-section",
            "Reset this section",
            &self.section_reset_focus,
            colors,
            any_changed,
            false,
        );
        let button = if any_changed {
            Self::pressable(button, cx, move |_, _, cx| reset_section(cx, section))
        } else {
            button
        };
        div().mt(space::S24).flex().flex_row().child(button)
    }

    /// The head of a group inside a section.
    fn group_head(name: &'static str, first: bool, colors: Colors) -> Div {
        div()
            .when(!first, |head| head.mt(space::S24))
            .mb(space::S8)
            .text_size(text::SMALL_BOLD.size)
            .font_weight(text::SMALL_BOLD.weight)
            .text_color(colors.ink3)
            .child(name)
    }

    fn key_handles(
        &mut self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> (FocusHandle, FocusHandle) {
        self.key_focus
            .entry(id)
            .or_insert_with(|| {
                (
                    cx.focus_handle().tab_stop(true),
                    cx.focus_handle().tab_stop(true),
                )
            })
            .clone()
    }

    /// A line of the keyboard lists: the name on the left, the keys on the right.
    fn key_line(colors: Colors, name: &'static str, keys: Div, first: bool) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(space::S12)
            .min_h(ROW_HEIGHT)
            .py(space::S4)
            .when(!first, |line| line.border_t_1().border_color(colors.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink)
                    .child(name),
            )
            .child(keys)
    }

    /// A stable small number per command, for element ids.
    fn key_slot(id: &str) -> usize {
        keybinds::COMMANDS
            .iter()
            .position(|c| c.id == id)
            .unwrap_or(0)
    }

    fn render_keyboard(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let mac = keybinds::active() == keybinds::Preset::Mac;
        let saved = Self::saved_keys(cx);
        let saved_of = |id: &str| saved.get(id).cloned().unwrap_or(Saved::Default);
        let reduced = motion::reduced(cx);
        let fade = motion::timing_for(motion::QUICK, reduced);
        let mut body = div().flex().flex_col();
        let mut first = true;
        for (group, commands) in commands_for(&self.query, &saved_of) {
            let block = div()
                .flex()
                .flex_col()
                .child(Self::group_head(group, first, colors));
            let mut card = Self::card(colors);
            first = false;
            for (at, command) in commands.into_iter().enumerate() {
                let id = command.id;
                let slot = Self::key_slot(id);
                let (change_focus, reset_focus) = self.key_handles(id, cx);
                let state = saved_of(id);
                let recording = self.recording == Some(id);
                let label = if recording {
                    "Press the new keys".to_owned()
                } else {
                    let chords = keybinds::chords(command, &state);
                    if chords.is_empty() {
                        "Not set".to_owned()
                    } else {
                        chords
                            .iter()
                            .map(|c| keybinds::display(c, mac))
                            .collect::<Vec<_>>()
                            .join("  ")
                    }
                };
                let change = Self::text_button(
                    ("settings-key", slot),
                    label,
                    &change_focus,
                    colors,
                    true,
                    recording,
                );
                let change = Self::pressable(change, cx, move |this, window, cx| {
                    if this.recording == Some(id) {
                        this.stop_recording();
                        this.key_notice = None;
                        cx.notify();
                    } else {
                        this.start_recording(id, window, cx);
                    }
                });
                let mut side = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .child(change);
                if state != Saved::Default {
                    let reset = Self::text_button(
                        ("settings-key-reset", slot),
                        "Reset",
                        &reset_focus,
                        colors,
                        true,
                        false,
                    )
                    .h(sizes::CONTROL_SEGMENT)
                    .bg(transparent_black())
                    .border_color(transparent_black())
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2);
                    side = side.child(Self::pressable(reset, cx, move |this, _, cx| {
                        this.reset_key(id, cx)
                    }));
                }
                let mut line = div().flex().flex_col().child(Self::key_line(
                    colors,
                    command.label,
                    side,
                    at == 0,
                ));
                if let Some((who, why)) = &self.key_notice
                    && *who == id
                {
                    let note = div()
                        .id(("settings-key-note", slot))
                        .pb(space::S8)
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .child(why.clone());
                    let recent = self
                        .key_moved
                        .filter(|(at, _)| at.elapsed() < fade.duration);
                    line = line.child(match recent {
                        Some((_, n)) => note
                            .with_animation(
                                ("settings-key-note-fade", n as usize),
                                fade.animation(),
                                |note, delta| note.opacity(delta),
                            )
                            .into_any_element(),
                        None => note.into_any_element(),
                    });
                }
                card = card.child(line);
            }
            body = body.child(block.child(card));
        }
        // The keys that cannot be changed.
        for (name, shortcuts) in shortcuts_for(&self.query) {
            let block = div()
                .flex()
                .flex_col()
                .child(Self::group_head(name, first, colors));
            let mut card = Self::card(colors);
            first = false;
            for (at, s) in shortcuts.into_iter().enumerate() {
                let keys = if mac {
                    s.keys.replace("Ctrl", "Cmd")
                } else {
                    s.keys.to_owned()
                };
                let pills = div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .justify_end()
                    .gap(space::S4)
                    .children(keys.split(", ").map(|key| {
                        div()
                            .px(space::S8)
                            .py(space::S2)
                            .rounded(radius::mark())
                            .bg(colors.field)
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .whitespace_nowrap()
                            .child(key.to_owned())
                    }));
                card = card.child(Self::key_line(colors, s.action, pills, at == 0));
            }
            body = body.child(block.child(card));
        }
        body
    }

    fn render_actions(&mut self, section: Section, colors: Colors, cx: &mut Context<Self>) -> Div {
        let found = actions_for(section, &self.query);
        let have_file = Settings::get(cx).file_path().is_some();
        let have_cache = cache_folder().is_some();
        let mut list = div().flex().flex_col().mt(space::S24);
        list = list.child(Self::group_head("Actions", true, colors));
        let mut rows = Self::card(colors);
        for (index, def) in found.into_iter().enumerate() {
            let act = def.act;
            let slot = ACTIONS.iter().position(|a| a.act == act).unwrap_or(0);
            let focus = self.action_focus[slot].clone();
            let enabled = match act {
                Act::OpenSettingsFile => have_file,
                Act::OpenCacheFolder => have_cache,
                Act::OpenLog => true,
                Act::ResetAll | Act::SyncPinned | Act::Quit => true,
            };
            let quitting = act == Act::Quit && self.confirm_quit;
            let confirming = (act == Act::ResetAll && self.confirm_reset_all) || quitting;
            let side = if confirming {
                let (cancel_id, confirm_id, confirm_label) = if quitting {
                    (
                        "settings-quit-cancel",
                        "settings-quit-confirm",
                        "Quit Disk Atlas",
                    )
                } else {
                    (
                        "settings-reset-all-cancel",
                        "settings-reset-all-confirm",
                        "Reset every setting",
                    )
                };
                let cancel = Self::pressable(
                    Self::text_button(
                        cancel_id,
                        "Cancel",
                        &self.action_focus[slot],
                        colors,
                        true,
                        false,
                    ),
                    cx,
                    |this, _, cx| {
                        this.confirm_reset_all = false;
                        this.confirm_quit = false;
                        cx.notify();
                    },
                );
                let really = Self::pressable(
                    Self::text_button(
                        confirm_id,
                        confirm_label,
                        &self.section_reset_focus,
                        colors,
                        true,
                        true,
                    ),
                    cx,
                    move |this, _, cx| {
                        this.confirm_reset_all = false;
                        this.confirm_quit = false;
                        if quitting {
                            cx.quit();
                        } else {
                            reset_all(cx);
                        }
                        cx.notify();
                    },
                );
                div()
                    .flex()
                    .flex_row()
                    .gap(space::S8)
                    .child(cancel)
                    .child(really)
            } else {
                let button = Self::text_button(
                    ("settings-action", slot),
                    def.button,
                    &focus,
                    colors,
                    enabled,
                    false,
                );
                let button = if enabled {
                    Self::pressable(button, cx, move |this, _, cx| this.run_action(act, cx))
                } else {
                    button
                };
                div().flex().flex_row().child(button)
            };
            let help = if quitting {
                QUIT_QUESTION
            } else if enabled {
                def.help
            } else {
                "Not available: the folder it lives in could not be found"
            };
            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S12)
                    .min_h(ROW_HEIGHT)
                    .py(space::S8)
                    .when(index > 0, |row| row.border_t_1().border_color(colors.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(text::BODY.size)
                                    .text_color(colors.ink)
                                    .child(def.label),
                            )
                            .child(
                                div()
                                    .text_size(text::SMALL.size)
                                    .text_color(colors.ink2)
                                    .line_clamp(2)
                                    .child(help),
                            ),
                    )
                    .child(div().flex_none().child(side)),
            );
        }
        list.child(rows)
    }

    /// The "System integration" group: one row per switch this system has. A switch waits while
    /// the change is made in the background; a failure is one line under its row.
    fn render_integration(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let rows = integration_rows(&self.query);
        let animation = motion::timing_for(motion::QUICK, motion::reduced(cx)).animation();
        let mut group = div().flex().flex_col().mt(space::S24);
        group = group.child(Self::group_head("System integration", true, colors));
        let any = !rows.is_empty();
        let mut cards = Self::card(colors);
        for (index, def) in rows.into_iter().enumerate() {
            let toggle = def.toggle;
            let slot = toggle.index();
            let (on, pending, error) = {
                let state = &self.integration[slot];
                (
                    state.on.unwrap_or(false),
                    state.pending || state.on.is_none(),
                    state.error.clone(),
                )
            };
            let moving = self.moving(INTEGRATION_KEYS[slot], cx);
            let focus = self.integration_focus[slot].clone();
            let button = Self::switch_button(1000 + slot, on, &focus, moving, colors);
            let button = if pending {
                button.opacity(0.5)
            } else {
                Self::pressable(button, cx, move |this, _, cx| {
                    this.toggle_integration(toggle, cx);
                })
            };
            // "Waiting" fades in beside the switch while the change is made.
            let waiting = div()
                .id(("settings-integration-wait", slot))
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child("Waiting\u{2026}")
                .with_animation(
                    ("settings-integration-wait-fade", slot),
                    animation.clone(),
                    |label, t| label.opacity(t),
                );
            let mut help = div().flex().flex_col().child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .line_clamp(2)
                    .child(def.help),
            );
            if let Some(error) = error {
                help = help.child(
                    div()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .child(error),
                );
            }
            cards = cards.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S12)
                    .min_h(ROW_HEIGHT)
                    .py(space::S8)
                    .when(index > 0, |row| row.border_t_1().border_color(colors.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .gap(space::S8)
                            // The empty slot of the table rows' "changed" dot.
                            .child(div().flex_none().size(metrics::DOT))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(text::BODY.size)
                                            .text_color(colors.ink)
                                            .child(def.label),
                                    )
                                    .child(help),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(space::S8)
                            .when(pending, |side| side.child(waiting))
                            .child(button),
                    ),
            );
        }
        if shortcut_matches(&self.query) {
            let shortcut = self.render_shortcut(colors, cx);
            cards = cards.child(if any {
                shortcut.border_t_1().border_color(colors.line)
            } else {
                shortcut
            });
        }
        group.child(cards)
    }

    /// The "Global shortcut" row. Windows: the chord, Change and Reset. Linux: the command to bind
    /// in the desktop's own settings, with a Copy button.
    fn render_shortcut(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let fade = motion::timing_for(motion::QUICK, motion::reduced(cx));
        let recent = self
            .key_moved
            .filter(|(at, _)| at.elapsed() < fade.duration)
            .map(|(_, n)| n as usize);
        let notice = |id: &'static str, text: SharedString| {
            let note = div()
                .id(id)
                .text_size(text::SMALL.size)
                .text_color(colors.ink2)
                .child(text);
            match recent {
                Some(n) => note
                    .with_animation((id, n), fade.animation(), |note, t| note.opacity(t))
                    .into_any_element(),
                None => note.into_any_element(),
            }
        };
        let mut help = div().flex().flex_col();
        let mut side = div().flex().flex_row().items_center().gap(space::S8);
        if cfg!(windows) {
            let chord = Self::shortcut_chord(cx);
            let recording = self.recording == Some(GLOBAL_SHORTCUT);
            let pending = self.shortcut.pending;
            let value = if recording {
                "Press the new keys".to_owned()
            } else if let Some(chord) = &chord {
                keybinds::display(chord, false)
            } else {
                "None".to_owned()
            };
            let value = div()
                .id("settings-shortcut-value")
                .text_size(text::BODY.size)
                .text_color(if chord.is_some() || recording {
                    colors.ink
                } else {
                    colors.ink3
                })
                .whitespace_nowrap()
                .child(value);
            let value = match recent {
                Some(n) => value
                    .with_animation(
                        ("settings-shortcut-value-fade", n),
                        fade.animation(),
                        |v, t| v.opacity(t),
                    )
                    .into_any_element(),
                None => value.into_any_element(),
            };
            help = help.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child("Opens a new Disk Atlas window from any program. Works only while Disk Atlas runs."),
            );
            if let Some((who, why)) = &self.key_notice
                && *who == GLOBAL_SHORTCUT
            {
                help = help.child(notice("settings-shortcut-note", why.clone()));
            }
            if let Some(error) = self.shortcut.error.clone() {
                help = help.child(notice("settings-shortcut-error", error));
            }
            let change = Self::text_button(
                "settings-shortcut-change",
                if recording {
                    "Cancel"
                } else if chord.is_some() {
                    "Change\u{2026}"
                } else {
                    "Set\u{2026}"
                },
                &self.shortcut_focus[0],
                colors,
                !pending,
                false,
            );
            let change = if pending {
                change.opacity(0.5)
            } else {
                Self::pressable(change, cx, |this, window, cx| {
                    if this.recording == Some(GLOBAL_SHORTCUT) {
                        this.stop_recording();
                        this.key_notice = None;
                        this.note_key_move();
                        cx.notify();
                    } else {
                        this.start_recording(GLOBAL_SHORTCUT, window, cx);
                    }
                })
            };
            let waiting = div()
                .id("settings-shortcut-wait")
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child("Waiting\u{2026}")
                .with_animation(
                    "settings-shortcut-wait-fade",
                    fade.animation(),
                    |label, t| label.opacity(t),
                );
            side = side
                .child(value)
                .when(pending, |side| side.child(waiting))
                .child(change);
            let customised = chord
                .as_deref()
                .is_some_and(|chord| chord != global_shortcut::DEFAULT_CHORD);
            if customised && !recording {
                let clear = Self::text_button(
                    "settings-shortcut-clear",
                    "Reset",
                    &self.shortcut_focus[1],
                    colors,
                    !pending,
                    false,
                );
                side = side.child(if pending {
                    clear.opacity(0.5)
                } else {
                    Self::pressable(clear, cx, |this, _, cx| {
                        this.stop_recording();
                        this.apply_shortcut(None, cx);
                    })
                });
            }
        } else {
            let exe = global_shortcut::exe_text().unwrap_or_default();
            help = help
                .child(
                    div()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .child("Bind this command in your desktop's keyboard settings:"),
                )
                .child(
                    div()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink)
                        .child(exe.clone()),
                );
            let copy = Self::text_button(
                "settings-shortcut-copy",
                "Copy",
                &self.shortcut_focus[2],
                colors,
                true,
                false,
            );
            side = side.child(Self::pressable(copy, cx, |_, _, cx| {
                let exe = global_shortcut::exe_text().unwrap_or_default();
                cx.write_to_clipboard(ClipboardItem::new_string(exe));
            }));
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .min_h(ROW_HEIGHT)
            .py(space::S8)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .gap(space::S8)
                    // The empty slot of the table rows' "changed" dot.
                    .child(div().flex_none().size(metrics::DOT))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(text::BODY.size)
                                    .text_color(colors.ink)
                                    .child("Global shortcut"),
                            )
                            .child(help),
                    ),
            )
            .child(div().flex_none().child(side))
    }

    /// The "Permission to read disks" row: where it stands, and the button that changes it.
    fn render_permission(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let offer = DeviceAccess::offer(cx);
        let busy = offer.busy;
        // The label's ink cross-fades between its enabled and waiting looks, as the permission
        // buttons of the sidebar and the explorer do; instant under reduced motion.
        let animation = motion::timing_for(motion::QUICK, motion::reduced(cx)).animation();
        let (from, to) = if busy {
            (colors.ink, colors.ink3)
        } else {
            (colors.ink3, colors.ink)
        };
        let fade = move |id: &'static str, button: Stateful<Div>| {
            button.with_animation((id, usize::from(busy)), animation.clone(), move |b, t| {
                b.text_color(mix(from, to, t))
            })
        };
        let mut side = div().flex().flex_row().gap(space::S8);
        if offer.remove {
            let button = Self::text_button(
                "settings-permission-remove",
                if busy {
                    "Waiting\u{2026}"
                } else {
                    "Remove permission"
                },
                &self.permission_focus[0],
                colors,
                !busy,
                false,
            );
            side = side.child(fade(
                "settings-permission-remove",
                if busy {
                    button
                } else {
                    Self::pressable(button, cx, |_, _, cx| DeviceAccess::remove(cx))
                },
            ));
        } else if offer.always {
            let button = Self::text_button(
                "settings-permission-always",
                if busy {
                    "Waiting\u{2026}"
                } else {
                    "Always allow"
                },
                &self.permission_focus[1],
                colors,
                !busy,
                false,
            );
            side = side.child(fade(
                "settings-permission-always",
                if busy {
                    button
                } else {
                    Self::pressable(button, cx, |_, _, cx| DeviceAccess::always_allow(cx))
                },
            ));
        }
        let mut help = div().flex().flex_col().child(
            div()
                .text_size(text::SMALL.size)
                .text_color(colors.ink2)
                .child(offer.state_line),
        );
        if let Some(error) = offer.error {
            help = help.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(error),
            );
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .min_h(ROW_HEIGHT)
            .py(space::S8)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child("Permission to read disks"),
                    )
                    .child(help),
            )
            .child(div().flex_none().child(side))
    }

    fn render_about(colors: Colors) -> Div {
        let lines = about_lines();
        Self::card(colors).py(space::S16).gap(space::S8).children(
            lines.into_iter().enumerate().map(|(at, line)| {
                div()
                    .text_size(if at == 0 {
                        text::HEADING.size
                    } else {
                        text::BODY.size
                    })
                    .font_weight(if at == 0 {
                        text::HEADING.weight
                    } else {
                        text::BODY.weight
                    })
                    .text_color(if at == 0 { colors.ink } else { colors.ink2 })
                    .child(line)
            }),
        )
    }

    /// A line of subtitle over a dark strip, drawn by the player's own routine, so a change in the
    /// Subtitles settings above shows before any video is opened (X5 Y13).
    fn render_subtitle_preview(colors: Colors, cx: &mut Context<Self>) -> Div {
        let style = crate::views::media_view::subtitle_style(Settings::get(cx));
        let size = px(18.0 * style.scale);
        div()
            .mt(space::S12)
            .h(px(112.0))
            .rounded(radius::row())
            .bg(colors.well)
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(space::S12 + px(112.0 * style.lift))
            .child(crate::views::media_view::cue_block(
                "The quick brown fox jumps
over the lazy dog",
                false,
                false,
                1,
                size,
                &style,
                &colors,
            ))
    }

    /// The settings of `section` that answer the search.
    fn defs_in(&self, section: Section) -> Vec<&'static SettingDef> {
        #[allow(unused_mut, reason = "tests add rows")]
        let mut defs = rows_of(section, &self.query);
        #[cfg(test)]
        defs.extend(
            self.extra
                .iter()
                .copied()
                .filter(|def| def.section == section && matches(def, &self.query)),
        );
        defs
    }

    /// The right side: the section's name and its content.
    fn render_content(
        &mut self,
        section: Section,
        window: &Window,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let defs = self.defs_in(section);
        let rows: Vec<Stateful<Div>> = defs
            .iter()
            .enumerate()
            .map(|(row, def)| {
                self.render_row(def, row, window, colors, cx)
                    .when(row > 0, |row| row.border_t_1().border_color(colors.line))
            })
            .collect();
        let has_table_rows = SETTINGS
            .iter()
            .any(|def| def.section == section && is_shown(def));
        let mut body = div().flex().flex_col();
        if !rows.is_empty() {
            body = body.child(Self::card(colors).children(rows));
        }
        if section == Section::Appearance && accent_matches(&self.query) {
            body = body.child(self.render_accent(colors, cx));
        }
        match section {
            Section::Keyboard => body = body.child(self.render_keyboard(colors, cx)),
            Section::Appearance
                if self.query.is_empty()
                    || "label names colour accent swatch theme themes glass transparency appearance"
                        .contains(&self.query.to_lowercase()) =>
            {
                body = body.child(self.render_themes(colors, cx));
                body = body.child(self.render_label_names(colors, cx));
            }
            Section::QuickLook
                if self.query.is_empty() || "subtitle".contains(&self.query.to_lowercase()) =>
            {
                body = body.child(Self::render_subtitle_preview(colors, cx));
            }
            Section::Advanced | Section::Browsing => {
                if section == Section::Advanced && storage_matches(&self.query) {
                    body = body.child(self.render_storage(colors, cx));
                }
                body = body.child(self.render_actions(section, colors, cx));
            }
            Section::About => body = body.child(Self::render_about(colors)),
            Section::General => {
                if Settings::get(cx).choice_of("start_at") == "custom" {
                    body = body.child(self.render_start_folder(colors, cx));
                }
                if !integration_rows(&self.query).is_empty() || shortcut_matches(&self.query) {
                    body = body.child(self.render_integration(colors, cx));
                }
                if !actions_for(Section::General, &self.query).is_empty() {
                    body = body.child(self.render_actions(Section::General, colors, cx));
                }
            }
            Section::Disks if permission_matches(&self.query) => {
                body = body.child(
                    Self::card(colors)
                        .mt(space::S12)
                        .child(self.render_permission(colors, cx)),
                );
            }
            _ => {}
        }
        if has_table_rows {
            body = body.child(self.render_section_reset(section, colors, cx));
        }
        // A new section cross-fades in with an 8 px slide; a filtering search only fades.
        let reduced = motion::reduced(cx);
        match self.content_moved {
            Some((at, id, slide)) => {
                let timing = motion::timing_for(
                    if slide {
                        motion::STANDARD
                    } else {
                        motion::QUICK
                    },
                    reduced,
                );
                if at.elapsed() >= timing.duration {
                    return body.into_any_element();
                }
                let slide = slide && !reduced;
                body.id("settings-content")
                    .relative()
                    .with_animation(
                        ("settings-content-move", id as usize),
                        timing.animation(),
                        move |body, delta| {
                            let body = body.opacity(delta);
                            if slide {
                                body.top(space::S8 * (1. - delta))
                            } else {
                                body
                            }
                        },
                    )
                    .into_any_element()
            }
            None => body.into_any_element(),
        }
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let shown = sections_with_matches(&self.query);
        let current = self.current_section();
        let nothing_found = shown.is_empty();

        let search = self.render_search(window, colors, cx);
        let sections = self.render_sections(&shown, current, window, colors, cx);
        let content = if nothing_found {
            div()
                .text_size(text::BODY.size)
                .text_color(colors.ink2)
                .child(format!(
                    "No setting matches \u{201c}{}\u{201d}. Try a shorter word, or press Escape to clear the search.",
                    self.query
                ))
                .into_any_element()
        } else {
            self.render_content(current, window, colors, cx)
        };

        div()
            .id("settings")
            .key_context(SETTINGS_WINDOW)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(|_, _: &FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &FocusPrev, window, _| window.focus_prev()))
            .size_full()
            .flex()
            .flex_row()
            .text_color(colors.ink)
            .child(
                div()
                    .flex_none()
                    .w(LIST_WIDTH)
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(space::S12)
                    .p(space::S12)
                    .bg(colors.chrome)
                    .child(search)
                    .child(sections),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(colors.sheet)
                    .child(
                        div()
                            .flex_none()
                            .px(space::S24)
                            .pt(space::S24)
                            .pb(space::S12)
                            .text_size(text::TITLE.size)
                            .font_weight(text::TITLE.weight)
                            .text_color(colors.ink)
                            .child(section_name(current)),
                    )
                    .child(
                        div()
                            .id(("settings-scroll", current as usize))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(space::S24)
                            .pb(space::S24)
                            .child(content),
                    ),
            )
            // Out of the row's flow, so nothing moves while the menu is shown.
            .children(self.menu.entity().map(|menu| div().absolute().child(menu)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{Entity, TestAppContext};

    use super::*;
    use crate::keymap;
    use crate::state::settings::Platforms;

    // Pure ---------------------------------------------------------------------------------

    #[test]
    fn a_word_of_the_help_line_finds_the_row() {
        let found = rows_of(Section::Browsing, "housekeeping");
        assert!(found.iter().any(|def| def.key == "show_system_items"));
        // Case does not matter, and every word must be there.
        assert!(!rows_of(Section::Browsing, "HOUSEKEEPING Thumbs").is_empty());
        assert!(rows_of(Section::Browsing, "housekeeping zebra").is_empty());
    }

    #[test]
    fn an_option_name_finds_the_row() {
        let found = rows_of(Section::QuickLook, "wireframe");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "ql_model_view");
    }

    #[test]
    fn a_query_matching_two_sections_lists_both_with_counts() {
        let shown = sections_with_matches("show");
        assert!(shown.len() >= 2, "{shown:?}");
        // No query: every section, none dropped.
        assert_eq!(sections_with_matches("").len(), SECTIONS.len());
        assert!(sections_with_matches("zzzzzz").is_empty());
    }

    #[test]
    fn the_sections_without_table_rows_answer_the_search_too() {
        assert_eq!(sections_with_matches("Alt+Up"), [(Section::Keyboard, 1)]);
        assert_eq!(sections_with_matches("F2"), [(Section::Keyboard, 1)]);
        assert_eq!(
            sections_with_matches("cache folder"),
            [(Section::Advanced, 1)]
        );
        assert_eq!(sections_with_matches("never writes"), [(Section::About, 1)]);
    }

    #[test]
    fn hidden_rows_and_other_platforms_are_never_listed() {
        for section in SECTIONS {
            for def in rows_of(section, "") {
                assert!(!matches!(def.kind, SettingKind::Hidden), "{}", def.key);
                assert!(def.platforms.here(), "{}", def.key);
            }
        }
        let listed: usize = SECTIONS.iter().map(|s| rows_of(*s, "").len()).sum();
        let table = SETTINGS.iter().filter(|d| is_shown(d)).count();
        assert_eq!(listed, table, "every shown setting is in a listed section");
    }

    #[test]
    fn steppers_clamp_to_their_range() {
        assert_eq!(stepped_int(64, 4096, 256, 1), 384);
        assert_eq!(stepped_int(64, 4096, 256, -1), 128);
        assert_eq!(stepped_int(64, 4096, 4096, 1), 4096);
        assert_eq!(stepped_int(64, 4096, 64, -1), 64);
        assert_eq!(stepped_int(0, 10, 5, 1), 6);
        assert_eq!(stepped_int(5, 5, 5, 1), 5);
        assert_eq!(stepped_int(i64::MIN, i64::MAX, i64::MAX, 1), i64::MAX);
    }

    #[test]
    fn the_startup_request_names_a_section_and_a_search() {
        assert_eq!(
            parse_request("browsing"),
            (Some(Section::Browsing), String::new())
        );
        assert_eq!(
            parse_request("folder_sizes:watch"),
            (Some(Section::Browsing), "watch".to_owned())
        );
        assert_eq!(parse_request(":hidden"), (None, "hidden".to_owned()));
        assert_eq!(parse_request("nonsense"), (None, String::new()));
        for section in SECTIONS {
            assert_eq!(section_from_key(section_key(section)), Some(section));
        }
    }

    #[test]
    fn query_text_is_one_short_line() {
        assert_eq!(clean_query("a\nb\tc", 100), "abc");
        assert_eq!(clean_query("\u{e9}\u{e9}\u{e9}", 4), "\u{e9}\u{e9}");
    }

    // The window ---------------------------------------------------------------------------

    static SWITCH: SettingDef = SettingDef {
        key: "test_switch",
        section: Section::General,
        label: "A switch",
        help: "Switches",
        kind: SettingKind::Bool { default: false },
        platforms: Platforms::ALL,
    };
    static TWO: SettingDef = SettingDef {
        key: "test_two",
        section: Section::General,
        label: "Two",
        help: "Two options",
        kind: SettingKind::Choice {
            options: &[("a", "A"), ("b", "B")],
            default: "a",
        },
        platforms: Platforms::ALL,
    };
    static FOUR: SettingDef = SettingDef {
        key: "test_four",
        section: Section::General,
        label: "Four",
        help: "Four options",
        kind: SettingKind::Choice {
            options: &[("a", "A"), ("b", "B"), ("c", "C"), ("d", "D")],
            default: "a",
        },
        platforms: Platforms::ALL,
    };
    static SIX: SettingDef = SettingDef {
        key: "test_six",
        section: Section::General,
        label: "Six",
        help: "Six options, so a menu",
        kind: SettingKind::Choice {
            options: &[
                ("a", "A"),
                ("b", "B"),
                ("c", "C"),
                ("d", "D"),
                ("e", "E"),
                ("f", "F"),
            ],
            default: "a",
        },
        platforms: Platforms::ALL,
    };
    static NUMBER: SettingDef = SettingDef {
        key: "test_number",
        section: Section::General,
        label: "A number",
        help: "Counts",
        kind: SettingKind::Int {
            min: 1,
            max: 9,
            default: 3,
            unit: "things",
        },
        platforms: Platforms::ALL,
    };

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::theme::init(cx).ok();
            keymap::init(cx);
            cx.set_global(Settings::defaults());
            cx.on_window_closed(|cx| {
                aux_window::window_closed(cx);
            })
            .detach();
        });
    }

    /// The view alone in a window, with the synthetic rows added.
    fn view_window(
        cx: &mut TestAppContext,
        section: Section,
        extra: &[&'static SettingDef],
    ) -> (gpui::WindowHandle<SettingsView>, Entity<SettingsView>) {
        let extra = extra.to_vec();
        let window = cx.add_window(move |_, cx| {
            let mut view = SettingsView::new(Some(section), "", cx);
            view.extra = extra;
            view
        });
        let view = window.root(cx).expect("the window has its view");
        cx.run_until_parked();
        (window, view)
    }

    fn slot_handle(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| cx.global::<SettingsSlot>().handle)
            .expect("the window is open")
    }

    fn slot_view(cx: &mut TestAppContext) -> Entity<SettingsView> {
        cx.update(|cx| cx.global::<SettingsSlot>().view.clone())
            .and_then(|view| view.upgrade())
            .expect("the view is alive")
    }

    #[gpui::test]
    fn every_kind_of_setting_draws_a_row(cx: &mut TestAppContext) {
        setup(cx);
        let (_, view) = view_window(cx, Section::General, &[&SWITCH, &TWO, &FOUR, &SIX, &NUMBER]);
        view.read_with(cx, |view, _| {
            for key in [
                "test_switch",
                "test_two",
                "test_four",
                "test_six",
                "test_number",
            ] {
                assert!(view.controls.contains_key(key), "{key} was not drawn");
            }
            // The table's own rows of the section too.
            assert!(view.controls.contains_key("start_at"));
            assert!(view.controls.contains_key("confirm_recycle"));
        });
    }

    #[gpui::test]
    fn every_section_draws(cx: &mut TestAppContext) {
        setup(cx);
        let (_, view) = view_window(cx, Section::General, &[]);
        for section in SECTIONS {
            view.update(cx, |view, cx| view.select_section(section, cx));
            cx.run_until_parked();
            view.read_with(cx, |view, _| assert_eq!(view.current_section(), section));
        }
        // A search with nothing found draws its message instead.
        view.update(cx, |view, cx| view.set_query("zzzzzz".into(), cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_change_made_in_the_window_shows_in_settings_and_wakes_observers(cx: &mut TestAppContext) {
        setup(cx);
        let woken = Rc::new(Cell::new(0));
        let counter = Rc::clone(&woken);
        cx.update(|cx| {
            cx.observe_global::<Settings>(move |_| counter.set(counter.get() + 1))
                .detach();
        });
        let (window, view) = view_window(cx, Section::Appearance, &[]);
        view.update(cx, |view, cx| {
            view.nudge("theme", 1, cx);
            view.nudge("density", -1, cx);
        });
        cx.update(|cx| {
            let settings = Settings::get(cx);
            assert_eq!(settings.choice_of("theme"), "light");
            assert_eq!(settings.choice_of("density"), "compact");
        });
        assert!(woken.get() >= 1, "no observer heard the changes");
        // Space on the focused switch of Browsing flips show_system_items.
        view.update(cx, |view, cx| view.select_section(Section::Browsing, cx));
        cx.run_until_parked();
        window
            .update(cx, |view, window, _| {
                let focus = view.controls["show_system_items"].clone();
                window.focus(&focus);
            })
            .expect("window");
        cx.simulate_keystrokes(window.into(), "space");
        cx.update(|cx| assert!(Settings::get(cx).bool_of("show_system_items")));
        cx.simulate_keystrokes(window.into(), "space");
        cx.update(|cx| assert!(!Settings::get(cx).bool_of("show_system_items")));
    }

    #[gpui::test]
    fn right_and_left_move_a_segmented_control_and_stop_at_the_ends(cx: &mut TestAppContext) {
        setup(cx);
        let (window, _) = view_window(cx, Section::Appearance, &[]);
        window
            .update(cx, |view, window, _| {
                let focus = view.controls["density"].clone();
                window.focus(&focus);
            })
            .expect("window");
        cx.simulate_keystrokes(window.into(), "right right right");
        cx.update(|cx| assert_eq!(Settings::get(cx).choice_of("density"), "roomy"));
        cx.simulate_keystrokes(window.into(), "left");
        cx.update(|cx| assert_eq!(Settings::get(cx).choice_of("density"), "regular"));
    }

    #[gpui::test]
    fn the_stepper_moves_and_clamps(cx: &mut TestAppContext) {
        setup(cx);
        let (_, view) = view_window(cx, Section::Disks, &[]);
        view.update(cx, |view, cx| {
            for _ in 0..200 {
                view.nudge("cache_megabytes", 1, cx);
            }
        });
        cx.update(|cx| assert_eq!(Settings::get(cx).int_of("cache_megabytes"), 4096));
        view.update(cx, |view, cx| {
            for _ in 0..200 {
                view.nudge("cache_megabytes", -1, cx);
            }
        });
        cx.update(|cx| assert_eq!(Settings::get(cx).int_of("cache_megabytes"), 64));
    }

    #[gpui::test]
    fn a_menu_choice_sets_the_setting(cx: &mut TestAppContext) {
        setup(cx);
        let (_, view) = view_window(cx, Section::General, &[&SIX]);
        // A key that is not in the table is refused by Settings; that must not panic.
        view.update(cx, |view, cx| view.pick("test_six", 3, cx));
        view.update(cx, |view, cx| view.pick("size_units", 2, cx));
        cx.update(|cx| assert_eq!(Settings::get(cx).choice_of("size_units"), "binary"));
    }

    #[gpui::test]
    fn reset_restores_the_default_and_a_section_reset_resets_all_its_keys(cx: &mut TestAppContext) {
        setup(cx);
        cx.update(|cx| {
            Settings::set(cx, "show_hidden", SettingValue::Bool(true));
            Settings::set(cx, "packages_as_folders", SettingValue::Bool(true));
            Settings::set(cx, "theme", SettingValue::Choice("dark"));
            assert!(!Settings::get(cx).is_default("show_hidden"));
            Settings::reset(cx, "show_hidden");
            assert!(Settings::get(cx).is_default("show_hidden"));
            assert!(!Settings::get(cx).bool_of("show_hidden"));
            Settings::set(cx, "show_hidden", SettingValue::Bool(true));
            reset_section(cx, Section::Browsing);
            let settings = Settings::get(cx);
            assert!(!settings.bool_of("show_hidden"));
            assert!(!settings.bool_of("packages_as_folders"));
            // Another section is left alone.
            assert_eq!(settings.choice_of("theme"), "dark");
            reset_all(cx);
            assert_eq!(Settings::get(cx).choice_of("theme"), "system");
        });
    }

    #[gpui::test]
    fn escape_clears_the_search_then_closes_and_a_second_request_reuses_the_window(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        cx.update(|cx| show(cx, Some(Section::Browsing), "hidden"));
        cx.run_until_parked();
        let handle = slot_handle(cx);
        assert_eq!(cx.windows().len(), 1);
        // A second request brings the same window forward and applies its section.
        cx.update(|cx| show(cx, Some(Section::Keyboard), ""));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        let view = slot_view(cx);
        view.read_with(cx, |view, _| assert_eq!(view.section, Section::Keyboard));
        cx.update(|cx| show(cx, Some(Section::Browsing), "hidden"));
        view.read_with(cx, |view, _| assert_eq!(view.query, "hidden"));
        cx.simulate_keystrokes(handle, "escape");
        view.read_with(cx, |view, _| assert_eq!(view.query, ""));
        assert!(cx.windows().contains(&handle));
        cx.simulate_keystrokes(handle, "escape");
        assert!(!cx.windows().contains(&handle));
        // Closed, it opens again.
        cx.update(open);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
    }

    #[gpui::test]
    fn typing_filters_and_ctrl_f_focuses_the_field(cx: &mut TestAppContext) {
        setup(cx);
        cx.update(open);
        cx.run_until_parked();
        let handle = slot_handle(cx);
        let view = slot_view(cx);
        cx.simulate_keystrokes(handle, "secondary-f");
        cx.simulate_input(handle, "housekeeping");
        view.read_with(cx, |view, _| {
            assert_eq!(view.query, "housekeeping");
            assert_eq!(view.current_section(), Section::Browsing);
        });
        cx.simulate_keystrokes(handle, "backspace");
        view.read_with(cx, |view, _| assert_eq!(view.query, "housekeepin"));
    }

    #[gpui::test]
    fn the_bounds_of_the_window_are_kept_in_settings(cx: &mut TestAppContext) {
        setup(cx);
        cx.update(open);
        cx.run_until_parked();
        let handle = slot_handle(cx);
        cx.simulate_keystrokes(handle, "escape");
        let saved = cx.update(|cx| aux_window::remembered(cx, BOUNDS_KEY));
        assert!(saved.is_some(), "closing remembers the bounds");
        cx.update(|cx| {
            assert!(Settings::get(cx).text_of("window.settings").is_some());
        });
    }
}
