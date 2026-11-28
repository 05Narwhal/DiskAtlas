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

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::App;

/// How often the UI thread stamps the clock.
const BEAT: Duration = Duration::from_millis(250);

/// How often the watcher thread looks.
const LOOK: Duration = Duration::from_millis(500);

/// No stamp for this long is a stall.
const STALL: Duration = Duration::from_secs(2);

/// Milliseconds since the first call, as the clock both sides share.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The last stamp of the UI thread, in [`now_ms`].
static LAST_BEAT: AtomicU64 = AtomicU64::new(0);

/// What the watcher found on one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The UI thread has not stamped for `age_ms`; said once per stall.
    Stalled { age_ms: u64 },
    /// It stamps again after a stall of about `lasted_ms`.
    Recovered { lasted_ms: u64 },
}

/// The watcher's memory between looks.
#[derive(Debug, Default)]
pub struct Watch {
    /// The longest age seen in the stall that is going on.
    stalled: Option<u64>,
}

impl Watch {
    /// One look: the time since the UI thread's last stamp.
    pub fn look(&mut self, age_ms: u64) -> Option<Event> {
        let limit = u64::try_from(STALL.as_millis()).unwrap_or(u64::MAX);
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
        let mut watch = Watch::default();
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
}
