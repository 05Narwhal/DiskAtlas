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

//! `atlas`: the command-line door to Disk Atlas (Y1 V3). It only translates its arguments and
//! starts `disk-atlas` next to it, which hands the request to the running window (a new tab) or
//! opens one. It returns to the prompt at once.
//!
//! ```text
//! atlas [path]                       open a folder (or a file's folder) in a new tab
//! atlas search <text> [--in <path>]  open a search
//! ```

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line tool"
)]

use std::ffi::OsString;
use std::process::{Command, ExitCode};

const HELP: &str = "atlas: open Disk Atlas from the command line

Usage:
  atlas [path]                        Open a folder in a new tab (default: the start folder)
  atlas search <text> [--in <path>]   Search for text, in a folder when --in is given
  atlas --help                        Show this help
  atlas --version                     Show the version";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Print(String),
    /// The arguments for `disk-atlas`.
    Launch(Vec<OsString>),
    Error(String),
}

fn plan(args: &[OsString]) -> Plan {
    let first = args.first().and_then(|arg| arg.to_str());
    match first {
        Some("-h" | "--help" | "help") => Plan::Print(HELP.to_owned()),
        Some("-V" | "--version") => Plan::Print(format!("atlas {}", env!("CARGO_PKG_VERSION"))),
        Some("search") => {
            let mut words: Vec<OsString> = Vec::new();
            let mut folder: Option<OsString> = None;
            let mut rest = args[1..].iter();
            while let Some(arg) = rest.next() {
                if arg == "--in" {
                    match rest.next() {
                        Some(path) => folder = Some(path.clone()),
                        None => return Plan::Error("--in needs a folder".into()),
                    }
                } else {
                    words.push(arg.clone());
                }
            }
            if words.is_empty() {
                return Plan::Error("atlas search needs the text to look for".into());
            }
            let mut text = OsString::new();
            for (at, word) in words.iter().enumerate() {
                if at > 0 {
                    text.push(" ");
                }
                text.push(word);
            }
            let mut out = vec!["--search".into(), text];
            if let Some(folder) = folder {
                out.push("--in".into());
                out.push(folder);
            }
            Plan::Launch(out)
        }
        Some(flag) if flag.starts_with('-') => Plan::Error(format!("unknown option {flag}")),
        _ => {
            let mut out: Vec<OsString> = vec!["--tab".into()];
            out.extend(args.iter().take(1).cloned());
            Plan::Launch(out)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match plan(&args) {
        Plan::Print(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Plan::Error(message) => {
            eprintln!("atlas: {message}\n\n{HELP}");
            ExitCode::from(2)
        }
        Plan::Launch(args) => {
            let name = if cfg!(windows) {
                "disk-atlas.exe"
            } else {
                "disk-atlas"
            };
            let beside = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
                .filter(|path| path.is_file());
            let mut command = Command::new(beside.unwrap_or_else(|| name.into()));
            command.args(args);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // Not tied to this console: the prompt comes back and closing it keeps the app.
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                command.creation_flags(DETACHED_PROCESS);
            }
            match command.spawn() {
                Ok(_) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("atlas: could not start Disk Atlas: {error}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_path_opens_a_tab_and_search_joins_its_words() {
        assert_eq!(plan(&os(&["."])), Plan::Launch(os(&["--tab", "."])));
        assert_eq!(plan(&os(&[])), Plan::Launch(os(&["--tab"])));
        assert_eq!(
            plan(&os(&["search", "big", "file", "--in", "C:\\x"])),
            Plan::Launch(os(&["--search", "big file", "--in", "C:\\x"]))
        );
    }

    #[test]
    fn bad_lines_are_errors_not_launches() {
        assert!(matches!(plan(&os(&["search"])), Plan::Error(_)));
        assert!(matches!(
            plan(&os(&["search", "a", "--in"])),
            Plan::Error(_)
        ));
        assert!(matches!(plan(&os(&["--bogus"])), Plan::Error(_)));
        assert!(matches!(plan(&os(&["--help"])), Plan::Print(_)));
    }
}
