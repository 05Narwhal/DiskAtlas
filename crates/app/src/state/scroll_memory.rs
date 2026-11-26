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

//! The scroll position of the folders a window showed lately (x9 item 20). No GPUI types.
//!
//! Coming back to a folder within [`KEEP`] restores where it was scrolled to; after that, or for a
//! folder not seen, the list starts at the top. At most [`CAP`] folders are remembered; the oldest
//! goes first.

use std::time::{Duration, Instant};

/// How long a folder's scroll position is kept.
pub const KEEP: Duration = Duration::from_secs(10 * 60);

/// How many folders are remembered.
pub const CAP: usize = 64;

/// Scroll offsets by folder, oldest first.
#[derive(Debug)]
pub struct ScrollMemory<K, V> {
    entries: Vec<(K, V, Instant)>,
}

impl<K: PartialEq, V: Copy> ScrollMemory<K, V> {
    /// Remembers nothing.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Notes that `key` was left scrolled to `offset` at `now`.
    pub fn leave(&mut self, key: K, offset: V, now: Instant) {
        self.entries.retain(|(k, _, _)| *k != key);
        self.entries.push((key, offset, now));
        if self.entries.len() > CAP {
            self.entries.remove(0);
        }
    }

    /// The offset `key` was left at, when that was within [`KEEP`] of `now`. An expired entry is
    /// dropped.
    pub fn arrive(&mut self, key: &K, now: Instant) -> Option<V> {
        let index = self.entries.iter().position(|(k, _, _)| k == key)?;
        let (_, offset, at) = self.entries.remove(index);
        (now.saturating_duration_since(at) <= KEEP).then_some(offset)
    }
}

impl<K: PartialEq, V: Copy> Default for ScrollMemory<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_within_the_window_and_forgets_after() {
        let t0 = Instant::now();
        let mut memory = ScrollMemory::new();
        memory.leave("a", 120, t0);
        memory.leave("b", 7, t0);
        assert_eq!(memory.arrive(&"a", t0 + Duration::from_secs(60)), Some(120));
        // An entry is used once: the folder is shown again, so it will be left again.
        assert_eq!(memory.arrive(&"a", t0 + Duration::from_secs(61)), None);
        assert_eq!(
            memory.arrive(&"b", t0 + KEEP + Duration::from_secs(1)),
            None
        );
        assert_eq!(memory.arrive(&"c", t0), None);
    }

    #[test]
    fn the_cap_drops_the_oldest() {
        let t0 = Instant::now();
        let mut memory = ScrollMemory::new();
        for i in 0..=CAP {
            memory.leave(i, i as u32, t0);
        }
        assert_eq!(memory.entries.len(), CAP);
        assert_eq!(memory.arrive(&0, t0), None);
        assert_eq!(memory.arrive(&CAP, t0), Some(CAP as u32));
    }
}
