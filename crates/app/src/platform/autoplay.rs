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

//! AutoPlay (Y5 S4, Windows): what happens when a phone or a drive is connected. Three choices
//! (Julian, 2026-12-16): nothing (the default), open Disk Atlas, or leave it to Windows.
//!
//! Everything is under `HKEY_CURRENT_USER`. What each value held before is recorded first (the
//! record format of [`integration`](super::integration)), and "leave it to Windows" or an
//! uninstall puts it back. A value somebody else has changed since is left as it is. When the app
//! applies the choice by itself (at start, or for a phone it has not seen), it writes only what no
//! earlier run wrote, so a choice made later in Windows' own settings is not fought.
//!
//! Everything here blocks; callers run it on the background executor. The registry is behind
//! [`Hive`], so the planning is tested without touching it.

use std::ffi::OsString;

use super::integration::{Before, Record, Step, Write, extend_record, plan_off, sz};

/// The value of the setting `devices.on_arrival`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnArrival {
    /// No window: Windows' "take no action".
    Nothing,
    /// Disk Atlas opens.
    Atlas,
    /// Windows' own choices, as they were before Disk Atlas.
    Windows,
}

impl OnArrival {
    /// From the settings file's text; anything unknown leaves Windows alone.
    pub fn from_setting(text: &str) -> Self {
        match text {
            "nothing" => Self::Nothing,
            "atlas" => Self::Atlas,
            _ => Self::Windows,
        }
    }
}

/// The command line flag the registered AutoPlay handler starts the app with.
pub const FLAG: &str = "--autoplay";

const REG_SZ: u32 = 1;
const ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers";
/// The two places that hold the chosen handler of an event.
const SELECTIONS: [&str; 2] = ["UserChosenExecuteHandlers", "EventHandlersDefaultSelection"];
/// The events of drives and memory cards. Discs (CD, DVD, Blu-ray) are not taken over.
const STORAGE_EVENTS: [&str; 7] = [
    "StorageOnArrival",
    "MixedContentOnArrival",
    "UnknownContentOnArrival",
    "ShowPicturesOnArrival",
    "PlayMusicFilesOnArrival",
    "PlayVideoFilesOnArrival",
    r"CameraAlternate\ShowPicturesOnArrival",
];
/// The portable-device events Explorer's own "open the device" handler is registered for.
const PORTABLE_EVENTS: [&str; 2] = [
    r"WPD\Source\{80E170D2-1055-4A3E-B952-82CC4F8A8689}",
    r"WPD\Sink\{80E170D2-1055-4A3E-B952-82CC4F8A8689}",
];
const NOTHING_HANDLER: &str = "MSTakeNoAction";
const HANDLER: &str = "DiskAtlasOpenArrival";
const PROG_ID_COMMAND: &str = r"Software\Classes\DiskAtlas.AutoPlay\shell\open\command";
/// Most phones and cameras whose choice is taken over.
const MAX_DEVICES: usize = 64;
const DEVICE_PREFIX: &str = "WpdDeviceHandler_{";

/// The registry as this module uses it, under `HKEY_CURRENT_USER`.
pub trait Hive {
    fn read(&self, key: &str, name: &str) -> Result<Option<(u32, Vec<u8>)>, String>;
    fn exists(&self, key: &str) -> Result<bool, String>;
    fn subkeys(&self, key: &str) -> Vec<String>;
    fn set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String>;
    fn delete_value(&mut self, key: &str, name: &str) -> Result<(), String>;
    fn delete_key_if_empty(&mut self, key: &str) -> Result<(), String>;
}

/// True for the event key of one device: `WpdDeviceHandler_{<container id>}`. The names come from
/// the registry and go into a tab-separated record, so nothing else is let through.
fn is_device_event(name: &str) -> bool {
    name.strip_prefix(DEVICE_PREFIX)
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(|id| id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
}

/// The event keys of every phone and camera this user's Windows has met.
fn device_events(hive: &impl Hive) -> Vec<String> {
    let mut events: Vec<String> = ["KnownDevices"]
        .into_iter()
        .chain(SELECTIONS)
        .flat_map(|key| hive.subkeys(&format!(r"{ROOT}\{key}")))
        .filter(|name| is_device_event(name))
        .collect();
    events.sort();
    events.dedup();
    events.truncate(MAX_DEVICES);
    events
}

fn value(key: String, name: &str, text: &str) -> Write {
    Write {
        key,
        name: name.to_owned(),
        kind: REG_SZ,
        data: sz(text),
    }
}

/// The values that make Disk Atlas a handler AutoPlay can start.
pub fn registration(exe: &str) -> Vec<Write> {
    let handler = format!(r"{ROOT}\Handlers\{HANDLER}");
    let mut writes = vec![
        value(handler.clone(), "Action", "Open folder"),
        value(handler.clone(), "Provider", "Disk Atlas"),
        value(handler.clone(), "DefaultIcon", &format!("{exe},0")),
        value(handler.clone(), "InvokeProgID", "DiskAtlas.AutoPlay"),
        value(handler, "InvokeVerb", "open"),
        value(
            PROG_ID_COMMAND.to_owned(),
            "",
            &format!("\"{exe}\" {FLAG} \"%1\""),
        ),
    ];
    writes.extend(
        STORAGE_EVENTS
            .iter()
            .chain(&PORTABLE_EVENTS)
            .map(|event| value(format!(r"{ROOT}\EventHandlers\{event}"), HANDLER, "")),
    );
    writes
}

/// The values that choose `handler` for every drive event and every known device.
fn selections(handler: &str, devices: &[String]) -> Vec<Write> {
    STORAGE_EVENTS
        .iter()
        .copied()
        .chain(devices.iter().map(String::as_str))
        .flat_map(|event| {
            SELECTIONS
                .iter()
                .map(move |place| value(format!(r"{ROOT}\{place}\{event}"), "", handler))
        })
        .collect()
}

fn is_selection(key: &str) -> bool {
    SELECTIONS
        .iter()
        .any(|place| key.starts_with(&format!(r"{ROOT}\{place}\")))
}

/// Puts back what `record` saved. A chosen handler that is no longer one Disk Atlas writes was
/// changed by somebody since, and stays.
fn restore(hive: &mut impl Hive, record: &Record) -> Result<(), String> {
    let ours = [sz(NOTHING_HANDLER), sz(HANDLER)];
    let mut steps = Vec::new();
    for step in plan_off(record) {
        let changed = match &step {
            Step::Restore { key, name, .. } | Step::DeleteValue { key, name }
                if is_selection(key) =>
            {
                hive.read(key, name)?
                    .is_some_and(|(_, data)| !ours.contains(&data))
            }
            _ => false,
        };
        if !changed {
            steps.push(step);
        }
    }
    run(hive, &steps)
}

/// Runs every step; the first failure is reported after the rest were tried.
fn run(hive: &mut impl Hive, steps: &[Step]) -> Result<(), String> {
    let mut failure = None;
    for step in steps {
        let result = match step {
            Step::Restore {
                key,
                name,
                kind,
                data,
            } => hive.set(key, name, *kind, data),
            Step::DeleteValue { key, name } => hive.delete_value(key, name),
            Step::DeleteKey { key } => hive.delete_key_if_empty(key),
        };
        if let Err(error) = result {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Takes our handler out of AutoPlay's lists: the values are ours by name.
fn unregister(hive: &mut impl Hive, exe: &str) -> Result<(), String> {
    let writes = registration(exe);
    let values = writes.iter().map(|write| Step::DeleteValue {
        key: write.key.clone(),
        name: write.name.clone(),
    });
    // Our own keys only; the event lists belong to Windows and stay.
    let keys = [
        format!(r"{ROOT}\Handlers\{HANDLER}"),
        PROG_ID_COMMAND.to_owned(),
        r"Software\Classes\DiskAtlas.AutoPlay\shell\open".to_owned(),
        r"Software\Classes\DiskAtlas.AutoPlay\shell".to_owned(),
        r"Software\Classes\DiskAtlas.AutoPlay".to_owned(),
    ]
    .map(|key| Step::DeleteKey { key });
    run(hive, &values.chain(keys).collect::<Vec<_>>())
}

/// Makes Windows do `mode`, for the program at `exe`. `chosen`: the user just picked it, so every
/// value is written; otherwise only what `record` does not hold yet. `save` keeps the record and
/// is called before the first write. Returns the record to keep from now on.
pub fn apply(
    hive: &mut impl Hive,
    mode: OnArrival,
    exe: &str,
    record: Option<Record>,
    chosen: bool,
    mut save: impl FnMut(&Record) -> Result<(), String>,
) -> Result<Option<Record>, String> {
    if mode == OnArrival::Windows {
        if let Some(record) = &record {
            restore(hive, record)?;
        }
        return Ok(None);
    }
    let handler = if mode == OnArrival::Atlas {
        HANDLER
    } else {
        NOTHING_HANDLER
    };
    let devices = device_events(hive);
    let choices = selections(handler, &devices);
    let mut all = choices.clone();
    if mode == OnArrival::Atlas {
        all.extend(registration(exe));
    }
    let mut record = record.unwrap_or_default();
    let held = |write: &Write| {
        record
            .values
            .iter()
            .any(|saved| saved.key == write.key && saved.name == write.name)
    };
    // Our own registration is always written again (the program may have moved).
    let writes: Vec<Write> = all
        .iter()
        .filter(|write| chosen || !is_selection(&write.key) || !held(write))
        .cloned()
        .collect();
    let read = |key: &str, name: &str| {
        hive.read(key, name).map(|found| match found {
            None => Before::Absent,
            Some((kind, data)) => Before::Value { kind, data },
        })
    };
    if extend_record(&mut record, &all, read, |key| hive.exists(key))? {
        save(&record)?;
    }
    for write in &writes {
        hive.set(&write.key, &write.name, write.kind, &write.data)?;
    }
    if mode == OnArrival::Nothing && chosen {
        unregister(hive, exe)?;
    }
    Ok(Some(record))
}

/// The command line of a launch by the AutoPlay handler, `--autoplay <what>`, as the app reads
/// it: a drive is the folder to open; a device's shell name (`::{...}`) just shows the app, whose
/// sidebar lists the device. Every other command line is returned as it is.
pub fn launch_args(args: Vec<OsString>) -> Vec<OsString> {
    if args.first().is_none_or(|arg| arg != FLAG) {
        return args;
    }
    args.into_iter()
        .nth(1)
        .map(super::single_instance::unquote_root)
        .filter(|what| {
            let text = what.to_string_lossy();
            // `E:\` and the like; anything else is not a folder path.
            let bytes = text.as_bytes();
            bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
        })
        .into_iter()
        .collect()
}

#[cfg(windows)]
mod live {
    use std::sync::Mutex;

    use super::{Hive, OnArrival, apply};
    use crate::platform::integration::{load_record_named, remove_record_named, save_record_named};
    use crate::platform::registry;

    const RECORD: &str = "integration_autoplay";
    /// One change at a time: the Settings row, the app's start and a new phone can meet.
    static LOCK: Mutex<()> = Mutex::new(());

    struct Registry;

    fn describe(failed: registry::Failed) -> String {
        format!("the registry refused (error {})", failed.0)
    }

    impl Hive for Registry {
        fn read(&self, key: &str, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
            registry::read_value(key, name).map_err(describe)
        }

        fn exists(&self, key: &str) -> Result<bool, String> {
            registry::key_exists(key).map_err(describe)
        }

        fn subkeys(&self, key: &str) -> Vec<String> {
            registry::subkeys(key)
        }

        fn set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
            registry::set_value(key, name, kind, data).map_err(describe)
        }

        fn delete_value(&mut self, key: &str, name: &str) -> Result<(), String> {
            registry::delete_value(key, name).map_err(describe)
        }

        fn delete_key_if_empty(&mut self, key: &str) -> Result<(), String> {
            registry::delete_key_if_empty(key).map_err(describe)
        }
    }

    pub fn set(mode: OnArrival, chosen: bool) -> Result<(), String> {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.to_str().map(str::to_owned))
            .filter(|exe| !exe.contains('"'))
            .ok_or_else(|| "no program path".to_owned())?;
        let _lock = LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let record = load_record_named(RECORD);
        let kept = apply(&mut Registry, mode, &exe, record, chosen, |record| {
            save_record_named(RECORD, record)
        })?;
        if kept.is_none() {
            remove_record_named(RECORD);
        }
        Ok(())
    }
}

/// A tagged debug instance (the lane sessions' scratch profiles) never touches the real keys.
#[cfg(windows)]
fn allowed() -> bool {
    super::single_instance::debug_instance_tag().is_empty()
}

/// Applies the choice the user just made in Settings, or "leave it to Windows" at uninstall.
pub fn choose(mode: OnArrival) -> Result<(), String> {
    #[cfg(windows)]
    {
        if allowed() {
            live::set(mode, true)
        } else {
            Ok(())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = mode;
        Err("not available on this system".to_owned())
    }
}

/// Keeps the choice in place without being asked: at the app's start and when a new phone or
/// camera shows up. Release builds only, so no development run changes the registry by itself.
pub fn keep(mode: OnArrival) {
    #[cfg(windows)]
    if !cfg!(debug_assertions)
        && allowed()
        && let Err(error) = live::set(mode, false)
    {
        tracing::warn!(error, "could not apply the AutoPlay choice");
    }
    #[cfg(not(windows))]
    let _ = mode;
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::platform::integration::{parse, serialize};

    const PHONE: &str = "WpdDeviceHandler_{19AFBABC-ED7C-5571-8624-4CB3E2E5993D}";
    const EXE: &str = r"C:\Apps\disk-atlas.exe";

    #[derive(Debug, Default, Clone, PartialEq)]
    struct Fake {
        values: BTreeMap<(String, String), (u32, Vec<u8>)>,
        keys: BTreeSet<String>,
    }

    impl Fake {
        fn add_key(&mut self, key: &str) {
            let mut path = String::new();
            for part in key.split('\\') {
                if !path.is_empty() {
                    path.push('\\');
                }
                path.push_str(part);
                self.keys.insert(path.clone());
            }
        }

        fn chosen(&self, event: &str) -> Option<&Vec<u8>> {
            let key = format!(r"{ROOT}\UserChosenExecuteHandlers\{event}");
            self.values.get(&(key, String::new())).map(|(_, data)| data)
        }

        fn choose(&mut self, event: &str, handler: &str) {
            let key = format!(r"{ROOT}\UserChosenExecuteHandlers\{event}");
            self.set(&key, "", REG_SZ, &sz(handler)).unwrap();
        }
    }

    impl Hive for Fake {
        fn read(&self, key: &str, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
            Ok(self.values.get(&(key.to_owned(), name.to_owned())).cloned())
        }

        fn exists(&self, key: &str) -> Result<bool, String> {
            Ok(self.keys.contains(key))
        }

        fn subkeys(&self, key: &str) -> Vec<String> {
            let under = format!("{key}\\");
            self.keys
                .iter()
                .filter_map(|have| have.strip_prefix(&under))
                .filter(|rest| !rest.contains('\\'))
                .map(str::to_owned)
                .collect()
        }

        fn set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
            self.add_key(key);
            self.values
                .insert((key.to_owned(), name.to_owned()), (kind, data.to_vec()));
            Ok(())
        }

        fn delete_value(&mut self, key: &str, name: &str) -> Result<(), String> {
            self.values.remove(&(key.to_owned(), name.to_owned()));
            Ok(())
        }

        fn delete_key_if_empty(&mut self, key: &str) -> Result<(), String> {
            let under = format!("{key}\\");
            let used = self.values.keys().any(|(have, _)| have == key)
                || self.keys.iter().any(|have| have.starts_with(&under));
            if !used {
                self.keys.remove(key);
            }
            Ok(())
        }
    }

    /// A user with a phone that opens Explorer and a photo program for pictures.
    fn users_machine() -> Fake {
        let mut hive = Fake::default();
        hive.add_key(&format!(r"{ROOT}\KnownDevices\{PHONE}"));
        hive.choose(PHONE, "MSWPDShellNamespaceHandler");
        hive.choose("ShowPicturesOnArrival", "Lightroom");
        hive
    }

    /// Applies `mode`, keeping the record as the app does: through its text.
    fn set(hive: &mut Fake, mode: OnArrival, saved: &mut Option<String>, chosen: bool) {
        let record = saved.as_deref().map(|text| parse(text).unwrap());
        let mut written = None;
        let kept = apply(hive, mode, EXE, record, chosen, |record| {
            written = Some(serialize(record));
            Ok(())
        })
        .unwrap();
        *saved = kept.map(|record| written.clone().unwrap_or_else(|| serialize(&record)));
    }

    #[test]
    fn every_choice_is_undone_exactly() {
        let before = users_machine();
        let mut hive = before.clone();
        let mut saved = None;
        set(&mut hive, OnArrival::Nothing, &mut saved, false);
        for event in [PHONE, "ShowPicturesOnArrival", "StorageOnArrival"] {
            assert_eq!(hive.chosen(event), Some(&sz(NOTHING_HANDLER)), "{event}");
        }
        set(&mut hive, OnArrival::Atlas, &mut saved, true);
        assert_eq!(hive.chosen(PHONE), Some(&sz(HANDLER)));
        let command = hive.read(PROG_ID_COMMAND, "").unwrap().unwrap().1;
        assert_eq!(command, sz(r#""C:\Apps\disk-atlas.exe" --autoplay "%1""#));
        set(&mut hive, OnArrival::Windows, &mut saved, true);
        assert_eq!(saved, None);
        assert_eq!(hive, before);
    }

    #[test]
    fn a_later_choice_in_windows_is_not_fought_and_a_new_phone_is_covered() {
        let mut hive = users_machine();
        let mut saved = None;
        set(&mut hive, OnArrival::Nothing, &mut saved, false);
        hive.choose("StorageOnArrival", "MSOpenFolder");
        let other = "WpdDeviceHandler_{F0522F95-83B3-5015-905D-7617DF6CC8D2}";
        hive.add_key(&format!(r"{ROOT}\KnownDevices\{other}"));
        set(&mut hive, OnArrival::Nothing, &mut saved, false);
        assert_eq!(hive.chosen("StorageOnArrival"), Some(&sz("MSOpenFolder")));
        assert_eq!(hive.chosen(other), Some(&sz(NOTHING_HANDLER)));
        set(&mut hive, OnArrival::Windows, &mut saved, true);
        assert_eq!(hive.chosen("StorageOnArrival"), Some(&sz("MSOpenFolder")));
        assert_eq!(hive.chosen(other), None);
    }

    #[test]
    fn only_real_device_names_are_taken() {
        let mut hive = Fake::default();
        for name in [
            "WpdDeviceHandler_{bad}",
            "WpdDeviceHandler_{19AFBABC-ED7C-5571-8624-4CB3E2E5993D}\tx",
            "StorageOnArrival",
        ] {
            hive.add_key(&format!(r"{ROOT}\KnownDevices\{name}"));
        }
        assert!(device_events(&hive).is_empty());
    }

    #[test]
    fn an_autoplay_launch_opens_a_drive_or_just_the_app() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(launch_args(args(&[FLAG, r"E:\"])), args(&[r"E:\"]));
        assert_eq!(launch_args(args(&[FLAG, "::{20D04FE0}\\x"])), args(&[]));
        assert_eq!(launch_args(args(&[FLAG])), args(&[]));
        assert_eq!(launch_args(args(&["D:\\x"])), args(&["D:\\x"]));
    }
    /// Applies one choice to the real current-user registry: `ATLAS_AUTOPLAY_STEP` is `nothing`,
    /// `atlas` or `windows`. The undo record goes to the folder `APPDATA` names, so a run points
    /// that at a scratch folder and compares `reg export` before and after the last step.
    #[cfg(windows)]
    #[test]
    #[ignore = "writes the real current-user AutoPlay keys; run by hand with a scratch APPDATA"]
    fn live_choice_on_the_real_registry() {
        let step = std::env::var("ATLAS_AUTOPLAY_STEP").expect("ATLAS_AUTOPLAY_STEP");
        choose(OnArrival::from_setting(&step)).expect("choose");
    }
}
