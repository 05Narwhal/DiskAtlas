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

//! What the path field accepts (`x1-explorer-parity.md` 3.4), as pure functions: text in, a
//! place out. Nothing here touches a disk; the field resolves the result on a background thread.
//!
//! Accepted: host paths, `~`, `%VAR%`, `shell:` names, and the app's own form for places inside
//! disks (the names of the breadcrumb joined by `/`, which is what "Copy as path" writes).

use std::path::{Path, PathBuf};

use crate::state::sources::SourceId;

/// The longest text the field takes. Longer input is refused, not cut: a cut path would go
/// somewhere the user did not type.
pub const MAX_INPUT: usize = 4096;

/// What the text names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A folder of this computer, absolute.
    Host(PathBuf),
    /// A place inside a disk or image: the names from the volume down, the volume first.
    Inside(Vec<String>),
}

/// Why the text cannot be used. [`message`](Self::message) is the sentence under the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    Empty,
    TooLong,
    UnknownVariable(String),
    UnknownShell(String),
    /// A raw device (`/dev/disk2`, `\\.\PhysicalDrive1`): disks open from the sidebar.
    Device,
    /// No place Disk Atlas has open holds it.
    NoPlace,
    /// The place is open but the folder is not there.
    NotFound,
}

impl PathError {
    pub fn message(&self) -> String {
        match self {
            Self::Empty => "Type a path.".into(),
            Self::TooLong => "That path is too long.".into(),
            Self::UnknownVariable(name) => format!("There is no variable called {name}."),
            Self::UnknownShell(name) => {
                format!("\u{201c}shell:{name}\u{201d} is not a known folder.")
            }
            Self::Device => "Open disks from the sidebar.".into(),
            Self::NoPlace => "That folder is not in a place that is open.".into(),
            Self::NotFound => "There is no such folder.".into(),
        }
    }
}

/// The outside world the parser reads, so tests need no environment.
pub struct Env<'a> {
    pub home: Option<&'a Path>,
    pub var: &'a dyn Fn(&str) -> Option<String>,
    /// Gets the name in lower case: `shell:` names do not care about case.
    pub shell: &'a dyn Fn(&str) -> Option<PathBuf>,
}

/// Reads `input`.
pub fn parse(input: &str, env: &Env) -> Result<Target, PathError> {
    if input.len() > MAX_INPUT {
        return Err(PathError::TooLong);
    }
    let text = input.trim().trim_matches('"').trim();
    if text.is_empty() || text.contains('\0') {
        return Err(PathError::Empty);
    }
    if is_device(text) {
        return Err(PathError::Device);
    }
    if let Some(rest) = strip_prefix_ignore_case(text, "shell:") {
        let (name, tail) = rest
            .find(['/', '\\'])
            .map_or((rest, ""), |at| (&rest[..at], &rest[at + 1..]));
        let base = (env.shell)(&name.trim().to_ascii_lowercase())
            .ok_or_else(|| PathError::UnknownShell(name.into()))?;
        return Ok(Target::Host(join_tail(base, tail)));
    }
    let expanded = expand_variables(text, env)?;
    if expanded == "~" || expanded.starts_with("~/") || expanded.starts_with("~\\") {
        let home = env.home.ok_or(PathError::NoPlace)?;
        return Ok(Target::Host(join_tail(home.to_path_buf(), &expanded[1..])));
    }
    if is_host_absolute(&expanded) {
        return Ok(Target::Host(normalize(&expanded)));
    }
    let names: Vec<String> = expanded
        .split(['/', '\\'])
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    if names.is_empty() {
        return Err(PathError::Empty);
    }
    Ok(Target::Inside(names))
}

fn is_device(text: &str) -> bool {
    text.starts_with("\\\\.\\") || text.starts_with("\\\\?\\") || text.starts_with("/dev/")
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// `base` with `tail` (a relative path with either separator) added.
fn join_tail(mut base: PathBuf, tail: &str) -> PathBuf {
    for part in tail.split(['/', '\\']).filter(|part| !part.is_empty()) {
        base.push(part);
    }
    base
}

/// `C:` is a drive, `C:\x` and `/x` are paths from a root, a UNC `\\server\share` is a share.
fn is_host_absolute(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    drive || text.starts_with('/') || text.starts_with("\\\\")
}

/// Drops `.` parts and settles `..` without touching the disk, so `C:\a\..\b` is `C:\b`. A bare
/// drive letter gets its root.
fn normalize(text: &str) -> PathBuf {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let (mut out, rest) = if drive {
        (PathBuf::from(format!("{}:\\", &text[..1])), &text[2..])
    } else if let Some(rest) = text.strip_prefix("\\\\") {
        (PathBuf::from("\\\\"), rest)
    } else {
        (PathBuf::from("/"), text)
    };
    let floor = out.components().count();
    for part in rest.split(['/', '\\']).filter(|part| !part.is_empty()) {
        match part {
            "." => {}
            ".." => {
                // Never above the root.
                if out.components().count() > floor {
                    out.pop();
                }
            }
            part => out.push(part),
        }
    }
    out
}

/// Replaces each `%NAME%`. A lone `%` is text. One pass: a value is not expanded again.
fn expand_variables(text: &str, env: &Env) -> Result<String, PathError> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('%') {
            Some(close) if close > 0 => {
                let name = &after[..close];
                let value =
                    (env.var)(name).ok_or_else(|| PathError::UnknownVariable(name.into()))?;
                out.push_str(&value);
                rest = &after[close + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// One place the text can resolve into: a source and, for a host source, where it starts.
#[derive(Debug, Clone)]
pub struct Place {
    pub source: SourceId,
    /// The name of the volume, as the breadcrumb's first segment.
    pub label: String,
    /// The host folder at the top of the source; `None` for a disk.
    pub root: Option<PathBuf>,
}

/// The source holding `target` and the names to walk from its root.
pub fn plan(target: &Target, places: &[Place]) -> Result<(SourceId, Vec<String>), PathError> {
    match target {
        Target::Host(path) => places
            .iter()
            .filter_map(|place| {
                let root = place.root.as_deref()?;
                Some((place, relative(path, root)?))
            })
            // The deepest root wins: Documents beats Home for a path in Documents.
            .max_by_key(|(place, _)| {
                place
                    .root
                    .as_ref()
                    .map_or(0, |root| root.components().count())
            })
            .map(|(place, names)| (place.source, names))
            .ok_or(PathError::NoPlace),
        Target::Inside(names) => {
            let (first, rest) = names.split_first().ok_or(PathError::Empty)?;
            places
                .iter()
                .find(|place| place.root.is_none() && place.label.eq_ignore_ascii_case(first))
                .map(|place| (place.source, rest.to_vec()))
                .ok_or(PathError::NoPlace)
        }
    }
}

/// The names of `path` below `root`, when it is inside it. Windows paths compare without case.
fn relative(path: &Path, root: &Path) -> Option<Vec<String>> {
    let mut have = path.components();
    for want in root.components() {
        let got = have.next()?;
        let (a, b) = (
            got.as_os_str().to_string_lossy(),
            want.as_os_str().to_string_lossy(),
        );
        let same = if cfg!(windows) {
            a.eq_ignore_ascii_case(&b)
        } else {
            a == b
        };
        if !same {
            return None;
        }
    }
    Some(
        have.map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(home: &'a Path) -> Env<'a> {
        Env {
            home: Some(home),
            var: &|name| (name == "USERPROFILE").then(|| "C:\\Users\\a".to_owned()),
            shell: &|name| (name == "downloads").then(|| PathBuf::from("C:\\Users\\a\\Downloads")),
        }
    }

    #[cfg(windows)]
    #[test]
    fn host_paths_home_variables_and_shell_names() {
        let home = PathBuf::from("C:\\Users\\a");
        let e = env(&home);
        assert_eq!(
            parse("  \"C:\\Users\\a\\..\\b\\.\"  ", &e),
            Ok(Target::Host(PathBuf::from("C:\\Users\\b")))
        );
        assert_eq!(parse("c:", &e), Ok(Target::Host(PathBuf::from("c:\\"))));
        assert_eq!(
            parse("~/Documents", &e),
            Ok(Target::Host(home.join("Documents")))
        );
        assert_eq!(
            parse("%USERPROFILE%\\Music", &e),
            Ok(Target::Host(PathBuf::from("C:\\Users\\a").join("Music")))
        );
        assert_eq!(
            parse("shell:Downloads\\x", &e),
            Ok(Target::Host(
                PathBuf::from("C:\\Users\\a\\Downloads").join("x")
            ))
        );
        assert_eq!(
            parse("%NOPE%", &e),
            Err(PathError::UnknownVariable("NOPE".into()))
        );
        assert_eq!(
            parse("shell:nope", &e),
            Err(PathError::UnknownShell("nope".into()))
        );
    }

    #[test]
    fn the_apps_own_form_round_trips_and_devices_are_refused() {
        let home = PathBuf::from("/h");
        let e = env(&home);
        assert_eq!(
            parse("Macintosh HD/Users/a", &e),
            Ok(Target::Inside(vec![
                "Macintosh HD".into(),
                "Users".into(),
                "a".into()
            ]))
        );
        assert_eq!(parse("/dev/disk2", &e), Err(PathError::Device));
        assert_eq!(parse("\\\\.\\PhysicalDrive1", &e), Err(PathError::Device));
    }

    #[test]
    fn hostile_text_is_refused_or_harmless() {
        let home = PathBuf::from("/h");
        let e = env(&home);
        assert_eq!(parse("", &e), Err(PathError::Empty));
        assert_eq!(parse("a\0b", &e), Err(PathError::Empty));
        assert_eq!(
            parse(&"a".repeat(MAX_INPUT + 1), &e),
            Err(PathError::TooLong)
        );
        // A lone percent sign is text; `..` cannot climb above the root; a variable's value is
        // not expanded again.
        assert_eq!(parse("/../../x", &e), Ok(Target::Host(PathBuf::from("/x"))));
        assert_eq!(parse("a%b", &e), Ok(Target::Inside(vec!["a%b".into()])));
        assert_eq!(parse("%", &e), Ok(Target::Inside(vec!["%".into()])));
        assert_eq!(parse("%%", &e), Ok(Target::Inside(vec!["%%".into()])));
    }

    #[test]
    fn the_deepest_root_holds_a_host_path() {
        let places = vec![
            Place {
                source: SourceId::for_test(1),
                label: "Home".into(),
                root: Some(PathBuf::from("/home/a")),
            },
            Place {
                source: SourceId::for_test(2),
                label: "Documents".into(),
                root: Some(PathBuf::from("/home/a/Documents")),
            },
            Place {
                source: SourceId::for_test(3),
                label: "Macintosh HD".into(),
                root: None,
            },
        ];
        let host = Target::Host(PathBuf::from("/home/a/Documents/x/y"));
        assert_eq!(
            plan(&host, &places).unwrap(),
            (SourceId::for_test(2), vec!["x".to_owned(), "y".to_owned()])
        );
        assert_eq!(
            plan(&Target::Host(PathBuf::from("/home/b")), &places),
            Err(PathError::NoPlace)
        );
        let inside = Target::Inside(vec!["macintosh hd".into(), "Users".into()]);
        assert_eq!(
            plan(&inside, &places).unwrap(),
            (SourceId::for_test(3), vec!["Users".to_owned()])
        );
    }
}
