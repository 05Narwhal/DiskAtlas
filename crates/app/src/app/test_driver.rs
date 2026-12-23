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

//! The window side of the test pipe (feature `test-driver`, `platform/test_pipe.rs`): what a
//! request does to this window, and the JSON that says what the window shows. Nothing here takes
//! the focus, moves the cursor or activates the window.

use gpui::{Context, Focusable, Window};
use serde_json::{Value, json};

use super::Workspace;
use crate::platform::test_pipe::{Outcome, Request, Target};

/// Most selected rows `state` lists by name.
const LISTED_SELECTION: usize = 50;

impl Workspace {
    /// Does one request. Paths arrive settled (the pipe's thread resolved them).
    pub(crate) fn test_apply(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Outcome {
        match request {
            Request::Ping => Outcome::Json(json!({ "pong": true })),
            Request::State => Outcome::Json(self.test_state(window, cx)),
            Request::Open(path) => {
                self.open_host_folder(path, cx);
                Outcome::Json(json!({ "queued": true }))
            }
            Request::OpenImage(path) => {
                self.sources
                    .update(cx, |sources, cx| sources.open_image(path, cx));
                Outcome::Json(json!({ "queued": true }))
            }
            Request::Select(Target::Path(path)) => {
                self.show_host_path(&path, cx);
                Outcome::Json(json!({ "queued": true }))
            }
            Request::Select(Target::Name(name)) => {
                let found = self
                    .listing
                    .update(cx, |listing, cx| listing.select_name(&name, cx));
                if found {
                    Outcome::Json(json!({ "selected": name }))
                } else {
                    Outcome::Failed(format!("no row called `{name}` in the folder shown"))
                }
            }
            Request::Command(id) => self.test_command(id, window, cx),
            Request::Search(text) => {
                if text.trim().is_empty() {
                    self.leave_search(cx);
                } else {
                    self.start_search(text, cx);
                }
                Outcome::Json(json!({ "queued": true }))
            }
            // A shot of another window is taken before this one is entered (`test_pipe`).
            Request::Shot { name, .. } => match crate::platform::test_pipe::window_handle(window) {
                Some(hwnd) => Outcome::Shot { hwnd, name },
                None => Outcome::Failed("this window has no handle to capture".into()),
            },
        }
    }

    /// Runs the command `id` as if its key had been pressed in the view the window shows. Focus
    /// moves inside the window only; the window is not activated. A command that view does not
    /// take is an error, not silently lost.
    fn test_command(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        use crate::platform::test_pipe;
        use crate::state::view::ViewMode;
        let Some(command) = crate::state::keybinds::command(&id) else {
            return Outcome::Failed(format!("no command called `{id}`"));
        };
        if test_pipe::writes(&id) {
            let listing = self.listing.read(cx);
            if let Err(why) = test_pipe::write_allowed_here(
                test_pipe::test_root(),
                listing.host_folder_path(cx).as_deref(),
                listing.in_results(),
            ) {
                return Outcome::Failed(why);
            }
        }
        // The order the views are drawn in (`render`). The recycle bin and the disk view take no
        // focus of their own: only the window's commands reach them.
        let view = self.view_state.read(cx);
        let focus = if view.recycle() || view.disk().is_some() {
            None
        } else if view.mode() == ViewMode::SpaceMap {
            Some(self.map_view.focus_handle(cx))
        } else {
            Some(self.explorer.focus_handle(cx))
        };
        match focus {
            Some(focus) => window.focus(&focus),
            None => window.blur(),
        }
        let action = command.action();
        if !window.is_action_available(action.as_ref(), cx) {
            return Outcome::Failed(format!(
                "`{id}` is not available in the view shown (send it again if the view just changed)"
            ));
        }
        window.dispatch_action(action, cx);
        Outcome::Json(json!({ "queued": id }))
    }

    /// What the window shows, for a script to check without a picture.
    fn test_state(&self, window: &Window, cx: &gpui::App) -> Value {
        use crate::state::listing::LoadState;
        let listing = self.listing.read(cx);
        let (load, load_note) = match listing.state() {
            LoadState::Idle => ("idle", None),
            LoadState::Loading => ("loading", None),
            LoadState::Ready => ("ready", None),
            LoadState::Failed(why) => ("failed", Some(why.to_string())),
            LoadState::Unavailable(_) => ("unavailable", None),
        };
        let selected: Vec<Value> = listing
            .selected_positions(LISTED_SELECTION)
            .into_iter()
            .filter_map(|position| {
                let row = listing.row(position)?;
                Some(json!({
                    "position": position,
                    "name": row.entry.name,
                    "kind": format!("{:?}", row.entry.kind),
                    "size": row.entry.size,
                }))
            })
            .collect();
        let search = self.search.read(cx);
        let bounds = window.bounds();
        json!({
            "folder": listing.host_folder_path(cx).map(|path| path.to_string_lossy().into_owned()),
            // The names from the top of the place shown down to its folder: for an image or a
            // disk, which has no path on this computer.
            "crumbs": listing.location().map(|location| {
                location
                    .crumbs()
                    .iter()
                    .map(|crumb| crumb.name.to_string())
                    .collect::<Vec<_>>()
            }),
            "load": load,
            "load_note": load_note,
            "rows": listing.len(),
            "unfiltered_rows": listing.unfiltered_len(),
            "cursor": listing.cursor(),
            "selected_count": listing.selected_count(),
            "selected": selected,
            "in_results": listing.in_results(),
            // The terms the results shown were found for: results are current for a search when
            // these are its words (a client waits on this, not on a sleep).
            "result_terms": listing.terms(),
            "search": {
                "active": search.is_active(),
                "text": search.text().to_string(),
                "metadata_progress": search.meta_progress(),
                "notice": search.notice().map(ToString::to_string),
                "partial": search.partial().map(ToString::to_string),
            },
            "details_open": self.details_visible,
            "quick_look_open": self.quick_look.read(cx).is_open(),
            "palette_open": self.palette.is_some(),
            "view": self.test_view(cx),
            "other_windows": crate::views::aux_window::others(cx)
                .iter()
                .map(|(_, key)| crate::platform::test_pipe::window_name(key))
                .collect::<Vec<_>>(),
            "window": {
                "active": window.is_window_active(),
                "width": f32::from(bounds.size.width),
                "height": f32::from(bounds.size.height),
                "scale": window.scale_factor(),
            },
        })
    }

    /// Which view the main area shows.
    fn test_view(&self, cx: &gpui::App) -> &'static str {
        use crate::state::view::ViewMode;
        let view = self.view_state.read(cx);
        if view.recycle() {
            "recycle_bin"
        } else if view.disk().is_some() {
            "disk"
        } else {
            match view.mode() {
                ViewMode::SpaceMap => "space_map",
                ViewMode::List => "list",
                ViewMode::Icons => "icons",
                ViewMode::Columns => "columns",
            }
        }
    }
}
