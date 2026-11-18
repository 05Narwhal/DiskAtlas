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

//! Small host launches behind the "More" menu: a terminal in a folder, and hiding an item.
//! No `unsafe`: both go through the system's own commands.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The command and arguments that open a terminal in `dir`, for the first terminal found by
/// `has` (a lookup of program names on the path). Pure, so it is tested without a desktop.
pub fn terminal_command(
    dir: &Path,
    has: &dyn Fn(&str) -> bool,
    env_terminal: Option<&str>,
) -> Option<(String, Vec<String>)> {
    let dir_text = dir.to_string_lossy().into_owned();
    if cfg!(target_os = "windows") {
        if has("wt.exe") {
            return Some(("wt.exe".into(), vec!["-d".into(), dir_text]));
        }
        return Some((
            "powershell.exe".into(),
            vec![
                "-NoExit".into(),
                "-Command".into(),
                // The folder is passed as a parameter, never spliced into the script text.
                "Set-Location -LiteralPath $args[0]".into(),
                dir_text,
            ],
        ));
    }
    if cfg!(target_os = "macos") {
        return Some((
            "open".into(),
            vec!["-a".into(), "Terminal".into(), dir_text],
        ));
    }
    let env_terminal = env_terminal.filter(|name| !name.trim().is_empty());
    if let Some(name) = env_terminal {
        return Some((name.to_owned(), Vec::new()));
    }
    ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"]
        .into_iter()
        .find(|name| has(name))
        .map(|name| (name.to_owned(), Vec::new()))
}

/// True when a program called `name` is in a folder of `PATH`.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|folder| folder.join(name).is_file())
    })
}

/// Opens a terminal in `dir` (a folder). The terminal outlives the app.
pub fn open_terminal(dir: &Path) -> io::Result<()> {
    let env_terminal = std::env::var("TERMINAL").ok();
    let (program, args) = terminal_command(dir, &on_path, env_terminal.as_deref())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No terminal was found."))?;
    let mut command = Command::new(program);
    command.args(args).current_dir(dir);
    #[cfg(windows)]
    if let Some(first) = command.get_program().to_str()
        && first.eq_ignore_ascii_case("powershell.exe")
    {
        use std::os::windows::process::CommandExt;
        // A new console of its own: without it PowerShell would share this process's.
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    command.spawn().map(|_| ())
}

/// The name `path` gets when hidden by the dot convention, `None` when it already starts with a
/// dot or has no name.
#[cfg_attr(windows, allow(dead_code, reason = "Windows hides by attribute"))]
pub fn dotted(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if name.starts_with('.') {
        return None;
    }
    Some(path.with_file_name(format!(".{name}")))
}

/// The name `path` gets when shown again: the leading dot removed. `None` when there is none, or
/// nothing would be left.
#[cfg_attr(windows, allow(dead_code, reason = "Windows hides by attribute"))]
pub fn undotted(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let rest = name.strip_prefix('.').filter(|rest| !rest.is_empty())?;
    Some(path.with_file_name(rest))
}

/// Hides or shows `path`. On Windows the hidden attribute is flipped (`attrib`), and the result
/// says which way it went. Elsewhere the item is renamed with or without a leading dot, which the
/// caller has asked the user about first; the target must not exist.
pub fn toggle_hidden(path: &Path, is_hidden_now: bool) -> io::Result<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let flag = if is_hidden_now { "-h" } else { "+h" };
        let status = Command::new("attrib")
            .arg(flag)
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .status()?;
        if !status.success() {
            return Err(io::Error::other("The hidden mark could not be changed."));
        }
        Ok(!is_hidden_now)
    }
    #[cfg(not(windows))]
    {
        let target = if is_hidden_now {
            undotted(path)
        } else {
            dotted(path)
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "That name cannot change."))?;
        if target.symlink_metadata().is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "An item with that name is already there.",
            ));
        }
        std::fs::rename(path, &target)?;
        Ok(!is_hidden_now)
    }
}

/// Whether `path` is hidden now: the attribute on Windows, a leading dot elsewhere.
pub fn is_hidden(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        path.symlink_metadata()
            .is_ok_and(|meta| meta.file_attributes() & HIDDEN != 0)
    }
    #[cfg(not(windows))]
    {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with('.'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dot_is_added_and_taken_off_once() {
        let path = Path::new("/a/b/notes.txt");
        let hidden = dotted(path).expect("dotted");
        assert_eq!(hidden, Path::new("/a/b/.notes.txt"));
        assert_eq!(dotted(&hidden), None);
        assert_eq!(undotted(&hidden), Some(path.to_path_buf()));
    }

    #[test]
    fn hostile_names_never_panic() {
        assert_eq!(undotted(Path::new("/a/.")), None);
        assert_eq!(undotted(Path::new("/")), None);
        assert_eq!(dotted(Path::new("")), None);
    }

    #[test]
    fn the_terminal_is_chosen_without_a_shell_string() {
        let dir = Path::new("C:/odd \"dir\" & more");
        let none = |_: &str| false;
        let some = terminal_command(dir, &none, Some("my-term"));
        assert!(some.is_some());
        if cfg!(windows) {
            let (program, args) = some.expect("command");
            assert_eq!(program, "powershell.exe");
            // The folder is its own argument, never part of the script.
            assert_eq!(args.last().map(String::as_str), dir.to_str());
        }
        let wt = terminal_command(dir, &|name| name == "wt.exe", None);
        if cfg!(windows) {
            assert_eq!(wt.expect("wt").0, "wt.exe");
        }
    }
}
