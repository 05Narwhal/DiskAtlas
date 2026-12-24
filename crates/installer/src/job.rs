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

//! The two jobs, install and uninstall, and how they run.
//!
//! A job runs in the setup process itself, or, when it needs administrator rights ("For everyone")
//! and the process has none, in a second copy of the exe started through the UAC prompt
//! (`--worker`). The window never runs elevated. The worker reports through a progress file the
//! window reads; both ways produce the same [`Event`]s.
//!
//! The install writes `install-manifest.txt` into the folder: the scope, every file and every
//! shortcut it made. The uninstaller removes exactly those, never "the folder", so a wrong
//! registry value cannot make it delete something else.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

use crate::lnk::{self, Shortcut};
use crate::payload::{self, Payload};
use crate::win;

/// The file in the install folder that lists what was installed.
pub const MANIFEST: &str = "install-manifest.txt";
/// The version of the program being installed (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Who the install is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every user: Program Files, the shared Start menu, administrator rights.
    All,
    /// The current user: no administrator rights.
    User,
}

impl Scope {
    fn word(self) -> &'static str {
        match self {
            Scope::All => "all",
            Scope::User => "user",
        }
    }

    fn parse(word: &str) -> Option<Scope> {
        match word {
            "all" => Some(Scope::All),
            "user" => Some(Scope::User),
            _ => None,
        }
    }
}

/// What the Options screen decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    pub scope: Scope,
    pub dir: PathBuf,
    pub start_menu: bool,
    pub desktop: bool,
    /// The Disk Atlas index service (Z3). Only takes effect for [`Scope::All`]; see [`Self::wants_service`].
    pub service: bool,
}

impl InstallOptions {
    /// Whether the service is installed: the box is ticked and the scope is "For everyone".
    pub fn wants_service(&self) -> bool {
        self.service && self.scope == Scope::All
    }

    /// The defaults of the Welcome screen: for everyone, a Start menu entry, no desktop icon.
    pub fn defaults() -> InstallOptions {
        InstallOptions {
            scope: Scope::All,
            dir: win::default_dir(Scope::All),
            start_menu: true,
            desktop: false,
            service: true,
        }
    }
}

/// Something to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Install(InstallOptions),
    Uninstall { dir: PathBuf, keep_data: bool },
}

/// What a running job says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Progress { done: u64, total: u64, file: String },
    Done { note: Option<String> },
    Failed(String),
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

impl Event {
    fn to_line(&self) -> String {
        match self {
            Event::Progress { done, total, file } => format!("P\t{done}\t{total}\t{}", clean(file)),
            Event::Done { note } => format!("D\t{}", clean(note.as_deref().unwrap_or(""))),
            Event::Failed(message) => format!("F\t{}", clean(message)),
        }
    }

    fn from_line(line: &str) -> Option<Event> {
        let mut parts = line.splitn(4, '\t');
        match parts.next()? {
            "P" => Some(Event::Progress {
                done: parts.next()?.parse().ok()?,
                total: parts.next()?.parse().ok()?,
                file: parts.next()?.to_owned(),
            }),
            "D" => {
                let note = parts.next().unwrap_or("");
                Some(Event::Done {
                    note: (!note.is_empty()).then(|| note.to_owned()),
                })
            }
            "F" => Some(Event::Failed(parts.next()?.to_owned())),
            _ => None,
        }
    }
}

/// The command line of a worker process for `job`, reporting to `progress`.
pub fn worker_args(job: &Job, progress: &Path) -> Vec<String> {
    let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
    let mut args = vec!["--worker".to_owned()];
    match job {
        Job::Install(o) => args.extend([
            "install".to_owned(),
            "--scope".to_owned(),
            o.scope.word().to_owned(),
            "--dir".to_owned(),
            o.dir.display().to_string(),
            "--start-menu".to_owned(),
            flag(o.start_menu),
            "--desktop".to_owned(),
            flag(o.desktop),
            "--service".to_owned(),
            flag(o.wants_service()),
        ]),
        Job::Uninstall { dir, keep_data } => args.extend([
            "uninstall".to_owned(),
            "--dir".to_owned(),
            dir.display().to_string(),
            "--keep".to_owned(),
            flag(*keep_data),
        ]),
    }
    args.extend(["--progress".to_owned(), progress.display().to_string()]);
    args
}

/// Reads what [`worker_args`] wrote (the arguments after `--worker`).
pub fn parse_worker_args(args: &[String]) -> Option<(Job, PathBuf)> {
    let kind = args.first()?;
    let value = |name: &str| {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|at| args.get(at + 1))
    };
    let progress = PathBuf::from(value("--progress")?);
    let dir = PathBuf::from(value("--dir")?);
    let job = match kind.as_str() {
        "install" => Job::Install(InstallOptions {
            scope: Scope::parse(value("--scope")?)?,
            dir,
            start_menu: value("--start-menu")? == "1",
            desktop: value("--desktop")? == "1",
            service: value("--service").is_some_and(|v| v == "1"),
        }),
        "uninstall" => Job::Uninstall {
            dir,
            keep_data: value("--keep")? == "1",
        },
        _ => return None,
    };
    Some((job, progress))
}

/// The manifest, read back.
#[derive(Debug, Default, PartialEq, Eq)]
struct Manifest {
    scope: Option<Scope>,
    files: Vec<PathBuf>,
    shortcuts: Vec<PathBuf>,
    /// The index service was registered by this install.
    service: bool,
}

impl Manifest {
    fn render(&self) -> String {
        let mut text = format!("disk-atlas-install 1\nversion={VERSION}\n");
        if let Some(scope) = self.scope {
            text.push_str(&format!("scope={}\n", scope.word()));
        }
        if self.service {
            text.push_str("service=1\n");
        }
        for file in &self.files {
            text.push_str(&format!("file={}\n", file.display()));
        }
        for link in &self.shortcuts {
            text.push_str(&format!("shortcut={}\n", link.display()));
        }
        text
    }

    fn parse(text: &str) -> Result<Manifest> {
        let mut lines = text.lines();
        if lines.next() != Some("disk-atlas-install 1") {
            bail!("this folder was not installed by the Disk Atlas installer");
        }
        let mut manifest = Manifest::default();
        for line in lines {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "scope" => manifest.scope = Scope::parse(value),
                "service" => manifest.service = value == "1",
                "file" => {
                    let path = PathBuf::from(value);
                    // Only plain relative paths: nothing the uninstaller deletes may leave the folder.
                    let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
                    if !plain || value.is_empty() {
                        bail!("the install list holds a path outside the folder: {value}");
                    }
                    manifest.files.push(path);
                }
                "shortcut" => manifest.shortcuts.push(PathBuf::from(value)),
                _ => {}
            }
        }
        Ok(manifest)
    }

    fn read(dir: &Path) -> Result<Manifest> {
        let text = fs::read_to_string(dir.join(MANIFEST))
            .with_context(|| format!("{} has no install list", dir.display()))?;
        Manifest::parse(&text)
    }
}

/// The scope an uninstall of `dir` belongs to.
pub fn installed_scope(dir: &Path) -> Option<Scope> {
    Manifest::read(dir).ok().and_then(|m| m.scope)
}

/// Turns an error into a sentence a person can act on.
fn friendly(error: &anyhow::Error) -> String {
    let io_error = error.chain().find_map(|c| c.downcast_ref::<io::Error>());
    match io_error {
        Some(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {
            "Disk Atlas is still running. Close it and try again.".to_owned()
        }
        Some(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            "Windows did not allow writing there. Pick another folder, or choose \"For everyone\"."
                .to_owned()
        }
        _ => format!("{error:#}"),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Removes a file; a file that is not there counts as removed.
fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The index service's program, a payload file next to the app.
pub const SERVICE_EXE: &str = "disk-atlas-index.exe";
/// How long one `install` or `uninstall` of the service may take before it is given up on.
const SERVICE_WAIT: Duration = Duration::from_secs(30);
/// How long the firewall step may take: PowerShell as SYSTEM on a busy computer is slow to start.
const FIREWALL_WAIT: Duration = Duration::from_secs(120);

/// What the install does about the service, decided from plain facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ServicePlan {
    /// Remove the registered service first (an upgrade: it holds its exe open).
    uninstall_first: bool,
    /// Register it after the files are in place.
    install: bool,
}

fn service_plan(o: &InstallOptions, in_payload: bool, registered_before: bool) -> ServicePlan {
    ServicePlan {
        uninstall_first: registered_before,
        install: o.wants_service() && in_payload,
    }
}

/// Runs `<dir>\disk-atlas-index.exe <verb>` with a bounded wait. The error is a short sentence.
fn run_service_exe(exe: &Path, verb: &str) -> Result<(), String> {
    let mut command = std::process::Command::new(exe);
    command.arg(verb);
    run_bounded(command, SERVICE_WAIT)
}

/// Runs a prepared command without a window and waits at most `wait`.
fn run_bounded(mut command: std::process::Command, wait: Duration) -> Result<(), String> {
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start it: {e}"))?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => {
                let mut text = String::new();
                if let Some(mut err) = child.stderr.take() {
                    io::Read::read_to_string(&mut err, &mut text).ok();
                }
                let text = clean(text.trim());
                return Err(if text.is_empty() {
                    "it reported a failure".to_owned()
                } else {
                    text
                });
            }
            Ok(None) if start.elapsed() < wait => {
                thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => {
                child.kill().ok();
                child.wait().ok();
                return Err("it did not finish in time".to_owned());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// The Windows Firewall rule for Hop (device-to-device transfer): inbound UDP for this program on Private and
/// Domain networks only, the same rule `tools\y5\hop-firewall.ps1` makes (group "Disk Atlas Hop"). Per program
/// because the QUIC port is chosen by the system and mDNS needs 5353. Needs an elevated process, so it is made
/// only by an all-users install; a just-me install leaves it to Windows' own first-listen prompt.
const FIREWALL_GROUP: &str = "Disk Atlas Hop";

/// PowerShell text that removes this program's Hop rules and, for an add, makes the one rule. It uses the
/// firewall's COM object: the `NetSecurity` cmdlets did not finish within half a minute when setup ran as
/// SYSTEM beside the starting index service. The program path travels in an environment variable, never
/// inside the text, so no path can change what runs.
fn firewall_script(add: bool) -> String {
    // `Remove` goes by name alone, so a rule gets a name of its own first.
    let remove = format!(
        "$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue';$p=$env:DISK_ATLAS_HOP_PROGRAM;\
         $fw=New-Object -ComObject HNetCfg.FwPolicy2;\
         foreach($r in @($fw.Rules|Where-Object{{$_.Grouping -eq '{FIREWALL_GROUP}' -and $_.ApplicationName -ieq $p}}))\
         {{$r.Name='{FIREWALL_GROUP} '+[guid]::NewGuid();$fw.Rules.Remove($r.Name)}};"
    );
    if !add {
        return remove;
    }
    // Protocol 17 is UDP, direction 1 inbound, action 1 allow, profiles 3 Domain and Private.
    format!(
        "{remove}$r=New-Object -ComObject HNetCfg.FWRule;$r.Name='{FIREWALL_GROUP}';$r.Grouping='{FIREWALL_GROUP}';\
         $r.ApplicationName=$p;$r.Protocol=17;$r.Direction=1;$r.Action=1;$r.Profiles=3;$r.Enabled=$true;\
         $r.Description='Lets Disk Atlas receive files from devices you paired with (Hop) and answer device discovery on private networks.';\
         $fw.Rules.Add($r)"
    )
}

/// Adds (or removes) the Hop firewall rule for `program`. The error is a short sentence.
fn run_firewall(program: &Path, add: bool) -> Result<(), String> {
    let mut command = std::process::Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
        ])
        .arg(firewall_script(add))
        .env("DISK_ATLAS_HOP_PROGRAM", program);
    run_bounded(command, FIREWALL_WAIT)
}

type ServiceRunner<'a> = &'a dyn Fn(&Path, &str) -> Result<(), String>;

/// How long a running Disk Atlas gets to quit before its files are replaced or removed.
const QUIT_WAIT: Duration = Duration::from_secs(5);

/// Whether the app's settings text turns the resident process off (`general.resident = false`).
/// Anything else (no file, no line, an unreadable value) keeps the default, on.
fn resident_off_in(settings: &str) -> bool {
    settings.lines().any(|line| {
        line.split_once('=').is_some_and(|(key, value)| {
            key.trim() == "general.resident"
                && matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "false" | "off" | "no" | "0"
                )
        })
    })
}

/// Whether this user keeps Disk Atlas running from sign-in (the app's Settings › General toggle).
fn resident_wanted() -> bool {
    let off = std::env::var_os("APPDATA")
        .filter(|base| !base.is_empty())
        .and_then(|base| {
            fs::read_to_string(PathBuf::from(base).join("DiskAtlas").join("settings")).ok()
        })
        .is_some_and(|text| resident_off_in(&text));
    !off
}

/// After a finished install, from the user's own (not elevated) process: starts the resident
/// process so Win+E and the global shortcut work without signing out. Opens no window. An
/// elevated installer starts nothing (the app would run elevated); the Run value starts it at the
/// next sign-in.
pub fn start_resident(dir: &Path) {
    if resident_wanted() && !win::is_elevated() {
        win::spawn_hidden(&dir.join("disk-atlas.exe"), &["--background"]).ok();
    }
}

fn install(o: &InstallOptions, exe: &Path, emit: &mut dyn FnMut(Event)) -> Result<Option<String>> {
    // A running app holds its exe open; ask it to quit first. If it does not, the copy fails
    // with the "still running" message as before.
    emit(Event::Progress {
        done: 0,
        total: 1,
        file: "Closing Disk Atlas".to_owned(),
    });
    win::running::quit_and_wait(QUIT_WAIT);
    let note = install_with(o, exe, emit, &run_service_exe)?;
    let mut notes: Vec<String> = note.into_iter().collect();
    if o.scope == Scope::All && win::is_elevated() {
        emit(Event::Progress {
            done: 0,
            total: 1,
            file: "Allowing Hop through the firewall".to_owned(),
        });
        if let Err(why) = run_firewall(&o.dir.join("disk-atlas.exe"), true) {
            notes.push(format!(
                "The firewall rule for Hop could not be made ({why}); Windows will ask the first time Disk Atlas listens."
            ));
        }
    }
    if resident_wanted() {
        if win::set_run_value(&o.dir.join("disk-atlas.exe")).is_err() {
            notes.push("Disk Atlas could not be set to start when you sign in; turn it on in Settings › General.".to_owned());
        }
    } else {
        win::clear_run_values();
    }
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

fn install_with(
    o: &InstallOptions,
    exe: &Path,
    emit: &mut dyn FnMut(Event),
    service: ServiceRunner<'_>,
) -> Result<Option<String>> {
    let mut payload = Payload::open(exe)?;
    fs::create_dir_all(&o.dir).with_context(|| format!("creating {}", o.dir.display()))?;
    let old = Manifest::read(&o.dir).unwrap_or_default();
    let entries = payload.entries.clone();
    let program_len = payload.layout.exe_len;
    let total = payload.total.saturating_add(program_len);
    let mut done: u64 = 0;
    let mut created: Vec<PathBuf> = Vec::new();
    let mut manifest = Manifest {
        scope: Some(o.scope),
        ..Manifest::default()
    };
    let mut notes: Vec<String> = Vec::new();
    let in_payload = entries.iter().any(|e| e.path == Path::new(SERVICE_EXE));
    let plan = service_plan(o, in_payload, old.service);

    let result = (|| -> Result<()> {
        let service_exe = o.dir.join(SERVICE_EXE);
        if plan.uninstall_first && service_exe.is_file() {
            // The running service holds its exe open: stop and remove it before overwriting.
            emit(Event::Progress {
                done: 0,
                total,
                file: "Stopping the index service".to_owned(),
            });
            if let Err(why) = service(&service_exe, "uninstall") {
                notes.push(format!(
                    "The old index service could not be stopped ({why})."
                ));
            }
        }
        for entry in &entries {
            emit(Event::Progress {
                done,
                total,
                file: file_name(&entry.path),
            });
            let target = o.dir.join(&entry.path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let existed = target.exists();
            let mut temp_name = target.as_os_str().to_owned();
            temp_name.push(".da-new");
            let temp = PathBuf::from(temp_name);
            let written = File::create(&temp)
                .map_err(anyhow::Error::from)
                .and_then(|mut out| {
                    payload.copy_entry(entry, &mut out)?;
                    out.flush()?;
                    Ok(())
                })
                .and_then(|()| fs::rename(&temp, &target).map_err(anyhow::Error::from));
            if let Err(e) = written {
                remove_file(&temp).ok();
                return Err(e.context(format!("writing {}", entry.path.display())));
            }
            if !existed {
                created.push(target);
            }
            manifest.files.push(entry.path.clone());
            done = done.saturating_add(entry.size);
        }
        emit(Event::Progress {
            done,
            total,
            file: "uninstall.exe".to_owned(),
        });
        let uninstaller = o.dir.join("uninstall.exe");
        if !uninstaller.exists() {
            created.push(uninstaller.clone());
        }
        payload::copy_program(exe, &uninstaller).context("writing uninstall.exe")?;
        manifest.files.push(PathBuf::from("uninstall.exe"));

        let target = o.dir.join("disk-atlas.exe");
        let links = [
            (o.start_menu, false, "Start menu"),
            (o.desktop, true, "Desktop"),
        ];
        for (wanted, desktop, place) in links {
            if !wanted {
                continue;
            }
            let Some(folder) = win::shell_folder(o.scope, desktop) else {
                notes.push(format!("The {place} shortcut could not be made."));
                continue;
            };
            let link = folder.join("Disk Atlas.lnk");
            let bytes = lnk::encode(&Shortcut {
                target: &target,
                working_dir: &o.dir,
                description: "Disk Atlas",
                icon: &target,
            });
            match fs::write(&link, bytes) {
                Ok(()) => manifest.shortcuts.push(link),
                Err(_) => notes.push(format!("The {place} shortcut could not be made.")),
            }
        }
        if plan.install {
            emit(Event::Progress {
                done,
                total,
                file: "Starting the index service".to_owned(),
            });
            match service(&o.dir.join(SERVICE_EXE), "install") {
                Ok(()) => manifest.service = true,
                Err(why) => notes.push(format!(
                    "The index service could not be set up ({why}). Disk Atlas works without it; search on NTFS drives will be slower."
                )),
            }
        }
        // Files an older version had and this one does not.
        let keep: HashSet<&PathBuf> = manifest.files.iter().collect();
        for stale in old.files.iter().filter(|f| !keep.contains(f)) {
            remove_file(&o.dir.join(stale)).ok();
        }
        fs::write(o.dir.join(MANIFEST), manifest.render()).context("writing the install list")?;
        win::register(
            o.scope,
            &win::Registration {
                version: VERSION,
                dir: &o.dir,
                size_kb: u32::try_from(total / 1024).unwrap_or(u32::MAX),
            },
        )?;
        Ok(())
    })();

    if let Err(error) = result {
        // A service registered for a program that is about to be deleted would be left
        // broken. After an upgrade the program stays, and so does its service.
        let service_exe = o.dir.join(SERVICE_EXE);
        if manifest.service && created.contains(&service_exe) {
            service(&service_exe, "uninstall").ok();
        }
        for path in created {
            remove_file(&path).ok();
        }
        for link in &manifest.shortcuts {
            remove_file(link).ok();
        }
        return Err(error);
    }
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

fn data_dirs() -> Vec<PathBuf> {
    ["APPDATA", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .filter(|value| !value.is_empty())
        .map(|base| PathBuf::from(base).join("DiskAtlas"))
        .collect()
}

fn uninstall(dir: &Path, keep_data: bool, emit: &mut dyn FnMut(Event)) -> Result<Option<String>> {
    emit(Event::Progress {
        done: 0,
        total: 1,
        file: "Closing Disk Atlas".to_owned(),
    });
    win::running::quit_and_wait(QUIT_WAIT);
    win::clear_run_values();
    // The folder handler and AutoPlay go back to what they were, while the program is still here
    // to do it: it holds the record of what was there before (Y5 S4).
    let app = dir.join("disk-atlas.exe");
    let integrations = app
        .is_file()
        .then(|| run_service_exe(&app, "--undo-integrations"))
        .and_then(Result::err);
    let note = uninstall_with(dir, keep_data, emit, &run_service_exe)?;
    // The rule is only ever made by an elevated install; an elevated uninstall removes it, a plain one
    // cannot. After the service has stopped: beside it reading the drives this took too long.
    let firewall = win::is_elevated()
        .then(|| {
            emit(Event::Progress {
                done: 1,
                total: 1,
                file: "Removing the Hop firewall rule".to_owned(),
            });
            run_firewall(&dir.join("disk-atlas.exe"), false)
        })
        .and_then(Result::err);
    let mut notes: Vec<String> = note.into_iter().collect();
    if let Some(why) = integrations {
        notes.push(format!(
            "Windows' folder and AutoPlay settings could not be put back ({why})."
        ));
    }
    if let Some(why) = firewall {
        notes.push(format!(
            "The Hop firewall rule could not be removed ({why})."
        ));
    }
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

fn uninstall_with(
    dir: &Path,
    keep_data: bool,
    emit: &mut dyn FnMut(Event),
    service: ServiceRunner<'_>,
) -> Result<Option<String>> {
    let manifest = Manifest::read(dir)?;
    let scope = manifest.scope.unwrap_or(Scope::User);
    let mut notes: Vec<String> = Vec::new();

    // The service goes first: it holds its exe open, and a failure must not stop the uninstall.
    // A "just me" install carries the program too, but the registered service is not its own.
    let service_exe = dir.join(SERVICE_EXE);
    if service_exe.is_file() && (manifest.service || scope == Scope::All) {
        emit(Event::Progress {
            done: 0,
            total: manifest.files.len() as u64,
            file: "Stopping the index service".to_owned(),
        });
        if let Err(why) = service(&service_exe, "uninstall") {
            notes.push(format!(
                "The index service could not be removed ({why}); run the uninstaller as administrator to remove it."
            ));
        }
    }

    let helper = dir.join("disk-atlas-helper.exe");
    if helper.is_file() {
        // The device helper service is registered by the app, elevated; the helper removes it.
        let removed = std::process::Command::new(&helper)
            .arg("--uninstall")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !removed {
            notes.push(
                "The disk helper service could not be removed; run the uninstaller as administrator to remove it."
                    .to_owned(),
            );
        }
    }

    let total = manifest.files.len() as u64;
    for (index, file) in manifest.files.iter().enumerate() {
        emit(Event::Progress {
            done: index as u64,
            total,
            file: file_name(file),
        });
        remove_file(&dir.join(file)).with_context(|| format!("removing {}", file.display()))?;
    }
    for link in &manifest.shortcuts {
        remove_file(link).ok();
    }
    win::unregister(scope, dir);
    if !keep_data {
        for data in data_dirs() {
            fs::remove_dir_all(&data).ok();
        }
    }
    // Empty folders, deepest first, then the list and the folder itself.
    let mut folders: Vec<PathBuf> = manifest
        .files
        .iter()
        .flat_map(|f| {
            f.ancestors()
                .skip(1)
                .map(Path::to_path_buf)
                .collect::<Vec<_>>()
        })
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    folders.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    folders.dedup();
    for folder in folders {
        fs::remove_dir(dir.join(folder)).ok();
    }
    remove_file(&dir.join(MANIFEST)).ok();
    fs::remove_dir(dir).ok();
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

/// Runs `job` here, in this process, reporting through `emit`.
pub fn run(job: &Job, exe: &Path, emit: &mut dyn FnMut(Event)) {
    let result = match job {
        Job::Install(options) => install(options, exe, emit),
        Job::Uninstall { dir, keep_data } => uninstall(dir, *keep_data, emit),
    };
    emit(match result {
        Ok(note) => Event::Done { note },
        Err(error) => Event::Failed(friendly(&error)),
    });
}

/// The worker process: runs `job` and writes every event to `progress`.
pub fn run_worker(job: &Job, exe: &Path, progress: &Path) -> bool {
    let Ok(mut file) = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(progress)
    else {
        return false;
    };
    let mut ok = false;
    run(job, exe, &mut |event| {
        ok = matches!(event, Event::Done { .. });
        writeln!(file, "{}", event.to_line()).ok();
        file.flush().ok();
    });
    ok
}

fn needs_elevation(job: &Job) -> bool {
    let scope = match job {
        Job::Install(options) => Some(options.scope),
        Job::Uninstall { dir, .. } => installed_scope(dir),
    };
    scope == Some(Scope::All) && !win::is_elevated()
}

/// Starts `job` on its own thread (through the UAC prompt when it needs rights) and returns the
/// stream of its events. The last event is `Done` or `Failed`.
pub fn start(job: Job, exe: PathBuf) -> Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if needs_elevation(&job) {
            run_elevated(&job, &exe, &tx);
        } else {
            run(&job, &exe, &mut |event| {
                tx.send(event).ok();
            });
        }
    });
    rx
}

fn run_elevated(job: &Job, exe: &Path, tx: &Sender<Event>) {
    let progress =
        std::env::temp_dir().join(format!("disk-atlas-setup-{}.log", std::process::id()));
    fs::write(&progress, "").ok();
    let args = worker_args(job, &progress);
    let worker = {
        let exe = exe.to_path_buf();
        thread::spawn(move || win::run_elevated(&exe, &args))
    };
    let mut seen = 0usize;
    let mut finished = false;
    let mut drain = |finished: &mut bool| {
        let text = fs::read_to_string(&progress).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        for line in lines.iter().skip(seen) {
            if let Some(event) = Event::from_line(line) {
                *finished |= !matches!(event, Event::Progress { .. });
                tx.send(event).ok();
            }
        }
        seen = lines.len();
    };
    while !worker.is_finished() {
        drain(&mut finished);
        thread::sleep(Duration::from_millis(80));
    }
    let status = worker
        .join()
        .map_err(|_| anyhow!("the elevated installer crashed"))
        .and_then(|r| r);
    drain(&mut finished);
    if !finished {
        let cancelled = status
            .as_ref()
            .is_ok_and(|s| s.code() == Some(win::ERROR_CANCELLED));
        tx.send(Event::Failed(if cancelled {
            "Administrator permission was not given, so nothing was installed.".to_owned()
        } else {
            "The installer stopped before it finished.".to_owned()
        }))
        .ok();
    }
    fs::remove_file(&progress).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_round_trips_and_refuses_paths_that_leave_the_folder() {
        let manifest = Manifest {
            scope: Some(Scope::All),
            files: vec![
                PathBuf::from("disk-atlas.exe"),
                PathBuf::from(r"licenses\ffmpeg.txt"),
            ],
            shortcuts: vec![PathBuf::from(r"C:\x\Disk Atlas.lnk")],
            service: true,
        };
        assert_eq!(Manifest::parse(&manifest.render()).unwrap(), manifest);
        for bad in [
            "file=..\\evil.dll",
            "file=C:\\Windows\\x.dll",
            "file=\\\\srv\\share\\x",
            "file=",
        ] {
            let text = format!("disk-atlas-install 1\n{bad}\n");
            assert!(Manifest::parse(&text).is_err(), "{bad}");
        }
        assert!(Manifest::parse("something else\nfile=a\n").is_err());
    }

    #[test]
    fn worker_arguments_and_events_survive_the_trip() {
        let job = Job::Install(InstallOptions {
            scope: Scope::User,
            dir: PathBuf::from(r"C:\Users\O'Brien\Apps\Disk Atlas"),
            start_menu: true,
            desktop: false,
            service: false,
        });
        let args = worker_args(&job, Path::new(r"C:\t\p.log"));
        let (back, progress) = parse_worker_args(&args[1..]).unwrap();
        assert_eq!(back, job);
        assert_eq!(progress, Path::new(r"C:\t\p.log"));
        let event = Event::Progress {
            done: 5,
            total: 9,
            file: "a b.dll".to_owned(),
        };
        assert_eq!(Event::from_line(&event.to_line()), Some(event));
        let failed = Event::Failed("two\nlines".to_owned());
        assert_eq!(
            Event::from_line(&failed.to_line()),
            Some(Event::Failed("two lines".to_owned()))
        );
    }

    fn options(scope: Scope, service: bool) -> InstallOptions {
        InstallOptions {
            scope,
            dir: PathBuf::from(r"C:\x"),
            start_menu: true,
            desktop: false,
            service,
        }
    }

    #[test]
    fn service_is_off_for_just_me_and_planned_only_with_everything_present() {
        let me = options(Scope::User, true);
        assert!(!me.wants_service());
        let args = worker_args(&Job::Install(me.clone()), Path::new("p"));
        let (Job::Install(back), _) = parse_worker_args(&args[1..]).unwrap() else {
            panic!("not an install");
        };
        assert!(!back.service);

        let all = options(Scope::All, true);
        assert!(service_plan(&all, true, false).install);
        assert!(!service_plan(&all, false, false).install);
        assert!(!service_plan(&options(Scope::All, false), true, false).install);
        assert!(!service_plan(&me, true, false).install);
        // An upgrade removes the registered service first, even when the new one is declined.
        assert!(service_plan(&options(Scope::All, false), true, true).uninstall_first);
    }

    #[test]
    fn firewall_script_keeps_the_path_out_of_the_text_and_matches_the_ps1_rule() {
        let add = firewall_script(true);
        let remove = firewall_script(false);
        assert!(
            add.starts_with(&remove),
            "an add replaces an older rule first"
        );
        assert!(!remove.contains("FWRule"));
        for needle in [
            "Protocol=17",
            "Direction=1",
            "Action=1",
            "Profiles=3",
            "ApplicationName=$p",
            "Grouping='Disk Atlas Hop'",
        ] {
            assert!(add.contains(needle), "{needle}");
        }
        assert!(
            !add.contains(r"C:\"),
            "the program path is an environment variable"
        );
    }

    /// Number of Hop rules for `program`, asked of PowerShell itself (not through the code under test).
    #[cfg(windows)]
    fn hop_rules_for(program: &Path) -> usize {
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-Command"])
            .arg(format!(
                "@(Get-NetFirewallRule -Group '{FIREWALL_GROUP}' -ErrorAction SilentlyContinue|Where-Object{{(Get-NetFirewallApplicationFilter -AssociatedNetFirewallRule $_).Program -ieq $env:P}}).Count"
            ))
            .env("P", program)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    /// Needs an elevated shell and touches the real firewall (for a program path that does not exist), so it
    /// is run by hand through the admin runner: `cargo test -p disk-atlas-installer -- --ignored firewall`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs an elevated shell; changes the Windows Firewall"]
    fn firewall_rule_is_made_once_and_removed() {
        let program = PathBuf::from(r"X:\disk-atlas-testing\y5-h\fake-install\disk-atlas.exe");
        assert!(win::is_elevated(), "run this elevated");
        run_firewall(&program, true).unwrap();
        run_firewall(&program, true).unwrap();
        assert_eq!(
            hop_rules_for(&program),
            1,
            "an add replaces, never duplicates"
        );
        run_firewall(&program, false).unwrap();
        assert_eq!(hop_rules_for(&program), 0);
        run_firewall(&program, false).unwrap();
    }

    #[test]
    fn only_an_explicit_off_stops_the_resident_process() {
        assert!(!resident_off_in(""));
        assert!(!resident_off_in("general.resident = true\ntheme = night"));
        assert!(resident_off_in(
            "theme = day\n  general.resident =  false  "
        ));
        assert!(!resident_off_in("# general.resident = false"));
        assert!(!resident_off_in("general.residential = false"));
    }

    #[test]
    fn uninstall_stops_the_service_before_removing_files() {
        let dir = std::env::temp_dir().join(format!("da-svc-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(SERVICE_EXE), b"x").unwrap();
        let manifest = Manifest {
            scope: Some(Scope::All),
            files: vec![PathBuf::from(SERVICE_EXE)],
            shortcuts: vec![],
            service: true,
        };
        fs::write(dir.join(MANIFEST), manifest.render()).unwrap();
        let seen = std::cell::RefCell::new(Vec::new());
        let note = uninstall_with(&dir, true, &mut |_| {}, &|exe, verb| {
            // Still on disk when the service is asked to go.
            seen.borrow_mut().push((verb.to_owned(), exe.is_file()));
            Err("boom".to_owned())
        })
        .unwrap();
        assert_eq!(*seen.borrow(), vec![("uninstall".to_owned(), true)]);
        assert!(
            note.is_some_and(|n| n.contains("boom")),
            "a failure is a note"
        );
        assert!(!dir.join(SERVICE_EXE).exists(), "the uninstall carried on");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_just_me_uninstall_leaves_the_service_alone() {
        let dir = std::env::temp_dir().join(format!("da-svc-me-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(SERVICE_EXE), b"x").unwrap();
        let manifest = Manifest {
            scope: Some(Scope::User),
            files: vec![PathBuf::from(SERVICE_EXE)],
            shortcuts: vec![],
            service: false,
        };
        fs::write(dir.join(MANIFEST), manifest.render()).unwrap();
        uninstall_with(&dir, true, &mut |_| {}, &|_, verb| {
            panic!("the service was asked to {verb}")
        })
        .unwrap();
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_install_takes_the_service_it_registered_with_it() {
        use crate::payload::tests::{setup_file, zip_of};

        let base = std::env::temp_dir().join(format!("da-svc-fail-{}", std::process::id()));
        let dir = base.join("program");
        // The install list cannot be written over a folder: the install fails at its end.
        fs::create_dir_all(dir.join(MANIFEST)).unwrap();
        let exe = setup_file(&base, b"setup", &zip_of(&[(SERVICE_EXE, b"service")]));
        let o = InstallOptions {
            dir: dir.clone(),
            start_menu: false,
            ..options(Scope::All, true)
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let result = install_with(&o, &exe, &mut |_| {}, &|_, verb| {
            asked.borrow_mut().push(verb.to_owned());
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(*asked.borrow(), ["install", "uninstall"]);
        assert!(!dir.join(SERVICE_EXE).exists());
        fs::remove_dir_all(&base).ok();
    }
}
