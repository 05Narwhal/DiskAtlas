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

//! The arithmetic of a scrolling tab strip (y2 item 16), like Explorer's: past the point where
//! the tabs fit at their least width the strip scrolls, and every resting place is a whole tab:
//! a tab's left edge on the viewport's left edge, or, at the far end, the last tab's right edge
//! on the viewport's right edge.
//!
//! All plain numbers (logical pixels), so the rules are testable without a window. `n` tabs each
//! `width` wide with `gap` between them, in a viewport `view` wide.

/// How close two offsets must be to count as the same place.
const EPS: f32 = 0.5;

/// The width of `n` tabs laid side by side.
pub fn content_width(n: usize, width: f32, gap: f32) -> f32 {
    if n == 0 {
        0.0
    } else {
        n as f32 * width + (n - 1) as f32 * gap
    }
}

/// Whether `n` tabs at their least width `min` do not fit in `available`.
pub fn overflows(n: usize, min: f32, gap: f32, available: f32) -> bool {
    content_width(n, min, gap) > available + EPS
}

/// The furthest the strip scrolls: the last tab's right edge on the viewport's right edge.
pub fn max_offset(n: usize, width: f32, gap: f32, view: f32) -> f32 {
    (content_width(n, width, gap) - view).max(0.0)
}

/// Every resting place, ascending: each tab's left edge that leaves the viewport full, then the
/// far end.
pub fn snap_points(n: usize, width: f32, gap: f32, view: f32) -> Vec<f32> {
    let max = max_offset(n, width, gap, view);
    let mut points: Vec<f32> = (0..n)
        .map(|index| index as f32 * (width + gap))
        .take_while(|left| *left < max - EPS)
        .collect();
    points.push(max);
    points
}

/// The resting place nearest `offset`.
pub fn snap(offset: f32, n: usize, width: f32, gap: f32, view: f32) -> f32 {
    snap_points(n, width, gap, view)
        .into_iter()
        .min_by(|a, b| (a - offset).abs().total_cmp(&(b - offset).abs()))
        .unwrap_or(0.0)
}

/// The resting place one tab further from `from` in direction `dir` (negative: left). Stays put
/// at either end.
pub fn step(from: f32, dir: i32, n: usize, width: f32, gap: f32, view: f32) -> f32 {
    let points = snap_points(n, width, gap, view);
    let at = snap(from, n, width, gap, view);
    let place = points
        .iter()
        .position(|point| (point - at).abs() < EPS)
        .unwrap_or(0);
    let next = if dir < 0 {
        place.saturating_sub(1)
    } else {
        (place + 1).min(points.len() - 1)
    };
    points[next]
}

/// The resting place nearest `current` that shows tab `index` whole.
pub fn reveal(current: f32, index: usize, n: usize, width: f32, gap: f32, view: f32) -> f32 {
    let left = index as f32 * (width + gap);
    let right = left + width;
    let current = snap(current, n, width, gap, view);
    if left >= current - EPS && right <= current + view + EPS {
        return current;
    }
    let points = snap_points(n, width, gap, view);
    if left < current {
        // The first resting place at or left of the tab's edge, the closest one.
        points
            .iter()
            .rev()
            .find(|point| **point <= left + EPS)
            .copied()
            .unwrap_or(0.0)
    } else {
        // The first resting place whose viewport reaches the tab's right edge.
        points
            .iter()
            .find(|point| **point + view + EPS >= right)
            .or(points.last())
            .copied()
            .unwrap_or(0.0)
    }
}

/// Wheel movement builds up here until it is a whole tab's worth.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct WheelStep {
    carried: f32,
}

impl WheelStep {
    /// A wheel notch is about this many pixels; a trackpad sends many small ones that add up.
    pub const THRESHOLD: f32 = 48.0;

    /// Takes a wheel movement `delta` (positive: towards the end) and gives the tabs to move,
    /// -1, 0 or 1. The remainder is dropped, so a long fling is a few tabs, not a run.
    pub fn push(&mut self, delta: f32) -> i32 {
        if !delta.is_finite() {
            return 0;
        }
        // A reversal starts over instead of paying back the other way's carry.
        if self.carried * delta < 0.0 {
            self.carried = 0.0;
        }
        self.carried += delta;
        if self.carried.abs() >= Self::THRESHOLD {
            let dir = if self.carried > 0.0 { 1 } else { -1 };
            self.carried = 0.0;
            dir
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ten tabs of 96 with a gap of 4, in a viewport of 400: 10 * 96 + 9 * 4 = 996 wide.
    const N: usize = 10;
    const W: f32 = 96.0;
    const G: f32 = 4.0;
    const V: f32 = 400.0;

    #[test]
    fn the_strip_overflows_only_when_the_tabs_do_not_fit_at_their_least_width() {
        assert!(!overflows(3, W, G, 400.0));
        assert!(overflows(10, W, G, 400.0));
        // Exactly full is not overflow.
        assert!(!overflows(4, W, G, content_width(4, W, G)));
        assert!(!overflows(0, W, G, 0.0));
    }

    #[test]
    fn the_far_end_puts_the_last_tab_on_the_edge() {
        let max = max_offset(N, W, G, V);
        assert_eq!(max, 996.0 - 400.0);
        let points = snap_points(N, W, G, V);
        assert_eq!(points.last().copied(), Some(max));
        // Every other point is a tab's left edge, and sorted.
        assert_eq!(points[0], 0.0);
        assert_eq!(points[1], 100.0);
        assert!(points.windows(2).all(|pair| pair[0] < pair[1]));
        // No tab edge sits past the far end.
        assert!(points.iter().all(|point| *point <= max));
    }

    #[test]
    fn snapping_goes_to_the_nearest_whole_tab() {
        assert_eq!(snap(0.0, N, W, G, V), 0.0);
        assert_eq!(snap(40.0, N, W, G, V), 0.0);
        assert_eq!(snap(60.0, N, W, G, V), 100.0);
        // Past the end clamps to the end.
        assert_eq!(snap(5000.0, N, W, G, V), max_offset(N, W, G, V));
        assert_eq!(snap(-30.0, N, W, G, V), 0.0);
    }

    #[test]
    fn a_step_is_one_tab_and_stops_at_the_ends() {
        assert_eq!(step(0.0, 1, N, W, G, V), 100.0);
        assert_eq!(step(100.0, 1, N, W, G, V), 200.0);
        assert_eq!(step(200.0, -1, N, W, G, V), 100.0);
        assert_eq!(step(0.0, -1, N, W, G, V), 0.0);
        let max = max_offset(N, W, G, V);
        assert_eq!(step(max, 1, N, W, G, V), max);
        // The last tab edge before the end steps to the end, then no further.
        let before = snap_points(N, W, G, V);
        let second_last = before[before.len() - 2];
        assert_eq!(step(second_last, 1, N, W, G, V), max);
        // From the end back one tab.
        assert_eq!(step(max, -1, N, W, G, V), second_last);
    }

    #[test]
    fn reveal_shows_the_active_tab_with_the_least_movement() {
        // Already whole in view: stays.
        assert_eq!(reveal(0.0, 2, N, W, G, V), 0.0);
        // Tab 5 (left 500, right 596) is past a viewport at 0..400: the first place that
        // reaches 596 is 200 (200..600).
        assert_eq!(reveal(0.0, 5, N, W, G, V), 200.0);
        // Tab 0 from a scrolled strip: its own left edge.
        assert_eq!(reveal(300.0, 0, N, W, G, V), 0.0);
        // The last tab: the far end.
        assert_eq!(reveal(0.0, 9, N, W, G, V), max_offset(N, W, G, V));
        // A tab half cut at the left edge comes in by its left edge.
        assert_eq!(reveal(200.0, 1, N, W, G, V), 100.0);
    }

    #[test]
    fn a_wider_viewport_re_clamps() {
        // Scrolled to the end at 400 wide, then the window grows to 700: the end moves in.
        let max = max_offset(N, W, G, V);
        let grown = snap(max, N, W, G, 700.0);
        assert_eq!(grown, max_offset(N, W, G, 700.0));
        assert!(grown < max);
        // Wide enough for everything: no scroll at all.
        assert_eq!(snap(max, N, W, G, 2000.0), 0.0);
    }

    #[test]
    fn small_inputs_do_not_break() {
        assert_eq!(snap_points(0, W, G, V), vec![0.0]);
        assert_eq!(step(0.0, 1, 0, W, G, V), 0.0);
        assert_eq!(reveal(0.0, 0, 1, W, G, V), 0.0);
        // One tab wider than the viewport.
        assert_eq!(snap_points(1, 500.0, G, V), vec![0.0, 100.0]);
        assert_eq!(snap(30.0, 1, 500.0, G, V), 0.0);
        // A viewport narrower than nothing, or a tab count that would be absurd, still answers.
        assert_eq!(max_offset(N, W, G, 0.0), 996.0);
        assert!(snap_points(100_000, W, G, V).len() <= 100_000);
    }

    #[test]
    fn the_wheel_builds_up_to_a_tab_and_drops_the_rest() {
        let mut wheel = WheelStep::default();
        assert_eq!(wheel.push(20.0), 0);
        assert_eq!(wheel.push(20.0), 0);
        assert_eq!(wheel.push(20.0), 1);
        // The carry is gone: a small move after is nothing.
        assert_eq!(wheel.push(10.0), 0);
        // A reversal starts over.
        assert_eq!(wheel.push(-30.0), 0);
        assert_eq!(wheel.push(-30.0), -1);
        // One big flick is one tab.
        assert_eq!(wheel.push(500.0), 1);
        assert_eq!(wheel.push(f32::NAN), 0);
    }
}
