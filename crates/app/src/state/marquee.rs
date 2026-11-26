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

//! The maths of the marquee, the rubber-band rectangle that selects items (`x9` §3.4, item 19).
//! No GPUI, so it is tested alone.
//!
//! Everything works in **content space**: x from the left edge of the list, y from the top of the
//! first row (so the rectangle keeps its place while the list scrolls under it). Rows have a
//! fixed height and the icon view is a fixed grid, so the items under the rectangle come from
//! arithmetic on the rectangle, never from a walk over the items: 100,000 rows cost the same as
//! ten.

use std::ops::Range;

use super::icon_grid;

/// How far the pointer must travel from the press before the marquee starts, in pixels. A click
/// with a slight wobble stays a click.
pub const THRESHOLD: f32 = 4.0;

/// The band at the top and bottom edge of the list where the marquee scrolls it, in pixels.
pub const EDGE_BAND: f32 = 28.0;

/// The fastest the marquee scrolls the list, in pixels per second.
pub const MAX_SPEED: f32 = 2000.0;

/// Speed gained per pixel the pointer is deeper into the band, or beyond the edge.
const SPEED_PER_PIXEL: f32 = 16.0;

/// A rectangle in content space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    /// The rectangle with corners `a` and `b`, given in either order.
    /// It is at least a pixel each way, so a drag straight across a row still touches the row.
    pub fn spanning(a: (f32, f32), b: (f32, f32)) -> Self {
        let (left, top) = (a.0.min(b.0), a.1.min(b.1));
        Self {
            left,
            top,
            right: a.0.max(b.0).max(left + 1.0),
            bottom: a.1.max(b.1).max(top + 1.0),
        }
    }
}

/// How the items under the rectangle combine with the selection at the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No modifier: only the items under the rectangle are selected.
    Replace,
    /// Ctrl (Cmd on macOS): the items under the rectangle swap their state.
    Toggle,
    /// Shift: the items under the rectangle join the selection.
    Add,
}

impl Mode {
    /// The mode for the modifiers held at the press. Ctrl wins over Shift, as for a click.
    pub fn of(toggle: bool, add: bool) -> Self {
        if toggle {
            Self::Toggle
        } else if add {
            Self::Add
        } else {
            Self::Replace
        }
    }
}

/// True when the pointer has moved far enough from the press to start the marquee.
pub fn started(press: (f32, f32), now: (f32, f32)) -> bool {
    let (dx, dy) = (now.0 - press.0, now.1 - press.1);
    dx * dx + dy * dy > THRESHOLD * THRESHOLD
}

/// The one rule for the Name column of the list: whether `x` lies in the column that starts at
/// `column_left` and is `width` wide. A press there takes the item (drag it, drop on it); a press
/// anywhere else on the row starts the marquee. The drop targets of unit B5 use this too.
pub fn in_name_column(x: f32, column_left: f32, width: f32) -> bool {
    width > 0.0 && x >= column_left && x < column_left + width
}

/// The indices `i` of items laid out from `origin` every `pitch`, each `size` long, that overlap
/// `lo..hi` (touching an edge does not count), below `count`.
fn overlapping(lo: f32, hi: f32, origin: f32, size: f32, pitch: f32, count: usize) -> Range<usize> {
    if !(lo.is_finite() && hi.is_finite() && pitch > 0.0) || hi <= lo {
        return 0..0;
    }
    // Item `i` spans `origin + i * pitch .. origin + i * pitch + size`.
    let first = ((lo - origin - size) / pitch).floor() + 1.0;
    let end = ((hi - origin) / pitch).ceil();
    if end <= 0.0 {
        return 0..0;
    }
    let first = first.max(0.0) as usize;
    let end = (end as usize).min(count);
    first.min(end)..end
}

/// The rows of a list of `count` rows, each `row_height` tall, that the rectangle covers.
pub fn rows_in(rect: &Rect, row_height: f32, count: usize) -> Range<usize> {
    overlapping(rect.top, rect.bottom, 0.0, row_height, row_height, count)
}

/// The grid rows and the columns of the icon view (`len` tiles in `columns`, each `tile` wide)
/// that the rectangle covers: the picture and the label, not the gaps between them. The tiles
/// are the product of the two ranges, see [`tile_positions`].
pub fn tile_span(
    rect: &Rect,
    columns: usize,
    tile: f32,
    len: usize,
) -> (Range<usize>, Range<usize>) {
    let columns = columns.max(1);
    let rows = overlapping(
        rect.top,
        rect.bottom,
        0.0,
        tile + icon_grid::LABEL_HEIGHT,
        icon_grid::row_height(tile),
        icon_grid::row_count(len, columns),
    );
    let across = overlapping(
        rect.left,
        rect.right,
        icon_grid::INSET,
        tile,
        tile + icon_grid::GAP,
        columns,
    );
    (rows, across)
}

/// The positions of the tiles in the grid `rows` by `across` (from [`tile_span`]), in order.
pub fn tile_positions(
    rows: Range<usize>,
    across: Range<usize>,
    columns: usize,
    len: usize,
) -> impl Iterator<Item = usize> {
    let columns = columns.max(1);
    rows.flat_map(move |row| {
        across
            .clone()
            .map(move |column| row.saturating_mul(columns).saturating_add(column))
            .filter(move |&position| position < len)
    })
}

/// The positions of the tiles the rectangle covers.
#[cfg(test)]
fn tiles_in(rect: &Rect, columns: usize, tile: f32, len: usize) -> impl Iterator<Item = usize> {
    let (rows, across) = tile_span(rect, columns, tile, len);
    tile_positions(rows, across, columns, len)
}

/// How fast to scroll while the pointer is at `y` in a list from `top` to `bottom` (window
/// coordinates): pixels per second, negative toward the start, positive toward the end, zero
/// when the pointer is clear of both edge bands. The speed grows with the distance into the band
/// and past the edge, and stops at [`MAX_SPEED`].
pub fn scroll_speed(y: f32, top: f32, bottom: f32) -> f32 {
    if !(y.is_finite() && top.is_finite() && bottom.is_finite()) || bottom <= top {
        return 0.0;
    }
    let band = EDGE_BAND.min((bottom - top) / 2.0);
    let (depth, sign) = if y < top + band {
        (top + band - y, -1.0)
    } else if y > bottom - band {
        (y - (bottom - band), 1.0)
    } else {
        return 0.0;
    };
    sign * (depth * SPEED_PER_PIXEL).min(MAX_SPEED)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RH: f32 = 28.0;

    fn rect(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn the_name_column_is_one_half_open_span() {
        assert!(in_name_column(16.0, 16.0, 200.0));
        assert!(in_name_column(215.9, 16.0, 200.0));
        assert!(!in_name_column(216.0, 16.0, 200.0));
        assert!(!in_name_column(15.9, 16.0, 200.0));
        // A column not measured yet has no span: every press marquees rather than drags.
        assert!(!in_name_column(20.0, 16.0, 0.0));
    }

    #[test]
    fn rows_are_the_ones_the_rectangle_overlaps() {
        // 10 rows; the rectangle from the middle of row 1 to the middle of row 3.
        assert_eq!(rows_in(&rect(0.0, 42.0, 50.0, 98.0), RH, 10), 1..4);
        // Touching a row's edge does not select it.
        assert_eq!(rows_in(&rect(0.0, 28.0, 50.0, 56.0), RH, 10), 1..2);
        // Above the first row and below the last are clipped.
        assert_eq!(rows_in(&rect(0.0, -90.0, 50.0, 30.0), RH, 10), 0..2);
        assert_eq!(rows_in(&rect(0.0, 260.0, 50.0, 900.0), RH, 10), 9..10);
        assert_eq!(rows_in(&rect(0.0, 400.0, 50.0, 900.0), RH, 10), 10..10);
        assert_eq!(rows_in(&rect(0.0, -50.0, 50.0, -10.0), RH, 10), 0..0);
        assert_eq!(rows_in(&rect(0.0, 5.0, 50.0, 5.0), RH, 10), 0..0);
        assert_eq!(rows_in(&rect(0.0, 0.0, 50.0, 50.0), 0.0, 10), 0..0);
        assert_eq!(rows_in(&rect(0.0, 0.0, 50.0, f32::NAN), RH, 10), 0..0);
    }

    #[test]
    fn a_huge_list_costs_arithmetic_only() {
        let rows = rows_in(&rect(0.0, 2_799_000.0, 10.0, 2_799_100.0), RH, 100_000);
        assert_eq!(rows, 99_964..99_968);
    }

    #[test]
    fn tiles_are_the_pictures_not_the_gaps() {
        let tile = icon_grid::TILE_REGULAR;
        let (inset, gap) = (icon_grid::INSET, icon_grid::GAP);
        // 3 columns, 7 tiles. A rectangle inside the gap between tile 0 and tile 1 selects none.
        let in_gap = rect(inset + tile + 2.0, 10.0, inset + tile + gap - 2.0, 20.0);
        assert_eq!(tiles_in(&in_gap, 3, tile, 7).count(), 0);
        // One that crosses it takes both, in row 0 only.
        let across = rect(inset + tile - 4.0, 10.0, inset + tile + gap + 4.0, 20.0);
        assert_eq!(tiles_in(&across, 3, tile, 7).collect::<Vec<_>>(), [0, 1]);
        // The label of row 0 belongs to the tile; the gap under it does not.
        let row_h = icon_grid::row_height(tile);
        let label = rect(0.0, tile + 10.0, 400.0, tile + 20.0);
        assert_eq!(tiles_in(&label, 3, tile, 7).collect::<Vec<_>>(), [0, 1, 2]);
        let below = rect(0.0, row_h - 3.0, 400.0, row_h - 1.0);
        assert_eq!(tiles_in(&below, 3, tile, 7).count(), 0);
        // Rows 1 and 2, all columns: the last row holds only position 6.
        let rows = rect(0.0, row_h + 5.0, 400.0, 2.0 * row_h + 5.0);
        assert_eq!(
            tiles_in(&rows, 3, tile, 7).collect::<Vec<_>>(),
            [3, 4, 5, 6]
        );
        // Nothing to the left of the first column's tile or past the last column.
        let left = rect(0.0, 0.0, inset - 1.0, 500.0);
        assert_eq!(tiles_in(&left, 3, tile, 7).count(), 0);
        let right = rect(2000.0, 0.0, 3000.0, 500.0);
        assert_eq!(tiles_in(&right, 3, tile, 7).count(), 0);
        assert_eq!(tiles_in(&rows, 3, tile, 0).count(), 0);
    }

    #[test]
    fn a_straight_drag_still_has_a_thickness() {
        let flat = Rect::spanning((10.0, 40.0), (200.0, 40.0));
        assert_eq!(rows_in(&flat, RH, 10), 1..2);
        let back = Rect::spanning((200.0, 90.0), (10.0, 20.0));
        assert_eq!(
            (back.left, back.top, back.right, back.bottom),
            (10.0, 20.0, 200.0, 90.0)
        );
    }

    #[test]
    fn modifiers_pick_the_mode() {
        assert_eq!(Mode::of(false, false), Mode::Replace);
        assert_eq!(Mode::of(true, false), Mode::Toggle);
        assert_eq!(Mode::of(false, true), Mode::Add);
        assert_eq!(Mode::of(true, true), Mode::Toggle);
    }

    #[test]
    fn a_wobble_is_not_a_marquee() {
        assert!(!started((10.0, 10.0), (12.0, 12.0)));
        assert!(started((10.0, 10.0), (10.0, 15.0)));
        assert!(started((10.0, 10.0), (3.0, 10.0)));
    }

    #[test]
    fn scrolling_grows_with_the_distance_and_stops_at_the_cap() {
        let (top, bottom) = (100.0, 600.0);
        assert_eq!(scroll_speed(300.0, top, bottom), 0.0);
        assert_eq!(scroll_speed(top + EDGE_BAND, top, bottom), 0.0);
        let near = scroll_speed(top + 10.0, top, bottom);
        let edge = scroll_speed(top, top, bottom);
        let far = scroll_speed(top - 40.0, top, bottom);
        assert!(near < 0.0 && edge < near && far < edge);
        let down = scroll_speed(bottom + 40.0, top, bottom);
        assert!(down > scroll_speed(bottom, top, bottom) && down > 0.0);
        assert_eq!(scroll_speed(top - 5000.0, top, bottom), -MAX_SPEED);
        assert_eq!(scroll_speed(bottom + 5000.0, top, bottom), MAX_SPEED);
        assert_eq!(scroll_speed(f32::NAN, top, bottom), 0.0);
        assert_eq!(scroll_speed(100.0, 100.0, 100.0), 0.0);
    }
}
