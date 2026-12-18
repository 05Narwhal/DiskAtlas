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

//! System integration (`x1` decision X1): "Open folders with Disk Atlas", undone exactly. ("Win+E
//! opens Disk Atlas" used to be a second switch that redirected Explorer's Win+E class in the
//! registry; since X4 S1 it is a setting that arms a hook chord in the resident process, and this
//! module only undoes the old redirect, see [`migrate_legacy`].)
//!
//! Windows: per-user registry keys under `HKEY_CURRENT_USER` only. Before a toggle writes, it
//! records for every value whether it existed (and its type and data) and which keys above it
//! did not exist. The record is a small text file in the config folder, written atomically.
//! Turning off restores the saved values, deletes values that were not there, and deletes the
//! keys it created, deepest first, only while they are empty. With no record, only values that
//! still hold exactly what this module writes are removed.
//!
//! Linux: `xdg-mime default disk-atlas.desktop inode/directory`, the previous answer saved.
//!
//! Everything here blocks; callers run it on the background executor. The planning and the record
//! are pure and tested without touching the registry.

use std::fmt::Write as _;
use std::path::PathBuf;

/// The switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    /// Folders opened by other apps open in Disk Atlas.
    Folders,
    /// The old registry redirect of Win+E (Windows). No longer written or shown; it stays so the
    /// migration can undo it from its record.
    WinE,
    /// Other programs' Open and Save dialogs use Disk Atlas (Linux file-chooser portal).
    Portal,
}

impl Toggle {
    pub const ALL: [Toggle; 3] = [Toggle::Folders, Toggle::WinE, Toggle::Portal];

    /// Position in [`Toggle::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Toggle::Folders => 0,
            Toggle::WinE => 1,
            Toggle::Portal => 2,
        }
    }

    /// Name of the record file in the config folder.
    const fn record_name(self) -> &'static str {
        match self {
            Toggle::Folders => "integration_folders",
            Toggle::WinE => "integration_wine",
            Toggle::Portal => "integration_portal",
        }
    }

    /// True when this platform has the switch.
    pub const fn available(self) -> bool {
        match self {
            Toggle::Folders => {
                cfg!(windows) || cfg!(target_os = "linux") || cfg!(target_os = "macos")
            }
            // Never offered again: Win+E is the resident process's hook (X4 S1).
            Toggle::WinE => false,
            Toggle::Portal => cfg!(target_os = "linux"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The undo record and its planning. Pure.

/// Registry type of a string value.
const REG_SZ: u32 = 1;
/// The Explorer "Win+E" class.
const WIN_E_KEY: &str =
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";
const DRIVE_KEY: &str = r"Software\Classes\Drive\shell\open\command";
const DIRECTORY_KEY: &str = r"Software\Classes\Directory\shell\open\command";
const FOLDER_KEY: &str = r"Software\Classes\Folder\shell\open\command";
/// `Directory\shell` and `Drive\shell`: their default value names the verb a plain open runs.
/// Windows ships `none` (a folder), so a default-verb open (`ii .`, `Start-Process`, `start`)
/// went through `Folder\shell\open`, where the system's `DelegateExecute` beat our command.
/// Naming `open` makes the plain open run the command written above (Y2 U3).
const DIRECTORY_SHELL_KEY: &str = r"Software\Classes\Directory\shell";
const DRIVE_SHELL_KEY: &str = r"Software\Classes\Drive\shell";
/// The `explore` verb, which some programs use for "open folder": without these it runs the
/// system's `Folder\shell\explore`, which opens Explorer (Y5 S4).
const DIRECTORY_EXPLORE_KEY: &str = r"Software\Classes\Directory\shell\explore\command";
const DRIVE_EXPLORE_KEY: &str = r"Software\Classes\Drive\shell\explore\command";
/// Most lines and bytes of a record that are read back.
const MAX_RECORD_LINES: usize = 512;
const MAX_RECORD_BYTES: u64 = 256 * 1024;

/// A value to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub key: String,
    pub name: String,
    pub kind: u32,
    pub data: Vec<u8>,
}

/// What a value was before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    Absent,
    Value { kind: u32, data: Vec<u8> },
}

/// One value's saved state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub key: String,
    pub name: String,
    pub before: Before,
}

/// Everything needed to undo one toggle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    pub values: Vec<Saved>,
    /// Keys that did not exist, shallowest first.
    pub created: Vec<String>,
    /// Linux: the handler of `inode/directory` before (possibly empty).
    pub xdg: Option<String>,
    /// Linux portal: the `portals.conf` written, what it held before (`None`: it did not exist),
    /// and what was written.
    pub portal: Option<PortalUndo>,
    /// Linux folder handler: the user's D-Bus activation file for `org.freedesktop.FileManager1`,
    /// same shape as `portal` (the file's path, what it held before, what was written).
    pub service: Option<PortalUndo>,
}

/// The undo of the portals.conf change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalUndo {
    pub path: String,
    pub before: Option<Vec<u8>>,
    pub written: Vec<u8>,
}

/// One step of turning a toggle off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Restore {
        key: String,
        name: String,
        kind: u32,
        data: Vec<u8>,
    },
    DeleteValue {
        key: String,
        name: String,
    },
    /// Only while the key is empty.
    DeleteKey {
        key: String,
    },
}

/// A string value as the registry stores it: UTF-16, NUL-terminated.
pub(crate) fn sz(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// True for an argument that names a place only Explorer can show: a `shell:` folder or a
/// `::{CLSID}` parsing name (Control Panel, the Recycle Bin).
pub fn is_shell_place(arg: &std::ffi::OsStr) -> bool {
    let text = arg.to_string_lossy();
    let text = text.trim();
    text.starts_with("::{")
        || text
            .get(..6)
            .is_some_and(|head| head.eq_ignore_ascii_case("shell:"))
            && text.len() > 6
}

/// The values a toggle writes, for the program at `exe`.
pub fn writes(toggle: Toggle, exe: &str) -> Vec<Write> {
    let value = |key: &str, name: &str, text: &str| Write {
        key: key.to_owned(),
        name: name.to_owned(),
        kind: REG_SZ,
        data: sz(text),
    };
    match toggle {
        Toggle::Portal => Vec::new(),
        Toggle::WinE => vec![
            value(WIN_E_KEY, "", &format!("\"{exe}\"")),
            value(WIN_E_KEY, "DelegateExecute", ""),
        ],
        Toggle::Folders => {
            let command = format!("\"{exe}\" \"%1\"");
            vec![
                value(DIRECTORY_KEY, "", &command),
                value(DRIVE_KEY, "", &command),
                value(FOLDER_KEY, "", &command),
                value(DIRECTORY_SHELL_KEY, "", "open"),
                value(DRIVE_SHELL_KEY, "", "open"),
                value(DIRECTORY_EXPLORE_KEY, "", &command),
                value(DRIVE_EXPLORE_KEY, "", &command),
            ]
        }
    }
}

/// Every key along `path`, shallowest first.
fn prefixes(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut end = 0;
    for part in path.split('\\') {
        end += part.len();
        out.push(path[..end].to_owned());
        end += 1;
    }
    out
}

/// What to remember before writing `writes`: the old state of each value and the keys that are
/// missing. `before` and `exists` read the registry.
pub fn plan_on<E>(
    writes: &[Write],
    mut before: impl FnMut(&str, &str) -> Result<Before, E>,
    mut exists: impl FnMut(&str) -> Result<bool, E>,
) -> Result<Record, E> {
    let mut record = Record::default();
    for write in writes {
        record.values.push(Saved {
            key: write.key.clone(),
            name: write.name.clone(),
            before: before(&write.key, &write.name)?,
        });
        for key in prefixes(&write.key) {
            if !record.created.contains(&key) && !exists(&key)? {
                record.created.push(key);
            }
        }
    }
    Ok(record)
}

/// `record` with what `writes` adds to it: a record saved by an earlier version lacks the values
/// written since, and undoing it would leave them behind. Only the missing values are planned.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn extend_record<E>(
    record: &mut Record,
    writes: &[Write],
    before: impl FnMut(&str, &str) -> Result<Before, E>,
    exists: impl FnMut(&str) -> Result<bool, E>,
) -> Result<bool, E> {
    let missing: Vec<Write> = writes
        .iter()
        .filter(|write| {
            !record
                .values
                .iter()
                .any(|saved| saved.key == write.key && saved.name == write.name)
        })
        .cloned()
        .collect();
    if missing.is_empty() {
        return Ok(false);
    }
    let extra = plan_on(&missing, before, exists)?;
    record.values.extend(extra.values);
    for key in extra.created {
        if !record.created.contains(&key) {
            record.created.push(key);
        }
    }
    Ok(true)
}

/// The steps that undo a record: values first, then the created keys, deepest first.
pub fn plan_off(record: &Record) -> Vec<Step> {
    let values = record.values.iter().map(|saved| match &saved.before {
        Before::Absent => Step::DeleteValue {
            key: saved.key.clone(),
            name: saved.name.clone(),
        },
        Before::Value { kind, data } => Step::Restore {
            key: saved.key.clone(),
            name: saved.name.clone(),
            kind: *kind,
            data: data.clone(),
        },
    });
    let keys = record
        .created
        .iter()
        .rev()
        .map(|key| Step::DeleteKey { key: key.clone() });
    values.chain(keys).collect()
}

/// With no record: delete only the values that hold exactly what this module writes, and touch
/// no key. `current` reads the registry.
pub fn plan_off_unrecorded(
    writes: &[Write],
    mut current: impl FnMut(&str, &str) -> Option<(u32, Vec<u8>)>,
) -> Vec<Step> {
    writes
        .iter()
        .filter(|write| current(&write.key, &write.name) == Some((write.kind, write.data.clone())))
        .map(|write| Step::DeleteValue {
            key: write.key.clone(),
            name: write.name.clone(),
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").ok();
        out
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// The text of a record: a header, then one tab-separated line per fact.
pub fn serialize(record: &Record) -> String {
    let mut out = String::from("disk-atlas-integration 1\n");
    for key in &record.created {
        writeln!(out, "key\t{key}").ok();
    }
    for saved in &record.values {
        match &saved.before {
            Before::Absent => writeln!(out, "value\t{}\t{}\tabsent", saved.key, saved.name),
            Before::Value { kind, data } => writeln!(
                out,
                "value\t{}\t{}\t{kind}\t{}",
                saved.key,
                saved.name,
                hex(data)
            ),
        }
        .ok();
    }
    if let Some(xdg) = &record.xdg {
        writeln!(out, "xdg\t{xdg}").ok();
    }
    for (tag, undo) in [("portal", &record.portal), ("service", &record.service)] {
        let Some(undo) = undo else { continue };
        let before = undo.before.as_deref().map_or("absent".to_owned(), hex);
        writeln!(
            out,
            "{tag}\t{}\t{before}\t{}",
            hex(undo.path.as_bytes()),
            hex(&undo.written)
        )
        .ok();
    }
    out
}

/// Reads a record back. `None` for anything that is not one.
pub fn parse(text: &str) -> Option<Record> {
    let mut lines = text.lines();
    if lines.next()? != "disk-atlas-integration 1" {
        return None;
    }
    let mut record = Record::default();
    for (count, line) in lines.enumerate() {
        if count >= MAX_RECORD_LINES {
            return None;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["key", key] => record.created.push((*key).to_owned()),
            ["value", key, name, "absent"] => record.values.push(Saved {
                key: (*key).to_owned(),
                name: (*name).to_owned(),
                before: Before::Absent,
            }),
            ["value", key, name, kind, data] => record.values.push(Saved {
                key: (*key).to_owned(),
                name: (*name).to_owned(),
                before: Before::Value {
                    kind: kind.parse().ok()?,
                    data: unhex(data)?,
                },
            }),
            ["xdg", xdg] => record.xdg = Some((*xdg).to_owned()),
            [tag @ ("portal" | "service"), path, before, written] => {
                let undo = PortalUndo {
                    path: String::from_utf8(unhex(path)?).ok()?,
                    before: match *before {
                        "absent" => None,
                        digits => Some(unhex(digits)?),
                    },
                    written: unhex(written)?,
                };
                if *tag == "portal" {
                    record.portal = Some(undo);
                } else {
                    record.service = Some(undo);
                }
            }
            _ => return None,
        }
    }
    Some(record)
}

// ---------------------------------------------------------------------------------------------
// The portal's `portals.conf`. Pure.

const PORTAL_KEY: &str = "org.freedesktop.impl.portal.FileChooser";
const PORTAL_VALUE: &str = "diskatlas";
/// Largest `portals.conf` that is read.
const MAX_CONF_BYTES: u64 = 1024 * 1024;

/// The index of the `[preferred]` header and the end of its section.
fn preferred_range(lines: &[&str]) -> (Option<usize>, usize) {
    let header = lines.iter().position(|line| line.trim() == "[preferred]");
    let end = header.map_or(lines.len(), |at| {
        lines[at + 1..]
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .map_or(lines.len(), |next| at + 1 + next)
    });
    (header, end)
}

fn is_key_line(line: &str) -> bool {
    line.split_once('=')
        .is_some_and(|(key, _)| key.trim() == PORTAL_KEY)
}

fn is_our_line(line: &str) -> bool {
    line.split_once('=')
        .is_some_and(|(key, value)| key.trim() == PORTAL_KEY && value.trim() == PORTAL_VALUE)
}

/// `content` with `FileChooser=diskatlas` under `[preferred]`: an existing FileChooser line is
/// replaced, the section is added when missing. Everything else stays byte for byte.
pub fn conf_set(content: &str) -> String {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let entry = format!("{PORTAL_KEY}={PORTAL_VALUE}\n");
    let (header, end) = preferred_range(&lines);
    let mut out = String::with_capacity(content.len() + entry.len() + 16);
    let Some(at) = header else {
        out.push_str(content);
        if !content.is_empty() && !content.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("[preferred]\n");
        out.push_str(&entry);
        return out;
    };
    let has_line = lines[at + 1..end].iter().any(|line| is_key_line(line));
    let mut done = false;
    for (index, line) in lines.iter().enumerate() {
        if index > at && index < end && is_key_line(line) {
            if !done {
                out.push_str(&entry);
                done = true;
            }
            continue;
        }
        out.push_str(line);
        if index == at {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            if !has_line {
                out.push_str(&entry);
            }
        }
    }
    out
}

/// `content` without our FileChooser line of `[preferred]`.
pub fn conf_unset(content: &str) -> String {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let (header, end) = preferred_range(&lines);
    let Some(at) = header else {
        return content.to_owned();
    };
    lines
        .iter()
        .enumerate()
        .filter(|(index, line)| !(*index > at && *index < end && is_our_line(line)))
        .map(|(_, line)| *line)
        .collect()
}

/// True when `[preferred]` of `content` names Disk Atlas for the file chooser.
pub fn conf_names_us(content: &str) -> bool {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let (header, end) = preferred_range(&lines);
    header.is_some_and(|at| lines[at + 1..end].iter().any(|line| is_our_line(line)))
}

/// The `portals.conf` files xdg-desktop-portal looks at, in order (only the first that exists is
/// used), and the one this module writes. `env` reads the environment.
pub fn conf_candidates(env: impl Fn(&str) -> Option<String>) -> (Vec<PathBuf>, PathBuf) {
    let var = |name: &str| env(name).filter(|value| !value.is_empty());
    let desktops: Vec<String> = var("XDG_CURRENT_DESKTOP")
        .map(|list| {
            list.split(':')
                .filter(|desktop| !desktop.is_empty())
                .map(str::to_lowercase)
                .collect()
        })
        .unwrap_or_default();
    let home = var("XDG_CONFIG_HOME")
        .filter(|path| path.starts_with('/'))
        .or_else(|| var("HOME").map(|home| format!("{home}/.config")));
    let mut dirs: Vec<PathBuf> = Vec::new();
    dirs.extend(home.map(|home| PathBuf::from(home).join("xdg-desktop-portal")));
    let system = var("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".to_owned());
    dirs.extend(
        system
            .split(':')
            .filter(|dir| dir.starts_with('/'))
            .map(|dir| PathBuf::from(dir).join("xdg-desktop-portal")),
    );
    dirs.push(PathBuf::from("/usr/share/xdg-desktop-portal"));
    let target = dirs
        .first()
        .map(|dir| {
            dir.join(desktops.first().map_or_else(
                || "portals.conf".to_owned(),
                |d| format!("{d}-portals.conf"),
            ))
        })
        .unwrap_or_else(|| PathBuf::from("portals.conf"));
    let mut files = Vec::new();
    for dir in &dirs {
        for desktop in &desktops {
            files.push(dir.join(format!("{desktop}-portals.conf")));
        }
        files.push(dir.join("portals.conf"));
    }
    (files, target)
}

// ---------------------------------------------------------------------------------------------
// The folder handler's `mimeapps.list` (Linux). Pure.

/// The MIME type of a folder.
const DIR_MIME: &str = "inode/directory";

/// Where `xdg-mime default` writes: `$XDG_CONFIG_HOME/mimeapps.list`, else `~/.config/...`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn mimeapps_path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |name: &str| env(name).filter(|value| !value.is_empty());
    var("XDG_CONFIG_HOME")
        .filter(|path| path.starts_with('/'))
        .or_else(|| var("HOME").map(|home| format!("{home}/.config")))
        .map(|dir| PathBuf::from(dir).join("mimeapps.list"))
}

/// The entries of the `inode/directory=` line of `[Default Applications]`, with the line's index.
fn dir_default_line(lines: &[&str]) -> Option<(usize, Vec<String>)> {
    let mut in_section = false;
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_section = trimmed == "[Default Applications]";
        } else if in_section
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == DIR_MIME
        {
            let entries = value
                .split(';')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect();
            return Some((at, entries));
        }
    }
    None
}

/// The first folder handler `content` names under `[Default Applications]`, if it names any.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn mimeapps_folder_default(content: &str) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    dir_default_line(&lines).and_then(|(_, entries)| entries.into_iter().next())
}

/// True when `desktop` is the first (the effective) folder handler in `content`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn mimeapps_names_us(content: &str, desktop: &str) -> bool {
    mimeapps_folder_default(content).as_deref() == Some(desktop)
}

/// `content` without `desktop` among the folder handlers. A line left with other handlers keeps
/// them; a line left empty goes. Everything else stays byte for byte.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn mimeapps_unset(content: &str, desktop: &str) -> String {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let plain: Vec<&str> = lines
        .iter()
        .map(|line| line.trim_end_matches(['\n', '\r']))
        .collect();
    let Some((at, entries)) = dir_default_line(&plain) else {
        return content.to_owned();
    };
    if !entries.iter().any(|entry| entry == desktop) {
        return content.to_owned();
    }
    let rest: Vec<&String> = entries
        .iter()
        .filter(|entry| entry.as_str() != desktop)
        .collect();
    let mut out = String::with_capacity(content.len());
    for (index, line) in lines.iter().enumerate() {
        if index != at {
            out.push_str(line);
        } else if !rest.is_empty() {
            let joined: String = rest.iter().map(|entry| format!("{entry};")).collect();
            out.push_str(&format!("{DIR_MIME}={joined}"));
            out.push_str(&line[line.trim_end_matches(['\n', '\r']).len()..]);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The record on disk.

fn record_path(name: &str) -> Result<PathBuf, String> {
    use crate::state::settings::{Os, config_dir};
    config_dir(Os::current(), |name| std::env::var_os(name))
        .map(|dir| dir.join(name))
        .ok_or_else(|| "no config folder to keep the undo record in".to_owned())
}

/// Writes the record to a temporary file and renames it into place.
pub(crate) fn save_record_named(name: &str, record: &Record) -> Result<(), String> {
    let path = record_path(name)?;
    let temp = path.with_extension("tmp");
    let io = |error: std::io::Error| format!("could not save the undo record: {error}");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    std::fs::write(&temp, serialize(record)).map_err(io)?;
    std::fs::rename(&temp, &path).map_err(io)
}

/// The saved record, if there is a readable one.
pub(crate) fn load_record_named(name: &str) -> Option<Record> {
    use std::io::Read;
    let path = record_path(name).ok()?;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_RECORD_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    parse(&text)
}

pub(crate) fn remove_record_named(name: &str) {
    if let Ok(path) = record_path(name) {
        std::fs::remove_file(path).ok();
    }
}

// ---------------------------------------------------------------------------------------------
// The platforms.

/// True when the toggle's change is in place now.
fn save_record(toggle: Toggle, record: &Record) -> Result<(), String> {
    save_record_named(toggle.record_name(), record)
}

fn load_record(toggle: Toggle) -> Option<Record> {
    load_record_named(toggle.record_name())
}

fn remove_record(toggle: Toggle) {
    remove_record_named(toggle.record_name());
}

pub fn is_enabled(toggle: Toggle) -> bool {
    toggle.available() && os::is_enabled(toggle)
}

/// Turns the toggle on or off. Blocking.
pub fn set_enabled(toggle: Toggle, on: bool) -> Result<(), String> {
    if !toggle.available() {
        return Err("not available on this system".to_owned());
    }
    if on {
        os::enable(toggle)
    } else {
        os::disable(toggle)
    }
}

/// True when the folder handler's command for a plain open is this program's.
#[cfg(windows)]
fn folder_handler_is_this_program() -> bool {
    let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.to_str().map(str::to_owned))
    else {
        return false;
    };
    let Ok(Some((_, data))) = crate::platform::registry::read_value(DIRECTORY_KEY, "") else {
        return false;
    };
    data.eq_ignore_ascii_case(&sz(&format!("\"{exe}\" \"%1\"")))
}

/// Adds the values a newer version writes to a folder handler that is already on for this program
/// (the `explore` verbs, Y5 S4). Nothing happens when it is off, belongs to another copy of the
/// program, or in a tagged debug instance. Blocking.
pub fn refresh_folder_handler() {
    #[cfg(windows)]
    if crate::platform::single_instance::debug_instance_tag().is_empty()
        && folder_handler_is_this_program()
        && !is_enabled(Toggle::Folders)
        && let Err(error) = set_enabled(Toggle::Folders, true)
    {
        tracing::warn!(error, "could not bring the folder handler up to date");
    }
}

/// Whether this program answers for Explorer's windows now: it is the folder handler. Then (and
/// only then) it keeps a window listed for each folder it shows, so a program's "Show in folder"
/// selects the file here (Y5 S4). A tagged debug instance never does, unless
/// `DISK_ATLAS_SHELL_WINDOWS` is set in a debug build (the live checks). Blocking.
#[cfg(windows)]
pub fn lists_folder_windows() -> bool {
    if cfg!(debug_assertions) && std::env::var_os("DISK_ATLAS_SHELL_WINDOWS").is_some() {
        return true;
    }
    crate::platform::single_instance::debug_instance_tag().is_empty()
        && folder_handler_is_this_program()
        && is_enabled(Toggle::Folders)
}

/// `--undo-integrations`, for the uninstaller: gives the folder handler (when it starts this
/// program) and the AutoPlay choices back to what they were. Blocking.
pub fn undo_for_uninstall() -> Result<(), String> {
    #[cfg(windows)]
    {
        let folders = if folder_handler_is_this_program() {
            set_enabled(Toggle::Folders, false)
        } else {
            Ok(())
        };
        let autoplay =
            crate::platform::autoplay::choose(crate::platform::autoplay::OnArrival::Windows);
        folders.and(autoplay)
    }
    #[cfg(not(windows))]
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The shortcut agent's start at sign-in. Not a `Toggle`: it has no switch, Settings drives it
// from the global shortcut row.

/// The per-user list of programs started at sign-in.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const AGENT_VALUE: &str = "DiskAtlasAgent";
/// Record file of the agent's Run value.
const AGENT_RECORD: &str = "integration_agent";

/// The value that starts the agent at sign-in; `command` is `global_shortcut::agent_command`.
pub fn agent_writes(command: &str) -> Vec<Write> {
    vec![Write {
        key: RUN_KEY.to_owned(),
        name: AGENT_VALUE.to_owned(),
        kind: REG_SZ,
        data: sz(command),
    }]
}

/// With no record: delete the agent value only when it is ours, that is a string that starts with
/// `"<exe>"` and has ` --agent` after it.
pub fn plan_agent_off_unrecorded(exe: &str, current: Option<(u32, Vec<u8>)>) -> Vec<Step> {
    let Some((REG_SZ, data)) = current else {
        return Vec::new();
    };
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    let ours = text
        .strip_prefix(&format!("\"{exe}\""))
        .is_some_and(|rest| rest.starts_with(" --agent"));
    if ours {
        vec![Step::DeleteValue {
            key: RUN_KEY.to_owned(),
            name: AGENT_VALUE.to_owned(),
        }]
    } else {
        Vec::new()
    }
}

/// Starts the agent at sign-in with `command`, or stops doing so (`None`), undoing exactly. The
/// first time, what the value was before is recorded; a later change of the chord keeps that
/// record and only overwrites the value. Blocking. Windows only.
pub fn set_agent(command: Option<&str>) -> Result<(), String> {
    agent_os::set(command)
}

// ---------------------------------------------------------------------------------------------
// The resident process's start at sign-in (W2): one Run value, `DiskAtlas`, that holds
// `"<exe>" --background`. The value name is ours, so there is no undo record.

/// The value name in the Run key.
pub const RESIDENT_VALUE: &str = "DiskAtlas";
/// What follows the quoted program path in the Run value.
const BACKGROUND_ARGS: &str = " --background";

/// The Run value's command for the program at `exe`: `"<exe>" --background`. `None` for a path
/// that cannot be quoted.
pub fn resident_command(exe: &str) -> Option<String> {
    if exe.is_empty() || exe.contains(['"', '\0', '\n', '\r']) {
        return None;
    }
    Some(format!("\"{exe}\"{BACKGROUND_ARGS}"))
}

/// The text of a registry string value (UTF-16, NUL-terminated); `None` for another type.
fn sz_text(current: &(u32, Vec<u8>)) -> Option<String> {
    let (REG_SZ, data) = current else {
        return None;
    };
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// True when the Run value is ours: a string with ` --background` in it. The program path is not
/// compared: the installed program and a development build have different ones, and neither may
/// overwrite or delete the other's value.
pub fn is_resident_value(current: &(u32, Vec<u8>)) -> bool {
    sz_text(current).is_some_and(|text| text.contains(BACKGROUND_ARGS))
}

/// What turning "start with Windows" on needs: the value to write when there is none, and nothing
/// when a value is there already (ours, or another program's that holds the name).
pub fn plan_resident_on(exe: &str, current: Option<&(u32, Vec<u8>)>) -> Option<Write> {
    if current.is_some() {
        return None;
    }
    Some(Write {
        key: RUN_KEY.to_owned(),
        name: RESIDENT_VALUE.to_owned(),
        kind: REG_SZ,
        data: sz(&resident_command(exe)?),
    })
}

/// What turning it off needs: delete the value, only when it is ours.
pub fn plan_resident_off(current: Option<&(u32, Vec<u8>)>) -> Vec<Step> {
    match current {
        Some(current) if is_resident_value(current) => vec![Step::DeleteValue {
            key: RUN_KEY.to_owned(),
            name: RESIDENT_VALUE.to_owned(),
        }],
        _ => Vec::new(),
    }
}

/// Makes the Run value match `on`. Blocking. Windows only; elsewhere it does nothing.
pub fn set_resident_run(on: bool) -> Result<(), String> {
    // A tagged debug instance (`DISK_ATLAS_INSTANCE`, the lane sessions' scratch profiles) never
    // touches the real sign-in entry: its settings file is scratch, the registry is not (Y2 U1).
    if !crate::platform::single_instance::debug_instance_tag().is_empty() {
        return Ok(());
    }
    resident_os::set(on)
}

#[cfg(windows)]
fn registry_describe(failed: crate::platform::registry::Failed) -> String {
    format!("the registry refused (error {})", failed.0)
}

#[cfg(windows)]
mod resident_os {
    use super::{
        RESIDENT_VALUE, RUN_KEY, Step, plan_resident_off, plan_resident_on, registry_describe,
    };
    use crate::platform::registry;

    pub fn set(on: bool) -> Result<(), String> {
        let current = registry::read_value(RUN_KEY, RESIDENT_VALUE).map_err(registry_describe)?;
        if on {
            let exe = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.to_str().map(str::to_owned))
                .ok_or_else(|| "no program path".to_owned())?;
            match plan_resident_on(&exe, current.as_ref()) {
                Some(write) => {
                    registry::set_value(&write.key, &write.name, write.kind, &write.data)
                        .map_err(registry_describe)
                }
                None => Ok(()),
            }
        } else {
            for step in plan_resident_off(current.as_ref()) {
                if let Step::DeleteValue { key, name } = step {
                    registry::delete_value(&key, &name).map_err(registry_describe)?;
                }
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod resident_os {
    pub fn set(_: bool) -> Result<(), String> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Migration from the X2 and X3 integrations (W4). Run once at resident start.

/// What [`migrate_legacy`] found and undid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Migrated {
    /// Explorer's Win+E class pointed at Disk Atlas; it is restored now. The caller keeps the
    /// user's choice by turning the `integration.win_e` setting on.
    pub win_e: bool,
    /// The old `DiskAtlasAgent` Run value was there; it is removed.
    pub agent: bool,
}

/// True when the default value of the Win+E class is a quoted path to `disk-atlas.exe`: what
/// [`writes`] puts there, from this program or from another copy of it.
pub fn win_e_value_is_ours(current: Option<&(u32, Vec<u8>)>) -> bool {
    let Some(text) = current.and_then(sz_text) else {
        return false;
    };
    let lower = text.to_ascii_lowercase();
    lower.len() > 2
        && lower.starts_with('"')
        && lower.ends_with("disk-atlas.exe\"")
        && !lower[1..lower.len() - 1].contains('"')
}

/// Undoes the old registry redirect of Win+E and the old shortcut agent's Run value, exactly as
/// their records say. Idempotent: with nothing of the old integrations in place it changes
/// nothing and returns the default. Blocking. Windows only.
pub fn migrate_legacy() -> Migrated {
    migrate_os::run()
}

#[cfg(windows)]
mod migrate_os {
    use super::{
        AGENT_RECORD, AGENT_VALUE, Migrated, RUN_KEY, Toggle, WIN_E_KEY, load_record,
        load_record_named, win_e_value_is_ours,
    };
    use crate::platform::registry;

    pub fn run() -> Migrated {
        let mut migrated = Migrated::default();
        let redirect = registry::read_value(WIN_E_KEY, "").ok().flatten();
        if load_record(Toggle::WinE).is_some() || win_e_value_is_ours(redirect.as_ref()) {
            match super::os::disable(Toggle::WinE) {
                Ok(()) => migrated.win_e = true,
                Err(error) => tracing::warn!(error, "could not undo the old Win+E redirect"),
            }
        }
        let agent = registry::read_value(RUN_KEY, AGENT_VALUE).ok().flatten();
        if agent.is_some() || load_record_named(AGENT_RECORD).is_some() {
            match super::set_agent(None) {
                Ok(()) => migrated.agent = true,
                Err(error) => tracing::warn!(error, "could not remove the old agent Run value"),
            }
        }
        migrated
    }
}

#[cfg(not(windows))]
mod migrate_os {
    use super::Migrated;

    pub fn run() -> Migrated {
        Migrated::default()
    }
}

#[cfg(windows)]
mod agent_os {
    use super::{
        AGENT_RECORD, AGENT_VALUE, Before, REG_SZ, RUN_KEY, agent_writes, load_record_named,
        plan_agent_off_unrecorded, plan_off, plan_on, remove_record_named, save_record_named, sz,
    };
    use crate::platform::registry;

    fn describe(failed: registry::Failed) -> String {
        format!("the registry refused (error {})", failed.0)
    }

    fn run_steps(steps: &[super::Step]) -> Result<(), String> {
        let mut failure = None;
        for step in steps {
            let result = match step {
                super::Step::Restore {
                    key,
                    name,
                    kind,
                    data,
                } => registry::set_value(key, name, *kind, data),
                super::Step::DeleteValue { key, name } => registry::delete_value(key, name),
                super::Step::DeleteKey { key } => registry::delete_key_if_empty(key),
            };
            if let Err(failed) = result {
                failure.get_or_insert(failed);
            }
        }
        failure.map_or(Ok(()), |failed| Err(describe(failed)))
    }

    pub fn set(command: Option<&str>) -> Result<(), String> {
        match command {
            Some(command) => {
                let writes = agent_writes(command);
                if load_record_named(AGENT_RECORD).is_none() {
                    let record = plan_on(
                        &writes,
                        |key, name| {
                            registry::read_value(key, name).map(|found| match found {
                                None => Before::Absent,
                                Some((kind, data)) => Before::Value { kind, data },
                            })
                        },
                        registry::key_exists,
                    )
                    .map_err(describe)?;
                    save_record_named(AGENT_RECORD, &record)?;
                }
                registry::set_value(RUN_KEY, AGENT_VALUE, REG_SZ, &sz(command)).map_err(describe)
            }
            None => {
                let steps = match load_record_named(AGENT_RECORD) {
                    Some(record) => plan_off(&record),
                    None => {
                        let exe = std::env::current_exe()
                            .ok()
                            .and_then(|exe| exe.to_str().map(str::to_owned))
                            .ok_or_else(|| "no program path".to_owned())?;
                        plan_agent_off_unrecorded(
                            &exe,
                            registry::read_value(RUN_KEY, AGENT_VALUE).ok().flatten(),
                        )
                    }
                };
                run_steps(&steps)?;
                remove_record_named(AGENT_RECORD);
                Ok(())
            }
        }
    }
}

#[cfg(not(windows))]
mod agent_os {
    pub fn set(_: Option<&str>) -> Result<(), String> {
        Err("not available on this system".to_owned())
    }
}

#[cfg(windows)]
mod os {
    use super::{
        Before, Record, Step, Toggle, extend_record, load_record, plan_off, plan_off_unrecorded,
        plan_on, remove_record, save_record, writes,
    };
    use crate::platform::registry;

    fn exe() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|error| format!("no program path: {error}"))?;
        let exe = exe
            .to_str()
            .ok_or_else(|| "the program path is not plain text".to_owned())?;
        if exe.contains('"') {
            return Err("the program path has a quote in it".to_owned());
        }
        Ok(exe.to_owned())
    }

    fn describe(failed: registry::Failed) -> String {
        format!("the registry refused (error {})", failed.0)
    }

    pub fn is_enabled(toggle: Toggle) -> bool {
        let Ok(exe) = exe() else { return false };
        writes(toggle, &exe).iter().all(|write| {
            matches!(
                registry::read_value(&write.key, &write.name),
                Ok(Some((kind, data))) if kind == write.kind && data == write.data
            )
        })
    }

    fn apply(step: &Step) -> Result<(), registry::Failed> {
        match step {
            Step::Restore {
                key,
                name,
                kind,
                data,
            } => registry::set_value(key, name, *kind, data),
            Step::DeleteValue { key, name } => registry::delete_value(key, name),
            Step::DeleteKey { key } => registry::delete_key_if_empty(key),
        }
    }

    /// Runs every step; the first failure is reported after the rest were tried.
    fn run(steps: &[Step]) -> Result<(), String> {
        let mut failure = None;
        for step in steps {
            if let Err(failed) = apply(step) {
                failure.get_or_insert(failed);
            }
        }
        failure.map_or(Ok(()), |failed| Err(describe(failed)))
    }

    pub fn enable(toggle: Toggle) -> Result<(), String> {
        if is_enabled(toggle) {
            return Ok(());
        }
        let writes = writes(toggle, &exe()?);
        // A record left from an earlier enable (the program has moved since, say) holds the state
        // from before Disk Atlas wrote anything; planning again would save our own old values as
        // "before" and lose it.
        let (record, fresh) = match load_record(toggle) {
            Some(mut record) => {
                let read = |key: &str, name: &str| {
                    registry::read_value(key, name).map(|found| match found {
                        None => Before::Absent,
                        Some((kind, data)) => Before::Value { kind, data },
                    })
                };
                if extend_record(&mut record, &writes, read, registry::key_exists)
                    .map_err(describe)?
                {
                    save_record(toggle, &record)?;
                }
                (record, false)
            }
            None => {
                let record: Record = plan_on(
                    &writes,
                    |key, name| {
                        registry::read_value(key, name).map(|found| match found {
                            None => Before::Absent,
                            Some((kind, data)) => Before::Value { kind, data },
                        })
                    },
                    registry::key_exists,
                )
                .map_err(describe)?;
                // The record is on disk before the first write.
                save_record(toggle, &record)?;
                (record, true)
            }
        };
        for write in &writes {
            if let Err(failed) =
                registry::set_value(&write.key, &write.name, write.kind, &write.data)
            {
                if fresh {
                    run(&plan_off(&record)).ok();
                    remove_record(toggle);
                }
                return Err(describe(failed));
            }
        }
        Ok(())
    }

    pub fn disable(toggle: Toggle) -> Result<(), String> {
        let steps = match load_record(toggle) {
            Some(record) => plan_off(&record),
            None => {
                let writes = writes(toggle, &exe()?);
                plan_off_unrecorded(&writes, |key, name| {
                    registry::read_value(key, name).ok().flatten()
                })
            }
        };
        run(&steps)?;
        remove_record(toggle);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::process::Command;

    use super::{
        MAX_CONF_BYTES, PortalUndo, Record, Toggle, conf_candidates, conf_names_us, conf_set,
        conf_unset, load_record, mimeapps_folder_default, mimeapps_path, mimeapps_unset,
        remove_record, save_record,
    };
    use std::path::{Path, PathBuf};

    const DESKTOP_FILE: &str = "disk-atlas.desktop";
    const MIME: &str = "inode/directory";

    fn query() -> Result<String, String> {
        let output = Command::new("xdg-mime")
            .args(["query", "default", MIME])
            .output()
            .map_err(|error| format!("xdg-mime is not available: {error}"))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn set(desktop_file: &str) -> Result<(), String> {
        let status = Command::new("xdg-mime")
            .args(["default", desktop_file, MIME])
            .status()
            .map_err(|error| format!("xdg-mime is not available: {error}"))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| "xdg-mime refused".to_owned())
    }

    fn env(name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    /// A file of at most [`MAX_CONF_BYTES`], or `None` when it is absent or unreadable.
    fn read_conf(path: &Path) -> Option<Vec<u8>> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(MAX_CONF_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    /// The first `portals.conf` that exists, as xdg-desktop-portal picks it.
    fn effective_conf() -> Option<Vec<u8>> {
        conf_candidates(env)
            .0
            .iter()
            .find(|path| path.is_file())
            .and_then(|path| read_conf(path))
    }

    /// True when a `diskatlas.portal` is installed where xdg-desktop-portal looks for it.
    fn portal_installed() -> bool {
        let mut dirs: Vec<PathBuf> = vec![
            "/usr/share/xdg-desktop-portal/portals".into(),
            "/usr/local/share/xdg-desktop-portal/portals".into(),
        ];
        if let Some(data) = env("XDG_DATA_DIRS") {
            dirs.extend(
                data.split(':')
                    .filter(|dir| dir.starts_with('/'))
                    .map(|dir| Path::new(dir).join("xdg-desktop-portal/portals")),
            );
        }
        dirs.iter()
            .any(|dir| dir.join("diskatlas.portal").is_file())
    }

    fn enable_portal(toggle: Toggle) -> Result<(), String> {
        if !portal_installed() {
            return Err("Disk Atlas is not installed as a portal: diskatlas.portal is not in /usr/share/xdg-desktop-portal/portals/".to_owned());
        }
        let (_, target) = conf_candidates(env);
        let base = effective_conf().unwrap_or_default();
        let base = String::from_utf8(base)
            .map_err(|_| "the portals.conf in effect is not UTF-8 text".to_owned())?;
        let written = conf_set(&base).into_bytes();
        // Already on: keep the first record's `before`, or the undo would restore our own file.
        let before = match load_record(toggle).and_then(|record| record.portal) {
            Some(undo) if Path::new(&undo.path) == target.as_path() => undo.before,
            _ => read_conf(&target),
        };
        let record = Record {
            portal: Some(PortalUndo {
                path: target.to_string_lossy().into_owned(),
                before,
                written: written.clone(),
            }),
            ..Record::default()
        };
        save_record(toggle, &record)?;
        let io = |error: std::io::Error| format!("could not write {}: {error}", target.display());
        let result = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&target, &written))
            .map_err(io);
        if result.is_err() {
            remove_record(toggle);
        }
        result
    }

    /// Puts a file this module changed back: the old bytes while it is as written, else only our
    /// own entry comes out (`unset`). A file that is no longer text is left alone.
    fn undo_file(undo: &PortalUndo, unset: impl Fn(&str) -> String) -> Result<(), String> {
        let io = |error: std::io::Error| format!("could not update {}: {error}", undo.path);
        let path = PathBuf::from(&undo.path);
        match read_conf(&path) {
            Some(now) if now == undo.written => match &undo.before {
                Some(before) => std::fs::write(&path, before).map_err(io),
                None => std::fs::remove_file(&path).map_err(io),
            },
            Some(now) => match String::from_utf8(now) {
                Ok(text) => std::fs::write(&path, unset(&text)).map_err(io),
                Err(_) => Ok(()),
            },
            None => Ok(()),
        }
    }

    fn disable_portal(toggle: Toggle) -> Result<(), String> {
        let io = |error: std::io::Error| format!("could not update portals.conf: {error}");
        match load_record(toggle).and_then(|record| record.portal) {
            Some(undo) => undo_file(&undo, conf_unset)?,
            None => {
                let (_, target) = conf_candidates(env);
                if let Some(Ok(text)) = read_conf(&target).map(String::from_utf8)
                    && conf_names_us(&text)
                {
                    std::fs::write(&target, conf_unset(&text)).map_err(io)?;
                }
            }
        }
        remove_record(toggle);
        Ok(())
    }

    /// True when `disk-atlas.desktop` is where desktops look for applications.
    fn desktop_installed() -> bool {
        let mut dirs: Vec<PathBuf> = Vec::new();
        match env("XDG_DATA_HOME").filter(|dir| dir.starts_with('/')) {
            Some(dir) => dirs.push(PathBuf::from(dir)),
            None => dirs.extend(env("HOME").map(|home| PathBuf::from(home).join(".local/share"))),
        }
        let system = env("XDG_DATA_DIRS")
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
        dirs.extend(
            system
                .split(':')
                .filter(|dir| dir.starts_with('/'))
                .map(PathBuf::from),
        );
        dirs.iter()
            .any(|dir| dir.join("applications").join(DESKTOP_FILE).is_file())
    }

    /// Turns the folder handler on: the file `xdg-mime default` writes is kept as it was, so the
    /// undo restores it whether or not there was an earlier handler.
    fn enable_folders(toggle: Toggle) -> Result<(), String> {
        if !desktop_installed() {
            return Err(format!(
                "{DESKTOP_FILE} is not installed in any applications folder, so no desktop can use it"
            ));
        }
        let path = mimeapps_path(env)
            .ok_or_else(|| "no config folder to keep the default handlers in".to_owned())?;
        // Already recorded once: keep the first record's `before`, or the undo would restore a
        // file that already names us.
        let first = load_record(toggle);
        let before = match first.as_ref().and_then(|record| record.portal.as_ref()) {
            Some(undo) if Path::new(&undo.path) == path.as_path() => undo.before.clone(),
            _ => read_conf(&path),
        };
        let mut record = Record {
            xdg: Some(query()?),
            portal: Some(PortalUndo {
                path: path.to_string_lossy().into_owned(),
                before,
                written: Vec::new(),
            }),
            ..Record::default()
        };
        // The service file: what was there stays in the record. Best effort; without it
        // "Show in folder" keeps going to the old file manager, the rest works.
        if let Some(service) = service_target().zip(service_text()) {
            let (target, text) = service;
            let before = match first.as_ref().and_then(|record| record.service.as_ref()) {
                Some(undo) if Path::new(&undo.path) == target.as_path() => undo.before.clone(),
                _ => read_conf(&target),
            };
            record.service = Some(PortalUndo {
                path: target.to_string_lossy().into_owned(),
                before,
                written: text.into_bytes(),
            });
        }
        save_record(toggle, &record)?;
        if let Err(error) = set(DESKTOP_FILE) {
            remove_record(toggle);
            return Err(error);
        }
        if let Some(undo) = record.portal.as_mut() {
            undo.written = read_conf(&path).unwrap_or_default();
        }
        if let Some(undo) = &record.service {
            let target = PathBuf::from(&undo.path);
            let written = target
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&target, &undo.written));
            if written.is_err() {
                record.service = None;
            }
        }
        save_record(toggle, &record)
    }

    /// The user's D-Bus activation file for `org.freedesktop.FileManager1`.
    fn service_target() -> Option<PathBuf> {
        let data = match env("XDG_DATA_HOME").filter(|dir| dir.starts_with('/')) {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(env("HOME")?).join(".local/share"),
        };
        Some(data.join("dbus-1/services/org.freedesktop.FileManager1.service"))
    }

    fn service_text() -> Option<String> {
        crate::file_manager::activation_file(std::env::current_exe().ok()?.to_str()?)
    }

    fn disable_folders(toggle: Toggle) -> Result<(), String> {
        let record = load_record(toggle);
        // The service file goes first: only our own bytes are removed or put back.
        if let Some(undo) = record.as_ref().and_then(|record| record.service.as_ref()) {
            undo_file(undo, str::to_owned)?;
        }
        match record.as_ref().and_then(|record| record.portal.as_ref()) {
            Some(undo) => undo_file(undo, |text| mimeapps_unset(text, DESKTOP_FILE))?,
            None => {
                // No record, or one from before this version: take our entry out of the file.
                if let Some(path) = mimeapps_path(env)
                    && let Some(Ok(text)) = read_conf(&path).map(String::from_utf8)
                {
                    let cleaned = mimeapps_unset(&text, DESKTOP_FILE);
                    if cleaned != text {
                        std::fs::write(&path, cleaned).map_err(|error| {
                            format!("could not update {}: {error}", path.display())
                        })?;
                    }
                }
            }
        }
        // A desktop that keeps its defaults elsewhere (xdg-mime wrote to another file): put the
        // earlier answer back through xdg-mime itself.
        if is_enabled(toggle)
            && let Some(before) = record
                .and_then(|record| record.xdg)
                .filter(|before| !before.is_empty() && before != DESKTOP_FILE)
        {
            set(&before)?;
        }
        remove_record(toggle);
        Ok(())
    }

    pub fn is_enabled(toggle: Toggle) -> bool {
        if toggle == Toggle::Portal {
            return effective_conf()
                .is_some_and(|bytes| conf_names_us(&String::from_utf8_lossy(&bytes)));
        }
        // The user's own list decides when it names a folder handler: `xdg-mime query` does not
        // read it in a session without a desktop. Otherwise the system's answer stands.
        let named = mimeapps_path(env)
            .and_then(|path| read_conf(&path))
            .and_then(|bytes| mimeapps_folder_default(&String::from_utf8_lossy(&bytes)));
        match named {
            Some(desktop) => desktop == DESKTOP_FILE,
            None => query().is_ok_and(|answer| answer == DESKTOP_FILE),
        }
    }

    pub fn enable(toggle: Toggle) -> Result<(), String> {
        if toggle == Toggle::Portal {
            return if is_enabled(toggle) {
                Ok(())
            } else {
                enable_portal(toggle)
            };
        }
        if is_enabled(toggle) {
            return Ok(());
        }
        enable_folders(toggle)
    }

    pub fn disable(toggle: Toggle) -> Result<(), String> {
        if toggle == Toggle::Portal {
            return disable_portal(toggle);
        }
        disable_folders(toggle)
    }
}

#[cfg(target_os = "macos")]
mod os {
    //! macOS: the file viewer other programs reveal items in (`NSFileViewer`, the user's global
    //! default that "Show in Finder" calls honour). Built from how other file managers set it; not
    //! compiled or driven on a Mac yet. The folder handler of `open .` (LaunchServices'
    //! `public.folder`) is not touched, and the row's help says so.
    use std::process::Command;

    use super::{Record, Toggle, load_record, remove_record, save_record};

    const BUNDLE: &str = "org.diskatlas.app";

    /// The bundle id of the current file viewer, if one is set.
    fn read() -> Option<String> {
        let out = Command::new("defaults")
            .args(["read", "-g", "NSFileViewer"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .filter(|id| !id.is_empty())
    }

    fn run(args: &[&str]) -> Result<(), String> {
        let status = Command::new("defaults")
            .args(args)
            .status()
            .map_err(|error| format!("defaults is not available: {error}"))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| "defaults refused".to_owned())
    }

    pub fn is_enabled(_: Toggle) -> bool {
        read().as_deref() == Some(BUNDLE)
    }

    pub fn enable(toggle: Toggle) -> Result<(), String> {
        if is_enabled(toggle) {
            return Ok(());
        }
        // The earlier viewer (possibly none) is kept, once, for the undo.
        if load_record(toggle).is_none() {
            let record = Record {
                xdg: Some(read().unwrap_or_default()),
                ..Record::default()
            };
            save_record(toggle, &record)?;
        }
        run(&["write", "-g", "NSFileViewer", "-string", BUNDLE]).inspect_err(|_| {
            remove_record(toggle);
        })
    }

    pub fn disable(toggle: Toggle) -> Result<(), String> {
        let before = load_record(toggle).and_then(|record| record.xdg);
        match before.filter(|before| !before.is_empty() && before != BUNDLE) {
            Some(before) => run(&["write", "-g", "NSFileViewer", "-string", &before])?,
            None => {
                if is_enabled(toggle) {
                    run(&["delete", "-g", "NSFileViewer"])?;
                }
            }
        }
        remove_record(toggle);
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod os {
    use super::Toggle;

    pub fn is_enabled(_: Toggle) -> bool {
        false
    }
    pub fn enable(_: Toggle) -> Result<(), String> {
        Err("not available on this system".to_owned())
    }
    pub fn disable(_: Toggle) -> Result<(), String> {
        Err("not available on this system".to_owned())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_explorer_places_are_handed_back() {
        let place = |text: &str| is_shell_place(std::ffi::OsStr::new(text));
        assert!(place("::{26EE0668-A00A-44D7-9371-BEB064C98683}"));
        assert!(place("shell:RecycleBinFolder"));
        assert!(place("SHELL:Downloads"));
        assert!(!place("shell:"));
        assert!(!place("/home/a"));
        assert!(!place("."));
    }

    use std::collections::HashMap;

    use super::*;

    #[test]
    fn agent_undo_only_removes_our_value() {
        let exe = r"C:\Apps\Atlas.exe";
        let ours = sz(&format!("\"{exe}\" --agent --chord secondary-alt-d"));
        let delete = vec![Step::DeleteValue {
            key: RUN_KEY.into(),
            name: AGENT_VALUE.into(),
        }];
        assert_eq!(
            plan_agent_off_unrecorded(exe, Some((REG_SZ, ours.clone()))),
            delete
        );
        assert!(plan_agent_off_unrecorded(exe, None).is_empty());
        assert!(plan_agent_off_unrecorded(exe, Some((2, ours))).is_empty());
        for other in [
            format!("\"{exe}\""),
            format!("\"{exe}x\" --agent"),
            r#""D:\Other.exe" --agent --chord alt-d"#.to_owned(),
            "garbage".to_owned(),
        ] {
            assert!(plan_agent_off_unrecorded(exe, Some((REG_SZ, sz(&other)))).is_empty());
        }
        assert!(plan_agent_off_unrecorded(exe, Some((REG_SZ, vec![0xff]))).is_empty());
        // The value written is the command, in the Run key.
        let writes = agent_writes("cmd");
        assert_eq!(
            (writes[0].key.as_str(), writes[0].name.as_str()),
            (RUN_KEY, AGENT_VALUE)
        );
    }

    #[test]
    fn resident_run_value_is_ours_by_its_argument_not_its_path() {
        let ours = |text: &str| (REG_SZ, sz(text));
        let installed = ours(r#""C:\Program Files\Disk Atlas\disk-atlas.exe" --background"#);
        let dev = ours(r#""D:\build\debug\disk-atlas.exe" --background"#);
        assert!(is_resident_value(&installed) && is_resident_value(&dev));
        // Another program's value under the same name, or the wrong type, is not ours.
        assert!(!is_resident_value(&ours(r#""C:\Other.exe" --silent"#)));
        assert!(!is_resident_value(&ours(r#""C:\x\disk-atlas.exe""#)));
        assert!(!is_resident_value(&(2, sz("x --background"))));
        assert!(!is_resident_value(&(REG_SZ, vec![0xff])));
        // Off deletes only ours; on writes only into an empty name.
        let delete = vec![Step::DeleteValue {
            key: RUN_KEY.into(),
            name: RESIDENT_VALUE.into(),
        }];
        assert_eq!(plan_resident_off(Some(&dev)), delete);
        assert!(plan_resident_off(Some(&ours("foreign"))).is_empty());
        assert!(plan_resident_off(None).is_empty());
        let exe = r"C:\Apps\Atlas.exe";
        let write = plan_resident_on(exe, None).unwrap();
        assert_eq!(write.data, sz(r#""C:\Apps\Atlas.exe" --background"#));
        assert_eq!(
            (write.key.as_str(), write.name.as_str()),
            (RUN_KEY, "DiskAtlas")
        );
        assert!(plan_resident_on(exe, Some(&installed)).is_none());
        assert!(plan_resident_on(exe, Some(&ours("foreign"))).is_none());
        assert!(plan_resident_on(r#"C:\a"b.exe"#, None).is_none());
    }

    #[test]
    fn the_old_win_e_redirect_is_recognised() {
        let value = |text: &str| Some((REG_SZ, sz(text)));
        assert!(win_e_value_is_ours(
            value(r#""C:\Apps\Atlas\Disk-Atlas.exe""#).as_ref()
        ));
        for other in [
            r#""C:\Windows\explorer.exe""#,
            r"C:\Apps\disk-atlas.exe",
            r#""C:\a" "b\disk-atlas.exe""#,
            r#""""#,
            "",
        ] {
            assert!(!win_e_value_is_ours(value(other).as_ref()), "{other}");
        }
        assert!(!win_e_value_is_ours(None));
        assert!(!win_e_value_is_ours(
            Some((2, sz(r#""C:\disk-atlas.exe""#))).as_ref()
        ));
    }

    #[test]
    fn portals_conf_set_and_unset_round_trip() {
        let ours = "org.freedesktop.impl.portal.FileChooser=diskatlas\n";
        // No file, no section, the section without the key, and another handler to replace.
        assert_eq!(conf_set(""), format!("[preferred]\n{ours}"));
        assert_eq!(
            conf_set("[preferred]\ndefault=gtk"),
            format!("[preferred]\n{ours}default=gtk")
        );
        let other =
            "[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.FileChooser = kde\n[x]\na=b\n";
        let set = conf_set(other);
        assert_eq!(set, format!("[preferred]\ndefault=gtk\n{ours}[x]\na=b\n"));
        assert!(conf_names_us(&set) && !conf_names_us(other));
        // Our line goes, the neighbours stay byte for byte.
        assert_eq!(conf_unset(&set), "[preferred]\ndefault=gtk\n[x]\na=b\n");
        // A FileChooser line of another handler is not touched, and the key outside the section
        // is not ours.
        assert_eq!(conf_unset(other), other);
        let outside = "[x]\norg.freedesktop.impl.portal.FileChooser=diskatlas\n";
        assert!(!conf_names_us(outside));
        // The files looked at: user, then system, desktops in order.
        let env = |name: &str| match name {
            "XDG_CONFIG_HOME" => Some("/home/j/.config".to_owned()),
            "XDG_CURRENT_DESKTOP" => Some("KDE:Plasma".to_owned()),
            _ => None,
        };
        let (files, target) = conf_candidates(env);
        assert_eq!(
            target,
            PathBuf::from("/home/j/.config/xdg-desktop-portal/kde-portals.conf")
        );
        assert_eq!(files.len(), 3 + 3 + 3);
        assert_eq!(
            files[2],
            PathBuf::from("/home/j/.config/xdg-desktop-portal/portals.conf")
        );
    }

    #[test]
    fn portal_record_round_trips() {
        for before in [None, Some(b"[preferred]\ndefault=gtk\n".to_vec())] {
            let record = Record {
                portal: Some(PortalUndo {
                    path: "/home/j/.config/xdg-desktop-portal/portals.conf".into(),
                    before: before.clone(),
                    written: b"x\ty\n".to_vec(),
                }),
                service: Some(PortalUndo {
                    path: "/home/j/.local/share/dbus-1/services/a.service".into(),
                    before,
                    written: b"[D-BUS Service]\n".to_vec(),
                }),
                ..Record::default()
            };
            assert_eq!(parse(&serialize(&record)), Some(record));
        }
    }

    #[test]
    fn record_round_trips() {
        let record = Record {
            values: vec![
                Saved {
                    key: "A\\B".into(),
                    name: String::new(),
                    before: Before::Absent,
                },
                Saved {
                    key: "A\\B".into(),
                    name: "DelegateExecute".into(),
                    before: Before::Value {
                        kind: REG_SZ,
                        data: sz("old \"x\""),
                    },
                },
            ],
            created: vec!["A".into(), "A\\B".into()],
            xdg: Some("files.desktop".into()),
            portal: None,
            service: None,
        };
        assert_eq!(parse(&serialize(&record)), Some(record));
        assert_eq!(parse("not a record\n"), None);
        assert_eq!(
            parse("disk-atlas-integration 1\nvalue\tk\tn\t1\tzz\n"),
            None
        );
        assert_eq!(parse("disk-atlas-integration 1\nvalue\tk\n"), None);
    }

    #[test]
    fn undo_restores_exactly_and_removes_only_what_was_created() {
        let writes = writes(Toggle::Folders, r"C:\Apps\Atlas.exe");
        assert_eq!(writes[0].data, sz("\"C:\\Apps\\Atlas.exe\" \"%1\""));
        // The Directory command already holds a foreign value; Folder\shell\open does not exist.
        let foreign = Before::Value {
            kind: REG_SZ,
            data: sz("foreign"),
        };
        let existing = [
            "Software",
            r"Software\Classes",
            r"Software\Classes\Directory",
            r"Software\Classes\Directory\shell",
            r"Software\Classes\Drive",
            r"Software\Classes\Drive\shell",
            r"Software\Classes\Drive\shell\open",
            DRIVE_KEY,
            r"Software\Classes\Directory\shell\open",
            DIRECTORY_KEY,
            r"Software\Classes\Folder",
        ];
        let record = plan_on::<()>(
            &writes,
            |key, _| {
                Ok(if key == DIRECTORY_KEY {
                    foreign.clone()
                } else {
                    Before::Absent
                })
            },
            |key| Ok(existing.contains(&key)),
        )
        .unwrap();
        assert_eq!(
            record.created,
            [
                r"Software\Classes\Folder\shell",
                r"Software\Classes\Folder\shell\open",
                FOLDER_KEY,
                r"Software\Classes\Directory\shell\explore",
                DIRECTORY_EXPLORE_KEY,
                r"Software\Classes\Drive\shell\explore",
                DRIVE_EXPLORE_KEY,
            ]
        );
        let steps = plan_off(&record);
        assert_eq!(
            steps[0],
            Step::Restore {
                key: DIRECTORY_KEY.into(),
                name: String::new(),
                kind: REG_SZ,
                data: sz("foreign")
            }
        );
        for (at, key) in [(1, DRIVE_KEY), (2, FOLDER_KEY)] {
            assert_eq!(
                steps[at],
                Step::DeleteValue {
                    key: key.into(),
                    name: String::new()
                }
            );
        }
        // Deepest key first, and no key that already existed.
        for (at, key) in [(3, DIRECTORY_SHELL_KEY), (4, DRIVE_SHELL_KEY)] {
            assert_eq!(
                steps[at],
                Step::DeleteValue {
                    key: key.into(),
                    name: String::new()
                }
            );
        }
        assert_eq!(steps.len(), 14);
        assert_eq!(
            steps[11],
            Step::DeleteKey {
                key: FOLDER_KEY.into()
            }
        );
        assert_eq!(
            steps[13],
            Step::DeleteKey {
                key: r"Software\Classes\Folder\shell".into()
            }
        );
    }

    #[test]
    fn an_older_record_gains_the_values_written_since() {
        // Saved by V3: the three commands only.
        let writes = writes(Toggle::Folders, r"C:\Apps\Atlas.exe");
        let mut record = Record {
            values: writes[..3]
                .iter()
                .map(|write| Saved {
                    key: write.key.clone(),
                    name: write.name.clone(),
                    before: Before::Absent,
                })
                .collect(),
            created: vec![r"Software\Classes\Folder".into()],
            ..Record::default()
        };
        let existing = [DIRECTORY_SHELL_KEY];
        let changed = extend_record::<()>(
            &mut record,
            &writes,
            |_, _| Ok(Before::Absent),
            |key| Ok(existing.contains(&key) || key == "Software" || key == r"Software\Classes"),
        )
        .unwrap();
        assert!(changed);
        assert_eq!(record.values.len(), 7);
        // Only the Drive verb's key was missing; the old entries are untouched.
        assert!(record.created.contains(&DRIVE_SHELL_KEY.to_owned()));
        assert!(!record.created.contains(&DIRECTORY_SHELL_KEY.to_owned()));
        let steps = plan_off(&record);
        assert!(steps.contains(&Step::DeleteValue {
            key: DIRECTORY_SHELL_KEY.into(),
            name: String::new()
        }));
        // A second pass has nothing to add.
        assert!(
            !extend_record::<()>(
                &mut record,
                &writes,
                |_, _| Ok(Before::Absent),
                |_| Ok(true)
            )
            .unwrap()
        );
    }

    #[test]
    fn without_a_record_only_our_own_values_go() {
        let writes = writes(Toggle::WinE, "C:\\a.exe");
        let mut store: HashMap<(String, String), (u32, Vec<u8>)> = HashMap::new();
        store.insert(
            (WIN_E_KEY.into(), String::new()),
            (REG_SZ, sz("\"C:\\other.exe\"")),
        );
        store.insert(
            (WIN_E_KEY.into(), "DelegateExecute".into()),
            (REG_SZ, sz("")),
        );
        let steps = plan_off_unrecorded(&writes, |key, name| {
            store.get(&(key.to_owned(), name.to_owned())).cloned()
        });
        assert_eq!(
            steps,
            [Step::DeleteValue {
                key: WIN_E_KEY.into(),
                name: "DelegateExecute".into()
            }]
        );
    }

    /// Writes the real HKCU: run by hand with a scratch `APPDATA` and the three keys exported
    /// (`cargo test -p disk-atlas live_folder_handler -- --ignored`). Turns the handler on and off,
    /// also from a record an older version saved, and checks every value is back as it was.
    #[cfg(windows)]
    #[test]
    #[ignore = "writes the real registry"]
    fn live_folder_handler_round_trip() {
        use crate::platform::registry;
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        assert!(
            appdata.contains("disk-atlas-testing"),
            "set a scratch APPDATA first"
        );
        let all = writes(Toggle::Folders, r"C:\x.exe");
        let snapshot = || -> Vec<_> {
            all.iter()
                .map(|w| registry::read_value(&w.key, &w.name).ok().flatten())
                .collect()
        };
        let before = snapshot();
        let verbs = [DIRECTORY_SHELL_KEY, DRIVE_SHELL_KEY];
        set_enabled(Toggle::Folders, true).unwrap();
        assert!(is_enabled(Toggle::Folders));
        for key in verbs {
            let (_, data) = registry::read_value(key, "").unwrap().unwrap();
            assert_eq!(data, sz("open"));
        }
        set_enabled(Toggle::Folders, false).unwrap();
        assert_eq!(snapshot(), before);
        assert!(!is_enabled(Toggle::Folders));
        // A record from before the verbs: the three commands only.
        let mut old = plan_on(
            &all[..3],
            |key, name| {
                registry::read_value(key, name).map(|found| match found {
                    None => Before::Absent,
                    Some((kind, data)) => Before::Value { kind, data },
                })
            },
            registry::key_exists,
        )
        .unwrap();
        old.xdg = None;
        save_record(Toggle::Folders, &old).unwrap();
        set_enabled(Toggle::Folders, true).unwrap();
        assert!(load_record(Toggle::Folders).unwrap().values.len() == 7);
        set_enabled(Toggle::Folders, false).unwrap();
        assert_eq!(snapshot(), before);
        assert!(load_record(Toggle::Folders).is_none());
    }

    #[test]
    fn mimeapps_unset_takes_out_only_our_entry() {
        let ours = "disk-atlas.desktop";
        let only = "[Default Applications]\ntext/plain=a.desktop;\ninode/directory=disk-atlas.desktop;\n[Added Associations]\ninode/directory=disk-atlas.desktop;\n";
        // The line goes; the same line in another section stays.
        assert_eq!(
            mimeapps_unset(only, ours),
            "[Default Applications]\ntext/plain=a.desktop;\n[Added Associations]\ninode/directory=disk-atlas.desktop;\n"
        );
        // Other handlers on the line stay, in order.
        let shared = "[Default Applications]\ninode/directory=disk-atlas.desktop;files.desktop;\n";
        assert_eq!(
            mimeapps_unset(shared, ours),
            "[Default Applications]\ninode/directory=files.desktop;\n"
        );
        // Someone else's line, an empty file, CRLF and a missing final newline.
        let other = "[Default Applications]\ninode/directory=files.desktop;\n";
        assert_eq!(mimeapps_unset(other, ours), other);
        assert_eq!(mimeapps_unset("", ours), "");
        assert_eq!(
            mimeapps_unset(
                "[Default Applications]\r\ninode/directory=disk-atlas.desktop;",
                ours
            ),
            "[Default Applications]\r\n"
        );
        assert_eq!(
            mimeapps_unset(
                "[Default Applications]\r\ninode/directory=disk-atlas.desktop;files.desktop;\r\n",
                ours
            ),
            "[Default Applications]\r\ninode/directory=files.desktop;\r\n"
        );
        assert!(mimeapps_names_us(only, ours));
        let second = "[Default Applications]\ninode/directory=files.desktop;disk-atlas.desktop;\n";
        assert!(!mimeapps_names_us(second, ours));
        assert!(!mimeapps_names_us(
            "[Added Associations]\ninode/directory=disk-atlas.desktop;\n",
            ours
        ));
    }

    #[test]
    fn mimeapps_lives_where_xdg_mime_writes() {
        let env = |home: Option<&'static str>, config: Option<&'static str>| {
            move |name: &str| match name {
                "HOME" => home.map(str::to_owned),
                "XDG_CONFIG_HOME" => config.map(str::to_owned),
                _ => None,
            }
        };
        assert_eq!(
            mimeapps_path(env(Some("/home/j"), None)),
            Some(PathBuf::from("/home/j/.config/mimeapps.list"))
        );
        assert_eq!(
            mimeapps_path(env(Some("/home/j"), Some("/cfg"))),
            Some(PathBuf::from("/cfg/mimeapps.list"))
        );
        // A relative XDG_CONFIG_HOME is ignored, as the spec says.
        assert_eq!(
            mimeapps_path(env(Some("/home/j"), Some("cfg"))),
            Some(PathBuf::from("/home/j/.config/mimeapps.list"))
        );
        assert_eq!(mimeapps_path(env(None, None)), None);
    }

    /// Linux, by hand: `XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `MARKER` point into a scratch folder
    /// (`cargo test -p disk-atlas live_linux_folder_handler -- --ignored`). Installs a user desktop
    /// entry whose program writes its arguments to `MARKER`, turns the handler on, opens a folder
    /// with `gio open`, turns it off and checks the files are as they were.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "changes the default folder handler of the scratch XDG folders"]
    fn live_linux_folder_handler_round_trip() {
        use std::path::Path;
        use std::process::Command;
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let (config, data, marker) = (var("XDG_CONFIG_HOME"), var("XDG_DATA_HOME"), var("MARKER"));
        assert!(
            config.contains("scratch") && data.contains("scratch") && !marker.is_empty(),
            "point XDG_CONFIG_HOME, XDG_DATA_HOME (both under a folder named scratch) and MARKER at a scratch folder"
        );
        let apps = Path::new(&data).join("applications");
        std::fs::create_dir_all(&apps).unwrap();
        let script = Path::new(&data).join("mark.sh");
        std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" > {marker}\n")).unwrap();
        Command::new("chmod")
            .arg("+x")
            .arg(&script)
            .status()
            .unwrap();
        std::fs::write(
            apps.join("disk-atlas.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=Marker\nExec={} %F\nMimeType=inode/directory;\nTerminal=false\n",
                script.display()
            ),
        )
        .unwrap();
        // Another file manager that has the folders now, as on any desktop.
        std::fs::write(
            apps.join("files.desktop"),
            "[Desktop Entry]\nType=Application\nName=Files\nExec=true %F\nMimeType=inode/directory;\nTerminal=false\n",
        )
        .unwrap();
        Command::new("update-desktop-database")
            .arg(&apps)
            .status()
            .unwrap();
        let list = Path::new(&config).join("mimeapps.list");
        let folder = std::env::temp_dir();
        let marker_path = Path::new(&marker);
        for before in [
            "[Default Applications]\ninode/directory=files.desktop;\n",
            "[Default Applications]\ntext/plain=a.desktop;\ninode/directory=files.desktop;\n[Added Associations]\ntext/html=b.desktop;\n",
        ] {
            let before = Some(before);
            match before {
                Some(text) => std::fs::write(&list, text).unwrap(),
                None => drop(std::fs::remove_file(&list)),
            }
            set_enabled(Toggle::Folders, true).unwrap();
            assert!(is_enabled(Toggle::Folders));
            let service =
                Path::new(&data).join("dbus-1/services/org.freedesktop.FileManager1.service");
            let text = std::fs::read_to_string(&service).unwrap();
            assert!(text.contains("--file-manager"), "{text}");
            // `gio open`; `xdg-open` in WSL hands folders to Windows (its desktop is "wsl").
            std::fs::remove_file(&marker).ok();
            Command::new("gio")
                .arg("open")
                .arg(&folder)
                .status()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            let seen = std::fs::read_to_string(&marker).unwrap_or_default();
            assert!(
                seen.contains(folder.to_str().unwrap()),
                "gio: marker holds {seen:?}"
            );
            set_enabled(Toggle::Folders, false).unwrap();
            assert!(!is_enabled(Toggle::Folders));
            assert!(!service.exists(), "the service file is gone");
            std::fs::remove_file(&marker).ok();
            Command::new("gio")
                .arg("open")
                .arg(&folder)
                .status()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            assert!(!marker_path.exists(), "gio no longer opens the folder here");
            match before {
                Some(text) => assert_eq!(std::fs::read_to_string(&list).unwrap(), text),
                None => assert!(!list.exists(), "the file xdg-mime made is gone"),
            }
            assert!(load_record(Toggle::Folders).is_none());
        }
    }
}
