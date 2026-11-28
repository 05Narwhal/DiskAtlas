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

//! Spring-loaded folders (`x9` §3.5, item 16): a dragged item held over a folder makes the
//! folder's outline flash twice, then opens the folder while the drag goes on.
//!
//! [`Spring`] is the timer and knows nothing of the UI; [`SpringState`] is the one global every
//! drop target talks to (explorer rows and tiles, sidebar places, breadcrumb crumbs).

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{App, Global, WindowId};

/// How long the outline takes to flash (two flashes of about 120 ms).
pub const FLASH: Duration = Duration::from_millis(240);

/// The setting's key.
pub const SETTING: &str = "spring_delay";

/// What a drag is held over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// A folder row or tile of the explorer's list, by position.
    Row(usize),
    /// A folder of the host reached from the sidebar or the breadcrumb.
    Path(PathBuf),
    /// The sidebar's Recycle Bin row: held over, it opens the bin.
    Bin,
}

/// The wait before the flash for a setting value; `None` when the feature is off.
pub fn delay_of(choice: &str) -> Option<Duration> {
    match choice {
        "off" => None,
        "short" => Some(Duration::from_millis(500)),
        "long" => Some(Duration::from_millis(1500)),
        _ => Some(Duration::from_millis(1000)),
    }
}

/// Where a held drag is on its way to opening the folder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    /// Nothing is held, or the feature is off.
    Idle,
    /// Held, not yet long enough.
    Waiting,
    /// The outline flashes; the value is how far through the flash it is, `0.0..1.0`.
    Flashing(f32),
    /// Time to open.
    Open,
}

/// The drag target held over and since when.
#[derive(Debug, Default)]
pub struct Spring {
    target: Option<(Key, Instant)>,
    /// The window the held target is in (two windows both have a `Row(3)`).
    window: Option<WindowId>,
}

impl Spring {
    /// The drag is over `key` (or over nothing) at `now`. True when that changed anything: a new
    /// target restarts the wait, leaving cancels it.
    pub fn over(&mut self, key: Option<Key>, window: Option<WindowId>, now: Instant) -> bool {
        let window = key.as_ref().and(window);
        if self.target.as_ref().map(|(held, _)| held) == key.as_ref() && self.window == window {
            return false;
        }
        self.target = key.map(|key| (key, now));
        self.window = window;
        true
    }

    /// The window the held target is in.
    pub fn window(&self) -> Option<WindowId> {
        self.window
    }

    /// The target held now.
    pub fn key(&self) -> Option<&Key> {
        self.target.as_ref().map(|(key, _)| key)
    }

    /// Forgets the target (after it opened: the next folder needs a fresh wait).
    pub fn clear(&mut self) {
        self.target = None;
        self.window = None;
    }

    /// The stage at `now` for a wait of `delay` (`None`: off).
    pub fn stage(&self, now: Instant, delay: Option<Duration>) -> Stage {
        let (Some((_, since)), Some(delay)) = (self.target.as_ref(), delay) else {
            return Stage::Idle;
        };
        let elapsed = now.saturating_duration_since(*since);
        if elapsed < delay {
            Stage::Waiting
        } else if elapsed < delay + FLASH {
            Stage::Flashing((elapsed - delay).as_secs_f32() / FLASH.as_secs_f32())
        } else {
            Stage::Open
        }
    }
}

/// How strongly the target's outline shows at `progress` through the flash: two dips and back to
/// full, or with reduced motion one slow fade and back.
pub fn flash_strength(progress: f32, reduced: bool) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    if reduced {
        1.0 - 0.7 * (std::f32::consts::PI * t).sin()
    } else {
        0.3 + 0.7 * 0.5 * (1.0 + (4.0 * std::f32::consts::PI * t).cos())
    }
}

/// Whether a drop on a row is for the row itself (it can take drops and the pointer is in its
/// Name column, see [`super::marquee::in_name_column`]) or for the open folder (everywhere else
/// on the row, and on any row that cannot take it).
pub fn row_is_target(takes_drop: bool, in_name_column: bool) -> bool {
    takes_drop && in_name_column
}

/// The app-wide spring: one drag exists at a time, and every target reports to this.
#[derive(Default)]
pub struct SpringState {
    spring: Spring,
    /// A target that has waited long enough; the explorer of the active window opens it. A
    /// `Cell`, so an observer can take it through a shared borrow: any `&mut` access to a global
    /// (`default_global`, `global_mut`) notifies the global's observers, and an observer that
    /// does so itself re-triggers itself for ever (the `small` drag hang, Y1 item 8).
    fired: Cell<Option<(Key, WindowId)>>,
}

impl Global for SpringState {}

impl SpringState {
    fn delay(cx: &App) -> Option<Duration> {
        let choice = cx
            .try_global::<super::settings::Settings>()
            .map_or("medium", |settings| settings.choice_of(SETTING));
        delay_of(choice)
    }

    /// The drag is over `key` in `window` now. A new target starts the wait and, when it ends,
    /// tells the observers of this global through [`Self::take_fired`].
    ///
    /// The folder opens in `window`, not in whichever window is active: a drag from another
    /// window or another program hovers a window that is not.
    pub fn over(cx: &mut App, key: Key, window: WindowId) {
        Self::retarget(cx, Some((key, window)));
    }

    /// The drag is over no spring target.
    pub fn leave_all(cx: &mut App) {
        Self::retarget(cx, None);
    }

    fn retarget(cx: &mut App, target: Option<(Key, WindowId)>) {
        let (key, window) = match target {
            Some((key, window)) => (Some(key), Some(window)),
            None => (None, None),
        };
        // The same target again changes nothing; no `&mut`, so nobody is notified.
        let held = cx.try_global::<Self>().map_or((None, None), |state| {
            (state.spring.key().cloned(), state.spring.window())
        });
        if held == (key.clone(), window) {
            return;
        }
        let now = Instant::now();
        let changed = cx
            .default_global::<Self>()
            .spring
            .over(key.clone(), window, now);
        if !changed {
            return;
        }
        cx.refresh_windows();
        let (Some(key), Some(window), Some(delay)) = (key, window, Self::delay(cx)) else {
            return;
        };
        cx.spawn(async move |cx| {
            // One repaint when the flash starts (it asks for its own frames after that).
            cx.background_executor().timer(delay).await;
            cx.update(|cx| cx.refresh_windows()).ok();
            cx.background_executor().timer(FLASH).await;
            cx.update(|cx| Self::fire(cx, &key, window)).ok();
        })
        .detach();
    }

    /// The drag left `key`: forgets it when it is still the target.
    pub fn leave(cx: &mut App, key: &Key) {
        if cx
            .try_global::<Self>()
            .is_some_and(|state| state.spring.key() == Some(key))
        {
            Self::leave_all(cx);
        }
    }

    /// The drag is no longer over any row of the list (the target, if any, is not a row).
    pub fn leave_rows(cx: &mut App) {
        if cx
            .try_global::<Self>()
            .is_some_and(|state| matches!(state.spring.key(), Some(Key::Row(_))))
        {
            Self::leave_all(cx);
        }
    }

    fn fire(cx: &mut App, key: &Key, window: WindowId) {
        let delay = Self::delay(cx);
        let ready = cx.try_global::<Self>().is_some_and(|state| {
            state.spring.key() == Some(key)
                && state.spring.window() == Some(window)
                && state.spring.stage(Instant::now(), delay) == Stage::Open
        });
        if !ready {
            return;
        }
        // Notifies the observers of the global, once.
        gpui::BorrowAppContext::update_global::<Self, _>(cx, |state, _| {
            state.spring.clear();
            state.fired.set(Some((key.clone(), window)));
        });
    }

    /// The target of `window` whose wait ended, once. A target of another window stays for that
    /// window's observer: every window's explorer observes this global, and the oldest one runs
    /// first, so a take that ignored the window lost the target to a window that cannot open it
    /// (the outline flashed and the folder never opened, Y2 item 25).
    ///
    /// Does not notify anyone: it is called from the observers of this very global, so it must
    /// not touch the global mutably (a `Cell`, so putting a target back is not a change either).
    pub fn take_fired(cx: &App, window: WindowId) -> Option<Key> {
        let state = cx.try_global::<Self>()?;
        let (key, target) = state.fired.take()?;
        if target == window {
            Some(key)
        } else {
            state.fired.set(Some((key, target)));
            None
        }
    }

    /// The outline strength of `key` now (`1.0` when it is not flashing), and whether it flashes
    /// (the caller asks for another frame).
    pub fn strength(cx: &App, key: &Key, reduced: bool) -> (f32, bool) {
        let delay = Self::delay(cx);
        let Some(state) = cx.try_global::<Self>() else {
            return (1.0, false);
        };
        if state.spring.key() != Some(key) {
            return (1.0, false);
        }
        match state.spring.stage(Instant::now(), delay) {
            Stage::Flashing(progress) => (flash_strength(progress, reduced), true),
            Stage::Idle | Stage::Waiting | Stage::Open => (1.0, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_picks_the_wait() {
        assert_eq!(delay_of("off"), None);
        assert_eq!(delay_of("short"), Some(Duration::from_millis(500)));
        assert_eq!(delay_of("medium"), Some(Duration::from_millis(1000)));
        assert_eq!(delay_of("long"), Some(Duration::from_millis(1500)));
        assert_eq!(delay_of("anything else"), Some(Duration::from_millis(1000)));
    }

    #[test]
    fn a_held_target_waits_flashes_then_opens() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let delay = delay_of("medium");
        let mut spring = Spring::default();
        assert_eq!(spring.stage(at(0), delay), Stage::Idle);
        assert!(spring.over(Some(Key::Row(3)), None, at(0)));
        // The same target again changes nothing, so the wait is not restarted.
        assert!(!spring.over(Some(Key::Row(3)), None, at(400)));
        assert_eq!(spring.stage(at(999), delay), Stage::Waiting);
        assert!(matches!(spring.stage(at(1000), delay), Stage::Flashing(p) if p < 0.01));
        assert!(
            matches!(spring.stage(at(1120), delay), Stage::Flashing(p) if (p - 0.5).abs() < 0.01)
        );
        assert_eq!(spring.stage(at(1240), delay), Stage::Open);
        // Off: never leaves Idle.
        assert_eq!(spring.stage(at(5000), None), Stage::Idle);
    }

    #[test]
    fn leaving_or_moving_to_another_folder_cancels_the_wait() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let delay = delay_of("short");
        let mut spring = Spring::default();
        spring.over(Some(Key::Row(1)), None, at(0));
        // Another folder restarts the count from its own start.
        assert!(spring.over(Some(Key::Row(2)), None, at(400)));
        assert_eq!(spring.stage(at(800), delay), Stage::Waiting);
        assert!(matches!(spring.stage(at(900), delay), Stage::Flashing(_)));
        // Leaving cancels.
        assert!(spring.over(None, None, at(950)));
        assert_eq!(spring.stage(at(5000), delay), Stage::Idle);
        // After it opened, the same folder needs a fresh hover.
        spring.over(Some(Key::Path("/a".into())), None, at(0));
        spring.clear();
        assert!(spring.over(Some(Key::Path("/a".into())), None, at(2000)));
    }

    #[test]
    fn the_flash_dips_twice_and_reduced_motion_fades_once() {
        let strength = |t| flash_strength(t, false);
        assert!((strength(0.0) - 1.0).abs() < 1e-5);
        assert!(strength(0.25) < 0.35);
        assert!((strength(0.5) - 1.0).abs() < 1e-5);
        assert!(strength(0.75) < 0.35);
        assert!((strength(1.0) - 1.0).abs() < 1e-5);
        let reduced = |t| flash_strength(t, true);
        assert!((reduced(0.0) - 1.0).abs() < 1e-5);
        assert!(reduced(0.5) < 0.35);
        assert!(reduced(0.25) > reduced(0.5) && reduced(0.75) > reduced(0.5));
        assert!((reduced(1.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn only_the_name_column_of_a_folder_row_is_the_target() {
        use super::super::marquee::in_name_column;
        // A folder row, name column at 16..216.
        assert!(row_is_target(true, in_name_column(100.0, 16.0, 200.0)));
        // Further right on the row: the open folder takes it.
        assert!(!row_is_target(true, in_name_column(400.0, 16.0, 200.0)));
        // A file row never is.
        assert!(!row_is_target(false, in_name_column(100.0, 16.0, 200.0)));
        // A column not measured yet takes nothing.
        assert!(!row_is_target(true, in_name_column(100.0, 16.0, 0.0)));
    }
    /// Y1 item 8: the explorer's observer of this global takes the fired target. That used to
    /// notify the global's observers again (gpui's `default_global` always does), so the
    /// observer ran for ever inside `flush_effects` and the first drag froze the window. Now
    /// the observer, the reads and a repeated target notify nobody.
    #[gpui::test]
    fn an_observer_taking_the_fired_target_does_not_loop(cx: &mut gpui::TestAppContext) {
        use std::rc::Rc;
        let runs = Rc::new(Cell::new(0u32));
        let counted = Rc::clone(&runs);
        cx.update(|cx| {
            cx.observe_global::<SpringState>(move |cx| {
                counted.set(counted.get() + 1);
                assert!(counted.get() < 50, "the observer notifies itself");
                let _ = SpringState::take_fired(cx, WindowId::from(1));
            })
            .detach();
            // What a drag does on every move.
            SpringState::leave_rows(cx);
            SpringState::over(cx, Key::Row(1), WindowId::from(1));
            SpringState::over(cx, Key::Row(1), WindowId::from(1));
            SpringState::leave(cx, &Key::Row(9));
            SpringState::leave_rows(cx);
        });
        cx.run_until_parked();
        // One change of target notifies once; the rest read only.
        assert!(runs.get() < 10, "{} observer runs", runs.get());
    }

    /// Y2 item 25: the target belongs to the window it was held in. Every window observes the
    /// global and the oldest runs first; its take used to empty the cell and then give up (the
    /// window was not the active one), so the hovered window never saw the target.
    #[gpui::test]
    fn a_fired_target_waits_for_its_own_window(cx: &mut gpui::TestAppContext) {
        let (older, newer) = (WindowId::from(1), WindowId::from(2));
        cx.update(|cx| {
            SpringState::over(cx, Key::Row(3), newer);
            // The same row in the other window is another target.
            SpringState::over(cx, Key::Row(3), older);
            SpringState::over(cx, Key::Row(3), newer);
            gpui::BorrowAppContext::update_global::<SpringState, _>(cx, |state, _| {
                state.fired.set(Some((Key::Row(3), newer)));
            });
            // The older window looks first and finds nothing of its own, and leaves it be.
            assert_eq!(SpringState::take_fired(cx, older), None);
            assert_eq!(SpringState::take_fired(cx, newer), Some(Key::Row(3)));
            // Taken once.
            assert_eq!(SpringState::take_fired(cx, newer), None);
        });
    }
}
