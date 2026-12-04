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

//! How the folder shown is presented: as a list, as icons, as the space map (`r1-redesign.md` 3.5), or as

//! The arithmetic of the Columns view (`design/y4-app.md` §11): column widths and resizing, and
//! how far the strip scrolls to keep the active column whole. Pure, so it is tested.

/// The narrowest and widest a column is dragged to, and the width a new one has.
pub const MIN_WIDTH: f32 = 140.0;
pub const MAX_WIDTH: f32 = 520.0;
pub const DEFAULT_WIDTH: f32 = 220.0;
/// The width of the preview column.
pub const PREVIEW_WIDTH: f32 = 320.0;
/// The grab handle on a column's right edge.
pub const HANDLE: f32 = 6.0;

/// The width of each column, by depth (0 is the root's column). A depth never resized has the
/// default.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ColumnWidths(Vec<f32>);

impl ColumnWidths {
    /// The width of the column at `depth`.
    pub fn get(&self, depth: usize) -> f32 {
        self.0.get(depth).copied().unwrap_or(DEFAULT_WIDTH)
    }

    /// Sets the column at `depth` to `width` (kept between the limits). With `all`, every column
    /// takes it (Shift while dragging).
    pub fn set(&mut self, depth: usize, width: f32, all: bool) {
        let width = width.clamp(MIN_WIDTH, MAX_WIDTH);
        if all {
            let count = self.0.len().max(depth + 1);
            self.0 = vec![width; count];
            // Columns deeper than any seen yet take the default, so remember this as the base.
            return;
        }
        if self.0.len() <= depth {
            self.0.resize(depth + 1, DEFAULT_WIDTH);
        }
        self.0[depth] = width;
    }
}

/// The width a drag gives a column: `start` plus how far the pointer moved.
pub fn dragged_width(start: f32, pointer_from: f32, pointer_now: f32) -> f32 {
    (start + pointer_now - pointer_from).clamp(MIN_WIDTH, MAX_WIDTH)
}

/// The scroll offset (how far the content has moved left, `>= 0`) that shows the column spanning
/// `left..right` in content coordinates whole in a view `view` wide, moving as little as
/// possible. A column wider than the view shows its left edge. `max` is the most the strip scrolls.
pub fn keep_whole(offset: f32, view: f32, left: f32, right: f32, max: f32) -> f32 {
    let target = if right - left >= view || left < offset {
        left
    } else if right > offset + view {
        right - view
    } else {
        offset
    };
    target.clamp(0.0, max.max(0.0))
}

/// Whether the Columns view is drawn: the mode is Columns and the window shows a plain folder
/// (search results and the Recycle Bin draw Details; the view menu says so).
pub fn drawn(mode_is_columns: bool, in_results: bool, recycle: bool) -> bool {
    mode_is_columns && !in_results && !recycle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_never_resized_has_the_default_width() {
        let widths = ColumnWidths::default();
        assert_eq!(widths.get(0), DEFAULT_WIDTH);
        assert_eq!(widths.get(40), DEFAULT_WIDTH);
    }

    #[test]
    fn resizing_one_column_leaves_the_others() {
        let mut widths = ColumnWidths::default();
        widths.set(2, 300.0, false);
        assert_eq!(widths.get(2), 300.0);
        assert_eq!(widths.get(1), DEFAULT_WIDTH);
        assert_eq!(widths.get(3), DEFAULT_WIDTH);
    }

    #[test]
    fn widths_stay_between_the_limits() {
        let mut widths = ColumnWidths::default();
        widths.set(0, 10.0, false);
        widths.set(1, 9000.0, false);
        assert_eq!(widths.get(0), MIN_WIDTH);
        assert_eq!(widths.get(1), MAX_WIDTH);
        assert_eq!(dragged_width(200.0, 100.0, 5000.0), MAX_WIDTH);
        assert_eq!(dragged_width(200.0, 100.0, -5000.0), MIN_WIDTH);
    }

    #[test]
    fn shift_resizes_every_column_seen() {
        let mut widths = ColumnWidths::default();
        widths.set(3, 250.0, false);
        widths.set(1, 180.0, true);
        for depth in 0..4 {
            assert_eq!(widths.get(depth), 180.0);
        }
    }

    #[test]
    fn a_column_in_view_does_not_move_the_strip() {
        assert_eq!(keep_whole(100.0, 600.0, 220.0, 440.0, 900.0), 100.0);
    }

    #[test]
    fn a_column_cut_on_the_right_scrolls_just_enough() {
        assert_eq!(keep_whole(0.0, 600.0, 500.0, 720.0, 900.0), 120.0);
    }

    #[test]
    fn a_column_cut_on_the_left_scrolls_back_to_its_edge() {
        assert_eq!(keep_whole(300.0, 600.0, 220.0, 440.0, 900.0), 220.0);
    }

    #[test]
    fn a_column_wider_than_the_view_shows_its_left_edge_and_the_offset_stays_in_range() {
        assert_eq!(keep_whole(0.0, 200.0, 100.0, 520.0, 900.0), 100.0);
        assert_eq!(keep_whole(0.0, 600.0, 500.0, 720.0, 50.0), 50.0);
    }

    #[test]
    fn search_results_and_the_recycle_bin_fall_back_to_details() {
        assert!(drawn(true, false, false));
        assert!(!drawn(true, true, false));
        assert!(!drawn(true, false, true));
        assert!(!drawn(false, false, false));
    }
}
