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

//! Search tags: the chips in the search field, the typed forms (`kind:picture modified:2025
//! camera:"X-T5"`) and the suggestion list (design/x1-explorer-parity.md §4.5).
//!
//! Pure: text in, [`Chip`]s out; nothing here touches the UI or a disk. A chip is a label for
//! the field and a [`Spec`] that [`crate::state::search::Filters`] applies. Tags combine as AND;
//! several of a kind that holds a list (Kind, Extension, Camera, Lens, Taken, Created, ISO,
//! Focal length, Dimensions) combine as OR. Size, Modified and Location hold one value: a new
//! chip of those replaces the old one.
//!
//! Wording decisions (Q7): Dimensions means "at least this wide and this tall" (`dim:4000x3000`,
//! `dim:>1920`); Created and the picture tags go through the metadata cache, so they are not
//! instant on a large result set. `label:` reads lane E's `Labels` (host paths only).

use std::ops::RangeInclusive;

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc};
use disk_atlas_lib::search::dict::{Dictionaries, Field};
use disk_atlas_lib::search::fold::fold;
use disk_atlas_lib::search::kind::KindClass;

/// Longest chip text, in bytes (a typed camera name).
const MAX_VALUE: usize = 64;

/// Most suggestions shown.
pub const MAX_SUGGESTIONS: usize = 8;

/// Where a search looks (X4 W5). It is the user's choice for the window and stays between
/// searches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchScope {
    /// The folder the search began in.
    Folder,
    /// The whole volume of that folder.
    #[default]
    Disk,
    /// Every attached host volume and every disk or image open in the app.
    AllDisks,
}

/// What a chip narrows by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    Kind(KindClass),
    /// Folded extension without the dot; empty is "no extension".
    Extension(String),
    Size(RangeInclusive<u64>),
    Modified(RangeInclusive<i64>),
    Created(RangeInclusive<i64>),
    /// Where the search looks: the folder it began in, the whole volume, or every disk.
    Where(SearchScope),
    Taken(RangeInclusive<i64>),
    Camera(String),
    Lens(String),
    Iso(RangeInclusive<u32>),
    /// Hundredths of a millimetre.
    Focal(RangeInclusive<u32>),
    /// At least this wide and this tall, in pixels (0 is no limit).
    Dimensions {
        width: u32,
        height: u32,
    },
    Gps(bool),
    /// A colour label (Finder numbers 1 to 7) on a host path.
    Label(u8),
}

impl Spec {
    /// True for the groups that hold one value: a new chip replaces the old one.
    pub fn single(&self) -> bool {
        matches!(
            self,
            Spec::Size(_) | Spec::Modified(_) | Spec::Where(_) | Spec::Label(_)
        )
    }

    fn group(&self) -> u8 {
        match self {
            Spec::Kind(_) => 0,
            Spec::Extension(_) => 1,
            Spec::Size(_) => 2,
            Spec::Modified(_) => 3,
            Spec::Created(_) => 4,
            Spec::Where(_) => 5,
            Spec::Taken(_) => 6,
            Spec::Camera(_) => 7,
            Spec::Lens(_) => 8,
            Spec::Iso(_) => 9,
            Spec::Focal(_) => 10,
            Spec::Dimensions { .. } => 11,
            Spec::Gps(_) => 12,
            Spec::Label(_) => 13,
        }
    }
}

/// One tag: what the field shows, and what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    pub spec: Spec,
    /// In a suggestion: how many entries of the place carry the value, when known.
    pub count: Option<u32>,
}

impl Chip {
    /// True when `other` is the same tag (the label may differ in wording).
    pub fn same(&self, other: &Chip) -> bool {
        self.spec == other.spec
    }

    /// True when both are of one group (Size and Size).
    pub fn same_group(&self, other: &Chip) -> bool {
        self.spec.group() == other.spec.group()
    }
}

fn chip(prefix: &str, text: &str, spec: Spec) -> Chip {
    Chip {
        label: format!("{prefix}: {text}"),
        spec,
        count: None,
    }
}

// ---------------------------------------------------------------------------------------------
// Numbers and sizes

/// A decimal number with an optional unit: "100", "1.5 GB". `units` maps a folded unit to its
/// factor; no unit means 1.
fn number(text: &str, units: &[(&str, u64)]) -> Option<u64> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(end);
    let unit = fold(unit.trim());
    let factor = if unit.is_empty() {
        1
    } else {
        units.iter().find(|(name, _)| *name == unit)?.1
    };
    if digits.is_empty() || digits.len() > 18 {
        return None;
    }
    let value: f64 = digits.parse().ok()?;
    let total = value * factor as f64;
    (total.is_finite() && (0.0..9.0e18).contains(&total)).then_some(total as u64)
}

const SIZE_UNITS: [(&str, u64); 9] = [
    ("b", 1),
    ("k", 1 << 10),
    ("kb", 1 << 10),
    ("m", 1 << 20),
    ("mb", 1 << 20),
    ("g", 1 << 30),
    ("gb", 1 << 30),
    ("t", 1 << 40),
    ("tb", 1 << 40),
];

/// `>N`, `>=N`, `<N`, `<=N`, `A-B`, `A..B` or `N` (exactly N) over `parse`, as an inclusive
/// range; a strict bound moves by one.
fn bounds(text: &str, parse: impl Fn(&str) -> Option<u64>) -> Option<RangeInclusive<u64>> {
    let t = text.trim();
    let one = |rest: &str| parse(rest.trim());
    if let Some(r) = t.strip_prefix(">=") {
        return Some(one(r)?..=u64::MAX);
    }
    if let Some(r) = t.strip_prefix('>') {
        return Some(one(r)?.checked_add(1)?..=u64::MAX);
    }
    if let Some(r) = t.strip_prefix("<=") {
        return Some(0..=one(r)?);
    }
    if let Some(r) = t.strip_prefix('<') {
        return Some(0..=one(r)?.checked_sub(1)?);
    }
    for sep in ["..", "-"] {
        if let Some((a, b)) = t.split_once(sep) {
            let (a, b) = (one(a)?, one(b)?);
            return (a <= b).then_some(a..=b);
        }
    }
    let n = one(t)?;
    Some(n..=n)
}

fn size_chip(text: &str) -> Option<Chip> {
    let range = bounds(text, |s| number(s, &SIZE_UNITS))?;
    let (lo, hi) = (*range.start(), *range.end());
    let show = crate::format::size;
    let shown = if hi == u64::MAX {
        format!("≥ {}", show(lo))
    } else if lo == 0 {
        format!("≤ {}", show(hi))
    } else if lo == hi {
        show(lo)
    } else {
        format!("{} – {}", show(lo), show(hi))
    };
    Some(chip("Size", &shown, Spec::Size(range)))
}

fn u32_range(text: &str, scale: u64) -> Option<RangeInclusive<u32>> {
    let r = bounds(text, |s| number(s, &[]).map(|n| n.saturating_mul(scale)))?;
    let cap = u64::from(u32::MAX);
    Some((*r.start()).min(cap) as u32..=(*r.end()).min(cap) as u32)
}

fn range_text(r: &RangeInclusive<u32>, scale: u32, unit: &str) -> String {
    let show = |v: u32| {
        if scale == 1 {
            v.to_string()
        } else if v.is_multiple_of(scale) {
            (v / scale).to_string()
        } else {
            format!("{:.1}", f64::from(v) / f64::from(scale))
        }
    };
    let (lo, hi) = (*r.start(), *r.end());
    if hi == u32::MAX {
        format!("≥ {}{unit}", show(lo))
    } else if lo == 0 {
        format!("≤ {}{unit}", show(hi))
    } else if lo == hi {
        format!("{}{unit}", show(lo))
    } else {
        format!("{} – {}{unit}", show(lo), show(hi))
    }
}

// ---------------------------------------------------------------------------------------------
// Dates

/// Midnight of `date` in `tz` as Unix nanoseconds (the first hour that exists, for a zone that
/// skips midnight).
fn midnight<Tz: TimeZone>(date: NaiveDate, tz: &Tz) -> Option<i64> {
    (0..4).find_map(|hour| {
        let naive = date.and_hms_opt(hour, 0, 0)?;
        tz.from_local_datetime(&naive)
            .earliest()?
            .timestamp_nanos_opt()
    })
}

/// A date word as an inclusive span of days: `today`, `yesterday`, `week` (since Monday),
/// `month`, `year`, `lastyear`, `YYYY`, `YYYY-MM`, `YYYY-MM-DD`.
fn span(word: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    let w = fold(word.trim()).replace(' ', "");
    let year_end = |y: i32| NaiveDate::from_ymd_opt(y, 12, 31);
    match w.as_str() {
        "today" => return Some((today, today)),
        "yesterday" => {
            let d = today - Duration::days(1);
            return Some((d, d));
        }
        "week" | "thisweek" => {
            let from = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
            return Some((from, today));
        }
        "month" | "thismonth" => {
            return Some((
                NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?,
                today,
            ));
        }
        "year" | "thisyear" => {
            return Some((NaiveDate::from_ymd_opt(today.year(), 1, 1)?, today));
        }
        "lastyear" => {
            let y = today.year() - 1;
            return Some((NaiveDate::from_ymd_opt(y, 1, 1)?, year_end(y)?));
        }
        _ => {}
    }
    let parts: Vec<&str> = w.split(['-', '/']).collect();
    let num = |s: &str| -> Option<u32> {
        if s.is_empty() || s.len() > 4 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    match parts.as_slice() {
        [y] if y.len() == 4 => {
            let y = i32::try_from(num(y)?).ok()?;
            Some((NaiveDate::from_ymd_opt(y, 1, 1)?, year_end(y)?))
        }
        [y, m] if y.len() == 4 => {
            let y = i32::try_from(num(y)?).ok()?;
            let first = NaiveDate::from_ymd_opt(y, num(m)?, 1)?;
            let next = if first.month() == 12 {
                NaiveDate::from_ymd_opt(y + 1, 1, 1)?
            } else {
                NaiveDate::from_ymd_opt(y, first.month() + 1, 1)?
            };
            Some((first, next - Duration::days(1)))
        }
        [y, m, d] if y.len() == 4 => {
            let day = NaiveDate::from_ymd_opt(i32::try_from(num(y)?).ok()?, num(m)?, num(d)?)?;
            Some((day, day))
        }
        _ => None,
    }
}

/// A date expression as an inclusive range of Unix nanoseconds in `tz`, and its label: a word
/// from [`span`], or `A..B`, `>A`, `<A` over such words.
fn date_range<Tz: TimeZone>(
    text: &str,
    today: NaiveDate,
    tz: &Tz,
) -> Option<(RangeInclusive<i64>, String)> {
    let t = text.trim();
    let start = |d: NaiveDate| midnight(d, tz);
    let end = |d: NaiveDate| midnight(d + Duration::days(1), tz).map(|n| n - 1);
    let show = |d: NaiveDate| d.format("%d %b %Y").to_string();
    if let Some((a, b)) = t.split_once("..") {
        let (a, _) = span(a, today)?;
        let (_, b) = span(b, today)?;
        if a > b {
            return None;
        }
        return Some((start(a)?..=end(b)?, format!("{} – {}", show(a), show(b))));
    }
    if let Some(r) = t.strip_prefix('>') {
        let (_, b) = span(r, today)?;
        let from = b + Duration::days(1);
        return Some((start(from)?..=i64::MAX, format!("after {}", show(b))));
    }
    if let Some(r) = t.strip_prefix('<') {
        let (a, _) = span(r, today)?;
        return Some((i64::MIN..=start(a)? - 1, format!("before {}", show(a))));
    }
    let (a, b) = span(t, today)?;
    let label = match fold(t).replace(' ', "").as_str() {
        "today" => "today".to_owned(),
        "yesterday" => "yesterday".to_owned(),
        "week" | "thisweek" => "this week".to_owned(),
        "month" | "thismonth" => "this month".to_owned(),
        "year" | "thisyear" => "this year".to_owned(),
        "lastyear" => "last year".to_owned(),
        _ if t.len() == 4 => t.to_owned(),
        _ if a == b => show(a),
        _ => format!("{} – {}", show(a), show(b)),
    };
    Some((start(a)?..=end(b)?, label))
}

// ---------------------------------------------------------------------------------------------
// Typed forms

/// The chip for `key:value` (`value` unquoted), or `None` when the key is not a tag, the value
/// does not read. `now` is the moment dates are
/// counted from.
pub fn typed(key: &str, value: &str, now: DateTime<Local>) -> Option<Chip> {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_VALUE {
        return None;
    }
    let today = now.date_naive();
    match fold(key).as_str() {
        "kind" | "type" => kind_chip(value),
        "ext" | "extension" => {
            let e = fold(value.trim_start_matches('.'));
            if e.len() > 16 || e.contains(['.', '/', '\\', ' ']) {
                return None;
            }
            let shown = if e.is_empty() {
                "none".to_owned()
            } else {
                format!(".{e}")
            };
            Some(chip("Extension", &shown, Spec::Extension(e)))
        }
        "size" => size_chip(value),
        "modified" | "date" => {
            let (r, l) = date_range(value, today, &Local)?;
            Some(chip("Modified", &l, Spec::Modified(r)))
        }
        "created" => {
            let (r, l) = date_range(value, today, &Local)?;
            Some(chip("Created", &l, Spec::Created(r)))
        }
        "taken" => {
            // Taken is the camera's wall clock, read as UTC.
            let (r, l) = date_range(value, today, &Utc)?;
            Some(chip("Taken", &l, Spec::Taken(r)))
        }
        "where" | "in" | "location" => match fold(value).replace(' ', "").as_str() {
            "folder" | "thisfolder" => Some(chip(
                "Location",
                "this folder",
                Spec::Where(SearchScope::Folder),
            )),
            "disk" | "thisdisk" | "volume" | "thisvolume" => Some(chip(
                "Location",
                "this disk",
                Spec::Where(SearchScope::Disk),
            )),
            "all" | "alldisks" | "everywhere" => Some(chip(
                "Location",
                "all disks",
                Spec::Where(SearchScope::AllDisks),
            )),
            _ => None,
        },
        "camera" => Some(chip("Camera", value, Spec::Camera(value.to_owned()))),
        "lens" => Some(chip("Lens", value, Spec::Lens(value.to_owned()))),
        "iso" => {
            let r = u32_range(value, 1)?;
            Some(chip("ISO", &range_text(&r, 1, ""), Spec::Iso(r)))
        }
        "focal" | "focallength" | "mm" => {
            let r = u32_range(value.trim_end_matches("mm"), 100)?;
            Some(chip(
                "Focal length",
                &range_text(&r, 100, " mm"),
                Spec::Focal(r),
            ))
        }
        "dim" | "dimensions" | "res" => dimensions_chip(value),
        "gps" => match fold(value).as_str() {
            "yes" | "true" | "1" => Some(chip("GPS", "yes", Spec::Gps(true))),
            "no" | "false" | "0" => Some(chip("GPS", "no", Spec::Gps(false))),
            _ => None,
        },
        "label" | "labels" | "color" | "colour" => {
            let colour = crate::state::labels::colour_named(value)?;
            let name = crate::state::labels::default_name(colour)?;
            Some(chip("Label", name, Spec::Label(colour)))
        }
        _ => None,
    }
}

fn kind_chip(value: &str) -> Option<Chip> {
    let v = fold(value);
    let alias = match v.as_str() {
        "image" | "images" | "photo" | "photos" | "pictures" => Some(KindClass::Image),
        "movie" | "movies" | "videos" => Some(KindClass::Video),
        "folders" | "directory" => Some(KindClass::Folder),
        "documents" | "doc" => Some(KindClass::Document),
        "code" | "data" => Some(KindClass::Code),
        "dmg" | "iso" => Some(KindClass::DiskImage),
        "3d" | "model" | "models" => Some(KindClass::Model),
        _ => None,
    };
    let class = alias.or_else(|| {
        KindClass::ALL
            .into_iter()
            .find(|c| fold(c.label()).starts_with(&v))
    })?;
    Some(chip("Kind", class.label(), Spec::Kind(class)))
}

fn dimensions_chip(value: &str) -> Option<Chip> {
    let v = value
        .trim()
        .trim_start_matches(">=")
        .trim_start_matches('>')
        .trim();
    let (w, h) = match v.split_once(['x', 'X', '×']) {
        Some((w, h)) => (w.trim(), h.trim()),
        None => (v, ""),
    };
    let side = |s: &str| -> Option<u32> {
        if s.is_empty() {
            Some(0)
        } else {
            u32::try_from(number(s.trim_end_matches("px"), &[])?).ok()
        }
    };
    let (width, height) = (side(w)?, side(h)?);
    if width == 0 && height == 0 {
        return None;
    }
    let shown = match (width, height) {
        (w, 0) => format!("≥ {w} px wide"),
        (0, h) => format!("≥ {h} px tall"),
        (w, h) => format!("≥ {w} × {h}"),
    };
    Some(chip(
        "Dimensions",
        &shown,
        Spec::Dimensions { width, height },
    ))
}

/// Splits `input` at whitespace; a value after `:` may be quoted (`camera:"X-T5 Mark II"`).
/// Quotes are removed. The flag is false for a word with an unclosed quote.
fn split_words(input: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in input.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push((std::mem::take(&mut cur), true));
                }
                any = false;
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push((cur, !quoted));
    }
    out
}

/// Takes every complete typed form out of `input`: `(chips, the rest of the text)`. A word that
/// is not a tag, or whose value does not read, stays in the text; so does the last word when
/// `input` does not end in a space (the user is still typing it).
pub fn take_typed(input: &str, now: DateTime<Local>) -> (Vec<Chip>, String) {
    let finished = input.ends_with(char::is_whitespace);
    let list = split_words(input);
    let last = list.len().saturating_sub(1);
    let mut chips: Vec<Chip> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    for (i, (word, closed)) in list.into_iter().enumerate() {
        let done = closed && (finished || i != last);
        let parsed = if done {
            word.split_once(':').and_then(|(k, v)| typed(k, v, now))
        } else {
            None
        };
        match parsed {
            Some(c) => {
                if !chips.iter().any(|x| x.same(&c)) {
                    chips.push(c);
                }
            }
            None => rest.push(word),
        }
    }
    (chips, rest.join(" "))
}

// ---------------------------------------------------------------------------------------------
// Suggestions

/// The tags offered by name: the catalogue.
fn catalogue(now: DateTime<Local>) -> Vec<Chip> {
    let mut out = Vec::new();
    for class in KindClass::ALL {
        if class != KindClass::Other {
            out.push(chip("Kind", class.label(), Spec::Kind(class)));
        }
    }
    let mut add = |key: &str, value: &str| {
        if let Some(c) = typed(key, value, now) {
            out.push(c);
        }
    };
    for v in ["<1MB", "1MB-100MB", ">100MB", ">1GB"] {
        add("size", v);
    }
    for key in ["modified", "created"] {
        for v in ["today", "week", "month", "year"] {
            add(key, v);
        }
    }
    add("where", "folder");
    add("where", "disk");
    add("where", "all");
    add("taken", "year");
    add("taken", "lastyear");
    add("gps", "yes");
    add("gps", "no");
    for colour in 1..=7u8 {
        if let Some(name) = crate::state::labels::default_name(colour) {
            add("label", name);
        }
    }
    add("iso", ">=1600");
    add("focal", ">=200");
    add("dim", "1920x1080");
    add("dim", "3840x2160");
    out
}

/// The words of `text` folded, split at anything not a letter or digit.
fn folded_words(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// True when every typed word begins some word of `label`.
fn matches_words(label: &str, typed: &[String]) -> bool {
    let have = folded_words(label);
    typed
        .iter()
        .all(|t| have.iter().any(|h| h.starts_with(t.as_str())))
}

fn is_key(word: &str) -> bool {
    matches!(
        fold(word).as_str(),
        "kind"
            | "ext"
            | "size"
            | "modified"
            | "created"
            | "taken"
            | "camera"
            | "lens"
            | "iso"
            | "focal"
            | "dim"
            | "gps"
            | "label"
            | "where"
    )
}

/// What the field offers for `input` with no dictionaries: only a typed form (`key:value`,
/// `.ext`).
#[cfg(test)]
pub fn suggest(input: &str, now: DateTime<Local>) -> Vec<Chip> {
    suggest_with(input, now, &[])
}

/// The chip for a dictionary value, carrying how many entries have it.
fn value_chip(field: Field, text: &str, count: u32, now: DateTime<Local>) -> Option<Chip> {
    let mut chip = match field {
        Field::Extension => typed("ext", text, now),
        Field::Year => typed("modified", text, now),
        Field::Camera => typed("camera", text, now),
        Field::Lens => typed("lens", text, now),
        // Kinds and labels are in the catalogue (the dictionary gives their counts); a folder
        // name is no tag.
        Field::Kind | Field::Label | Field::Folder => None,
    }?;
    chip.count = Some(count);
    Some(chip)
}

/// How many entries carry the value a catalogue chip stands for, if the dictionaries say.
fn catalogue_count(spec: &Spec, dicts: &[&Dictionaries]) -> Option<u32> {
    let (field, text) = match spec {
        Spec::Kind(class) => (Field::Kind, class.label().to_owned()),
        Spec::Label(colour) => (Field::Label, colour.to_string()),
        _ => return None,
    };
    // The same kind or label in several places counts all of them.
    dicts
        .iter()
        .filter_map(|d| {
            d.get(field)
                .values()
                .find(|m| m.text == text)
                .map(|m| m.count)
        })
        .reduce(u32::saturating_add)
}

/// [`suggest`] with the values the place really holds (X2 §4.7): the dictionary values that
/// match the typed text at a word start, commonest first, come before the catalogue; colour
/// labels and kinds nobody uses are not offered, and no extension, year, camera or lens is ever
/// guessed from free text (X3 Z4). Without dictionaries only a typed form is offered.
pub fn suggest_with(input: &str, now: DateTime<Local>, dicts: &[&Dictionaries]) -> Vec<Chip> {
    let input = input.trim();
    let mut out: Vec<Chip> = Vec::new();
    if input.is_empty() {
        return out;
    }
    let push = |c: Chip, out: &mut Vec<Chip>| {
        if out.len() < MAX_SUGGESTIONS && !out.iter().any(|x| x.same(&c)) {
            out.push(c);
        }
    };
    let (key, value) = match input.split_once(':') {
        Some((k, v)) => (Some(k), v),
        None => match input.split_once(' ') {
            Some((k, v)) if is_key(k) => (Some(k), v),
            _ => (None, input),
        },
    };
    if let Some(key) = key
        && let Some(c) = typed(key, value.trim_matches('"'), now)
    {
        push(c, &mut out);
    }
    let words = folded_words(input);
    let has = |f: Field| dicts.iter().any(|d| !d.get(f).is_empty());
    let known = Field::ALL.iter().any(|&f| has(f));
    let meta_known = has(Field::Camera) || has(Field::Lens);
    if known && !words.is_empty() {
        // `camera:can` looks in cameras only; anything else in every field.
        let only = match key.map(fold).as_deref() {
            Some("camera") => Some(Field::Camera),
            Some("lens") => Some(Field::Lens),
            Some("ext" | "extension") => Some(Field::Extension),
            Some("modified" | "date") => Some(Field::Year),
            _ => None,
        };
        let needle = if only.is_some() {
            value.trim_matches('"')
        } else {
            input
        };
        let mut found: Vec<Chip> = Vec::new();
        for field in Field::ALL {
            if only.is_some_and(|f| f != field) {
                continue;
            }
            for d in dicts {
                for m in d.get(field).suggest(needle, MAX_SUGGESTIONS) {
                    found.extend(value_chip(field, m.text, m.count, now));
                }
            }
        }
        // The same value in several places' dictionaries (All disks) is one chip with the
        // counts added.
        let mut merged: Vec<Chip> = Vec::with_capacity(found.len());
        for c in found {
            match merged.iter_mut().find(|m| m.same(&c)) {
                Some(m) => {
                    m.count = match (m.count, c.count) {
                        (Some(a), Some(b)) => Some(a.saturating_add(b)),
                        (a, b) => a.or(b),
                    };
                }
                None => merged.push(c),
            }
        }
        merged.sort_by_key(|c| std::cmp::Reverse(c.count));
        for c in merged {
            push(c, &mut out);
        }
    }
    // Z4: until the place's dictionaries exist (the index is still being built) nothing is
    // offered but what the user typed as a tag; the field's "Name contains …" row stands alone.
    // Kinds and labels need a count; picture presets need picture metadata.
    if known && !words.is_empty() {
        for mut c in catalogue(now) {
            if !matches_words(&c.label, &words) {
                continue;
            }
            c.count = catalogue_count(&c.spec, dicts);
            let wanted = match c.spec {
                Spec::Label(_) | Spec::Kind(_) => c.count.is_some(),
                Spec::Taken(_)
                | Spec::Gps(_)
                | Spec::Iso(_)
                | Spec::Focal(_)
                | Spec::Dimensions { .. } => meta_known,
                _ => true,
            };
            if wanted {
                push(c, &mut out);
            }
        }
    }
    // `.png` is an extension typed as one, not a guess.
    if key.is_none()
        && let Some(rest) = input.strip_prefix('.')
        && let Some(c) = typed("ext", rest, now)
    {
        push(c, &mut out);
    }
    out
}

/// `label` cut into runs, `true` where a typed word begins one of its words: what the list shows
/// in bold. A word whose folded length differs is not bolded.
pub fn highlight(label: &str, input: &str) -> Vec<(String, bool)> {
    let typed = folded_words(input);
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut run = String::new();
    let mut run_alpha = false;
    for c in label.chars() {
        let alpha = c.is_alphanumeric();
        if !run.is_empty() && alpha != run_alpha {
            parts.push((std::mem::take(&mut run), run_alpha));
        }
        run_alpha = alpha;
        run.push(c);
    }
    if !run.is_empty() {
        parts.push((run, run_alpha));
    }
    let mut out = Vec::new();
    for (part, alpha) in parts {
        let folded = fold(&part);
        let n = if alpha && folded.chars().count() == part.chars().count() {
            typed
                .iter()
                .filter(|t| folded.starts_with(t.as_str()))
                .map(|t| t.chars().count())
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        let cut: usize = part.chars().take(n).map(char::len_utf8).sum();
        if cut > 0 {
            out.push((part[..cut].to_owned(), true));
            if cut < part.len() {
                out.push((part[cut..].to_owned(), false));
            }
        } else {
            out.push((part, false));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use disk_atlas_lib::search::dict::{Dictionaries, Field};

    #[test]
    fn real_values_come_first_ranked_by_count_with_their_counts() {
        let d = Dictionaries::from_values(&[
            (Field::Camera, "Canon EOS R6", 1204),
            (Field::Camera, "Canon EOS 5D", 300),
            (Field::Extension, "cr3", 900),
            (Field::Extension, "jpg", 50),
            (Field::Kind, "Picture", 950),
        ]);
        let now = Local::now();
        let got = suggest_with("canon", now, &[&d]);
        let labels: Vec<_> = got.iter().map(|c| (c.label.as_str(), c.count)).collect();
        assert_eq!(
            labels[..2],
            [
                ("Camera: Canon EOS R6", Some(1204)),
                ("Camera: Canon EOS 5D", Some(300))
            ]
        );
        // `camera:` looks in cameras only.
        let got = suggest_with("camera:5d", now, &[&d]);
        assert_eq!(got.first().map(|c| c.label.as_str()), Some("Camera: 5d"));
        assert!(got.iter().any(|c| c.label == "Camera: Canon EOS 5D"));
        // A kind in the catalogue shows its count; a kind nobody has is not offered.
        let got = suggest_with("pic", now, &[&d]);
        assert_eq!(got.first().and_then(|c| c.count), Some(950));
        assert!(
            !suggest_with("video", now, &[&d])
                .iter()
                .any(|c| matches!(c.spec, Spec::Kind(_)))
        );
        // Text that matches nothing, once cameras are known, guesses nothing.
        assert!(suggest_with("zzzz", now, &[&d]).is_empty());
        // Without dictionaries (still indexing) nothing is guessed: no extension, year, camera,
        // lens or kind (#11).
        for text in ["zzzz", "canon", "2025", "pic", "jpg"] {
            assert!(suggest_with(text, now, &[]).is_empty(), "{text}");
        }
        // Kinds known but no picture read yet: no camera guess, no picture presets.
        let kinds = Dictionaries::from_values(&[(Field::Kind, "Picture", 950)]);
        assert!(suggest_with("canon", now, &[&kinds]).is_empty());
        assert!(
            !suggest_with("taken", now, &[&kinds])
                .iter()
                .any(|c| matches!(c.spec, Spec::Taken(_)))
        );
    }

    use super::*;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, 17, 12, 0, 0).unwrap()
    }

    #[test]
    fn a_value_of_another_volume_is_offered_only_for_all_disks_and_counts_add_up() {
        // The dictionaries of this disk, and of another volume that also holds pictures.
        let here = Dictionaries::from_values(&[
            (Field::Camera, "Canon EOS R6", 10),
            (Field::Kind, "Picture", 10),
        ]);
        let there = Dictionaries::from_values(&[
            (Field::Camera, "Canon EOS R6", 5),
            (Field::Camera, "Canon EOS 5D", 7),
            (Field::Kind, "Picture", 12),
        ]);
        let labels = |dicts: &[&Dictionaries]| -> Vec<(String, Option<u32>)> {
            suggest_with("canon", now(), dicts)
                .into_iter()
                .map(|c| (c.label, c.count))
                .collect()
        };
        // This disk: the other volume's camera is not offered.
        assert_eq!(
            labels(&[&here]),
            [("Camera: Canon EOS R6".to_owned(), Some(10))]
        );
        // All disks: the union, one chip per value with the counts added, commonest first.
        assert_eq!(
            labels(&[&here, &there]),
            [
                ("Camera: Canon EOS R6".to_owned(), Some(15)),
                ("Camera: Canon EOS 5D".to_owned(), Some(7)),
            ]
        );
        let kind = suggest_with("pic", now(), &[&here, &there]);
        assert_eq!(kind.first().and_then(|c| c.count), Some(22));
        // Picture presets need a camera or lens in the scope: none here, so none offered.
        let kinds_only = Dictionaries::from_values(&[(Field::Kind, "Picture", 3)]);
        assert!(
            !suggest_with("taken", now(), &[&kinds_only])
                .iter()
                .any(|c| matches!(c.spec, Spec::Taken(_)))
        );
        assert!(
            suggest_with("taken", now(), &[&here])
                .iter()
                .any(|c| matches!(c.spec, Spec::Taken(_)))
        );
    }

    #[test]
    fn a_dictionary_not_ready_offers_only_typed_forms() {
        for text in ["canon", "pic", "jpg", "2025", "taken", "red"] {
            assert!(suggest_with(text, now(), &[]).is_empty(), "{text}");
        }
        let typed = suggest_with("camera:x", now(), &[]);
        assert_eq!(typed.len(), 1);
        assert!(typed[0].count.is_none());
        assert_eq!(
            typed_chip_scope("where:all"),
            Some(SearchScope::AllDisks),
            "where:all is All disks"
        );
        assert_eq!(typed_chip_scope("where:disk"), Some(SearchScope::Disk));
        assert_eq!(typed_chip_scope("where:folder"), Some(SearchScope::Folder));
    }

    fn typed_chip_scope(input: &str) -> Option<SearchScope> {
        let (key, value) = input.split_once(':')?;
        match typed(key, value, now())?.spec {
            Spec::Where(scope) => Some(scope),
            _ => None,
        }
    }

    #[test]
    fn label_tag_reads_a_colour_name_and_replaces_the_old_label() {
        let red = typed("label", "red", now()).unwrap();
        assert_eq!(red.spec, Spec::Label(6));
        assert_eq!(
            typed("colour", "  Blue ", now()).unwrap().spec,
            Spec::Label(4)
        );
        assert!(typed("label", "chartreuse", now()).is_none());
        assert!(red.spec.single(), "a second label replaces the first");
    }

    #[test]
    fn typed_forms_become_chips_and_leave_the_rest() {
        let (chips, rest) = take_typed(
            r#"holiday kind:picture modified:2025 camera:"X-T5 II" size:>100MB nope:x "#,
            now(),
        );
        let labels: Vec<&str> = chips.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels[..3],
            ["Kind: Picture", "Modified: 2025", "Camera: X-T5 II"]
        );
        assert_eq!(chips[3].spec, Spec::Size(((100 << 20) + 1)..=u64::MAX));
        assert_eq!(rest, "holiday nope:x");
        // The word still being typed stays text; hostile values are refused, not panicked on.
        let (chips, rest) = take_typed("kind:pic", now());
        assert!(chips.is_empty() && rest == "kind:pic");
        for bad in [
            "size:>",
            "size:99999999999999999999999TB",
            "modified:2025-13-40",
            "modified:..",
            "iso:5-1",
            "dim:x",
            "kind:",
            "ext:a/b",
        ] {
            let (chips, _) = take_typed(&format!("{bad} "), now());
            assert!(chips.is_empty(), "{bad}");
        }
    }

    #[test]
    fn ranges_and_dates() {
        let c = typed("size", "1MB-100MB", now()).unwrap();
        assert_eq!(c.spec, Spec::Size((1 << 20)..=(100 << 20)));
        assert_eq!(
            typed("iso", ">=1600", now()).unwrap().spec,
            Spec::Iso(1600..=u32::MAX)
        );
        assert_eq!(
            typed("focal", "24-70", now()).unwrap().spec,
            Spec::Focal(2400..=7000)
        );
        assert_eq!(
            typed("dim", "4000x3000", now()).unwrap().spec,
            Spec::Dimensions {
                width: 4000,
                height: 3000
            }
        );
        let day = 86_400_000_000_000i64;
        let Spec::Taken(r) = typed("taken", "2025-03-14", now()).unwrap().spec else {
            panic!()
        };
        assert_eq!(r.end() - r.start() + 1, day); // UTC has no DST
        let Spec::Created(r) = typed("created", "2025-02", now()).unwrap().spec else {
            panic!()
        };
        let width = r.end() - r.start() + 1;
        assert!((27 * day..=29 * day + day / 12).contains(&width), "{width}");
        let Spec::Modified(r) = typed("modified", "week", now()).unwrap().spec else {
            panic!()
        };
        assert!(r.start() < r.end());
        assert_eq!(
            typed("ext", ".JPG", now()).unwrap().spec,
            Spec::Extension("jpg".into())
        );
    }

    #[test]
    fn suggestions_rank_and_highlight() {
        // Typed tags stand without dictionaries.
        assert_eq!(
            suggest("camera fuji", now())[0].spec,
            Spec::Camera("fuji".into())
        );
        assert_eq!(
            suggest(".png", now())[0].spec,
            Spec::Extension("png".into())
        );
        assert!(suggest("", now()).is_empty());
        assert!(suggest("zzzzzzzzzz", now()).len() <= MAX_SUGGESTIONS);
        let runs = highlight("Kind: Picture", "pic ki");
        let bold: Vec<&str> = runs.iter().filter(|r| r.1).map(|r| r.0.as_str()).collect();
        assert_eq!(bold, ["Ki", "Pic"]);
        assert_eq!(
            runs.iter().map(|r| r.0.as_str()).collect::<String>(),
            "Kind: Picture"
        );
    }
}
