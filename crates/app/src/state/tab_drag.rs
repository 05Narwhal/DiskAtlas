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

//! The arithmetic of dragging a tab (y1 item 14, Y4 U2): which slot the pointer is over, when a
//! drag has left the strip far enough to be a tear-off, when it joins another window's strip, and
//! where the window that follows the pointer goes.
//!
//! All plain numbers (logical pixels unless said), so the rules are testable without a window.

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

/// A rectangle in screen pixels: left, top, width, height.
pub type Rect = (i32, i32, i32, i32);

/// How far the pointer must be pulled away from the strip before the floating window is made,
/// hidden, so it is ready by the time the drag is a tear-off. More than the wobble of a reorder.
pub const PULL_DISTANCE: f32 = 14.0;

/// Whether the dragged tab belongs to a window whose strip is `bar` high and `width` wide, with
/// the pointer at `(x, y)` in that window. It joins on the strip itself and, once `docked`, stays
/// until the pointer is the tear-off distance away, so it does not flicker at the edge.
pub fn docks(x: f32, y: f32, width: f32, bar: f32, docked: bool) -> bool {
    if !(x >= 0.0 && x < width) {
        return false;
    }
    if docked {
        !torn(y, 0.0, bar)
    } else {
        y >= 0.0 && y < bar
    }
}

/// Where the top left of the window that follows the pointer goes, in screen pixels, so that its
/// tab stays under the held point. `pointer` and `inset` (from the window's rectangle to its
/// client area) are in screen pixels; `tab` (the tab's top left in the client area) and `grab`
/// (where on the tab it is held) in logical ones, at `scale` pixels each.
pub fn float_origin(
    pointer: (i32, i32),
    inset: (i32, i32),
    tab: (f32, f32),
    grab: (f32, f32),
    scale: f32,
) -> (i32, i32) {
    let at = |pointer: i32, inset: i32, tab: f32, grab: f32| {
        // `as` saturates and takes NaN to 0: a wild value is a far-away window, not a panic.
        let held = ((tab + grab) * scale).round() as i32;
        pointer.saturating_sub(held).saturating_sub(inset)
    };
    (
        at(pointer.0, inset.0, tab.0, grab.0),
        at(pointer.1, inset.1, tab.1, grab.1),
    )
}

/// The rectangle of a tab `size` (logical) held at `grab`, with the pointer at `pointer`.
pub fn held_rect(pointer: (i32, i32), grab: (f32, f32), size: (f32, f32), scale: f32) -> Rect {
    let px = |value: f32| (value * scale).round() as i32;
    (
        pointer.0.saturating_sub(px(grab.0)),
        pointer.1.saturating_sub(px(grab.1)),
        px(size.0),
        px(size.1),
    )
}

/// The rectangle `t` of the way from `a` to `b`.
pub fn between(a: Rect, b: Rect, t: f32) -> Rect {
    let t = t.clamp(0.0, 1.0);
    let at = |a: i32, b: i32| {
        let (a, b) = (f64::from(a), f64::from(b));
        (a + (b - a) * f64::from(t)).round() as i32
    };
    (at(a.0, b.0), at(a.1, b.1), at(a.2, b.2), at(a.3, b.3))
}

/// The slot a tab from elsewhere takes in a strip of tabs `widths` wide (without it), when its
/// left edge is at `left` and it is `width` wide: the tabs whose middle is left of its middle.
pub fn visit_slot(widths: &[f32], gap: f32, left: f32, width: f32) -> usize {
    let middle = left + width / 2.0;
    lefts(widths, gap)
        .iter()
        .zip(widths)
        .filter(|(left, width)| **left + **width / 2.0 < middle)
        .count()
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
    fn the_floating_window_keeps_its_tab_under_the_pointer() {
        // A 1.5x screen: pointer at (600, 400), the window's client 12 px inside its rectangle on
        // the left and 0 on top, the tab 8 and 4 into the client area, held 20 in and 10 down.
        assert_eq!(
            float_origin((600, 400), (12, 0), (8.0, 4.0), (20.0, 10.0), 1.5),
            (546, 379)
        );
        // Hostile platform values are numbers, not panics.
        let far = float_origin(
            (i32::MIN, 0),
            (12, 0),
            (f32::MAX, f32::NAN),
            (0.0, 0.0),
            2.0,
        );
        assert_eq!(far, (i32::MIN, 0));
        assert_eq!(
            held_rect((600, 400), (20.0, 10.0), (100.0, 32.0), 1.5),
            (570, 385, 150, 48)
        );
    }

    #[test]
    fn a_tab_joins_on_the_strip_and_leaves_past_the_tear_distance() {
        assert!(docks(10.0, 20.0, 800.0, 40.0, false));
        assert!(!docks(10.0, 50.0, 800.0, 40.0, false));
        assert!(docks(10.0, 50.0, 800.0, 40.0, true));
        assert!(!docks(10.0, 81.0, 800.0, 40.0, true));
        assert!(!docks(800.0, 20.0, 800.0, 40.0, true));
        assert!(!docks(f32::NAN, 20.0, 800.0, 40.0, true));
    }

    #[test]
    fn a_morph_runs_from_one_rectangle_to_the_other() {
        let (a, b) = ((0, 0, 100, 40), (200, 100, 1000, 700));
        assert_eq!(between(a, b, 0.0), a);
        assert_eq!(between(a, b, 0.5), (100, 50, 550, 370));
        assert_eq!(between(a, b, 7.0), b);
        assert_eq!(between(a, b, f32::NAN).2, 0);
    }

    #[test]
    fn a_visiting_tab_takes_the_slot_under_its_middle() {
        let widths = [100.0, 100.0];
        assert_eq!(visit_slot(&widths, 4.0, -300.0, 100.0), 0);
        assert_eq!(visit_slot(&widths, 4.0, 10.0, 100.0), 1);
        assert_eq!(visit_slot(&widths, 4.0, 120.0, 100.0), 2);
        assert_eq!(visit_slot(&[], 4.0, 0.0, 100.0), 0);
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
