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

//! What the command bar holds and in which order (`x2-look-reach-preview.md` 2.6): the list the
//! user edits in place, as pure functions so it is tested without a window.
//!
//! The list is saved as one line, `toolbar.items`: keys separated by commas, `|` for a divider
//! and `~` for a flexible space. The line is hostile text like any settings value: unknown keys
//! and repeated commands are dropped and the length is capped, so a hand-edited file can make
//! the bar short or odd but never break it.

use crate::components::command_bar::Cmd;

/// One thing on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Cmd(Cmd),
    /// A thin line between groups.
    Divider,
    /// Empty room that pushes what follows to the right.
    Space,
}

/// What a drag from the palette or from the bar itself carries. Both are plain data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragBarItem {
    pub index: usize,
    pub item: Item,
}

/// A tile dragged out of the palette sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragTile {
    pub item: Item,
}

/// The most things a bar holds. Nobody needs more; it bounds a hostile line.
pub const MAX_ITEMS: usize = 48;

/// The words beside the icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Labels {
    /// Today's look: a word only on the buttons that open a menu, and Preview.
    #[default]
    Menus,
    /// A word beside every icon.
    Text,
    /// Icons only.
    Icon,
}

impl Labels {
    pub const ALL: [Labels; 3] = [Labels::Menus, Labels::Text, Labels::Icon];

    pub fn key(self) -> &'static str {
        match self {
            Self::Menus => "menus",
            Self::Text => "text",
            Self::Icon => "icon",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Menus => "Default",
            Self::Text => "Icon and text",
            Self::Icon => "Icon only",
        }
    }

    /// Reads the saved text; anything else is the default.
    pub fn parse(text: Option<&str>) -> Self {
        Self::ALL
            .into_iter()
            .find(|labels| Some(labels.key()) == text.map(str::trim))
            .unwrap_or_default()
    }
}

impl Item {
    pub fn key(self) -> &'static str {
        match self {
            Self::Divider => "|",
            Self::Space => "~",
            Self::Cmd(cmd) => cmd.key(),
        }
    }

    /// The item a saved key names. A command that is not for the palette is refused.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "|" => Some(Self::Divider),
            "~" => Some(Self::Space),
            other => Cmd::from_key(other)
                .filter(|cmd| cmd.customizable())
                .map(Self::Cmd),
        }
    }

    /// The name under a palette tile.
    pub fn short_name(self) -> &'static str {
        match self {
            Self::Cmd(cmd) => cmd.short_name(),
            other => other.name(),
        }
    }

    /// The name in a tooltip.
    pub fn name(self) -> &'static str {
        match self {
            Self::Divider => "Divider",
            Self::Space => "Flexible space",
            Self::Cmd(cmd) => cmd.name(),
        }
    }
}

/// The bar a user who never customized sees: today's buttons, then Preview at the right.
pub fn default_items() -> Vec<Item> {
    let mut items: Vec<Item> = [
        Cmd::New,
        Cmd::Cut,
        Cmd::Copy,
        Cmd::Paste,
        Cmd::Rename,
        Cmd::Share,
        Cmd::Delete,
    ]
    .into_iter()
    .map(Item::Cmd)
    .collect();
    items.push(Item::Divider);
    items.push(Item::Cmd(Cmd::Sort));
    items.push(Item::Cmd(Cmd::View));
    items.push(Item::Divider);
    items.push(Item::Space);
    items.push(Item::Cmd(Cmd::Preview));
    items
}

/// The list `text` saves, or the default when there is none. `-` is an empty bar.
pub fn parse(text: Option<&str>) -> Vec<Item> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return default_items();
    };
    let mut items: Vec<Item> = Vec::new();
    for key in text.split(',') {
        let Some(item) = Item::from_key(key.trim()) else {
            continue;
        };
        // A command is on the bar once.
        if matches!(item, Item::Cmd(_)) && items.contains(&item) {
            continue;
        }
        if items.len() == MAX_ITEMS {
            break;
        }
        items.push(item);
    }
    items
}

/// The text to save for `items`.
pub fn serialize(items: &[Item]) -> String {
    if items.is_empty() {
        return "-".to_owned();
    }
    items
        .iter()
        .map(|item| item.key())
        .collect::<Vec<_>>()
        .join(",")
}

/// Puts `item` before position `at` (past the end is the end). A command already on the bar
/// moves there instead of appearing twice. Returns whether the list changed.
pub fn insert(items: &mut Vec<Item>, at: usize, item: Item) -> bool {
    let before = items.clone();
    let mut at = at.min(items.len());
    if matches!(item, Item::Cmd(_))
        && let Some(old) = items.iter().position(|other| *other == item)
    {
        items.remove(old);
        if old < at {
            at -= 1;
        }
    }
    if items.len() >= MAX_ITEMS {
        *items = before;
        return false;
    }
    items.insert(at, item);
    *items != before
}

/// Moves the item at `from` so that it sits before the item that is at `to` now (the end for a
/// position past the end). Returns whether the list changed.
pub fn move_to(items: &mut Vec<Item>, from: usize, to: usize) -> bool {
    if from >= items.len() {
        return false;
    }
    let item = items.remove(from);
    let to = if to > from { to - 1 } else { to };
    let to = to.min(items.len());
    items.insert(to, item);
    to != from
}

/// Takes the item at `index` off the bar.
pub fn remove(items: &mut Vec<Item>, index: usize) -> bool {
    if index >= items.len() {
        return false;
    }
    items.remove(index);
    true
}

/// Every tile the palette offers, in its order: the commands, then the two spacers.
pub fn palette() -> Vec<Item> {
    Cmd::PALETTE
        .iter()
        .copied()
        .map(Item::Cmd)
        .chain([Item::Divider, Item::Space])
        .collect()
}

/// A tile is dimmed when it is a command that already sits on the bar.
pub fn in_use(items: &[Item], tile: Item) -> bool {
    matches!(tile, Item::Cmd(_)) && items.contains(&tile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_saved_line_is_the_default_and_the_default_round_trips() {
        assert_eq!(parse(None), default_items());
        assert_eq!(parse(Some("  ")), default_items());
        let text = serialize(&default_items());
        assert_eq!(parse(Some(&text)), default_items());
    }

    #[test]
    fn hostile_text_drops_what_it_cannot_use() {
        // Unknown keys, a repeated command, a command that is not for the palette, junk.
        let items = parse(Some("copy, nonsense ,copy,wallpaper,,|,|,\u{0}\u{7f},~"));
        assert_eq!(
            items,
            vec![
                Item::Cmd(Cmd::Copy),
                Item::Divider,
                Item::Divider,
                Item::Space
            ]
        );
        // A line far past the cap is cut, not refused.
        let long = vec!["|"; 10_000].join(",");
        assert_eq!(parse(Some(&long)).len(), MAX_ITEMS);
        // An empty bar is a real choice and survives a save.
        assert_eq!(serialize(&[]), "-");
        assert!(parse(Some("-")).is_empty());
    }

    #[test]
    fn a_command_is_never_twice_and_moves_when_dropped_again() {
        let mut items = vec![Item::Cmd(Cmd::New), Item::Divider, Item::Cmd(Cmd::Cut)];
        // Dropping Cut before New moves it.
        assert!(insert(&mut items, 0, Item::Cmd(Cmd::Cut)));
        assert_eq!(
            items,
            vec![Item::Cmd(Cmd::Cut), Item::Cmd(Cmd::New), Item::Divider]
        );
        // Dropping it where it already is changes nothing.
        assert!(!insert(&mut items, 0, Item::Cmd(Cmd::Cut)));
        // A divider may be added any number of times; a far position is the end.
        assert!(insert(&mut items, 99, Item::Divider));
        assert_eq!(items.last(), Some(&Item::Divider));
    }

    #[test]
    fn moving_and_removing_stay_inside_the_list() {
        let mut items = vec![
            Item::Cmd(Cmd::New),
            Item::Cmd(Cmd::Cut),
            Item::Cmd(Cmd::Copy),
        ];
        // "Before Copy" for the first item puts it just ahead of Copy.
        assert!(move_to(&mut items, 0, 2));
        assert_eq!(items[1], Item::Cmd(Cmd::New));
        // Dropping on its own place or just after it is no change.
        assert!(!move_to(&mut items, 1, 1));
        assert!(!move_to(&mut items, 1, 2));
        // To the very end, and a stale index from a list that changed meanwhile.
        assert!(move_to(&mut items, 0, 99));
        assert_eq!(items[2], Item::Cmd(Cmd::Cut));
        assert!(!move_to(&mut items, 7, 0));
        assert!(!remove(&mut items, 7));
        assert!(remove(&mut items, 0));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn the_palette_offers_each_command_once_and_leaves_out_the_context_ones() {
        let tiles = palette();
        let mut seen = std::collections::HashSet::new();
        for tile in &tiles {
            if let Item::Cmd(cmd) = tile {
                assert!(cmd.customizable(), "{cmd:?}");
                assert!(seen.insert(*cmd), "{cmd:?} twice");
                // Every key round-trips, so a saved bar reads back.
                assert_eq!(Cmd::from_key(cmd.key()), Some(*cmd));
            }
        }
        assert!(tiles.contains(&Item::Divider) && tiles.contains(&Item::Space));
        assert!(!tiles.contains(&Item::Cmd(Cmd::SetWallpaper)));
        // The default bar only holds what the palette offers.
        for item in default_items() {
            if let Item::Cmd(cmd) = item {
                assert!(seen.contains(&cmd), "{cmd:?}");
            }
        }
    }

    #[test]
    fn labels_read_back_and_default_when_unknown() {
        for labels in Labels::ALL {
            assert_eq!(Labels::parse(Some(labels.key())), labels);
        }
        assert_eq!(Labels::parse(Some("shouting")), Labels::Menus);
        assert_eq!(Labels::parse(None), Labels::Menus);
    }
}
