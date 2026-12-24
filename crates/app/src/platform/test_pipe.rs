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

//! The test pipe (feature `test-driver`, debug builds only): a command pipe a script uses to drive
//! the running app without the mouse, the keyboard or the focus.
//!
//! The pipe is `\\.\pipe\disk-atlas-test` on Windows (a Unix socket in the temp folder elsewhere),
//! with `-<tag>` after the name when `DISK_ATLAS_INSTANCE=<tag>` is set, as for the single
//! instance. A client connects and writes one JSON object per line; the app answers each with
//! one JSON line, in order, and the connection stays open until the client leaves.
//!
//! ```text
//! {"id":1,"cmd":"ping"}
//! {"id":2,"cmd":"open","path":"D:\\scratch\\folder"}
//! {"id":3,"cmd":"state"}
//! {"id":4,"cmd":"select","name":"a.txt"}            (or "path": an absolute path)
//! {"id":8,"cmd":"open_image","path":"D:\\scratch\\disk.img"}
//! {"id":5,"cmd":"command","id_of":"select_all"}     (a command of Settings > Keys)
//! {"id":6,"cmd":"search","text":"kind:picture"}     ("" leaves the search)
//! {"id":7,"cmd":"shot","name":"after-search"}       (a PNG in <temp>\disk-atlas-test\shots)
//! {"id":9,"cmd":"shot","name":"prefs","window":"settings"}   (another window of the app)
//! {"id":10,"cmd":"menu","name":"a.txt"}              (the row menu; without `name`, the folder's)
//! {"id":11,"cmd":"menu_pick","label":"Duplicate","submenu":"More"}
//! {"id":12,"cmd":"enter","name":"files.zip"}         (into a folder or an archive)
//! {"id":13,"cmd":"password","text":"..."}            (into the question that asks for one)
//! {"id":14,"cmd":"name_edit","text":"new.txt"}       (ends the rename that is open)
//! {"id":15,"cmd":"answer","button":"Cancel"}         (answers the app's own dialog)
//! {"id":16,"cmd":"settings","section":"storage"}
//! {"id":17,"cmd":"state","main":4294967297}          (another main window, by its `state.main`)
//! {"id":18,"cmd":"key","keys":"secondary-a h i"}      (keystrokes, as typed in the window)
//! {"id":19,"cmd":"mouse","action":"down","x":10,"y":20}   (also "move", "up")
//! {"id":20,"cmd":"dpi","percent":150}                (the scaling the window draws at)
//! ```
//!
//! Every reply has `id` (as sent, when it is a string or a number), `ok`, and either `error` or
//! the result. `open` and `search` return at once; the client waits on `state` (`load` is
//! `loading` while a folder is read) rather than on a sleep.
//!
//! What arrives is untrusted, like everything else the app reads: one line of at most
//! [`MAX_LINE`] bytes, valid UTF-8, one JSON object of bounded depth, every field checked before
//! use. The pipe cannot quit the app, cannot run a command that launches another program or opens
//! a native dialog, and cannot run a command that writes unless the process was started with
//! `DISK_ATLAS_TEST_ALLOW_WRITES=1`. With `DISK_ATLAS_TEST_ROOT=<folder>` set, `open` and
//! `select` only reach paths below that folder, and the app indexes only what lies below it
//! (`DISK_ATLAS_TEST_INDEX_DRIVES=1` lifts that). A command that writes needs both variables and a
//! folder below the root shown: `go_up` can leave the root. The clipboard is the person's: copy,
//! cut and paste run only in an instance with a root, which keeps a clipboard of its own
//! ([`private_clipboard`]) and never touches the system one. A path is never a device
//! (`\\.\`, `\\?\`).
//! Writes still ask in the app, as they do for a person.
//!
//! `DISK_ATLAS_TEST_CLOAK=1` makes the instance cloak its own windows (`DWMWA_CLOAK`): never on
//! screen, never in front, and PrintWindow still gets the full frame. See `docs/test-pipe.md`.

#[cfg(not(debug_assertions))]
compile_error!("the `test-driver` feature is for debug builds only");

use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::Duration;

use gpui::App;
use interprocess::local_socket::{ListenerOptions, Stream, prelude::*};
use serde_json::{Map, Value, json};

/// Most bytes one request line holds, newline included.
pub const MAX_LINE: usize = 64 * 1024;
/// Most connections served at once; a client that stalls holds its slot until it leaves.
const MAX_CONNECTIONS: usize = 4;
/// How long the app has to answer one request.
const REPLY_TIMEOUT: Duration = Duration::from_secs(20);
/// Most characters of a path, of typed text and of a name.
const MAX_PATH_CHARS: usize = 4096;
const MAX_TEXT_CHARS: usize = 1024;
const MAX_NAME_CHARS: usize = 255;

/// The environment variable that limits `open` and `select` to a folder.
pub const ROOT_ENV: &str = "DISK_ATLAS_TEST_ROOT";
/// The environment variable that lets the pipe run commands that write (`1`).
pub const WRITES_ENV: &str = "DISK_ATLAS_TEST_ALLOW_WRITES";
/// The environment variable that has an instance with a root index the drives all the same (`1`):
/// for what only shows while a drive is being indexed.
pub const INDEX_DRIVES_ENV: &str = "DISK_ATLAS_TEST_INDEX_DRIVES";

// ---------------------------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------------------------

/// What the pipe may be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Answers at once, with or without a window.
    Ping,
    /// The UI state as JSON.
    State,
    /// Shows this folder (or the folder of this file) in the active window.
    Open(PathBuf),
    /// Opens this disk image (a file, or a folder for a sparse bundle) as a source, as "Open
    /// disk image" does; reading it, nothing is written.
    OpenImage(PathBuf),
    /// Selects a row of the folder shown, by its name, or goes to a path and selects it.
    Select(Target),
    /// Runs the command with this id (`state::keybinds`), as if its key had been pressed.
    Command(String),
    /// Types this text into the search box and searches; empty leaves the search.
    Search(String),
    /// Captures a window to `<name>.png`: the active main window, or the other window of the app
    /// called `window` (`settings`, `properties`, `quick_look`, `log_console`, `transfers`,
    /// `permissions`).
    Shot {
        name: String,
        window: Option<String>,
    },
    /// Opens the context menu of the row called `name`, or of the folder shown.
    Menu { name: Option<String> },
    /// Chooses the item `label` of the open menu, in the submenu `submenu` when given.
    MenuPick {
        label: String,
        submenu: Option<String>,
    },
    /// Goes into the folder or archive row called this, as a double click does. A file is
    /// refused: it would open in another program.
    Enter(String),
    /// Types this into the question that asks for a password (a volume's or an archive's) and
    /// sends it; `recovery` uses the recovery key field.
    Password { text: String, recovery: bool },
    /// Gives the rename that is open this name, as Enter does.
    NameEdit(String),
    /// Presses the button of the app's own dialog that reads `button`; `tick` ticks a column of
    /// the conflict chooser first.
    Answer { button: String, tick: Option<Tick> },
    /// Opens the Settings window, on the section with this key when given.
    Settings { section: Option<String> },
    /// A request for the main window with this id (`state.main_windows`), not the active one.
    InWindow(u64, Box<Request>),
    /// Keystrokes, dispatched as if typed in the window (the main one when `window` is `None`).
    /// The clipboard shortcuts use the person's clipboard: a script saves and restores it.
    Key {
        keys: Vec<String>,
        window: Option<String>,
    },
    /// One event of the left button at a point of the window, in logical pixels.
    Mouse {
        action: MouseAction,
        x: u16,
        y: u16,
        window: Option<String>,
    },
    /// Draws the window at this scaling, as when it moves to a monitor set to it.
    Dpi {
        percent: u16,
        window: Option<String>,
    },
}

/// The column of the conflict chooser `answer` ticks before it presses the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// The files that are being copied.
    Source,
    /// The files that are already there.
    Destination,
    Both,
}

/// What the left mouse button does in a [`Request::Mouse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Down,
    /// A move with the button held: a drag.
    Move,
    Up,
}

/// What `select` picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The row called exactly this, in the folder shown.
    Name(String),
    /// This path: its folder is shown and the item selected.
    Path(PathBuf),
}

/// What the environment lets the pipe do.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// `open` and `select` stay below this folder, when set.
    pub root: Option<PathBuf>,
    /// Commands that write are allowed.
    pub allow_writes: bool,
    /// The instance keeps a clipboard of its own, so copy, cut and paste touch nobody's.
    pub private_clipboard: bool,
}

impl Policy {
    /// Reads [`ROOT_ENV`] and [`WRITES_ENV`].
    pub fn from_env() -> Self {
        let root = std::env::var_os(ROOT_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Self {
            private_clipboard: root.is_some(),
            root,
            allow_writes: std::env::var(WRITES_ENV).is_ok_and(|value| value == "1"),
        }
    }
}

/// Commands that start another program, open a native dialog or take a volume away: never.
const NEVER_COMMANDS: &[&str] = &[
    "delete_permanently",
    "eject",
    "open_item",
    "open_in_app",
    "open_terminal",
    "show_in_folder",
    "open_image",
    "open_image_folder",
    "copy_to_computer",
];

/// Commands that read or write the clipboard: only with a clipboard of the instance's own
/// (the person's holds what they cut, and a paste would move it).
const CLIPBOARD_COMMANDS: &[&str] = &["copy", "cut", "paste", "paste_into"];

/// Commands that change files: only with [`WRITES_ENV`].
const WRITING_COMMANDS: &[&str] = &[
    "move_to_trash",
    "duplicate",
    "new_folder",
    "new_text_file",
    "rename",
    "undo",
    "redo",
    // A cut moves its files at the next paste, wherever they are: judged where it is taken.
    "cut",
    "paste",
    "paste_into",
];

/// Whether the command `id` changes files.
pub fn writes(id: &str) -> bool {
    WRITING_COMMANDS.contains(&id)
}

/// Whether a command that writes may run on what the window shows now. The paths a request names
/// are checked against the root, but `go_up` or a new tab can leave it: a write needs a folder of
/// this computer below the root, shown as its list, not search results.
pub fn write_allowed_here(
    root: Option<&Path>,
    folder: Option<&Path>,
    in_results: bool,
) -> Result<(), String> {
    let root = root.ok_or_else(|| format!("a command that writes needs {ROOT_ENV}"))?;
    if in_results {
        return Err("a command that writes does not run on search results".into());
    }
    match folder {
        Some(folder) if within(folder, root) => Ok(()),
        _ => Err(format!("the folder shown is not below {ROOT_ENV}")),
    }
}

/// Whether an instance scans (indexes, or walks to measure) the source found at `at`: its folder,
/// image file, archive or device. With a root set only what lies below it, so a test run does not
/// read the computer's drives from end to end.
pub fn may_scan(root: Option<&Path>, at: Option<&Path>, drives_too: bool) -> bool {
    match root {
        None => true,
        Some(_) if drives_too => true,
        Some(root) => at.is_some_and(|at| within(at, root)),
    }
}

/// [`ROOT_ENV`] as the disk has it (links resolved), read once.
pub fn test_root() -> Option<&'static Path> {
    static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    ROOT.get_or_init(|| {
        Policy::from_env()
            .root
            .map(|root| crate::resolve_path(&root).unwrap_or(root))
    })
    .as_deref()
}

/// Where a window of an instance confined to `root` starts: `wanted` when it lies below the
/// root, else the root, so the computer's own Home or drive is never listed or measured.
pub fn start_folder_in(root: Option<&Path>, wanted: Option<PathBuf>) -> Option<PathBuf> {
    match root {
        Some(root) if !wanted.as_deref().is_some_and(|at| at.starts_with(root)) => {
            Some(root.to_path_buf())
        }
        _ => wanted,
    }
}

/// [`may_scan`] for this process.
pub fn scans(at: Option<&Path>) -> bool {
    let drives_too = std::env::var(INDEX_DRIVES_ENV).is_ok_and(|value| value == "1");
    may_scan(test_root(), at, drives_too)
}

/// Whether this instance keeps a clipboard of its own instead of the system's
/// (`platform::clipboard`): a confined one, so a test can copy and paste without touching the
/// person's.
pub fn private_clipboard() -> bool {
    test_root().is_some()
}

/// Whether the pipe may run the command `id`.
pub fn command_allowed(id: &str, policy: &Policy) -> Result<(), String> {
    if crate::state::keybinds::command(id).is_none() {
        return Err(format!("no command called `{}`", clip(id)));
    }
    if NEVER_COMMANDS.contains(&id) {
        return Err(format!("`{id}` is not available through the test pipe"));
    }
    if CLIPBOARD_COMMANDS.contains(&id) && !policy.private_clipboard {
        return Err(format!(
            "`{id}` uses the clipboard; start the app with {ROOT_ENV} so it keeps its own"
        ));
    }
    if writes(id) && !policy.allow_writes {
        return Err(format!(
            "`{id}` writes; start the app with {WRITES_ENV}=1 to allow it"
        ));
    }
    Ok(())
}

/// The first characters of untrusted text, for an error message.
fn clip(text: &str) -> String {
    text.chars()
        .take(40)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

fn check_text(text: &str, limit: usize, what: &str) -> Result<(), String> {
    if text.chars().count() > limit {
        return Err(format!("{what} is longer than {limit} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("{what} holds a control character"));
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("`name` is empty".into());
    }
    check_text(name, MAX_NAME_CHARS, "`name`")?;
    if name.contains(['/', '\\']) {
        return Err("`name` is a name, not a path; use `path`".into());
    }
    Ok(())
}

/// Whether `path` is `root` or below it, compared by component, without touching the disk.
/// Windows ignores the case of letters.
fn within(path: &Path, root: &Path) -> bool {
    let mut path = path.components();
    for want in root.components() {
        let Some(have) = path.next() else {
            return false;
        };
        let same = if cfg!(windows) {
            have.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&want.as_os_str().to_string_lossy())
        } else {
            have == want
        };
        if !same {
            return false;
        }
    }
    true
}

fn check_path(text: &str, policy: &Policy) -> Result<PathBuf, String> {
    if text.is_empty() {
        return Err("`path` is empty".into());
    }
    check_text(text, MAX_PATH_CHARS, "`path`")?;
    // A device or a verbatim path reaches what no folder name does.
    let slashes = text.replace('\\', "/");
    if slashes.starts_with("//./") || slashes.starts_with("//?/") {
        return Err("`path` names a device namespace".into());
    }
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err("`path` is not absolute".into());
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err("`path` holds `..`".into());
    }
    if let Some(root) = &policy.root
        && !within(&path, root)
    {
        return Err(format!("`path` is outside {ROOT_ENV}"));
    }
    Ok(path)
}

fn check_shot_name(name: &str) -> Result<(), String> {
    let good = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if good {
        Ok(())
    } else {
        Err("`name` is 1 to 64 letters, digits, `-` or `_`".into())
    }
}

/// Turns one line into the id the client gave and a request, or the reason there is none.
pub fn parse(line: &[u8], policy: &Policy) -> (Value, Result<Request, String>) {
    let Ok(text) = std::str::from_utf8(line) else {
        return (Value::Null, Err("the request is not UTF-8".into()));
    };
    // serde_json stops at a depth of 128, so nesting cannot exhaust the stack.
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => return (Value::Null, Err(format!("not JSON: {error}"))),
    };
    let Some(object) = value.as_object() else {
        return (Value::Null, Err("a request is a JSON object".into()));
    };
    let id = match object.get("id") {
        Some(Value::String(text)) if text.chars().count() <= 128 => Value::String(text.clone()),
        Some(number @ Value::Number(_)) => number.clone(),
        _ => Value::Null,
    };
    (id, parse_object(object, policy))
}

fn text_field<'a>(object: &'a Map<String, Value>, name: &str) -> Result<Option<&'a str>, String> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("`{name}` is a string")),
    }
}

fn need<'a>(object: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    text_field(object, name)?.ok_or_else(|| format!("`{name}` is missing"))
}

/// The `window` a request is for: the name `state` lists it by.
fn window_field(object: &Map<String, Value>) -> Result<Option<String>, String> {
    let window = text_field(object, "window")?;
    if let Some(window) = window {
        check_shot_name(window)?;
    }
    Ok(window.map(str::to_owned))
}

/// A whole number from `least` to `most`.
fn number(object: &Map<String, Value>, name: &str, least: u16, most: u16) -> Result<u16, String> {
    object
        .get(name)
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| (least..=most).contains(value))
        .ok_or_else(|| format!("`{name}` is a whole number from {least} to {most}"))
}

fn parse_object(object: &Map<String, Value>, policy: &Policy) -> Result<Request, String> {
    let request = parse_command(object, policy)?;
    match object.get("main") {
        None | Some(Value::Null) => Ok(request),
        Some(value) => {
            let id = value
                .as_u64()
                .ok_or("`main` is a window id from `state.main_windows`")?;
            Ok(Request::InWindow(id, Box::new(request)))
        }
    }
}

fn needs_writes(cmd: &str, policy: &Policy) -> Result<(), String> {
    if policy.allow_writes {
        Ok(())
    } else {
        Err(format!(
            "`{cmd}` writes; start the app with {WRITES_ENV}=1 to allow it"
        ))
    }
}

/// A label of a menu item or a dialog button: what the app shows.
fn check_label(text: &str, what: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err(format!("{what} is empty"));
    }
    check_text(text, MAX_NAME_CHARS, what)
}

fn parse_command(object: &Map<String, Value>, policy: &Policy) -> Result<Request, String> {
    let cmd = need(object, "cmd")?;
    Ok(match cmd {
        "ping" => Request::Ping,
        "state" => Request::State,
        "open" => Request::Open(check_path(need(object, "path")?, policy)?),
        "open_image" => Request::OpenImage(check_path(need(object, "path")?, policy)?),
        "select" => match (text_field(object, "path")?, text_field(object, "name")?) {
            (Some(path), None) => Request::Select(Target::Path(check_path(path, policy)?)),
            (None, Some(name)) => {
                check_name(name)?;
                Request::Select(Target::Name(name.to_owned()))
            }
            _ => return Err("`select` takes `path` or `name`, one of them".into()),
        },
        "command" => {
            let id = need(object, "id_of")?;
            command_allowed(id, policy)?;
            Request::Command(id.to_owned())
        }
        "search" => {
            let text = text_field(object, "text")?.unwrap_or_default();
            check_text(text, MAX_TEXT_CHARS, "`text`")?;
            Request::Search(text.to_owned())
        }
        "shot" => {
            let name = need(object, "name")?;
            check_shot_name(name)?;
            let window = text_field(object, "window")?;
            if let Some(window) = window {
                check_shot_name(window)?;
            }
            Request::Shot {
                name: name.to_owned(),
                window: window.map(str::to_owned),
            }
        }
        "menu" => {
            let name = text_field(object, "name")?;
            if let Some(name) = name {
                check_name(name)?;
            }
            Request::Menu {
                name: name.map(str::to_owned),
            }
        }
        "menu_pick" => {
            let label = need(object, "label")?;
            check_label(label, "`label`")?;
            let submenu = text_field(object, "submenu")?;
            if let Some(submenu) = submenu {
                check_label(submenu, "`submenu`")?;
            }
            Request::MenuPick {
                label: label.to_owned(),
                submenu: submenu.map(str::to_owned),
            }
        }
        "enter" => {
            let name = need(object, "name")?;
            check_name(name)?;
            Request::Enter(name.to_owned())
        }
        "password" => {
            let text = need(object, "text")?;
            check_text(text, MAX_TEXT_CHARS, "`text`")?;
            if text.is_empty() {
                return Err("`text` is empty".into());
            }
            let recovery = match object.get("recovery") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(on)) => *on,
                Some(_) => return Err("`recovery` is true or false".into()),
            };
            Request::Password {
                text: text.to_owned(),
                recovery,
            }
        }
        "name_edit" => {
            needs_writes(cmd, policy)?;
            let text = need(object, "text")?;
            check_name(text)?;
            Request::NameEdit(text.to_owned())
        }
        "answer" => {
            needs_writes(cmd, policy)?;
            let button = need(object, "button")?;
            check_label(button, "`button`")?;
            let tick = match text_field(object, "tick")? {
                None => None,
                Some("source") => Some(Tick::Source),
                Some("destination") => Some(Tick::Destination),
                Some("both") => Some(Tick::Both),
                Some(_) => return Err("`tick` is source, destination or both".into()),
            };
            Request::Answer {
                button: button.to_owned(),
                tick,
            }
        }
        "settings" => {
            let section = text_field(object, "section")?;
            if let Some(section) = section {
                check_shot_name(section)?;
            }
            Request::Settings {
                section: section.map(str::to_owned),
            }
        }
        "key" => {
            let keys = need(object, "keys")?;
            check_text(keys, MAX_TEXT_CHARS, "`keys`")?;
            let keys: Vec<String> = keys.split_whitespace().map(str::to_owned).collect();
            if keys.is_empty() || !keys.iter().all(|key| gpui::Keystroke::parse(key).is_ok()) {
                return Err("`keys` are keystrokes separated by spaces".into());
            }
            Request::Key {
                keys,
                window: window_field(object)?,
            }
        }
        "mouse" => Request::Mouse {
            action: match need(object, "action")? {
                "down" => MouseAction::Down,
                "move" => MouseAction::Move,
                "up" => MouseAction::Up,
                _ => return Err("`action` is down, move or up".into()),
            },
            x: number(object, "x", 0, u16::MAX)?,
            y: number(object, "y", 0, u16::MAX)?,
            window: window_field(object)?,
        },
        "dpi" => Request::Dpi {
            percent: number(object, "percent", 100, 300)?,
            window: window_field(object)?,
        },
        other => return Err(format!("no command `{}`", clip(other))),
    })
}

// ---------------------------------------------------------------------------------------------
// Lines and replies
// ---------------------------------------------------------------------------------------------

/// What reading a line found.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    /// A line, without its line ending.
    Text(Vec<u8>),
    /// The line is longer than the limit; the stream is out of step and should be closed.
    TooLong,
    /// The client left.
    Eof,
}

/// Reads one line of fewer than `max` bytes (newline included) without ever holding more.
pub fn read_line(reader: &mut impl BufRead, max: usize) -> std::io::Result<Line> {
    let mut line = Vec::new();
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(if line.is_empty() {
                Line::Eof
            } else {
                Line::Text(line)
            });
        }
        let newline = buffer.iter().position(|&byte| byte == b'\n');
        let take = newline.unwrap_or(buffer.len());
        if line.len().saturating_add(take) >= max {
            return Ok(Line::TooLong);
        }
        line.extend_from_slice(&buffer[..take]);
        reader.consume(newline.map_or(take, |at| at + 1));
        if newline.is_some() {
            while line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Line::Text(line));
        }
    }
}

/// One reply line.
fn reply(id: &Value, result: Result<Value, String>) -> String {
    let mut object = match result {
        Ok(Value::Object(object)) => object,
        Ok(other) => {
            let mut object = Map::new();
            object.insert("value".into(), other);
            object
        }
        Err(error) => {
            let mut object = Map::new();
            object.insert("error".into(), Value::String(error));
            object
        }
    };
    let ok = !object.contains_key("error");
    object.insert("id".into(), id.clone());
    object.insert("ok".into(), Value::Bool(ok));
    let mut text = Value::Object(object).to_string();
    text.push('\n');
    text
}

/// Serves one connection: a reply for every line, until the client leaves or breaks the framing.
/// `run` answers one parsed request.
pub fn serve_lines(
    mut reader: impl BufRead,
    mut writer: impl Write,
    policy: &Policy,
    run: &mut dyn FnMut(Request) -> Result<Value, String>,
) {
    loop {
        let line = match read_line(&mut reader, MAX_LINE) {
            Ok(Line::Text(line)) => line,
            Ok(Line::TooLong) => {
                let text = reply(
                    &Value::Null,
                    Err(format!("a line is shorter than {MAX_LINE} bytes")),
                );
                writer.write_all(text.as_bytes()).ok();
                return;
            }
            Ok(Line::Eof) | Err(_) => return,
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let (id, parsed) = parse(&line, policy);
        let text = reply(&id, parsed.and_then(&mut *run));
        if writer
            .write_all(text.as_bytes())
            .and_then(|()| writer.flush())
            .is_err()
        {
            return;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------------------------

/// What the app side answers.
pub enum Outcome {
    /// The result, as JSON.
    Json(Value),
    /// The request cannot be done, and why.
    Failed(String),
    /// Capture this window; done on the pipe's own thread, so the UI thread is never held.
    Shot { hwnd: isize, name: String },
}

struct Job {
    request: Request,
    reply: mpsc::Sender<Outcome>,
}

fn finish(outcome: Outcome) -> Result<Value, String> {
    match outcome {
        Outcome::Json(value) => Ok(value),
        Outcome::Failed(error) => Err(error),
        Outcome::Shot { hwnd, name } => shot(hwnd, &name),
    }
}

fn shot(hwnd: isize, name: &str) -> Result<Value, String> {
    // The instance tag is in the folder, so testers running side by side keep their own shots.
    let tag = super::single_instance::debug_instance_tag();
    let dir = std::env::temp_dir()
        .join(format!("disk-atlas-test{tag}"))
        .join("shots");
    std::fs::create_dir_all(&dir).map_err(|error| format!("no folder for the shot: {error}"))?;
    let path = dir.join(format!("{name}.png"));
    capture::to_png(hwnd, &path)
}

/// Whether this is a cloaked test instance (`DISK_ATLAS_TEST_CLOAK=1`): it never brings a window
/// forward.
pub fn cloak_wanted() -> bool {
    std::env::var("DISK_ATLAS_TEST_CLOAK").is_ok_and(|value| value == "1")
}

/// Shows a window of a cloaked instance, which the caller opened hidden (`show` and `focus`
/// false): cloaked first, then shown at `bounds` without being activated. So it is never on
/// screen, never in front and never minimised. A window GPUI shows itself is shown before the
/// app can cloak it, and takes the foreground with it. Does nothing in any other instance.
/// Called as each window is made.
pub fn present_cloaked(window: &gpui::Window, bounds: gpui::Bounds<gpui::Pixels>, cx: &mut App) {
    if !cloak_wanted() {
        return;
    }
    let Some(hwnd) = capture::hwnd(window) else {
        return;
    };
    capture::cloak(hwnd);
    let scale = window.scale_factor();
    let pixels = |length: gpui::Pixels| (f32::from(length) * scale).round() as i32;
    let at = [
        pixels(bounds.origin.x),
        pixels(bounds.origin.y),
        pixels(bounds.size.width),
        pixels(bounds.size.height),
    ];
    // Showing sends messages to the window at once, and GPUI cannot take them while the app is
    // borrowed, as it is here: shown from a task of its own.
    cx.spawn(async move |_| capture::show_without_activating(hwnd, at))
        .detach();
}

/// The window handle the capture needs, read on the UI thread.
pub fn window_handle(window: &gpui::Window) -> Option<isize> {
    capture::hwnd(window)
}

#[cfg(windows)]
fn socket_name() -> std::io::Result<interprocess::local_socket::Name<'static>> {
    use interprocess::local_socket::{GenericNamespaced, ToNsName};
    let tag = super::single_instance::debug_instance_tag();
    format!("disk-atlas-test{tag}").to_ns_name::<GenericNamespaced>()
}

#[cfg(not(windows))]
fn socket_name() -> std::io::Result<interprocess::local_socket::Name<'static>> {
    use interprocess::local_socket::{GenericFilePath, ToFsName};
    let tag = super::single_instance::debug_instance_tag();
    let path = std::env::temp_dir().join(format!("disk-atlas-test{tag}.sock"));
    std::fs::remove_file(&path).ok();
    path.to_fs_name::<GenericFilePath>()
}

/// Starts listening, and serves what arrives on the UI thread, one request at a time.
pub fn start(cx: &mut App) {
    let policy = Policy::from_env();
    let (jobs, incoming) = async_channel::unbounded::<Job>();
    let listener = socket_name().and_then(|name| ListenerOptions::new().name(name).create_sync());
    let listener = match listener {
        Ok(listener) => listener,
        Err(error) => {
            tracing::warn!(%error, "test pipe: cannot listen");
            return;
        }
    };
    let accepting = thread::Builder::new()
        .name("test-pipe".into())
        .spawn(move || accept_loop(&listener, &jobs, &policy));
    if let Err(error) = accepting {
        tracing::warn!(%error, "test pipe: listener thread failed");
        return;
    }
    tracing::warn!("test pipe: listening (feature test-driver, debug build)");
    cx.spawn(async move |cx| {
        while let Ok(job) = incoming.recv().await {
            let Ok(outcome) = cx.update(|cx| handle(cx, job.request)) else {
                return;
            };
            job.reply.send(outcome).ok();
        }
    })
    .detach();
}

fn accept_loop(
    listener: &interprocess::local_socket::Listener,
    jobs: &async_channel::Sender<Job>,
    policy: &Policy,
) {
    let open = Arc::new(AtomicUsize::new(0));
    for connection in listener.incoming() {
        let Ok(stream) = connection else { continue };
        if open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let (jobs, policy, guard) = (jobs.clone(), policy.clone(), Arc::clone(&open));
        let spawned = thread::Builder::new()
            .name("test-pipe-client".into())
            .spawn(move || {
                serve_stream(stream, &jobs, &policy);
                guard.fetch_sub(1, Ordering::AcqRel);
            });
        if spawned.is_err() {
            open.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

fn serve_stream(stream: Stream, jobs: &async_channel::Sender<Job>, policy: &Policy) {
    // `&Stream` reads and writes, so one connection serves both directions without splitting.
    serve_lines(
        std::io::BufReader::new(&stream),
        &stream,
        policy,
        &mut |request| {
            let request = resolve(request, policy)?;
            let (reply, answer) = mpsc::channel();
            jobs.send_blocking(Job { request, reply })
                .map_err(|_| "the app is closing".to_owned())?;
            let outcome = answer
                .recv_timeout(REPLY_TIMEOUT)
                .map_err(|_| "the app did not answer in time".to_owned())?;
            finish(outcome)
        },
    );
}

/// Settles the paths of a request on the pipe's own thread (never the UI thread): the folder or
/// file as the disk has it, links resolved, and then, with a root set, still below it. A path
/// that is not there is an error here, not a silent no-op later.
fn resolve(request: Request, policy: &Policy) -> Result<Request, String> {
    let below_root = |path: PathBuf| -> Result<PathBuf, String> {
        if let Some(root) = &policy.root {
            let root = crate::resolve_path(root).unwrap_or_else(|| root.clone());
            if !within(&path, &root) {
                return Err(format!("`path` is outside {ROOT_ENV}"));
            }
        }
        Ok(path)
    };
    match request {
        Request::Open(path) => {
            let folder = crate::resolve_folder(&path).ok_or("there is no such folder")?;
            Ok(Request::Open(below_root(folder)?))
        }
        Request::OpenImage(path) => {
            let found = crate::resolve_path(&path).ok_or("there is no such image")?;
            Ok(Request::OpenImage(below_root(found)?))
        }
        Request::Select(Target::Path(path)) => {
            let found = crate::resolve_path(&path).ok_or("there is no such file or folder")?;
            Ok(Request::Select(Target::Path(below_root(found)?)))
        }
        Request::InWindow(id, inner) => {
            Ok(Request::InWindow(id, Box::new(resolve(*inner, policy)?)))
        }
        other => Ok(other),
    }
}

/// Runs one request on the UI thread.
fn handle(cx: &mut App, request: Request) -> Outcome {
    if request == Request::Ping {
        return Outcome::Json(json!({ "pong": true, "windows": cx.windows().len() }));
    }
    let (wanted, request) = match request {
        Request::InWindow(id, inner) => (Some(id), *inner),
        other => (None, other),
    };
    if let Request::Shot {
        name,
        window: Some(wanted),
    } = &request
    {
        return other_window_shot(cx, name, wanted);
    }
    if let Request::Key { window, .. }
    | Request::Mouse { window, .. }
    | Request::Dpi { window, .. } = &request
    {
        return input(cx, window.as_deref(), &request);
    }
    let main = match wanted {
        Some(id) => crate::views::aux_window::main_windows(cx)
            .into_iter()
            .find(|handle| handle.window_id().as_u64() == id)
            .and_then(|handle| handle.downcast::<crate::app::Workspace>()),
        None => crate::active_workspace(cx),
    };
    let Some(main) = main else {
        return Outcome::Failed("there is no such main window".into());
    };
    main.update(cx, |workspace, window, cx| {
        workspace.test_apply(request, window, cx)
    })
    .unwrap_or_else(|_| Outcome::Failed("the window is closing".into()))
}

/// Input for the newest window of that name, or for the main window.
fn input(cx: &mut App, wanted: Option<&str>, request: &Request) -> Outcome {
    let handle: Option<gpui::AnyWindowHandle> = match wanted {
        Some(wanted) => crate::views::aux_window::others(cx)
            .into_iter()
            .rev()
            .find(|(_, key)| window_name(key) == wanted)
            .map(|(handle, _)| handle.into()),
        None => crate::active_workspace(cx).map(Into::into),
    };
    let Some(handle) = handle else {
        return Outcome::Failed("that window is not open".into());
    };
    handle
        .update(cx, |_, window, cx| send_input(request, window, cx))
        .unwrap_or_else(|_| Outcome::Failed("the window is closing".into()))
}

fn send_input(request: &Request, window: &mut gpui::Window, cx: &mut App) -> Outcome {
    match request {
        Request::Key { keys, .. } => {
            let mut handled = Vec::new();
            for key in keys {
                let Ok(keystroke) = gpui::Keystroke::parse(key) else {
                    return Outcome::Failed("not a keystroke".into());
                };
                handled.push(window.dispatch_keystroke(keystroke, cx));
            }
            Outcome::Json(json!({ "handled": handled }))
        }
        &Request::Mouse { action, x, y, .. } => {
            let Some(hwnd) = window_handle(window) else {
                return Outcome::Failed("this window has no handle".into());
            };
            let scale = window.scale_factor();
            // From a task of its own: the window answers the message from inside the send, and
            // cannot while the app is borrowed for this update.
            cx.spawn(async move |_| send_mouse(hwnd, action, x, y, scale))
                .detach();
            Outcome::Json(json!({ "queued": true }))
        }
        &Request::Dpi { percent, .. } => match window_handle(window) {
            Some(hwnd) => {
                cx.spawn(async move |_| set_dpi(hwnd, percent)).detach();
                Outcome::Json(json!({ "queued": percent }))
            }
            None => Outcome::Failed("this window has no handle".into()),
        },
        _ => Outcome::Failed("not an input request".into()),
    }
}

/// One left-button message, as Windows sends it, for the point at `x`, `y` in logical pixels.
/// GPUI counts the clicks itself, from the time and place of the presses.
#[cfg(windows)]
#[allow(unsafe_code)]
fn send_mouse(hwnd: isize, action: MouseAction, x: u16, y: u16, scale: f32) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };

    /// `MK_LBUTTON`: the left button is held.
    const HELD: usize = 1;
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let device = |logical: u16| (f32::from(logical) * scale).round() as u16;
    let at =
        isize::try_from(u32::from(device(x)) | (u32::from(device(y)) << 16)).unwrap_or_default();
    let (message, held) = match action {
        MouseAction::Down => (WM_LBUTTONDOWN, HELD),
        MouseAction::Move => (WM_MOUSEMOVE, HELD),
        MouseAction::Up => (WM_LBUTTONUP, 0),
    };
    // SAFETY: the handle is this process's window, on its own thread, and the message carries
    // numbers only, no pointers.
    unsafe {
        SendMessageW(hwnd, message, Some(WPARAM(held)), Some(LPARAM(at)));
    }
}

#[cfg(not(windows))]
fn send_mouse(_hwnd: isize, _action: MouseAction, _x: u16, _y: u16, _scale: f32) {}

/// Tells the window that its monitor is now at `percent`, keeping its place and logical size.
#[cfg(windows)]
#[allow(unsafe_code)]
fn set_dpi(hwnd: isize, percent: u16) {
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SendMessageW, WM_DPICHANGED};

    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut rect = RECT::default();
    // SAFETY: the handle is this process's window, on its own thread; `rect` outlives the call.
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return;
    }
    // SAFETY: as above.
    let old = i64::from(unsafe { GetDpiForWindow(hwnd) }.max(96));
    let dpi = i64::from(percent) * 96 / 100;
    let scaled = |from: i32, to: i32| {
        let length = i64::from(to - from) * dpi / old;
        from.saturating_add(i32::try_from(length).unwrap_or_default())
    };
    let wanted = RECT {
        left: rect.left,
        top: rect.top,
        right: scaled(rect.left, rect.right),
        bottom: scaled(rect.top, rect.bottom),
    };
    let both = (dpi as usize) | ((dpi as usize) << 16);
    // SAFETY: WM_DPICHANGED takes a pointer to a RECT, read during the send, and `wanted` lives
    // until it returns. The window is this process's, so the pointer is valid in it.
    unsafe {
        SendMessageW(
            hwnd,
            WM_DPICHANGED,
            Some(WPARAM(both)),
            Some(LPARAM(std::ptr::from_ref(&wanted) as isize)),
        );
    }
}

#[cfg(not(windows))]
fn set_dpi(_hwnd: isize, _percent: u16) {}

/// A shot of the newest window of the app other than a main one, by its name.
fn other_window_shot(cx: &mut App, name: &str, wanted: &str) -> Outcome {
    let found = crate::views::aux_window::others(cx)
        .into_iter()
        .rev()
        .find(|(_, key)| window_name(key) == wanted);
    let Some((handle, _)) = found else {
        return Outcome::Failed(format!("no `{}` window is open", clip(wanted)));
    };
    match handle.update(cx, |_, window, _| window_handle(window)) {
        Ok(Some(hwnd)) => Outcome::Shot {
            hwnd,
            name: name.to_owned(),
        },
        _ => Outcome::Failed("that window has no handle to capture".into()),
    }
}

/// What a pipe request calls the window with this bounds key.
pub fn window_name(key: &str) -> &str {
    key.strip_prefix("window.").unwrap_or(key)
}

// ---------------------------------------------------------------------------------------------
// The capture
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod capture {
    use std::path::Path;

    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use serde_json::{Value, json};
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowPlacement, GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
        SW_SHOWNOACTIVATE, SetWindowPlacement, WINDOWPLACEMENT,
    };

    /// `PW_RENDERFULLCONTENT`: asks DWM for the whole composed window, GPU-drawn content too.
    const PW_RENDERFULLCONTENT: u32 = 2;
    /// `DWMWA_CLOAK`: the app asks DWM to stop showing its own window; it keeps drawing.
    const DWMWA_CLOAK: u32 = 13;
    /// A window larger than this is not a window this tool means to capture.
    const MAX_SIDE: i32 = 16_384;
    /// A frame with fewer non-black pixels than this share (of 1000) was not drawn into.
    const BLANK_PER_MILLE: usize = 20;

    pub(super) fn hwnd(window: &Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        }
    }

    /// Hides this process's window from the screen without hiding it from the system: it keeps
    /// drawing and PrintWindow keeps working (tried: `docs/test-pipe.md`), but it is never on
    /// anyone's desktop, never in front, and cannot take the focus.
    #[allow(unsafe_code)]
    pub(super) fn cloak(hwnd: isize) {
        let on: i32 = 1;
        // SAFETY: sets one BOOL attribute on a window of this process; the pointer and size
        // describe `on`, which outlives the call.
        unsafe {
            DwmSetWindowAttribute(hwnd as HWND, DWMWA_CLOAK, (&raw const on).cast(), 4);
        }
    }

    /// Shows the window with its content at `[x, y, width, height]` in device pixels, leaving the
    /// foreground and the focus as they are. Placed as GPUI places a window it shows itself: in
    /// workspace coordinates, with the borders around the content. Anything else would shrink or
    /// move the window each time its bounds are remembered and restored.
    #[allow(unsafe_code)]
    pub(super) fn show_without_activating(hwnd: isize, [x, y, width, height]: [i32; 4]) {
        let hwnd = hwnd as HWND;
        // SAFETY: reads and sets the place of a window of this process. The structures are plain
        // data that outlive each call, their size is set as the API asks, and a handle that has
        // gone since makes the calls fail.
        unsafe {
            let mut outer: RECT = std::mem::zeroed();
            let mut inner: RECT = std::mem::zeroed();
            let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
            placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowRect(hwnd, &mut outer) == 0
                || GetClientRect(hwnd, &mut inner) == 0
                || GetWindowPlacement(hwnd, &mut placement) == 0
            {
                return;
            }
            let border_x = (outer.right - outer.left) - (inner.right - inner.left);
            let border_y = (outer.bottom - outer.top) - (inner.bottom - inner.top);
            let (left, top) = (x - border_x / 2, y - border_y / 2);
            placement.showCmd = SW_SHOWNOACTIVATE as u32;
            placement.rcNormalPosition = RECT {
                left,
                top,
                right: left + width + border_x,
                bottom: top + height + border_y,
            };
            SetWindowPlacement(hwnd, &placement);
        }
    }

    /// The window's pixels as PrintWindow gives them, written to `path` as a PNG. PrintWindow
    /// needs neither the focus nor the cursor, and works for a window behind others and for one
    /// that is cloaked. A minimised or hidden window gives it a black frame: that is an error here,
    /// not a black picture.
    #[allow(unsafe_code)]
    pub(super) fn to_png(hwnd: isize, path: &Path) -> Result<Value, String> {
        let hwnd = hwnd as HWND;
        // SAFETY: plain Win32 calls on a window handle; each result is checked, and no pointer
        // outlives this function.
        unsafe {
            if IsWindow(hwnd) == 0 {
                return Err("the window is gone".into());
            }
            if IsIconic(hwnd) != 0 {
                // Restoring it here would put it in front of whatever is in use.
                return Err(
                    "the window is minimised and PrintWindow gives a black frame for it; \
                     run the app with DISK_ATLAS_TEST_CLOAK=1 so it is never minimised"
                        .into(),
                );
            }
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return Err("the window rectangle cannot be read".into());
            }
            let width = rect.right.saturating_sub(rect.left);
            let height = rect.bottom.saturating_sub(rect.top);
            if width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE {
                return Err(format!("the window is {width} x {height}"));
            }

            let screen = GetDC(std::ptr::null_mut());
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if dc.is_null() {
                return Err("no device context".into());
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: rows run top to bottom.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                dc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return Err("no bitmap for the window".into());
            }
            let previous = SelectObject(dc, bitmap);
            let printed = PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT) != 0;
            let (w, h) = (width as usize, height as usize);
            // SAFETY: the DIB section is `w * h` 32-bit pixels and lives until the DeleteObject
            // below; the copy ends before it.
            let mut rgba = std::slice::from_raw_parts(bits.cast::<u8>(), w * h * 4).to_vec();
            SelectObject(dc, previous);
            DeleteObject(bitmap);
            DeleteDC(dc);
            if !printed {
                return Err("PrintWindow failed".into());
            }

            let mut lit = 0_usize;
            let (pixels, _) = rgba.as_chunks_mut::<4>();
            for pixel in pixels {
                pixel.swap(0, 2);
                lit += usize::from(pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0);
                pixel[3] = 255;
            }
            if lit * 1000 < w * h * BLANK_PER_MILLE {
                let shown = IsWindowVisible(hwnd) != 0;
                return Err(format!(
                    "the window drew nothing ({}); PrintWindow gives a black frame for a hidden window",
                    if shown { "not drawn yet" } else { "hidden" }
                ));
            }
            let image = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
                .ok_or_else(|| "the pixels do not fit the size".to_owned())?;
            image
                .save(path)
                .map_err(|error| format!("the PNG cannot be written: {error}"))?;
            Ok(json!({
                "path": path.to_string_lossy(),
                "width": width,
                "height": height,
                "mode": "printwindow",
            }))
        }
    }
}

#[cfg(not(windows))]
mod capture {
    use std::path::Path;

    use serde_json::Value;

    pub(super) fn hwnd(_: &gpui::Window) -> Option<isize> {
        None
    }

    pub(super) fn cloak(_: isize) {}

    pub(super) fn show_without_activating(_: isize, _: [i32; 4]) {}

    pub(super) fn to_png(_: isize, _: &Path) -> Result<Value, String> {
        Err("window capture is only built for Windows".into())
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy::default()
    }

    fn abs(text: &str) -> String {
        if cfg!(windows) {
            format!("C:\\{text}")
        } else {
            format!("/{text}")
        }
    }

    fn request(json: &str) -> Result<Request, String> {
        parse(json.as_bytes(), &policy()).1
    }

    #[test]
    fn a_good_request_parses_and_a_bad_one_says_why() {
        assert_eq!(request(r#"{"cmd":"ping"}"#), Ok(Request::Ping));
        assert_eq!(
            request(&format!(
                r#"{{"cmd":"open","path":{}}}"#,
                Value::String(abs("scratch"))
            )),
            Ok(Request::Open(PathBuf::from(abs("scratch"))))
        );
        assert_eq!(
            request(&format!(
                r#"{{"cmd":"open_image","path":{}}}"#,
                Value::String(abs("scratch\\disk.img"))
            )),
            Ok(Request::OpenImage(PathBuf::from(abs("scratch\\disk.img"))))
        );
        assert!(request(r#"{"cmd":"open_image","path":"disk.img"}"#).is_err());
        assert_eq!(
            request(r#"{"cmd":"select","name":"a.txt"}"#),
            Ok(Request::Select(Target::Name("a.txt".into())))
        );
        assert_eq!(
            request(r#"{"cmd":"command","id_of":"select_all"}"#),
            Ok(Request::Command("select_all".into()))
        );
        assert_eq!(
            request(r#"{"cmd":"search","text":""}"#),
            Ok(Request::Search(String::new()))
        );
        for bad in [
            "",
            "null",
            "[1]",
            "{}",
            r#"{"cmd":5}"#,
            r#"{"cmd":"quit"}"#,
            r#"{"cmd":"open"}"#,
            r#"{"cmd":"open","path":7}"#,
            r#"{"cmd":"select"}"#,
            r#"{"cmd":"select","name":"a","path":"b"}"#,
            r#"{"cmd":"command","id_of":"no_such_command"}"#,
        ] {
            assert!(request(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hostile_bytes_and_nesting_are_refused_not_followed() {
        assert!(parse(&[0xff, 0xfe, b'{'], &policy()).1.is_err());
        // Nesting far past serde_json's limit: an error, not a stack overflow.
        let deep = "[".repeat(100_000);
        assert!(parse(deep.as_bytes(), &policy()).1.is_err());
        let deep_object = format!("{}1{}", r#"{"a":"#.repeat(5000), "}".repeat(5000));
        assert!(parse(deep_object.as_bytes(), &policy()).1.is_err());
        // The id is echoed only when it is a short string or a number.
        let (id, _) = parse(br#"{"id":{"x":1},"cmd":"ping"}"#, &policy());
        assert_eq!(id, Value::Null);
        let long = format!(r#"{{"id":"{}","cmd":"ping"}}"#, "x".repeat(500));
        assert_eq!(parse(long.as_bytes(), &policy()).0, Value::Null);
        assert_eq!(parse(br#"{"id":7,"cmd":"ping"}"#, &policy()).0, json!(7));
    }

    #[test]
    fn paths_names_and_text_are_checked_before_use() {
        let open = |path: &str| {
            request(&format!(
                r#"{{"cmd":"open","path":{}}}"#,
                Value::String(path.to_owned())
            ))
        };
        assert!(open("relative\\dir").is_err());
        assert!(open("").is_err());
        assert!(open(&abs("a\\..\\b")).is_err());
        assert!(open(&abs("a\0b")).is_err());
        assert!(open(&abs("a\nb")).is_err());
        assert!(open(r"\\.\PhysicalDrive0").is_err());
        assert!(open(r"\\?\C:\scratch").is_err());
        assert!(open("//./PhysicalDrive0").is_err());
        assert!(open(&format!("{}{}", abs(""), "x".repeat(5000))).is_err());
        // A name is a name.
        for name in ["", "a/b", "a\\b", "a\u{7}b"] {
            let text = format!(
                r#"{{"cmd":"select","name":{}}}"#,
                Value::String(name.to_owned())
            );
            assert!(request(&text).is_err(), "{name:?}");
        }
        assert!(request(r#"{"cmd":"search","text":"a\tb"}"#).is_err());
        let long = format!(r#"{{"cmd":"search","text":"{}"}}"#, "x".repeat(2000));
        assert!(request(&long).is_err());
        // A shot's name cannot leave the shots folder.
        for name in ["", "..\\x", "a/b", "a.png", "x y"] {
            let text = format!(
                r#"{{"cmd":"shot","name":{}}}"#,
                Value::String(name.to_owned())
            );
            assert!(request(&text).is_err(), "{name:?}");
        }
        assert!(request(r#"{"cmd":"shot","name":"after-search_2"}"#).is_ok());
        assert_eq!(
            request(r#"{"cmd":"shot","name":"a","window":"quick_look"}"#),
            Ok(Request::Shot {
                name: "a".into(),
                window: Some("quick_look".into()),
            })
        );
        assert!(request(r#"{"cmd":"shot","name":"a","window":"..\\x"}"#).is_err());
        assert!(request(r#"{"cmd":"shot","name":"a","window":5}"#).is_err());
        assert_eq!(window_name("window.log_console"), "log_console");
    }

    #[test]
    fn a_write_needs_a_folder_below_the_root() {
        let root = PathBuf::from(abs("scratch"));
        let below = PathBuf::from(abs("scratch\\deep"));
        let above = PathBuf::from(abs(""));
        let allowed = |root: Option<&PathBuf>, folder: Option<&PathBuf>, results| {
            write_allowed_here(
                root.map(PathBuf::as_path),
                folder.map(PathBuf::as_path),
                results,
            )
        };
        assert!(allowed(Some(&root), Some(&root), false).is_ok());
        assert!(allowed(Some(&root), Some(&below), false).is_ok());
        assert!(allowed(Some(&root), Some(&above), false).is_err());
        assert!(allowed(Some(&root), Some(&below), true).is_err());
        // An image or a device has no folder of this computer.
        assert!(allowed(Some(&root), None, false).is_err());
        assert!(allowed(None, Some(&below), false).is_err());
    }

    #[test]
    fn a_confined_instance_starts_below_its_root() {
        let root = Path::new(r"C:\scratch\root");
        let inside = PathBuf::from(r"C:\scratch\root\sub");
        let home = PathBuf::from(r"C:\Users\someone");
        let start = |wanted| start_folder_in(Some(root), wanted);
        assert_eq!(start(Some(inside.clone())), Some(inside));
        assert_eq!(start(Some(home.clone())), Some(root.to_path_buf()));
        assert_eq!(start(None), Some(root.to_path_buf()));
        assert_eq!(start_folder_in(None, Some(home.clone())), Some(home));
    }

    #[test]
    fn a_confined_instance_scans_only_below_its_root() {
        let root = PathBuf::from(abs("scratch"));
        let image = PathBuf::from(abs("scratch\\disk.img"));
        let drive = PathBuf::from(abs(""));
        assert!(may_scan(None, Some(&drive), false));
        assert!(may_scan(Some(&root), Some(&image), false));
        assert!(!may_scan(Some(&root), Some(&drive), false));
        assert!(!may_scan(Some(&root), None, false));
        assert!(may_scan(Some(&root), Some(&drive), true));
    }

    #[test]
    fn the_root_limits_where_a_path_can_go() {
        let policy = Policy {
            root: Some(PathBuf::from(abs("scratch"))),
            allow_writes: false,
            private_clipboard: true,
        };
        let open = |path: String| {
            parse(
                format!(r#"{{"cmd":"open","path":{}}}"#, Value::String(path)).as_bytes(),
                &policy,
            )
            .1
        };
        assert!(open(abs("scratch")).is_ok());
        assert!(open(abs("scratch\\deep\\er")).is_ok());
        assert!(open(abs("scratch2")).is_err());
        assert!(open(abs("other")).is_err());
        assert!(open(abs("scratch\\..\\other")).is_err());
        assert!(open(abs("")).is_err());
    }

    #[test]
    fn commands_that_launch_or_write_are_closed_by_default() {
        let closed = Policy::default();
        let writing = Policy {
            root: None,
            allow_writes: true,
            private_clipboard: false,
        };
        assert!(command_allowed("select_all", &closed).is_ok());
        assert!(command_allowed("toggle_hidden", &closed).is_ok());
        for id in NEVER_COMMANDS {
            assert!(command_allowed(id, &closed).is_err(), "{id}");
            assert!(command_allowed(id, &writing).is_err(), "{id}");
        }
        for id in WRITING_COMMANDS {
            assert!(command_allowed(id, &closed).is_err(), "{id}");
            let clipboard = CLIPBOARD_COMMANDS.contains(id);
            assert_eq!(command_allowed(id, &writing).is_ok(), !clipboard, "{id}");
        }
        assert!(command_allowed("quit", &writing).is_err());
        // The system clipboard is never touched, writes allowed or not: without a clipboard of
        // its own the instance refuses copy, cut and paste.
        for id in CLIPBOARD_COMMANDS {
            assert!(command_allowed(id, &writing).is_err(), "{id}");
        }
        let own = Policy {
            root: Some(PathBuf::from(abs("scratch"))),
            allow_writes: false,
            private_clipboard: true,
        };
        assert!(command_allowed("copy", &own).is_ok());
        assert!(command_allowed("cut", &own).is_err());
        assert!(command_allowed("paste", &own).is_err());
        let own = Policy {
            allow_writes: true,
            ..own
        };
        assert!(command_allowed("paste", &own).is_ok());
        assert!(command_allowed("cut", &own).is_ok());
        assert!(command_allowed("copy_to_computer", &own).is_err());
        assert!(command_allowed("rename", &closed).is_err());
        // Every id on the lists is a real command, so a rename cannot silently open one.
        for id in NEVER_COMMANDS
            .iter()
            .chain(WRITING_COMMANDS)
            .chain(CLIPBOARD_COMMANDS)
        {
            assert!(crate::state::keybinds::command(id).is_some(), "{id}");
        }
    }

    #[test]
    fn the_new_requests_are_checked_and_those_that_write_need_writes() {
        assert_eq!(
            request(r#"{"cmd":"menu"}"#),
            Ok(Request::Menu { name: None })
        );
        assert_eq!(
            request(r#"{"cmd":"menu_pick","label":"Duplicate","submenu":"More"}"#),
            Ok(Request::MenuPick {
                label: "Duplicate".into(),
                submenu: Some("More".into()),
            })
        );
        assert_eq!(
            request(r#"{"cmd":"enter","name":"a.zip","main":7}"#),
            Ok(Request::InWindow(
                7,
                Box::new(Request::Enter("a.zip".into()))
            ))
        );
        assert_eq!(
            request(r#"{"cmd":"password","text":"secret","recovery":true}"#),
            Ok(Request::Password {
                text: "secret".into(),
                recovery: true,
            })
        );
        assert_eq!(
            request(r#"{"cmd":"settings","section":"storage"}"#),
            Ok(Request::Settings {
                section: Some("storage".into()),
            })
        );
        for bad in [
            r#"{"cmd":"menu","name":"a/b"}"#,
            r#"{"cmd":"menu_pick"}"#,
            r#"{"cmd":"menu_pick","label":""}"#,
            r#"{"cmd":"enter"}"#,
            r#"{"cmd":"enter","name":"a","main":"x"}"#,
            r#"{"cmd":"enter","name":"a","main":-1}"#,
            r#"{"cmd":"password"}"#,
            r#"{"cmd":"password","text":""}"#,
            r#"{"cmd":"password","text":"a","recovery":1}"#,
            r#"{"cmd":"settings","section":"..\\x"}"#,
            // Both write, and the default policy does not allow it.
            r#"{"cmd":"name_edit","text":"b.txt"}"#,
            r#"{"cmd":"answer","button":"Cancel"}"#,
        ] {
            assert!(request(bad).is_err(), "{bad}");
        }
        let writing = Policy {
            allow_writes: true,
            ..Policy::default()
        };
        let parse_writing = |text: &str| parse(text.as_bytes(), &writing).1;
        assert_eq!(
            parse_writing(r#"{"cmd":"name_edit","text":"b.txt"}"#),
            Ok(Request::NameEdit("b.txt".into()))
        );
        assert!(parse_writing(r#"{"cmd":"name_edit","text":"a/b"}"#).is_err());
        assert_eq!(
            parse_writing(r#"{"cmd":"answer","button":"Continue","tick":"both"}"#),
            Ok(Request::Answer {
                button: "Continue".into(),
                tick: Some(Tick::Both),
            })
        );
        assert!(parse_writing(r#"{"cmd":"answer","button":"Continue","tick":"all"}"#).is_err());
    }

    #[test]
    fn lines_are_bounded_and_the_stream_stays_in_step() {
        let mut two = std::io::Cursor::new(b"one\r\ntwo\nthree".to_vec());
        assert_eq!(
            read_line(&mut two, 64).unwrap(),
            Line::Text(b"one".to_vec())
        );
        assert_eq!(
            read_line(&mut two, 64).unwrap(),
            Line::Text(b"two".to_vec())
        );
        assert_eq!(
            read_line(&mut two, 64).unwrap(),
            Line::Text(b"three".to_vec())
        );
        assert_eq!(read_line(&mut two, 64).unwrap(), Line::Eof);
        // Too long, with and without a newline, and across the reader's own buffer size.
        let mut long = std::io::Cursor::new(vec![b'a'; MAX_LINE + 10]);
        assert_eq!(read_line(&mut long, MAX_LINE).unwrap(), Line::TooLong);
        let mut long_line = vec![b'a'; MAX_LINE];
        long_line.push(b'\n');
        let mut long = std::io::BufReader::with_capacity(16, std::io::Cursor::new(long_line));
        assert_eq!(read_line(&mut long, MAX_LINE).unwrap(), Line::TooLong);
        let mut fits = vec![b'a'; MAX_LINE - 2];
        fits.push(b'\n');
        let mut fits = std::io::BufReader::with_capacity(16, std::io::Cursor::new(fits));
        assert!(matches!(
            read_line(&mut fits, MAX_LINE).unwrap(),
            Line::Text(text) if text.len() == MAX_LINE - 2
        ));
    }

    #[test]
    fn a_connection_gets_one_reply_a_line_and_survives_junk() {
        let mut input = Vec::new();
        input.extend_from_slice(b"{\"id\":1,\"cmd\":\"ping\"}\n");
        input.extend_from_slice(b"\n   \n");
        input.extend_from_slice(&[0xff, 0xfe, b'\n']);
        input.extend_from_slice(b"{\"id\":2,\"cmd\":\"nope\"}\n");
        input.extend_from_slice(b"{\"id\":3,\"cmd\":\"state\"}\n");
        let mut output = Vec::new();
        let mut seen = Vec::new();
        serve_lines(&input[..], &mut output, &policy(), &mut |request| {
            seen.push(request.clone());
            Ok(json!({ "echo": format!("{request:?}\nwith a newline") }))
        });
        let text = String::from_utf8(output).unwrap();
        let replies: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        // One line each, whatever the text held: ping, the bad bytes, the bad command, state.
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[0]["ok"], true);
        assert_eq!(replies[0]["id"], 1);
        assert_eq!(replies[1]["ok"], false);
        assert_eq!(replies[2]["ok"], false);
        assert_eq!(replies[2]["id"], 2);
        assert_eq!(replies[3]["id"], 3);
        assert_eq!(seen, vec![Request::Ping, Request::State]);
    }

    #[test]
    fn an_oversize_line_is_answered_once_and_the_connection_closes() {
        let mut input = vec![b'x'; MAX_LINE * 2];
        input.extend_from_slice(b"\n{\"id\":9,\"cmd\":\"ping\"}\n");
        let mut output = Vec::new();
        serve_lines(&input[..], &mut output, &policy(), &mut |_| {
            panic!("nothing past the oversize line runs")
        });
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("\"ok\":false"));
    }
}
