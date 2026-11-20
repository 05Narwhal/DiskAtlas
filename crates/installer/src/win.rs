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

//! What the installer asks Windows for, all through safe code: the registry (through `winreg`),
//! the shell's folders (read from the registry, so a redirected Desktop is honoured) and the
//! elevated relaunch (through PowerShell's `Start-Process -Verb RunAs`, which shows the UAC prompt).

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
    Ok(())
}

/// Removes both keys; a key that is not there is not an error.
pub fn unregister(scope: Scope) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_expand_and_unknown_ones_stay() {
        // SAFETY-free: only reads the environment.
        let windir = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand("%SystemRoot%\\x"), format!("{windir}\\x"));
        assert_eq!(expand("%NoSuchVar_da%\\x"), "%NoSuchVar_da%\\x");
        assert_eq!(expand("100%"), "100%");
    }
}
