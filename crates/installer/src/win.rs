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

//! What the installer asks Windows for: the registry (through `winreg`), the shell's folders (read
//! from the registry, so a redirected Desktop is honoured), the elevated relaunch (through
//! PowerShell's `Start-Process -Verb RunAs`, which shows the UAC prompt), the sign-in Run value and
//! the quit posted to a running Disk Atlas (the one module with `unsafe`, [`running`]).

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::{Context, Result};
use winreg::RegKey;
use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_CREATE_SUB_KEY, KEY_READ, KEY_SET_VALUE,
};

use crate::job::Scope;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Windows' "the user cancelled the elevation prompt".
pub const ERROR_CANCELLED: i32 = 1223;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskAtlas";
const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\disk-atlas.exe";
const SHELL_FOLDERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The app's sign-in entry (X4): `"<exe>" --background`. The app's Settings toggle writes the same.
const RESIDENT_VALUE: &str = "DiskAtlas";
/// The X2/X3 shortcut agent's sign-in entry (`--agent --chord ...`), retired in X4.
const AGENT_VALUE: &str = "DiskAtlasAgent";

fn hive(scope: Scope) -> RegKey {
    RegKey::predef(match scope {
        Scope::All => HKEY_LOCAL_MACHINE,
        Scope::User => HKEY_CURRENT_USER,
    })
}

/// Whether this process may write to `HKEY_LOCAL_MACHINE` and Program Files: it runs elevated.
pub fn is_elevated() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_SET_VALUE | KEY_CREATE_SUB_KEY,
        )
        .is_ok()
}

/// What Apps & features shows.
pub struct Registration<'a> {
    pub version: &'a str,
    pub dir: &'a Path,
    pub size_kb: u32,
}

/// Registers the install in Apps & features and under App Paths.
pub fn register(scope: Scope, info: &Registration<'_>) -> Result<()> {
    let root = hive(scope);
    let (key, _) = root
        .create_subkey(UNINSTALL)
        .context("writing the Apps & features entry")?;
    let exe = info.dir.join("disk-atlas.exe");
    let uninstall = info.dir.join("uninstall.exe");
    let text = |name: &str, value: String| key.set_value(name, &value);
    text("DisplayName", "Disk Atlas".to_owned())?;
    text("DisplayVersion", info.version.to_owned())?;
    text("Publisher", "Julian A. Loy".to_owned())?;
    text("InstallLocation", info.dir.display().to_string())?;
    text("DisplayIcon", format!("\"{}\"", exe.display()))?;
    text("UninstallString", format!("\"{}\"", uninstall.display()))?;
    text(
        "QuietUninstallString",
        format!("\"{}\" --silent", uninstall.display()),
    )?;
    text(
        "URLInfoAbout",
        "https://github.com/05Narwhal/DiskAtlas".to_owned(),
    )?;
    key.set_value("EstimatedSize", &info.size_kb)?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    let (paths, _) = root.create_subkey(APP_PATHS)?;
    paths.set_value("", &exe.display().to_string())?;
    paths.set_value("Path", &info.dir.display().to_string())?;
    // `atlas` on the command line (Y1 V3). A PATH that cannot be written is not a failed install.
    add_to_path(scope, info.dir).ok();
    Ok(())
}

/// Removes both keys; a key that is not there is not an error.
pub fn unregister(scope: Scope, dir: &Path) {
    remove_from_path(scope, dir);
    let root = hive(scope);
    root.delete_subkey_all(UNINSTALL).ok();
    root.delete_subkey_all(APP_PATHS).ok();
}

fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) => out.push_str(&value),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A folder of the Start menu or the desktop, for `scope` (the shared one for everyone).
pub fn shell_folder(scope: Scope, desktop: bool) -> Option<PathBuf> {
    let (root, name) = match (scope, desktop) {
        (Scope::All, true) => (HKEY_LOCAL_MACHINE, "Common Desktop"),
        (Scope::All, false) => (HKEY_LOCAL_MACHINE, "Common Programs"),
        (Scope::User, true) => (HKEY_CURRENT_USER, "Desktop"),
        (Scope::User, false) => (HKEY_CURRENT_USER, "Programs"),
    };
    let key = RegKey::predef(root)
        .open_subkey_with_flags(SHELL_FOLDERS, KEY_READ)
        .ok()?;
    let value: String = key.get_value(name).ok()?;
    let value = expand(&value);
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// The folder an install of `scope` goes to unless the user picks another.
pub fn default_dir(scope: Scope) -> PathBuf {
    let var = |name: &str, fallback: &str| {
        std::env::var_os(name).map_or_else(|| PathBuf::from(fallback), PathBuf::from)
    };
    match scope {
        Scope::All => var("ProgramFiles", r"C:\Program Files").join("Disk Atlas"),
        Scope::User => var("LOCALAPPDATA", r"C:\Users\Public\AppData\Local")
            .join("Programs")
            .join("Disk Atlas"),
    }
}

fn quote_for_powershell(text: &str) -> String {
    text.replace('\'', "''")
}

/// Runs `exe args` elevated (the UAC prompt) and waits for it. The status carries the child's exit
/// code, or [`ERROR_CANCELLED`] when the prompt was refused.
pub fn run_elevated(exe: &Path, args: &[String]) -> Result<ExitStatus> {
    let list = args
        .iter()
        .map(|arg| format!("\"{arg}\""))
        .collect::<Vec<_>>()
        .join(" ");
    let script = format!(
        "try {{ $p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -PassThru -Wait; exit $p.ExitCode }} catch {{ exit {ERROR_CANCELLED} }}",
        quote_for_powershell(&exe.display().to_string()),
        quote_for_powershell(&list),
    );
    let system =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let powershell = system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    Command::new(powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("starting the elevation prompt")
}

/// The Run value's command for the app at `exe`.
pub fn resident_command(exe: &Path) -> String {
    format!("\"{}\" --background", exe.display())
}

/// Whether a Run value's text is one Disk Atlas wrote under `name`; others are left alone.
fn run_value_is_ours(name: &str, text: &str) -> bool {
    match name {
        RESIDENT_VALUE => text.contains(" --background"),
        AGENT_VALUE => text.contains("--agent"),
        _ => false,
    }
}

fn delete_run_value_if_ours(key: &RegKey, name: &str) {
    if let Ok(text) = key.get_value::<String, _>(name)
        && run_value_is_ours(name, &text)
    {
        key.delete_value(name).ok();
    }
}

/// Starts Disk Atlas at sign-in for this user (`HKEY_CURRENT_USER`, whatever the install scope),
/// and removes the X3 agent's entry.
pub fn set_run_value(exe: &Path) -> Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(RUN)
        .context("writing the sign-in entry")?;
    delete_run_value_if_ours(&key, AGENT_VALUE);
    key.set_value(RESIDENT_VALUE, &resident_command(exe))
        .context("writing the sign-in entry")
}

/// Removes this user's sign-in entries when they are ours.
pub fn clear_run_values() {
    if let Ok(key) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_READ | KEY_SET_VALUE)
    {
        delete_run_value_if_ours(&key, RESIDENT_VALUE);
        delete_run_value_if_ours(&key, AGENT_VALUE);
    }
}

/// Starts `exe` detached and hidden, for the uninstaller's self-deletion and the Launch button.
pub fn spawn_hidden(program: &Path, args: &[&str]) -> Result<()> {
    Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .with_context(|| format!("starting {}", program.display()))
}

/// Deletes `file` a few seconds from now, after this process has exited (a running exe cannot
/// delete itself). `cmd` takes the whole line raw: with `/c`, a line that starts with a quote loses
/// its first and last quote, so paths with spaces survive.
pub fn delete_later(file: &Path) -> Result<()> {
    Command::new("cmd.exe")
        .raw_arg(format!(
            "/d /c \"ping -n 3 127.0.0.1 >nul & del /f /q \"{}\"\"",
            file.display()
        ))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .context("scheduling the cleanup")
}

/// The `Environment` key that holds the `Path` this scope's processes start with.
fn env_key(scope: Scope) -> (RegKey, &'static str) {
    match scope {
        Scope::All => (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
        Scope::User => (RegKey::predef(HKEY_CURRENT_USER), "Environment"),
    }
}

/// `path` with `dir` added at the end, unless an entry already names it (case and a trailing
/// slash do not matter). `None` when nothing changes.
fn path_with(path: &str, dir: &str) -> Option<String> {
    let same = |entry: &str| {
        entry
            .trim()
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(dir)
    };
    if path.split(';').any(same) {
        return None;
    }
    let base = path.trim_end_matches(';');
    Some(if base.is_empty() {
        dir.to_owned()
    } else {
        format!("{base};{dir}")
    })
}

/// `path` without any entry that names `dir`. `None` when nothing was there.
fn path_without(path: &str, dir: &str) -> Option<String> {
    let same = |entry: &str| {
        entry
            .trim()
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(dir)
    };
    if !path.split(';').any(same) {
        return None;
    }
    Some(
        path.split(';')
            .filter(|entry| !same(entry))
            .collect::<Vec<_>>()
            .join(";"),
    )
}

fn write_path(scope: Scope, edit: impl Fn(&str) -> Option<String>) -> Result<()> {
    use winreg::RegValue;
    use winreg::enums::{REG_EXPAND_SZ, REG_SZ};
    let (root, name) = env_key(scope);
    let key = root.open_subkey_with_flags(name, KEY_READ | KEY_SET_VALUE)?;
    let (current, kind) = match key.get_raw_value("Path") {
        Ok(raw) => {
            let text = String::from_utf16_lossy(
                &raw.bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes(*pair))
                    .collect::<Vec<_>>(),
            );
            (text.trim_end_matches('\0').to_owned(), raw.vtype)
        }
        Err(_) => (String::new(), REG_EXPAND_SZ),
    };
    let Some(next) = edit(&current) else {
        return Ok(());
    };
    // The value's own type is kept: an expandable Path stays expandable.
    let kind = if kind == REG_SZ {
        REG_SZ
    } else {
        REG_EXPAND_SZ
    };
    let bytes: Vec<u8> = next
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    key.set_raw_value(
        "Path",
        &RegValue {
            bytes: bytes.into(),
            vtype: kind,
        },
    )?;
    running::announce_environment();
    Ok(())
}

/// Puts the install folder on `Path` (this scope's), so `atlas` works in a new terminal.
pub fn add_to_path(scope: Scope, dir: &Path) -> Result<()> {
    let dir = dir.display().to_string();
    write_path(scope, |path| path_with(path, dir.trim_end_matches('\\')))
}

/// Takes the install folder off `Path` again; no other entry is touched.
pub fn remove_from_path(scope: Scope, dir: &Path) {
    let dir = dir.display().to_string();
    write_path(scope, |path| path_without(path, dir.trim_end_matches('\\'))).ok();
}

/// Asking a running Disk Atlas (in this session) to quit, so its exe can be replaced.
#[allow(unsafe_code)]
pub mod running {
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{CloseHandle, HWND, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, HWND_BROADCAST, HWND_MESSAGE, PostMessageW,
        SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_CLOSE, WM_SETTINGCHANGE,
    };

    /// Tells running programs (Explorer, so the terminals it starts) that the environment
    /// changed. Each window gets at most a second.
    pub fn announce_environment() {
        let name: Vec<u16> = "Environment".encode_utf16().chain(Some(0)).collect();
        let mut result = 0usize;
        // SAFETY: `name` is NUL-terminated and outlives the call; `result` is a valid out
        // pointer; a broadcast with a timeout and `SMTO_ABORTIFHUNG` cannot block on a hung window.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                name.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                1000,
                &mut result,
            );
        }
    }

    /// The app's resident hook window (`crates/app/src/platform/resident.rs` `WINDOW_CLASS`).
    const RESIDENT_CLASS: &str = "DiskAtlasResident";
    /// The message that window quits on (`resident.rs` `RESIDENT_QUIT`, `WM_APP + 3`).
    const RESIDENT_QUIT: u32 = 0x8003;
    /// The X3 shortcut agent's window; it leaves on `WM_CLOSE`.
    const AGENT_CLASS: &str = "DiskAtlasAgent";
    /// At most this many windows per class are asked (one is normal); bounds the search.
    const MAX_WINDOWS: usize = 8;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// The message-only windows of `class`, at most [`MAX_WINDOWS`].
    fn windows_of(class: &str) -> Vec<HWND> {
        let class = wide(class);
        let mut found: Vec<HWND> = Vec::new();
        let mut after: HWND = null_mut();
        while found.len() < MAX_WINDOWS {
            // SAFETY: `class` is a NUL-terminated UTF-16 string that outlives the call; the
            // parent is the message-only pseudo-handle and `after` is null or the handle the
            // previous call returned. A null title matches any title.
            let next = unsafe { FindWindowExW(HWND_MESSAGE, after, class.as_ptr(), null()) };
            if next.is_null() || found.contains(&next) {
                break;
            }
            found.push(next);
            after = next;
        }
        found
    }

    /// Posts the quit to every running Disk Atlas (and X3 agent) and waits up to `wait` for those
    /// processes to end. True when none is left (or none ran).
    pub fn quit_and_wait(wait: Duration) -> bool {
        let mut processes = Vec::new();
        for (class, message) in [(RESIDENT_CLASS, RESIDENT_QUIT), (AGENT_CLASS, WM_CLOSE)] {
            for hwnd in windows_of(class) {
                let mut pid = 0u32;
                // SAFETY: `hwnd` came from `FindWindowExW` just now; a window gone since makes
                // the call fail and leave `pid` at 0. `pid` is a live local.
                unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
                let handle = if pid == 0 {
                    null_mut()
                } else {
                    // SAFETY: synchronize-only access to the pid read above; null (gone, or not
                    // ours to open) is handled below.
                    unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }
                };
                // SAFETY: posting to a stale handle fails harmlessly; the message carries no
                // pointers (wParam and lParam are 0).
                unsafe { PostMessageW(hwnd, message, 0, 0) };
                if !handle.is_null() {
                    processes.push(handle);
                }
            }
        }
        let deadline = Instant::now() + wait;
        let mut all_gone = true;
        for handle in processes {
            let left = deadline.saturating_duration_since(Instant::now());
            let millis = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
            // SAFETY: `handle` is a process handle opened above with `PROCESS_SYNCHRONIZE` and
            // not yet closed.
            if unsafe { WaitForSingleObject(handle, millis) } == WAIT_TIMEOUT {
                all_gone = false;
            }
            // SAFETY: the same handle, closed exactly once.
            unsafe { CloseHandle(handle) };
        }
        all_gone && windows_of(RESIDENT_CLASS).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_edits_add_once_and_remove_only_ours() {
        let p = |text: &str| text.replace('|', "\\");
        let dir = p("C:|Program Files|Disk Atlas");
        assert_eq!(path_with("", &dir).as_deref(), Some(dir.as_str()));
        assert_eq!(
            path_with(&p("C:|a;C:|b;"), &dir),
            Some(p("C:|a;C:|b;C:|Program Files|Disk Atlas"))
        );
        assert_eq!(
            path_with(&p("C:|a;c:|program files|disk atlas|"), &dir),
            None
        );
        assert_eq!(
            path_without(&p("C:|a;C:|Program Files|Disk Atlas;C:|b"), &dir),
            Some(p("C:|a;C:|b"))
        );
        assert_eq!(
            path_without(&p("C:|a;C:|Program Files|Disk Atlas2"), &dir),
            None
        );
    }

    #[test]
    fn only_our_run_values_count_as_ours() {
        let exe = Path::new(r"C:\Program Files\Disk Atlas\disk-atlas.exe");
        assert!(run_value_is_ours(RESIDENT_VALUE, &resident_command(exe)));
        assert!(!run_value_is_ours(RESIDENT_VALUE, r"C:\other\thing.exe"));
        assert!(run_value_is_ours(
            AGENT_VALUE,
            r#""C:\x\disk-atlas.exe" --agent --chord ctrl-shift-d"#
        ));
        assert!(!run_value_is_ours(AGENT_VALUE, r"C:\x\disk-atlas.exe"));
        assert!(!run_value_is_ours("Other", &resident_command(exe)));
    }

    /// By hand, with a Disk Atlas running in this session: it quits within the wait.
    #[test]
    #[ignore = "needs a running Disk Atlas"]
    fn a_running_disk_atlas_quits_on_request() {
        assert!(running::quit_and_wait(std::time::Duration::from_secs(5)));
    }

    #[test]
    fn variables_expand_and_unknown_ones_stay() {
        // SAFETY-free: only reads the environment.
        let windir = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand("%SystemRoot%\\x"), format!("{windir}\\x"));
        assert_eq!(expand("%NoSuchVar_da%\\x"), "%NoSuchVar_da%\\x");
        assert_eq!(expand("100%"), "100%");
    }
}
