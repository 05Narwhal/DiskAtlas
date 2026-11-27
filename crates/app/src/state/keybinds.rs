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

//! The commands whose keys a person can change (Settings > Keyboard), and the pure rules for it.
//!
//! `keymap.rs` binds every key. The commands here are the ones a person is likely to want on
//! another key: each has an id, the keys it ships with and where they apply. A saved override is
//! the setting `key.<id> = <chord>` (a GPUI keystroke such as `secondary-shift-n`, where
//! "secondary" is Ctrl, or Cmd on macOS), or `key.<id> = none` for no key at all. Menus and
//! tooltips read the live keymap, so a change shows everywhere without extra work.

use gpui::{KeyBinding, Keystroke};

use crate::keymap::{self, context, file_list, host_ops, quick_look, workspace};

/// Where a command's keys apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Anywhere in the main window.
    App,
    /// Only while the file list has focus.
    List,
}

impl Scope {
    /// The GPUI key context to bind in.
    pub fn context(self) -> Option<&'static str> {
        match self {
            Scope::App => None,
            Scope::List => Some(keymap::FILE_LIST),
        }
    }
}

/// One command a person can rebind.
pub struct Command {
    /// The key of the setting: `key.<id>`.
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    /// The chords it ships with. A saved chord replaces all of them.
    pub defaults: &'static [&'static str],
    pub scope: Scope,
    /// Builds the binding of one chord.
    bind: fn(&str, Option<&'static str>) -> KeyBinding,
}

macro_rules! command {
    ($id:literal, $group:literal, $label:literal, [$($key:literal),+], $scope:ident, $action:expr) => {
        Command {
            id: $id,
            group: $group,
            label: $label,
            defaults: &[$($key),+],
            scope: Scope::$scope,
            bind: |keys, context| KeyBinding::new(keys, $action, context),
        }
    };
}

/// Every rebindable command, grouped as Settings lists them.
pub static COMMANDS: &[Command] = &[
    command!(
        "go_back",
        "Moving around",
        "Go back",
        ["alt-left"],
        App,
        workspace::GoBack
    ),
    command!(
        "go_forward",
        "Moving around",
        "Go forward",
        ["alt-right"],
        App,
        workspace::GoForward
    ),
    command!(
        "go_up",
        "Moving around",
        "Go to the enclosing folder",
        ["alt-up"],
        App,
        workspace::GoUp
    ),
    command!(
        "refresh",
        "Moving around",
        "Read this folder again",
        ["f5"],
        App,
        workspace::Refresh
    ),
    command!(
        "edit_path",
        "Moving around",
        "Edit the path",
        ["secondary-l", "alt-d"],
        App,
        workspace::EditPath
    ),
    command!(
        "show_in_folder",
        "Moving around",
        "Show a search result in its folder",
        ["secondary-enter"],
        List,
        file_list::ShowInFolder
    ),
    command!(
        "open_in_app",
        "Moving around",
        "Open a file of this computer in its app",
        ["shift-enter"],
        List,
        file_list::OpenInApp
    ),
    command!(
        "search",
        "Searching",
        "Search this volume",
        ["secondary-f"],
        App,
        workspace::Search
    ),
    command!(
        "select_all",
        "Files",
        "Select all",
        ["secondary-a"],
        List,
        file_list::SelectAll
    ),
    command!("rename", "Files", "Rename", ["f2"], List, host_ops::Rename),
    command!(
        "new_folder",
        "Files",
        "New folder",
        ["secondary-shift-n"],
        List,
        host_ops::NewFolder
    ),
    command!(
        "duplicate",
        "Files",
        "Duplicate",
        ["secondary-d"],
        List,
        context::Duplicate
    ),
    command!(
        "move_to_trash",
        "Files",
        "Move to the Recycle Bin",
        ["delete"],
        List,
        host_ops::MoveToTrash
    ),
    command!(
        "delete_permanently",
        "Files",
        "Delete for good",
        ["shift-delete"],
        List,
        host_ops::DeletePermanently
    ),
    command!(
        "undo",
        "Files",
        "Undo",
        ["secondary-z"],
        List,
        host_ops::Undo
    ),
    command!(
        "redo",
        "Files",
        "Redo",
        ["secondary-y", "secondary-shift-z"],
        List,
        host_ops::Redo
    ),
    command!(
        "copy",
        "Files",
        "Copy",
        ["secondary-c"],
        List,
        host_ops::CopyItems
    ),
    command!(
        "cut",
        "Files",
        "Cut",
        ["secondary-x"],
        List,
        host_ops::CutItems
    ),
    command!(
        "paste",
        "Files",
        "Paste",
        ["secondary-v"],
        List,
        host_ops::PasteItems
    ),
    command!(
        "paste_into",
        "Files",
        "Paste into the selected folder",
        ["secondary-shift-v"],
        List,
        host_ops::PasteIntoItems
    ),
    command!(
        "copy_to_computer",
        "Files",
        "Copy to this computer",
        ["secondary-shift-c"],
        List,
        workspace::CopyToComputer
    ),
    command!(
        "quick_look",
        "Files",
        "Open or close Quick Look",
        ["space"],
        List,
        quick_look::Toggle
    ),
    command!(
        "properties",
        "Window",
        "Properties",
        ["alt-enter", "secondary-i"],
        App,
        workspace::Properties
    ),
    command!(
        "toggle_details",
        "Window",
        "Show or hide the details pane",
        ["secondary-shift-i"],
        App,
        workspace::ToggleDetails
    ),
    command!(
        "toggle_hidden",
        "Window",
        "Show or hide hidden items",
        ["secondary-shift-."],
        App,
        workspace::ToggleHidden
    ),
    command!(
        "show_list",
        "Window",
        "Show as a list",
        ["secondary-1"],
        App,
        workspace::ShowList
    ),
    command!(
        "show_icons",
        "Window",
        "Show as icons",
        ["secondary-2"],
        App,
        workspace::ShowIcons
    ),
    command!(
        "show_space_map",
        "Window",
        "Show as the space map",
        ["secondary-3"],
        App,
        workspace::ShowSpaceMap
    ),
    command!(
        "open_image",
        "Window",
        "Open a disk image",
        ["secondary-o"],
        App,
        workspace::OpenImage
    ),
    command!(
        "open_image_folder",
        "Window",
        "Open a disk image that is a folder",
        ["secondary-shift-o"],
        App,
        workspace::OpenImageFolder
    ),
    command!(
        "new_window",
        "Window",
        "Open a new window",
        ["secondary-n"],
        App,
        workspace::NewWindow
    ),
    command!(
        "eject",
        "Window",
        "Eject the disk being browsed",
        ["secondary-shift-e"],
        App,
        workspace::EjectDisk
    ),
    command!(
        "open_settings",
        "Window",
        "Open Settings",
        ["secondary-,"],
        App,
        workspace::OpenSettings
    ),
    command!(
        "open_log",
        "Window",
        "Open the log",
        ["secondary-shift-l"],
        App,
        workspace::OpenLogConsole
    ),
];

/// The command with this id.
pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// The settings key a command's override lives under.
pub fn setting_key(id: &str) -> String {
    format!("key.{id}")
}

/// What a saved value means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// No override: the defaults.
    Default,
    /// The command has no key.
    Unbound,
    /// The command has this one chord.
    Chord(String),
}

/// Reads a saved value. A value that is not a valid chord is `Default`, so a hand-edited file can
/// never leave a command unreachable by mistake.
pub fn read_saved(value: Option<&str>) -> Saved {
    match value.map(str::trim) {
        None | Some("") => Saved::Default,
        Some(v) if v.eq_ignore_ascii_case("none") => Saved::Unbound,
        Some(v) => normalize(v).map_or(Saved::Default, Saved::Chord),
    }
}

/// The chords a command answers to, given what is saved for it.
pub fn chords(command: &Command, saved: &Saved) -> Vec<String> {
    match saved {
        Saved::Default => command.defaults.iter().map(|c| (*c).to_owned()).collect(),
        Saved::Unbound => Vec::new(),
        Saved::Chord(chord) => vec![chord.clone()],
    }
}

/// A chord in the canonical spelling, or `None` when it is not one key with its modifiers.
pub fn normalize(chord: &str) -> Option<String> {
    let parsed = Keystroke::parse(chord.trim()).ok()?;
    chord_of(&parsed)
}

/// The canonical text of a keystroke, or `None` when it cannot be a shortcut: a modifier alone,
/// a key with a key character attached, Escape (it always closes things), Tab and Enter without a
/// modifier (they move focus and activate controls), and a plain typed key (it would break typing
/// a name).
pub fn chord_of(keystroke: &Keystroke) -> Option<String> {
    let key = keystroke.key.as_str();
    if key.is_empty()
        || matches!(
            key,
            "shift" | "control" | "alt" | "platform" | "function" | "escape"
        )
    {
        return None;
    }
    let m = keystroke.modifiers;
    if m.function || key.len() > 24 || key.contains(char::is_whitespace) && key != "space" {
        return None;
    }
    let command_key = m.control || m.platform || m.alt;
    // Keys that need no modifier: function keys and the named keys. Space is the default of
    // Quick Look; GPUI gives it no `key_char` on Windows, so it is read by name (X3 item 11).
    let allowed_bare = is_function_key(key)
        || matches!(
            key,
            "delete"
                | "menu"
                | "space"
                | "enter"
                | "backspace"
                | "insert"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "left"
                | "right"
                | "up"
                | "down"
        );
    if !command_key && !allowed_bare && !(m.shift && matches!(key, "delete" | "enter")) {
        return None;
    }
    let mut out = String::new();
    // Ctrl on Windows and Linux, Cmd on macOS, is written "secondary" so the file moves between
    // systems. The other of the two is written by name.
    let (secondary, other) = if cfg!(target_os = "macos") {
        (m.platform, m.control)
    } else {
        (m.control, m.platform)
    };
    if secondary {
        out.push_str("secondary-");
    }
    if other {
        out.push_str(if cfg!(target_os = "macos") {
            "ctrl-"
        } else {
            "cmd-"
        });
    }
    if m.alt {
        out.push_str("alt-");
    }
    if m.shift {
        out.push_str("shift-");
    }
    out.push_str(key);
    Some(out)
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

/// True when two scopes can both match one keypress, so a chord in both is a conflict.
fn overlap(a: Scope, b: Scope) -> bool {
    // `App` bindings apply everywhere in the window, the list included; `List` ones only there.
    a == Scope::App || b == Scope::App || a == b
}

/// The other command that already uses `chord` where `command` would, if any. `saved_of` gives
/// the saved value of a command id.
pub fn conflict(
    command: &Command,
    chord: &str,
    saved_of: &dyn Fn(&str) -> Saved,
) -> Option<&'static Command> {
    COMMANDS.iter().find(|other| {
        other.id != command.id
            && overlap(other.scope, command.scope)
            && chords(other, &saved_of(other.id))
                .iter()
                .any(|c| c == chord)
    })
}

/// The chord as a person reads it: "Ctrl+Shift+N", or "⌃⇧N" style on macOS.
pub fn display(chord: &str, mac: bool) -> String {
    let Ok(keystroke) = Keystroke::parse(chord) else {
        return chord.to_owned();
    };
    let m = keystroke.modifiers;
    let mut out = String::new();
    let mut part = |symbol: &str, name: &str| {
        if mac {
            out.push_str(symbol);
        } else {
            out.push_str(name);
            out.push('+');
        }
    };
    if m.control {
        part("\u{2303}", "Ctrl");
    }
    if m.alt {
        part("\u{2325}", "Alt");
    }
    if m.shift {
        part("\u{21E7}", "Shift");
    }
    if m.platform {
        part(
            "\u{2318}",
            if cfg!(target_os = "windows") {
                "Win"
            } else {
                "Super"
            },
        );
    }
    out.push_str(&key_label(&keystroke.key));
    out
}

/// The name of a key: letters upper case, the rest as a word.
pub fn key_label(key: &str) -> String {
    match key {
        "escape" => "Esc".into(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDn".into(),
        _ => {
            let mut chars = key.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// Binds every command's chords. `saved_of` gives the saved value of a command id.
pub fn bindings(saved_of: &dyn Fn(&str) -> Saved) -> Vec<KeyBinding> {
    let mut out = Vec::new();
    for command in COMMANDS {
        for chord in chords(command, &saved_of(command.id)) {
            // Defaults are valid by the test below; a saved chord was normalized on the way in.
            out.push((command.bind)(&chord, command.scope.context()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn none(_: &str) -> Saved {
        Saved::Default
    }

    #[test]
    fn the_table_is_sound() {
        let mut ids = HashSet::new();
        for command in COMMANDS {
            assert!(ids.insert(command.id), "duplicate id {}", command.id);
            for chord in command.defaults {
                assert!(Keystroke::parse(chord).is_ok(), "{chord}");
            }
        }
        // No two commands ship with the same chord where both apply.
        for command in COMMANDS {
            for chord in command.defaults {
                let clash = conflict(command, chord, &none);
                assert!(
                    clash.is_none(),
                    "{} and {} share {chord}",
                    command.id,
                    clash.map_or("", |c| c.id)
                );
            }
        }
        assert_eq!(
            bindings(&none).len(),
            COMMANDS.iter().map(|c| c.defaults.len()).sum::<usize>()
        );
    }

    #[test]
    fn saved_values_read_safely() {
        assert_eq!(read_saved(None), Saved::Default);
        assert_eq!(read_saved(Some("  ")), Saved::Default);
        assert_eq!(read_saved(Some("None")), Saved::Unbound);
        // Garbage, a bare letter and a modifier alone fall back to the defaults.
        for bad in [
            "",
            "ctrl-",
            "q",
            "shift",
            "ctrl-a-b-c",
            "escape",
            "\u{0}",
            "ctrl-\n",
        ] {
            assert_eq!(read_saved(Some(bad)), Saved::Default, "{bad:?}");
        }
        assert_eq!(read_saved(Some("f6")), Saved::Chord("f6".into()));
        // Case and spelling are normalized.
        assert_eq!(
            read_saved(Some("secondary-shift-N")),
            read_saved(Some("secondary-shift-n"))
        );
    }

    #[test]
    fn a_recorded_key_is_spelled_the_same_everywhere() {
        let k = |s: &str| Keystroke::parse(s).unwrap();
        assert_eq!(
            chord_of(&k("ctrl-shift-n")).as_deref(),
            if cfg!(target_os = "macos") {
                Some("ctrl-shift-n")
            } else {
                Some("secondary-shift-n")
            }
        );
        assert_eq!(chord_of(&k("f2")).as_deref(), Some("f2"));
        assert_eq!(chord_of(&k("delete")).as_deref(), Some("delete"));
        assert_eq!(
            chord_of(&k("shift-delete")).as_deref(),
            Some("shift-delete")
        );
        assert_eq!(chord_of(&k("a")), None);
        assert_eq!(chord_of(&k("shift-a")), None);
        assert_eq!(chord_of(&k("tab")), None);
        assert_eq!(chord_of(&k("ctrl-tab")).as_deref(), Some("secondary-tab"));
        assert_eq!(chord_of(&k("space")).as_deref(), Some("space"));
        assert_eq!(chord_of(&k("pagedown")).as_deref(), Some("pagedown"));
        assert_eq!(chord_of(&k("alt-escape")), None);
    }

    #[test]
    fn conflicts_see_scopes_and_saved_keys() {
        let rename = command("rename").unwrap();
        let search = command("search").unwrap();
        // A list key against an app key is a conflict; a free chord is not.
        assert_eq!(
            conflict(rename, "secondary-f", &none).map(|c| c.id),
            Some("search")
        );
        assert!(conflict(rename, "f9", &none).is_none());
        // A command's own chord is not a conflict with itself.
        assert!(conflict(search, "secondary-f", &none).is_none());
        // A saved key counts, and an unbound command's defaults do not.
        let saved = |id: &str| match id {
            "refresh" => Saved::Chord("f9".into()),
            "search" => Saved::Unbound,
            _ => Saved::Default,
        };
        assert_eq!(
            conflict(rename, "f9", &saved).map(|c| c.id),
            Some("refresh")
        );
        assert!(conflict(rename, "f5", &saved).is_none());
        assert!(conflict(rename, "secondary-f", &saved).is_none());
        // Two list-only commands collide; a list and an app command collide too (checked above).
        assert_eq!(
            conflict(command("cut").unwrap(), "secondary-c", &none).map(|c| c.id),
            Some("copy")
        );
    }

    #[test]
    fn chords_read_as_text() {
        if !cfg!(target_os = "macos") {
            assert_eq!(display("secondary-shift-n", false), "Ctrl+Shift+N");
        }
        assert_eq!(display("f2", false), "F2");
        assert_eq!(display("alt-up", false), "Alt+Up");
        assert!(!display("garbage--", false).is_empty());
    }
}
