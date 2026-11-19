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

//! What the path field accepts (`x1-explorer-parity.md` 3.4), as pure functions: text in, a

//! Drag and drop (`x1-explorer-parity.md` 3.7): what a drop means. Pure; the views carry the
//! values and call these.

use std::path::{Path, PathBuf};

/// The rows being dragged: host paths, the whole selection.
#[derive(Debug, Clone, Default)]
pub struct DragPaths {
    paths: std::sync::Arc<std::sync::Mutex<Vec<crate::ops::HostPath>>>,
}

impl DragPaths {
    /// Filled when the drag starts, once the selection that travels is known.
    pub fn set(&self, paths: Vec<crate::ops::HostPath>) {
        if let Ok(mut held) = self.paths.lock() {
            *held = paths;
        }
    }

    pub fn get(&self) -> Vec<crate::ops::HostPath> {
        self.paths.lock().map(|p| p.clone()).unwrap_or_default()
    }
}

/// Rows of a disk, an image or an archive being dragged out: the selection a copy-out job
/// needs. Filled when the drag starts; `None` when nothing could be read.
#[derive(Clone, Default)]
pub struct DragEntries {
    selection: std::sync::Arc<std::sync::Mutex<Option<crate::state::transfers::Selection>>>,
}

impl DragEntries {
    pub fn set(&self, selection: Option<crate::state::transfers::Selection>) {
        if let Ok(mut held) = self.selection.lock() {
            *held = selection;
        }
    }

    pub fn get(&self) -> Option<crate::state::transfers::Selection> {
        self.selection.lock().ok().and_then(|held| held.clone())
    }
}

/// Drops that landed on a part of the window that is not the explorer (a breadcrumb crumb, a
/// sidebar row). The explorer owns the transfer queue, so it drains this when it changes.
#[derive(Default)]
pub struct DropRequests {
    seq: u64,
    pending: Vec<(Vec<PathBuf>, PathBuf)>,
    /// Rows dragged out of a disk, image or archive, with the host folder they landed on.
    entries: Vec<(crate::state::transfers::Selection, PathBuf)>,
}

impl gpui::Global for DropRequests {}

impl DropRequests {
    /// Queues `items` for a drop onto the folder `target` and wakes the explorer.
    pub fn push(cx: &mut gpui::App, items: Vec<PathBuf>, target: PathBuf) {
        if items.is_empty() {
            return;
        }
        let mut requests = cx
            .try_global::<Self>()
            .map_or_else(Self::default, |held| Self {
                seq: held.seq,
                pending: held.pending.clone(),
                entries: held.entries.clone(),
            });
        requests.seq = requests.seq.wrapping_add(1);
        requests.pending.push((items, target));
        cx.set_global(requests);
    }

    /// Queues a copy-out of `selection` into the host folder `target` and wakes the explorer.
    pub fn push_entries(
        cx: &mut gpui::App,
        selection: crate::state::transfers::Selection,
        target: PathBuf,
    ) {
        let mut requests = cx
            .try_global::<Self>()
            .map_or_else(Self::default, |held| Self {
                seq: held.seq,
                pending: held.pending.clone(),
                entries: held.entries.clone(),
            });
        requests.seq = requests.seq.wrapping_add(1);
        requests.entries.push((selection, target));
        cx.set_global(requests);
    }

    /// Takes the queued copy-outs, without waking anyone.
    pub fn take_entries(cx: &mut gpui::App) -> Vec<(crate::state::transfers::Selection, PathBuf)> {
        if cx
            .try_global::<Self>()
            .is_none_or(|held| held.entries.is_empty())
        {
            return Vec::new();
        }
        let mut taken = Vec::new();
        gpui::BorrowAppContext::update_global::<Self, _>(cx, |held, _| {
            taken = std::mem::take(&mut held.entries);
        });
        taken
    }

    /// Takes what is queued, without waking anyone.
    pub fn take(cx: &mut gpui::App) -> Vec<(Vec<PathBuf>, PathBuf)> {
        if cx
            .try_global::<Self>()
            .is_none_or(|held| held.pending.is_empty())
        {
            return Vec::new();
        }
        let mut taken = Vec::new();
        gpui::BorrowAppContext::update_global::<Self, _>(cx, |held, _| {
            taken = std::mem::take(&mut held.pending);
        });
        taken
    }
}

/// A folder under a drag: the selection fill at low opacity and a 1 px outline (§9).
pub fn drop_style(style: gpui::StyleRefinement, cx: &gpui::App) -> gpui::StyleRefinement {
    use gpui::prelude::*;
    let colors = crate::theme::Theme::get(cx).colors;
    style
        .bg(colors.mark.opacity(0.16))
        .border_1()
        .border_color(colors.mark)
}

/// Makes `element` take drops of rows and files from other programs into the host folder
/// `target`, through [`DropRequests`].
pub fn accept_drops(
    element: gpui::Stateful<gpui::Div>,
    target: PathBuf,
) -> gpui::Stateful<gpui::Div> {
    use gpui::prelude::*;
    let (a, b, c) = (target.clone(), target.clone(), target);
    element
        .drag_over::<DragPaths>(|style, _, _, cx| drop_style(style, cx))
        .drag_over::<gpui::ExternalPaths>(|style, _, _, cx| drop_style(style, cx))
        .drag_over::<DragEntries>(|style, _, _, cx| drop_style(style, cx))
        .on_drop(move |dragged: &DragEntries, _, cx| {
            if let Some(selection) = dragged.get() {
                DropRequests::push_entries(cx, selection, c.clone());
            }
        })
        .on_drop(move |dragged: &DragPaths, _, cx| {
            let items = dragged
                .get()
                .iter()
                .map(|item| item.path().to_path_buf())
                .collect();
            DropRequests::push(cx, items, a.clone());
        })
        .on_drop(move |dropped: &gpui::ExternalPaths, _, cx| {
            DropRequests::push(cx, dropped.paths().to_vec(), b.clone());
        })
}

/// A pinned sidebar row being dragged, for reordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragPin(pub usize);

/// What a drop does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Move,
    Copy,
}

/// Why a drop is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Onto itself.
    Itself,
    /// A folder into its own descendant.
    Descendant,
    /// A move into the folder the items are already in.
    AlreadyHere,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Itself => "Cannot drop an item onto itself.",
            Self::Descendant => "Cannot drop a folder into itself.",
            Self::AlreadyHere => "Already in this folder.",
        }
    }
}

/// Same volume moves, a different one copies; Ctrl forces copy, Shift forces move.
pub fn decide(
    sources: &[PathBuf],
    target: &Path,
    ctrl: bool,
    shift: bool,
) -> Result<Effect, Refusal> {
    for source in sources {
        if source == target {
            return Err(Refusal::Itself);
        }
        if target.starts_with(source) {
            return Err(Refusal::Descendant);
        }
    }
    let effect = if ctrl {
        Effect::Copy
    } else if shift || sources.iter().all(|source| same_volume(source, target)) {
        Effect::Move
    } else {
        Effect::Copy
    };
    if effect == Effect::Move
        && !sources.is_empty()
        && sources.iter().all(|source| source.parent() == Some(target))
    {
        return Err(Refusal::AlreadyHere);
    }
    Ok(effect)
}

/// Whether both paths are on one volume.
#[cfg(windows)]
pub fn same_volume(a: &Path, b: &Path) -> bool {
    use std::path::Component;
    let prefix = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            Some(prefix.as_os_str().to_string_lossy().to_ascii_lowercase())
        }
        _ => None,
    };
    prefix(a).is_some() && prefix(a) == prefix(b)
}

/// Whether both paths are on one volume.
#[cfg(unix)]
pub fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let device = |path: &Path| {
        std::fs::metadata(path)
            .or_else(|_| std::fs::metadata(path.parent().unwrap_or(path)))
            .ok()
            .map(|m| m.dev())
    };
    matches!((device(a), device(b)), (Some(x), Some(y)) if x == y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(text: &str) -> PathBuf {
        PathBuf::from(text)
    }

    #[test]
    fn a_folder_is_never_dropped_on_itself_or_inside_itself() {
        let a = [p("/a/b")];
        assert_eq!(decide(&a, &p("/a/b"), false, false), Err(Refusal::Itself));
        assert_eq!(
            decide(&a, &p("/a/b/c/d"), true, false),
            Err(Refusal::Descendant)
        );
        // A sibling whose name only starts the same is not a descendant.
        assert!(decide(&a, &p("/a/bc"), true, false).is_ok());
    }

    #[test]
    fn modifiers_force_the_effect() {
        let a = [p("/a/b")];
        assert_eq!(decide(&a, &p("/x"), true, false), Ok(Effect::Copy));
        assert_eq!(decide(&a, &p("/x"), false, true), Ok(Effect::Move));
    }

    #[test]
    fn moving_into_the_same_folder_is_refused_but_copying_is_not() {
        let a = [p("/a/b"), p("/a/c")];
        assert_eq!(decide(&a, &p("/a"), false, true), Err(Refusal::AlreadyHere));
        assert_eq!(decide(&a, &p("/a"), true, false), Ok(Effect::Copy));
    }
}
