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

//! Where the user is: the current folder, the path walked to it, and back/forward history.

use std::collections::HashMap;
use std::sync::Arc;

use disk_atlas_lib::fs::{FileSystem, NodeId, NodeKind};
use gpui::{Context, EventEmitter, SharedString};

use super::sources::{Source, SourceId};

/// The oldest history entries are dropped beyond this many.
const HISTORY_CAP: usize = 200;

/// One step of a path: a folder and the name it was reached by.
#[derive(Clone)]
pub struct Crumb {
    /// The folder.
    pub node: NodeId,
    /// Its name, for the breadcrumb.
    pub name: SharedString,
}

/// A folder the app can show: a source and the path walked from its root. `crumbs` is never empty.
#[derive(Clone)]
pub struct Location {
    source: SourceId,
    fs: Arc<dyn FileSystem>,
    crumbs: Arc<[Crumb]>,
    /// A copy of the last crumb, so `node` and `name` need no fallible lookup.
    current: Crumb,
    /// For the inside of an archive: the host folder holding the archive file. The breadcrumb
    /// shows its path before the archive's own, and Up from the archive's root goes there.
    outer: Option<Arc<Location>>,
}

impl Location {
    /// The top of a source.
    pub fn root(source: &Source) -> Self {
        let current = Crumb {
            node: source.fs.root(),
            name: source.label.clone(),
        };
        Self {
            source: source.id,
            fs: Arc::clone(&source.fs),
            crumbs: Arc::from(vec![current.clone()]),
            current,
            outer: None,
        }
    }

    /// The top of the archive `source`, opened from the host folder `outer`.
    pub fn archive_root(source: &Source, outer: Location) -> Self {
        Self {
            outer: Some(Arc::new(outer)),
            ..Self::root(source)
        }
    }

    /// The host folder holding the archive this location is inside, if it is inside one.
    pub fn outer(&self) -> Option<&Location> {
        self.outer.as_deref()
    }

    /// How many breadcrumb segments come before this location's own path (the host path of the
    /// archive file).
    pub fn outer_depth(&self) -> usize {
        self.outer.as_ref().map_or(0, |outer| {
            outer.crumbs.len().saturating_add(outer.outer_depth())
        })
    }

    /// The names of every breadcrumb segment: the host path, then the archive, then the folders
    /// inside it.
    pub fn flat_names(&self) -> Vec<SharedString> {
        let mut names = self
            .outer
            .as_ref()
            .map_or_else(Vec::new, |o| o.flat_names());
        names.extend(self.crumbs.iter().map(|crumb| crumb.name.clone()));
        names
    }

    /// The source this folder belongs to.
    pub fn source(&self) -> SourceId {
        self.source
    }

    /// The source's filesystem.
    pub fn fs(&self) -> &Arc<dyn FileSystem> {
        &self.fs
    }

    /// The path from the source's root to this folder, root first.
    pub fn crumbs(&self) -> &[Crumb] {
        &self.crumbs
    }

    /// The names of the folders below the source's top folder, outermost first (the first
    /// crumb is the top folder itself).
    pub fn path_names(&self) -> Vec<String> {
        self.crumbs
            .iter()
            .skip(1)
            .map(|crumb| crumb.name.to_string())
            .collect()
    }

    /// The folder itself.
    pub fn node(&self) -> NodeId {
        self.current.node
    }

    /// The folder's name.
    pub fn name(&self) -> &SharedString {
        &self.current.name
    }

    /// The folder `node`, one step below this one.
    pub fn child(&self, node: NodeId, name: impl Into<SharedString>) -> Self {
        let current = Crumb {
            node,
            name: name.into(),
        };
        let crumbs = self
            .crumbs
            .iter()
            .cloned()
            .chain(std::iter::once(current.clone()))
            .collect();
        Self {
            source: self.source,
            fs: Arc::clone(&self.fs),
            crumbs,
            current,
            outer: self.outer.clone(),
        }
    }

    /// The folder at the end of `crumbs`, a path from the root of this location's source. Same
    /// source and filesystem as `self`; `None` when `crumbs` is empty.
    pub fn with_crumbs(&self, crumbs: Vec<Crumb>) -> Option<Self> {
        let current = crumbs.last()?.clone();
        Some(Self {
            source: self.source,
            fs: Arc::clone(&self.fs),
            crumbs: Arc::from(crumbs),
            current,
            outer: self.outer.clone(),
        })
    }

    /// The folder above, or `None` at the root. The root of an archive has the host folder that
    /// holds the archive file above it.
    pub fn parent(&self) -> Option<Self> {
        match self.crumbs.len().checked_sub(2) {
            Some(depth) => self.ancestor(depth),
            None => self.outer.as_deref().cloned(),
        }
    }

    /// The folder at `depth` on the path (0 is the root), or `None` when the path is not that deep.
    pub fn ancestor(&self, depth: usize) -> Option<Self> {
        let path = self.crumbs.get(..=depth)?;
        let current = path.last()?.clone();
        Some(Self {
            source: self.source,
            fs: Arc::clone(&self.fs),
            crumbs: Arc::from(path),
            current,
            outer: self.outer.clone(),
        })
    }

    /// True when both name the same folder of the same source.
    pub fn same_folder(&self, other: &Self) -> bool {
        self.source == other.source && self.current.node == other.current.node
    }
}

/// What a move produced: where we are now and which row name the list should put its cursor on.
pub struct Arrival {
    /// The folder now shown. The view reads it from `Navigation::current`; the tests read it here.
    #[cfg_attr(not(test), expect(dead_code, reason = "read by the history tests"))]
    pub location: Location,
    /// The row to put the cursor on, if the move implies one.
    pub focus: Option<SharedString>,
}

/// Back/forward history. Pure logic, no GPUI state.
#[derive(Default)]
pub struct History {
    entries: Vec<Location>,
    index: usize,
}

impl History {
    /// An empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// The folder shown now.
    pub fn current(&self) -> Option<&Location> {
        self.entries.get(self.index)
    }

    /// True when there is an earlier entry.
    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    /// True when there is a later entry.
    pub fn can_go_forward(&self) -> bool {
        self.index.saturating_add(1) < self.entries.len()
    }

    /// True when the current folder has a parent.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no Up button yet; the history tests use it")
    )]
    pub fn can_go_up(&self) -> bool {
        self.current().is_some_and(|here| here.parent().is_some())
    }

    /// Swaps the top of the source `to` names, wherever the history holds it, for `to`: the
    /// source got a new filesystem (an encrypted volume was unlocked) and its old root reads
    /// nothing. The arrival is `Some` when the folder shown now was one of them.
    pub fn replace_root(&mut self, to: &Location) -> Option<Arrival> {
        let mut shown = false;
        for (index, entry) in self.entries.iter_mut().enumerate() {
            if entry.source == to.source && entry.crumbs.len() == 1 {
                *entry = to.clone();
                shown |= index == self.index;
            }
        }
        shown.then(|| Arrival {
            location: to.clone(),
            focus: None,
        })
    }

    /// Points every entry of the source `source` at the filesystem `fs`, keeping its path: the
    /// source was mounted again (writing was turned on or off) and its node ids are the same.
    /// The arrival is `Some` when the folder shown now is one of them.
    pub fn swap_fs(&mut self, source: SourceId, fs: &Arc<dyn FileSystem>) -> Option<Arrival> {
        let mut shown = false;
        for (index, entry) in self.entries.iter_mut().enumerate() {
            if entry.source == source {
                entry.fs = Arc::clone(fs);
                shown |= index == self.index;
            }
        }
        let location = self.current().filter(|_| shown)?.clone();
        Some(Arrival {
            location,
            focus: None,
        })
    }

    /// The names below the root of each entry of `source`, each path once: what
    /// [`Self::rebase`] needs found in a filesystem with new node ids.
    pub fn name_paths(&self, source: SourceId) -> Vec<Vec<SharedString>> {
        let mut paths: Vec<Vec<SharedString>> = Vec::new();
        for entry in self.entries.iter().filter(|entry| entry.source == source) {
            let names = below_root(entry);
            if !paths.contains(&names) {
                paths.push(names);
            }
        }
        paths
    }

    /// Points every entry of `source` at `fs`, whose node ids are not the old ones (a
    /// SquashFS or cramfs image under write was mounted again): each entry's folder is the one
    /// `found` (from [`resolve_names`]) gives for its names, or its deepest folder still there,
    /// or the root. The arrival is `Some` when the folder shown now is one of them.
    pub fn rebase(
        &mut self,
        source: SourceId,
        fs: &Arc<dyn FileSystem>,
        found: &HashMap<Vec<SharedString>, Vec<NodeId>>,
    ) -> Option<Arrival> {
        let mut shown = false;
        for (index, entry) in self.entries.iter_mut().enumerate() {
            if entry.source != source {
                continue;
            }
            let names = below_root(entry);
            let ids = found.get(&names).map_or(&[][..], Vec::as_slice);
            let Some(top) = entry.crumbs.first() else {
                continue;
            };
            let mut crumbs = vec![Crumb {
                node: fs.root(),
                name: top.name.clone(),
            }];
            crumbs.extend(ids.iter().zip(&names).map(|(&node, name)| Crumb {
                node,
                name: name.clone(),
            }));
            entry.fs = Arc::clone(fs);
            if let Some(moved) = entry.with_crumbs(crumbs) {
                *entry = moved;
            }
            shown |= index == self.index;
        }
        let location = self.current().filter(|_| shown)?.clone();
        Some(Arrival {
            location,
            focus: None,
        })
    }

    /// Goes to `to`, dropping any forward entries. `None` (and no change) when `to` is the folder
    /// already shown.
    pub fn navigate(&mut self, to: Location) -> Option<Arrival> {
        self.push(to, None)
    }

    /// Goes to the parent folder. The focus is the name of the folder just left.
    pub fn go_up(&mut self) -> Option<Arrival> {
        let here = self.current()?;
        let focus = here.name().clone();
        let parent = here.parent()?;
        self.push(parent, Some(focus))
    }

    /// Goes to the crumb at `depth`. The focus is the name of the crumb below it on the old path.
    /// `None` when `depth` is the current depth or out of range.
    pub fn go_to_crumb(&mut self, depth: usize) -> Option<Arrival> {
        let here = self.current()?;
        let below = depth.saturating_add(1);
        let focus = here.crumbs().get(below)?.name.clone();
        let target = here.ancestor(depth)?;
        self.push(target, Some(focus))
    }

    /// Goes to the segment at `depth` of the whole breadcrumb (see [`Location::flat_names`]):
    /// a segment of the host path of an archive goes to that host folder, one of the archive's
    /// own path to that folder inside it.
    pub fn go_to_flat(&mut self, depth: usize) -> Option<Arrival> {
        let here = self.current()?;
        let offset = here.outer_depth();
        let Some(inner) = depth.checked_sub(offset) else {
            let outer = here.outer()?;
            let host_depth = depth.checked_sub(outer.outer_depth())?;
            let focus = match outer.crumbs().get(host_depth.saturating_add(1)) {
                Some(crumb) => crumb.name.clone(),
                None => here.crumbs().first()?.name.clone(),
            };
            let target = outer.ancestor(host_depth)?;
            return self.push(target, Some(focus));
        };
        self.go_to_crumb(inner)
    }

    /// Steps back in history.
    pub fn go_back(&mut self) -> Option<Arrival> {
        let index = self.index.checked_sub(1)?;
        self.move_to(index)
    }

    /// Steps forward in history.
    pub fn go_forward(&mut self) -> Option<Arrival> {
        let index = self.index.checked_add(1)?;
        self.move_to(index)
    }

    fn move_to(&mut self, index: usize) -> Option<Arrival> {
        let location = self.entries.get(index)?.clone();
        self.index = index;
        Some(Arrival {
            location,
            focus: None,
        })
    }

    fn push(&mut self, to: Location, focus: Option<SharedString>) -> Option<Arrival> {
        if self.current().is_some_and(|here| here.same_folder(&to)) {
            return None;
        }
        // Keep the current entry, drop everything after it.
        self.entries.truncate(self.index.saturating_add(1));
        self.entries.push(to.clone());
        if self.entries.len() > HISTORY_CAP {
            self.entries.remove(0);
        }
        self.index = self.entries.len().saturating_sub(1);
        Some(Arrival {
            location: to,
            focus,
        })
    }
}

impl Arrival {
    /// The same arrival without a row to select: going up lands on the folder as it is, with
    /// nothing selected (x9 item 12).
    fn unfocused(self) -> Self {
        Self {
            focus: None,
            ..self
        }
    }
}

/// A window tab's place and history, kept while another tab is shown (y1 item 14).
#[derive(Clone, Default)]
pub struct NavSnapshot {
    entries: Vec<Location>,
    index: usize,
}

impl NavSnapshot {
    /// The folder this history shows.
    pub fn current(&self) -> Option<&Location> {
        self.entries.get(self.index)
    }

    /// Brings the history up to date with the sources: an entry whose source is gone is dropped
    /// (an ejected disk, a closed archive), and one whose filesystem is not the source's current
    /// one (writing was turned on or off) is pointed at the new one, keeping its path. `fs_of`
    /// names a source's current filesystem.
    pub fn refresh(&mut self, fs_of: impl Fn(SourceId) -> Option<Arc<dyn FileSystem>>) {
        self.retain_sources(|id| fs_of(id).is_some());
        for entry in &mut self.entries {
            if let Some(fs) = fs_of(entry.source())
                && !Arc::ptr_eq(&entry.fs, &fs)
            {
                entry.fs = fs;
            }
        }
    }

    /// Drops the entries whose source `keep` rejects. The shown entry stays shown when it is
    /// kept; otherwise the nearest kept entry before it, else the first one after it, takes its
    /// place.
    pub fn retain_sources(&mut self, keep: impl Fn(SourceId) -> bool) {
        let kept: Vec<bool> = self
            .entries
            .iter()
            .map(|entry| keep(entry.source()))
            .collect();
        let before = kept.iter().take(self.index).filter(|kept| **kept).count();
        let shown_kept = kept.get(self.index).copied().unwrap_or(false);
        let mut flags = kept.into_iter();
        self.entries.retain(|_| flags.next().unwrap_or(false));
        let at = if shown_kept {
            before
        } else {
            before.saturating_sub(1)
        };
        self.index = at.min(self.entries.len().saturating_sub(1));
    }

    /// True when no folder is left in the history.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The current folder changed.
pub enum NavigationEvent {
    /// A move happened. `focus` is the row name the list should put its cursor on.
    Changed {
        /// The row to put the cursor on, if any.
        focus: Option<SharedString>,
    },
}

impl EventEmitter<NavigationEvent> for Navigation {}

/// The entity every input goes through to change the folder.
pub struct Navigation {
    /// Counts folder lookups and the moves that make an unfinished one unwanted.
    walks: u64,
    history: History,
    /// Counts [`Self::rebase`] calls: only the last one's lookups are used.
    rebases: u64,
}

/// The crumb names of `entry` below its root.
fn below_root(entry: &Location) -> Vec<SharedString> {
    entry
        .crumbs
        .iter()
        .skip(1)
        .map(|crumb| crumb.name.clone())
        .collect()
}

/// Finds each path of folder names (below the root) in `fs` as far as it goes: the ids of the
/// folders found, in order; the first name that is missing or not a folder ends it. Paths
/// that share a start look it up once. Blocking: for a background executor.
pub fn resolve_names(
    fs: &dyn FileSystem,
    paths: &[Vec<SharedString>],
) -> HashMap<Vec<SharedString>, Vec<NodeId>> {
    let mut known: HashMap<Vec<SharedString>, Option<NodeId>> = HashMap::new();
    let mut found = HashMap::new();
    for path in paths {
        let mut ids = Vec::new();
        let mut at = fs.root();
        let mut prefix = Vec::new();
        for name in path {
            prefix.push(name.clone());
            let next = *known.entry(prefix.clone()).or_insert_with(|| {
                fs.lookup(at, name).ok().flatten().filter(|&node| {
                    fs.metadata(node)
                        .is_ok_and(|meta| meta.kind == NodeKind::Directory)
                })
            });
            let Some(node) = next else {
                break;
            };
            ids.push(node);
            at = node;
        }
        found.insert(path.clone(), ids);
    }
    found
}

impl Navigation {
    /// No location yet.
    pub fn new() -> Self {
        Self {
            walks: 0,
            history: History::new(),
            rebases: 0,
        }
    }

    /// The folder shown now.
    pub fn current(&self) -> Option<&Location> {
        self.history.current()
    }

    /// True when Back would do something.
    pub fn can_go_back(&self) -> bool {
        self.history.can_go_back()
    }

    /// True when Forward would do something.
    pub fn can_go_forward(&self) -> bool {
        self.history.can_go_forward()
    }

    /// The place and history now, to be put back with [`Self::restore`].
    pub fn snapshot(&self) -> NavSnapshot {
        NavSnapshot {
            entries: self.history.entries.clone(),
            index: self.history.index,
        }
    }

    /// Drops the entries on the sources `gone` from the history: an eject closes them. When the
    /// folder shown was one, the nearest kept one takes its place; with none left the history is
    /// empty and the caller shows a start place.
    pub fn forget_sources(&mut self, gone: &[SourceId], cx: &mut Context<Self>) {
        let shown = self.current().map(Location::source);
        let mut snapshot = self.snapshot();
        snapshot.retain_sources(|id| !gone.contains(&id));
        self.history.entries = snapshot.entries;
        self.history.index = snapshot.index;
        if shown.is_some_and(|id| gone.contains(&id)) {
            let location = self.current().cloned();
            Self::arrived(
                location.map(|location| Arrival {
                    location,
                    focus: None,
                }),
                cx,
            );
        }
    }

    /// Shows the place and history of `snapshot` (another tab's), with one change event and no
    /// new history entry; the cursor goes to the row named `focus`. An empty snapshot clears the
    /// history: the caller navigates to a start place right after.
    pub fn restore(
        &mut self,
        snapshot: NavSnapshot,
        focus: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        // Another tab's place: a lookup begun for the one shown before is not for this one.
        self.walks = self.walks.wrapping_add(1);
        if snapshot.entries.is_empty() {
            self.history = History::new();
            cx.notify();
            return;
        }
        let index = snapshot.index.min(snapshot.entries.len().saturating_sub(1));
        let location = snapshot.entries.get(index).cloned();
        self.history.entries = snapshot.entries;
        self.history.index = index;
        Self::arrived(location.map(|location| Arrival { location, focus }), cx);
    }

    /// Puts the new root of a source in the place of its old one, shown or in the history, and
    /// reloads when it was shown (an encrypted volume was unlocked).
    pub fn replace_root(&mut self, to: &Location, cx: &mut Context<Self>) {
        let arrival = self.history.replace_root(to);
        Self::arrived(arrival, cx);
    }

    /// Points the history at the new filesystem of `source` and reloads when it was shown.
    pub fn swap_fs(&mut self, source: SourceId, fs: &Arc<dyn FileSystem>, cx: &mut Context<Self>) {
        let arrival = self.history.swap_fs(source, fs);
        Self::arrived(arrival, cx);
    }

    /// Points the history at the new filesystem of `source`, whose node ids are new, finding
    /// each folder again by its names ([`History::rebase`]), and reloads when it was shown.
    /// The names are looked up on the background executor; until then the window keeps the
    /// old filesystem.
    pub fn rebase(&mut self, source: SourceId, fs: &Arc<dyn FileSystem>, cx: &mut Context<Self>) {
        let paths = self.history.name_paths(source);
        self.rebases = self.rebases.wrapping_add(1);
        let rebase = self.rebases;
        let fs = Arc::clone(fs);
        cx.spawn(async move |this, cx| {
            let lookup = Arc::clone(&fs);
            let found = cx
                .background_executor()
                .spawn(async move { resolve_names(lookup.as_ref(), &paths) })
                .await;
            this.update(cx, |this, cx| {
                if this.rebases == rebase {
                    let arrival = this.history.rebase(source, &fs, &found);
                    Self::arrived(arrival, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// A folder is about to be looked up off the UI thread. It may be shown when it is found
    /// only while [`Self::walk_is_current`] still says so for the number returned.
    pub fn begin_walk(&mut self) -> u64 {
        self.walks = self.walks.wrapping_add(1);
        self.walks
    }

    /// False once a later lookup began, the tab changed, or the view left the folder it showed.
    pub fn walk_is_current(&self, walk: u64) -> bool {
        self.walks == walk
    }

    /// Tells of a move. Leaving a folder that was shown drops a lookup still under way; filling an
    /// empty view (`left` false) does not, so the first drive to appear cannot cancel the start
    /// folder.
    fn moved(&mut self, left: bool, arrival: Option<Arrival>, cx: &mut Context<Self>) {
        if left && arrival.is_some() {
            self.walks = self.walks.wrapping_add(1);
        }
        Self::arrived(arrival, cx);
    }

    /// Goes to `to`.
    pub fn navigate(&mut self, to: Location, cx: &mut Context<Self>) {
        let left = self.history.current().is_some();
        let arrival = self.history.navigate(to);
        self.moved(left, arrival, cx);
    }

    /// Goes to `to` with the cursor on the row named `focus`, the way [`Self::go_up`] lands on the
    /// folder just left. Nothing happens when `to` is the folder already shown.
    pub fn navigate_focus(
        &mut self,
        to: Location,
        focus: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let left = self.history.current().is_some();
        let arrival = self.history.push(to, focus);
        self.moved(left, arrival, cx);
    }

    /// Opens a folder inside the current one. Does nothing with no current location.
    pub fn open_child(
        &mut self,
        node: NodeId,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(to) = self.history.current().map(|here| here.child(node, name)) else {
            return;
        };
        self.navigate(to, cx);
    }

    /// Goes to the parent folder.
    pub fn go_up(&mut self, cx: &mut Context<Self>) {
        let arrival = self.history.go_up();
        self.moved(true, arrival.map(Arrival::unfocused), cx);
    }

    /// Goes to the crumb at `depth` of the current path.
    pub fn go_to_crumb(&mut self, depth: usize, cx: &mut Context<Self>) {
        let arrival = self.history.go_to_crumb(depth);
        self.moved(true, arrival.map(Arrival::unfocused), cx);
    }

    /// Goes to the segment at `depth` of the whole breadcrumb, archive path included.
    pub fn go_to_flat_crumb(&mut self, depth: usize, cx: &mut Context<Self>) {
        let arrival = self.history.go_to_flat(depth);
        self.moved(true, arrival.map(Arrival::unfocused), cx);
    }

    /// Steps back in history.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let arrival = self.history.go_back();
        self.moved(true, arrival, cx);
    }

    /// Steps forward in history.
    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        let arrival = self.history.go_forward();
        self.moved(true, arrival, cx);
    }

    fn arrived(arrival: Option<Arrival>, cx: &mut Context<Self>) {
        if let Some(arrival) = arrival {
            cx.emit(NavigationEvent::Changed {
                focus: arrival.focus,
            });
            cx.notify();
        }
    }
}

impl Default for Navigation {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sources::{Availability, SourceGroup, SourceKind};
    use disk_atlas_lib::fs::native::NativeFs;

    // `VolumeInfo` is `#[non_exhaustive]`, so a fake `FileSystem` cannot be written outside the
    // engine crate. A real `NativeFs` over the temp folder does the same job: `Location` and
    // `History` only compare node ids and never call the filesystem.
    fn source(n: u32) -> Source {
        let fs = NativeFs::new(std::env::temp_dir(), "test").expect("temp dir opens");
        Source {
            id: SourceId::for_test(n),
            group: SourceGroup::ThisComputer,
            label: SharedString::from(format!("source{n}")),
            format: None,
            fs: Arc::new(fs),
            kind: SourceKind::Host,
            availability: Availability::Browsable,
            system: None,
            role: None,
            snapshot: None,
        }
    }

    /// source1 > a > b > c, with node ids 10, 11, 12 for a, b, c.
    fn deep() -> Location {
        Location::root(&source(1))
            .child(NodeId(10), "a")
            .child(NodeId(11), "b")
            .child(NodeId(12), "c")
    }

    fn names(location: &Location) -> Vec<String> {
        location
            .crumbs()
            .iter()
            .map(|crumb| crumb.name.to_string())
            .collect()
    }

    #[test]
    fn a_snapshot_drops_the_entries_of_a_gone_source_and_keeps_the_place() {
        let mut history = History::new();
        history.navigate(Location::root(&source(1)));
        history.navigate(Location::root(&source(2)));
        history.navigate(Location::root(&source(1)).child(NodeId(10), "a"));
        let mut snapshot = NavSnapshot {
            entries: history.entries.clone(),
            index: history.index,
        };
        // The shown entry (source 1, "a") is kept; source 2's is not.
        snapshot.retain_sources(|id| id == SourceId::for_test(1));
        assert_eq!(snapshot.entries.len(), 2);
        assert_eq!(snapshot.current().unwrap().name().as_ref(), "a");
        // The shown entry's source goes: the nearest earlier entry takes its place.
        snapshot.retain_sources(|_| false);
        assert!(snapshot.is_empty());
        assert!(snapshot.current().is_none());
    }

    /// A source over a scratch folder holding `a/b/c`, and the folder.
    fn tree_source(tag: &str) -> (Source, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("atlas-nav-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a").join("b").join("c")).unwrap();
        let mut src = source(1);
        src.fs = Arc::new(NativeFs::new(dir.clone(), "test").unwrap());
        (src, dir)
    }

    #[test]
    fn a_rebase_finds_every_entry_again_by_its_names() {
        let (src, dir) = tree_source("rebase");
        let mut history = History::new();
        // Ids of another filesystem (a view the image had before): only the names are right.
        let old = Location::root(&src)
            .child(NodeId(1 << 62 | 5), "a")
            .child(NodeId(1 << 62 | 6), "b");
        history.navigate(old.clone());
        history.navigate(old.child(NodeId(1 << 62 | 7), "c"));
        let paths = history.name_paths(src.id);
        assert_eq!(paths.len(), 2);
        let found = resolve_names(src.fs.as_ref(), &paths);
        let arrival = history.rebase(src.id, &src.fs, &found);
        assert!(arrival.is_some(), "the shown folder is rebased");
        let here = history.current().unwrap();
        assert_eq!(names(here), ["source1", "a", "b", "c"]);
        let fs = &src.fs;
        let a = fs.lookup(fs.root(), "a").unwrap().unwrap();
        let b = fs.lookup(a, "b").unwrap().unwrap();
        let c = fs.lookup(b, "c").unwrap().unwrap();
        let ids: Vec<NodeId> = here.crumbs().iter().map(|crumb| crumb.node).collect();
        assert_eq!(ids, [fs.root(), a, b, c]);
        // Back is rebased too.
        history.go_back().unwrap();
        assert_eq!(history.current().unwrap().node(), b);

        // A folder renamed away: the entries stop at the deepest folder still there.
        std::fs::rename(dir.join("a").join("b"), dir.join("a").join("x")).unwrap();
        let found = resolve_names(src.fs.as_ref(), &history.name_paths(src.id));
        history.rebase(src.id, &src.fs, &found);
        assert_eq!(names(history.current().unwrap()), ["source1", "a"]);
        assert_eq!(history.current().unwrap().node(), a);
        // A file where a folder was is no folder.
        std::fs::remove_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a"), b"not a folder").unwrap();
        let found = resolve_names(src.fs.as_ref(), &history.name_paths(src.id));
        history.rebase(src.id, &src.fs, &found);
        assert_eq!(names(history.current().unwrap()), ["source1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn name_now(history: &History) -> String {
        history.current().unwrap().name().to_string()
    }

    #[test]
    fn location_root_child_parent_ancestor() {
        let src = source(1);
        let root = Location::root(&src);
        assert_eq!(root.crumbs().len(), 1);
        assert_eq!(root.node(), src.fs.root());
        assert_eq!(root.name().as_ref(), "source1");
        assert_eq!(root.source(), src.id);
        assert!(root.parent().is_none());

        let c = deep();
        assert_eq!(names(&c), ["source1", "a", "b", "c"]);
        assert_eq!(c.node(), NodeId(12));
        assert_eq!(c.name().as_ref(), "c");

        let b = c.parent().unwrap();
        assert_eq!(names(&b), ["source1", "a", "b"]);
        assert_eq!(b.node(), NodeId(11));
        assert_eq!(c.ancestor(0).unwrap().node(), src.fs.root());
        assert_eq!(c.ancestor(1).unwrap().name().as_ref(), "a");
        assert_eq!(c.ancestor(3).unwrap().node(), NodeId(12));
        assert!(c.ancestor(4).is_none());
        assert!(c.ancestor(usize::MAX).is_none());
    }

    #[test]
    fn location_same_folder() {
        let c = deep();
        assert!(c.same_folder(&c.clone()));
        assert!(c.same_folder(&c.parent().unwrap().child(NodeId(12), "renamed")));
        assert!(!c.same_folder(&c.parent().unwrap()));
        // Same node ids, different source.
        let other = Location::root(&source(2))
            .child(NodeId(10), "a")
            .child(NodeId(11), "b")
            .child(NodeId(12), "c");
        assert!(!c.same_folder(&other));
    }

    #[test]
    fn navigate_back_forward_round_trip() {
        let root = Location::root(&source(1));
        let a = root.child(NodeId(10), "a");
        let b = a.child(NodeId(11), "b");
        let mut history = History::new();
        assert!(history.current().is_none());
        assert!(!history.can_go_back() && !history.can_go_forward() && !history.can_go_up());
        assert!(history.go_back().is_none());
        assert!(history.go_forward().is_none());
        assert!(history.go_up().is_none());

        assert!(history.navigate(root).unwrap().focus.is_none());
        assert!(!history.can_go_back() && !history.can_go_up());
        history.navigate(a);
        history.navigate(b);
        assert_eq!(name_now(&history), "b");
        assert!(history.can_go_back() && !history.can_go_forward() && history.can_go_up());

        let arrival = history.go_back().unwrap();
        assert!(arrival.focus.is_none());
        assert_eq!(arrival.location.name().as_ref(), "a");
        assert!(history.can_go_forward());
        assert_eq!(history.go_back().unwrap().location.crumbs().len(), 1);
        assert!(!history.can_go_back());
        assert!(history.go_back().is_none());

        assert_eq!(history.go_forward().unwrap().location.name().as_ref(), "a");
        let arrival = history.go_forward().unwrap();
        assert!(arrival.focus.is_none());
        assert_eq!(arrival.location.name().as_ref(), "b");
        assert!(history.go_forward().is_none());
    }

    #[test]
    fn navigating_after_back_drops_forward_entries() {
        let root = Location::root(&source(1));
        let a = root.child(NodeId(10), "a");
        let b = a.child(NodeId(11), "b");
        let x = root.child(NodeId(20), "x");
        let mut history = History::new();
        history.navigate(root);
        history.navigate(a);
        history.navigate(b);
        history.go_back();
        history.go_back();
        assert!(history.can_go_forward());
        history.navigate(x);
        assert!(!history.can_go_forward());
        assert_eq!(name_now(&history), "x");
        assert_eq!(history.go_back().unwrap().location.crumbs().len(), 1);
    }

    #[test]
    fn navigating_to_the_folder_shown_changes_nothing() {
        let root = Location::root(&source(1));
        let a = root.child(NodeId(10), "a");
        let mut history = History::new();
        history.navigate(root.clone());
        history.navigate(a.clone());
        history.go_back();
        assert!(history.can_go_forward());
        assert!(history.navigate(root).is_none());
        // The forward entry survived.
        assert!(history.can_go_forward());
        assert_eq!(history.go_forward().unwrap().location.name().as_ref(), "a");
        assert!(history.navigate(a).is_none());
    }

    #[test]
    fn go_up_focuses_the_folder_left() {
        let mut history = History::new();
        history.navigate(deep());
        let arrival = history.go_up().unwrap();
        assert_eq!(arrival.focus.as_ref().map(SharedString::as_str), Some("c"));
        assert_eq!(arrival.location.name().as_ref(), "b");
        assert!(history.can_go_back());
        assert!(history.go_up().is_some());
        assert!(history.go_up().is_some());
        assert!(!history.can_go_up());
        assert!(history.go_up().is_none());
        // Up is an ordinary navigation: Back returns to the folder we came from.
        assert_eq!(history.go_back().unwrap().location.name().as_ref(), "a");
    }

    #[test]
    fn go_to_crumb_focus_and_none_cases() {
        let mut history = History::new();
        history.navigate(deep());
        // Current depth and beyond: nothing.
        assert!(history.go_to_crumb(3).is_none());
        assert!(history.go_to_crumb(4).is_none());
        assert!(history.go_to_crumb(usize::MAX).is_none());
        assert_eq!(name_now(&history), "c");

        let arrival = history.go_to_crumb(1).unwrap();
        assert_eq!(arrival.focus.as_ref().map(SharedString::as_str), Some("b"));
        assert_eq!(arrival.location.name().as_ref(), "a");
        assert!(!history.can_go_forward());
        // Back returns to the deep folder.
        assert_eq!(history.go_back().unwrap().location.name().as_ref(), "c");

        let arrival = history.go_to_crumb(0).unwrap();
        assert_eq!(arrival.focus.as_ref().map(SharedString::as_str), Some("a"));
        assert!(!history.can_go_up());
        assert!(history.go_to_crumb(0).is_none());
    }

    #[test]
    fn location_with_crumbs() {
        let here = deep();
        assert!(here.with_crumbs(Vec::new()).is_none());
        let root = here.crumbs()[0].clone();
        let path = vec![
            root.clone(),
            Crumb {
                node: NodeId(40),
                name: "x".into(),
            },
            Crumb {
                node: NodeId(41),
                name: "y".into(),
            },
        ];
        let there = here.with_crumbs(path).unwrap();
        assert_eq!(there.source(), here.source());
        assert!(Arc::ptr_eq(there.fs(), here.fs()));
        assert_eq!(names(&there), ["source1", "x", "y"]);
        assert_eq!(there.node(), NodeId(41));
        assert_eq!(there.name().as_ref(), "y");
        assert_eq!(there.parent().unwrap().node(), NodeId(40));
        // A path of the root alone is the root.
        let top = here.with_crumbs(vec![root]).unwrap();
        assert!(top.same_folder(&here.ancestor(0).unwrap()));
        assert_eq!(top.crumbs().len(), 1);
        assert!(top.parent().is_none());
    }

    /// What `Navigation::navigate_focus` does to the history.
    #[test]
    fn navigate_with_a_focus() {
        let root = Location::root(&source(1));
        let a = root.child(NodeId(10), "a");
        let mut history = History::new();
        history.navigate(root.clone());
        let arrival = history.push(a.clone(), Some("file.txt".into())).unwrap();
        assert_eq!(
            arrival.focus.as_ref().map(SharedString::as_str),
            Some("file.txt")
        );
        assert_eq!(arrival.location.node(), NodeId(10));
        assert!(history.can_go_back());
        // The folder already shown: nothing.
        assert!(history.push(a, Some("other".into())).is_none());
        assert_eq!(history.go_back().unwrap().location.crumbs().len(), 1);
    }

    #[test]
    fn history_is_capped() {
        let root = Location::root(&source(1));
        let mut history = History::new();
        let total = HISTORY_CAP + 50;
        for i in 0..total {
            let node = NodeId(u64::try_from(i).unwrap() + 100);
            history.navigate(root.child(node, format!("n{i}")));
        }
        assert_eq!(history.entries.len(), HISTORY_CAP);
        assert_eq!(name_now(&history), format!("n{}", total - 1));
        assert!(!history.can_go_forward());
        // Walk all the way back: the oldest kept entry is the first one after the cut.
        let mut steps = 0;
        while history.go_back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, HISTORY_CAP - 1);
        assert_eq!(name_now(&history), format!("n{}", total - HISTORY_CAP));
    }

    #[gpui::test]
    fn a_later_move_drops_a_folder_still_being_looked_up(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        let (one, two) = (source(1), source(2));
        let navigation = cx.new(|_| Navigation::new());
        navigation.update(cx, |navigation, cx| {
            let walk = navigation.begin_walk();
            navigation.navigate(Location::root(&one), cx);
            assert!(navigation.walk_is_current(walk), "an empty view was filled");
            navigation.navigate(Location::root(&two), cx);
            assert!(!navigation.walk_is_current(walk), "the view moved on");
            let walk = navigation.begin_walk();
            navigation.go_back(cx);
            assert!(!navigation.walk_is_current(walk), "back");
            let walk = navigation.begin_walk();
            let newer = navigation.begin_walk();
            assert!(!navigation.walk_is_current(walk) && navigation.walk_is_current(newer));
            let here = navigation.snapshot();
            navigation.restore(here, None, cx);
            assert!(!navigation.walk_is_current(newer), "another tab");
        });
    }
}
