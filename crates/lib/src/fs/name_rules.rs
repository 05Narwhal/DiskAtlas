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

//! What name each writable format can hold, and a check the app runs before anything is written
//! (Y5 Q4).
//!
//! The writer's own `check_name` stays the last word. This table is for the words: it says *why*
//! a name does not fit ("😀 has no place in Mac OS Roman"), counts the length in the unit the
//! format uses, and suggests a name that does fit (every grapheme the format cannot hold becomes
//! `_`, the rest is cut by grapheme, never through an emoji). The limits come from each writer's
//! own validation (read in Y5 Q4); a limit that depends on the volume (littlefs's `name_max`, an AFFS volume with long names) is the common case and is named in the
//! rule's `note`. The `atlas-fs-core` `NameRule` is prose; moving this table into each crate's
//! `CAPABILITIES` is on the open list of Q4's progress entry.

use atlas_hfs::encoding::Encoding;
use unicode_segmentation::UnicodeSegmentation;

/// What a length counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Bytes of the stored encoding.
    Bytes,
    /// UTF-16 code units.
    Utf16,
    /// UDF's OSTA CS0: one byte a character when every character fits a byte, else two a unit,
    /// plus one for the compression id.
    Cs0,
}

/// The characters a format stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repertoire {
    /// Any Unicode text.
    Unicode,
    /// Latin-1 only (Amiga file systems).
    Latin1,
    /// Mac OS Roman only (classic HFS).
    MacRoman,
}

/// One format's rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// The format, as people say it ("classic HFS").
    pub format: &'static str,
    /// Longest name, in `unit`s.
    pub max: usize,
    /// What `max` counts.
    pub unit: Unit,
    /// What the format can store.
    pub repertoire: Repertoire,
    /// Characters the format refuses (control characters and NUL are always refused).
    pub forbidden: &'static str,
    /// True when a name may not end in a dot or a space (Windows formats).
    pub no_trailing_dot_or_space: bool,
    /// What depends on the volume, in words ("" for nothing).
    pub note: &'static str,
}

/// Why a name does not fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Empty, `.` or `..`.
    Reserved,
    /// A character the format refuses.
    Forbidden(String),
    /// A character the format's encoding has no place for.
    Unrepresentable(String),
    /// Ends in a dot or a space.
    TrailingDotOrSpace,
    /// Too long: `used` of `max` in the format's unit.
    TooLong {
        /// Length of the name in the format's unit.
        used: usize,
        /// The most the format holds.
        max: usize,
        /// What both count.
        unit: Unit,
    },
}

impl Unit {
    fn words(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Utf16 => "UTF-16 units",
            Self::Cs0 => "bytes of UDF text",
        }
    }
}

impl Problem {
    /// The sentence for the user.
    #[must_use]
    pub fn message(&self, rule: &Rule) -> String {
        let what = rule.format;
        match self {
            Self::Reserved => "A name cannot be empty, \".\" or \"..\".".to_owned(),
            Self::Forbidden(c) => format!("{what} does not allow \u{201c}{c}\u{201d} in a name."),
            Self::Unrepresentable(c) => match rule.repertoire {
                Repertoire::MacRoman => format!(
                    "\u{201c}{c}\u{201d} has no place in {what} names, which are Mac OS Roman text."
                ),
                Repertoire::Latin1 => format!(
                    "\u{201c}{c}\u{201d} has no place in {what} names, which are Latin-1 text."
                ),
                Repertoire::Unicode => format!("{what} cannot store \u{201c}{c}\u{201d}."),
            },
            Self::TrailingDotOrSpace => format!("{what} names cannot end with a dot or a space."),
            Self::TooLong { used, max, unit } => format!(
                "That name is {used} {w}; {what} holds at most {max}.",
                w = unit.words()
            ),
        }
    }
}

const WINDOWS: &str = "\\/:*?\"<>|";

const fn rule(
    format: &'static str,
    max: usize,
    unit: Unit,
    repertoire: Repertoire,
    forbidden: &'static str,
    no_trailing_dot_or_space: bool,
    note: &'static str,
) -> Rule {
    Rule {
        format,
        max,
        unit,
        repertoire,
        forbidden,
        no_trailing_dot_or_space,
        note,
    }
}

/// Every writable format's rule, in the order `rule_for` tries them. Sources: each writer's
/// `check_name` (ext, XFS, F2FS, Btrfs, APFS, squashfs, cramfs, UDF, littlefs, AFFS) and the
/// crates' `NameRule` (HFS, HFS+, NTFS, exFAT, FAT).
pub const RULES: &[Rule] = &[
    rule(
        "classic HFS",
        31,
        Unit::Bytes,
        Repertoire::MacRoman,
        ":",
        false,
        "",
    ),
    rule(
        "HFS+",
        255,
        Unit::Utf16,
        Repertoire::Unicode,
        "/",
        false,
        "",
    ),
    rule(
        "APFS",
        254,
        Unit::Bytes,
        Repertoire::Unicode,
        "/",
        false,
        "",
    ),
    rule(
        "NTFS",
        255,
        Unit::Utf16,
        Repertoire::Unicode,
        WINDOWS,
        true,
        "",
    ),
    rule(
        "exFAT",
        255,
        Unit::Utf16,
        Repertoire::Unicode,
        WINDOWS,
        true,
        "",
    ),
    rule(
        "FAT",
        255,
        Unit::Utf16,
        Repertoire::Unicode,
        WINDOWS,
        true,
        "A name that needs it gets long-name entries beside its 8.3 alias (as Windows writes them); an 8.3-only reader sees the alias.",
    ),
    rule("ext", 255, Unit::Bytes, Repertoire::Unicode, "/", false, ""),
    rule("XFS", 255, Unit::Bytes, Repertoire::Unicode, "/", false, ""),
    rule(
        "Btrfs",
        255,
        Unit::Bytes,
        Repertoire::Unicode,
        "/",
        false,
        "",
    ),
    rule(
        "F2FS",
        255,
        Unit::Bytes,
        Repertoire::Unicode,
        "/",
        false,
        "",
    ),
    rule(
        "SquashFS",
        256,
        Unit::Bytes,
        Repertoire::Unicode,
        "/",
        false,
        "",
    ),
    rule(
        "cramfs",
        255,
        Unit::Bytes,
        Repertoire::Unicode,
        "/",
        false,
        "",
    ),
    rule("UDF", 255, Unit::Cs0, Repertoire::Unicode, "/", false, ""),
    rule(
        "littlefs",
        255,
        Unit::Bytes,
        Repertoire::Unicode,
        "/",
        false,
        "The limit is the volume's own `name_max`.",
    ),
    rule(
        "Amiga (AFFS)",
        30,
        Unit::Bytes,
        Repertoire::Latin1,
        ":/",
        false,
        "A volume with long names holds 107 bytes.",
    ),
];

/// The rule for a mounted volume's format name (the `format` of its `info()`), or `None` for a
/// format with no writer or no known rule.
#[must_use]
pub fn rule_for(format: &str) -> Option<&'static Rule> {
    let f = format.to_ascii_lowercase();
    let at = if f == "hfs" || f == "hfs standard" {
        0
    } else if f.starts_with("hfs") {
        1
    } else if f.starts_with("apfs") {
        2
    } else if f.starts_with("ntfs") {
        3
    } else if f.starts_with("exfat") {
        4
    } else if f.starts_with("fat") {
        5
    } else if f.starts_with("ext") {
        6
    } else if f.starts_with("xfs") {
        7
    } else if f.starts_with("btrfs") {
        8
    } else if f.starts_with("f2fs") {
        9
    } else if f.starts_with("squash") {
        10
    } else if f.starts_with("cramfs") {
        11
    } else if f.starts_with("udf") {
        12
    } else if f.starts_with("littlefs") {
        13
    } else if f.starts_with("affs") || f.starts_with("amiga") || f.starts_with("ofs") {
        14
    } else {
        return None;
    };
    RULES.get(at)
}

/// How long `name` is in `rule`'s unit.
#[must_use]
pub fn length(rule: &Rule, name: &str) -> usize {
    match rule.unit {
        Unit::Bytes => match rule.repertoire {
            // One byte a character in a single-byte encoding.
            Repertoire::MacRoman | Repertoire::Latin1 => name.chars().count(),
            Repertoire::Unicode => name.len(),
        },
        Unit::Utf16 => name.chars().map(char::len_utf16).sum(),
        Unit::Cs0 => {
            if name.chars().all(|c| u32::from(c) <= 0xFF) {
                name.chars().count().saturating_add(1)
            } else {
                length_utf16(name).saturating_mul(2).saturating_add(1)
            }
        }
    }
}

fn length_utf16(name: &str) -> usize {
    name.chars().map(char::len_utf16).sum()
}

/// True when the format's encoding has a place for the grapheme.
fn representable(rule: &Rule, grapheme: &str) -> bool {
    match rule.repertoire {
        Repertoire::Unicode => true,
        Repertoire::Latin1 => grapheme.chars().all(|c| u32::from(c) <= 0xFF),
        Repertoire::MacRoman => Encoding::Roman.encode(grapheme).is_some(),
    }
}

fn refused_char(rule: &Rule, c: char) -> bool {
    c.is_control() || rule.forbidden.contains(c)
}

/// Checks `name` against `rule`. Linear in the name, whatever it holds.
///
/// # Errors
/// The first [`Problem`] found: reserved, a forbidden character, a character the encoding cannot
/// hold, a trailing dot or space, then the length.
pub fn check(rule: &Rule, name: &str) -> Result<(), Problem> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(Problem::Reserved);
    }
    if let Some(c) = name.chars().find(|&c| refused_char(rule, c)) {
        return Err(Problem::Forbidden(printable(c)));
    }
    if let Some(g) = name.graphemes(true).find(|g| !representable(rule, g)) {
        return Err(Problem::Unrepresentable(g.to_owned()));
    }
    if rule.no_trailing_dot_or_space && (name.ends_with('.') || name.ends_with(' ')) {
        return Err(Problem::TrailingDotOrSpace);
    }
    let used = length(rule, name);
    if used > rule.max {
        return Err(Problem::TooLong {
            used,
            max: rule.max,
            unit: rule.unit,
        });
    }
    Ok(())
}

fn printable(c: char) -> String {
    if c.is_control() {
        format!("U+{:04X}", u32::from(c))
    } else {
        c.to_string()
    }
}

/// A name that fits `rule`, as close to `name` as it can be: each grapheme the format refuses or
/// cannot hold becomes `_`, a trailing dot or space is dropped, and what is too long is cut by
/// grapheme (never through an emoji) before the extension, which stays. `None` when nothing is
/// left to name.
#[must_use]
pub fn suggest(rule: &Rule, name: &str) -> Option<String> {
    let mut clean = String::with_capacity(name.len());
    for g in name.graphemes(true) {
        let bad = g.chars().any(|c| refused_char(rule, c)) || !representable(rule, g);
        clean.push_str(if bad { "_" } else { g });
    }
    if rule.no_trailing_dot_or_space {
        clean.truncate(clean.trim_end_matches(['.', ' ']).len());
    }
    // The extension stays when it is short: "report.docx" cut to its stem.
    let (stem, ext) = match clean.rfind('.') {
        Some(dot) if dot > 0 && clean.len().saturating_sub(dot) <= 16 => clean.split_at(dot),
        _ => (clean.as_str(), ""),
    };
    let mut out = String::with_capacity(clean.len());
    let mut used = length(rule, ext);
    let mut kept = String::new();
    if matches!(rule.unit, Unit::Cs0) {
        // The whole text decides the width; cut the stem until it fits.
        kept.push_str(stem);
        while !kept.is_empty() && length(rule, &format!("{kept}{ext}")) > rule.max {
            let last = kept.graphemes(true).next_back().map_or(0, str::len);
            kept.truncate(kept.len().saturating_sub(last));
        }
        out.push_str(&kept);
        out.push_str(ext);
    } else {
        for g in stem.graphemes(true) {
            let w = length(rule, g);
            if used.saturating_add(w) > rule.max {
                break;
            }
            used = used.saturating_add(w);
            kept.push_str(g);
        }
        out.push_str(&kept);
        out.push_str(ext);
    }
    let out = if rule.no_trailing_dot_or_space {
        out.trim_end_matches(['.', ' ']).to_owned()
    } else {
        out
    };
    (!out.is_empty() && out != "." && out != ".." && check(rule, &out).is_ok()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(format: &str) -> &'static Rule {
        rule_for(format).expect("a rule")
    }

    const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";

    #[test]
    fn an_emoji_has_no_place_in_classic_hfs_and_the_message_says_so() {
        let hfs = rule("HFS");
        let problem = check(hfs, "party \u{1F600}").unwrap_err();
        assert_eq!(problem, Problem::Unrepresentable("\u{1F600}".to_owned()));
        assert!(problem.message(hfs).contains("Mac OS Roman"));
        assert!(check(hfs, "caf\u{E9}").is_ok());
        assert!(check(rule("HFS+"), "party \u{1F600}").is_ok());
    }

    #[test]
    fn lengths_count_in_the_formats_own_unit() {
        // The family emoji is 25 bytes and 11 UTF-16 units.
        assert_eq!(length(rule("ext4"), FAMILY), 25);
        assert_eq!(length(rule("NTFS"), FAMILY), 11);
        // 10 families are 250 bytes: fits ext, 110 units: fits NTFS; 11 are 275 bytes: not ext.
        assert!(check(rule("ext4"), &FAMILY.repeat(10)).is_ok());
        assert!(matches!(
            check(rule("ext4"), &FAMILY.repeat(11)),
            Err(Problem::TooLong {
                used: 275,
                max: 255,
                ..
            })
        ));
        assert!(check(rule("NTFS"), &FAMILY.repeat(23)).is_ok());
        assert!(check(rule("NTFS"), &FAMILY.repeat(24)).is_err());
        // UDF's CS0: 127 two-byte units and the id fit 255; 128 do not.
        assert!(check(rule("UDF"), &"\u{4E2D}".repeat(127)).is_ok());
        assert!(check(rule("UDF"), &"\u{4E2D}".repeat(128)).is_err());
    }

    #[test]
    fn windows_formats_refuse_what_unix_ones_take() {
        assert!(check(rule("ext4"), "a:b?").is_ok());
        assert!(matches!(
            check(rule("exFAT"), "a:b"),
            Err(Problem::Forbidden(_))
        ));
        assert_eq!(
            check(rule("NTFS"), "name."),
            Err(Problem::TrailingDotOrSpace)
        );
        assert!(check(rule("APFS"), "a\u{0}b").is_err());
        assert!(check(rule("HFS+"), "").is_err());
    }

    #[test]
    fn a_suggestion_fits_and_never_cuts_an_emoji_in_half() {
        let hfs = rule("HFS");
        assert_eq!(suggest(hfs, "a\u{1F600}b.txt").as_deref(), Some("a_b.txt"));
        // A keycap and a flag are one grapheme each.
        assert_eq!(suggest(hfs, "1\u{FE0F}\u{20E3}x").as_deref(), Some("_x"));
        // 40 characters cut to 31 bytes, the extension kept.
        let long = format!("{}.docx", "n".repeat(40));
        let cut = suggest(hfs, &long).unwrap();
        assert_eq!(cut.len(), 31);
        assert!(cut.ends_with(".docx"));
        // Emoji at the cut: the family stays whole or goes whole.
        let ext = rule("ext4");
        let name = format!("{}{FAMILY}", "a".repeat(240));
        let cut = suggest(ext, &name).unwrap();
        assert!(cut.len() <= 255 && !cut.contains('\u{200D}'));
        assert_eq!(cut, "a".repeat(240));
        assert_eq!(suggest(rule("NTFS"), "a:b "), Some("a_b".to_owned()));
        assert_eq!(suggest(rule("NTFS"), "..."), None);
    }

    #[test]
    fn a_hostile_name_is_checked_in_linear_time() {
        let hostile = "\u{200D}".repeat(100_000);
        let started = std::time::Instant::now();
        let _ = check(rule("HFS"), &hostile);
        let _ = suggest(rule("HFS"), &hostile);
        let _ = check(rule("UDF"), &"\u{1F600}".repeat(100_000));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn every_writer_row_has_a_rule() {
        for format in super::super::writable::writable_formats() {
            assert!(rule_for(format).is_some(), "no name rule for {format}");
        }
    }
}
