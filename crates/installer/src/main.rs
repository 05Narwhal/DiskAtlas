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

//! `disk-atlas-setup.exe`: the Disk Atlas installer and, copied beside the app as `uninstall.exe`,
//! its uninstaller (decision Z7). One exe carries the payload (`payload.rs`).
//!
//! Command line:
//! - none: the installer window. `--theme day|night` forces a palette; `--user`, `--dir`, `--desktop`
//!   `--no-start-menu` and `--no-service` preselect the options.
//! - `--silent [--user] [--dir <folder>] [--desktop] [--no-start-menu] [--no-service]`: install without a window
//!   (for everyone needs an already elevated shell).
//! - `uninstall.exe`: the uninstaller window; `--silent [--delete-data]` removes without a window.
//! - `--worker ...`: the elevated half of a "for everyone" job (internal).
//!
//! Windows only for now; elsewhere the exe says so.

#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(clippy::print_stderr)]

#[cfg(windows)]
mod job;
#[cfg(windows)]
mod lnk;
#[cfg(windows)]
mod payload;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod win;

#[cfg(not(windows))]
fn main() {
    eprintln!("The Disk Atlas installer is for Windows. Other systems install from a package.");
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    cli::run()
}

#[cfg(windows)]
mod cli {
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;

    use crate::job::{self, Event, InstallOptions, Job, Scope};
    use crate::{payload, ui, win};

    fn value<'a>(args: &'a [String], name: &str) -> Option<&'a String> {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|at| args.get(at + 1))
    }

    fn flag(args: &[String], name: &str) -> bool {
        args.iter().any(|arg| arg == name)
    }

    /// Runs a job without a window; true when it finished.
    fn run_plain(job: &Job, exe: &Path) -> bool {
        let mut ok = false;
        job::run(job, exe, &mut |event| match event {
            Event::Done { note } => {
                ok = true;
                // What could not be done, though the job finished.
                if let Some(note) = note {
                    eprintln!("{note}");
                }
            }
            Event::Failed(message) => eprintln!("{message}"),
            Event::Progress { .. } => {}
        });
        ok
    }

    pub fn run() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let Ok(exe) = std::env::current_exe() else {
            return ExitCode::FAILURE;
        };
        let night = value(&args, "--theme").map(|theme| theme != "day");

        if args.first().map(String::as_str) == Some("--worker") {
            return match job::parse_worker_args(&args[1..]) {
                Some((job, progress)) if job::run_worker(&job, &exe, &progress) => {
                    ExitCode::SUCCESS
                }
                _ => ExitCode::FAILURE,
            };
        }

        let has_payload = std::fs::File::open(&exe)
            .ok()
            .and_then(|mut file| payload::locate(&mut file).ok().flatten())
            .is_some();

        // The uninstaller: `uninstall.exe` beside the app, or its temporary copy.
        let stem = exe
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let from = value(&args, "--uninstall-from").map(PathBuf::from);
        if from.is_some() || (stem == "uninstall" && !has_payload) {
            let dir = match from.clone() {
                Some(dir) => dir,
                None => {
                    let Some(dir) = exe.parent() else {
                        return ExitCode::FAILURE;
                    };
                    // Before anything is taken apart: the rest of a silent run cannot ask.
                    if flag(&args, "--silent")
                        && job::installed_scope(dir) == Some(Scope::All)
                        && !win::is_elevated()
                    {
                        eprintln!(
                            "Uninstalling an install for everyone needs an administrator shell."
                        );
                        return ExitCode::from(3);
                    }
                    // Run from a copy in the temp folder, so this file can be deleted too.
                    let copy = std::env::temp_dir()
                        .join(format!("disk-atlas-uninstall-{}.exe", std::process::id()));
                    let mut relaunch =
                        vec!["--uninstall-from".to_owned(), dir.display().to_string()];
                    relaunch.extend(args.iter().cloned());
                    let spawned = std::fs::copy(&exe, &copy).is_ok()
                        && win::spawn_hidden(
                            &copy,
                            &relaunch.iter().map(String::as_str).collect::<Vec<_>>(),
                        )
                        .is_ok();
                    return if spawned {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    };
                }
            };
            let code = if flag(&args, "--silent") {
                let job = Job::Uninstall {
                    dir,
                    keep_data: !flag(&args, "--delete-data"),
                };
                if run_plain(&job, &exe) {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            } else {
                ui::run(
                    ui::Mode::Uninstall { dir },
                    night,
                    InstallOptions::defaults(),
                );
                ExitCode::SUCCESS
            };
            // The copy in the temp folder removes itself once this process has gone.
            if stem.starts_with("disk-atlas-uninstall-") {
                win::delete_later(&exe).ok();
            }
            return code;
        }

        if !has_payload {
            eprintln!("This installer has no payload. Build it with tools/package-windows.ps1.");
            return ExitCode::FAILURE;
        }

        let mut options = InstallOptions::defaults();
        if flag(&args, "--user") {
            options.scope = Scope::User;
            options.dir = win::default_dir(Scope::User);
        }
        if let Some(dir) = value(&args, "--dir") {
            options.dir = PathBuf::from(dir);
        }
        options.desktop = flag(&args, "--desktop");
        options.start_menu = !flag(&args, "--no-start-menu");
        options.service = !flag(&args, "--no-service");

        if flag(&args, "--silent") {
            if options.scope == Scope::All && !win::is_elevated() {
                eprintln!("Installing for everyone needs an administrator shell. Use --user.");
                return ExitCode::from(3);
            }
            let dir = options.dir.clone();
            return if run_plain(&Job::Install(options), &exe) {
                job::start_resident(&dir);
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }

        ui::run(ui::Mode::Install, night, options);
        ExitCode::SUCCESS
    }
}
