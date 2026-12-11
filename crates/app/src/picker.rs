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

//! The file picker's command line, its filters and its answer (`x1-explorer-parity.md` 7,
//! `docs/file-picker.md`). Pure: no GPUI. `disk-atlas --pick <mode> [options]` opens the
//! workspace as a dialog; the answer is one JSON object on standard output and the exit code
//! (0 picked, 1 cancelled, 2 bad arguments). The session lives in a process-wide global so any
//! view can ask whether it is a picker.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Most filters one launch may name.
const MAX_FILTERS: usize = 32;
/// Most patterns one filter may hold.
const MAX_PATTERNS: usize = 64;
/// Longest pattern, in bytes.
const MAX_PATTERN: usize = 256;
/// Longest suggested name, in bytes (file names stop well short of it).
const MAX_NAME: usize = 255;

/// What the dialog asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickMode {
    /// One existing file.
    Open,
    /// One or more existing files.
    OpenMultiple,
    /// A name in a folder, to be written.
    Save,
    /// One existing folder.
    Folder,
}

impl PickMode {
    /// The window title when `--title` is not given.
    pub const fn default_title(self) -> &'static str {
        match self {
            Self::Open | Self::OpenMultiple => "Open",
            Self::Save => "Save as",
            Self::Folder => "Select folder",
        }
    }

    /// The label of the primary button.
    pub const fn button(self) -> &'static str {
        match self {
            Self::Open | Self::OpenMultiple => "Open",
            Self::Save => "Save",
            Self::Folder => "Select folder",
        }
    }
}

/// One entry of the filter choice: "Images|*.png;*.jpg".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// What the choice says.
    pub label: String,
    /// The globs, `*` and `?` wildcards, matched against the file name without case.
    pub patterns: Vec<String>,
}

impl Filter {
    /// True when `file_name` matches one of the patterns.
    pub fn matches(&self, file_name: &str) -> bool {
        let name = file_name.to_lowercase();
        self.patterns
            .iter()
            .any(|pattern| glob(&pattern.to_lowercase(), &name))
    }

    /// The extension of the first `*.ext` pattern, without the dot, when it names one plainly.
    fn first_extension(&self) -> Option<&str> {
        self.patterns.iter().find_map(|pattern| {
            let ext = pattern.strip_prefix("*.")?;
            (!ext.is_empty() && !ext.contains(['*', '?', '.'])).then_some(ext)
        })
    }
}

/// Wildcard match of `pattern` against `text` (both already case-folded): `*` is any run, `?`
/// one character. Iterative with one backtrack point, so the cost is bounded by the product of
/// the two lengths.
fn glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) && pattern[p] != '*' {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// The arguments of one picker launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickArgs {
    /// What is asked for.
    pub mode: PickMode,
    /// The window title.
    pub title: String,
    /// The folder to start in.
    pub start: Option<PathBuf>,
    /// The suggested file name (save).
    pub name: Option<String>,
    /// The filter choice, in order; empty for none.
    pub filters: Vec<Filter>,
    /// The filter chosen at start (`--filter-index`); 0 when not given or past the end.
    pub filter_index: usize,
    /// The window to be modal to and centred over.
    pub parent: Option<u64>,
    /// Files inside disks and images may be picked.
    pub allow_disks: bool,
}

/// Parses the arguments after the program name. The message of an error is for standard error.
pub fn parse(args: impl Iterator<Item = OsString>) -> Result<PickArgs, String> {
    let mut args = args;
    let mut mode = None;
    let mut title = None;
    let mut start = None;
    let mut name = None;
    let mut filters = Vec::new();
    let mut filter_index = 0_usize;
    let mut parent = None;
    let mut allow_disks = false;
    while let Some(arg) = args.next() {
        let arg = arg
            .into_string()
            .map_err(|_| "arguments must be valid UTF-8".to_owned())?;
        let mut value = |option: &str| {
            args.next()
                .ok_or_else(|| format!("{option} needs a value"))?
                .into_string()
                .map_err(|_| format!("the value of {option} must be valid UTF-8"))
        };
        match arg.as_str() {
            "--pick" => {
                if mode.is_some() {
                    return Err("--pick is given twice".to_owned());
                }
                mode = Some(match value("--pick")?.as_str() {
                    "open" => PickMode::Open,
                    "open-multiple" => PickMode::OpenMultiple,
                    "save" => PickMode::Save,
                    "folder" => PickMode::Folder,
                    other => {
                        return Err(format!(
                            "unknown mode \"{other}\" (open, open-multiple, save or folder)"
                        ));
                    }
                });
            }
            "--title" => title = Some(value("--title")?),
            "--start" => start = Some(PathBuf::from(value("--start")?)),
            "--name" => {
                let given = value("--name")?;
                if given.len() > MAX_NAME || given.contains(['/', '\\']) {
                    return Err("--name must be a file name, not a path".to_owned());
                }
                name = Some(given);
            }
            "--filter" => {
                if filters.len() >= MAX_FILTERS {
                    return Err(format!("at most {MAX_FILTERS} filters"));
                }
                filters.push(parse_filter(&value("--filter")?)?);
            }
            "--filter-index" => {
                let given = value("--filter-index")?;
                filter_index = given
                    .parse()
                    .map_err(|_| format!("--filter-index \"{given}\" is not a number"))?;
            }
            "--parent" => parent = Some(parse_window_id(&value("--parent")?)?),
            "--allow-disks" => allow_disks = true,
            other => return Err(format!("unknown argument \"{other}\"")),
        }
    }
    let mode = mode.ok_or_else(|| "--pick <mode> is required".to_owned())?;
    Ok(PickArgs {
        title: title.unwrap_or_else(|| mode.default_title().to_owned()),
        mode,
        start,
        name,
        filter_index: if filter_index < filters.len() {
            filter_index
        } else {
            0
        },
        filters,
        parent,
        allow_disks,
    })
}

/// "Label|*.a;*.b".
fn parse_filter(text: &str) -> Result<Filter, String> {
    let (label, list) = text
        .split_once('|')
        .ok_or_else(|| format!("filter \"{text}\" needs the form Label|*.ext;*.ext"))?;
    let patterns: Vec<String> = list
        .split(';')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_owned)
        .collect();
    if patterns.is_empty() {
        return Err(format!("filter \"{text}\" has no pattern"));
    }
    if patterns.len() > MAX_PATTERNS || patterns.iter().any(|p| p.len() > MAX_PATTERN) {
        return Err(format!("filter \"{text}\" is too long"));
    }
    Ok(Filter {
        label: label.trim().to_owned(),
        patterns,
    })
}

/// A window id: decimal, or hexadecimal with a 0x prefix.
fn parse_window_id(text: &str) -> Result<u64, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("--parent \"{text}\" is not a window id"))
}

/// The answer as one JSON object. A path that is not UTF-8 is written lossily.
pub fn output_json(paths: &[PathBuf], filter: usize) -> String {
    let mut out = String::from("{\"paths\":[");
    for (at, path) in paths.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        json_string(&path.to_string_lossy(), &mut out);
    }
    out.push_str(&format!("],\"filter\":{filter}}}"));
    out
}

fn json_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The name to save under: `name` trimmed, with the extension of the filter's first `*.ext`
/// appended when the name has none.
pub fn save_name(name: &str, filter: Option<&Filter>) -> String {
    let name = name.trim();
    let has_extension = Path::new(name)
        .extension()
        .is_some_and(|ext| !ext.is_empty());
    match filter.and_then(Filter::first_extension) {
        Some(ext) if !has_extension && !name.is_empty() && !name.ends_with('.') => {
            format!("{name}.{ext}")
        }
        _ => name.to_owned(),
    }
}

/// True when `name` can be one file's name here: not empty, not `.` or `..`, no separators, and
/// on Windows none of its reserved characters or device names.
pub fn valid_file_name(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.len() > MAX_NAME {
        return false;
    }
    if name.contains(['/', '\\', '\0']) {
        return false;
    }
    if cfg!(windows) {
        if name
            .chars()
            .any(|c| "<>:\"|?*".contains(c) || c.is_control())
        {
            return false;
        }
        if name.ends_with(['.', ' ']) {
            return false;
        }
        let stem = name.split('.').next().unwrap_or_default().to_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|device| {
                stem.strip_prefix(device)
                    .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0")
            });
        if reserved {
            return false;
        }
    }
    true
}

// ---- the session -----------------------------------------------------------------------------

static SESSION: OnceLock<PickArgs> = OnceLock::new();
static FILTER: AtomicUsize = AtomicUsize::new(0);
/// The filter before the last change, how many changes there were and when the last was.
static PREVIOUS: AtomicUsize = AtomicUsize::new(0);
static CHANGES: AtomicUsize = AtomicUsize::new(0);
static CHANGED_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Records this launch as a picker. Called once, before the window opens.
pub fn install(args: PickArgs) {
    FILTER.store(args.filter_index, Ordering::Relaxed);
    let _ = SESSION.set(args);
}

/// The picker session, or `None` in a normal launch.
pub fn active() -> Option<&'static PickArgs> {
    SESSION.get()
}

/// The index of the chosen filter (0 when there are none).
pub fn filter_index() -> usize {
    FILTER.load(Ordering::Relaxed)
}

/// Chooses a filter. An index past the end is ignored.
pub fn set_filter_index(index: usize) {
    if active().is_some_and(|args| index < args.filters.len()) {
        let before = FILTER.swap(index, Ordering::Relaxed);
        if before != index {
            PREVIOUS.store(before, Ordering::Relaxed);
            CHANGES.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut at) = CHANGED_AT.lock() {
                *at = Some(Instant::now());
            }
        }
    }
}

/// How a file's dimming changes now that the filter changed (X9 B6: the dim animates): the
/// change's number (it keys the animation), whether the file was dimmed before and whether it is
/// now. `None` when the filter did not change within `window`, or the file's state did not.
pub fn dim_change(name: &str, window: Duration) -> Option<(usize, bool, bool)> {
    let at = (*CHANGED_AT.lock().ok()?)?;
    if at.elapsed() > window {
        return None;
    }
    let args = active()?;
    let dims = |index: usize| args.filters.get(index).is_some_and(|f| !f.matches(name));
    let before = dims(PREVIOUS.load(Ordering::Relaxed));
    let now = dims(filter_index());
    (before != now).then(|| (CHANGES.load(Ordering::Relaxed), before, now))
}

/// The chosen filter.
pub fn current_filter() -> Option<&'static Filter> {
    active()?.filters.get(filter_index())
}

/// True when a file named `name` does not fit the chosen filter (it is drawn dimmed and cannot
/// be accepted). Never for a folder: the caller asks for files only.
pub fn dims_file(name: &str) -> bool {
    current_filter().is_some_and(|filter| !filter.matches(name))
}

/// Ends the process with the answer: the JSON on standard output, the settings flushed, exit 0.
pub fn finish(paths: &[PathBuf]) -> ! {
    let line = output_json(paths, filter_index());
    let mut out = std::io::stdout().lock();
    // A caller that closed the pipe has stopped listening; there is nobody to tell.
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    drop(out);
    crate::state::settings::Settings::flush();
    std::process::exit(0)
}

/// Ends the process for a bad command line: the reason on standard error (the one place this
/// mode writes text for a person), nothing on standard output, exit 2.
#[allow(clippy::print_stderr)]
pub fn bad_arguments(message: &str) -> ! {
    eprintln!("disk-atlas: {message}");
    std::process::exit(2)
}

/// Ends the process as a cancel: nothing on standard output, exit 1.
pub fn cancel() -> ! {
    crate::state::settings::Settings::flush();
    std::process::exit(1)
}

/// The setting "Let other apps use Disk Atlas as their file dialog" (Y4 U8, `y4-app.md` §13).
pub const FOR_APPS_SETTING: &str = "general.picker_for_apps";
/// The exit code of a pick the user turned off with [`FOR_APPS_SETTING`]: nothing on standard
/// output, no window. `atlas-picker` then shows the system's dialog.
pub const EXIT_DISABLED: i32 = 3;
/// Set by the Linux portal on the pick it starts: the portal is chosen by its own setting, so
/// [`FOR_APPS_SETTING`] does not turn it off.
pub const VIA_PORTAL_ENV: &str = "DISK_ATLAS_PICK_VIA_PORTAL";

/// True for `disk-atlas --pick status`, the question `atlas-picker` asks before it relies on
/// the picker. A build without it answers "unknown mode" with exit 2, which the crate reads as
/// "too old".
pub fn is_status_request(args: &[OsString]) -> bool {
    matches!(args, [pick, mode] if pick == "--pick" && mode == "status")
}

/// The answer to `--pick status`: one JSON line with this build's version and the setting.
pub fn status_json(version: &str, enabled: bool) -> String {
    let mut line = String::from("{\"version\":");
    json_string(version, &mut line);
    line.push_str(if enabled {
        ",\"enabled\":true}"
    } else {
        ",\"enabled\":false}"
    });
    line
}

/// Answers `--pick status` and ends the process (exit 0). Reads the settings file only.
pub fn answer_status() -> ! {
    let enabled = crate::state::settings::Settings::load().bool_of(FOR_APPS_SETTING);
    let line = status_json(env!("CARGO_PKG_VERSION"), enabled);
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    drop(out);
    std::process::exit(0)
}

/// Whether a pick may open: the setting is on, or the Linux portal asked.
pub fn allowed(enabled: bool, via_portal: bool) -> bool {
    enabled || via_portal
}

/// Ends a pick the user turned off: the reason on standard error, nothing on standard output,
/// exit [`EXIT_DISABLED`].
#[allow(clippy::print_stderr)]
pub fn refuse_disabled() -> ! {
    eprintln!("disk-atlas: \"Let other apps use Disk Atlas as their file dialog\" is off");
    std::process::exit(EXIT_DISABLED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_only_the_exact_two_arguments() {
        let os = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(is_status_request(&os(&["--pick", "status"])));
        assert!(!is_status_request(&os(&[
            "--pick", "status", "--title", "x"
        ])));
        assert!(!is_status_request(&os(&["--pick", "open"])));
        assert!(!is_status_request(&os(&["status"])));
        // `status` is never a mode of a real pick.
        assert!(parse(args(&["--pick", "status"])).is_err());
    }

    #[test]
    fn status_json_escapes_the_version_and_says_the_setting() {
        assert_eq!(
            status_json("26.1.0-beta", true),
            r#"{"version":"26.1.0-beta","enabled":true}"#
        );
        assert_eq!(
            status_json("a\"b", false),
            r#"{"version":"a\"b","enabled":false}"#
        );
    }

    #[test]
    fn the_portal_is_not_turned_off_by_the_apps_setting() {
        assert!(allowed(true, false));
        assert!(allowed(false, true));
        assert!(!allowed(false, false));
    }

    fn args(list: &[&str]) -> impl Iterator<Item = OsString> {
        list.iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn the_starting_filter_is_honoured_and_a_bad_index_falls_back() {
        let with = |index: &str| {
            parse(args(&[
                "--pick",
                "open",
                "--filter",
                "A|*.a",
                "--filter",
                "B|*.b",
                "--filter-index",
                index,
            ]))
        };
        assert_eq!(with("1").unwrap().filter_index, 1);
        assert_eq!(with("9").unwrap().filter_index, 0);
        assert!(with("x").is_err());
    }

    #[test]
    fn parse_reads_every_option() {
        let got = parse(args(&[
            "--pick",
            "save",
            "--title",
            "Export",
            "--start",
            "C:\\x",
            "--name",
            "a.txt",
            "--filter",
            "Text|*.txt;*.md",
            "--filter",
            "All|*",
            "--parent",
            "0x1F",
            "--allow-disks",
        ]))
        .unwrap();
        assert_eq!(got.mode, PickMode::Save);
        assert_eq!(got.title, "Export");
        assert_eq!(got.name.as_deref(), Some("a.txt"));
        assert_eq!(got.filters.len(), 2);
        assert_eq!(got.filters[0].patterns, ["*.txt", "*.md"]);
        assert_eq!(got.parent, Some(31));
        assert!(got.allow_disks);
        let plain = parse(args(&["--pick", "folder"])).unwrap();
        assert_eq!(plain.title, "Select folder");
    }

    #[test]
    fn parse_refuses_bad_arguments() {
        for bad in [
            &["--pick", "bogus"][..],
            &["--pick"],
            &[],
            &["--pick", "open", "--pick", "save"],
            &["--pick", "open", "--filter", "nope"],
            &["--pick", "open", "--filter", "Empty|; ;"],
            &["--pick", "save", "--name", "a/b"],
            &["--pick", "open", "--parent", "window"],
            &["--pick", "open", "--wat"],
            &["--pick", "open", "stray"],
            &["--pick", "open", "--title"],
        ] {
            assert!(parse(args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn filters_match_by_suffix_and_glob_without_case() {
        let images = Filter {
            label: "Images".into(),
            patterns: vec!["*.PNG".into(), "*.tar.gz".into(), "img_?.jpg".into()],
        };
        assert!(images.matches("a.png"));
        assert!(images.matches("pack.TAR.GZ"));
        assert!(images.matches("img_1.jpg"));
        assert!(!images.matches("img_12.jpg"));
        assert!(!images.matches("a.png.txt"));
        let all = Filter {
            label: "All".into(),
            patterns: vec!["*".into()],
        };
        assert!(all.matches("anything") && all.matches(""));
        // A long run of stars stays cheap.
        let hostile = Filter {
            label: "x".into(),
            patterns: vec!["*a*a*a*a*a*a*a*a*b".into()],
        };
        assert!(!hostile.matches(&"a".repeat(2000)));
    }

    #[test]
    fn json_is_escaped() {
        let paths = [PathBuf::from("C:\\a \"b\"\n\u{1}.txt"), PathBuf::from("é")];
        assert_eq!(
            output_json(&paths, 2),
            "{\"paths\":[\"C:\\\\a \\\"b\\\"\\n\\u0001.txt\",\"é\"],\"filter\":2}"
        );
        assert_eq!(output_json(&[], 0), "{\"paths\":[],\"filter\":0}");
    }

    #[test]
    fn save_names_get_the_extension_and_are_checked() {
        let text = Filter {
            label: "Text".into(),
            patterns: vec!["*.txt".into(), "*.md".into()],
        };
        assert_eq!(save_name("notes", Some(&text)), "notes.txt");
        assert_eq!(save_name("notes.md", Some(&text)), "notes.md");
        assert_eq!(save_name(" notes ", None), "notes");
        let any = Filter {
            label: "All".into(),
            patterns: vec!["*".into()],
        };
        assert_eq!(save_name("notes", Some(&any)), "notes");
        assert!(valid_file_name("a b.txt"));
        for bad in ["", " ", ".", "..", "a/b", "a\\b"] {
            assert!(!valid_file_name(bad), "{bad:?}");
        }
        if cfg!(windows) {
            for bad in ["a:b", "q?", "NUL", "con.txt", "com1", "end.", "a|b"] {
                assert!(!valid_file_name(bad), "{bad:?}");
            }
            assert!(valid_file_name("com10"));
        }
    }
}
