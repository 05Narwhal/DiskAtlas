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

//! The tabs of one window (y1 item 14). No GPUI types: the list, which one is active, and what
//! closing one does. What a tab remembers (`S`) is the caller's business.
//!
//! A window keeps one live set of views; the active tab's state lives in them, and every other
//! tab's lives in its snapshot here. Switching saves the live state into the leaving tab and
//! restores the arriving tab's snapshot.

/// A tab's identity: stable for its life, so an element id or an animation can follow it while
/// the tabs around it move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// One tab and what it remembers while it is not the active one.
#[derive(Debug)]
pub struct Tab<S> {
    id: TabId,
    snapshot: S,
}

impl<S> Tab<S> {
    /// This tab's identity.
    pub fn id(&self) -> TabId {
        self.id
    }

    /// What the tab remembers (stale for the active tab: its live state is in the views).
    pub fn snapshot(&self) -> &S {
        &self.snapshot
    }
}

/// What closing a tab leaves to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Closed {
    /// The id is not a tab here.
    Unknown,
    /// It was the only tab: the window closes.
    LastTab,
    /// A tab other than the active one went; the active tab is unchanged.
    Other,
    /// The active tab went; this one is active now and its snapshot is to be restored.
    Activated(TabId),
}

/// The tabs of a window, left to right, with one active. Never empty.
#[derive(Debug)]
pub struct Tabs<S> {
    tabs: Vec<Tab<S>>,
    active: usize,
    next_id: u64,
}

impl<S> Tabs<S> {
    /// One tab, active.
    pub fn new(first: S) -> Self {
        Self {
            tabs: vec![Tab {
                id: TabId(0),
                snapshot: first,
            }],
            active: 0,
            next_id: 1,
        }
    }

    /// The tabs, left to right.
    pub fn tabs(&self) -> &[Tab<S>] {
        &self.tabs
    }

    /// How many tabs there are (at least one).
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// The active tab's identity.
    pub fn active_id(&self) -> TabId {
        self.tabs.get(self.active).map_or(TabId(0), Tab::id)
    }

    /// The position of `id`, left to right.
    pub fn position(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// The tab with this identity.
    pub fn get(&self, id: TabId) -> Option<&Tab<S>> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Lets `change` update what every tab remembers (a disk was ejected or remounted).
    pub fn each_snapshot_mut(&mut self, mut change: impl FnMut(&mut S)) {
        for tab in &mut self.tabs {
            change(&mut tab.snapshot);
        }
    }

    /// Replaces what `id` remembers.
    pub fn store(&mut self, id: TabId, snapshot: S) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.snapshot = snapshot;
        }
    }

    /// Adds a tab right of the active one and makes it active. The caller stores the leaving
    /// tab's state first and restores the new one's after.
    pub fn open(&mut self, snapshot: S) -> TabId {
        let id = TabId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let at = self.active.saturating_add(1).min(self.tabs.len());
        self.tabs.insert(at, Tab { id, snapshot });
        self.active = at;
        id
    }

    /// Makes `id` the active tab. False when there is no such tab or it already is active.
    pub fn activate(&mut self, id: TabId) -> bool {
        match self.position(id) {
            Some(at) if at != self.active => {
                self.active = at;
                true
            }
            _ => false,
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the keys and the tab menu (W2, W3) call it")
    )]
    /// The tab `by` places from the active one, wrapping round the ends (Ctrl+Tab).
    pub fn neighbour(&self, by: isize) -> TabId {
        let len = self.tabs.len().max(1) as isize;
        let at = (self.active as isize).saturating_add(by).rem_euclid(len);
        self.tabs
            .get(at as usize)
            .map_or_else(|| self.active_id(), Tab::id)
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the keys and the tab menu (W2, W3) call it")
    )]
    /// The `n`th tab, counting from 0; the last one for any `n` past the end (Ctrl+9).
    pub fn nth(&self, n: usize) -> TabId {
        self.tabs
            .get(n)
            .or_else(|| self.tabs.last())
            .map_or_else(|| self.active_id(), Tab::id)
    }

    /// Closes `id`. Closing the active tab activates its right neighbour, or the left one when it
    /// was the last; closing one before the active tab keeps the same tab active.
    pub fn close(&mut self, id: TabId) -> Closed {
        let Some(at) = self.position(id) else {
            return Closed::Unknown;
        };
        if self.tabs.len() == 1 {
            return Closed::LastTab;
        }
        self.tabs.remove(at);
        if at < self.active {
            self.active = self.active.saturating_sub(1);
            Closed::Other
        } else if at > self.active {
            Closed::Other
        } else {
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
            Closed::Activated(self.active_id())
        }
    }

    /// Removes every tab but `keep`, which becomes active. Returns the identities removed; empty
    /// when `keep` is not a tab here. The caller restores `keep` when it was not active.
    pub fn close_others(&mut self, keep: TabId) -> Vec<TabId> {
        if self.position(keep).is_none() {
            return Vec::new();
        }
        let gone = self
            .tabs
            .iter()
            .filter(|tab| tab.id != keep)
            .map(Tab::id)
            .collect();
        self.tabs.retain(|tab| tab.id == keep);
        self.active = 0;
        gone
    }

    /// Removes every tab right of `of`. The active tab becomes `of` when it was one of them.
    /// Returns the identities removed.
    pub fn close_right(&mut self, of: TabId) -> Vec<TabId> {
        let Some(at) = self.position(of) else {
            return Vec::new();
        };
        let gone = self
            .tabs
            .iter()
            .skip(at.saturating_add(1))
            .map(Tab::id)
            .collect();
        self.tabs.truncate(at.saturating_add(1));
        self.active = self.active.min(at);
        gone
    }

    /// Takes `id` out of the tabs and returns what it remembered; `None` for the only tab or an
    /// unknown id. The caller captures the live state into the active tab first, and restores
    /// the neighbour when the tab taken was the active one (the second field is its identity).
    pub fn take(&mut self, id: TabId) -> Option<(S, Option<TabId>)> {
        let at = self.position(id)?;
        if self.tabs.len() == 1 {
            return None;
        }
        let was_active = at == self.active;
        let tab = self.tabs.remove(at);
        if was_active {
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
        } else if at < self.active {
            self.active = self.active.saturating_sub(1);
        }
        Some((tab.snapshot, was_active.then(|| self.active_id())))
    }

    /// Adds a tab at `at` (clamped) and makes it active.
    pub fn insert_at(&mut self, at: usize, snapshot: S) -> TabId {
        let id = TabId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, Tab { id, snapshot });
        self.active = at;
        id
    }

    /// Moves `id` to position `to` (clamped), keeping the active tab active.
    pub fn move_to(&mut self, id: TabId, to: usize) {
        let Some(from) = self.position(id) else {
            return;
        };
        let active = self.active_id();
        let tab = self.tabs.remove(from);
        let to = to.min(self.tabs.len());
        self.tabs.insert(to, tab);
        self.active = self.position(active).unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tabs 0..n by the ids they were given, tab 0 active.
    fn tabs(n: usize) -> Tabs<()> {
        let mut tabs = Tabs::new(());
        for _ in 1..n {
            tabs.open(());
        }
        tabs.activate(TabId(0));
        tabs
    }

    fn order(tabs: &Tabs<()>) -> Vec<u64> {
        tabs.tabs().iter().map(|tab| tab.id().0).collect()
    }

    #[test]
    fn closing_the_active_tab_activates_the_right_neighbour_else_the_left() {
        let mut t = tabs(3);
        t.activate(TabId(1));
        assert_eq!(t.close(TabId(1)), Closed::Activated(TabId(2)));
        assert_eq!(t.active_id(), TabId(2));
        // The last tab: the left neighbour takes over.
        assert_eq!(t.close(TabId(2)), Closed::Activated(TabId(0)));
        assert_eq!(order(&t), [0]);
    }

    #[test]
    fn closing_a_tab_before_the_active_one_keeps_it_active() {
        let mut t = tabs(4);
        t.activate(TabId(2));
        assert_eq!(t.close(TabId(0)), Closed::Other);
        assert_eq!(t.active_id(), TabId(2));
        assert_eq!(t.close(TabId(3)), Closed::Other);
        assert_eq!(t.active_id(), TabId(2));
        assert_eq!(order(&t), [1, 2]);
    }

    #[test]
    fn closing_the_last_tab_asks_to_close_the_window() {
        let mut t = tabs(1);
        assert_eq!(t.close(TabId(0)), Closed::LastTab);
        assert_eq!(t.len(), 1, "the tab stays: the caller closes the window");
        assert_eq!(t.close(TabId(99)), Closed::Unknown);
    }

    #[test]
    fn a_new_tab_opens_right_of_the_active_one_and_cycling_wraps() {
        let mut t = tabs(3);
        t.activate(TabId(0));
        let new = t.open(());
        assert_eq!(order(&t), [0, 3, 1, 2]);
        assert_eq!(t.active_id(), new);
        assert_eq!(t.neighbour(-2), TabId(2));
        assert_eq!(t.neighbour(3), TabId(0));
        assert_eq!(t.nth(0), TabId(0));
        assert_eq!(t.nth(8), TabId(2));
    }

    #[test]
    fn close_others_and_close_right_leave_the_named_tab() {
        let mut t = tabs(4);
        t.activate(TabId(3));
        assert_eq!(t.close_right(TabId(1)), [TabId(2), TabId(3)]);
        assert_eq!(
            t.active_id(),
            TabId(1),
            "the active tab was among those closed"
        );
        assert_eq!(t.close_others(TabId(0)), [TabId(1)]);
        assert_eq!(t.active_id(), TabId(0));
        assert!(t.close_others(TabId(7)).is_empty());
    }

    #[test]
    fn moving_a_tab_keeps_the_active_one_active() {
        let mut t = tabs(4);
        t.activate(TabId(1));
        t.move_to(TabId(3), 0);
        assert_eq!(order(&t), [3, 0, 1, 2]);
        assert_eq!(t.active_id(), TabId(1));
        t.move_to(TabId(1), 99);
        assert_eq!(order(&t), [3, 0, 2, 1]);
        assert_eq!(t.active_id(), TabId(1));
    }
    #[test]
    fn a_tab_taken_out_leaves_the_right_one_active() {
        let mut tabs = tabs(3);
        tabs.activate(TabId(1));
        assert_eq!(tabs.take(TabId(1)), Some(((), Some(TabId(2)))));
        assert_eq!(tabs.active_id(), TabId(2));
        // One before the active tab: the same tab stays active.
        assert_eq!(tabs.take(TabId(0)), Some(((), None)));
        assert_eq!(tabs.active_id(), TabId(2));
        // The only tab cannot leave the window.
        assert_eq!(tabs.take(TabId(2)), None);
        assert_eq!(tabs.take(TabId(9)), None);
    }

    #[test]
    fn an_adopted_tab_lands_where_asked_and_is_active() {
        let mut tabs = tabs(2);
        let id = tabs.insert_at(1, ());
        assert_eq!(tabs.position(id), Some(1));
        assert_eq!(tabs.active_id(), id);
        let end = tabs.insert_at(99, ());
        assert_eq!(tabs.position(end), Some(3));
    }
}
