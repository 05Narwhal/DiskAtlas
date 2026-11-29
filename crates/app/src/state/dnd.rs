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

//! Drag and drop (`x1-explorer-parity.md` 3.7): what a drop means. Pure; the views carry the
//! values and call these.

use std::path::{Path, PathBuf};

/// The rows being dragged: host paths, the whole selection.
#[derive(Debug, Clone, Default)]
pub struct DragPaths {
    paths: std::sync::Arc<std::sync::Mutex<Vec<crate::ops::HostPath>>>,
    /// The ghost's name and glyph, for the OS drag image when the drag leaves the window.
    face: std::sync::Arc<std::sync::Mutex<Option<(gpui::SharedString, crate::theme::Glyph)>>>,
}

impl DragPaths {
    /// Filled when the drag starts, once the selection that travels is known.
    pub fn set(
        &self,
        paths: Vec<crate::ops::HostPath>,
        name: gpui::SharedString,
        glyph: crate::theme::Glyph,
    ) {
        if let Ok(mut held) = self.paths.lock() {
            *held = paths;
        }
        if let Ok(mut face) = self.face.lock() {
            *face = Some((name, glyph));
        }
    }

    pub fn get(&self) -> Vec<crate::ops::HostPath> {
        self.paths.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// The ghost's name and glyph, once the drag has started.
    pub fn face(&self) -> Option<(gpui::SharedString, crate::theme::Glyph)> {
        self.face.lock().ok().and_then(|face| face.clone())
    }
}

/// Rows of a disk, an image or an archive being dragged out: the selection a copy-out job
/// needs. Filled when the drag starts; `None` when nothing could be read.
#[derive(Clone, Default)]
pub struct DragEntries {
    selection: std::sync::Arc<std::sync::Mutex<Option<crate::state::transfers::Selection>>>,
    /// The ghost's name and glyph, for the OS drag image when the drag leaves the window.
    face: std::sync::Arc<std::sync::Mutex<Option<(gpui::SharedString, crate::theme::Glyph)>>>,
}

impl DragEntries {
    pub fn set(
        &self,
        selection: Option<crate::state::transfers::Selection>,
        name: gpui::SharedString,
        glyph: crate::theme::Glyph,
    ) {
        if let Ok(mut held) = self.selection.lock() {
            *held = selection;
        }
        if let Ok(mut face) = self.face.lock() {
            *face = Some((name, glyph));
        }
    }

    /// The ghost's name and glyph, once the drag has started.
    pub fn face(&self) -> Option<(gpui::SharedString, crate::theme::Glyph)> {
        self.face.lock().ok().and_then(|face| face.clone())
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
    /// Host items dropped on the Recycle Bin row.
    bins: Vec<Vec<PathBuf>>,
}

impl gpui::Global for DropRequests {}

impl DropRequests {
    /// Queues `items` for the Recycle Bin and wakes the explorer.
    pub fn push_bin(cx: &mut gpui::App, items: Vec<PathBuf>) {
        if items.is_empty() {
            return;
        }
        let mut requests = cx
            .try_global::<Self>()
            .map_or_else(Self::default, |held| Self {
                seq: held.seq,
                pending: held.pending.clone(),
                entries: held.entries.clone(),
                bins: held.bins.clone(),
            });
        requests.seq = requests.seq.wrapping_add(1);
        requests.bins.push(items);
        cx.set_global(requests);
    }

    /// Takes the queued bin drops, without waking anyone.
    pub fn take_bins(cx: &mut gpui::App) -> Vec<Vec<PathBuf>> {
        if cx
            .try_global::<Self>()
            .is_none_or(|held| held.bins.is_empty())
        {
            return Vec::new();
        }
        let mut taken = Vec::new();
        gpui::BorrowAppContext::update_global::<Self, _>(cx, |held, _| {
            taken = std::mem::take(&mut held.bins);
        });
        taken
    }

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
                bins: held.bins.clone(),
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
                bins: held.bins.clone(),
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
    drop_style_at(style, cx, 1.0)
}

/// [`drop_style`] at `strength` (`1.0` at rest, less while the outline flashes before a folder
/// springs open, `x9` item 16).
pub fn drop_style_at(
    style: gpui::StyleRefinement,
    cx: &gpui::App,
    strength: f32,
) -> gpui::StyleRefinement {
    use gpui::prelude::*;
    let colors = crate::theme::Theme::get(cx).colors;
    style
        .bg(colors.mark.opacity(0.16 * strength))
        .border_1()
        .border_color(colors.mark.opacity(strength))
}

/// The outline of a drop target that springs open: flashes while the wait ends, and asks for
/// frames while it does.
fn spring_style(
    style: gpui::StyleRefinement,
    key: &super::spring::Key,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> gpui::StyleRefinement {
    let reduced = crate::theme::motion::reduced(cx);
    let (strength, animating) = super::spring::SpringState::strength(cx, key, reduced);
    if animating {
        window.request_animation_frame();
    }
    drop_style_at(style, cx, strength)
}

/// Draws `element` as a drop target at `strength`, as [`drop_style_at`] does for a style.
pub fn mark<E: gpui::Styled>(element: E, colors: &crate::theme::Colors, strength: f32) -> E {
    element
        .bg(colors.mark.opacity(0.16 * strength))
        .border_1()
        .border_color(colors.mark.opacity(strength))
}

/// Tells the spring whether a drag of type `T` is over `key`'s element.
fn spring_hover<T: 'static>(
    key: super::spring::Key,
) -> impl Fn(&gpui::DragMoveEvent<T>, &mut gpui::Window, &mut gpui::App) {
    move |event, window, cx| {
        if event.bounds.contains(&event.event.position) {
            let id = window.window_handle().window_id();
            super::spring::SpringState::over(cx, key.clone(), id);
        } else {
            super::spring::SpringState::leave(cx, &key);
        }
    }
}

/// Makes `element` take drops of rows and files from other programs into the host folder
/// `target`, through [`DropRequests`]. Held over for a while, the folder opens (spring-loading).
pub fn accept_drops(
    element: gpui::Stateful<gpui::Div>,
    target: PathBuf,
) -> gpui::Stateful<gpui::Div> {
    use super::spring::Key;
    use gpui::prelude::*;
    let (a, b, c) = (target.clone(), target.clone(), target.clone());
    let key = Key::Path(target);
    let (k1, k2, k3) = (key.clone(), key.clone(), key.clone());
    element
        .drag_over::<DragPaths>(move |style, _, window, cx| spring_style(style, &k1, window, cx))
        .drag_over::<gpui::ExternalPaths>(move |style, _, window, cx| {
            spring_style(style, &k2, window, cx)
        })
        .drag_over::<DragEntries>(move |style, _, window, cx| spring_style(style, &k3, window, cx))
        .on_drag_move(spring_hover::<DragPaths>(key.clone()))
        .on_drag_move(spring_hover::<gpui::ExternalPaths>(key.clone()))
        .on_drag_move(spring_hover::<DragEntries>(key))
        .on_drop(move |dragged: &DragEntries, _, cx| {
            super::drag_flight::note_drop();
            if let Some(selection) = dragged.get() {
                DropRequests::push_entries(cx, selection, c.clone());
            }
        })
        .on_drop(move |dragged: &DragPaths, _, cx| {
            super::drag_flight::note_drop();
            let items = dragged
                .get()
                .iter()
                .map(|item| item.path().to_path_buf())
                .collect();
            DropRequests::push(cx, items, a.clone());
        })
        .on_drop(move |dropped: &gpui::ExternalPaths, _, cx| {
            super::drag_flight::note_drop();
            // Rows of a disk dragged from one of our own windows: copy from the source, not the stage.
            if let Some(selection) = crate::state::drag_stage::claim(dropped.paths()) {
                DropRequests::push_entries(cx, selection, b.clone());
            } else {
                DropRequests::push(cx, dropped.paths().to_vec(), b.clone());
            }
        })
}

/// Makes `element` (the sidebar's Recycle Bin row) take drops of host rows and files from other
/// programs: they go to the bin as Delete does (Y2 item 27). Held over, the bin opens. Rows of a
/// disk, an image or an archive cannot go there yet (a writable foreign volume's own bin is
/// H3's); the row shows "not allowed" and the drop does nothing.
pub fn accept_bin_drops(element: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    use super::spring::Key;
    use gpui::prelude::*;
    let key = Key::Bin;
    let (k1, k2, k3) = (key.clone(), key.clone(), key.clone());
    element
        .drag_over::<DragPaths>(move |style, _, window, cx| spring_style(style, &k1, window, cx))
        .drag_over::<gpui::ExternalPaths>(move |style, _, window, cx| {
            spring_style(style, &k2, window, cx)
        })
        .drag_over::<DragEntries>(move |style, _, _, _| {
            let _ = &k3;
            style.cursor(gpui::CursorStyle::OperationNotAllowed)
        })
        .on_drag_move(spring_hover::<DragPaths>(key.clone()))
        .on_drag_move(spring_hover::<gpui::ExternalPaths>(key))
        .on_drop(move |dragged: &DragPaths, _, cx| {
            super::drag_flight::note_drop();
            let items = dragged
                .get()
                .iter()
                .map(|item| item.path().to_path_buf())
                .collect();
            DropRequests::push_bin(cx, items);
        })
        .on_drop(move |dropped: &gpui::ExternalPaths, _, cx| {
            super::drag_flight::note_drop();
            // Rows of a disk dragged from our own windows are staged copies: nothing to delete.
            if crate::state::drag_stage::claim(dropped.paths()).is_none() {
                DropRequests::push_bin(cx, dropped.paths().to_vec());
            }
        })
}

/// What an item drag does on a move (spec x8 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandOver {
    /// Still inside the window, or already handed over: nothing changes.
    Stay,
    /// Host items left the window: end GPUI's drag and start the OS drag with them.
    Os,
    /// Items that cannot leave left the window (nothing to hand over): end the drag and say
    /// why.
    Refuse,
}

/// One item drag leaving its window. It hands over once, on the first move outside.
#[derive(Debug, Default)]
pub struct Departure {
    done: bool,
}

impl Departure {
    /// A new item drag starts.
    pub fn reset(&mut self) {
        self.done = false;
    }

    /// A drag move at `at` (window coordinates) in a window of `size`; `host` when the items
    /// can be handed to the OS (host paths, or rows that can be staged, x9 D1).
    pub fn step(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        size: gpui::Size<gpui::Pixels>,
        host: bool,
    ) -> HandOver {
        if self.done || !outside(at, size) {
            return HandOver::Stay;
        }
        self.done = true;
        if host { HandOver::Os } else { HandOver::Refuse }
    }
}

/// Whether `at` lies outside a window of `size` whose origin is at 0, 0.
pub fn outside(at: gpui::Point<gpui::Pixels>, size: gpui::Size<gpui::Pixels>) -> bool {
    let zero = gpui::px(0.);
    at.x < zero || at.y < zero || at.x >= size.width || at.y >= size.height
}

/// What the toast says when items that cannot be handed over reach the window's edge: nothing
/// readable is selected, or the cache folder that stages them is unknown.
pub const NO_HOST_DRAG: &str =
    "These items can only be dragged within Disk Atlas. Use Copy to… to put them elsewhere.";

/// What the toast says when rows of a disk dragged from another window land where only host files
/// go (a phone's folder, an archive row): the stage is gone, the copy goes to a folder instead.
pub const NO_DIRECT_DROP: &str =
    "Drop these into a folder of this computer first, then copy them from there.";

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
    fn an_item_drag_hands_over_once_when_it_leaves_the_window() {
        use gpui::{point, px, size};
        let window = size(px(800.), px(600.));
        let mut drag = Departure::default();
        // Inside, and on the far edge's last pixel: GPUI's drag goes on.
        assert_eq!(
            drag.step(point(px(10.), px(10.)), window, true),
            HandOver::Stay
        );
        assert_eq!(
            drag.step(point(px(799.), px(599.)), window, true),
            HandOver::Stay
        );
        // Out past any edge: the OS drag starts, once.
        assert_eq!(
            drag.step(point(px(800.), px(10.)), window, true),
            HandOver::Os
        );
        assert_eq!(
            drag.step(point(px(900.), px(10.)), window, true),
            HandOver::Stay
        );
        assert_eq!(
            drag.step(point(px(-1.), px(10.)), window, true),
            HandOver::Stay
        );
        // The next drag starts fresh; one with no host paths is refused, once.
        drag.reset();
        assert_eq!(
            drag.step(point(px(10.), px(-0.5)), window, false),
            HandOver::Refuse
        );
        assert_eq!(
            drag.step(point(px(10.), px(-5.)), window, false),
            HandOver::Stay
        );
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
