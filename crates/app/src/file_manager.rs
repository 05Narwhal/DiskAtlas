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

//! `disk-atlas --file-manager`: the `org.freedesktop.FileManager1` service (Linux), so a browser's
//! "Show in folder" and other programs' "Show in file manager" reach Disk Atlas while it is the
//! default file manager (Y2 U3, item 14). The service has no window and no GPUI: each request is
//! handed to the same command line a user would type (`disk-atlas <folder>`,
//! `disk-atlas --select <item>`), which the running window serves.
//!
//! Everything that arrives over D-Bus is untrusted: at most [`MAX_URIS`] URIs of at most
//! [`MAX_URI_BYTES`] bytes are looked at, only `file:` URIs on this machine are used, and the
//! paths are passed as arguments, never through a shell.

use std::path::PathBuf;

/// The most URIs of one call that are used.
const MAX_URIS: usize = 64;
/// The longest URI that is used.
const MAX_URI_BYTES: usize = 4096;

/// The local paths named by `uris`: `file:///path` and `file://localhost/path`, percent-decoded.
/// Anything else (another scheme, another host, a relative or empty path, a NUL byte, a URI too
/// long) is dropped, as is everything past the first [`MAX_URIS`].
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn paths_from_uris<S: AsRef<str>>(uris: &[S]) -> Vec<PathBuf> {
    uris.iter()
        .take(MAX_URIS)
        .filter_map(|uri| path_from_uri(uri.as_ref()))
        .collect()
}

fn path_from_uri(uri: &str) -> Option<PathBuf> {
    if uri.len() > MAX_URI_BYTES {
        return None;
    }
    let rest = uri
        .get(..5)
        .filter(|head| head.eq_ignore_ascii_case("file:"))?;
    let rest = &uri[rest.len()..];
    let rest = rest.strip_prefix("//")?;
    let path = match rest.split_once('/') {
        Some(("" | "localhost", path)) => path,
        _ => return None,
    };
    // A query or a fragment is not part of a file name.
    let path = path.split(['?', '#']).next()?;
    let mut bytes = vec![b'/'];
    let mut raw = path.bytes();
    while let Some(byte) = raw.next() {
        if byte == b'%' {
            let high = hex_digit(raw.next()?)?;
            let low = hex_digit(raw.next()?)?;
            bytes.push(high << 4 | low);
        } else {
            bytes.push(byte);
        }
    }
    if bytes.contains(&0) {
        return None;
    }
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    };
    #[cfg(not(unix))]
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    Some(path)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The text of the D-Bus activation file that starts `exe --file-manager` when something asks for
/// `org.freedesktop.FileManager1`. `None` when `exe` has a character the file format cannot hold
/// in an `Exec` line without quoting rules this file does not use.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn activation_file(exe: &str) -> Option<String> {
    if exe.is_empty()
        || !exe.starts_with('/')
        || exe
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '\\' | '%'))
    {
        return None;
    }
    Some(format!(
        "[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={exe} --file-manager\n"
    ))
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::print_stderr)]
pub fn run() -> i32 {
    eprintln!("--file-manager is for Linux: it serves org.freedesktop.FileManager1");
    2
}

#[cfg(target_os = "linux")]
pub use service::run;

#[cfg(target_os = "linux")]
mod service {
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::paths_from_uris;
    use crate::platform::single_instance::SELECT_FLAG;

    const BUS_NAME: &str = "org.freedesktop.FileManager1";
    const OBJECT_PATH: &str = "/org/freedesktop/FileManager1";
    /// The service leaves after this long with no request.
    const IDLE: Duration = Duration::from_secs(5 * 60);

    struct FileManager {
        last: Arc<Mutex<Instant>>,
    }

    impl FileManager {
        /// Runs `disk-atlas [--select] <path>` for each path, so the running window serves it.
        fn open(&self, paths: Vec<PathBuf>, select: bool) {
            if let Ok(mut last) = self.last.lock() {
                *last = Instant::now();
            }
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            for path in paths {
                let mut command = Command::new(&exe);
                if select {
                    command.arg(SELECT_FLAG);
                }
                command
                    .arg(&path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Ok(mut child) = command.spawn() {
                    // The launch hands the path to the running window and ends; reap it.
                    std::thread::spawn(move || child.wait().ok());
                }
            }
        }
    }

    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl FileManager {
        fn show_folders(&self, uris: Vec<String>, _startup_id: String) {
            self.open(paths_from_uris(&uris), false);
        }

        fn show_items(&self, uris: Vec<String>, _startup_id: String) {
            self.open(paths_from_uris(&uris), true);
        }

        /// Disk Atlas shows the properties of the item in its own Properties window once it is
        /// selected; here the item is shown.
        fn show_item_properties(&self, uris: Vec<String>, _startup_id: String) {
            self.open(paths_from_uris(&uris), true);
        }
    }

    /// Serves the bus name until five minutes pass with no request. Exit code 0, or 2 when the
    /// session bus or the name is not available (another file manager owns it).
    #[allow(clippy::print_stderr)]
    pub fn run() -> i32 {
        let last = Arc::new(Mutex::new(Instant::now()));
        let service = FileManager {
            last: Arc::clone(&last),
        };
        let connection = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.name(BUS_NAME))
            .and_then(|builder| builder.serve_at(OBJECT_PATH, service))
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
            if last.lock().map_or(Duration::ZERO, |last| last.elapsed()) >= IDLE {
                return 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_become_paths() {
        let paths = paths_from_uris(&[
            "file:///home/j/a%20b.txt",
            "file://localhost/tmp/x",
            "FILE:///srv/caf%C3%A9",
            "file:///",
        ]);
        assert_eq!(
            paths,
            [
                PathBuf::from("/home/j/a b.txt"),
                PathBuf::from("/tmp/x"),
                PathBuf::from("/srv/café"),
                PathBuf::from("/"),
            ]
        );
    }

    #[test]
    fn hostile_uris_are_dropped() {
        let long = format!("file:///{}", "a".repeat(MAX_URI_BYTES));
        let many: Vec<String> = (0..200).map(|n| format!("file:///d/{n}")).collect();
        assert_eq!(paths_from_uris(&many).len(), MAX_URIS);
        assert!(
            paths_from_uris(&[
                "http://example.com/x",
                "file://evil.example/etc/passwd",
                "file:relative",
                "file:///a%00b",
                "file:///a%zz",
                "file:///a%4",
                "",
                "file:",
                "file://",
                long.as_str(),
            ])
            .is_empty()
        );
        // A query or fragment is not a file name.
        assert_eq!(
            paths_from_uris(&["file:///a/b?x=1#y"]),
            [PathBuf::from("/a/b")]
        );
    }

    #[test]
    fn the_activation_file_names_the_program_and_the_mode() {
        let text = activation_file("/usr/bin/disk-atlas").unwrap();
        assert!(text.contains("Name=org.freedesktop.FileManager1\n"));
        assert!(text.contains("Exec=/usr/bin/disk-atlas --file-manager\n"));
        for bad in ["", "disk-atlas", "/opt/my app/x", "/a\"b", "/a%b", "/a\nb"] {
            assert_eq!(activation_file(bad), None, "{bad:?}");
        }
    }
}
