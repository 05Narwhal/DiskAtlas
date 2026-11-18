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

//! Themes as data (`x2-look-reach-preview.md` 2.1, decision Y1): the parts of a theme, the
//! `theme.toml` reader and its validation.
//!
//! A theme file is hostile input. Every value is checked and clamped, a bad one keeps the base
//! theme's value and adds a line to [`ThemeData::warnings`]; nothing here panics or fails a load
//! except a file that is not TOML at all, has the wrong `schema`, or extends a theme that does not
//! exist.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{Hsla, Pixels, px, rgba};
use toml::{Table, Value};

use super::{Appearance, Colors};

/// The only schema this build reads.
pub const SCHEMA: i64 = 1;
/// How many `extends` links a theme may follow.
pub const MAX_DEPTH: usize = 4;
/// Largest `theme.toml`, in bytes.
pub const MAX_THEME_FILE: u64 = 64 * 1024;
/// Largest icon override, in bytes.
pub const MAX_ICON_BYTES: u64 = 256 * 1024;
/// Most icon overrides in one theme.
pub const MAX_ICONS: usize = 64;
/// Largest font file, in bytes.
pub const MAX_FONT_BYTES: u64 = 8 * 1024 * 1024;
/// Most font files in one theme.
pub const MAX_FONTS: usize = 4;
/// The id of the built-in light theme.
pub const DAY_ID: &str = "day";
/// The id of the built-in dark theme.
pub const NIGHT_ID: &str = "night";

static DAY_TOML: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/themes/day/theme.toml"
));
static NIGHT_TOML: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/themes/night/theme.toml"
));

/// Translucency of the chrome (`x2` Y2). Alphas are 0.4 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    /// The theme asks for glass at all.
    pub enabled: bool,
    /// The theme asks for the window itself to be blurred.
    pub window_blur: bool,
    pub sidebar_alpha: f32,
    pub bar_alpha: f32,
    pub menu_alpha: f32,
    pub list_alpha: f32,
}

/// Corner radii and the outline width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub radius_small: Pixels,
    pub radius: Pixels,
    pub radius_large: Pixels,
    pub border: Pixels,
}

/// Bar and row heights, gaps and the scrollbar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Density {
    pub bar_height: Pixels,
    pub row_height: Pixels,
    pub tile_gap: Pixels,
    pub scrollbar: Pixels,
    pub scrollbar_hover: Pixels,
    pub sidebar_row: Pixels,
}

/// The typefaces and base sizes.
#[derive(Debug, Clone, PartialEq)]
pub struct Fonts {
    /// Family name of the interface face.
    pub ui: String,
    /// Family name of the monospaced face.
    pub mono: String,
    pub size: Pixels,
    pub size_small: Pixels,
    /// Font files the theme brings (`fonts/`), checked for a font header.
    pub files: Vec<Arc<Vec<u8>>>,
}

/// Icons the theme replaces (`icons/<name>.svg`), by asset path (`icons/folder.svg`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IconSet {
    /// The set's name (`default` for the embedded one).
    pub set: String,
    /// Replacement SVG bytes, each checked to parse.
    pub overrides: BTreeMap<String, Arc<Vec<u8>>>,
}

/// Colours of the code highlighter (P1 reads them).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Syntax {
    pub keyword: Hsla,
    pub string: Hsla,
    pub comment: Hsla,
    pub number: Hsla,
    pub function: Hsla,
    pub type_name: Hsla,
    pub constant: Hsla,
    pub tag: Hsla,
    pub attribute: Hsla,
    pub punctuation: Hsla,
}

/// The scopes of `[syntax]`, in the order of [`Syntax`]'s fields.
pub const SYNTAX_KEYS: [&str; 10] = [
    "keyword",
    "string",
    "comment",
    "number",
    "function",
    "type",
    "constant",
    "tag",
    "attribute",
    "punctuation",
];

impl Syntax {
    /// The colour of a highlighter token.
    pub fn colour(&self, token: crate::preview::highlight::Token) -> Hsla {
        use crate::preview::highlight::Token as T;
        match token {
            T::Comment => self.comment,
            T::Keyword => self.keyword,
            T::String => self.string,
            T::Number => self.number,
            T::Function => self.function,
            T::Type => self.type_name,
            T::Constant => self.constant,
            T::Punct => self.punctuation,
            T::Tag => self.tag,
            T::Attribute => self.attribute,
        }
    }

    fn slot(&mut self, key: &str) -> Option<&mut Hsla> {
        Some(match key {
            "keyword" => &mut self.keyword,
            "string" => &mut self.string,
            "comment" => &mut self.comment,
            "number" => &mut self.number,
            "function" => &mut self.function,
            "type" => &mut self.type_name,
            "constant" => &mut self.constant,
            "tag" => &mut self.tag,
            "attribute" => &mut self.attribute,
            "punctuation" => &mut self.punctuation,
            _ => return None,
        })
    }

    /// Colours that read on `sheet`: day and night defaults.
    fn fallback(appearance: Appearance) -> Self {
        let c = |hex: u32| -> Hsla { rgba(hex << 8 | 0xFF).into() };
        match appearance {
            Appearance::Day => Self {
                keyword: c(0x9A2B7E),
                string: c(0x2C7D5F),
                comment: c(0x5E6B67),
                number: c(0xB5582F),
                function: c(0x2F6DA8),
                type_name: c(0x127C8A),
                constant: c(0x7A5BB0),
                tag: c(0x9A2B7E),
                attribute: c(0x8A6D12),
                punctuation: c(0x46534F),
            },
            Appearance::Night => Self {
                keyword: c(0xF28CC0),
                string: c(0x6FC3A0),
                comment: c(0x8D9C98),
                number: c(0xEB9A72),
                function: c(0x7FB0E3),
                type_name: c(0x5CC6D3),
                constant: c(0xB79BE6),
                tag: c(0xF28CC0),
                attribute: c(0xD9B65A),
                punctuation: c(0xAEBBB7),
            },
        }
    }
}

/// Who a theme is.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    /// The folder name, or `day` / `night`.
    pub id: String,
    pub name: String,
    /// Which slot (day or night) the theme can fill.
    pub appearance: Appearance,
    pub extends: Option<String>,
    pub builtin: bool,
    /// The theme's folder, for user themes.
    pub dir: Option<PathBuf>,
}

/// One theme, fully resolved: every value is present, whatever the file left out.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeData {
    pub meta: Meta,
    pub colors: Colors,
    pub glass: Glass,
    pub shape: Shape,
    pub density: Density,
    pub fonts: Fonts,
    pub icons: IconSet,
    pub syntax: Syntax,
    /// What the loader changed or refused, in words for Settings.
    pub warnings: Vec<String>,
}

impl ThemeData {
    /// The compiled-in values of a slot: today's look. Also the base of every theme that
    /// extends nothing, and what the app falls back to if a file cannot be read.
    pub fn fallback(appearance: Appearance) -> Self {
        let (id, name, colors) = match appearance {
            Appearance::Day => (DAY_ID, "Day", Colors::day()),
            Appearance::Night => (NIGHT_ID, "Night", Colors::night()),
        };
        Self {
            meta: Meta {
                id: id.to_owned(),
                name: name.to_owned(),
                appearance,
                extends: None,
                builtin: true,
                dir: None,
            },
            colors,
            glass: Glass {
                enabled: false,
                window_blur: true,
                sidebar_alpha: 0.72,
                bar_alpha: 0.80,
                menu_alpha: 0.86,
                list_alpha: 0.96,
            },
            shape: Shape {
                radius_small: px(4.),
                radius: px(6.),
                radius_large: px(10.),
                border: px(1.),
            },
            density: Density {
                bar_height: px(36.),
                row_height: px(30.),
                tile_gap: px(8.),
                scrollbar: px(10.),
                scrollbar_hover: px(12.),
                sidebar_row: px(28.),
            },
            fonts: Fonts {
                ui: super::fonts::UI_FONT.to_owned(),
                mono: super::fonts::MONO_FONT.to_owned(),
                size: px(13.),
                size_small: px(11.),
                files: Vec::new(),
            },
            icons: IconSet {
                set: "default".to_owned(),
                overrides: BTreeMap::new(),
            },
            syntax: Syntax::fallback(appearance),
            warnings: Vec::new(),
        }
    }

    /// The built-in theme of a slot, read from the embedded file. A file that is broken (a
    /// test forbids it) gives [`ThemeData::fallback`].
    pub fn builtin(appearance: Appearance) -> Self {
        let (id, text) = match appearance {
            Appearance::Day => (DAY_ID, DAY_TOML),
            Appearance::Night => (NIGHT_ID, NIGHT_TOML),
        };
        let mut data = Self::fallback(appearance);
        if let Ok(table) = text.parse::<Table>() {
            apply(&mut data, &table, None);
            data.meta.id = id.to_owned();
            data.meta.builtin = true;
            data.meta.dir = None;
            data.meta.extends = None;
        }
        data
    }
}

/// Where a theme's text comes from: the folders of the user's themes, or a test's map.
pub trait ThemeSource {
    /// `theme.toml` of the theme `id` and its folder; `None` when there is none.
    fn read(&self, id: &str) -> Option<(String, Option<PathBuf>)>;
}

/// Whether `id` is a name a theme folder may have: letters, digits, `-` and `_`, 1 to 64 long.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Resolves the theme `id`: its file over the theme it extends (to [`MAX_DEPTH`] links), over
/// the built-in of its slot.
pub fn resolve(id: &str, source: &dyn ThemeSource) -> Result<ThemeData, String> {
    resolve_at(id, source, 0, &mut Vec::new())
}

fn resolve_at(
    id: &str,
    source: &dyn ThemeSource,
    depth: usize,
    seen: &mut Vec<String>,
) -> Result<ThemeData, String> {
    match id {
        DAY_ID => return Ok(ThemeData::builtin(Appearance::Day)),
        NIGHT_ID => return Ok(ThemeData::builtin(Appearance::Night)),
        _ => {}
    }
    if !valid_id(id) {
        return Err(format!("`{id}` is not a theme name"));
    }
    if depth > MAX_DEPTH || seen.iter().any(|s| s == id) {
        return Err(format!("`{id}` extends too many themes, or itself"));
    }
    seen.push(id.to_owned());
    let (text, dir) = source
        .read(id)
        .ok_or_else(|| format!("theme `{id}` does not exist"))?;
    let table = text
        .parse::<Table>()
        .map_err(|e| format!("not valid TOML: {}", first_line(&e.to_string())))?;
    match table.get("schema").and_then(Value::as_integer) {
        Some(SCHEMA) => {}
        Some(other) => {
            return Err(format!(
                "schema {other} is not supported (this app reads 1)"
            ));
        }
        None => return Err("`schema = 1` is missing".to_owned()),
    }
    let extends = table
        .get("extends")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let slot = match table.get("appearance").and_then(Value::as_str) {
        Some("light") | Some("day") => Appearance::Day,
        _ => Appearance::Night,
    };
    let mut data = match &extends {
        Some(base) => resolve_at(base, source, depth + 1, seen)?,
        None => ThemeData::builtin(slot),
    };
    // Warnings of the base theme are its own; this theme starts clean.
    data.warnings.clear();
    data.meta = Meta {
        id: id.to_owned(),
        name: id.to_owned(),
        appearance: if extends.is_some() {
            data.meta.appearance
        } else {
            slot
        },
        extends,
        builtin: false,
        dir: dir.clone(),
    };
    if table.get("appearance").is_some() {
        data.meta.appearance = slot;
    }
    apply(&mut data, &table, dir.as_deref());
    check_contrast(&mut data);
    Ok(data)
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text)
}

/// Lays the tables of `table` over `data`.
fn apply(data: &mut ThemeData, table: &Table, dir: Option<&Path>) {
    for (key, value) in table {
        match (key.as_str(), value) {
            ("schema" | "extends" | "appearance", _) => {}
            ("name", Value::String(name)) => {
                let name: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
                if !name.trim().is_empty() {
                    data.meta.name = name;
                }
            }
            ("colors", Value::Table(t)) => apply_colors(data, t),
            ("glass", Value::Table(t)) => apply_glass(data, t),
            ("shape", Value::Table(t)) => apply_shape(data, t),
            ("density", Value::Table(t)) => apply_density(data, t),
            ("fonts", Value::Table(t)) => apply_fonts(data, t),
            ("icons", Value::Table(t)) => apply_icons(data, t),
            ("syntax", Value::Table(t)) => apply_syntax(data, t),
            (other, _) => data
                .warnings
                .push(format!("unknown or misplaced key `{other}`")),
        }
    }
    if let Some(dir) = dir {
        load_font_files(data, dir);
        load_icon_files(data, dir);
    }
}

/// `#rrggbb` or `#rrggbbaa`.
pub fn parse_hex(text: &str) -> Option<Hsla> {
    let digits = text.strip_prefix('#')?;
    if !digits.is_ascii() || !matches!(digits.len(), 6 | 8) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let rgba_value = if digits.len() == 6 {
        value << 8 | 0xFF
    } else {
        value
    };
    Some(rgba(rgba_value).into())
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(n) => Some(*n as f64),
        Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

/// A number of `table[key]` held to `min..=max`; `None` when absent or not a number (the second
/// case adds a warning). A clamped value adds one too.
fn clamped(
    warnings: &mut Vec<String>,
    section: &str,
    table: &Table,
    key: &str,
    min: f32,
    max: f32,
) -> Option<f32> {
    let value = table.get(key)?;
    let Some(n) = number(value) else {
        warnings.push(format!(
            "`{section}.{key}` is not a number; kept the base value"
        ));
        return None;
    };
    let n = n as f32;
    let held = n.clamp(min, max);
    if (held - n).abs() > f32::EPSILON {
        warnings.push(format!(
            "`{section}.{key}` = {n} is outside {min} to {max}; used {held}"
        ));
    }
    Some(held)
}

fn flag(warnings: &mut Vec<String>, section: &str, table: &Table, key: &str) -> Option<bool> {
    let value = table.get(key)?;
    match value.as_bool() {
        Some(b) => Some(b),
        None => {
            warnings.push(format!("`{section}.{key}` is not true or false"));
            None
        }
    }
}

fn unknown_keys(warnings: &mut Vec<String>, section: &str, table: &Table, known: &[&str]) {
    for key in table.keys() {
        if !known.contains(&key.as_str()) {
            warnings.push(format!("unknown key `{section}.{key}`"));
        }
    }
}

fn apply_colors(data: &mut ThemeData, table: &Table) {
    for (key, value) in table {
        if key == "wash_alpha" {
            match number(value) {
                Some(n) => data.colors.set_wash_alpha(n as f32),
                None => data
                    .warnings
                    .push("`colors.wash_alpha` is not a number".to_owned()),
            }
            continue;
        }
        let Some(text) = value.as_str() else {
            data.warnings.push(format!(
                "`colors.{key}` is not a \"#rrggbb\" string; kept the base colour"
            ));
            continue;
        };
        match parse_hex(text) {
            Some(colour) => {
                if !data.colors.set(key, colour) {
                    data.warnings.push(format!("unknown key `colors.{key}`"));
                }
            }
            None => data.warnings.push(format!(
                "`colors.{key}` = \"{text}\" is not #rrggbb or #rrggbbaa; kept the base colour"
            )),
        }
    }
}

fn apply_glass(data: &mut ThemeData, table: &Table) {
    let w = &mut data.warnings;
    let g = &mut data.glass;
    unknown_keys(
        w,
        "glass",
        table,
        &[
            "enabled",
            "window_blur",
            "sidebar_alpha",
            "bar_alpha",
            "menu_alpha",
            "list_alpha",
        ],
    );
    if let Some(b) = flag(w, "glass", table, "enabled") {
        g.enabled = b;
    }
    if let Some(b) = flag(w, "glass", table, "window_blur") {
        g.window_blur = b;
    }
    for (key, slot) in [
        ("sidebar_alpha", &mut g.sidebar_alpha),
        ("bar_alpha", &mut g.bar_alpha),
        ("menu_alpha", &mut g.menu_alpha),
        ("list_alpha", &mut g.list_alpha),
    ] {
        if let Some(n) = clamped(w, "glass", table, key, 0.4, 1.0) {
            *slot = n;
        }
    }
}

fn apply_shape(data: &mut ThemeData, table: &Table) {
    let w = &mut data.warnings;
    let s = &mut data.shape;
    unknown_keys(
        w,
        "shape",
        table,
        &["radius_small", "radius", "radius_large", "border"],
    );
    for (key, slot, max) in [
        ("radius_small", &mut s.radius_small, 16.),
        ("radius", &mut s.radius, 16.),
        ("radius_large", &mut s.radius_large, 16.),
        ("border", &mut s.border, 3.),
    ] {
        if let Some(n) = clamped(w, "shape", table, key, 0., max) {
            *slot = px(n);
        }
    }
}

fn apply_density(data: &mut ThemeData, table: &Table) {
    let w = &mut data.warnings;
    let d = &mut data.density;
    unknown_keys(
        w,
        "density",
        table,
        &[
            "bar_height",
            "row_height",
            "tile_gap",
            "scrollbar",
            "scrollbar_hover",
            "sidebar_row",
        ],
    );
    for (key, slot, min, max) in [
        ("bar_height", &mut d.bar_height, 28., 56.),
        ("row_height", &mut d.row_height, 18., 40.),
        ("tile_gap", &mut d.tile_gap, 0., 24.),
        ("scrollbar", &mut d.scrollbar, 6., 20.),
        ("scrollbar_hover", &mut d.scrollbar_hover, 6., 24.),
        ("sidebar_row", &mut d.sidebar_row, 20., 40.),
    ] {
        if let Some(n) = clamped(w, "density", table, key, min, max) {
            *slot = px(n);
        }
    }
}

fn family(value: &Value) -> Option<String> {
    let name = value.as_str()?.trim();
    (!name.is_empty() && name.len() <= 96 && !name.chars().any(char::is_control))
        .then(|| name.to_owned())
}

fn apply_fonts(data: &mut ThemeData, table: &Table) {
    unknown_keys(
        &mut data.warnings,
        "fonts",
        table,
        &["ui", "mono", "size", "size_small"],
    );
    for (key, is_ui) in [("ui", true), ("mono", false)] {
        let Some(value) = table.get(key) else {
            continue;
        };
        match family(value) {
            Some(name) if is_ui => data.fonts.ui = name,
            Some(name) => data.fonts.mono = name,
            None => data.warnings.push(format!(
                "`fonts.{key}` is not a font name; kept the base font"
            )),
        }
    }
    if let Some(n) = clamped(&mut data.warnings, "fonts", table, "size", 10., 20.) {
        data.fonts.size = px(n);
    }
    if let Some(n) = clamped(&mut data.warnings, "fonts", table, "size_small", 9., 16.) {
        data.fonts.size_small = px(n);
    }
}

fn apply_icons(data: &mut ThemeData, table: &Table) {
    unknown_keys(&mut data.warnings, "icons", table, &["set"]);
    if let Some(name) = table.get("set").and_then(family) {
        data.icons.set = name;
    }
}

fn apply_syntax(data: &mut ThemeData, table: &Table) {
    for (key, value) in table {
        let colour = value.as_str().and_then(parse_hex);
        match (data.syntax.slot(key), colour) {
            (Some(slot), Some(colour)) => *slot = colour,
            (Some(_), None) => data.warnings.push(format!(
                "`syntax.{key}` is not #rrggbb; kept the base colour"
            )),
            (None, _) => data.warnings.push(format!("unknown key `syntax.{key}`")),
        }
    }
}

/// The files of `dir/<sub>` with the extension in `extensions`, sorted, at most `limit`.
fn files_in(dir: &Path, sub: &str, extensions: &[&str], limit: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir.join(sub)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
        })
        .collect();
    files.sort();
    files.truncate(limit);
    files
}

/// Reads a regular file of at most `cap` bytes. Symbolic links are not followed out of the folder:
/// a link or anything that is not a plain file is refused.
pub fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a plain file".to_owned());
    }
    if meta.len() > cap {
        return Err(format!("over {} KB", cap / 1024));
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

fn is_font_header(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(..4),
        Some([0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf")
    )
}

fn load_font_files(data: &mut ThemeData, dir: &Path) {
    for path in files_in(dir, "fonts", &["ttf", "otf", "ttc"], MAX_FONTS) {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        match read_capped(&path, MAX_FONT_BYTES) {
            Ok(bytes) if is_font_header(&bytes) => data.fonts.files.push(Arc::new(bytes)),
            Ok(_) => data
                .warnings
                .push(format!("fonts/{name} is not a font file; skipped")),
            Err(why) => data.warnings.push(format!("fonts/{name}: {why}; skipped")),
        }
    }
}

/// Whether `bytes` parse as an SVG the renderer can draw.
fn svg_parses(bytes: &[u8]) -> bool {
    resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).is_ok()
}

fn load_icon_files(data: &mut ThemeData, dir: &Path) {
    let known: Vec<&str> = crate::assets::icon_paths().collect();
    for path in files_in(dir, "icons", &["svg"], MAX_ICONS) {
        let Some(file) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let asset = format!("icons/{file}");
        if !known.contains(&asset.as_str()) {
            data.warnings
                .push(format!("icons/{file} replaces no icon; skipped"));
            continue;
        }
        match read_capped(&path, MAX_ICON_BYTES) {
            Ok(bytes) if svg_parses(&bytes) => {
                data.icons.overrides.insert(asset, Arc::new(bytes));
            }
            Ok(_) => data
                .warnings
                .push(format!("icons/{file} does not parse as SVG; skipped")),
            Err(why) => data.warnings.push(format!("icons/{file}: {why}; skipped")),
        }
    }
}

/// Text on its grounds must keep 4.5:1; a theme that does not still loads, with a warning.
fn check_contrast(data: &mut ThemeData) {
    let c = data.colors;
    let mut low = Vec::new();
    for (name, ink) in [("ink", c.ink), ("ink2", c.ink2), ("ink3", c.ink3)] {
        for (ground_name, ground) in [("sheet", c.sheet), ("chrome", c.chrome)] {
            let ratio = super::colors::contrast(ink, ground);
            if ratio < 4.5 {
                low.push(format!("{name} on {ground_name} is {ratio:.1}:1"));
            }
        }
    }
    let ratio = super::colors::contrast(c.on_mark, c.mark);
    if ratio < 4.5 {
        low.push(format!("on_mark on mark is {ratio:.1}:1"));
    }
    if !low.is_empty() {
        data.warnings.push(format!(
            "text may be hard to read (needs 4.5:1): {}",
            low.join(", ")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Map(HashMap<&'static str, &'static str>);

    impl ThemeSource for Map {
        fn read(&self, id: &str) -> Option<(String, Option<PathBuf>)> {
            self.0.get(id).map(|t| ((*t).to_owned(), None))
        }
    }

    fn themes(entries: &[(&'static str, &'static str)]) -> Map {
        Map(entries.iter().copied().collect())
    }

    #[test]
    fn the_embedded_themes_are_todays_look() {
        for appearance in [Appearance::Day, Appearance::Night] {
            let built = ThemeData::builtin(appearance);
            let fallback = ThemeData::fallback(appearance);
            assert!(built.warnings.is_empty(), "{:?}", built.warnings);
            assert_eq!(built.colors, fallback.colors);
            assert_eq!(built.glass, fallback.glass);
            assert_eq!(built.shape, fallback.shape);
            assert_eq!(built.density, fallback.density);
            assert_eq!(built.syntax, fallback.syntax);
            assert_eq!(built.fonts, fallback.fonts);
        }
    }

    #[test]
    fn a_theme_overrides_only_what_it_names() {
        let source = themes(&[(
            "mine",
            "schema = 1\nname = \"Mine\"\nextends = \"night\"\n[colors]\nmark = \"#112233\"\n[density]\nrow_height = 30\n",
        )]);
        let data = resolve("mine", &source).unwrap();
        let night = ThemeData::builtin(Appearance::Night);
        assert_eq!(data.meta.name, "Mine");
        assert_eq!(data.meta.appearance, Appearance::Night);
        assert_eq!(data.colors.mark, parse_hex("#112233").unwrap());
        assert_eq!(data.colors.sheet, night.colors.sheet);
        assert_eq!(data.density.row_height, px(30.));
        assert_eq!(data.density.bar_height, night.density.bar_height);
    }

    #[test]
    fn bad_values_keep_the_base_and_say_so() {
        let source = themes(&[(
            "bad",
            "schema = 1\n[colors]\nmark = \"red\"\nsheet = 7\nnope = \"#ffffff\"\n\
             [density]\nrow_height = 400\nbar_height = \"tall\"\n[glass]\nlist_alpha = 0.01\n\
             [fonts]\nui = \"\"\n[extra]\nx = 1\n",
        )]);
        let data = resolve("bad", &source).unwrap();
        let base = ThemeData::builtin(Appearance::Night);
        assert_eq!(data.colors.mark, base.colors.mark);
        assert_eq!(data.colors.sheet, base.colors.sheet);
        assert_eq!(data.density.row_height, px(40.));
        assert_eq!(data.density.bar_height, base.density.bar_height);
        assert_eq!(data.glass.list_alpha, 0.4);
        assert_eq!(data.fonts.ui, base.fonts.ui);
        assert!(data.warnings.len() >= 7, "{:?}", data.warnings);
    }

    #[test]
    fn a_theme_that_cannot_be_read_is_refused_not_crashed() {
        let source = themes(&[
            ("garbage", "this is = = not toml ["),
            ("noschema", "name = \"x\""),
            ("future", "schema = 9"),
            ("loop-a", "schema = 1\nextends = \"loop-b\""),
            ("loop-b", "schema = 1\nextends = \"loop-a\""),
            ("lost", "schema = 1\nextends = \"nothing\""),
            ("deep", "schema = 1\nextends = \"../escape\""),
        ]);
        for id in [
            "garbage", "noschema", "future", "loop-a", "lost", "deep", "../x", "",
        ] {
            assert!(resolve(id, &source).is_err(), "{id}");
        }
    }

    #[test]
    fn extends_depth_is_capped() {
        let chain = themes(&[
            ("t0", "schema = 1\nextends = \"t1\""),
            ("t1", "schema = 1\nextends = \"t2\""),
            ("t2", "schema = 1\nextends = \"t3\""),
            ("t3", "schema = 1\nextends = \"t4\""),
            ("t4", "schema = 1\nextends = \"t5\""),
            ("t5", "schema = 1\nextends = \"night\""),
        ]);
        assert!(resolve("t0", &chain).is_err());
        assert!(resolve("t2", &chain).is_ok());
    }

    #[test]
    fn hex_parsing_is_strict() {
        assert!(parse_hex("#abcdef").is_some());
        assert!(parse_hex("#abcdef80").is_some());
        for bad in [
            "abcdef",
            "#abcde",
            "#abcdeg",
            "#abcdef8",
            "#\u{e9}bcdef",
            "",
            "#",
        ] {
            assert!(parse_hex(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn low_contrast_warns_but_loads() {
        let source = themes(&[(
            "dim",
            "schema = 1\nextends = \"night\"\n[colors]\nink = \"#172124\"\n",
        )]);
        let data = resolve("dim", &source).unwrap();
        assert!(data.warnings.iter().any(|w| w.contains("hard to read")));
    }
}
