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

//! The Disk Atlas index service (`disk-atlas-index`): keeps an index of each
//! local NTFS drive from its change journal and serves it to the app on the
//! named pipe `\\.\pipe\DiskAtlasIndex`. Read-only, and each client is told
//! only the names its own account may list. Runs as LocalSystem
//! with a write-restricted token and two privileges.
//!
//! Forms: `install`, `uninstall`, `run` (the service dispatcher) and
//! `console` (the same loop in the foreground, Ctrl+C to stop).

#[cfg(windows)]
mod access;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod logfile;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod state;
#[cfg(windows)]
mod winacl;

use std::process::ExitCode;

#[cfg(not(windows))]
#[allow(clippy::print_stderr)]
fn main() -> ExitCode {
    eprintln!("disk-atlas-index: the index service is Windows only");
    ExitCode::FAILURE
}

#[cfg(windows)]
#[allow(clippy::print_stderr)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["install"] => install::install(false),
        ["install", "--allow-any-path"] => install::install(true),
        ["uninstall"] => install::uninstall(),
        ["run"] => service::run(),
        ["console"] => service::console(),
        _ => Err(
            "usage: disk-atlas-index install [--allow-any-path] | uninstall | run | console"
                .to_owned(),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("disk-atlas-index: {msg}");
            ExitCode::FAILURE
        }
    }
}
