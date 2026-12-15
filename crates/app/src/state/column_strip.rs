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

//! The arithmetic of the Columns view (`design/y4-app.md` §11): column widths and resizing, and
//! how far the strip scrolls to keep the active column whole. Pure, so it is tested.

/// The narrowest and widest a column is dragged to, and the width a new one has.
pub const MIN_WIDTH: f32 = 140.0;
pub const MAX_WIDTH: f32 = 520.0;
pub const DEFAULT_WIDTH: f32 = 220.0;
/// The preview column: Finder's proportions. It has a width of its own, dragged by its left edge.
pub const PREVIEW_MIN: f32 = 240.0;
pub const PREVIEW_MAX: f32 = 420.0;
pub const PREVIEW_DEFAULT: f32 = 280.0;
/// The grab handle on a column's edge.
pub const HANDLE: f32 = 8.0;

/// The width of each column, by depth (0 is the root's column), and of the preview column. A depth
/// never resized has the base width: the default, or what the last resize-all (Alt while dragging)
/// gave, so a folder opened later is as wide as the ones beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnWidths {
    widths: Vec<f32>,
    base: f32,
    preview: f32,
}

impl Default for ColumnWidths {
    fn default() -> Self {
        Self {
            widths: Vec::new(),
            base: DEFAULT_WIDTH,
            preview: PREVIEW_DEFAULT,
        }
    }
}

impl ColumnWidths {
    /// The width of the column at `depth`.
    pub fn get(&self, depth: usize) -> f32 {
        self.widths.get(depth).copied().unwrap_or(self.base)
    }

    /// Sets the column at `depth` to `width` (kept between the limits). With `all`, every column
    /// takes it, those not seen yet too (Alt while dragging).
    pub fn set(&mut self, depth: usize, width: f32, all: bool) {
        let width = clamp_width(width);
        if all {
            let count = self.widths.len().max(depth + 1);
            self.widths = vec![width; count];
            self.base = width;
            return;
        }
        if self.widths.len() <= depth {
            self.widths.resize(depth + 1, self.base);
        }
        self.widths[depth] = width;
    }

    /// The width of the preview column.
    pub fn preview(&self) -> f32 {
        self.preview
    }

    /// Sets the width of the preview column, between its limits.
    pub fn set_preview(&mut self, width: f32) {
        self.preview = clamp_preview(width);
    }
}

fn clamp_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_WIDTH, MAX_WIDTH)
    } else {
        DEFAULT_WIDTH
    }
}

fn clamp_preview(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(PREVIEW_MIN, PREVIEW_MAX)
    } else {
        PREVIEW_DEFAULT
    }
}

/// The width a drag gives a column: `start` plus how far the pointer moved.
pub fn dragged_width(start: f32, pointer_from: f32, pointer_now: f32) -> f32 {
    clamp_width(start + pointer_now - pointer_from)
}

/// The width a drag gives the preview column, whose handle is on its left edge: it grows as the
/// pointer moves left.
pub fn dragged_preview(start: f32, pointer_from: f32, pointer_now: f32) -> f32 {
    clamp_preview(start + pointer_from - pointer_now)
}

/// The width a double click on a handle fits a column to: the widest name plus the row's
/// chrome, between the limits. A column with nothing in it goes back to `empty`.
pub fn fitted_width(widest_text: f32, chrome: f32, empty: f32) -> f32 {
    if widest_text > 0.0 && widest_text.is_finite() {
        clamp_width((widest_text + chrome).ceil())
    } else {
        clamp_width(empty)
    }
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

/// Whether the strip has to be settled again: what it settled for changed (the active folder, what
/// follows it), or the view or the content changed width (a window resized, a column dragged) by
/// more than half a pixel. A change of size is followed at once; a change of place glides.
pub fn settle_kind(
    changed_place: bool,
    before: Option<(f32, f32)>,
    now: (f32, f32),
) -> Option<Settle> {
    if changed_place {
        return Some(Settle::Glide);
    }
    match before {
        Some((view, content)) if (view - now.0).abs() > 0.5 || (content - now.1).abs() > 0.5 => {
            Some(Settle::Snap)
        }
        _ => None,
    }
}

/// How the strip moves to the place [`keep_whole`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
    /// An animated scroll.
    Glide,
    /// At once: the window is being dragged, an animation would lag behind it.
    Snap,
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
        widths.set(2, f32::NAN, false);
        assert_eq!(widths.get(0), MIN_WIDTH);
        assert_eq!(widths.get(1), MAX_WIDTH);
        assert_eq!(widths.get(2), DEFAULT_WIDTH);
        assert_eq!(dragged_width(200.0, 100.0, 5000.0), MAX_WIDTH);
        assert_eq!(dragged_width(200.0, 100.0, -5000.0), MIN_WIDTH);
    }

    #[test]
    fn resize_all_gives_the_columns_not_seen_yet_the_same_width() {
        let mut widths = ColumnWidths::default();
        widths.set(3, 250.0, false);
        widths.set(1, 180.0, true);
        for depth in 0..4 {
            assert_eq!(widths.get(depth), 180.0);
        }
        // A folder opened later is as wide as the others, and a single resize still works.
        assert_eq!(widths.get(9), 180.0);
        widths.set(5, 300.0, false);
        assert_eq!(widths.get(4), 180.0);
        assert_eq!(widths.get(5), 300.0);
    }

    #[test]
    fn the_preview_column_has_its_own_width_between_its_limits() {
        let mut widths = ColumnWidths::default();
        assert_eq!(widths.preview(), PREVIEW_DEFAULT);
        widths.set_preview(5000.0);
        assert_eq!(widths.preview(), PREVIEW_MAX);
        widths.set_preview(10.0);
        assert_eq!(widths.preview(), PREVIEW_MIN);
        widths.set_preview(f32::INFINITY);
        assert_eq!(widths.preview(), PREVIEW_DEFAULT);
        // Resizing the folder columns never touches it.
        widths.set_preview(300.0);
        widths.set(0, 400.0, true);
        assert_eq!(widths.preview(), 300.0);
        // Its handle is on the left edge: moving left widens it.
        assert_eq!(dragged_preview(280.0, 900.0, 860.0), 320.0);
        assert_eq!(dragged_preview(280.0, 900.0, 5000.0), PREVIEW_MIN);
    }

    #[test]
    fn a_double_click_fits_the_widest_name_and_an_empty_column_goes_back() {
        assert_eq!(fitted_width(100.2, 60.0, 220.0), 161.0);
        assert_eq!(fitted_width(1.0, 60.0, 220.0), MIN_WIDTH);
        assert_eq!(fitted_width(9000.0, 60.0, 220.0), MAX_WIDTH);
        assert_eq!(fitted_width(0.0, 60.0, 220.0), 220.0);
        assert_eq!(fitted_width(f32::NAN, 60.0, 220.0), 220.0);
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
    fn shrinking_the_window_scrolls_instead_of_cutting_the_columns() {
        // Four columns and the preview fit a 1200 px view; at 640 the active column and what
        // follows it (880..1160) would be cut, so the strip settles on them at once.
        let (view, content) = (640.0, 1160.0);
        assert_eq!(keep_whole(0.0, view, 880.0, 1160.0, content - view), 520.0);
        assert_eq!(
            settle_kind(false, Some((1200.0, 1160.0)), (view, content)),
            Some(Settle::Snap)
        );
    }

    #[test]
    fn the_strip_settles_when_something_changed_and_not_otherwise() {
        assert_eq!(
            settle_kind(true, Some((640.0, 900.0)), (640.0, 900.0)),
            Some(Settle::Glide)
        );
        assert_eq!(
            settle_kind(false, Some((640.0, 900.0)), (640.2, 900.3)),
            None
        );
        assert_eq!(
            settle_kind(false, Some((640.0, 900.0)), (640.0, 1000.0)),
            Some(Settle::Snap)
        );
        // Nothing measured yet: the first settle is the place's.
        assert_eq!(settle_kind(false, None, (640.0, 900.0)), None);
    }

    #[test]
    fn search_results_and_the_recycle_bin_fall_back_to_details() {
        assert!(drawn(true, false, false));
        assert!(!drawn(true, true, false));
        assert!(!drawn(true, false, true));
        assert!(!drawn(false, false, false));
    }
}
