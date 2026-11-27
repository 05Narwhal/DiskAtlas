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

//! The Disk Atlas device helper: raw disk access for the app, read-only except for
//! Apple partitions the user enabled writing for (X9 C6).
//!
//! It runs as a demand-start Windows service (`--service`, installed with
//! `--install`), or once per app launch with elevation (`--device-helper`).
//! It runs with high rights, so it is small: listed devices only, and writing
//! only to a range the engine's write guard accepts (one Apple HFS partition,
//! no Windows volume on the disk). Wire format:
//! `provider-protocol.md`.

mod guards;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod service;
mod session;

use std::process::ExitCode;

/// The process exit codes. The app reads them after running `--install` or
/// `--uninstall` elevated, so the numbers are stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Exit {
    /// Done.
    Ok = 0,
    /// Bad command line.
    Usage = 2,
    /// The helper's folder, the executables or a folder above them can be
    /// written by non-administrators; the service refuses to install.
    FolderNotAdminOnly = 3,
    /// `disk-atlas.exe` is not next to the helper.
    AppMissing = 4,
    /// The `--user` SID is not a valid SID.
    BadSid = 5,
    /// The Service Control Manager refused a call.
    ScmFailure = 6,
    /// The form is not available on this platform.
    Unsupported = 7,
    /// The per-launch pipe could not be opened or its server was not the app.
    PipeRefused = 8,
    /// The service dispatcher could not start (run from a console).
    DispatcherFailed = 9,
}

impl From<Exit> for ExitCode {
    fn from(e: Exit) -> Self {
        ExitCode::from(e as u8)
    }
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Service {
        sid: String,
    },
    Install {
        sid: String,
    },
    Uninstall,
    DeviceHelper {
        pipe: Option<String>,
        parent: Option<u32>,
    },
}

/// Strict parsing: the forms below and nothing else; a repeated, unknown or
/// stray argument is an error.
fn parse_args(args: &[&str]) -> Result<Command, ()> {
    let mut mode: Option<&str> = None;
    let (mut user, mut pipe, mut parent) = (None, None, None);
    let mut it = args.iter().copied();
    while let Some(arg) = it.next() {
        match arg {
            "--service" | "--install" | "--uninstall" | "--device-helper" => {
                if mode.replace(arg).is_some() {
                    return Err(());
                }
            }
            "--user" => {
                let v = it.next().ok_or(())?;
                if !guards::plausible_sid(v) || user.replace(v.to_owned()).is_some() {
                    return Err(());
                }
            }
            "--pipe" => {
                let v = it.next().ok_or(())?;
                if pipe.replace(v.to_owned()).is_some() {
                    return Err(());
                }
            }
            "--parent" => {
                let v: u32 = it.next().ok_or(())?.parse().map_err(|_| ())?;
                if parent.replace(v).is_some() {
                    return Err(());
                }
            }
            _ => return Err(()),
        }
    }
    match (mode, user, pipe, parent) {
        (Some("--service"), Some(sid), None, None) => Ok(Command::Service { sid }),
        (Some("--install"), Some(sid), None, None) => Ok(Command::Install { sid }),
        (Some("--uninstall"), None, None, None) => Ok(Command::Uninstall),
        (Some("--device-helper"), None, pipe, parent) => Ok(Command::DeviceHelper { pipe, parent }),
        _ => Err(()),
    }
}

#[allow(clippy::print_stderr)]
fn usage() -> Exit {
    eprintln!(
        "usage: disk-atlas-helper --service --user <SID> | --install --user <SID> | --uninstall | --device-helper [--pipe <name> --parent <pid>]"
    );
    Exit::Usage
}

fn main() -> ExitCode {
    let owned: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(|a| a.into_string())
        .collect()
    {
        Ok(v) => v,
        Err(_) => return usage().into(),
    };
    let borrowed: Vec<&str> = owned.iter().map(String::as_str).collect();
    match parse_args(&borrowed) {
        Ok(cmd) => run(cmd).into(),
        Err(()) => usage().into(),
    }
}

#[cfg(windows)]
fn run(cmd: Command) -> Exit {
    let Ok(exe) = std::env::current_exe() else {
        return Exit::Usage;
    };
    let result = match cmd {
        Command::Service { sid } => match service::run(sid) {
            Ok(()) => Ok(()),
            Err(_) => Err(Exit::DispatcherFailed),
        },
        Command::Install { sid } => install::install(&sid, &exe),
        Command::Uninstall => install::uninstall(),
        Command::DeviceHelper {
            pipe: Some(name),
            parent: Some(parent),
        } => per_launch(&name, parent, &exe),
        Command::DeviceHelper { .. } => Err(Exit::Usage),
    };
    result.err().unwrap_or(Exit::Ok)
}

/// The per-launch form: connect to the app's pipe, check who is on the other
/// end, serve one session.
#[cfg(windows)]
fn per_launch(name: &str, parent: u32, exe: &std::path::Path) -> Result<(), Exit> {
    if !guards::valid_pipe_name(name) {
        return Err(Exit::Usage);
    }
    let app = guards::app_exe_next_to(exe).ok_or(Exit::AppMissing)?;
    let file = pipe::connect_to_host(name, parent, &app).map_err(|_| Exit::PipeRefused)?;
    pipe::serve_file(file);
    Ok(())
}

/// Standard input and output as one duplex stream (the `pkexec` form).
#[cfg(not(windows))]
struct Stdio {
    input: std::io::Stdin,
    output: std::io::Stdout,
}

#[cfg(not(windows))]
impl std::io::Read for Stdio {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.input.read(buf)
    }
}

#[cfg(not(windows))]
impl std::io::Write for Stdio {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.output.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.output.flush()
    }
}

#[cfg(not(windows))]
fn run(cmd: Command) -> Exit {
    match cmd {
        Command::DeviceHelper {
            pipe: None,
            parent: None,
        } => {
            let mut stdio = Stdio {
                input: std::io::stdin(),
                output: std::io::stdout(),
            };
            // A protocol error ends the session; there is nobody to tell.
            let _ = session::serve(&mut stdio, &session::SystemDevices, &|| {});
            Exit::Ok
        }
        Command::DeviceHelper { .. } => Exit::Usage,
        _ => Exit::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_parsed_strictly() {
        let sid = "S-1-5-21-1-2-3-1001";
        assert_eq!(
            parse_args(&["--service", "--user", sid]),
            Ok(Command::Service { sid: sid.into() })
        );
        assert_eq!(
            parse_args(&["--user", sid, "--install"]),
            Ok(Command::Install { sid: sid.into() })
        );
        assert_eq!(parse_args(&["--uninstall"]), Ok(Command::Uninstall));
        assert_eq!(
            parse_args(&["--device-helper", "--pipe", "p", "--parent", "12"]),
            Ok(Command::DeviceHelper {
                pipe: Some("p".into()),
                parent: Some(12)
            })
        );
        assert_eq!(
            parse_args(&["--device-helper"]),
            Ok(Command::DeviceHelper {
                pipe: None,
                parent: None
            })
        );
        for bad in [
            &[][..],
            &["--service"],
            &["--service", "--user"],
            &["--service", "--user", "x"],
            &["--service", "--user", sid, "--user", sid],
            &["--service", "--install", "--user", sid],
            &["--uninstall", "--user", sid],
            &["--install", "--user", sid, "extra"],
            &["--device-helper", "--parent", "-1"],
            &["--service", "--user", sid, "--pipe", "p"],
        ] {
            assert!(parse_args(bad).is_err(), "{bad:?}");
        }
    }
}
