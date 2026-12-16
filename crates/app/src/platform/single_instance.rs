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

//! `disk-atlas <path>` and the single running instance (`x1` 2.7).
//!
//! The first process listens on a per-user local socket (a named pipe on Windows, a Unix socket
//! elsewhere). A later launch connects, sends one UTF-8 line (the absolute path, nothing for
//! "just show yourself", `+` and an optional path for "open a new window", or `~` for "nothing,
//! only claim the instance") and exits. What arrives is untrusted: one line, at most
//! [`MAX_MESSAGE`] bytes, valid UTF-8, read with a time limit.
//!
//! All socket work runs on plain threads; the GPUI side awaits an async channel, so a request is
//! served at once. The resident hotkey thread sends into the same channel.

use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use interprocess::local_socket::{ListenerOptions, Stream, prelude::*};

/// Most bytes one message holds, newline included.
pub const MAX_MESSAGE: usize = 32 * 1024;
/// How long a connection has to deliver its line.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// Most connections being read at once; a stalled client holds a slot until it goes away.
const MAX_READERS: usize = 8;

/// What a second launch asks of the running instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Bring the window forward.
    Show,
    /// Show this path (a folder, or a file whose folder is shown).
    Open(PathBuf),
    /// Show the folder of this path with the path itself selected (`--select <file>`). On the
    /// wire: `>`, then the path.
    Select(PathBuf),
    /// Open a new main window, on this path (as `Open` reads it) or on the active window's
    /// folder. On the wire: `+`, then the path, if any.
    NewWindow { path: Option<PathBuf> },
    /// `atlas [path]` and `atlas search <text> [--in <path>]` (Y1 V3): a new tab of the active
    /// window on `path`, then the search for `search` there. On the wire: `@`, the path, a tab,
    /// the search text (either may be empty).
    Tab {
        path: Option<PathBuf>,
        search: Option<String>,
    },
    /// Nothing: a launch that only claims the instance (`--background`). On the wire: `~`.
    Wake,
    /// End the process. In-process only (the resident window's quit message, Settings): it has no
    /// wire form, [`parse_message`] never produces it and [`forward`] refuses it, so nothing on
    /// the pipe can stop the app.
    Quit,
}

/// The sending half of the request channel; unbounded, so a send never blocks a hook or a pipe
/// thread.
pub type RequestSender = async_channel::Sender<Request>;
/// The receiving half, awaited by one foreground task.
pub type RequestReceiver = async_channel::Receiver<Request>;

/// A new request channel.
pub fn channel() -> (RequestSender, RequestReceiver) {
    async_channel::unbounded()
}

/// The flag that starts the resident process: claim the instance, open no window.
pub const BACKGROUND_FLAG: &str = "--background";
/// The old name of [`BACKGROUND_FLAG`], in Run values and shortcuts the shortcut agent wrote.
pub const AGENT_FLAG: &str = "--agent";

/// The flag that asks the running instance for a new main window.
pub const NEW_WINDOW_FLAG: &str = "--new-window";

/// The flag that shows a file in its folder with the file selected.
pub const SELECT_FLAG: &str = "--select";

/// The flag that opens the path in a new tab (the `atlas` command).
pub const TAB_FLAG: &str = "--tab";
/// The flag that opens a search for its value (the `atlas search` command).
pub const SEARCH_FLAG: &str = "--search";
/// The flag that gives the folder a `--search` looks in.
pub const IN_FLAG: &str = "--in";

/// The request an `atlas` command line makes: `--tab [path]`, or `--search <text> [--in <path>]`.
/// `None` when the line has neither flag.
pub fn tab_request(args: &[OsString]) -> Option<Request> {
    let value_of = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .filter(|value| !is_flag(value))
    };
    let searching = args.iter().any(|arg| arg == SEARCH_FLAG);
    if !searching && !args.iter().any(|arg| arg == TAB_FLAG) {
        return None;
    }
    let search = value_of(SEARCH_FLAG)
        .map(|text| text.to_string_lossy().into_owned())
        .filter(|text| !text.trim().is_empty());
    let path = if searching {
        value_of(IN_FLAG).cloned()
    } else {
        // The first argument that is neither a flag nor the value of one.
        args.iter()
            .enumerate()
            .find(|(at, arg)| !is_flag(arg) && !(*at > 0 && args[*at - 1] == IN_FLAG))
            .map(|(_, arg)| arg.clone())
    }
    .map(|arg| std::path::absolute(&arg).unwrap_or_else(|_| PathBuf::from(arg)));
    Some(Request::Tab { path, search })
}

/// The path among the command-line arguments (without the program name): the first one that is
/// not a `--flag`. Flags belong to other units.
pub fn path_arg(args: impl IntoIterator<Item = OsString>) -> Option<OsString> {
    args.into_iter().find(|arg| !is_flag(arg)).map(unquote_root)
}

/// The folder handler passes a drive as `"X:\"`, where the last backslash escapes the closing
/// quote, so the argument arrives as `X:"` (Y5 S4). A Windows path cannot hold a quote, so one at
/// the end stood for that backslash.
pub(crate) fn unquote_root(arg: OsString) -> OsString {
    if cfg!(windows)
        && let Some(rest) = arg.to_str().and_then(|text| text.strip_suffix('"'))
    {
        return OsString::from(format!("{rest}\\"));
    }
    arg
}

/// True for an argument that starts with `--`.
pub fn is_flag(arg: &OsString) -> bool {
    arg.to_string_lossy().starts_with("--")
}

/// True for a `--flag` that belongs to another mode (not `--new-window`, `--select` or
/// `--background`, which are this mode; `--agent` is the old name of `--background`).
pub fn is_other_mode_flag(arg: &OsString) -> bool {
    is_flag(arg)
        && arg != NEW_WINDOW_FLAG
        && arg != SELECT_FLAG
        && arg != TAB_FLAG
        && arg != SEARCH_FLAG
        && arg != IN_FLAG
        && !is_background_flag(arg)
}

/// True for `--background` and its old name `--agent`.
pub fn is_background_flag(arg: &OsString) -> bool {
    arg == BACKGROUND_FLAG || arg == AGENT_FLAG
}

/// Reads one line of at most [`MAX_MESSAGE`] bytes from `reader`, without its line ending.
/// `None` when the line is longer, or the stream failed.
fn read_line(reader: impl Read) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut reader = std::io::BufReader::new(reader.take(MAX_MESSAGE as u64 + 1));
    reader.read_until(b'\n', &mut line).ok()?;
    if line.len() > MAX_MESSAGE {
        return None;
    }
    while matches!(line.last(), Some(b'\n' | b'\r')) {
        line.pop();
    }
    Some(line)
}

/// Turns the bytes of a message into a request. Empty means "show"; text that is not UTF-8, or
/// has a NUL, is dropped.
pub fn parse_message(bytes: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text.contains('\0') {
        return None;
    }
    let text = text.trim();
    Some(if text.is_empty() {
        Request::Show
    } else if text == "~" {
        Request::Wake
    } else if let Some(path) = text.strip_prefix('>') {
        let path = path.trim();
        if path.is_empty() {
            return None;
        }
        Request::Select(PathBuf::from(path))
    } else if let Some(rest) = text.strip_prefix('@') {
        let (path, search) = rest.split_once('\t').unwrap_or((rest, ""));
        let (path, search) = (path.trim(), search.trim());
        Request::Tab {
            path: (!path.is_empty()).then(|| PathBuf::from(path)),
            search: (!search.is_empty()).then(|| search.to_owned()),
        }
    } else if let Some(path) = text.strip_prefix('+') {
        let path = path.trim();
        Request::NewWindow {
            path: (!path.is_empty()).then(|| PathBuf::from(path)),
        }
    } else {
        Request::Open(PathBuf::from(text))
    })
}

/// A user name made safe for a socket name.
fn user_name() -> String {
    let raw = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    if clean.is_empty() {
        "user".to_owned()
    } else {
        clean
    }
}

type SocketName = (interprocess::local_socket::Name<'static>, Option<PathBuf>);

/// Debug builds: `DISK_ATLAS_INSTANCE=<tag>` gives a separate instance (`-<tag>` on the name),
/// so parallel lane sessions do not hand their launches to each other's app. Letters, digits
/// and `-` only, at most 32; anything else is ignored. Release builds always use the one name.
pub fn debug_instance_tag() -> String {
    if !cfg!(debug_assertions) {
        return String::new();
    }
    std::env::var("DISK_ATLAS_INSTANCE")
        .ok()
        .filter(|tag| {
            !tag.is_empty()
                && tag.len() <= 32
                && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        .map(|tag| format!("-{tag}"))
        .unwrap_or_default()
}

/// The socket's name for this user: `DiskAtlas-<user>` on Windows (a pipe), a file elsewhere
/// (returned too, to remove a stale one).
fn socket_name() -> std::io::Result<SocketName> {
    #[cfg(windows)]
    {
        use interprocess::local_socket::{GenericNamespaced, ToNsName};
        let name = format!("DiskAtlas-{}{}", user_name(), debug_instance_tag())
            .to_ns_name::<GenericNamespaced>()?;
        Ok((name, None))
    }
    #[cfg(not(windows))]
    {
        use interprocess::local_socket::{GenericFilePath, ToFsName};
        let path = match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("disk-atlas.sock"),
            None => std::env::temp_dir().join(format!("disk-atlas-{}.sock", user_name())),
        };
        let name = path.clone().to_fs_name::<GenericFilePath>()?;
        Ok((name, Some(path)))
    }
}

/// What [`claim`] found.
pub enum Claim {
    /// Another instance took the request; this process should exit.
    Forwarded,
    /// This process is the instance; requests from later launches arrive on the channel given to
    /// [`claim`].
    Primary,
    /// No socket could be had; run without single instance.
    Unavailable,
}

/// Hands `request` to a running instance, or becomes the instance; later launches' requests are
/// sent into `sender`.
pub fn claim(request: &Request, sender: &RequestSender) -> Claim {
    if forward(request).is_ok() {
        return Claim::Forwarded;
    }
    let Ok((name, file)) = socket_name() else {
        tracing::warn!("single instance: no socket name; running without it");
        return Claim::Unavailable;
    };
    let mut listener = ListenerOptions::new().name(name.clone()).create_sync();
    if let (Err(_), Some(file)) = (&listener, &file) {
        // Nobody answered, so a socket file left by a crashed run is stale: remove it, retry once.
        std::fs::remove_file(file).ok();
        listener = ListenerOptions::new().name(name).create_sync();
    }
    let listener = match listener {
        Ok(listener) => listener,
        Err(error) => {
            tracing::warn!(%error, "single instance: cannot listen; running without it");
            return Claim::Unavailable;
        }
    };
    let sender = sender.clone();
    match thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || accept_loop(&listener, &sender))
    {
        Ok(_) => Claim::Primary,
        Err(error) => {
            tracing::warn!(%error, "single instance: listener thread failed");
            Claim::Unavailable
        }
    }
}

/// Sends `request` to the instance that listens, if one does.
pub(crate) fn forward(request: &Request) -> std::io::Result<()> {
    if *request == Request::Quit {
        return Err(std::io::Error::other("quit cannot be sent"));
    }
    let (name, _) = socket_name()?;
    let mut stream = Stream::connect(name)?;
    allow_foreground();
    let line = match request {
        Request::Show => String::new(),
        Request::Open(path) => path.to_string_lossy().into_owned(),
        Request::Select(path) => format!(">{}", path.to_string_lossy()),
        Request::NewWindow { path: Some(path) } => format!("+{}", path.to_string_lossy()),
        Request::NewWindow { path: None } => "+".to_owned(),
        Request::Wake => "~".to_owned(),
        Request::Tab { path, search } => format!(
            "@{}\t{}",
            path.as_ref()
                .map_or(String::new(), |p| p.to_string_lossy().into_owned()),
            search
                .as_deref()
                .unwrap_or("")
                .replace(['\t', '\n', '\r'], " ")
        ),
        Request::Quit => return Err(std::io::Error::other("quit cannot be sent")),
    };
    if line.len() >= MAX_MESSAGE || line.contains(['\n', '\r', '\0']) {
        return Err(std::io::Error::other("path cannot be sent"));
    }
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

/// Windows lets only the process the user just launched take the foreground; this launch passes
/// that right on so the running window can come forward when it serves the request.
#[cfg(windows)]
#[allow(unsafe_code)]
fn allow_foreground() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: takes a process id by value and touches no memory of ours.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

#[cfg(not(windows))]
fn allow_foreground() {}

fn accept_loop(listener: &interprocess::local_socket::Listener, sender: &RequestSender) {
    let readers = Arc::new(AtomicUsize::new(0));
    for connection in listener.incoming() {
        let Ok(stream) = connection else { continue };
        if readers.fetch_add(1, Ordering::AcqRel) >= MAX_READERS {
            readers.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let (line_tx, line_rx) = mpsc::channel();
        let guard = Arc::clone(&readers);
        let spawned = thread::Builder::new()
            .name("single-instance-read".into())
            .spawn(move || {
                line_tx.send(read_line(stream)).ok();
                guard.fetch_sub(1, Ordering::AcqRel);
            });
        if spawned.is_err() {
            readers.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        // The reader may stay blocked on a client that never writes; its slot frees when the
        // client goes away. The message is dropped after the limit.
        if let Ok(Some(bytes)) = line_rx.recv_timeout(READ_TIMEOUT)
            && let Some(request) = parse_message(&bytes)
            && sender.try_send(request).is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_atlas_flags_make_a_tab_request() {
        let args = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(tab_request(&args(&["C:\\a"])), None);
        let Some(Request::Tab { path, search }) = tab_request(&args(&["--tab", "C:\\a"])) else {
            panic!("a tab request");
        };
        assert_eq!((path, search), (Some(PathBuf::from("C:\\a")), None));
        // The search text is never taken for a path.
        let Some(Request::Tab { path, search }) =
            tab_request(&args(&["--search", "two words", "--in", "C:\\b"]))
        else {
            panic!("a tab request");
        };
        assert_eq!(path, Some(PathBuf::from("C:\\b")));
        assert_eq!(search.as_deref(), Some("two words"));
    }

    use super::*;

    #[test]
    fn messages_are_bounded_and_checked() {
        assert_eq!(parse_message(b""), Some(Request::Show));
        assert_eq!(parse_message(b"  \r"), Some(Request::Show));
        assert_eq!(
            parse_message(b"C:\\Users\\a"),
            Some(Request::Open(PathBuf::from("C:\\Users\\a")))
        );
        assert_eq!(
            parse_message(b">C:/Users/a/b.jpg"),
            Some(Request::Select(PathBuf::from("C:/Users/a/b.jpg")))
        );
        assert_eq!(parse_message(b">"), None);
        assert_eq!(parse_message(b"+"), Some(Request::NewWindow { path: None }));
        assert_eq!(
            parse_message(b"+/home/a"),
            Some(Request::NewWindow {
                path: Some(PathBuf::from("/home/a"))
            })
        );
        // `~` only claims the instance. A path that merely starts with it is a path, and nothing
        // on the wire makes the running instance quit.
        assert_eq!(parse_message(b"~"), Some(Request::Wake));
        assert_eq!(
            parse_message(b"@C:\\a\tfind me"),
            Some(Request::Tab {
                path: Some(PathBuf::from("C:\\a")),
                search: Some("find me".into())
            })
        );
        assert_eq!(
            parse_message(b"@\t"),
            Some(Request::Tab {
                path: None,
                search: None
            })
        );
        assert_eq!(
            parse_message(
                b" ~
"
            ),
            Some(Request::Wake)
        );
        assert_eq!(
            parse_message(b"~a"),
            Some(Request::Open(PathBuf::from("~a")))
        );
        for text in ["quit", "Quit", "!quit", "~quit", "+quit"] {
            assert_ne!(
                parse_message(text.as_bytes()),
                Some(Request::Quit),
                "{text}"
            );
        }
        assert_eq!(parse_message(&[0xff, 0xfe, b'a']), None);
        assert_eq!(parse_message(b"a\0b"), None);
        let long = vec![b'a'; MAX_MESSAGE + 10];
        assert_eq!(read_line(&long[..]), None);
        let mut exact = vec![b'a'; MAX_MESSAGE - 1];
        exact.push(b'\n');
        assert_eq!(
            read_line(&exact[..]).map(|line| line.len()),
            Some(MAX_MESSAGE - 1)
        );
        assert_eq!(read_line(&b"one\ntwo\n"[..]), Some(b"one".to_vec()));
    }

    #[test]
    fn select_is_this_mode_and_its_file_is_the_path() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(!is_other_mode_flag(&OsString::from(SELECT_FLAG)));
        assert!(is_other_mode_flag(&OsString::from("--pick")));
        assert_eq!(
            path_arg(args(&["--select", "D:/x/a.jpg"])),
            Some(OsString::from("D:/x/a.jpg"))
        );
    }

    #[test]
    fn first_non_flag_argument_is_the_path() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(path_arg(args(&[])), None);
        assert_eq!(path_arg(args(&["--agent"])), None);
        assert_eq!(path_arg(args(&["--background"])), None);
        assert_eq!(
            path_arg(args(&["--pick", "D:\\x", "E:\\y"])),
            Some(OsString::from("D:\\x"))
        );
    }

    #[test]
    fn background_flags_are_this_mode_and_quit_has_no_wire_form() {
        let arg = |text: &str| OsString::from(text);
        assert!(!is_other_mode_flag(&arg("--background")));
        assert!(!is_other_mode_flag(&arg("--agent")));
        assert!(!is_other_mode_flag(&arg("--new-window")));
        assert!(is_other_mode_flag(&arg("--pick")));
        assert!(is_other_mode_flag(&arg("--portal")));
        // `forward` refuses before it connects to anything, so no running instance is touched.
        assert!(forward(&Request::Quit).is_err());
    }
}
