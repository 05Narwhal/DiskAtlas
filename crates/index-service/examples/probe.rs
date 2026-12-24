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

//! Checks a running index service from outside, as one account.
//!
//! `probe [--user NAME] [--root FOLDER] <DRIVE>`
//!
//! With `--user` (password in `PROBE_PASSWORD`, run elevated) every step runs
//! as that account. It takes a snapshot, then lists every folder the service
//! named something in: a refusal there is a name the account should not have
//! been told. `--root` is a test tree (made by `tools/y5/ej1-service-live.ps1`)
//! whose names are checked, before and after a change. Exits 1 when a check
//! fails.

#![cfg_attr(windows, allow(unsafe_code))]
#![allow(clippy::print_stdout, clippy::print_stderr)]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match windows::run() {
        Ok(0) => std::process::ExitCode::SUCCESS,
        Ok(failed) => {
            eprintln!("probe: {failed} checks failed");
            std::process::ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("probe: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::collections::{HashMap, HashSet};
    use std::error::Error;
    use std::fs::{File, OpenOptions};
    use std::io::{ErrorKind, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};

    use disk_atlas_lib::usn::wire::{
        Reply, Request, StreamLimits, StreamOutcome, WIRE_VERSION, WireRecord, read_reply,
        read_stream, write_request,
    };
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Security::{
        ImpersonateLoggedOnUser, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW,
        RevertToSelf,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, SECURITY_IDENTIFICATION,
    };

    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    const PIPE: &str = r"\\.\pipe\DiskAtlasIndex";

    /// The account the checks run as; this process's own when it holds no token.
    struct Account(Option<HANDLE>);

    impl Account {
        fn logon(user: &str, password: &str) -> Result<Self> {
            let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
            let (user, domain, password) = (wide(user), wide("."), wide(password));
            let mut token: HANDLE = null_mut();
            // SAFETY: the three strings are NUL-terminated; `token` receives a handle
            // that lives as long as the process.
            let ok = unsafe {
                LogonUserW(
                    user.as_ptr(),
                    domain.as_ptr(),
                    password.as_ptr(),
                    LOGON32_LOGON_INTERACTIVE,
                    LOGON32_PROVIDER_DEFAULT,
                    &mut token,
                )
            };
            if ok == 0 {
                return Err(format!("logon: {}", std::io::Error::last_os_error()).into());
            }
            Ok(Self(Some(token)))
        }

        fn enter(&self) -> Result<()> {
            if let Some(token) = self.0 {
                // SAFETY: `token` is the open logon token.
                if unsafe { ImpersonateLoggedOnUser(token) } == 0 {
                    return Err(format!("impersonate: {}", std::io::Error::last_os_error()).into());
                }
            }
            Ok(())
        }

        fn leave(&self) -> Result<()> {
            // SAFETY: no arguments.
            if self.0.is_some() && unsafe { RevertToSelf() } == 0 {
                return Err("could not revert".into());
            }
            Ok(())
        }
    }

    fn open_pipe() -> Result<File> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let opened = OpenOptions::new()
                .access_mode(0x0012_019b)
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(PIPE);
            match opened {
                Ok(file) => return Ok(file),
                Err(e) if Instant::now() >= deadline => return Err(format!("pipe: {e}").into()),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    fn connect() -> Result<File> {
        let mut pipe = open_pipe()?;
        let hello = Request::Hello {
            version: WIRE_VERSION,
        };
        write_request(&mut pipe, 1, &hello)?;
        match read_reply(&mut pipe)? {
            Some((1, Reply::Hello { .. })) => Ok(pipe),
            other => Err(format!("no Hello: {other:?}").into()),
        }
    }

    /// The records of one request with the position they end at, or the error code.
    type Answer = std::result::Result<(Vec<WireRecord>, u64, i64), u16>;

    fn stream(pipe: &mut File, id: u32, request: &Request) -> Result<Answer> {
        write_request(pipe, id, request)?;
        let mut records = Vec::new();
        let outcome = read_stream(pipe, id, StreamLimits::default(), &mut |r| {
            records.push(r);
            true
        })?;
        Ok(match outcome {
            StreamOutcome::End {
                journal_id,
                next_usn,
                ..
            } => Ok((records, journal_id, next_usn)),
            StreamOutcome::Remote { code, .. } => Err(code),
        })
    }

    /// Bytes no client should send; the service must drop each and go on.
    fn malformed() -> Result<()> {
        let frame = |len: u32, kind: u16, flags: u16, payload: &[u8]| {
            let mut b = len.to_le_bytes().to_vec();
            b.extend_from_slice(&1u32.to_le_bytes());
            b.extend_from_slice(&kind.to_le_bytes());
            b.extend_from_slice(&flags.to_le_bytes());
            b.extend_from_slice(payload);
            b
        };
        // Each is complete or refused from its header, so the service answers or closes.
        let answered: [Vec<u8>; 7] = [
            vec![0xff; 64],
            frame(u32::MAX, 0x0300, 0, &[]),
            frame(16 * 1024 * 1024, 0x0300, 0, &[0; 64]),
            frame(9, 0x0300, 0xffff, &[2]),
            frame(9, 0x0999, 0, &[2]),
            frame(9, 0x0301, 0, &[2]),
            frame(9, 0x0300, 0, &[200]),
        ];
        for bytes in &answered {
            let mut pipe = open_pipe()?;
            // The service may close before everything is written.
            let _ = pipe.write_all(bytes);
            let mut answer = [0u8; 256];
            let _ = pipe.read(&mut answer);
        }
        // These stop short; the client goes away.
        for bytes in [vec![9, 0], frame(20, 0x0300, 0, &[2]), frame(0, 0, 0, &[])] {
            let mut pipe = open_pipe()?;
            let _ = pipe.write_all(&bytes);
        }
        connect()?;
        println!("ok: 10 malformed messages, and the service still answers");
        Ok(())
    }

    /// The path of the folder `frn`, or `None` when the chain leaves the records.
    fn path_of(
        folders: &HashMap<u128, (u128, &str)>,
        root: u128,
        drive: char,
        frn: u128,
    ) -> Option<PathBuf> {
        let mut parts = Vec::new();
        let mut at = frn;
        while at != root {
            let (parent, name) = folders.get(&at)?;
            parts.push(*name);
            at = *parent;
            if parts.len() > 4096 {
                return None;
            }
        }
        let mut path = PathBuf::from(format!(r"\\?\{drive}:\"));
        path.extend(parts.iter().rev());
        Some(path)
    }

    struct Checks {
        failed: u32,
        /// The account is one that the test tree shuts out.
        restricted: bool,
    }

    impl Checks {
        fn check(&mut self, ok: bool, what: &str) {
            println!("{}: {what}", if ok { "ok" } else { "FAILED" });
            if !ok {
                self.failed += 1;
            }
        }

        /// `name` is in `records` exactly when the account may list its folder.
        fn private(&mut self, records: &[WireRecord], name: &str, when: &str) {
            let ok = has(records, name) != self.restricted;
            self.check(
                ok,
                &format!("{name} {when}: only for who may list its folder"),
            );
        }
    }

    fn has(records: &[WireRecord], name: &str) -> bool {
        records.iter().any(|r| r.name == name)
    }

    /// Threads the listing check runs on: a volume has millions of folders.
    const LISTERS: usize = 8;

    /// Every folder something was named in must be listable by this account.
    fn listing_check(
        checks: &mut Checks,
        account: &Account,
        drive: char,
        records: &[WireRecord],
    ) -> Result<()> {
        let folders: HashMap<u128, (u128, &str)> = records
            .iter()
            .filter(|r| r.dir)
            .map(|r| (r.frn, (r.parent, r.name.as_str())))
            .collect();
        let parents: HashSet<u128> = records.iter().map(|r| r.parent).collect();
        // The one parent that is not itself an entry.
        let tops: Vec<u128> = parents
            .iter()
            .copied()
            .filter(|p| !folders.contains_key(p))
            .collect();
        checks.check(tops.len() == 1, "every entry hangs from the root");
        let top = tops.first().copied().unwrap_or_default();
        let parents: Vec<u128> = parents.into_iter().collect();
        // A thread impersonates for itself, so the token goes to each.
        let token = account.0.map(|t| t.addr());
        let list = |part: &[u128]| -> std::result::Result<(u64, Vec<PathBuf>, u64), String> {
            let me = Account(token.map(std::ptr::with_exposed_provenance_mut));
            me.enter().map_err(|e| e.to_string())?;
            let (mut listed, mut refused, mut other) = (0u64, Vec::new(), 0u64);
            for &parent in part {
                let Some(path) = path_of(&folders, top, drive, parent) else {
                    other += 1;
                    continue;
                };
                match std::fs::read_dir(&path).map(|mut d| d.next()) {
                    Ok(_) => listed += 1,
                    Err(e) if e.kind() == ErrorKind::PermissionDenied => refused.push(path),
                    Err(_) => other += 1,
                }
            }
            me.leave().map_err(|e| e.to_string())?;
            Ok((listed, refused, other))
        };
        // The handle's address is exposed for the threads to make it from.
        if let Some(t) = account.0 {
            t.expose_provenance();
        }
        let share = parents.len().div_ceil(LISTERS).max(1);
        let parts = std::thread::scope(|scope| {
            let list = &list;
            let threads: Vec<_> = parents
                .chunks(share)
                .map(|part| scope.spawn(move || list(part)))
                .collect();
            threads
                .into_iter()
                .map(|t| {
                    t.join()
                        .map_err(|_| "a listing thread panicked".to_owned())?
                })
                .collect::<std::result::Result<Vec<_>, String>>()
        })?;
        let (mut listed, mut refused, mut other) = (0u64, Vec::new(), 0u64);
        for (l, r, o) in parts {
            listed += l;
            refused.extend(r);
            other += o;
        }
        println!(
            "folders: {listed} listed, {} refused, {other} gone or unopenable",
            refused.len()
        );
        for path in refused.iter().take(10) {
            println!("  refused: {}", path.display());
        }
        checks.check(
            refused.is_empty(),
            "no names from a folder this account cannot list",
        );
        Ok(())
    }

    /// The test tree: `public\everyone.txt`, `private\` closed to the limited
    /// account with `secret-name.txt` and `sub\deeper-name.txt`, and `later\`
    /// with `before.txt`, which is closed during the check.
    fn tree_checks(
        checks: &mut Checks,
        account: &Account,
        pipe: &mut File,
        drive: char,
        root: &Path,
        first: (&[WireRecord], u64, i64),
    ) -> Result<()> {
        let (records, journal_id, next_usn) = first;
        checks.check(has(records, "everyone.txt"), "a listable file is there");
        checks.check(
            has(records, "private"),
            "a closed folder's own name is there",
        );
        checks.check(
            has(records, "before.txt"),
            "a folder still open shows its file",
        );
        checks.private(records, "secret-name.txt", "in the snapshot");
        checks.private(records, "deeper-name.txt", "in the snapshot");

        // Changes on both sides of the line.
        account.leave()?;
        std::fs::write(root.join("public").join("new-public.txt"), b"x")?;
        std::fs::write(root.join("private").join("new-private-name.txt"), b"x")?;
        std::fs::rename(
            root.join("public").join("everyone.txt"),
            root.join("private").join("moved-in-name.txt"),
        )?;
        account.enter()?;
        std::thread::sleep(Duration::from_secs(6));
        let changes = |since_usn| Request::Changes {
            volume: drive,
            journal_id,
            since_usn,
        };
        let (changed, _, next_usn) = stream(pipe, 3, &changes(next_usn))?
            .map_err(|code| format!("changes refused with {code}"))?;
        checks.check(
            has(&changed, "new-public.txt"),
            "a new listable file arrives",
        );
        checks.private(&changed, "new-private-name.txt", "in the changes");
        checks.private(&changed, "moved-in-name.txt", "in the changes");
        if checks.restricted {
            checks.check(
                changed.iter().any(|r| r.deleted && r.name == "-"),
                "a file moved out of sight is dropped without a name",
            );
        }

        // A folder closed to the account: only a new snapshot can say so. A
        // handle stays on it and its permissions change twice, so the journal
        // names only the first change.
        account.leave()?;
        let later = root.join("later");
        let held = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&later)?;
        let icacls = |args: &[&str]| -> Result<bool> {
            let status = std::process::Command::new("icacls.exe")
                .arg(&later)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()?;
            Ok(status.success())
        };
        let first = icacls(&["/grant", "*S-1-5-32-546:(RX)"])?;
        std::thread::sleep(Duration::from_secs(6));
        let second = icacls(&[
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
        ])?;
        checks.check(
            first && second,
            "the permissions of `later` were changed twice",
        );
        std::thread::sleep(Duration::from_secs(6));
        std::fs::write(later.join("after-name.txt"), b"x")?;
        account.enter()?;
        std::thread::sleep(Duration::from_secs(6));
        match stream(pipe, 4, &changes(next_usn))? {
            Err(code) => checks.check(
                code == 3,
                "a folder that went out of sight asks for a new snapshot",
            ),
            Ok((changed, ..)) => checks.check(
                !checks.restricted && has(&changed, "after-name.txt"),
                "who may list it gets the change",
            ),
        }
        let (after, ..) = stream(pipe, 5, &Request::Snapshot { volume: drive })?
            .map_err(|code| format!("snapshot refused with {code}"))?;
        checks.private(&after, "after-name.txt", "after the folder closed");
        checks.private(&after, "before.txt", "after the folder closed");
        drop(held);
        Ok(())
    }

    pub fn run() -> Result<u32> {
        let mut args = std::env::args().skip(1);
        let (mut user, mut root, mut drive) = (None, None, None);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--user" => user = args.next(),
                "--root" => root = args.next().map(PathBuf::from),
                other => drive = other.chars().next().map(|c| c.to_ascii_uppercase()),
            }
        }
        let drive = drive.ok_or("usage: probe [--user NAME] [--root FOLDER] <DRIVE>")?;
        let account = match &user {
            Some(name) => Account::logon(name, &std::env::var("PROBE_PASSWORD")?)?,
            None => Account(None),
        };
        let who = user.as_deref().unwrap_or("this account");
        println!("--- drive {drive}: as {who}");
        let mut checks = Checks {
            failed: 0,
            restricted: user.is_some(),
        };
        account.enter()?;
        malformed()?;

        let mut pipe = connect()?;
        let started = Instant::now();
        let (records, ..) = stream(&mut pipe, 2, &Request::Snapshot { volume: drive })?
            .map_err(|code| format!("snapshot refused with {code}"))?;
        println!(
            "snapshot: {} entries in {:.2?}",
            records.len(),
            started.elapsed()
        );
        // The listing takes longer than the service waits for a next request.
        drop(pipe);
        let listing = Instant::now();
        listing_check(&mut checks, &account, drive, &records)?;
        println!("listed in {:.1?}", listing.elapsed());

        if let Some(root) = &root {
            let mut pipe = connect()?;
            let (records, journal_id, next_usn) =
                stream(&mut pipe, 2, &Request::Snapshot { volume: drive })?
                    .map_err(|code| format!("snapshot refused with {code}"))?;
            let first = (records.as_slice(), journal_id, next_usn);
            tree_checks(&mut checks, &account, &mut pipe, drive, root, first)?;
        }
        account.leave()?;
        Ok(checks.failed)
    }
}
