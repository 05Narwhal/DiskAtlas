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

//! The arithmetic of dragging a tab (y1 item 14): which slot the pointer is over, when a drag has
//! left the strip far enough to be a tear-off, and where another window's tab strip is.
//!
//! All plain numbers (logical pixels), so the rules are testable without a window.

/// How far the pointer must move after the press before the press is a drag and not a click.
pub const DRAG_START: f32 = 4.0;

/// How far above or below the strip the pointer must be for the drag to be a tear-off, well past
/// the wobble of a reorder.
pub const TEAR_DISTANCE: f32 = 40.0;

/// The left edge of each tab laid out left to right with `gap` between them, starting at 0.
pub fn lefts(widths: &[f32], gap: f32) -> Vec<f32> {
    let mut at = 0.0;
    widths
        .iter()
        .map(|width| {
            let left = at;
            at += width + gap;
            left
        })
        .collect()
}

/// The slot the tab `dragged` belongs in when its left edge is at `left` (strip coordinates):
/// the number of other tabs whose middle is left of the dragged tab's middle. `widths` are all the
/// tabs in their current order, the dragged one included.
pub fn slot_for(widths: &[f32], gap: f32, dragged: usize, left: f32) -> usize {
    let Some(width) = widths.get(dragged) else {
        return dragged;
    };
    let middle = left + width / 2.0;
    lefts(widths, gap)
        .iter()
        .zip(widths)
        .enumerate()
        .filter(|(at, (left, width))| *at != dragged && *left + **width / 2.0 < middle)
        .count()
}

/// Whether a pointer at `y` is a tear-off for a strip spanning `top..bottom` (same coordinates).
pub fn torn(y: f32, top: f32, bottom: f32) -> bool {
    y < top - TEAR_DISTANCE || y > bottom + TEAR_DISTANCE
}

/// Whether the screen point `(x, y)` is on the tab strip of a window whose bounds are
/// `origin` and `size` (screen coordinates) and whose strip is `bar` high.
pub fn on_strip(point: (f32, f32), origin: (f32, f32), size: (f32, f32), bar: f32) -> bool {
    point.0 >= origin.0
        && point.0 < origin.0 + size.0
        && point.1 >= origin.1
        && point.1 < origin.1 + bar.min(size.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slot_follows_the_middle_of_the_dragged_tab() {
        let widths = [100.0, 100.0, 100.0];
        // Tab 0 dragged: its middle passes the middle of tab 1 (at 154) once its left edge
        // passes 104, and that of tab 2 (at 258) once it passes 208.
        assert_eq!(slot_for(&widths, 4.0, 0, 0.0), 0);
        assert_eq!(slot_for(&widths, 4.0, 0, 103.0), 0);
        assert_eq!(slot_for(&widths, 4.0, 0, 105.0), 1);
        assert_eq!(slot_for(&widths, 4.0, 0, 400.0), 2);
        // Dragged far left of the strip: slot 0.
        assert_eq!(slot_for(&widths, 4.0, 2, -500.0), 0);
        // A tab that is not there leaves its index alone.
        assert_eq!(slot_for(&widths, 4.0, 7, 0.0), 7);
    }

    #[test]
    fn a_drag_is_a_tear_off_only_well_outside_the_strip() {
        assert!(!torn(20.0, 0.0, 40.0));
        assert!(!torn(-39.0, 0.0, 40.0));
        assert!(torn(-41.0, 0.0, 40.0));
        assert!(!torn(79.0, 0.0, 40.0));
        assert!(torn(81.0, 0.0, 40.0));
    }

    #[test]
    fn a_strip_is_the_top_band_of_its_window() {
        let (origin, size) = ((100.0, 50.0), (800.0, 600.0));
        assert!(on_strip((120.0, 60.0), origin, size, 40.0));
        assert!(!on_strip((120.0, 95.0), origin, size, 40.0));
        assert!(!on_strip((99.0, 60.0), origin, size, 40.0));
        assert!(!on_strip((900.0, 60.0), origin, size, 40.0));
    }
}
