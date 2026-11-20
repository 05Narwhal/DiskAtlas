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

//! A drag that moves the others out of the way (`x3-polish-speed-formats.md` 2.3).
//!
//! While a row or block of a list is dragged, its own place closes and a gap of its height opens
//! where it would land; the rows in between slide with the motion tokens. Where the gap goes is
//! decided from the list as it was before the drag (`Item` rectangles measured then), never from
//! the moving layout, so the gap cannot chase the pointer.

use std::time::Instant;

use gpui::{AnyElement, Pixels, div, prelude::*, px};

use crate::theme::Colors;
use crate::theme::motion::Disclosure;
use crate::theme::scale::radius;

/// Where each item of each list was as last laid out: top and height in the window.
pub type Measured = std::collections::HashMap<(Kind, usize), (f32, f32)>;

/// The slot after the last item.
pub const END: usize = usize::MAX;

/// Which list a drag belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Section,
    Pin,
}

/// One item of the list as laid out before the drag: its index in the saved list and where it
/// was in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    pub index: usize,
    pub top: f32,
    pub height: f32,
}

/// The slot (the index of the item the dragged one goes before, or [`END`]) for a pointer at
/// `y`, given the items in top-to-bottom order. A slot next to `from` means "stays".
pub fn slot_at(items: &[Item], from: usize, y: f32) -> usize {
    let slot = items
        .iter()
        .find(|item| item.index != from && y < item.top + item.height / 2.0)
        .map_or(END, |item| item.index);
    let after_from = items
        .iter()
        .map(|item| item.index)
        .find(|index| *index > from)
        .unwrap_or(END);
    if slot == after_from { from } else { slot }
}

/// The index the dragged item ends at when it is put before `slot` (what `Vec::insert` wants
/// after the removal).
pub fn final_index(from: usize, slot: usize, len: usize) -> usize {
    let to = if slot > from {
        slot.saturating_sub(1)
    } else {
        slot
    };
    to.min(len.saturating_sub(1))
}

/// A drag in progress.
pub struct Reflow {
    pub kind: Kind,
    pub from: usize,
    pub slot: usize,
    items: Vec<Item>,
    height: Pixels,
    source: Disclosure,
    gaps: Vec<(usize, Disclosure)>,
    reduced: bool,
}

impl Reflow {
    /// Starts dragging the item `from` of `items`; `None` when it was not measured.
    pub fn begin(
        kind: Kind,
        from: usize,
        mut items: Vec<Item>,
        now: Instant,
        reduced: bool,
    ) -> Option<Self> {
        items.sort_by(|a, b| a.top.total_cmp(&b.top));
        let height = items.iter().find(|item| item.index == from)?.height;
        Some(Self {
            kind,
            from,
            slot: from,
            items,
            height: px(height),
            source: Disclosure::new(false, now, reduced),
            gaps: vec![(from, Disclosure::new(true, now, reduced))],
            reduced,
        })
    }

    /// The pointer is at `y`. Returns whether the gap moved.
    pub fn point(&mut self, y: f32, now: Instant) -> bool {
        let slot = slot_at(&self.items, self.from, y);
        if slot == self.slot {
            return false;
        }
        self.gaps.retain(|(_, motion)| motion.at(now).is_some());
        self.gaps
            .push((self.slot, Disclosure::new(false, now, self.reduced)));
        self.gaps
            .push((slot, Disclosure::new(true, now, self.reduced)));
        self.slot = slot;
        true
    }

    /// Whether anything is still moving at `now`.
    pub fn animating(&self, now: Instant) -> bool {
        self.source.at(now).is_some()
            || self.gaps.iter().any(|(_, motion)| motion.at(now).is_some())
    }

    /// The share of its height and the opacity the gap at `slot` has at `now`.
    fn gap_frame(&self, slot: usize, now: Instant) -> (f32, f32) {
        // The newest movement of a slot is the last one.
        match self.gaps.iter().rev().find(|(s, _)| *s == slot) {
            Some((_, motion)) => match motion.at(now) {
                Some(reveal) => (reveal.extent, reveal.opacity),
                None if motion.opening => (1.0, 1.0),
                None => (0.0, 0.0),
            },
            None => (0.0, 0.0),
        }
    }

    /// The gap before the item at `slot` (or at the end, for [`END`]); nothing while closed.
    pub fn gap(&self, slot: usize, colors: &Colors, now: Instant) -> Option<AnyElement> {
        let (extent, opacity) = self.gap_frame(slot, now);
        if extent <= 0.0 || opacity <= 0.0 {
            return None;
        }
        Some(
            div()
                .flex_none()
                .h(self.height * extent)
                .px(px(4.))
                .py(px(1.))
                .overflow_hidden()
                .opacity(opacity)
                .child(
                    div()
                        .size_full()
                        .rounded(radius::row())
                        .bg(colors.field)
                        .border_1()
                        .border_color(colors.line),
                )
                .into_any_element(),
        )
    }

    /// The dragged item itself: its place closes as the drag starts.
    pub fn source(&self, element: AnyElement, now: Instant) -> AnyElement {
        let (extent, opacity) = match self.source.at(now) {
            Some(reveal) => (reveal.extent, reveal.opacity),
            None => (0.0, 0.0),
        };
        div()
            .flex_none()
            .overflow_hidden()
            .h(self.height * extent)
            .opacity(opacity)
            .child(div().flex_none().child(element))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item> {
        (0..4)
            .map(|index| Item {
                index,
                top: index as f32 * 20.0,
                height: 20.0,
            })
            .collect()
    }

    #[test]
    fn the_gap_follows_the_pointer_over_the_original_layout() {
        let list = items();
        // Dragging item 1: over its own place or just below it nothing moves.
        assert_eq!(slot_at(&list, 1, 25.0), 1);
        assert_eq!(slot_at(&list, 1, 45.0), 1);
        // Above the middle of item 0 it goes first; past the middle of item 3 it goes last.
        assert_eq!(slot_at(&list, 1, 5.0), 0);
        assert_eq!(slot_at(&list, 1, 75.0), END);
        // Past the middle of item 2 it goes before item 3.
        assert_eq!(slot_at(&list, 1, 55.0), 3);
        // Dragging the last item below everything leaves it where it is.
        assert_eq!(slot_at(&list, 3, 500.0), 3);
    }

    #[test]
    fn the_end_index_matches_a_remove_then_insert() {
        assert_eq!(final_index(1, 0, 4), 0);
        assert_eq!(final_index(1, 3, 4), 2);
        assert_eq!(final_index(1, END, 4), 3);
        assert_eq!(final_index(2, 2, 4), 2);
        assert_eq!(final_index(0, END, 0), 0);
    }

    #[test]
    fn skipped_items_do_not_confuse_the_slot() {
        // Items 1 and 2 are hidden: dragging 0 below item 3's middle puts it at the end.
        let list = vec![
            Item {
                index: 0,
                top: 0.0,
                height: 20.0,
            },
            Item {
                index: 3,
                top: 20.0,
                height: 20.0,
            },
        ];
        assert_eq!(slot_at(&list, 0, 35.0), END);
        assert_eq!(slot_at(&list, 0, 25.0), 0);
    }
}
