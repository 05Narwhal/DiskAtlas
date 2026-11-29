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

//! Gather and spread (Y2 item 28): on grab the selected items' icons fly from their rows into
//! one stack at the pointer; on release they fly back, or into the drop. Pure maths and the
//! little state the ghost and the explorer share; the drawing is `components::drag_ghost` and
//! the explorer's overlay.
//!
//! Positions are in window pixels (logical). Nothing here touches the disk.

use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::state::icon_grid;
use crate::theme::{Glyph, motion};

/// Most icons that fly; a bigger selection only counts in the badge. The last one starts
/// `MAX_FLYERS * DRAG_STAGGER` (120 ms) after the first.
pub const MAX_FLYERS: usize = 8;
/// Cards of the settled stack that are visible (the front one included).
pub const MAX_STACK: usize = 5;
/// How far each card behind the front one is shifted, right and down.
pub const STACK_STEP: f32 = 4.;

/// One icon in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flyer {
    /// Where its icon sits in the window when the drag starts (its row or tile).
    pub from: (f32, f32),
    pub glyph: Glyph,
}

/// The gather of one drag, held by its ghost.
#[derive(Debug, Clone)]
pub struct Flight {
    pub start: Instant,
    pub window: gpui::WindowId,
    /// Pointer minus the grabbed element's origin (GPUI paints the ghost at the pointer minus it).
    pub cursor_offset: (f32, f32),
    /// The grabbed item first, then the selected rows near it.
    pub flyers: Vec<Flyer>,
    /// [`drops`] at the grab: a later value means a drop target took the release.
    pub drops: u64,
}

/// How much the debug variable `DISK_ATLAS_DRAG_SLOW` stretches the two flights (for a
/// screenshot of the middle of one); 1 when unset.
fn slow() -> f32 {
    static SLOW: OnceLock<f32> = OnceLock::new();
    *SLOW.get_or_init(|| {
        std::env::var("DISK_ATLAS_DRAG_SLOW")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|factor| factor.is_finite() && *factor >= 1.)
            .unwrap_or(1.)
    })
}

/// Progress, eased, of the icon at `index` after `elapsed`: 0 before its start, 1 once settled.
/// Reduced motion: settled at once.
pub fn progress(elapsed: Duration, index: usize, reduced: bool) -> f32 {
    if reduced {
        return 1.;
    }
    let factor = slow();
    let delay = motion::DRAG_STAGGER.as_secs_f32() * index as f32 * factor;
    let length = motion::DRAG_GATHER.duration.as_secs_f32() * factor;
    let t = (elapsed.as_secs_f32() - delay) / length;
    motion::DRAG_GATHER.easing.apply(t)
}

/// Whether all `count` icons have settled after `elapsed`.
pub fn finished(elapsed: Duration, count: usize, reduced: bool) -> bool {
    reduced || count == 0 || progress(elapsed, count - 1, false) >= 1.
}

/// The `cap` items that fly: `grabbed` first, then the selected positions of `visible` nearest
/// to it (lower first on a tie). O(visible), never O(selection).
pub fn pick(
    grabbed: usize,
    visible: Range<usize>,
    is_selected: impl Fn(usize) -> bool,
    cap: usize,
) -> Vec<usize> {
    let mut near: Vec<usize> = visible
        .filter(|&position| position != grabbed && is_selected(position))
        .collect();
    near.sort_by_key(|&position| (position.abs_diff(grabbed), position));
    near.truncate(cap.saturating_sub(1));
    let mut out = Vec::with_capacity(near.len() + 1);
    out.push(grabbed);
    out.extend(near);
    out.truncate(cap.max(1));
    out
}

/// Where list row `position` sits relative to row `grabbed` (same column, `row_height` apart).
pub fn list_delta(position: usize, grabbed: usize, row_height: f32) -> (f32, f32) {
    (0., (position as f32 - grabbed as f32) * row_height)
}

/// Where tile `position` sits relative to tile `grabbed` in a grid of `columns` tiles of side
/// `tile`.
pub fn tile_delta(position: usize, grabbed: usize, columns: usize, tile: f32) -> (f32, f32) {
    let columns = columns.max(1);
    let (col, row) = ((position % columns) as f32, (position / columns) as f32);
    let (gcol, grow) = ((grabbed % columns) as f32, (grabbed / columns) as f32);
    (
        (col - gcol) * (tile + icon_grid::GAP),
        (row - grow) * icon_grid::row_height(tile),
    )
}

/// Cards drawn for `total` dragged items: one per item up to [`MAX_STACK`].
pub fn stack_depth(total: usize) -> usize {
    total.clamp(1, MAX_STACK)
}

/// A drop target took a drop. Counted so that the release of a drag can tell a drop from a
/// cancel (the targets are many; each calls [`note_drop`]).
static DROPS: AtomicU64 = AtomicU64::new(0);
/// The drag was handed to the OS (it left the window): no flight at its release.
static HANDED: AtomicBool = AtomicBool::new(false);

pub fn note_drop() {
    DROPS.fetch_add(1, Ordering::Relaxed);
}

pub fn drops() -> u64 {
    DROPS.load(Ordering::Relaxed)
}

pub fn hand_over() {
    HANDED.store(true, Ordering::Relaxed);
}

/// Whether the drag now ending went to the OS; clears the mark.
pub fn take_handed() -> bool {
    HANDED.swap(false, Ordering::Relaxed)
}

/// Forgets a handover mark left by an earlier drag, at the start of the next.
pub fn clear_handed() {
    HANDED.store(false, Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpreadKind {
    /// Released on a drop target: the stack shrinks into the pointer and fades.
    Drop,
    /// Released with no taker: each icon flies back to its row.
    Cancel,
}

/// One icon leaving the stack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpreadIcon {
    pub glyph: Glyph,
    pub from: (f32, f32),
    pub to: (f32, f32),
}

/// The release flight, set when a drag ends in a window and cleared when it has played.
#[derive(Debug, Clone)]
pub struct Spread {
    pub start: Instant,
    pub window: gpui::WindowId,
    pub kind: SpreadKind,
    pub icons: Vec<SpreadIcon>,
    /// The card that fades out under the icons.
    pub name: gpui::SharedString,
    pub count: usize,
    /// The pointer at the release, window pixels.
    pub pointer: (f32, f32),
}

impl gpui::Global for Spread {}

/// How an icon of a spread is drawn at eased progress `t`: its opacity and its scale.
pub fn spread_look(kind: SpreadKind, t: f32) -> (f32, f32) {
    match kind {
        SpreadKind::Drop => (1. - t, 1. - 0.4 * t),
        // Flies at full strength, then melts into its row over the last third.
        SpreadKind::Cancel => (((1. - t) / 0.35).clamp(0., 1.), 1.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_selected_rows_fly_and_the_grabbed_one_leads() {
        let selected = |p: usize| matches!(p, 2 | 3 | 5 | 9 | 10 | 20);
        assert_eq!(pick(5, 0..12, selected, 4), vec![5, 3, 2, 9]);
        // Off screen (20) never flies, a lone item flies alone, a cap of 0 still yields the grab.
        assert_eq!(pick(5, 4..6, selected, 8), vec![5]);
        assert_eq!(pick(5, 0..12, selected, 0), vec![5]);
        assert_eq!(pick(5, 0..0, selected, 8), vec![5]);
    }

    #[test]
    fn rows_and_tiles_sit_where_the_layout_puts_them() {
        assert_eq!(list_delta(7, 5, 24.), (0., 48.));
        assert_eq!(list_delta(4, 5, 24.), (0., -24.));
        // Grid of 3 columns: position 4 is column 1 of row 1, 3 is column 0 of row 1.
        let (dx, dy) = tile_delta(4, 0, 3, 96.);
        assert_eq!(dx, 96. + icon_grid::GAP);
        assert_eq!(dy, icon_grid::row_height(96.));
        assert_eq!(tile_delta(3, 4, 3, 96.).0, -(96. + icon_grid::GAP));
        assert_eq!(tile_delta(3, 4, 0, 96.).0, 0., "zero columns act as one");
    }

    #[test]
    fn every_icon_starts_staggered_and_settles_at_one() {
        let ms = Duration::from_millis;
        assert_eq!(progress(ms(0), 0, false), 0.);
        assert!(progress(ms(90), 0, false) > 0.5, "ease-out is front loaded");
        // The third icon waits 30 ms.
        assert_eq!(progress(ms(30), 2, false), 0.);
        assert!(progress(ms(60), 2, false) > 0.);
        assert_eq!(progress(ms(180), 0, false), 1.);
        assert!(progress(ms(180), 7, false) < 1.);
        assert_eq!(progress(ms(180 + 7 * 15), 7, false), 1.);
        assert_eq!(
            progress(ms(0), 3, true),
            1.,
            "reduced motion settles at once"
        );
    }

    #[test]
    fn a_flight_is_finished_when_its_last_icon_is() {
        let ms = Duration::from_millis;
        assert!(!finished(ms(100), 3, false));
        assert!(finished(ms(180 + 2 * 15), 3, false));
        assert!(finished(ms(0), 3, true));
        assert!(finished(ms(0), 0, false));
    }

    #[test]
    fn the_stack_never_shows_more_than_five_cards() {
        assert_eq!(stack_depth(0), 1);
        assert_eq!(stack_depth(3), 3);
        assert_eq!(stack_depth(400), MAX_STACK);
    }

    #[test]
    fn a_dropped_icon_vanishes_and_a_returning_one_lands_whole() {
        assert_eq!(spread_look(SpreadKind::Drop, 0.), (1., 1.));
        assert_eq!(spread_look(SpreadKind::Drop, 1.).0, 0.);
        assert_eq!(spread_look(SpreadKind::Cancel, 0.5).0, 1.);
        assert_eq!(spread_look(SpreadKind::Cancel, 1.).0, 0.);
    }

    #[test]
    fn drops_are_counted_and_a_handover_is_taken_once() {
        let before = drops();
        note_drop();
        assert!(drops() > before);
        hand_over();
        assert!(take_handed());
        assert!(!take_handed());
    }
}
