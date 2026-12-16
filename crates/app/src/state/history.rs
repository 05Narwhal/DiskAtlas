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

//! The undo history of the whole process (`x4-resident-media-ntfs.md` W7): one stack in app
//! state that every window records into and takes from, so Ctrl+Z in one window can take back
//! what another one did. A change of it notifies `observe_global::<History>`.

use gpui::{App, Global};

use crate::ops::undo::SidebarLayout;
use crate::ops::{Step, UndoStack};
use crate::state::settings::{SettingValue, Settings};
use crate::state::sidebar_layout::{
    COLLAPSED_KEY, HIDDEN_KEY, MOVED_KEY, SECTIONS_KEY, TITLES_KEY, USER_KEY,
};

/// The text settings a sidebar step snapshots, besides the pins.
const SIDEBAR_TEXTS: [&str; 7] = [
    SECTIONS_KEY,
    HIDDEN_KEY,
    crate::state::extras::EXTRAS_KEY,
    USER_KEY,
    TITLES_KEY,
    COLLAPSED_KEY,
    MOVED_KEY,
];

/// The global: the stack, and what was recorded last (so a window can tell a new step from a
/// change that only moved a step between the two sides).
#[derive(Default)]
pub struct History {
    stack: UndoStack,
    recorded: u64,
    last_sidebar: bool,
}

impl Global for History {}

impl History {
    /// Records a step that was just done. Notifies.
    pub fn record(cx: &mut App, step: Step) {
        let history = cx.default_global::<History>();
        history.recorded += 1;
        history.last_sidebar = step.is_sidebar();
        history.stack.push(step);
    }

    /// Takes the newest step to undo (or, with `redo`, to redo) off the stack. Notifies.
    pub fn take(cx: &mut App, redo: bool) -> Option<Step> {
        let history = cx.try_global::<History>()?;
        history.label(redo)?;
        let history = cx.default_global::<History>();
        if redo {
            history.stack.take_redo()
        } else {
            history.stack.take_undo()
        }
    }

    /// A step taken with [`History::take`] worked: it goes on the other side. Notifies.
    pub fn finished(cx: &mut App, step: Step, redo: bool) {
        let history = cx.default_global::<History>();
        if redo {
            history.stack.redone(step);
        } else {
            history.stack.undone(step);
        }
    }

    /// What Undo (or Redo) would act on, as "Move", or `None` when there is nothing.
    pub fn label_of(cx: &App, redo: bool) -> Option<&'static str> {
        cx.try_global::<History>()?.label(redo)
    }

    fn label(&self, redo: bool) -> Option<&'static str> {
        if redo {
            self.stack.redo_label()
        } else {
            self.stack.undo_label()
        }
    }

    /// How many steps were ever recorded, and whether the newest was a sidebar change: what a
    /// window compares to know a new step arrived, and whether the step is its to announce.
    pub fn recorded(cx: &App) -> (u64, bool) {
        cx.try_global::<History>().map_or((0, false), |history| {
            (history.recorded, history.last_sidebar)
        })
    }
}

/// Reads the sidebar's saved layout.
pub fn capture(cx: &App) -> SidebarLayout {
    let settings = Settings::get(cx);
    SidebarLayout {
        pinned: settings.list_of("pinned").to_vec(),
        texts: SIDEBAR_TEXTS
            .iter()
            .map(|key| (*key, settings.text_of(key).unwrap_or_default().to_owned()))
            .collect(),
    }
}

/// Puts a saved layout back.
pub fn apply(cx: &mut App, layout: &SidebarLayout) {
    Settings::set_list(cx, "pinned", layout.pinned.clone());
    for (key, text) in &layout.texts {
        if text.is_empty() {
            Settings::reset(cx, key);
        } else {
            Settings::set(cx, key, SettingValue::Text(text.clone()));
        }
    }
}

/// Runs a change of the sidebar and, when it changed anything, records it as one undoable step
/// named `label`. The change is a plain function of `cx`, so it runs at once.
pub fn sidebar(cx: &mut App, label: &'static str, change: impl FnOnce(&mut App)) {
    let before = capture(cx);
    change(cx);
    let after = capture(cx);
    if before != after {
        History::record(
            cx,
            Step::Sidebar {
                label,
                before,
                after,
            },
        );
    }
}
