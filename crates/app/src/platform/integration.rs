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

//! System integration (`x1` decision X1): "Open folders with Disk Atlas" and "Win+E opens Disk
//! Atlas", both undone exactly.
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

/// The two switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    /// Folders opened by other apps open in Disk Atlas.
    Folders,
    /// Win+E opens Disk Atlas (Windows).
    WinE,
}

impl Toggle {
    pub const ALL: [Toggle; 2] = [Toggle::Folders, Toggle::WinE];

    /// Position in [`Toggle::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Toggle::Folders => 0,
            Toggle::WinE => 1,
        }
    }

    /// Name of the record file in the config folder.
    const fn record_name(self) -> &'static str {
        match self {
            Toggle::Folders => "integration_folders",
            Toggle::WinE => "integration_wine",
        }
    }

    /// True when this platform has the switch.
    pub const fn available(self) -> bool {
        match self {
            Toggle::Folders => cfg!(windows) || cfg!(target_os = "linux"),
            Toggle::WinE => cfg!(windows),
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
const DIRECTORY_KEY: &str = r"Software\Classes\Directory\shell\open\command";
const FOLDER_KEY: &str = r"Software\Classes\Folder\shell\open\command";
/// Most lines and bytes of a record that are read back.
const MAX_RECORD_LINES: usize = 64;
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
fn sz(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect()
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
        Toggle::WinE => vec![
            value(WIN_E_KEY, "", &format!("\"{exe}\"")),
            value(WIN_E_KEY, "DelegateExecute", ""),
        ],
        Toggle::Folders => {
            let command = format!("\"{exe}\" \"%1\"");
            vec![
                value(DIRECTORY_KEY, "", &command),
                value(FOLDER_KEY, "", &command),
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
            _ => return None,
        }
    }
    Some(record)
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
fn save_record_named(name: &str, record: &Record) -> Result<(), String> {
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
fn load_record_named(name: &str) -> Option<Record> {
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

fn remove_record_named(name: &str) {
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
        Before, Record, Step, Toggle, load_record, plan_off, plan_off_unrecorded, plan_on,
        remove_record, save_record, writes,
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
            Some(record) => (record, false),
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

    use super::{Record, Toggle, load_record, remove_record, save_record};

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

    pub fn is_enabled(_: Toggle) -> bool {
        query().is_ok_and(|answer| answer == DESKTOP_FILE)
    }

    pub fn enable(toggle: Toggle) -> Result<(), String> {
        if is_enabled(toggle) {
            return Ok(());
        }
        let record = Record {
            xdg: Some(query()?),
            ..Record::default()
        };
        save_record(toggle, &record)?;
        if let Err(error) = set(DESKTOP_FILE) {
            remove_record(toggle);
            return Err(error);
        }
        Ok(())
    }

    pub fn disable(toggle: Toggle) -> Result<(), String> {
        let before = load_record(toggle).and_then(|record| record.xdg);
        match before.filter(|before| !before.is_empty() && before != DESKTOP_FILE) {
            Some(before) => set(&before)?,
            // xdg-mime has no way to clear a handler; the desktop's own settings do.
            None => {
                return Err(
                    "there was no earlier handler to put back; choose one in your desktop's settings"
                        .to_owned(),
                );
            }
        }
        remove_record(toggle);
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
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
                FOLDER_KEY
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
        assert_eq!(
            steps[1],
            Step::DeleteValue {
                key: FOLDER_KEY.into(),
                name: String::new()
            }
        );
        // Deepest key first, and no key that already existed.
        assert_eq!(steps.len(), 5);
        assert_eq!(
            steps[2],
            Step::DeleteKey {
                key: FOLDER_KEY.into()
            }
        );
        assert_eq!(
            steps[4],
            Step::DeleteKey {
                key: r"Software\Classes\Folder\shell".into()
            }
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
}
