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

//! Pinned folders and other apps' places (`x1-explorer-parity.md` 3.6).
//!
//! The `pinned` settings key holds one absolute host path per line. This module is the pure part:
//! editing that list, merging an import into it, reading the bookmark files other file managers
//! keep, and finding cloud places. Everything read from the system is hostile: sizes are capped
//! and a bad entry is skipped.

use std::path::{Path, PathBuf};

/// Most pinned folders kept.
pub const MAX_PINS: usize = 64;
/// Most bytes read from a bookmark file.
pub const MAX_FILE: usize = 256 * 1024;
/// Longest path accepted from a bookmark file or the registry.
const MAX_PATH: usize = 1024;

/// A cloud or app place: a name, where it lives, and where its icon is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudPlace {
    pub name: String,
    pub path: PathBuf,
    /// A resource (`"C:\x.dll,-12"`) or file the icon is read from; `None` for the generic glyph.
    pub icon: Option<String>,
}

/// The last name of `path`, or the path itself for a root.
pub fn display_name(path: &str) -> String {
    match path {
        HOME_MARK => return "Home".to_owned(),
        BIN_MARK => return bin_name().to_owned(),
        _ => {}
    }
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .map_or_else(|| path.to_owned(), str::to_owned)
}

/// The sidebar label of every pin. A name two pins share (two `Pictures` folders on different
/// drives) gets its parent's name after it, so the rows can be told apart.
pub fn display_names(list: &[String]) -> Vec<String> {
    let names: Vec<String> = list.iter().map(|path| display_name(path)).collect();
    names
        .iter()
        .zip(list)
        .map(|(name, path)| {
            let shared = names
                .iter()
                .filter(|other| other.to_lowercase() == name.to_lowercase())
                .count()
                > 1;
            let parent = Path::new(path.trim_end_matches(['/', '\\'])).parent();
            match parent.map(|parent| display_name(&parent.display().to_string())) {
                Some(parent) if shared && !parent.is_empty() => format!("{name} ({parent})"),
                _ => name.clone(),
            }
        })
        .collect()
}

fn key(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        trimmed.replace('/', "\\").to_lowercase()
    } else {
        trimmed.to_owned()
    }
}

/// Whether two pins name the same folder (without case on Windows, without a trailing slash).
pub fn same(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

fn usable(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH
        && !path.contains(['\n', '\r', '\0'])
        && Path::new(path).is_absolute()
}

/// `list` with `path` added at the end; `None` when it is already there, not usable, or the list
/// is full.
pub fn add(list: &[String], path: &str) -> Option<Vec<String>> {
    if !usable(path) || list.len() >= MAX_PINS || list.iter().any(|pin| same(pin, path)) {
        return None;
    }
    let mut next = list.to_vec();
    next.push(path.to_owned());
    Some(next)
}

/// `list` with the pin at `from` moved so it ends at index `to` (clamped); `None` for no change.
pub fn move_pin(list: &[String], from: usize, to: usize) -> Option<Vec<String>> {
    if from >= list.len() {
        return None;
    }
    let to = to.min(list.len() - 1);
    if from == to {
        return None;
    }
    let mut next = list.to_vec();
    let pin = next.remove(from);
    next.insert(to, pin);
    Some(next)
}

/// `list` plus every imported path it lacks, in import order. Never removes. `None` when nothing
/// was missing.
pub fn merge_missing(list: &[String], imported: &[String]) -> Option<Vec<String>> {
    let mut next = list.to_vec();
    for path in imported {
        if let Some(added) = add(&next, path) {
            next = added;
        }
    }
    (next.len() != list.len()).then_some(next)
}

// ---- other file managers' bookmarks ----

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            let pair = text.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
            at += 3;
        } else {
            out.push(byte);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The path a `file://` URI names.
fn file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    // `file://host/path` is not a local folder; `file:///path` has an empty host.
    let path = percent_decode(rest)?;
    usable(&path).then_some(path)
}

/// Nautilus, Nemo and Thunar: `~/.config/gtk-3.0/bookmarks`, one `file:///path Name` per line.
pub fn parse_gtk_bookmarks(text: &str) -> Vec<String> {
    text.lines()
        .take(MAX_PINS * 4)
        .filter_map(|line| file_uri(line.split_whitespace().next()?))
        .collect()
}

/// Dolphin: `~/.local/share/user-places.xbel`. A scan for `<bookmark href="file://...">`; the
/// file is XML but only those attributes matter.
pub fn parse_xbel(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("<bookmark ") {
        rest = &rest[at + "<bookmark ".len()..];
        let tag_end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..tag_end];
        if let Some(start) = tag.find("href=\"") {
            let value = &tag[start + 6..];
            if let Some(end) = value.find('"')
                && let Some(path) = file_uri(&value[..end])
            {
                found.push(path);
            }
        }
        if found.len() >= MAX_PINS * 4 {
            break;
        }
    }
    found
}

fn read_capped(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE as u64)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// Linux: both bookmark files merged, GTK first, without duplicates.
pub fn import_linux(home: &Path) -> Vec<String> {
    let gtk = read_capped(&home.join(".config/gtk-3.0/bookmarks")).unwrap_or_default();
    let xbel = read_capped(&home.join(".local/share/user-places.xbel")).unwrap_or_default();
    merge_missing(
        &[],
        &[parse_gtk_bookmarks(&gtk), parse_xbel(&xbel)].concat(),
    )
    .unwrap_or_default()
}

/// macOS and the fallback everywhere: the usual folders of the home folder that exist.
pub fn home_defaults(home: &Path) -> Vec<String> {
    ["Desktop", "Documents", "Downloads", "Pictures"]
        .iter()
        .map(|name| home.join(name))
        .filter(|path| path.is_dir())
        .map(|path| path.display().to_string())
        .collect()
}

/// The first-run pins for this system. On Windows that is Explorer's Quick access; when the shell
/// cannot give it (lane W's `quick_access` is a stub until W3) the usual home folders.
pub fn import_system(home: &Path) -> Vec<String> {
    let imported: Vec<String> = if cfg!(windows) {
        crate::platform::shell::quick_access()
            .into_iter()
            .map(|place| place.path.display().to_string())
            .filter(|path| usable(path))
            .collect()
    } else if cfg!(target_os = "macos") {
        // Finder's favourites are bookmark blobs in a `.sfl3`; they are not read yet.
        Vec::new()
    } else {
        import_linux(home)
    };
    if imported.is_empty() {
        home_defaults(home)
    } else {
        imported
    }
}

// ---- cloud and app places ----

/// The registry as `cloud_places_windows` reads it; a fake in the tests.
pub trait Registry {
    fn subkeys(&self, path: &str) -> Vec<String>;
    fn string(&self, path: &str, value: &str) -> Option<String>;
    fn dword(&self, path: &str, value: &str) -> Option<u32>;
}

const NAMESPACE: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace";

/// Expands `%NAME%` with `var`; an unknown name is left as written.
fn expand(text: &str, var: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => match var(&after[..end]) {
                Some(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Windows: every CLSID of the navigation pane whose class is pinned to it, with its target
/// folder. Names the registry gives as resource strings (`@dll,-1`) are skipped.
pub fn cloud_places_windows(
    reg: &dyn Registry,
    var: &dyn Fn(&str) -> Option<String>,
    known_folder: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<CloudPlace> {
    let mut places = Vec::new();
    for clsid in reg.subkeys(NAMESPACE) {
        if !clsid.starts_with('{') || clsid.len() > 64 {
            continue;
        }
        let class = format!(r"Software\Classes\CLSID\{clsid}");
        if reg.dword(&class, "System.IsPinnedToNameSpaceTree") != Some(1) {
            continue;
        }
        let Some(name) = reg
            .string(&class, "")
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty() && !name.starts_with('@'))
        else {
            continue;
        };
        let bag = format!(r"{class}\Instance\InitPropertyBag");
        let path = reg
            .string(&bag, "TargetFolderPath")
            .map(|path| PathBuf::from(expand(&path, var)))
            .or_else(|| {
                let id = reg.string(&bag, "TargetKnownFolder")?;
                known_folder(&id)
            })
            .filter(|path| usable(&path.display().to_string()));
        let Some(path) = path else { continue };
        let icon = reg
            .string(&format!(r"{class}\DefaultIcon"), "")
            .map(|icon| expand(&icon, var))
            .filter(|icon| !icon.is_empty() && icon.len() <= MAX_PATH);
        places.push(CloudPlace { name, path, icon });
        if places.len() >= 32 {
            break;
        }
    }
    places
}

#[cfg(windows)]
struct SystemRegistry;

#[cfg(windows)]
impl Registry for SystemRegistry {
    fn subkeys(&self, path: &str) -> Vec<String> {
        crate::platform::registry::subkeys(path)
    }
    fn string(&self, path: &str, value: &str) -> Option<String> {
        crate::platform::registry::string(path, value)
    }
    fn dword(&self, path: &str, value: &str) -> Option<u32> {
        crate::platform::registry::dword(path, value)
    }
}

/// The folders directly inside `dir`, by name, at most 32.
#[cfg(not(windows))]
fn child_folders(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = read
        .filter_map(Result::ok)
        .take(256)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .collect();
    found.sort();
    found.truncate(32);
    found
}

/// Cloud and app places of this system. Blocking: run it on the background executor.
#[allow(unused_variables, unused_mut, unused_assignments)]
pub fn detect_cloud_places(home: &Path) -> Vec<CloudPlace> {
    let mut places = Vec::new();
    #[cfg(windows)]
    {
        places = cloud_places_windows(&SystemRegistry, &|name| std::env::var(name).ok(), &|id| {
            crate::platform::shell::known_folder(id)
        });
        // WSL distributions appear under this share when WSL is installed.
        let wsl = PathBuf::from(r"\\wsl.localhost");
        if std::fs::read_dir(&wsl).is_ok_and(|mut read| read.next().is_some()) {
            places.push(CloudPlace {
                name: "Linux".into(),
                path: wsl,
                icon: None,
            });
        }
    }
    #[cfg(target_os = "macos")]
    {
        let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
        if icloud.is_dir() {
            places.push(CloudPlace {
                name: "iCloud Drive".into(),
                path: icloud,
                icon: None,
            });
        }
        for (name, path) in child_folders(&home.join("Library/CloudStorage")) {
            places.push(CloudPlace {
                name,
                path,
                icon: None,
            });
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
            for (name, path) in child_folders(&Path::new(&runtime).join("gvfs")) {
                places.push(CloudPlace {
                    name,
                    path,
                    icon: None,
                });
            }
        }
    }
    places
}

// ---- app side: settings and the sync request ----

/// Counts sync requests. The sidebar observes it to look for cloud places again.
#[derive(Default)]
pub struct SyncRequests(pub u64);

impl gpui::Global for SyncRequests {}

/// The home folder of the user.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Pins the folders the system explorer pins that are missing here, off the UI thread, and asks
/// the sidebar to look for cloud places again. Never removes a pin.
pub fn sync_now(cx: &mut gpui::App) {
    cx.set_global(SyncRequests(
        cx.try_global::<SyncRequests>().map_or(0, |count| count.0) + 1,
    ));
    let Some(home) = home() else { return };
    cx.spawn(async move |cx| {
        let imported = cx
            .background_executor()
            .spawn(async move { import_system(&home) })
            .await;
        cx.update(|cx| {
            let current = crate::state::settings::Settings::get(cx)
                .list_of("pinned")
                .to_vec();
            if let Some(next) = merge_missing(&current, &imported) {
                crate::state::settings::Settings::set_list(cx, "pinned", next);
            }
        })
        .ok();
    })
    .detach();
}

/// Pins `path`; nothing happens when it is pinned already.
pub fn pin(cx: &mut gpui::App, path: &Path) {
    use crate::state::settings::Settings;
    crate::state::history::sidebar(cx, "Pin to sidebar", |cx| {
        let current = Settings::get(cx).list_of("pinned").to_vec();
        if let Some(next) = add(&current, &path.display().to_string()) {
            Settings::set_list(cx, "pinned", next);
        }
    });
}

/// Removes the pin at `index`, or moves it to `to`.
pub fn edit(cx: &mut gpui::App, index: usize, to: Option<usize>) {
    use crate::state::settings::Settings;
    let label = if to.is_some() { "Move pin" } else { "Unpin" };
    crate::state::history::sidebar(cx, label, |cx| {
        let current = Settings::get(cx).list_of("pinned").to_vec();
        let next = match to {
            Some(to) => move_pin(&current, index, to),
            None => (index < current.len()).then(|| {
                let mut next = current.clone();
                next.remove(index);
                next
            }),
        };
        if let Some(next) = next {
            Settings::set_list(cx, "pinned", next);
        }
    });
}

/// First run: when no pins were ever imported and none are kept, import once.
pub fn first_run(cx: &mut gpui::App) {
    use crate::state::settings::{SettingValue, Settings};
    let settings = Settings::get(cx);
    if settings.text_of("pinned_imported") == Some("yes") {
        return;
    }
    let empty = settings.list_of("pinned").is_empty();
    Settings::set(cx, "pinned_imported", SettingValue::Text("yes".into()));
    if empty {
        sync_now(cx);
    }
}

// ---- Home, the Recycle Bin and known folders as pins (X2 L3) ----

/// The marker of the Home pin in the `pinned` list.
pub const HOME_MARK: &str = "home:";
/// The marker of the Recycle Bin (Trash) pin.
pub const BIN_MARK: &str = "bin:";

/// Whether a pin is the Home or Recycle Bin marker and not a path.
pub fn is_marker(pin: &str) -> bool {
    pin == HOME_MARK || pin == BIN_MARK
}

/// The one-time migration (`sidebar.pins_v2`): Home and the Recycle Bin at the top of the saved
/// list when absent, everything else as saved. `None` when both are there already.
pub fn migrate_v2(list: &[String]) -> Option<Vec<String>> {
    let mut next = Vec::with_capacity(list.len() + 2);
    let mut changed = false;
    for mark in [HOME_MARK, BIN_MARK] {
        if !list.iter().any(|pin| pin == mark) {
            next.push(mark.to_owned());
            changed = true;
        }
    }
    next.extend(list.iter().cloned());
    next.truncate(MAX_PINS);
    changed.then_some(next)
}

/// A known folder of the home folder, for its icon and its place in the default pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
}

impl Known {
    /// The default pins after Home and the Recycle Bin, in order.
    pub const DEFAULT_ORDER: [Known; 6] = [
        Known::Desktop,
        Known::Downloads,
        Known::Documents,
        Known::Pictures,
        Known::Music,
        Known::Videos,
    ];

    fn folder_name(self) -> &'static str {
        match self {
            Known::Desktop => "Desktop",
            Known::Downloads => "Downloads",
            Known::Documents => "Documents",
            Known::Pictures => "Pictures",
            Known::Music => "Music",
            Known::Videos => "Videos",
        }
    }

    /// The Windows `shell:` name, which follows a folder the user moved (OneDrive).
    fn shell_name(self) -> &'static str {
        match self {
            Known::Desktop => "shell:Desktop",
            Known::Downloads => "shell:Downloads",
            Known::Documents => "shell:Personal",
            Known::Pictures => "shell:My Pictures",
            Known::Music => "shell:My Music",
            Known::Videos => "shell:My Video",
        }
    }

    /// Its icon.
    pub fn icon(self) -> crate::theme::Icon {
        use crate::theme::Icon;
        match self {
            Known::Desktop => Icon::Desktop,
            Known::Downloads => Icon::Downloads,
            Known::Documents => Icon::Documents,
            Known::Pictures => Icon::Pictures,
            Known::Music => Icon::Music,
            Known::Videos => Icon::Videos,
        }
    }
}

/// Where each known folder is: through the shell on Windows (which follows moved folders), the
/// usual names under the home folder otherwise, and on Linux what `user-dirs.dirs` says. Looked
/// up once.
pub fn known_dirs() -> &'static [(Known, PathBuf)] {
    static DIRS: std::sync::OnceLock<Vec<(Known, PathBuf)>> = std::sync::OnceLock::new();
    DIRS.get_or_init(|| {
        let home = home();
        let xdg = home
            .as_deref()
            .filter(|_| cfg!(target_os = "linux"))
            .and_then(|home| std::fs::read_to_string(home.join(".config/user-dirs.dirs")).ok());
        Known::DEFAULT_ORDER
            .iter()
            .filter_map(|&known| {
                let found = crate::platform::shell::known_folder(known.shell_name())
                    .or_else(|| {
                        xdg.as_deref()
                            .and_then(|text| xdg_dir(text, known, home.as_deref()?))
                    })
                    .or_else(|| Some(home.as_deref()?.join(known.folder_name())))?;
                Some((known, found))
            })
            .collect()
    })
}

/// One line of `user-dirs.dirs`: `XDG_MUSIC_DIR="$HOME/Music"`.
fn xdg_dir(text: &str, known: Known, home: &Path) -> Option<PathBuf> {
    let key = match known {
        Known::Desktop => "XDG_DESKTOP_DIR",
        Known::Downloads => "XDG_DOWNLOAD_DIR",
        Known::Documents => "XDG_DOCUMENTS_DIR",
        Known::Pictures => "XDG_PICTURES_DIR",
        Known::Music => "XDG_MUSIC_DIR",
        Known::Videos => "XDG_VIDEOS_DIR",
    };
    let line = text
        .lines()
        .take(64)
        .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))?;
    let value = line.trim().trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    (value.len() <= MAX_PATH && path.is_absolute()).then_some(path)
}

/// The known folder `path` is, if any.
pub fn known_of(path: &str) -> Option<Known> {
    known_dirs()
        .iter()
        .find(|(_, dir)| same(&dir.display().to_string(), path))
        .map(|(known, _)| *known)
}

/// The known folders that live directly inside `folder`, by name. Empty for nearly every
/// folder, so a listing can ask once per paint and then compare names.
pub fn known_children(folder: &Path) -> Vec<(String, Known)> {
    known_dirs()
        .iter()
        .filter(|(_, dir)| {
            dir.parent().is_some_and(|parent| {
                same(&parent.display().to_string(), &folder.display().to_string())
            })
        })
        .filter_map(|(known, dir)| {
            Some((dir.file_name()?.to_string_lossy().to_lowercase(), *known))
        })
        .collect()
}

/// The icon of the entry `name` among `known` (from [`known_children`]).
pub fn known_icon(known: &[(String, Known)], name: &str) -> Option<crate::theme::Icon> {
    if known.is_empty() {
        return None;
    }
    let name = name.to_lowercase();
    known
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, k)| k.icon())
}

/// The icon of a pin that is a folder: the known folder's, else the pinned-folder glyph.
pub fn pin_icon(path: &str) -> crate::theme::Icon {
    known_of(path).map_or(crate::theme::Icon::FolderPin, Known::icon)
}

/// The sidebar label of the Recycle Bin.
pub fn bin_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Recycle Bin"
    } else {
        "Trash"
    }
}

/// The default pins: Home, the Recycle Bin, then the known folders that exist.
pub fn default_list() -> Vec<String> {
    let mut list = vec![HOME_MARK.to_owned(), BIN_MARK.to_owned()];
    list.extend(
        known_dirs()
            .iter()
            .filter(|(_, dir)| dir.is_dir())
            .map(|(_, dir)| dir.display().to_string()),
    );
    list
}

/// "Restore default pins": `list` plus the defaults it lacks. Home and the Recycle Bin go to the
/// top, the folders to the end. `None` when nothing was missing.
pub fn restore_defaults(list: &[String], defaults: &[String]) -> Option<Vec<String>> {
    let mut next = migrate_v2(list).unwrap_or_else(|| list.to_vec());
    for path in defaults.iter().filter(|pin| !is_marker(pin)) {
        if let Some(added) = add(&next, path) {
            next = added;
        }
    }
    (next != list).then_some(next)
}

/// The default pins `list` lacks: what the customizer offers to bring back (X4 L3).
pub fn missing_defaults(list: &[String], defaults: &[String]) -> Vec<String> {
    defaults
        .iter()
        .filter(|pin| !list.iter().any(|have| same(have, pin)))
        .cloned()
        .collect()
}

/// `list` with the default pin `item` put back: Home at the top, the Recycle Bin after Home,
/// a folder at the end. `None` when it is there already or the list is full.
pub fn restore_one(list: &[String], item: &str) -> Option<Vec<String>> {
    if !is_marker(item) {
        return add(list, item);
    }
    if list.len() >= MAX_PINS || list.iter().any(|pin| pin == item) {
        return None;
    }
    let at = if item == BIN_MARK {
        list.iter()
            .position(|pin| pin == HOME_MARK)
            .map_or(0, |home| home + 1)
    } else {
        0
    };
    let mut next = list.to_vec();
    next.insert(at, item.to_owned());
    Some(next)
}

/// Puts one default pin back, from the customizer's dim row.
pub fn restore_pin(cx: &mut gpui::App, item: &str) {
    use crate::state::settings::Settings;
    crate::state::history::sidebar(cx, "Restore pin", |cx| {
        let current = Settings::get(cx).list_of("pinned").to_vec();
        if let Some(next) = restore_one(&current, item) {
            Settings::set_list(cx, "pinned", next);
        }
    });
}

/// "Restore default pins" for the sidebar's section menu.
pub fn restore(cx: &mut gpui::App) {
    use crate::state::settings::Settings;
    crate::state::history::sidebar(cx, "Restore default pins", |cx| {
        let current = Settings::get(cx).list_of("pinned").to_vec();
        if let Some(next) = restore_defaults(&current, &default_list()) {
            Settings::set_list(cx, "pinned", next);
        }
    });
}

/// Runs the one-time migration of `sidebar.pins_v2` (call once at start, after `first_run`).
/// A fresh install with nothing pinned gets the defaults when the import is done.
pub fn migrate(cx: &mut gpui::App) {
    use crate::state::settings::{SettingValue, Settings};
    if Settings::get(cx).text_of("sidebar.pins_v2") == Some("yes") {
        return;
    }
    Settings::set(cx, "sidebar.pins_v2", SettingValue::Text("yes".into()));
    let current = Settings::get(cx).list_of("pinned").to_vec();
    if let Some(next) = migrate_v2(&current) {
        Settings::set_list(cx, "pinned", next);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unpinned_recycle_bin_comes_back_after_home() {
        let defaults = vec![HOME_MARK.to_owned(), BIN_MARK.to_owned()];
        let list = vec![HOME_MARK.to_owned()];
        assert_eq!(missing_defaults(&list, &defaults), [BIN_MARK]);
        assert_eq!(restore_one(&list, BIN_MARK).unwrap(), [HOME_MARK, BIN_MARK]);
        let bare: Vec<String> = Vec::new();
        assert_eq!(restore_one(&bare, BIN_MARK).unwrap(), [BIN_MARK]);
        assert_eq!(
            restore_one(&[BIN_MARK.to_owned()], HOME_MARK).unwrap(),
            [HOME_MARK, BIN_MARK]
        );
        assert!(restore_one(&[BIN_MARK.to_owned()], BIN_MARK).is_none());
    }

    use super::*;
    use std::collections::HashMap;

    fn abs(name: &str) -> String {
        if cfg!(windows) {
            format!(r"C:\{name}")
        } else {
            format!("/{name}")
        }
    }

    #[test]
    fn same_names_get_their_parent() {
        let list = vec![
            "/a/Pictures".to_owned(),
            "/b/Pictures".to_owned(),
            "/a/Docs".to_owned(),
        ];
        assert_eq!(
            display_names(&list),
            ["Pictures (a)", "Pictures (b)", "Docs"]
        );
    }

    #[test]
    fn add_remove_and_move_keep_order_without_duplicates() {
        let (a, b, c) = (abs("a"), abs("b"), abs("c"));
        let list = add(&[], &a).unwrap();
        assert!(add(&list, &format!("{a}{}", std::path::MAIN_SEPARATOR)).is_none());
        let list = add(&add(&list, &b).unwrap(), &c).unwrap();
        assert_eq!(
            move_pin(&list, 2, 0).unwrap(),
            [c.clone(), a.clone(), b.clone()]
        );
        assert_eq!(
            move_pin(&list, 0, 99).unwrap(),
            [b.clone(), c.clone(), a.clone()]
        );
        assert!(move_pin(&list, 9, 0).is_none());
    }

    #[test]
    fn hostile_pins_are_refused() {
        assert!(add(&[], "relative/path").is_none());
        assert!(add(&[], &format!("{}\nx", abs("a"))).is_none());
        assert!(add(&[], &abs(&"x".repeat(2000))).is_none());
        let full: Vec<String> = (0..MAX_PINS).map(|n| abs(&n.to_string())).collect();
        assert!(add(&full, &abs("new")).is_none());
    }

    #[test]
    fn a_sync_adds_what_is_missing_and_never_removes() {
        let list = vec![abs("keep"), abs("shared")];
        let merged = merge_missing(&list, &[abs("shared"), abs("new")]).unwrap();
        assert_eq!(merged, [abs("keep"), abs("shared"), abs("new")]);
        assert!(merge_missing(&merged, &[abs("new")]).is_none());
    }

    #[test]
    fn bookmark_files_parse_and_skip_junk() {
        let gtk = "file:///home/a/My%20Docs Docs\nsmb://nas/share Share\nfile://host/x\n\nfile:///bad%zz\nfile:///srv\n";
        let got = parse_gtk_bookmarks(gtk);
        if cfg!(windows) {
            assert!(got.is_empty());
        } else {
            assert_eq!(got, ["/home/a/My Docs", "/srv"]);
        }
        let xbel = r#"<xbel><bookmark href="file:///data/pics"><title>Pics</title></bookmark><bookmark href="trash:/"/><bookmark href="file:///data/pics"/></xbel>"#;
        assert_eq!(parse_xbel(xbel).len(), if cfg!(windows) { 0 } else { 2 });
        assert!(parse_xbel("<bookmark href=\"file:///unterminated").is_empty());
    }

    struct Fake(HashMap<(String, String), String>, Vec<String>);

    impl Registry for Fake {
        fn subkeys(&self, _: &str) -> Vec<String> {
            self.1.clone()
        }
        fn string(&self, path: &str, value: &str) -> Option<String> {
            self.0.get(&(path.to_owned(), value.to_owned())).cloned()
        }
        fn dword(&self, path: &str, value: &str) -> Option<u32> {
            self.string(path, value)?.parse().ok()
        }
    }

    #[test]
    fn cloud_places_need_the_pin_flag_a_name_and_a_folder() {
        let class = |id: &str| format!(r"Software\Classes\CLSID\{id}");
        let mut map = HashMap::new();
        let mut put = |path: String, value: &str, text: &str| {
            map.insert((path, value.to_owned()), text.to_owned());
        };
        // Pinned, with a folder through an environment variable.
        put(class("{A}"), "System.IsPinnedToNameSpaceTree", "1");
        put(class("{A}"), "", "OneDrive");
        put(
            format!(r"{}\Instance\InitPropertyBag", class("{A}")),
            "TargetFolderPath",
            "%CLOUD%",
        );
        put(
            format!(r"{}\DefaultIcon", class("{A}")),
            "",
            "%CLOUD%\\x.ico",
        );
        // Not pinned.
        put(class("{B}"), "", "Hidden");
        // Pinned but named by a resource string.
        put(class("{C}"), "System.IsPinnedToNameSpaceTree", "1");
        put(class("{C}"), "", "@shell32.dll,-1");
        let fake = Fake(
            map,
            vec!["{A}".into(), "{B}".into(), "{C}".into(), "junk".into()],
        );
        let root = abs("Cloud");
        let places = cloud_places_windows(
            &fake,
            &|name| (name == "CLOUD").then(|| root.clone()),
            &|_| None,
        );
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].name, "OneDrive");
        assert_eq!(places[0].path, PathBuf::from(&root));
        assert_eq!(
            places[0].icon.as_deref(),
            Some(format!("{root}\\x.ico").as_str())
        );
    }

    #[test]
    fn names_come_from_the_last_component() {
        assert_eq!(display_name("/a/b/"), "b");
        assert_eq!(display_name(r"C:\Users\x"), "x");
        assert_eq!(display_name("/"), "/");
    }
}
#[cfg(test)]
mod marker_tests {
    use super::*;

    #[test]
    fn migration_puts_home_and_bin_on_top_once() {
        let saved = vec!["/a".to_owned(), "/b".to_owned()];
        let once = migrate_v2(&saved).expect("changes");
        assert_eq!(once, [HOME_MARK, BIN_MARK, "/a", "/b"]);
        assert_eq!(migrate_v2(&once), None);
        // One already there (the user moved it): only the other is added.
        let partial = vec!["/a".to_owned(), BIN_MARK.to_owned()];
        assert_eq!(migrate_v2(&partial).unwrap(), [HOME_MARK, "/a", BIN_MARK]);
    }

    #[test]
    fn migration_never_grows_past_the_cap() {
        let full: Vec<String> = (0..MAX_PINS).map(|n| format!("/p{n}")).collect();
        assert_eq!(migrate_v2(&full).unwrap().len(), MAX_PINS);
    }

    fn abs(name: &str) -> String {
        if cfg!(windows) {
            format!(r"C:\{name}")
        } else {
            format!("/{name}")
        }
    }

    #[test]
    fn restore_adds_only_what_is_missing() {
        let (desktop, music, other) = (abs("h/Desktop"), abs("h/Music"), abs("x"));
        let defaults = vec![
            HOME_MARK.to_owned(),
            BIN_MARK.to_owned(),
            desktop.clone(),
            music.clone(),
        ];
        let saved = vec![music.clone(), other.clone()];
        let next = restore_defaults(&saved, &defaults).unwrap();
        assert_eq!(next, [HOME_MARK, BIN_MARK, &music, &other, &desktop]);
        assert_eq!(restore_defaults(&next, &defaults), None);
    }

    #[test]
    fn xdg_lines_are_read_and_hostile_ones_refused() {
        let home = PathBuf::from(abs("home/u"));
        let text = "XDG_MUSIC_DIR=\"$HOME/Tunes\"\nXDG_VIDEOS_DIR=\"relative\"\n";
        assert_eq!(xdg_dir(text, Known::Music, &home), Some(home.join("Tunes")));
        assert_eq!(xdg_dir(text, Known::Videos, &home), None);
        assert_eq!(xdg_dir("", Known::Music, &home), None);
    }
}
