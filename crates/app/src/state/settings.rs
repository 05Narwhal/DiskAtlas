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

//! The settings store (`r10-everyday.md` 8.1). One table, [`SETTINGS`], describes every setting;
//! the file reader and writer and the typed [`Settings`] global are driven by it. The file is
//! `<config dir>/settings`: `key = value` lines, `#` comments, unknown keys and ignored bad lines
//! written back as they were. It is read once, before the first window opens, and written in the
//! background (temporary file in the same folder, then rename). Nothing here writes outside the
//! config folder.

// The settings window (R10b) and the views that read settings arrive later; until then most of
// this API has no caller.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use gpui::{App, Global};

use super::temp_file;

/// The settings file's name inside the config folder.
const FILE_NAME: &str = "settings";
/// The temporary file a save writes first, in the same folder.
/// Keys that may repeat, one line per value.
const REPEATED_KEYS: [&str; 4] = [
    "pinned",
    "recent_image",
    // The folders visited and the files opened, for the sidebar extras (X3 L3).
    "history.folders",
    "history.files",
];
/// Prefixes of the key families; each key of a family is one hidden text entry.
const FAMILY_PREFIXES: [&str; 9] = [
    // Widths of the list columns: `columns.<kind>.<column>` (X2 L4).
    "columns.",
    "extension.",
    "hfs_encoding.",
    "key.",
    "label_name.",
    // The command palette's recent commands: `palette.recent` (Y5 Q3).
    "palette.",
    // Where new windows open: `start.custom` (the chosen folder), `start.last` (the last folder
    // shown) (X3 Z13).
    "start.",
    "system.",
    // The theme chosen for a slot: `theme.day`, `theme.night` (X2 L1).
    "theme.",
];

/// A group of settings in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Appearance,
    Browsing,
    FolderSizes,
    Disks,
    QuickLook,
    Copying,
    Keyboard,
    Hop,
    Extensions,
    Advanced,
    About,
}

/// Where a setting exists.
#[derive(Debug, Clone, Copy)]
pub struct Platforms {
    pub windows: bool,
    pub macos: bool,
    pub linux: bool,
}

impl Platforms {
    /// Every platform.
    pub const ALL: Self = Self {
        windows: true,
        macos: true,
        linux: true,
    };

    /// Whether the platform this build runs on is included.
    pub const fn here(self) -> bool {
        if cfg!(windows) {
            self.windows
        } else if cfg!(target_os = "macos") {
            self.macos
        } else {
            self.linux
        }
    }
}

/// What a setting holds.
#[derive(Debug, Clone, Copy)]
pub enum SettingKind {
    Bool {
        default: bool,
    },
    /// `options` are (value, label); the value is the word written in the file.
    Choice {
        options: &'static [(&'static str, &'static str)],
        default: &'static str,
    },
    Int {
        min: i64,
        max: i64,
        default: i64,
        unit: &'static str,
    },
    /// Stored, not shown: window bounds, last destination, pins.
    Hidden,
}

impl SettingDef {
    /// The help line. "Experimental features" names the formats the engine can write.
    #[must_use]
    pub fn help_text(&self) -> &'static str {
        static EXPERIMENTAL: std::sync::LazyLock<&'static str> = std::sync::LazyLock::new(|| {
            let names = disk_atlas_lib::fs::writable::writable_formats().join(", ");
            Box::leak(
                format!(
                    "Lets Disk Atlas offer writing to the disks it reads itself ({names} today). Off, those volumes stay read-only"
                )
                .into_boxed_str(),
            )
        });
        if self.key == "experimental.enabled" {
            *EXPERIMENTAL
        } else {
            self.help
        }
    }
}

/// One setting.
#[derive(Debug, Clone, Copy)]
pub struct SettingDef {
    pub key: &'static str,
    pub section: Section,
    pub label: &'static str,
    /// One line under the label. Says what changes, in plain words.
    pub help: &'static str,
    pub kind: SettingKind,
    /// Left out of the window (and ignored in the file) elsewhere.
    pub platforms: Platforms,
}

/// A value of a setting.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    /// The option's value word.
    Choice(&'static str),
    Int(i64),
    /// A hidden key's text.
    Text(String),
}

/// A setting that exists on Windows only.
const WINDOWS_ONLY: Platforms = Platforms {
    windows: true,
    macos: false,
    linux: false,
};

const fn boolean(
    key: &'static str,
    section: Section,
    label: &'static str,
    help: &'static str,
    default: bool,
) -> SettingDef {
    SettingDef {
        key,
        section,
        label,
        help,
        kind: SettingKind::Bool { default },
        platforms: Platforms::ALL,
    }
}

const fn choice(
    key: &'static str,
    section: Section,
    label: &'static str,
    help: &'static str,
    options: &'static [(&'static str, &'static str)],
    default: &'static str,
) -> SettingDef {
    SettingDef {
        key,
        section,
        label,
        help,
        kind: SettingKind::Choice { options, default },
        platforms: Platforms::ALL,
    }
}

const fn hidden(key: &'static str, section: Section) -> SettingDef {
    SettingDef {
        key,
        section,
        label: "",
        help: "",
        kind: SettingKind::Hidden,
        platforms: Platforms::ALL,
    }
}

/// Every setting, in the order the window shows them. Families (`extension.<name>`,
/// `hfs_encoding.<id>`) are not listed; see [`Settings::dynamic`].
pub static SETTINGS: &[SettingDef] = &[
    // General
    choice(
        "start_at",
        Section::General,
        "New windows open at",
        "Where a new window opens; Ctrl+N and a second launch follow it too",
        &[
            ("home", "Home"),
            ("this_computer", "This computer"),
            ("last_place", "Last location"),
            ("custom", "Custom folder"),
        ],
        "home",
    ),
    choice(
        "spring_delay",
        Section::General,
        "Open folders while dragging",
        "Hold a dragged item over a folder and its outline flashes, then the folder opens",
        &[
            ("off", "Off"),
            ("short", "Short"),
            ("medium", "Medium"),
            ("long", "Long"),
        ],
        "medium",
    ),
    choice(
        "size_units",
        Section::General,
        "Size units",
        "How sizes are counted",
        &[
            ("system", "As this system does"),
            ("decimal", "1 GB = 1000 MB"),
            ("binary", "1 GB = 1024 MB"),
        ],
        "system",
    ),
    boolean(
        "confirm_recycle",
        Section::General,
        "Confirm before recycling",
        "Ask before moving things to the Recycle Bin",
        false,
    ),
    // X4 S1: the resident process (Windows). The sign-in entry, the keeper window and the hotkeys
    // follow these two (`lifecycle::sync`).
    SettingDef {
        platforms: WINDOWS_ONLY,
        ..boolean(
            "general.resident",
            Section::General,
            "Start with Windows and keep running in the background",
            "Disk Atlas starts when you sign in and stays running after its last window closes. Win+E and the global shortcut work only while it runs",
            true,
        )
    },
    SettingDef {
        platforms: WINDOWS_ONLY,
        ..boolean(
            "integration.win_e",
            Section::General,
            "Win+E opens Disk Atlas",
            "The Windows key and E open a new Disk Atlas window instead of File Explorer. Works only while Disk Atlas runs",
            false,
        )
    },
    // Y4 U8: apps that call `atlas-picker` get Disk Atlas as their file dialog; off, the system's
    // dialog (`picker::FOR_APPS_SETTING`, exit 3 of `--pick`). The Linux portal is not affected.
    boolean(
        "general.picker_for_apps",
        Section::General,
        "Let other apps use Disk Atlas as their file dialog",
        "Apps built with atlas-picker open this picker when they ask for a file or folder. Off, they show the system's dialog",
        true,
    ),
    // Y2 item 15: gates "Enable writing" (the gate itself is lane H's, H1).
    boolean(
        "experimental.enabled",
        Section::General,
        "Experimental features",
        // Shown through `SettingDef::help_text`, which names the formats the engine can write.
        "Lets Disk Atlas offer writing to the disks it reads itself. Off, those volumes stay read-only",
        false,
    ),
    // Appearance
    choice(
        "theme",
        Section::Appearance,
        "Theme",
        "Follow the system, or always use the light or dark theme",
        &[("system", "System"), ("light", "Light"), ("dark", "Dark")],
        "system",
    ),
    choice(
        "accent",
        Section::Appearance,
        "Accent colour",
        "The colour of the selection in the built-in light and dark themes",
        &[
            ("blue", "Blue"),
            ("teal", "Teal"),
            ("indigo", "Indigo"),
            ("violet", "Violet"),
            ("rose", "Rose"),
            ("orange", "Orange"),
            ("green", "Green"),
            ("graphite", "Graphite"),
            ("custom", "Custom"),
        ],
        "blue",
    ),
    choice(
        "density",
        Section::Appearance,
        "Row height",
        "How tall rows are in lists",
        &[
            ("compact", "Compact"),
            ("regular", "Regular"),
            ("roomy", "Roomy"),
        ],
        "regular",
    ),
    choice(
        "motion",
        Section::Appearance,
        "Motion",
        "Whether movements are animated or shown as a quick fade",
        &[
            ("system", "System"),
            ("reduced", "Reduced"),
            ("full", "Full"),
        ],
        "system",
    ),
    boolean(
        "window_material",
        Section::Appearance,
        "Transparency",
        "Let themes that use glass blur the desktop behind the window",
        true,
    ),
    choice(
        "storage_bar",
        Section::Appearance,
        "Storage bar",
        "The bar above the list that shows what fills the disk",
        &[
            ("full", "Full"),
            ("compact", "Compact"),
            ("hidden", "Hidden"),
        ],
        "full",
    ),
    boolean(
        "folder_contents",
        Section::Appearance,
        "Show contents on folder icons",
        "Draw a folder's pictures on its icon in the icon view",
        false,
    ),
    boolean(
        "label_dots",
        Section::Appearance,
        "Label dots",
        "Show Finder labels as coloured dots",
        true,
    ),
    // Keyboard
    choice(
        "key_preset",
        Section::Keyboard,
        "Keyboard shortcuts",
        "Which system's keys the shortcuts follow. Menus and the list below change at once",
        &[
            ("auto", "This system's own"),
            ("windows", "Windows (Explorer)"),
            ("macos", "macOS (Finder)"),
            ("linux", "Linux (GNOME Files)"),
        ],
        "auto",
    ),
    // Browsing
    choice(
        "view",
        Section::Browsing,
        "View",
        "Show folders as a list or as icons",
        &[("list", "List"), ("icons", "Icons")],
        "list",
    ),
    boolean(
        "show_hidden",
        Section::Browsing,
        "Show hidden items",
        "Show files and folders the disk marks as hidden",
        false,
    ),
    boolean(
        "show_system_items",
        Section::Browsing,
        "Show housekeeping files",
        "Show housekeeping files such as .DS_Store, ._ files and Thumbs.db",
        false,
    ),
    boolean(
        "merge_sidecars",
        Section::Browsing,
        "Merge ._ files",
        "Treat a ._ file as part of the file it belongs to",
        true,
    ),
    boolean(
        "packages_as_folders",
        Section::Browsing,
        "Packages as folders",
        "Show applications and other packages as folders",
        false,
    ),
    hidden("columns", Section::Browsing),
    boolean(
        "sidebar",
        Section::Browsing,
        "Sidebar",
        "Show the sidebar of places and disks",
        true,
    ),
    // Folder sizes
    choice(
        "folder_sizes",
        Section::Browsing,
        "Measure folders",
        "On this computer, which folders are measured",
        &[
            ("off", "Off"),
            ("open_folders", "Folders I open"),
            ("whole_drives", "Whole drives"),
        ],
        "open_folders",
    ),
    boolean(
        "folder_sizes_network",
        Section::Browsing,
        "Network and removable drives",
        "Also measure network and removable drives",
        false,
    ),
    boolean(
        "watch_changes",
        Section::Browsing,
        "Watch for changes",
        "Keep folders and their sizes up to date while files change",
        true,
    ),
    boolean(
        "index_on_open",
        Section::Browsing,
        "Read disks when opened",
        "Read a disk's whole file list when it is opened. Needed for folder sizes, the storage bar and instant search on disks Disk Atlas reads",
        true,
    ),
    // Disks
    boolean(
        "other_partitions_open",
        Section::Disks,
        "Open other partitions",
        "Show system and unreadable partitions without a click",
        false,
    ),
    boolean(
        "show_system_volumes",
        Section::Disks,
        "Show system volumes",
        "List the volumes Windows keeps without a drive letter (EFI, recovery) under This computer",
        false,
    ),
    // X3 S4: the index service reads NTFS drives from their change journal.
    SettingDef {
        key: "use_index_service",
        section: Section::Disks,
        label: "Use the index service",
        help: "Faster search on NTFS drives when the Disk Atlas index service is installed.",
        kind: SettingKind::Bool { default: true },
        platforms: Platforms {
            windows: true,
            macos: false,
            linux: false,
        },
    },
    SettingDef {
        key: "sidebar.recent_count",
        section: Section::Browsing,
        label: "Recent folders in the sidebar",
        help: "How many of the folders you opened last the sidebar lists",
        kind: SettingKind::Int {
            min: 5,
            max: 30,
            default: 10,
            unit: "folders",
        },
        platforms: Platforms::ALL,
    },
    SettingDef {
        key: "cache_megabytes",
        section: Section::Disks,
        label: "Index memory",
        help: "How much memory search indexes may use",
        kind: SettingKind::Int {
            min: 64,
            max: 4096,
            default: 256,
            unit: "MB",
        },
        platforms: Platforms::ALL,
    },
    SettingDef {
        key: "archive.cache_gb",
        section: Section::Disks,
        label: "Archive cache",
        help: "How much disk space the files taken out of opened archives may use",
        kind: SettingKind::Int {
            min: 1,
            max: 64,
            default: 2,
            unit: "GB",
        },
        platforms: Platforms::ALL,
    },
    // Y4 F4: the owner the Linux formats' trash and new files get (`y4-writers.md` 2.1).
    SettingDef {
        key: "linux_owner.uid",
        section: Section::Disks,
        label: "User ID on Linux formats",
        help: "The user the trash folder of ext, XFS, Btrfs and the other Linux formats belongs to (1000 is the first account on most Linux systems)",
        kind: SettingKind::Int {
            min: 0,
            max: 65_534,
            default: 1000,
            unit: "",
        },
        platforms: Platforms::ALL,
    },
    SettingDef {
        key: "linux_owner.gid",
        section: Section::Disks,
        label: "Group ID on Linux formats",
        help: "The group the trash folder of ext, XFS, Btrfs and the other Linux formats belongs to",
        kind: SettingKind::Int {
            min: 0,
            max: 65_534,
            default: 1000,
            unit: "",
        },
        platforms: Platforms::ALL,
    },
    // Quick Look
    SettingDef {
        platforms: Platforms {
            windows: true,
            macos: false,
            linux: false,
        },
        ..boolean(
            "ql_keep_on_top",
            Section::QuickLook,
            "Keep Quick Look on top",
            "Keep the Quick Look window above other windows",
            false,
        )
    },
    choice(
        "ql_model_view",
        Section::QuickLook,
        "3D models",
        "How 3D models are drawn",
        &[("shaded", "Shaded"), ("wireframe", "Wireframe")],
        "shaded",
    ),
    // Quick Look subtitles (X5 Y13). `media::subtitles::Style` reads them.
    choice(
        "ql_sub_size",
        Section::QuickLook,
        "Subtitle size",
        "How large subtitles are drawn, relative to the picture",
        &[
            ("xs", "Smallest"),
            ("s", "Small"),
            ("m", "Medium"),
            ("l", "Large"),
            ("xl", "Largest"),
        ],
        "m",
    ),
    choice(
        "ql_sub_color",
        Section::QuickLook,
        "Subtitle colour",
        "The colour of the letters",
        &[
            ("white", "White"),
            ("yellow", "Yellow"),
            ("cyan", "Cyan"),
            ("green", "Green"),
        ],
        "white",
    ),
    choice(
        "ql_sub_background",
        Section::QuickLook,
        "Subtitle background",
        "What sits behind the letters",
        &[("none", "None"), ("shadow", "Shadow"), ("box", "Box")],
        "none",
    ),
    SettingDef {
        key: "ql_sub_box_opacity",
        section: Section::QuickLook,
        label: "Box opacity",
        help: "How solid the box behind the letters is",
        kind: SettingKind::Int {
            min: 10,
            max: 100,
            default: 60,
            unit: "%",
        },
        platforms: Platforms::ALL,
    },
    choice(
        "ql_sub_outline",
        Section::QuickLook,
        "Subtitle outline",
        "The dark line around each letter",
        &[
            ("none", "None"),
            ("thin", "Thin"),
            ("medium", "Medium"),
            ("thick", "Thick"),
        ],
        "medium",
    ),
    choice(
        "ql_sub_font",
        Section::QuickLook,
        "Subtitle font",
        "The typeface of the letters",
        &[("theme", "Disk Atlas"), ("system", "System")],
        "theme",
    ),
    SettingDef {
        key: "ql_sub_position",
        section: Section::QuickLook,
        label: "Subtitle position",
        help: "How far above the bottom edge of the picture subtitles sit",
        kind: SettingKind::Int {
            min: 0,
            max: 40,
            default: 0,
            unit: "%",
        },
        platforms: Platforms::ALL,
    },
    boolean(
        "ql_sub_override_ass",
        Section::QuickLook,
        "Override styled subtitles",
        "Draw styled (ASS) subtitles with these settings: bottom centre, no bold or italic from the file",
        false,
    ),
    // Copying
    choice(
        "transfers_view",
        Section::Browsing,
        "Show copies and moves",
        "Where a running copy, move or delete reports its progress",
        &[("bar", "Bottom bar"), ("window", "Transfers window")],
        "bar",
    ),
    // Hop (Y5 H3): who may reach this device. "off" runs no listener at all.
    choice(
        "hop.visibility",
        Section::Hop,
        "Hop",
        "Send and receive files on this network, encrypted",
        &[
            ("off", "Off"),
            ("trusted", "Paired devices only"),
            ("everyone", "Everyone on this network"),
        ],
        "off",
    ),
    // The name other devices see; empty means the computer's own name.
    hidden("hop.name", Section::Hop),
    // The folder received files go into; empty means Downloads/Hop.
    hidden("hop.dest", Section::Hop),
    // Y5 A2: verify after write. Off, a writer not proven on real devices is read back anyway;
    // this forces it for every writer too (`disk_atlas_lib::fs::verify`).
    boolean(
        "disks.verify_always",
        Section::Disks,
        "Verify every write",
        "Read each file back after it is written to a disk or image and compare it with the source. Always on for formats not yet proven on real devices; this adds the rest. Slower for big copies",
        false,
    ),
    // Y5 S4: Windows AutoPlay for drives, memory cards, phones and cameras
    // (`platform/autoplay.rs`).
    SettingDef {
        platforms: WINDOWS_ONLY,
        ..choice(
            "devices.on_arrival",
            Section::Disks,
            "When a phone or drive is connected",
            "What Windows does by itself for drives, cards, phones and cameras",
            &[
                ("nothing", "Nothing"),
                ("atlas", "Open Disk Atlas"),
                ("windows", "Leave it to Windows"),
            ],
            "nothing",
        )
    },
    // Advanced
    // Hidden
    hidden("last_copy_destination", Section::Browsing),
    // `RRGGBB` of the custom accent, used while `accent` is "custom".
    hidden("accent_custom", Section::Appearance),
    hidden("pinned", Section::Browsing),
    // "yes" once the first-run import of the system explorer's pins has run.
    hidden("pinned_imported", Section::Browsing),
    hidden("recent_image", Section::Disks),
    hidden("window.main", Section::Advanced),
    // "on" while the main window is kept above the others; absent or "off" otherwise.
    hidden("window.main.on_top", Section::Advanced),
    // "on" while Settings, Storage shows a bar per disk instead of the combined one.
    hidden("storage.expanded", Section::Advanced),
    choice(
        "storage.own_threshold",
        Section::Advanced,
        "Suggest clearing Disk Atlas data above",
        "Settings, Storage shows a clean-up square for thumbnails, old indexes and logs once they take more than this",
        &[
            ("off", "Never"),
            ("100mb", "100 MB"),
            ("1gb", "1 GB"),
            ("2gb", "2 GB"),
            ("5gb", "5 GB"),
            ("10gb", "10 GB"),
        ],
        "2gb",
    ),
    // "on" while the command bar is collapsed to its strip.
    hidden("command_bar.collapsed", Section::Advanced),
    // "yes" once Home and the Recycle Bin were put in the pinned list (X2 L3).
    hidden("sidebar.pins_v2", Section::Advanced),
    // The sidebar width in pixels, 180 to 420; absent for the default. Since Y2 L1 the default for
    // new windows: every window keeps its own width.
    hidden("sidebar.width", Section::Advanced),
    // The right preview pane's width in pixels, 240 up to half the window; absent for 300.
    hidden("details.width", Section::Advanced),
    // The command bar's items (X2 L6): keys in order, `|` a divider, `~` a flexible space,
    // `-` an empty bar; absent for the default bar.
    hidden("toolbar.items", Section::Advanced),
    // The words on the command bar: `menus` (absent), `text` or `icon`.
    hidden("toolbar.labels", Section::Advanced),
    // "on" while the sidebar shows the items the user hid, dimmed (View menu).
    hidden("sidebar.show_hidden", Section::Advanced),
    // The sidebar's sections in order, as keys separated by commas; absent for the default.
    hidden("sidebar.sections", Section::Advanced),
    // What the user hid from the sidebar: section keys and row keys, separated by commas.
    hidden("sidebar.hidden", Section::Advanced),
    // The extra sidebar items the user added ("More places"): ids separated by commas. Absent
    // means none are shown.
    hidden("sidebar.extras", Section::Advanced),
    hidden("sidebar.user", Section::Advanced),
    hidden("sidebar.titles", Section::Advanced),
    hidden("sidebar.collapsed", Section::Advanced),
    hidden("sidebar.moved", Section::Advanced),
    // The subtitle language last chosen in Quick Look's player, as the language's name
    // ("English"), or "off" when subtitles were switched off (X4 W13).
    hidden("ql_subtitle_lang", Section::Advanced),
    hidden("history.folders", Section::Advanced),
    hidden("history.files", Section::Advanced),
    // Not written since Y2 L1: the disk view's header is open or closed per window and is not saved
    // (an old file may still hold it).
    hidden("disk_view.header_collapsed", Section::Advanced),
    // "off" while new windows open with the preview pane closed; absent for open (Y2 L1).
    hidden("details.open", Section::Advanced),
    // The view mode and the folder sort new windows open with: "icons" (absent is the list), and
    // "<column> <asc|desc>" (absent is name ascending). Written by Ctrl+1/Ctrl+2 and a header
    // click in one window; the map and search results never write them (Y2 L1).
    hidden("view.mode", Section::Advanced),
    hidden("sort.order", Section::Advanced),
    hidden("window.quick_look", Section::Advanced),
    hidden("window.settings", Section::Advanced),
    hidden("window.properties", Section::Advanced),
    hidden("window.log_console", Section::Advanced),
    hidden("window.transfers", Section::Advanced),
    hidden("properties.collapsed", Section::Advanced),
];

/// The default text of a hidden key that has one.
fn hidden_default(key: &str) -> Option<&'static str> {
    match key {
        "columns" => Some("modified,size,kind"),
        _ => None,
    }
}

/// The definition of `key` on this platform. A key of another platform is unknown here.
fn def(key: &str) -> Option<&'static SettingDef> {
    SETTINGS
        .iter()
        .find(|def| def.key == key && def.platforms.here())
}

fn is_repeated(key: &str) -> bool {
    REPEATED_KEYS.contains(&key)
}

/// True for a key of a family, with a non-empty name after the prefix.
fn is_family_key(key: &str) -> bool {
    FAMILY_PREFIXES.iter().any(|prefix| {
        key.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty())
    })
}

/// Text that is safe to write as the value of one line.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Reads `text` as a value of `def`. The error says why it is refused.
fn parse_value(def: &SettingDef, text: &str) -> Result<SettingValue, String> {
    match def.kind {
        SettingKind::Bool { .. } => match text {
            "true" => Ok(SettingValue::Bool(true)),
            "false" => Ok(SettingValue::Bool(false)),
            _ => Err("not `true` or `false`".to_owned()),
        },
        SettingKind::Choice { options, .. } => {
            // `day` and `night` were the first names of the two palettes; they are read as these forever.
            let text = match (def.key, text) {
                ("theme", "day") => "light",
                ("theme", "night") => "dark",
                _ => text,
            };
            options
                .iter()
                .find(|(value, _)| *value == text)
                .map(|(value, _)| SettingValue::Choice(value))
                .ok_or_else(|| "not one of its options".to_owned())
        }
        SettingKind::Int { min, max, .. } => {
            let number = text
                .parse::<i64>()
                .map_err(|_| "not a decimal number".to_owned())?;
            if (min..=max).contains(&number) {
                Ok(SettingValue::Int(number))
            } else {
                Err(format!("outside {min} to {max}"))
            }
        }
        SettingKind::Hidden => Ok(SettingValue::Text(one_line(text))),
    }
}

/// Checks a value given in code against `def`, giving the value to store.
fn validate(def: &SettingDef, value: SettingValue) -> Option<SettingValue> {
    match (def.kind, value) {
        (SettingKind::Bool { .. }, v @ SettingValue::Bool(_)) => Some(v),
        (SettingKind::Choice { options, .. }, SettingValue::Choice(word)) => options
            .iter()
            .find(|(value, _)| *value == word)
            .map(|(value, _)| SettingValue::Choice(value)),
        (SettingKind::Int { min, max, .. }, SettingValue::Int(n)) => {
            (min..=max).contains(&n).then_some(SettingValue::Int(n))
        }
        (SettingKind::Hidden, SettingValue::Text(text)) => {
            Some(SettingValue::Text(one_line(&text)))
        }
        _ => None,
    }
}

fn format_value(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Choice(word) => (*word).to_owned(),
        SettingValue::Int(n) => n.to_string(),
        SettingValue::Text(text) => text.clone(),
    }
}

/// `(key, value)` of an entry line; `None` for blank lines, comments and lines without `=`.
fn split_entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

/// The operating systems whose config folder differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Other,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

/// The folder holding the settings file. `None` when the variables it comes from are missing:
/// then settings are not saved.
pub fn config_dir(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| env(name).filter(|value| !value.is_empty());
    match os {
        Os::Windows => Some(PathBuf::from(var("APPDATA")?).join("DiskAtlas")),
        Os::Mac => Some(
            PathBuf::from(var("HOME")?)
                .join("Library")
                .join("Application Support")
                .join("DiskAtlas"),
        ),
        Os::Other => {
            let xdg = var("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute());
            let base = match xdg {
                Some(xdg) => xdg,
                None => PathBuf::from(var("HOME")?).join(".config"),
            };
            Some(base.join("disk-atlas"))
        }
    }
}

/// How many bytes a "kilo" is for the `size_units` choice `choice` on `os`.
pub fn size_unit_base(choice: &str, os: Os) -> u64 {
    match choice {
        "decimal" => 1000,
        "binary" => 1024,
        _ => match os {
            Os::Windows => 1024,
            Os::Mac | Os::Other => 1000,
        },
    }
}

/// Every setting's current value, plus the text of the file it came from.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Explicit, valid values. A key not here has its default.
    values: HashMap<&'static str, SettingValue>,
    /// Repeated keys, in file order.
    lists: HashMap<&'static str, Vec<String>>,
    /// Family keys (`extension.<name>`, `hfs_encoding.<id>`) and their text.
    dynamic: BTreeMap<String, String>,
    /// The file as read, line by line.
    lines: Vec<String>,
    /// Keys changed since the file was read. Only these are rewritten; every other line is
    /// written back as it was.
    dirty: BTreeSet<String>,
    /// Where to save. `None`: nowhere (no config folder, or the file could not be read).
    path: Option<PathBuf>,
}

impl Global for Settings {}

impl Settings {
    /// All defaults, no file.
    pub fn defaults() -> Self {
        Self {
            values: HashMap::new(),
            lists: HashMap::new(),
            dynamic: BTreeMap::new(),
            lines: Vec::new(),
            dirty: BTreeSet::new(),
            path: None,
        }
    }

    /// Reads the settings file of this machine. One small synchronous read, for startup before
    /// the first window. A missing file, or no config folder, gives the defaults.
    pub fn load() -> Self {
        Self::load_with(Os::current(), |name| std::env::var_os(name))
    }

    /// [`Settings::load`] with the operating system and environment given.
    pub fn load_with(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Self {
        let Some(dir) = config_dir(os, env) else {
            tracing::warn!("no config folder found; settings will not be saved");
            return Self::defaults();
        };
        let path = dir.join(FILE_NAME);
        let text = match std::fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                // Do not save over a file that could not be read.
                tracing::warn!(%error, path = %path.display(), "settings file unreadable; using defaults and not saving");
                return Self::defaults();
            }
        };
        let (mut settings, warnings) = Self::parse(&text);
        for warning in &warnings {
            tracing::warn!("{warning}");
        }
        settings.path = Some(path);
        super::sources::set_engine_for_unfinished(settings.bool_of("experimental.enabled"));
        settings
    }

    /// Reads settings text. Returns the settings (which keep every line for writing back) and
    /// one warning per line that was ignored.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut settings = Self::defaults();
        let mut warnings = Vec::new();
        for line in text.lines() {
            settings.lines.push(line.to_owned());
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            match split_entry(line) {
                Some((key, value)) => settings.load_entry(key, value, &mut warnings),
                None => warnings.push(format!("settings: ignoring `{trimmed}`: no `=`")),
            }
        }
        (settings, warnings)
    }

    fn load_entry(&mut self, key: &str, value: &str, warnings: &mut Vec<String>) {
        if let Some(def) = def(key) {
            if is_repeated(def.key) {
                if !value.is_empty() {
                    self.lists.entry(def.key).or_default().push(one_line(value));
                }
                return;
            }
            match parse_value(def, value) {
                Ok(parsed) => {
                    self.values.insert(def.key, parsed);
                }
                Err(why) => warnings.push(format!(
                    "settings: ignoring `{key} = {value}`: {why}; using the default"
                )),
            }
        } else if is_family_key(key) {
            self.dynamic.insert(key.to_owned(), value.to_owned());
        }
        // Anything else is unknown here and stays in `lines`.
    }

    /// The text to write: the lines as read, with every changed key rewritten (at its first
    /// line, or at the end) and the rest untouched.
    pub fn render(&self) -> String {
        let mut out: Vec<String> = Vec::with_capacity(self.lines.len() + self.dirty.len());
        let mut done: BTreeSet<&str> = BTreeSet::new();
        for line in &self.lines {
            match split_entry(line) {
                Some((key, _)) if self.dirty.contains(key) => {
                    if done.insert(key) {
                        self.entry_lines(key, &mut out);
                    }
                }
                _ => out.push(line.clone()),
            }
        }
        for key in &self.dirty {
            if !done.contains(key.as_str()) {
                self.entry_lines(key, &mut out);
            }
        }
        let mut text = out.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text
    }

    fn entry_lines(&self, key: &str, out: &mut Vec<String>) {
        if let Some(def) = def(key) {
            if is_repeated(def.key) {
                if let Some(list) = self.lists.get(def.key) {
                    out.extend(list.iter().map(|value| format!("{key} = {value}")));
                }
            } else if let Some(value) = self.values.get(def.key) {
                out.push(format!("{key} = {}", format_value(value)));
            }
        } else if let Some(text) = self.dynamic.get(key) {
            out.push(format!("{key} = {text}"));
        }
    }

    // Typed reads. A key of the wrong kind, or not in the table, gives the neutral value.

    pub fn bool_of(&self, key: &str) -> bool {
        match self.values.get(key) {
            Some(SettingValue::Bool(b)) => *b,
            _ => matches!(
                def(key).map(|d| d.kind),
                Some(SettingKind::Bool { default: true })
            ),
        }
    }

    pub fn choice_of(&self, key: &str) -> &'static str {
        match self.values.get(key) {
            Some(SettingValue::Choice(word)) => word,
            _ => match def(key).map(|d| d.kind) {
                Some(SettingKind::Choice { default, .. }) => default,
                _ => "",
            },
        }
    }

    pub fn int_of(&self, key: &str) -> i64 {
        match self.values.get(key) {
            Some(SettingValue::Int(n)) => *n,
            _ => match def(key).map(|d| d.kind) {
                Some(SettingKind::Int { default, .. }) => default,
                _ => 0,
            },
        }
    }

    /// The text of a hidden single-valued key, or its default if it has one.
    pub fn text_of(&self, key: &str) -> Option<&str> {
        match self.values.get(key) {
            Some(SettingValue::Text(text)) => Some(text),
            _ => def(key)
                .filter(|d| matches!(d.kind, SettingKind::Hidden))
                .and_then(|d| hidden_default(d.key)),
        }
    }

    /// The values of a repeated key (`pinned`, `recent_image`), in file order.
    pub fn list_of(&self, key: &str) -> &[String] {
        self.lists.get(key).map_or(&[], Vec::as_slice)
    }

    /// The text of a family key such as `extension.<name>`.
    pub fn dynamic(&self, key: &str) -> Option<&str> {
        self.dynamic.get(key).map(String::as_str)
    }

    /// How many bytes a "kilo" is, from the `size_units` setting.
    pub fn size_unit_base(&self) -> u64 {
        size_unit_base(self.choice_of("size_units"), Os::current())
    }

    /// True when `key` holds its default. A key not in the table counts as default.
    pub fn is_default(&self, key: &str) -> bool {
        match def(key).map(|d| d.kind) {
            Some(SettingKind::Bool { default }) => self.bool_of(key) == default,
            Some(SettingKind::Choice { default, .. }) => self.choice_of(key) == default,
            Some(SettingKind::Int { default, .. }) => self.int_of(key) == default,
            Some(SettingKind::Hidden) => {
                self.text_of(key) == hidden_default(key) && self.list_of(key).is_empty()
            }
            None => true,
        }
    }

    /// The file this store saves to, if there is one.
    pub fn file_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    // Changes. Each returns whether anything changed.

    fn apply(&mut self, key: &'static str, value: SettingValue) -> bool {
        let Some(def) = def(key) else {
            tracing::warn!(key, "settings: unknown key");
            return false;
        };
        if is_repeated(key) {
            tracing::warn!(key, "settings: a repeated key is set with set_list");
            return false;
        }
        let Some(value) = validate(def, value) else {
            tracing::warn!(key, "settings: value refused");
            return false;
        };
        let value = match value {
            SettingValue::Text(text) if text.is_empty() => None,
            other => Some(other),
        };
        if self.values.get(def.key) == value.as_ref() {
            return false;
        }
        match value {
            Some(value) => {
                self.values.insert(def.key, value);
            }
            None => {
                self.values.remove(def.key);
            }
        }
        self.dirty.insert(def.key.to_owned());
        if key == "experimental.enabled" {
            super::sources::set_engine_for_unfinished(self.bool_of(key));
        }
        true
    }

    fn apply_reset(&mut self, key: &'static str) -> bool {
        let Some(def) = def(key) else {
            return false;
        };
        let had = self.values.remove(def.key).is_some() | self.lists.remove(def.key).is_some();
        // A bad line for this key is dropped too: the user asked for the default.
        let in_file = self
            .lines
            .iter()
            .any(|line| split_entry(line).is_some_and(|(k, _)| k == key));
        if had || in_file {
            self.dirty.insert(def.key.to_owned());
        }
        if key == "experimental.enabled" {
            super::sources::set_engine_for_unfinished(self.bool_of(key));
        }
        had || in_file
    }

    fn apply_list(&mut self, key: &'static str, values: Vec<String>) -> bool {
        if !is_repeated(key) || def(key).is_none() {
            tracing::warn!(key, "settings: not a repeated key");
            return false;
        }
        let values: Vec<String> = values
            .iter()
            .map(|v| one_line(v))
            .filter(|v| !v.is_empty())
            .collect();
        if self.list_of(key) == values.as_slice() {
            return false;
        }
        if values.is_empty() {
            self.lists.remove(key);
        } else {
            self.lists.insert(key, values);
        }
        self.dirty.insert(key.to_owned());
        true
    }

    fn apply_dynamic(&mut self, key: &str, value: Option<String>) -> bool {
        if !is_family_key(key) || key.contains(['=', '\n', '\r']) || key != key.trim() {
            tracing::warn!(key, "settings: not a family key");
            return false;
        }
        let changed = match value.map(|v| one_line(&v)) {
            Some(value) => self.dynamic.insert(key.to_owned(), value.clone()) != Some(value),
            None => self.dynamic.remove(key).is_some(),
        };
        if changed {
            self.dirty.insert(key.to_owned());
        }
        changed
    }

    /// The write a change calls for, if there is somewhere to write.
    fn save_job(&self, changes: Changes) -> Option<SaveJob> {
        self.path.clone().map(|path| SaveJob {
            path,
            settings: self.clone(),
            changes,
        })
    }

    /// Applies `change` and returns what it changed, or `None` when it changed nothing.
    fn applied(&mut self, change: impl FnOnce(&mut Self) -> bool) -> Option<Changes> {
        let lists = self.lists.clone();
        let dirty = std::mem::take(&mut self.dirty);
        let changed = change(self);
        let keys = self.dirty.clone();
        self.dirty.extend(dirty);
        let lists_before = keys
            .iter()
            .filter(|key| is_repeated(key))
            .filter_map(|key| def(key))
            .map(|def| (def.key, lists.get(def.key).cloned().unwrap_or_default()))
            .collect();
        changed.then_some(Changes { keys, lists_before })
    }

    // The global.

    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    /// Sets one key, repaints through `observe_global`, saves in the background. A value the
    /// key does not accept is refused with a warning and changes nothing.
    pub fn set(cx: &mut App, key: &'static str, value: SettingValue) {
        Self::update(cx, |settings| settings.apply(key, value));
    }

    /// Blocks until a save in flight is on disk, for at most [`FLUSH_TIMEOUT`]. Called once as the
    /// app quits: the worker is detached, and nothing else waits for it.
    pub fn flush() {
        SAVE_QUEUE.flush(FLUSH_TIMEOUT);
    }

    /// Puts one key back to its default and removes its line from the file.
    pub fn reset(cx: &mut App, key: &'static str) {
        Self::update(cx, |settings| settings.apply_reset(key));
    }

    /// Replaces the values of a repeated key (`pinned`, `recent_image`).
    pub fn set_list(cx: &mut App, key: &'static str, values: Vec<String>) {
        Self::update(cx, |settings| settings.apply_list(key, values));
    }

    /// Sets (or with `None` removes) a family key such as `extension.<name>`.
    pub fn set_dynamic(cx: &mut App, key: &str, value: Option<String>) {
        Self::update(cx, |settings| settings.apply_dynamic(key, value));
    }

    fn update(cx: &mut App, change: impl FnOnce(&mut Settings) -> bool) {
        let mut next = cx.global::<Settings>().clone();
        let Some(changes) = next.applied(change) else {
            return;
        };
        let job = next.save_job(changes);
        crate::format::set_unit_base(next.size_unit_base());
        disk_atlas_lib::fs::verify::set_always(next.bool_of("disks.verify_always"));
        cx.set_global(next);
        if let Some(job) = job
            && SAVE_QUEUE.submit(job)
        {
            cx.background_executor()
                .spawn(async { SAVE_QUEUE.run() })
                .detach();
        }
    }
}

/// What this process changed and has still to write.
struct Changes {
    keys: BTreeSet<String>,
    /// Each changed list as this process had it before the first of those changes.
    lists_before: BTreeMap<&'static str, Vec<String>>,
}

/// A write waiting to happen.
struct SaveJob {
    path: PathBuf,
    /// The settings as they are in this process.
    settings: Settings,
    changes: Changes,
}

impl SaveJob {
    /// Writes the file, holding its lock from the read to the rename so that another Disk Atlas
    /// cannot write in between.
    fn write(&self) -> io::Result<()> {
        let _held = temp_file::hold(&self.path);
        write_atomic(&self.path, &self.text())
    }

    /// The text to write: the file as it is now, with this process's changed keys rewritten.
    /// Another Disk Atlas (the picker a program opened, a second copy) may have saved since this
    /// one read the file, and its changes stay. With no readable file, everything this process
    /// knows is written.
    fn text(&self) -> String {
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                let (now, _) = Settings::parse(&String::from_utf8_lossy(&bytes));
                let mut merged = self.settings.clone();
                for (&key, before) in &self.changes.lists_before {
                    let ours = self.settings.list_of(key);
                    let list = merge_list(key, before, ours, now.list_of(key));
                    merged.lists.insert(key, list);
                }
                merged.lines = now.lines;
                merged.dirty.clone_from(&self.changes.keys);
                merged.render()
            }
            Err(_) => self.settings.render(),
        }
    }
}

/// A list that this process took from `before` to `ours` while the file came to hold `theirs`:
/// our list, without what the other process removed and with what it added. With no other
/// writer `theirs` is `before`, and the result is `ours`.
fn merge_list(key: &str, before: &[String], ours: &[String], theirs: &[String]) -> Vec<String> {
    // A history entry is the same entry by its path, whatever its count and date.
    fn entry<'a>(key: &str, line: &'a str) -> &'a str {
        match key.starts_with("history.") {
            true => line.splitn(3, '|').nth(2).unwrap_or(line),
            false => line,
        }
    }
    let has = |list: &[String], line: &str| {
        list.iter()
            .any(|other| entry(key, other) == entry(key, line))
    };
    let kept = ours
        .iter()
        .filter(|line| !has(before, line) || has(theirs, line));
    let added = theirs
        .iter()
        .filter(|line| !has(before, line) && !has(ours, line));
    kept.chain(added).cloned().collect()
}

/// The longest quitting waits for the settings to be written.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// The newest write waiting, and whether a worker is draining the queue. A burst of changes
/// leaves one job and one worker.
struct SaveQueue {
    state: Mutex<QueueState>,
    /// Notified when the worker ends, so [`SaveQueue::flush`] can stop waiting.
    idle: Condvar,
}

struct QueueState {
    pending: Option<SaveJob>,
    running: bool,
}

static SAVE_QUEUE: SaveQueue = SaveQueue::new();

impl SaveQueue {
    const fn new() -> Self {
        Self {
            state: Mutex::new(QueueState {
                pending: None,
                running: false,
            }),
            idle: Condvar::new(),
        }
    }

    /// Queues `job` in place of any older one, taking over what that one had still to write.
    /// True when the caller must start a worker.
    fn submit(&self, mut job: SaveJob) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(older) = state.pending.take() {
            job.changes.keys.extend(older.changes.keys);
            // The older one's lists: what this process had before either change.
            job.changes.lists_before.extend(older.changes.lists_before);
        }
        state.pending = Some(job);
        !std::mem::replace(&mut state.running, true)
    }

    /// The next job; `None` (and the worker's end) when nothing waits.
    fn next(&self) -> Option<SaveJob> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let job = state.pending.take();
        if job.is_none() {
            state.running = false;
            self.idle.notify_all();
        }
        job
    }

    /// Waits until the worker has written everything queued, for at most `timeout`. When no
    /// worker is running but a job is waiting (the worker never got to start), writes it here:
    /// this thread then is the one writer, so the temporary file is never used by two.
    fn flush(&self, timeout: Duration) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut state, _) = self
            .idle
            .wait_timeout_while(state, timeout, |state| state.running)
            .unwrap_or_else(PoisonError::into_inner);
        if !state.running && state.pending.is_some() {
            state.running = true;
            drop(state);
            self.run();
        }
    }

    /// The worker: writes jobs until none is left.
    fn run(&self) {
        while let Some(job) = self.next() {
            if let Err(error) = job.write() {
                tracing::error!(%error, path = %job.path.display(), "could not save settings");
            }
        }
    }
}

/// Writes `text` to `path` through a temporary file in the same folder, then renames it over.
/// Only the settings file and its temporary sibling are touched.
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent folder"))?;
    std::fs::create_dir_all(dir)?;
    let temp = temp_file::beside(path);
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn experimental_is_off_by_default_and_its_help_names_the_writable_formats() {
        let def = super::def("experimental.enabled").expect("the row exists");
        assert!(matches!(def.kind, SettingKind::Bool { default: false }));
        for name in disk_atlas_lib::fs::writable::writable_formats() {
            assert!(def.help_text().contains(name), "{name}");
        }
    }

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn env_of(pairs: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        let pairs = pairs.to_vec();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(*value))
        }
    }

    fn temp_folder() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "disk-atlas-settings-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp folder");
        dir
    }

    #[test]
    fn table_is_consistent() {
        let mut seen = BTreeSet::new();
        for def in SETTINGS {
            assert!(seen.insert(def.key), "duplicate key {}", def.key);
            match def.kind {
                SettingKind::Hidden => {}
                SettingKind::Bool { .. } => assert!(!def.help.is_empty(), "{}", def.key),
                SettingKind::Choice { options, default } => {
                    assert!(!def.help.is_empty(), "{}", def.key);
                    assert!(
                        options.iter().any(|(value, _)| *value == default),
                        "{} default is not an option",
                        def.key
                    );
                    assert!(options.iter().all(|(v, l)| !v.is_empty() && !l.is_empty()));
                }
                SettingKind::Int {
                    min, max, default, ..
                } => {
                    assert!(!def.help.is_empty(), "{}", def.key);
                    assert!(min <= default && default <= max, "{}", def.key);
                }
            }
            if !matches!(def.kind, SettingKind::Hidden) {
                assert!(!def.label.is_empty(), "{}", def.key);
            }
        }
        for key in REPEATED_KEYS {
            assert!(seen.contains(key), "{key} is not in the table");
        }
    }

    #[test]
    fn defaults_match_the_design() {
        let s = Settings::defaults();
        assert_eq!(s.choice_of("folder_sizes"), "open_folders");
        assert_eq!(s.choice_of("size_units"), "system");
        assert!(!s.bool_of("confirm_recycle"));
        assert!(s.bool_of("watch_changes"));
        assert!(!s.bool_of("show_hidden"));
        assert_eq!(s.int_of("cache_megabytes"), 256);
        assert_eq!(s.text_of("columns"), Some("modified,size,kind"));
        assert_eq!(s.text_of("window.main"), None);
    }

    #[test]
    fn size_units_resolve_per_os() {
        assert_eq!(size_unit_base("system", Os::Windows), 1024);
        assert_eq!(size_unit_base("system", Os::Mac), 1000);
        assert_eq!(size_unit_base("system", Os::Other), 1000);
        assert_eq!(size_unit_base("decimal", Os::Windows), 1000);
        assert_eq!(size_unit_base("binary", Os::Mac), 1024);
    }

    #[test]
    fn main_window_on_top_is_off_by_default_and_survives_a_round_trip() {
        let mut s = Settings::defaults();
        assert_eq!(s.text_of("window.main.on_top"), None);
        assert!(s.apply("window.main.on_top", SettingValue::Text("on".into())));
        let (back, warnings) = Settings::parse(&s.render());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(back.text_of("window.main.on_top"), Some("on"));
    }

    #[cfg(windows)]
    #[test]
    fn the_index_service_setting_is_on_by_default_and_survives_a_round_trip() {
        let mut s = Settings::defaults();
        assert!(s.bool_of("use_index_service"));
        assert!(s.apply("use_index_service", SettingValue::Bool(false)));
        let (back, warnings) = Settings::parse(&s.render());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!back.bool_of("use_index_service"));
    }

    #[test]
    fn round_trip() {
        let mut s = Settings::defaults();
        assert!(s.apply("folder_sizes", SettingValue::Choice("whole_drives")));
        assert!(s.apply("show_hidden", SettingValue::Bool(true)));
        assert!(s.apply("cache_megabytes", SettingValue::Int(512)));
        assert!(s.apply("window.main", SettingValue::Text("10,20,1180,760".into())));
        assert!(s.apply_list("pinned", vec!["a:1:Docs".into(), "b:2:Pics".into()]));
        assert!(s.apply_dynamic("extension.demo", Some("true".into())));
        let text = s.render();
        let (back, warnings) = Settings::parse(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(back.choice_of("folder_sizes"), "whole_drives");
        assert!(back.bool_of("show_hidden"));
        assert_eq!(back.int_of("cache_megabytes"), 512);
        assert_eq!(back.text_of("window.main"), Some("10,20,1180,760"));
        assert_eq!(back.list_of("pinned"), ["a:1:Docs", "b:2:Pics"]);
        assert_eq!(back.dynamic("extension.demo"), Some("true"));
        assert_eq!(back.render(), text);
    }

    #[test]
    fn unknown_keys_and_comments_survive() {
        let text = "# my settings\n\nfuture_key = 7\ntheme = night\n# end\n";
        let (mut s, warnings) = Settings::parse(text);
        assert!(warnings.is_empty());
        assert_eq!(s.render(), text);
        assert!(s.apply("theme", SettingValue::Choice("light")));
        assert_eq!(
            s.render(),
            "# my settings\n\nfuture_key = 7\ntheme = light\n# end\n"
        );
        assert!(s.apply("view", SettingValue::Choice("icons")));
        assert!(s.render().starts_with("# my settings\n"));
        assert!(s.render().ends_with("# end\nview = icons\n"));
    }

    #[test]
    fn bad_value_is_ignored_logged_once_and_kept() {
        let text = "folder_sizes = everything\nshow_hidden = maybe\n";
        let (mut s, warnings) = Settings::parse(text);
        assert_eq!(warnings.len(), 2);
        assert_eq!(s.choice_of("folder_sizes"), "open_folders");
        assert!(!s.bool_of("show_hidden"));
        assert_eq!(s.render(), text);
        assert!(s.apply("folder_sizes", SettingValue::Choice("off")));
        assert_eq!(s.render(), "folder_sizes = off\nshow_hidden = maybe\n");
    }

    #[test]
    fn out_of_range_int_is_ignored() {
        let (mut s, warnings) = Settings::parse("cache_megabytes = 99999\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(s.int_of("cache_megabytes"), 256);
        assert_eq!(s.render(), "cache_megabytes = 99999\n");
        assert!(!s.apply("cache_megabytes", SettingValue::Int(10)));
        assert!(!s.apply("cache_megabytes", SettingValue::Int(-5)));
        assert_eq!(s.int_of("cache_megabytes"), 256);
        let (s, warnings) = Settings::parse("cache_megabytes = 12abc\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(s.int_of("cache_megabytes"), 256);
    }

    #[test]
    fn wrong_kind_and_unknown_choice_are_refused() {
        let mut s = Settings::defaults();
        assert!(!s.apply("show_hidden", SettingValue::Int(1)));
        assert!(!s.apply("theme", SettingValue::Choice("purple")));
        assert!(!s.apply("no_such_key", SettingValue::Bool(true)));
        assert!(!s.apply("pinned", SettingValue::Text("x".into())));
        assert_eq!(s.render(), "");
    }

    #[test]
    fn reset_removes_the_line() {
        let (mut s, _) = Settings::parse("# c\ntheme = night\nview = icons\n");
        assert!(s.apply_reset("theme"));
        assert_eq!(s.choice_of("theme"), "system");
        assert_eq!(s.render(), "# c\nview = icons\n");
    }

    #[test]
    fn text_values_cannot_inject_lines() {
        let mut s = Settings::defaults();
        assert!(s.apply(
            "last_copy_destination",
            SettingValue::Text("a\ntheme = night".into())
        ));
        assert_eq!(s.render().lines().count(), 1);
        assert!(!s.apply_dynamic("extension.x=y", Some("1".into())));
    }

    #[test]
    fn repeated_keys_keep_order() {
        let text = "pinned = c\ntheme = day\npinned = a\nrecent_image = z\npinned = b\n";
        let (mut s, warnings) = Settings::parse(text);
        assert!(warnings.is_empty());
        assert_eq!(s.list_of("pinned"), ["c", "a", "b"]);
        assert_eq!(s.render(), text);
        assert!(s.apply_list("pinned", vec!["b".into(), "c".into()]));
        assert_eq!(
            s.render(),
            "pinned = b\npinned = c\ntheme = day\nrecent_image = z\n"
        );
    }

    #[test]
    fn config_dir_per_os() {
        let win = env_of(&[("APPDATA", "C:\\Users\\j\\AppData\\Roaming")]);
        assert_eq!(
            config_dir(Os::Windows, win),
            Some(PathBuf::from("C:\\Users\\j\\AppData\\Roaming").join("DiskAtlas"))
        );
        assert_eq!(config_dir(Os::Windows, env_of(&[])), None);
        assert_eq!(
            config_dir(Os::Mac, env_of(&[("HOME", "/Users/j")])),
            Some(PathBuf::from(
                "/Users/j/Library/Application Support/DiskAtlas"
            ))
        );
        assert_eq!(
            config_dir(Os::Other, env_of(&[("HOME", "/home/j")])),
            Some(PathBuf::from("/home/j/.config/disk-atlas"))
        );
        let xdg = if cfg!(windows) { "C:\\cfg" } else { "/cfg" };
        let xdg_env = |name: &str| match name {
            "HOME" => Some(OsString::from("/home/j")),
            "XDG_CONFIG_HOME" => Some(OsString::from(xdg)),
            _ => None,
        };
        assert_eq!(
            config_dir(Os::Other, xdg_env),
            Some(PathBuf::from(xdg).join("disk-atlas"))
        );
        // A relative XDG_CONFIG_HOME is ignored, as the spec says.
        assert_eq!(
            config_dir(
                Os::Other,
                env_of(&[("HOME", "/home/j"), ("XDG_CONFIG_HOME", "rel")])
            ),
            Some(PathBuf::from("/home/j/.config/disk-atlas"))
        );
        assert_eq!(config_dir(Os::Other, env_of(&[])), None);
    }

    #[test]
    fn write_is_temp_then_rename() {
        let root = temp_folder();
        let dir = root.join("nested");
        let path = dir.join(FILE_NAME);
        write_atomic(&path, "theme = day\n").expect("first write");
        write_atomic(&path, "theme = night\n").expect("overwrite");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme = night\n");
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [OsString::from(FILE_NAME)], "no temp file is left");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_theme_names_are_read_as_the_new_ones() {
        let (s, warnings) = Settings::parse(
            "theme = day
",
        );
        assert!(warnings.is_empty());
        assert_eq!(s.choice_of("theme"), "light");
        assert_eq!(
            Settings::parse(
                "theme = night
"
            )
            .0
            .choice_of("theme"),
            "dark"
        );
    }

    #[test]
    fn load_reads_the_file_and_a_missing_one_gives_defaults() {
        let root = temp_folder();
        let cfg = root.join("cfg");
        let cfg_text = cfg.to_string_lossy().into_owned();
        let env = |name: &str| match name {
            "XDG_CONFIG_HOME" => Some(OsString::from(&cfg_text)),
            _ => None,
        };
        let missing = Settings::load_with(Os::Other, env);
        assert_eq!(missing.choice_of("theme"), "system");
        assert!(missing.path.is_some());
        std::fs::create_dir_all(cfg.join("disk-atlas")).unwrap();
        std::fs::write(cfg.join("disk-atlas").join(FILE_NAME), "theme = night\n").unwrap();
        let loaded = Settings::load_with(Os::Other, env);
        assert_eq!(loaded.choice_of("theme"), "dark");
        let none = Settings::load_with(Os::Other, env_of(&[]));
        assert!(none.path.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A job writing `text`'s settings to `path`, with every key in it changed.
    fn job(path: &Path, text: &str) -> SaveJob {
        let (mut settings, warnings) = Settings::parse(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        settings.path = Some(path.to_owned());
        let keys: BTreeSet<String> = text
            .lines()
            .filter_map(|line| split_entry(line).map(|(key, _)| key.to_owned()))
            .collect();
        let changes = Changes {
            keys,
            lists_before: BTreeMap::new(),
        };
        settings.save_job(changes).expect("a path to save to")
    }

    const SHOWN: &str = "show_hidden = true\n";
    const NOT_SHOWN: &str = "show_hidden = false\n";

    #[test]
    fn flush_writes_a_job_nobody_started_a_worker_for() {
        let root = temp_folder();
        let path = root.join(FILE_NAME);
        let queue = SaveQueue::new();
        // The caller was told to start a worker, and the worker never ran.
        assert!(queue.submit(job(&path, SHOWN)));
        assert!(!queue.submit(job(&path, NOT_SHOWN)));
        // A worker is "running" until it ends, so a flush now only waits; end it as the worker
        // would, with the job still queued.
        queue.state.lock().unwrap().running = false;
        queue.flush(Duration::from_secs(5));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), NOT_SHOWN);
        assert!(queue.submit(job(&path, SHOWN)), "the queue is idle again");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn flush_waits_for_the_worker_and_the_newest_text_is_on_disk() {
        let root = temp_folder();
        let path = root.join(FILE_NAME);
        let queue = SaveQueue::new();
        assert!(queue.submit(job(&path, SHOWN)));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                // The worker starts late and finds a newer job than the one it was told about.
                std::thread::sleep(Duration::from_millis(50));
                queue.run();
            });
            assert!(!queue.submit(job(&path, NOT_SHOWN)));
            queue.flush(Duration::from_secs(5));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), NOT_SHOWN);
        });
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn flush_gives_up_when_the_worker_is_stuck() {
        let queue = SaveQueue::new();
        assert!(queue.submit(job(Path::new("a"), SHOWN)));
        // No worker ever ends: quitting is not held up past the timeout.
        let started = std::time::Instant::now();
        queue.flush(Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_secs(2));
        // The job is still waiting; flush did not write it behind the worker's back.
        assert!(queue.state.lock().unwrap().pending.is_some());
    }

    #[test]
    fn saves_coalesce_into_one_worker_and_the_newest_job() {
        let queue = SaveQueue::new();
        let path = Path::new("a");
        assert!(queue.submit(job(path, SHOWN)));
        assert!(!queue.submit(job(path, "view.mode = icons\n")));
        assert!(!queue.submit(job(path, NOT_SHOWN)));
        let newest = queue.next().expect("one job");
        assert!(!newest.settings.bool_of("show_hidden"));
        assert_eq!(
            newest.changes.keys.iter().collect::<Vec<_>>(),
            ["show_hidden", "view.mode"],
            "the keys of the jobs it replaced are still to be written"
        );
        assert!(queue.next().is_none());
        // The worker is over; the next change starts another.
        assert!(queue.submit(job(path, SHOWN)));
    }

    #[test]
    fn two_processes_on_one_file_keep_each_others_changes() {
        let root = temp_folder();
        let path = root.join(FILE_NAME);
        std::fs::write(&path, "# mine\nfuture.key = 1\n").unwrap();
        // Both read the file at start, as the app and the picker a program opens do.
        let open = || {
            let (mut settings, _) = Settings::parse(&std::fs::read_to_string(&path).unwrap());
            settings.path = Some(path.clone());
            settings
        };
        let (mut app, mut picker) = (open(), open());
        let queue = SaveQueue::new();
        let save = |settings: &mut Settings, change: &dyn Fn(&mut Settings) -> bool| {
            save_change(&queue, settings, change)
        };

        save(&mut app, &|s| {
            s.apply("show_hidden", SettingValue::Bool(true))
        });
        let text = save(&mut picker, &|s| {
            s.apply("view.mode", SettingValue::Text("icons".into()))
        });
        assert_eq!(
            text,
            "# mine\nfuture.key = 1\nshow_hidden = true\nview.mode = icons\n"
        );

        // A key the other process changed since is not written back by a later, unrelated save.
        for shown in [true, false] {
            save(&mut picker, &|s| {
                s.apply("show_hidden", SettingValue::Bool(shown))
            });
        }
        let text = save(&mut app, &|s| {
            s.apply("theme", SettingValue::Choice("dark"))
        });
        assert!(text.contains("show_hidden = false\n"), "{text}");
        assert!(text.contains("view.mode = icons\n"), "{text}");

        // Back to the default takes the line out and leaves the rest.
        let text = save(&mut app, &|s| s.apply_reset("theme"));
        assert!(!text.contains("theme"), "{text}");
        assert!(text.contains("view.mode = icons\n"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// One change of one process, written to its file; the file's text after it.
    fn save_change(
        queue: &SaveQueue,
        settings: &mut Settings,
        change: &dyn Fn(&mut Settings) -> bool,
    ) -> String {
        let changes = settings.applied(change).expect("a change");
        queue.submit(settings.save_job(changes).expect("a path"));
        queue.run();
        std::fs::read_to_string(settings.file_path().expect("a path")).unwrap()
    }

    #[test]
    fn two_processes_that_change_one_list_keep_both_changes() {
        let root = temp_folder();
        let path = root.join(FILE_NAME);
        std::fs::write(&path, "pinned = a\nhistory.folders = 1|10|here\n").unwrap();
        let open = || {
            let (mut settings, _) = Settings::parse(&std::fs::read_to_string(&path).unwrap());
            settings.path = Some(path.clone());
            settings
        };
        let (mut app, mut other) = (open(), open());
        let queue = SaveQueue::new();
        let pins = |text: &str| Settings::parse(text).0.list_of("pinned").to_vec();
        let list = |values: &[&str]| values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        let pin = |settings: &mut Settings, values: &[&str]| {
            save_change(&queue, settings, &|s| s.apply_list("pinned", list(values)))
        };

        assert_eq!(pins(&pin(&mut app, &["a", "b"])), ["a", "b"]);
        assert_eq!(pins(&pin(&mut other, &["a", "c"])), ["a", "c", "b"]);
        // Removing one pin keeps what the other process added, and it does not come back.
        assert_eq!(pins(&pin(&mut app, &["b"])), ["b", "c"]);
        // The other process's order is its own to set, and what app removed stays removed.
        assert_eq!(pins(&pin(&mut other, &["c", "a"])), ["c", "b"]);

        // A later visit to a folder replaces its line; the other process's folder stays.
        let visit = |settings: &mut Settings, lines: &[&str]| {
            save_change(&queue, settings, &|s| {
                s.apply_list("history.folders", list(lines))
            })
        };
        visit(&mut other, &["1|10|here", "1|20|there"]);
        let text = visit(&mut app, &["2|30|here"]);
        assert_eq!(
            Settings::parse(&text).0.list_of("history.folders"),
            ["2|30|here", "1|20|there"]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_write_waits_for_the_process_that_holds_the_file() {
        let root = temp_folder();
        let path = root.join(FILE_NAME);
        let queue = SaveQueue::new();
        let held = temp_file::hold(&path).expect("the lock");
        std::thread::scope(|scope| {
            assert!(queue.submit(job(&path, SHOWN)));
            let worker = scope.spawn(|| queue.run());
            std::thread::sleep(Duration::from_millis(200));
            assert!(
                !path.exists(),
                "written while another process held the file"
            );
            drop(held);
            worker.join().expect("the worker ends");
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), SHOWN);
        let _ = std::fs::remove_dir_all(root);
    }
}
