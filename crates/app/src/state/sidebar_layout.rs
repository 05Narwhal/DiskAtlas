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

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The saved order of the sections and the list of what the user hid.
pub const SECTIONS_KEY: &str = "sidebar.sections";
pub const HIDDEN_KEY: &str = "sidebar.hidden";
/// The user's own sections, the names given to built-in ones, the closed ones and the rows moved
/// into another section.
pub const USER_KEY: &str = "sidebar.user";
pub const TITLES_KEY: &str = "sidebar.titles";
pub const COLLAPSED_KEY: &str = "sidebar.collapsed";
pub const MOVED_KEY: &str = "sidebar.moved";
/// How many folders "Recent folders" lists.
pub const RECENT_COUNT_KEY: &str = "sidebar.recent_count";

/// One block of the sidebar, in the sense of one heading with its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    Disks,
    DiskImages,
    ThisComputer,
    Pinned,
    Recent,
    Cloud,
    Labels,
    Extras,
    Nearby,
    /// A section the user made, by its number.
    User(u16),
}

impl Section {
    /// The built-in sections, in the order of a sidebar nobody customized.
    pub const ALL: [Section; 9] = [
        Section::Disks,
        Section::DiskImages,
        Section::ThisComputer,
        Section::Pinned,
        Section::Recent,
        Section::Cloud,
        Section::Labels,
        Section::Extras,
        Section::Nearby,
    ];

    pub fn key(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Disks => "disks",
            Self::DiskImages => "images",
            Self::ThisComputer => "computer",
            Self::Pinned => "pinned",
            Self::Recent => "recents",
            Self::Cloud => "cloud",
            Self::Labels => "labels",
            Self::Extras => "more",
            Self::Nearby => "nearby",
            Self::User(id) => return Cow::Owned(format!("u{id}")),
        })
    }

    /// The name of a built-in section; a section the user made has the one they gave it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Disks => "Disks",
            Self::DiskImages => "Disk images",
            Self::ThisComputer => "This computer",
            Self::Pinned => "Pinned",
            Self::Recent => "Recent folders",
            Self::Cloud => "Cloud and apps",
            Self::Labels => "Labels",
            Self::Extras => "More places",
            Self::Nearby => "Nearby",
            Self::User(_) => "New section",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        if let Some(number) = key.strip_prefix('u')
            && let Ok(id) = number.parse::<u16>()
            && (1..=MAX_USER_ID).contains(&id)
        {
            return Some(Self::User(id));
        }
        Self::ALL.into_iter().find(|section| section.key() == key)
    }

    /// The entry of this section in the hidden list.
    pub fn hidden_key(self) -> String {
        format!("s:{}", self.key())
    }

    /// A number that names this section among all of them, for element ids.
    pub fn index(self) -> usize {
        match self {
            Self::User(id) => Self::ALL.len() + usize::from(id),
            _ => Self::ALL
                .iter()
                .position(|section| *section == self)
                .unwrap_or(0),
        }
    }
}

/// The highest number a user section has.
const MAX_USER_ID: u16 = 999;
/// The most sections the user can make.
pub const MAX_USER_SECTIONS: usize = 16;
/// The longest name of a section, in characters.
pub const MAX_TITLE: usize = 40;
/// The most rows the user can move out of their home sections.
pub const MAX_MOVES: usize = 256;

/// A section the user made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserSection {
    pub id: u16,
    pub name: String,
}

/// A name as a section can carry it: one line, trimmed, at most [`MAX_TITLE`] characters.
pub fn clean_title(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    name.trim()
        .chars()
        .take(MAX_TITLE)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The comma-separated entries of a saved line, decoded; over-long ones are dropped.
fn entries(text: Option<&str>) -> impl Iterator<Item = String> + '_ {
    text.unwrap_or_default()
        .split(',')
        .map(|entry| decode(entry.trim()))
        .filter(|entry| entry.len() <= MAX_ENTRY && !entry.contains(['\n', '\r', '\0']))
}

fn join<S: AsRef<str>>(entries: impl Iterator<Item = S>) -> String {
    entries
        .map(|entry| encode(entry.as_ref()))
        .collect::<Vec<_>>()
        .join(",")
}

/// The user's sections (`sidebar.user`, one `number=name` each).
pub fn parse_user(text: Option<&str>) -> Vec<UserSection> {
    let mut sections: Vec<UserSection> = Vec::new();
    for entry in entries(text) {
        let Some((id, name)) = entry.split_once('=') else {
            continue;
        };
        let Ok(id) = id.parse::<u16>() else { continue };
        let name = clean_title(name);
        if (1..=MAX_USER_ID).contains(&id)
            && !name.is_empty()
            && !sections.iter().any(|section| section.id == id)
            && sections.len() < MAX_USER_SECTIONS
        {
            sections.push(UserSection { id, name });
        }
    }
    sections
}

pub fn serialize_user(sections: &[UserSection]) -> String {
    join(
        sections
            .iter()
            .map(|section| format!("{}={}", section.id, section.name)),
    )
}

/// The number the next new section gets; `None` when there is no room for another.
pub fn new_user_id(sections: &[UserSection]) -> Option<u16> {
    if sections.len() >= MAX_USER_SECTIONS {
        return None;
    }
    (1..=MAX_USER_ID).find(|id| !sections.iter().any(|section| section.id == *id))
}

/// The names the user gave built-in sections (`sidebar.titles`, one `key=name` each).
pub fn parse_titles(text: Option<&str>) -> BTreeMap<Section, String> {
    let mut titles = BTreeMap::new();
    for entry in entries(text) {
        let Some((key, name)) = entry.split_once('=') else {
            continue;
        };
        let name = clean_title(name);
        match Section::from_key(key) {
            Some(section) if !matches!(section, Section::User(_)) && !name.is_empty() => {
                titles.insert(section, name);
            }
            _ => {}
        }
    }
    titles
}

pub fn serialize_titles(titles: &BTreeMap<Section, String>) -> String {
    join(
        titles
            .iter()
            .map(|(section, name)| format!("{}={name}", section.key())),
    )
}

/// The sections the user closed (`sidebar.collapsed`, their keys).
pub fn parse_collapsed(text: Option<&str>) -> BTreeSet<Section> {
    entries(text)
        .filter_map(|key| Section::from_key(&key))
        .collect()
}

pub fn serialize_collapsed(collapsed: &BTreeSet<Section>) -> String {
    join(collapsed.iter().map(|section| section.key()))
}

/// A row the user put in another section than its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub to: Section,
    /// What names the row: see [`row_key`].
    pub item: String,
}

/// The moved rows (`sidebar.moved`, one `section|row` each), in the order they are shown. A row
/// can only go to Pinned or to a section the user made (`users`).
pub fn parse_moves(text: Option<&str>, users: &[UserSection]) -> Vec<Move> {
    let mut moves: Vec<Move> = Vec::new();
    for entry in entries(text) {
        let Some((section, item)) = entry.split_once('|') else {
            continue;
        };
        let Some(to) = Section::from_key(section).filter(|to| can_receive(*to, users)) else {
            continue;
        };
        if item.len() >= 3 && moves.len() < MAX_MOVES && !moves.iter().any(|m| m.item == item) {
            moves.push(Move {
                to,
                item: item.to_owned(),
            });
        }
    }
    moves
}

pub fn serialize_moves(moves: &[Move]) -> String {
    join(moves.iter().map(|m| format!("{}|{}", m.to.key(), m.item)))
}

/// Whether rows can be moved into `section`.
pub fn can_receive(section: Section, users: &[UserSection]) -> bool {
    match section {
        Section::Pinned => true,
        Section::User(id) => users.iter().any(|user| user.id == id),
        _ => false,
    }
}

/// Puts `item` in `to`, before the row `before` of that section (last without one), or takes it
/// back home with `to` of `None`. Returns whether anything changed.
pub fn move_item(
    moves: &mut Vec<Move>,
    item: &str,
    to: Option<Section>,
    before: Option<&str>,
) -> bool {
    let old = moves.clone();
    if before == Some(item) {
        return false;
    }
    moves.retain(|m| m.item != item);
    if let Some(to) = to
        && moves.len() < MAX_MOVES
    {
        let at = before
            .and_then(|before| moves.iter().position(|m| m.item == before && m.to == to))
            .unwrap_or(moves.len());
        moves.insert(
            at,
            Move {
                to,
                item: item.to_owned(),
            },
        );
    }
    *moves != old
}

/// The sections in the order `text` saves. A missing line is the default order; built-in sections
/// the line leaves out follow at the end (Recent folders after Pinned), then the user's sections.
/// A user section without a definition is dropped.
pub fn parse_order(text: Option<&str>, users: &[UserSection]) -> Vec<Section> {
    let defined = |section: &Section| match section {
        Section::User(id) => users.iter().any(|user| user.id == *id),
        _ => true,
    };
    let mut order: Vec<Section> = Vec::new();
    for key in text.unwrap_or_default().split(',') {
        if let Some(section) = Section::from_key(key.trim()).filter(defined)
            && !order.contains(&section)
        {
            order.push(section);
        }
    }
    for section in Section::ALL {
        if order.contains(&section) {
            continue;
        }
        let after_pinned = (section == Section::Recent)
            .then(|| order.iter().position(|s| *s == Section::Pinned))
            .flatten();
        match after_pinned {
            Some(at) => order.insert(at + 1, section),
            None => order.push(section),
        }
    }
    for user in users {
        if !order.contains(&Section::User(user.id)) {
            order.push(Section::User(user.id));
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

/// The key of a folder kept as a row of its own (in Pinned or a user section).
pub fn folder_key(path: &str) -> String {
    row_key('f', path)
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
/// pin, `c` for a cloud place, `r` for a recent folder and `f` for a folder moved into a section;
/// `id` is what names it across runs (a device path, a folder).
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
        assert_eq!(parse_order(None, &[]), Section::ALL);
        assert_eq!(serialize_order(&Section::ALL), "");
        let mut order = parse_order(None, &[]);
        assert!(move_section(&mut order, 3, 0));
        assert_eq!(order[0], Section::Pinned);
        assert_eq!(parse_order(Some(&serialize_order(&order)), &[]), order);
    }

    #[test]
    fn hostile_order_text_never_loses_or_repeats_a_section() {
        let order = parse_order(Some("labels, labels ,bogus,,pinned,u7,\u{0}"), &[]);
        assert_eq!(order.len(), Section::ALL.len());
        assert_eq!(&order[..2], &[Section::Labels, Section::Pinned]);
        // The ones the line left out follow in the default order, Recent folders after Pinned.
        assert_eq!(&order[2..4], &[Section::Recent, Section::Disks]);
        let mut seen = std::collections::HashSet::new();
        assert!(order.iter().all(|section| seen.insert(*section)));
    }

    #[test]
    fn moves_stay_inside_the_list() {
        let mut order = parse_order(None, &[]);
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

    #[test]
    fn user_sections_and_titles_keep_only_what_is_sound() {
        let users = parse_user(Some(
            "1=Work,1=Again,0=Zero,1000=Far,x=y,2=  Two%2C too  ,3=,4",
        ));
        assert_eq!(
            users,
            [
                UserSection {
                    id: 1,
                    name: "Work".into()
                },
                UserSection {
                    id: 2,
                    name: "Two, too".into()
                }
            ]
        );
        assert_eq!(parse_user(Some(&serialize_user(&users))), users);
        assert_eq!(new_user_id(&users), Some(3));
        let many = (1..40).map(|n| format!("{n}=s{n}")).collect::<Vec<_>>();
        assert_eq!(parse_user(Some(&many.join(","))).len(), MAX_USER_SECTIONS);
        assert_eq!(new_user_id(&parse_user(Some(&many.join(",")))), None);
        assert_eq!(clean_title(&"x".repeat(500)).len(), MAX_TITLE);
        // A user section with a definition takes its place in the order; one without does not.
        let order = parse_order(Some("u2,u9,disks"), &users);
        assert_eq!(&order[..2], &[Section::User(2), Section::Disks]);
        assert!(order.contains(&Section::User(1)) && !order.contains(&Section::User(9)));
        // Recent folders follow Pinned in a saved line that predates them.
        let old = parse_order(Some("pinned,disks"), &[]);
        assert_eq!(&old[..2], &[Section::Pinned, Section::Recent]);
        let titles = parse_titles(Some("disks=Drives,u1=no,bogus=x,cloud=  "));
        assert_eq!(titles.len(), 1);
        assert_eq!(parse_titles(Some(&serialize_titles(&titles))), titles);
        let closed = parse_collapsed(Some("u1,disks,bogus,u0"));
        assert_eq!(parse_collapsed(Some(&serialize_collapsed(&closed))), closed);
        assert_eq!(closed.len(), 2);
    }

    #[test]
    fn rows_move_only_where_rows_can_go() {
        let users = [UserSection {
            id: 1,
            name: "Work".into(),
        }];
        let odd = folder_key("C:\\a,b|c%");
        let text = format!(
            "u1|p:x,u9|p:y,disks|p:z,pinned|p:x,pinned|c:w,u1|q,{}",
            encode(&format!("u1|{odd}"))
        );
        let mut moves = parse_moves(Some(&text), &users);
        assert_eq!(moves.len(), 3);
        assert_eq!(parse_moves(Some(&serialize_moves(&moves)), &users), moves);
        // Back home, then into a section before another row.
        assert!(move_item(&mut moves, "p:x", None, None));
        assert!(!move_item(&mut moves, "p:x", None, None));
        assert!(move_item(
            &mut moves,
            "h:D",
            Some(Section::User(1)),
            Some(&odd)
        ));
        assert_eq!(moves[1].item, "h:D");
        assert!(!move_item(
            &mut moves,
            "h:D",
            Some(Section::User(1)),
            Some("h:D")
        ));
        let flood = (0..2000)
            .map(|n| format!("pinned|p:{n}"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(parse_moves(Some(&flood), &users).len(), MAX_MOVES);
    }
}
