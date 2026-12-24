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

//! A freeze names itself (Y1 item 8). A foreground task stamps a clock every [`BEAT`]; a plain
//! thread of ours looks at the stamp, and when the UI thread has not stamped for [`STALL`] it logs
//! one `WARN` with what the app was doing, and one line when the UI thread comes back. Nothing
//! here touches the UI thread except the stamp, an atomic store.
//!
//! The log line is the evidence a future "not responding" needs: the time of the stall, how long
//! it lasted, and whether an OS drag was running (a stall inside a drop target's wait is the
//! target's, not the UI loop's).

#[cfg(not(test))]
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::App;

/// How often the UI thread stamps the clock. A debug build looks ten times as closely, so a
/// 100 ms stop (a frame over the budget, a blocking call that crept onto the UI thread) shows.
#[cfg(not(debug_assertions))]
const BEAT: Duration = Duration::from_millis(250);
#[cfg(debug_assertions)]
const BEAT: Duration = Duration::from_millis(25);

/// How often the watcher thread looks.
#[cfg(not(debug_assertions))]
const LOOK: Duration = Duration::from_millis(500);
#[cfg(debug_assertions)]
const LOOK: Duration = Duration::from_millis(40);

/// No stamp for this long is a stall: 2 s in a release build, 100 ms in a debug build (Y5 S1).
#[cfg(not(debug_assertions))]
const STALL: Duration = Duration::from_secs(2);
#[cfg(debug_assertions)]
const STALL: Duration = Duration::from_millis(100);

/// A [`Scope`] that lasts this long is logged by name, in debug builds.
const SLOW_SCOPE: Duration = Duration::from_millis(100);

/// Milliseconds since the first call, as the clock both sides share.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The last stamp of the UI thread, in [`now_ms`].
static LAST_BEAT: AtomicU64 = AtomicU64::new(0);

/// What the UI thread says it is doing: the innermost live [`Scope`]. The watcher reads it when a
/// stall begins, so the log line names the work the thread is stuck in.
#[cfg(not(test))]
static WHAT: Mutex<&'static str> = Mutex::new("");

// Tests run on many threads and render code sets scopes on all of them, so under test the label
// is one per thread; otherwise a scope test sees another test's work name.
#[cfg(test)]
thread_local! {
    static WHAT_TEST: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

/// Replaces the label, returning the old one.
fn swap_what(name: &'static str) -> &'static str {
    #[cfg(not(test))]
    {
        WHAT.lock()
            .map(|mut what| std::mem::replace(&mut *what, name))
            .unwrap_or("")
    }
    #[cfg(test)]
    {
        WHAT_TEST.with(|what| what.replace(name))
    }
}

/// Names the work the UI thread is in until it is dropped; in a debug build it is also logged
/// when it lasts [`SLOW_SCOPE`] or more. UI thread only: it is one label, not one per thread.
#[must_use = "the scope ends when it is dropped"]
pub struct Scope {
    name: &'static str,
    outer: &'static str,
    since: Instant,
}

/// Starts a [`Scope`] named `name`.
pub fn scope(name: &'static str) -> Scope {
    let outer = swap_what(name);
    Scope {
        name,
        outer,
        since: Instant::now(),
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        swap_what(self.outer);
        let took = self.since.elapsed();
        if cfg!(debug_assertions) && took >= SLOW_SCOPE {
            tracing::warn!(
                name = self.name,
                took_ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
                "watchdog: slow on the UI thread"
            );
        }
    }
}

/// How long ago the UI thread last stamped the clock, in milliseconds (the freeze recorder).
pub fn beat_age_ms() -> u64 {
    now_ms().saturating_sub(LAST_BEAT.load(Ordering::Relaxed))
}

/// The label of the work the UI thread is in now.
fn what() -> &'static str {
    #[cfg(not(test))]
    {
        WHAT.lock().map(|what| *what).unwrap_or("")
    }
    #[cfg(test)]
    {
        WHAT_TEST.with(std::cell::Cell::get)
    }
}

/// What the watcher found on one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The UI thread has not stamped for `age_ms`; said once per stall.
    Stalled { age_ms: u64 },
    /// It stamps again after a stall of about `lasted_ms`.
    Recovered { lasted_ms: u64 },
}

/// The watcher's memory between looks.
#[derive(Debug)]
pub struct Watch {
    /// The longest age seen in the stall that is going on.
    stalled: Option<u64>,
    /// The age that counts as a stall, in milliseconds.
    limit_ms: u64,
}

impl Default for Watch {
    fn default() -> Self {
        Self::with_limit(STALL)
    }
}

impl Watch {
    /// A watch that calls an age of `limit` a stall.
    pub fn with_limit(limit: Duration) -> Self {
        Self {
            stalled: None,
            limit_ms: u64::try_from(limit.as_millis()).unwrap_or(u64::MAX),
        }
    }

    /// One look: the time since the UI thread's last stamp.
    pub fn look(&mut self, age_ms: u64) -> Option<Event> {
        let limit = self.limit_ms;
        match (self.stalled, age_ms >= limit) {
            (None, true) => {
                self.stalled = Some(age_ms);
                Some(Event::Stalled { age_ms })
            }
            (Some(longest), true) => {
                self.stalled = Some(longest.max(age_ms));
                None
            }
            (Some(longest), false) => {
                self.stalled = None;
                Some(Event::Recovered { lasted_ms: longest })
            }
            (None, false) => None,
        }
    }
}

/// Starts the beat on the UI thread and the watcher thread. Call once, at startup.
pub fn start(cx: &mut App) {
    LAST_BEAT.store(now_ms(), Ordering::Relaxed);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(BEAT).await;
            LAST_BEAT.store(now_ms(), Ordering::Relaxed);
        }
    })
    .detach();
    let spawned = std::thread::Builder::new()
        .name("ui-watchdog".into())
        .spawn(|| {
            let mut watch = Watch::default();
            loop {
                std::thread::sleep(LOOK);
                let age_ms = now_ms().saturating_sub(LAST_BEAT.load(Ordering::Relaxed));
                match watch.look(age_ms) {
                    Some(Event::Stalled { age_ms }) => tracing::warn!(
                        age_ms,
                        in_scope = what(),
                        dragging_out = crate::platform::shell::dragging_out(),
                        "watchdog: the UI thread has not answered"
                    ),
                    Some(Event::Recovered { lasted_ms }) => {
                        tracing::warn!(lasted_ms, "watchdog: the UI thread answers again");
                    }
                    None => {}
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the UI watchdog");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_is_said_once_and_its_end_once() {
        let mut watch = Watch::with_limit(Duration::from_secs(2));
        assert_eq!(watch.look(300), None);
        assert_eq!(watch.look(1_999), None);
        assert_eq!(watch.look(2_000), Some(Event::Stalled { age_ms: 2_000 }));
        assert_eq!(watch.look(2_500), None);
        assert_eq!(watch.look(9_000), None);
        assert_eq!(watch.look(100), Some(Event::Recovered { lasted_ms: 9_000 }));
        assert_eq!(watch.look(100), None);
        // A second stall is a new one.
        assert_eq!(watch.look(2_100), Some(Event::Stalled { age_ms: 2_100 }));
    }

    #[test]
    fn the_default_limit_is_the_build_s_own() {
        let mut watch = Watch::default();
        let limit = u64::try_from(STALL.as_millis()).expect("fits");
        assert_eq!(watch.look(limit - 1), None);
        assert_eq!(watch.look(limit), Some(Event::Stalled { age_ms: limit }));
        // The debug build's limit is the 100 ms of the plan.
        #[cfg(debug_assertions)]
        assert_eq!(limit, 100);
    }

    #[test]
    fn a_scope_names_the_work_and_gives_the_outer_one_back() {
        let outer = scope("outer");
        assert_eq!(what(), "outer");
        {
            let _inner = scope("inner");
            assert_eq!(what(), "inner");
        }
        assert_eq!(what(), "outer");
        drop(outer);
        assert_eq!(what(), "");
    }
}
