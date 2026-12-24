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

use gpui::{Action, Context, Focusable, Window};
use serde_json::{Value, json};

use super::Workspace;
use crate::keymap::{context, file_list, host_ops, quick_look, workspace};
use crate::platform::test_pipe::{self, Outcome, Request, Target, Tick};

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
            Request::Menu { name } => {
                let done = self.explorer.update(cx, |explorer, cx| {
                    explorer.test_open_menu(name.as_deref(), window, cx)
                });
                outcome(done.map(|()| json!({ "menu": self.explorer.read(cx).test_menu(cx) })))
            }
            Request::MenuPick { label, submenu } => outcome(
                self.test_menu_pick(&label, submenu.as_deref(), window, cx)
                    .map(|()| json!({ "picked": label })),
            ),
            Request::Enter(name) => outcome(
                self.explorer
                    .update(cx, |explorer, cx| explorer.test_enter(&name, cx))
                    .map(|()| json!({ "queued": true })),
            ),
            Request::Password { text, recovery } => outcome(
                self.test_password(&text, recovery, window, cx)
                    .map(|()| json!({ "queued": true })),
            ),
            Request::NameEdit(text) => outcome(
                self.test_write_gate(cx)
                    .and_then(|()| {
                        self.explorer.update(cx, |explorer, cx| {
                            explorer.test_name_edit(&text, window, cx)
                        })
                    })
                    .map(|()| json!({ "queued": true })),
            ),
            Request::Answer { button, tick } => {
                let tick: &[usize] = match tick {
                    None => &[],
                    Some(Tick::Source) => &[0],
                    Some(Tick::Destination) => &[1],
                    Some(Tick::Both) => &[0, 1],
                };
                let here = window.window_handle().window_id();
                outcome(
                    self.test_write_gate(cx)
                        .and_then(|()| {
                            crate::components::modal::test_answer(cx, here, &button, tick)
                        })
                        .map(|()| json!({ "pressed": button })),
                )
            }
            Request::Settings { section } => {
                use crate::views::settings;
                let section = match section.as_deref() {
                    None => None,
                    Some(word) => match settings::section_from_key(word) {
                        Some(section) => Some(section),
                        None => return Outcome::Failed(format!("no section called `{word}`")),
                    },
                };
                settings::show(cx, section, "");
                Outcome::Json(json!({ "queued": true }))
            }
            // The pipe picks the window and hands over what was inside.
            Request::InWindow(..) => Outcome::Failed("a request names one window".into()),
            // Input is sent to its window before this one is entered (`test_pipe`).
            Request::Key { .. } | Request::Mouse { .. } | Request::Dpi { .. } => {
                Outcome::Failed("input does not go through the workspace".into())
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
        use crate::state::view::ViewMode;
        let Some(command) = crate::state::keybinds::command(&id) else {
            return Outcome::Failed(format!("no command called `{id}`"));
        };
        if test_pipe::writes(&id)
            && let Err(why) = self.test_write_gate(cx).and_then(|()| match id.as_str() {
                "paste_into" => self.test_link_gate(&id, cx),
                _ => Ok(()),
            })
        {
            return Outcome::Failed(why);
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

    /// Whether something may be written from what the window shows now: writes are allowed and
    /// the folder shown, links resolved, is below the root.
    fn test_write_gate(&self, cx: &gpui::App) -> Result<(), String> {
        if !test_pipe::Policy::from_env().allow_writes {
            return Err(format!(
                "this writes; start the app with {}=1 to allow it",
                test_pipe::WRITES_ENV
            ));
        }
        let listing = self.listing.read(cx);
        // Resolved on the UI thread: a debug build's test hook, never a person's frame.
        let folder = listing
            .host_folder_path(cx)
            .map(|folder| crate::resolve_path(&folder).unwrap_or(folder));
        test_pipe::write_allowed_here(
            test_pipe::test_root(),
            folder.as_deref(),
            listing.in_results(),
        )
    }

    /// For what writes to the selected rows' contents, not to the folder shown ("paste into", a
    /// label, rotate): a link there could lead out of the root.
    fn test_link_gate(&self, what: &str, cx: &gpui::App) -> Result<(), String> {
        let listing = self.listing.read(cx);
        let linked = listing
            .selected_positions(usize::MAX)
            .into_iter()
            .any(|position| listing.is_link_row(position));
        if linked {
            Err(format!("`{what}` does not write through a link"))
        } else {
            Ok(())
        }
    }

    /// Chooses an item of the open menu, after judging what it does the way a command is judged.
    fn test_menu_pick(
        &mut self,
        label: &str,
        submenu: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let action = self
            .explorer
            .read(cx)
            .test_menu_action(label, submenu, cx)?;
        match menu_class(action.as_ref()) {
            MenuClass::Reads => {}
            MenuClass::Clipboard if test_pipe::private_clipboard() => {}
            // Labels and rotation write to what a row points at, so no menu write takes a link.
            MenuClass::Writes => {
                self.test_write_gate(cx)?;
                self.test_link_gate(label, cx)?;
            }
            MenuClass::Clipboard | MenuClass::Refused => {
                return Err(format!("`{label}` is not available through the test pipe"));
            }
        }
        self.explorer.update(cx, |explorer, cx| {
            explorer.test_menu_pick(label, submenu, window, cx)
        })
    }

    /// Types `text` into whatever asks this window for a password.
    fn test_password(
        &mut self,
        text: &str,
        recovery: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let question = self
            .test_question(window, cx)
            .ok_or("nothing asks for a password")?;
        // A password that turns writing on is a write.
        if question.write && !test_pipe::Policy::from_env().allow_writes {
            return Err(format!(
                "this password turns writing on; start the app with {}=1 to allow it",
                test_pipe::WRITES_ENV
            ));
        }
        if question.volume {
            self.explorer.update(cx, |explorer, cx| {
                explorer.test_unlock(text, recovery, window, cx)
            })
        } else {
            let strip = self.statusbar.read(cx).test_password_strip();
            strip.update(cx, |strip, cx| strip.test_submit(text, cx));
            Ok(())
        }
    }

    /// The password question this window shows: a volume's first, as the views do.
    fn test_question(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<crate::state::sources::PasswordQuestion> {
        let here = window.window_handle().window_id();
        let sources = self.sources.read(cx);
        sources
            .volume_question()
            .filter(|question| question.window.is_none_or(|asked| asked == here))
            .or_else(|| sources.archive_question(here))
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
            "prompt": self.test_question(window, cx).map(|question| json!({
                "kind": if question.volume { "volume" } else { "archive" },
                "name": question.name.as_ref(),
                "format": question.format.as_ref(),
                "wrong": question.wrong,
                "trying": question.trying,
                "write": question.write,
                "failure": question.failure.as_ref().map(|why| why.as_ref()),
            })),
            "menu": self.explorer.read(cx).test_menu(cx),
            "name_edit": self.explorer.read(cx).test_name_edit_state(),
            "notice": self.explorer.read(cx).test_notice(),
            "dialog": crate::components::modal::test_state(cx, window.window_handle().window_id()),
            // Copies, moves and extracts run here; a script waits until it is false.
            "busy": self.transfers.read(cx).busy(),
            "settings": crate::views::settings::test_state(cx),
            "main": window.window_handle().window_id().as_u64(),
            "main_windows": crate::views::aux_window::main_windows(cx)
                .iter()
                .map(|handle| handle.window_id().as_u64())
                .collect::<Vec<_>>(),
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

/// A result as the pipe answers it.
fn outcome(result: Result<Value, String>) -> Outcome {
    match result {
        Ok(value) => Outcome::Json(value),
        Err(why) => Outcome::Failed(why),
    }
}

/// What choosing a menu item would do, as far as the pipe cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuClass {
    /// Changes what the window shows, or the app's own settings.
    Reads,
    /// Copies files to the clipboard: only an instance with its own.
    Clipboard,
    /// Changes files: the write gate.
    Writes,
    /// Starts another program, opens a native dialog, writes the system clipboard or takes a
    /// disk away; and anything nobody has judged yet.
    Refused,
}

/// Judges a menu item by its action. An action not listed here is refused, so a new menu item
/// stays closed until somebody looks at it.
fn menu_class(action: &dyn Action) -> MenuClass {
    let any = action.as_any();
    macro_rules! is {
        ($($action:ty),+ $(,)?) => {
            false $(|| any.is::<$action>())+
        };
    }
    if is!(host_ops::CopyItems) {
        MenuClass::Clipboard
    } else if is!(
        // A cut moves its files at the next paste, wherever they are.
        host_ops::CutItems,
        host_ops::PasteItems,
        host_ops::NewFolder,
        host_ops::Rename,
        host_ops::MoveToTrash,
        context::Duplicate,
        context::ToggleHidden,
        context::LabelRed,
        context::LabelOrange,
        context::LabelYellow,
        context::LabelGreen,
        context::LabelBlue,
        context::LabelPurple,
        context::LabelGray,
        context::ClearLabel,
        context::ExtractHere,
        context::ExtractToFolder,
        context::Compress,
        context::RotateLeft,
        context::RotateRight,
    ) {
        MenuClass::Writes
    } else if is!(
        file_list::Open,
        file_list::ShowPackageContents,
        file_list::ShowOriginal,
        file_list::ShowInFolder,
        quick_look::Toggle,
        workspace::Refresh,
        workspace::ShowList,
        workspace::ShowIcons,
        workspace::ShowColumns,
        workspace::ShowSpaceMap,
        workspace::ShowOnDisk,
        workspace::ToggleHidden,
        workspace::ToggleSystemItems,
        workspace::ToggleHiddenSidebar,
        workspace::ToggleSystemVolumes,
        workspace::CalculateSize,
        workspace::Properties,
        context::Properties,
        context::SortByRelevance,
        context::SortByName,
        context::SortByFolder,
        context::SortByModified,
        context::SortBySize,
        context::SortByResourceFork,
        context::SortByKind,
        context::SortAscending,
        context::SortDescending,
        context::SortFoldersFirst,
        context::SelectSameKind,
        context::ChecksumItem,
        context::CompressDialog,
        context::OpenInDiskAtlas,
        context::PinFolder,
        context::PinCurrentFolder,
    ) {
        MenuClass::Reads
    } else {
        MenuClass::Refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_items_are_judged_by_what_they_do_and_unknown_ones_are_closed() {
        assert_eq!(menu_class(&host_ops::CopyItems), MenuClass::Clipboard);
        assert_eq!(menu_class(&host_ops::CutItems), MenuClass::Writes);
        assert_eq!(menu_class(&host_ops::PasteItems), MenuClass::Writes);
        assert_eq!(menu_class(&host_ops::MoveToTrash), MenuClass::Writes);
        assert_eq!(menu_class(&context::Duplicate), MenuClass::Writes);
        assert_eq!(menu_class(&file_list::Open), MenuClass::Reads);
        // These start another program, ask with a native dialog or write the system clipboard.
        assert_eq!(menu_class(&file_list::OpenInApp), MenuClass::Refused);
        assert_eq!(menu_class(&context::OpenWith), MenuClass::Refused);
        assert_eq!(menu_class(&context::OpenTerminal), MenuClass::Refused);
        assert_eq!(menu_class(&context::Share), MenuClass::Refused);
        assert_eq!(menu_class(&context::CopyPath), MenuClass::Refused);
        assert_eq!(menu_class(&context::ExtractTo), MenuClass::Refused);
        assert_eq!(menu_class(&workspace::CopyToComputer), MenuClass::Refused);
        assert_eq!(menu_class(&context::EjectDisk), MenuClass::Refused);
    }
}
