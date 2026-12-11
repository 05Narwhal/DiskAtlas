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

//! `disk-atlas --portal`: the `org.freedesktop.impl.portal.FileChooser` backend (Linux), so other
//! programs' Open and Save dialogs can be Disk Atlas's picker (`x1` §7).
//!
//! Each request becomes one `disk-atlas --pick ...` child process (see `docs/file-picker.md`);
//! its answer becomes the portal's reply. The mapping both ways is pure and built everywhere;
//! the D-Bus service is Linux only. Everything that arrives over D-Bus is untrusted: it is
//! checked and capped here, and a request that does not pass gets response 2 (the dialog could
//! not be shown), never a panic.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::ffi::OsString;

/// Most filters, patterns per filter and files of one request.
const MAX_FILTERS: usize = 64;
const MAX_PATTERNS: usize = 64;
const MAX_FILES: usize = 4096;
/// Longest text taken from a request, in bytes.
const MAX_TEXT: usize = 1024;
const MAX_PATH: usize = 4096;
const MAX_PATTERN: usize = 256;
/// Longest picker answer that is read, in bytes.
const MAX_ANSWER: usize = 16 * 1024 * 1024;

/// Portal response codes.
pub const RESPONSE_OK: u32 = 0;
pub const RESPONSE_CANCELLED: u32 = 1;
pub const RESPONSE_FAILED: u32 = 2;

/// One filter as the portal sends it: a label and (kind, text) pairs; kind 0 is a glob, 1 a MIME
/// type.
pub type PortalFilter = (String, Vec<(u32, String)>);

/// Which call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    OpenFile,
    SaveFile,
    SaveFiles,
}

/// A request, with the options already pulled out of their `a{sv}`. Paths are the NUL-terminated
/// byte strings of the portal, without the NUL.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub multiple: bool,
    pub directory: bool,
    pub filters: Vec<PortalFilter>,
    /// The filter the caller wants chosen at start.
    pub current_filter: Option<PortalFilter>,
    pub current_folder: Option<Vec<u8>>,
    pub current_name: Option<String>,
    pub current_file: Option<Vec<u8>>,
    pub files: Vec<Vec<u8>>,
}

/// What to run and how to read its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// Arguments of the picker, after the program name.
    pub args: Vec<OsString>,
    /// The filters that were passed on, in the order the picker numbers them.
    pub filters: Vec<PortalFilter>,
    /// SaveFiles: the names to put in the chosen folder.
    pub names: Option<Vec<String>>,
}

/// The portal's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub response: u32,
    pub uris: Vec<String>,
    pub filter: Option<PortalFilter>,
}

impl Reply {
    const fn code(response: u32) -> Self {
        Self {
            response,
            uris: Vec::new(),
            filter: None,
        }
    }
}

/// Text from a request: no NUL, not too long.
fn clean_text(text: &str) -> Option<&str> {
    (text.len() <= MAX_TEXT && !text.contains('\0')).then_some(text)
}

/// A path from a request: UTF-8, no interior NUL, bounded.
fn path_text(bytes: &[u8]) -> Option<&str> {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if bytes.is_empty() || bytes.len() > MAX_PATH {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    (!text.contains('\0')).then_some(text)
}

/// The window id of an "x11:<hex>" handle; anything else (Wayland, empty) has none.
fn x11_parent(parent_window: &str) -> Option<u64> {
    let hex = parent_window.strip_prefix("x11:")?;
    u64::from_str_radix(hex.strip_prefix("0x").unwrap_or(hex), 16)
        .ok()
        .filter(|id| *id != 0)
}

/// The filters the picker can show: globs only, separators made safe, capped.
fn pick_filters(filters: &[PortalFilter]) -> Vec<PortalFilter> {
    let mut kept = Vec::new();
    for (label, entries) in filters.iter().take(MAX_FILTERS) {
        let globs: Vec<(u32, String)> = entries
            .iter()
            .filter(|(kind, glob)| {
                *kind == 0
                    && !glob.is_empty()
                    && glob.len() <= MAX_PATTERN
                    && !glob.contains([';', '\0'])
            })
            .take(MAX_PATTERNS)
            .cloned()
            .collect();
        if globs.is_empty() {
            continue;
        }
        let label: String = label
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| if c == '|' { '/' } else { c })
            .take(200)
            .collect();
        kept.push((label, globs));
    }
    kept
}

/// The picker command line for a request.
pub fn prepare(
    kind: Kind,
    parent_window: &str,
    title: &str,
    options: &Options,
) -> Result<Prepared, ()> {
    let title = clean_text(title).ok_or(())?;
    let mut start = options
        .current_folder
        .as_deref()
        .map(|bytes| path_text(bytes).ok_or(()))
        .transpose()?
        .map(str::to_owned);
    let mut name = None;
    let mut names = None;
    let mode = match kind {
        Kind::OpenFile if options.directory => "folder",
        Kind::OpenFile if options.multiple => "open-multiple",
        Kind::OpenFile => "open",
        Kind::SaveFile => {
            if let Some(file) = options.current_file.as_deref() {
                let file = path_text(file).ok_or(())?;
                let (dir, leaf) = file.rsplit_once('/').ok_or(())?;
                start = Some(if dir.is_empty() { "/" } else { dir }.to_owned());
                name = Some(leaf.to_owned());
            } else if let Some(given) = &options.current_name {
                name = Some(clean_text(given).ok_or(())?.to_owned());
            }
            "save"
        }
        Kind::SaveFiles => {
            if options.files.len() > MAX_FILES {
                return Err(());
            }
            let mut list = Vec::with_capacity(options.files.len());
            for file in &options.files {
                let file = path_text(file).ok_or(())?;
                let leaf = file.rsplit('/').next().unwrap_or(file);
                if !leaf.is_empty() && leaf != "." && leaf != ".." {
                    list.push(leaf.to_owned());
                }
            }
            names = Some(list);
            "folder"
        }
    };
    // The picker takes a name, not a path, and no empty one.
    let name =
        name.filter(|name| !name.is_empty() && !name.contains(['/', '\\']) && name.len() <= 255);
    let mut args: Vec<OsString> = vec!["--pick".into(), mode.into()];
    if !title.is_empty() {
        args.extend(["--title".into(), title.into()]);
    }
    if let Some(start) = start {
        args.extend(["--start".into(), start.into()]);
    }
    if let Some(name) = name {
        args.extend(["--name".into(), name.into()]);
    }
    // A folder choice has no use for filters.
    let filters = if mode == "folder" {
        Vec::new()
    } else {
        pick_filters(&options.filters)
    };
    for (label, globs) in &filters {
        let list: Vec<&str> = globs.iter().map(|(_, glob)| glob.as_str()).collect();
        args.extend([
            "--filter".into(),
            format!("{label}|{}", list.join(";")).into(),
        ]);
    }
    // The starting filter: the one the caller names, by its label and globs among those kept.
    if let Some((label, entries)) = &options.current_filter {
        let wanted = pick_filters(std::slice::from_ref(&(label.clone(), entries.clone())));
        if let Some(index) = wanted
            .first()
            .and_then(|wanted| filters.iter().position(|kept| kept == wanted))
            .filter(|index| *index > 0)
        {
            args.extend(["--filter-index".into(), index.to_string().into()]);
        }
    }
    if let Some(id) = x11_parent(parent_window) {
        args.extend(["--parent".into(), id.to_string().into()]);
    }
    Ok(Prepared {
        args,
        filters,
        names,
    })
}

/// `file://` and the path with everything but unreserved characters and `/` percent-encoded.
pub fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for &byte in path.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The portal's reply for the picker's exit code and standard output.
pub fn reply(prepared: &Prepared, code: Option<i32>, stdout: &str) -> Reply {
    match code {
        Some(0) => {}
        Some(1) => return Reply::code(RESPONSE_CANCELLED),
        _ => return Reply::code(RESPONSE_FAILED),
    }
    let Some((paths, filter)) = parse_answer(stdout) else {
        return Reply::code(RESPONSE_FAILED);
    };
    let uris = match &prepared.names {
        // SaveFiles: the chosen folder, then each name.
        Some(names) => {
            let [folder] = paths.as_slice() else {
                return Reply::code(RESPONSE_FAILED);
            };
            let folder = folder.trim_end_matches('/');
            names
                .iter()
                .map(|name| file_uri(&format!("{folder}/{name}")))
                .collect()
        }
        None => paths.iter().map(|path| file_uri(path)).collect(),
    };
    Reply {
        response: RESPONSE_OK,
        uris,
        filter: prepared.filters.get(filter).cloned(),
    }
}

/// `{"paths":["..."],"filter":N}` as `picker::output_json` writes it.
fn parse_answer(text: &str) -> Option<(Vec<String>, usize)> {
    if text.len() > MAX_ANSWER {
        return None;
    }
    let mut cursor = Cursor { text, at: 0 };
    cursor.expect("{")?;
    cursor.expect("\"paths\"")?;
    cursor.expect(":")?;
    cursor.expect("[")?;
    let mut paths = Vec::new();
    if !cursor.eat("]") {
        loop {
            if paths.len() >= MAX_FILES {
                return None;
            }
            let path = cursor.string()?;
            if !path.starts_with('/') || path.contains('\0') {
                return None;
            }
            paths.push(path);
            if cursor.eat("]") {
                break;
            }
            cursor.expect(",")?;
        }
    }
    cursor.expect(",")?;
    cursor.expect("\"filter\"")?;
    cursor.expect(":")?;
    let filter = cursor.number()?;
    cursor.expect("}")?;
    cursor.skip_space();
    (cursor.at == text.len()).then_some((paths, filter))
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl Cursor<'_> {
    fn rest(&self) -> &str {
        self.text.get(self.at..).unwrap_or("")
    }

    fn skip_space(&mut self) {
        self.at = self.text.len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, token: &str) -> bool {
        self.skip_space();
        if self.rest().starts_with(token) {
            self.at += token.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &str) -> Option<()> {
        self.eat(token).then_some(())
    }

    fn number(&mut self) -> Option<usize> {
        self.skip_space();
        let rest = self.rest();
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let value = rest.get(..end)?.parse().ok()?;
        self.at += end;
        Some(value)
    }

    fn string(&mut self) -> Option<String> {
        self.expect("\"")?;
        let mut out = String::new();
        let mut chars = self.rest().char_indices();
        while let Some((offset, c)) = chars.next() {
            match c {
                '"' => {
                    self.at += offset + 1;
                    return Some(out);
                }
                '\\' => match chars.next()?.1 {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut code = 0u32;
                        for _ in 0..4 {
                            code = code * 16 + chars.next()?.1.to_digit(16)?;
                        }
                        out.push(char::from_u32(code)?);
                    }
                    _ => return None,
                },
                c => out.push(c),
            }
        }
        None
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::print_stderr)]
pub fn run() -> i32 {
    eprintln!("--portal is for Linux: it serves org.freedesktop.impl.portal.FileChooser");
    2
}

#[cfg(target_os = "linux")]
pub use service::run;

#[cfg(target_os = "linux")]
mod service {
    use std::collections::HashMap;
    use std::future::Future;
    use std::io::Read;
    use std::pin::Pin;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};
    use std::time::{Duration, Instant};

    use zbus::ObjectServer;
    use zbus::zvariant::{ObjectPath, OwnedValue, Value};

    use super::*;

    const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.diskatlas";
    const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
    /// The service leaves after this long with no request running.
    const IDLE: Duration = Duration::from_secs(5 * 60);

    /// A value that one thread sends and a future awaits.
    struct Slot<T> {
        value: Option<T>,
        waker: Option<Waker>,
    }

    struct Receiver<T>(Arc<Mutex<Slot<T>>>);

    impl<T> Future for Receiver<T> {
        type Output = Option<T>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
            let Ok(mut slot) = self.0.lock() else {
                return Poll::Ready(None);
            };
            match slot.value.take() {
                Some(value) => Poll::Ready(Some(value)),
                None => {
                    slot.waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }
    }

    fn deliver<T>(slot: &Mutex<Slot<T>>, value: T) {
        if let Ok(mut slot) = slot.lock() {
            slot.value = Some(value);
            if let Some(waker) = slot.waker.take() {
                waker.wake();
            }
        }
    }

    /// What the picker child is doing, for `Request.Close`.
    struct Running {
        child: Mutex<Child>,
        closed: AtomicBool,
    }

    /// `org.freedesktop.impl.portal.Request` at the request's handle.
    struct RequestObject {
        running: Arc<Running>,
    }

    #[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
    impl RequestObject {
        async fn close(&self) {
            self.running.closed.store(true, Ordering::SeqCst);
            if let Ok(mut child) = self.running.child.lock() {
                child.kill().ok();
            }
        }
    }

    struct Chooser {
        active: Arc<AtomicUsize>,
        last: Arc<Mutex<Instant>>,
    }

    type Dict = HashMap<String, OwnedValue>;

    fn get<T: TryFrom<OwnedValue>>(options: &Dict, key: &str) -> Option<T> {
        T::try_from(options.get(key)?.try_clone().ok()?).ok()
    }

    /// Without the closing NUL of a portal byte string.
    fn trim(bytes: Vec<u8>) -> Vec<u8> {
        bytes
            .strip_suffix(&[0])
            .map_or_else(|| bytes.clone(), <[u8]>::to_vec)
    }

    /// The options of a request; a value of the wrong type counts as absent.
    fn options_of(options: &Dict) -> Options {
        Options {
            multiple: get(options, "multiple").unwrap_or(false),
            directory: get(options, "directory").unwrap_or(false),
            filters: get::<Vec<PortalFilter>>(options, "filters").unwrap_or_default(),
            current_filter: get::<PortalFilter>(options, "current_filter"),
            current_folder: get::<Vec<u8>>(options, "current_folder").map(trim),
            current_name: get(options, "current_name"),
            current_file: get::<Vec<u8>>(options, "current_file").map(trim),
            files: get::<Vec<Vec<u8>>>(options, "files")
                .map(|files| files.into_iter().take(MAX_FILES + 1).map(trim).collect())
                .unwrap_or_default(),
        }
    }

    fn dict_of(reply: Reply) -> (u32, Dict) {
        let mut results = Dict::new();
        if reply.response == RESPONSE_OK {
            if let Ok(uris) = OwnedValue::try_from(Value::new(reply.uris)) {
                results.insert("uris".to_owned(), uris);
            }
            if let Some(filter) = reply.filter
                && let Ok(filter) = OwnedValue::try_from(Value::new(filter))
            {
                results.insert("current_filter".to_owned(), filter);
            }
        }
        (reply.response, results)
    }

    impl Chooser {
        /// Runs the picker for one request and waits for it without holding a thread of the bus.
        async fn handle(
            &self,
            kind: Kind,
            handle: ObjectPath<'_>,
            parent_window: &str,
            title: &str,
            options: &Dict,
            server: &ObjectServer,
        ) -> (u32, Dict) {
            let Ok(prepared) = prepare(kind, parent_window, title, &options_of(options)) else {
                return dict_of(Reply::code(RESPONSE_FAILED));
            };
            let Ok(exe) = std::env::current_exe() else {
                return dict_of(Reply::code(RESPONSE_FAILED));
            };
            let child = Command::new(exe)
                .args(&prepared.args)
                .env(crate::picker::VIA_PORTAL_ENV, "1")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            let Ok(mut child) = child else {
                return dict_of(Reply::code(RESPONSE_FAILED));
            };
            let Some(stdout) = child.stdout.take() else {
                child.kill().ok();
                return dict_of(Reply::code(RESPONSE_FAILED));
            };
            let running = Arc::new(Running {
                child: Mutex::new(child),
                closed: AtomicBool::new(false),
            });
            self.active.fetch_add(1, Ordering::SeqCst);
            let path = handle.to_owned();
            let registered = server
                .at(
                    &path,
                    RequestObject {
                        running: Arc::clone(&running),
                    },
                )
                .await
                .unwrap_or(false);

            let slot = Arc::new(Mutex::new(Slot {
                value: None,
                waker: None,
            }));
            let sender = Arc::clone(&slot);
            let worker = Arc::clone(&running);
            std::thread::spawn(move || {
                let mut text = String::new();
                let read = stdout.take(MAX_ANSWER as u64).read_to_string(&mut text);
                let code = worker
                    .child
                    .lock()
                    .ok()
                    .and_then(|mut child| child.wait().ok())
                    .and_then(|status| status.code());
                let answer = if worker.closed.load(Ordering::SeqCst) {
                    (Some(1), String::new())
                } else if read.is_err() {
                    (None, String::new())
                } else {
                    (code, text)
                };
                deliver(&sender, answer);
            });
            let answer = Receiver(slot).await;

            if registered {
                server.remove::<RequestObject, _>(&path).await.ok();
            }
            self.active.fetch_sub(1, Ordering::SeqCst);
            if let Ok(mut last) = self.last.lock() {
                *last = Instant::now();
            }
            match answer {
                Some((code, text)) => dict_of(reply(&prepared, code, &text)),
                None => dict_of(Reply::code(RESPONSE_FAILED)),
            }
        }
    }

    #[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
    impl Chooser {
        async fn open_file(
            &self,
            handle: ObjectPath<'_>,
            _app_id: &str,
            parent_window: &str,
            title: &str,
            options: Dict,
            #[zbus(object_server)] server: &ObjectServer,
        ) -> (u32, Dict) {
            self.handle(
                Kind::OpenFile,
                handle,
                parent_window,
                title,
                &options,
                server,
            )
            .await
        }

        async fn save_file(
            &self,
            handle: ObjectPath<'_>,
            _app_id: &str,
            parent_window: &str,
            title: &str,
            options: Dict,
            #[zbus(object_server)] server: &ObjectServer,
        ) -> (u32, Dict) {
            self.handle(
                Kind::SaveFile,
                handle,
                parent_window,
                title,
                &options,
                server,
            )
            .await
        }

        async fn save_files(
            &self,
            handle: ObjectPath<'_>,
            _app_id: &str,
            parent_window: &str,
            title: &str,
            options: Dict,
            #[zbus(object_server)] server: &ObjectServer,
        ) -> (u32, Dict) {
            self.handle(
                Kind::SaveFiles,
                handle,
                parent_window,
                title,
                &options,
                server,
            )
            .await
        }
    }

    /// Serves the bus name until five minutes pass with no request. Exit code 0, or 2 when the
    /// session bus or the name is not available.
    #[allow(clippy::print_stderr)]
    pub fn run() -> i32 {
        let active = Arc::new(AtomicUsize::new(0));
        let last = Arc::new(Mutex::new(Instant::now()));
        let chooser = Chooser {
            active: Arc::clone(&active),
            last: Arc::clone(&last),
        };
        let connection = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.name(BUS_NAME))
            .and_then(|builder| builder.serve_at(OBJECT_PATH, chooser))
            .and_then(|builder| builder.build());
        let _connection = match connection {
            Ok(connection) => connection,
            Err(error) => {
                eprintln!("could not serve {BUS_NAME}: {error}");
                return 2;
            }
        };
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let idle = last.lock().map_or(Duration::ZERO, |last| last.elapsed());
            if active.load(Ordering::SeqCst) == 0 && idle >= IDLE {
                return 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glob_filter(label: &str, globs: &[&str]) -> PortalFilter {
        (
            label.to_owned(),
            globs.iter().map(|g| (0, (*g).to_owned())).collect(),
        )
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_callers_current_filter_becomes_the_starting_filter() {
        let all = glob_filter("All files", &["*"]);
        let images = glob_filter("Images", &["*.png"]);
        let options = Options {
            filters: vec![all.clone(), images.clone()],
            current_filter: Some(images),
            ..Options::default()
        };
        let prepared = prepare(Kind::OpenFile, "", "", &options).unwrap();
        let args = strings(&prepared.args);
        assert!(args.windows(2).any(|pair| pair == ["--filter-index", "1"]));
        // The first filter is the default: nothing to say.
        let options = Options {
            current_filter: Some(all.clone()),
            filters: vec![all],
            ..Options::default()
        };
        let prepared = prepare(Kind::OpenFile, "", "", &options).unwrap();
        assert!(!strings(&prepared.args).contains(&"--filter-index".to_owned()));
    }

    #[test]
    fn open_request_becomes_picker_arguments() {
        let options = Options {
            multiple: true,
            current_folder: Some(b"/home/me/Pictures\0".to_vec()),
            filters: vec![
                glob_filter("Images", &["*.png", "*.jpg"]),
                ("Mime only".to_owned(), vec![(1, "image/png".to_owned())]),
                glob_filter("All | files", &["*"]),
            ],
            ..Options::default()
        };
        let prepared = prepare(Kind::OpenFile, "x11:1A00004", "Choose", &options).unwrap();
        assert_eq!(
            strings(&prepared.args),
            [
                "--pick",
                "open-multiple",
                "--title",
                "Choose",
                "--start",
                "/home/me/Pictures",
                "--filter",
                "Images|*.png;*.jpg",
                "--filter",
                "All / files|*",
                "--parent",
                "27262980"
            ]
        );
        assert_eq!(prepared.filters.len(), 2);
        // A Wayland handle, bad UTF-8 and a NUL are handled without a panic.
        let wayland = prepare(Kind::OpenFile, "wayland:abc", "", &Options::default()).unwrap();
        assert_eq!(strings(&wayland.args), ["--pick", "open"]);
        let bad = Options {
            current_folder: Some(vec![0xff, 0xfe]),
            ..Options::default()
        };
        assert!(prepare(Kind::OpenFile, "", "", &bad).is_err());
        assert!(prepare(Kind::OpenFile, "", "a\0b", &Options::default()).is_err());
    }

    #[test]
    fn save_request_splits_the_current_file() {
        let options = Options {
            current_file: Some(b"/tmp/out/report.txt\0".to_vec()),
            ..Options::default()
        };
        let prepared = prepare(Kind::SaveFile, "", "Save", &options).unwrap();
        assert_eq!(
            strings(&prepared.args),
            [
                "--pick",
                "save",
                "--title",
                "Save",
                "--start",
                "/tmp/out",
                "--name",
                "report.txt"
            ]
        );
    }

    #[test]
    fn reply_maps_exit_codes_and_encodes_uris() {
        let prepared = prepare(
            Kind::OpenFile,
            "",
            "",
            &Options {
                filters: vec![glob_filter("Images", &["*.png"])],
                ..Options::default()
            },
        )
        .unwrap();
        let out = r#"{"paths":["/home/me/a b#é.png","/x\\y"],"filter":0}"#;
        let ok = reply(&prepared, Some(0), out);
        assert_eq!(ok.response, RESPONSE_OK);
        assert_eq!(
            ok.uris,
            ["file:///home/me/a%20b%23%C3%A9.png", "file:///x%5Cy"]
        );
        assert_eq!(ok.filter, Some(glob_filter("Images", &["*.png"])));
        assert_eq!(reply(&prepared, Some(1), "").response, RESPONSE_CANCELLED);
        assert_eq!(reply(&prepared, Some(2), "").response, RESPONSE_FAILED);
        assert_eq!(reply(&prepared, None, out).response, RESPONSE_FAILED);
        for bad in [
            "",
            "{",
            r#"{"paths":["rel"],"filter":0}"#,
            r#"{"paths":[],"filter":-1}"#,
        ] {
            assert_eq!(
                reply(&prepared, Some(0), bad).response,
                RESPONSE_FAILED,
                "{bad}"
            );
        }
        // A filter number out of range just leaves the filter out.
        let far = reply(&prepared, Some(0), r#"{"paths":[],"filter":9}"#);
        assert_eq!((far.response, far.filter), (RESPONSE_OK, None));
    }

    #[test]
    fn save_files_joins_names_to_the_chosen_folder() {
        let options = Options {
            files: vec![b"/a/one.txt\0".to_vec(), b"two.txt\0".to_vec()],
            ..Options::default()
        };
        let prepared = prepare(Kind::SaveFiles, "", "", &options).unwrap();
        assert_eq!(strings(&prepared.args), ["--pick", "folder"]);
        let done = reply(&prepared, Some(0), r#"{"paths":["/dest/"],"filter":0}"#);
        assert_eq!(done.uris, ["file:///dest/one.txt", "file:///dest/two.txt"]);
    }
}
