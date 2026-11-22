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

//! Which sections the sidebar shows, in which order, and which rows the user hid
//! (`x2-look-reach-preview.md` 2.6). Pure functions over the two saved lines
//! (`sidebar.sections`, `sidebar.hidden`), tested without a window.
//!
//! Both lines are hostile text like any settings value: unknown or repeated sections are
//! dropped, a section a file leaves out is put back at the end so it never vanishes by
//! accident, and the hidden list is capped.

use std::collections::BTreeSet;

/// The saved order of the sections and the list of what the user hid.
pub const SECTIONS_KEY: &str = "sidebar.sections";
pub const HIDDEN_KEY: &str = "sidebar.hidden";

/// One block of the sidebar, in the sense of one heading with its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    Disks,
    DiskImages,
    ThisComputer,
    Pinned,
    Cloud,
    Labels,
    Extras,
}

impl Section {
    /// The order of a sidebar nobody customized.
    pub const ALL: [Section; 7] = [
        Section::Disks,
        Section::DiskImages,
        Section::ThisComputer,
        Section::Pinned,
        Section::Cloud,
        Section::Labels,
        Section::Extras,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Disks => "disks",
            Self::DiskImages => "images",
            Self::ThisComputer => "computer",
            Self::Pinned => "pinned",
            Self::Cloud => "cloud",
            Self::Labels => "labels",
            Self::Extras => "more",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Disks => "Disks",
            Self::DiskImages => "Disk images",
            Self::ThisComputer => "This computer",
            Self::Pinned => "Pinned",
            Self::Cloud => "Cloud and apps",
            Self::Labels => "Labels",
            Self::Extras => "More places",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.key() == key)
    }

    /// The entry of this section in the hidden list.
    pub fn hidden_key(self) -> String {
        format!("s:{}", self.key())
    }
}

/// The sections in the order `text` saves. A missing line is the default order; sections the
/// line leaves out follow at the end in the default order.
pub fn parse_order(text: Option<&str>) -> Vec<Section> {
    let mut order: Vec<Section> = Vec::new();
    for key in text.unwrap_or_default().split(',') {
        if let Some(section) = Section::from_key(key.trim())
            && !order.contains(&section)
        {
            order.push(section);
        }
    }
    for section in Section::ALL {
        if !order.contains(&section) {
            order.push(section);
        }
    }
    order
}

/// The text to save for `order`; empty for the default order, which removes the line.
pub fn serialize_order(order: &[Section]) -> String {
    if order == Section::ALL {
        return String::new();
    }
    order
        .iter()
        .map(|section| section.key())
        .collect::<Vec<_>>()
        .join(",")
}

/// Moves the section at `from` so that it sits before the one at `to` (the end for a position
/// past the end). Returns whether the order changed.
pub fn move_section(order: &mut Vec<Section>, from: usize, to: usize) -> bool {
    if from >= order.len() {
        return false;
    }
    let section = order.remove(from);
    let to = if to > from { to - 1 } else { to };
    let to = to.min(order.len());
    order.insert(to, section);
    to != from
}

/// The most entries the hidden list keeps.
pub const MAX_HIDDEN: usize = 512;
/// The longest entry (a path) the hidden list keeps.
const MAX_ENTRY: usize = 1024;

/// What the user hid: `s:<section>` for a whole section and one entry per row, made by
/// [`row_key`].
pub fn parse_hidden(text: Option<&str>) -> BTreeSet<String> {
    let mut hidden = BTreeSet::new();
    for entry in text.unwrap_or_default().split(',') {
        let entry = decode(entry.trim());
        if entry.len() < 3 || entry.len() > MAX_ENTRY || entry.contains(['\n', '\r', '\0']) {
            continue;
        }
        if hidden.len() == MAX_HIDDEN {
            break;
        }
        hidden.insert(entry);
    }
    hidden
}

/// The text to save for `hidden`; empty when nothing is hidden.
pub fn serialize_hidden(hidden: &BTreeSet<String>) -> String {
    hidden
        .iter()
        .map(|entry| encode(entry))
        .collect::<Vec<_>>()
        .join(",")
}

/// The entry for one row: `kind` is `d` for a disk, `h` for a place of this computer, `p` for a
/// pin and `c` for a cloud place; `id` is what names it across runs (a device path, a folder).
pub fn row_key(kind: char, id: &str) -> String {
    format!("{kind}:{id}")
}

/// Adds or removes `entry`. Returns whether the set changed.
pub fn set_hidden(hidden: &mut BTreeSet<String>, entry: String, hide: bool) -> bool {
    if hide {
        hidden.len() < MAX_HIDDEN && hidden.insert(entry)
    } else {
        hidden.remove(&entry)
    }
}

/// Commas separate the entries, so a comma or a percent sign inside one is written as `%2C` or
/// `%25`.
fn encode(entry: &str) -> String {
    entry.replace('%', "%25").replace(',', "%2C")
}

fn decode(entry: &str) -> String {
    entry.replace("%2C", ",").replace("%25", "%")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_order_saves_nothing_and_a_custom_one_round_trips() {
        assert_eq!(parse_order(None), Section::ALL);
        assert_eq!(serialize_order(&Section::ALL), "");
        let mut order = parse_order(None);
        assert!(move_section(&mut order, 3, 0));
        assert_eq!(order[0], Section::Pinned);
        assert_eq!(parse_order(Some(&serialize_order(&order))), order);
    }

    #[test]
    fn hostile_order_text_never_loses_or_repeats_a_section() {
        let order = parse_order(Some("labels, labels ,bogus,,pinned,\u{0}"));
        assert_eq!(order.len(), Section::ALL.len());
        assert_eq!(&order[..2], &[Section::Labels, Section::Pinned]);
        // The ones the line left out follow in the default order.
        assert_eq!(order[2], Section::Disks);
        let mut seen = std::collections::HashSet::new();
        assert!(order.iter().all(|section| seen.insert(*section)));
    }

    #[test]
    fn moves_stay_inside_the_list() {
        let mut order = parse_order(None);
        assert!(!move_section(&mut order, 9, 0));
        assert!(!move_section(&mut order, 2, 2));
        assert!(!move_section(&mut order, 2, 3));
        assert!(move_section(&mut order, 0, 99));
        assert_eq!(order.last(), Some(&Section::Disks));
    }

    #[test]
    fn hidden_entries_survive_commas_and_hostile_text() {
        let mut hidden = BTreeSet::new();
        let odd = row_key('p', "C:\\Users\\a,b\\100%");
        assert!(set_hidden(&mut hidden, odd.clone(), true));
        assert!(set_hidden(&mut hidden, Section::Cloud.hidden_key(), true));
        assert!(!set_hidden(&mut hidden, odd.clone(), true));
        let text = serialize_hidden(&hidden);
        assert_eq!(parse_hidden(Some(&text)), hidden);
        // Junk, empty and too-short entries, a huge one, and a flood are all cut down.
        let junk = format!(",x,{},{},a:b", "z".repeat(5000), "q:ok");
        assert_eq!(parse_hidden(Some(&junk)).len(), 2);
        let flood = (0..2000)
            .map(|n| format!("d:/dev/{n}"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(parse_hidden(Some(&flood)).len(), MAX_HIDDEN);
        assert!(set_hidden(&mut hidden, odd, false));
        assert!(!set_hidden(&mut hidden, "d:/dev/none".into(), false));
    }
}
