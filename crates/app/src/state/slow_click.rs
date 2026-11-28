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

//! Slow-click rename (Y1 item 19): a click on the name of the only selected item starts a rename
//! after the system double-click time, unless a second click comes first. Pure timing logic.

use std::time::{Duration, Instant};

/// The double-click time: Windows' own setting, 500 ms elsewhere.
#[allow(unsafe_code)]
pub fn double_click_time() -> Duration {
    #[cfg(windows)]
    {
        // SAFETY: `GetDoubleClickTime` takes no arguments and has no preconditions.
        let ms = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
        // A broken setting must not make rename instant or never.
        Duration::from_millis(u64::from(ms.clamp(200, 2000)))
    }
    #[cfg(not(windows))]
    {
        Duration::from_millis(500)
    }
}

/// Which item has been the only selection, since when, and the pending slow click.
#[derive(Debug, Default)]
pub struct SlowClick {
    sole: Option<(usize, String, Instant)>,
    generation: u64,
}

impl SlowClick {
    /// A left press on the row at `position`. `plain` is no Shift or Ctrl; `on_name` is a press on
    /// the name; `alone` is that the row was already the only selected one. Returns a token when
    /// a rename should start after `delay` if [`SlowClick::due`] still holds then. Any press
    /// cancels an earlier token.
    pub fn press(
        &mut self,
        (position, name): (usize, &str),
        clicks: usize,
        plain: bool,
        on_name: bool,
        alone: bool,
        (now, delay): (Instant, Duration),
    ) -> Option<u64> {
        self.generation = self.generation.wrapping_add(1);
        if !plain || clicks != 1 {
            self.sole = None;
            return None;
        }
        let settled = alone
            && matches!(&self.sole, Some((at, was, since))
                if *at == position && was == name && now.saturating_duration_since(*since) >= delay);
        if !alone || !matches!(&self.sole, Some((at, was, _)) if *at == position && was == name) {
            // This press makes the row the only selection; the clock starts now.
            self.sole = Some((position, name.to_owned(), now));
        }
        (settled && on_name).then_some(self.generation)
    }

    /// A right press or the start of a drag: the pending rename must not start.
    pub fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// Whether no press has come since `token` was handed out.
    pub fn due(&self, token: u64) -> bool {
        self.generation == token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: Duration = Duration::from_millis(500);

    #[test]
    fn click_that_selects_never_renames() {
        let mut s = SlowClick::default();
        let t = Instant::now();
        assert_eq!(s.press((3, "a"), 1, true, true, false, (t, D)), None);
        // Selected now, but not for the double-click time yet.
        assert_eq!(s.press((3, "a"), 1, true, true, true, (t + D / 2, D)), None);
    }

    #[test]
    fn second_click_after_the_wait_renames_unless_another_press_comes() {
        let mut s = SlowClick::default();
        let t = Instant::now();
        s.press((3, "a"), 1, true, true, false, (t, D));
        let token = s
            .press((3, "a"), 1, true, true, true, (t + D, D))
            .expect("armed");
        assert!(s.due(token));
        // The double-click's second press cancels it and opens instead.
        s.press((3, "a"), 2, true, true, true, (t + D + D / 4, D));
        assert!(!s.due(token));
    }

    #[test]
    fn press_then_drag_never_renames() {
        let mut s = SlowClick::default();
        let t = Instant::now();
        s.press((3, "a"), 1, true, true, false, (t, D));
        let token = s
            .press((3, "a"), 1, true, true, true, (t + D, D))
            .expect("armed");
        s.cancel(); // the drag began
        assert!(!s.due(token));
    }

    #[test]
    fn same_position_other_name_starts_the_clock_again() {
        let mut s = SlowClick::default();
        let t = Instant::now();
        s.press((3, "a"), 1, true, true, false, (t, D));
        assert_eq!(s.press((3, "z"), 1, true, true, true, (t + D, D)), None);
    }

    #[test]
    fn other_row_modifiers_and_off_name_do_not_arm() {
        let mut s = SlowClick::default();
        let t = Instant::now();
        s.press((3, "a"), 1, true, true, false, (t, D));
        assert_eq!(s.press((4, "b"), 1, true, true, true, (t + D, D)), None);
        assert_eq!(
            s.press((4, "b"), 1, true, false, true, (t + D * 2, D)),
            None
        );
        assert_eq!(
            s.press((4, "b"), 1, false, true, true, (t + D * 3, D)),
            None
        );
        s.press((4, "b"), 1, true, true, false, (t + D * 4, D));
        assert_eq!(
            s.press((4, "b"), 1, true, false, true, (t + D * 6, D)),
            None
        );
    }
}
