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

//! What the test pipe (`app/test_driver.rs`) asks of the list: its context menu, going into a
//! folder or archive, the unlock sheet and the rename that is open. Each goes the way a click or
//! a key press does.

use gpui::{Context, Window};
use serde_json::{Value, json};

use super::Explorer;
use crate::state::rename::RenameEdit;
use crate::state::view::ViewMode;

impl Explorer {
    /// Opens the menu of the row called `name` (selected first, unless it is part of the
    /// selection), or of the folder shown.
    pub(crate) fn test_open_menu(
        &mut self,
        name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        {
            let view = self.view.read(cx);
            if view.recycle() || view.disk().is_some() || view.mode() == ViewMode::SpaceMap {
                return Err("the list is not shown".into());
            }
        }
        self.menu.clear();
        let Some(name) = name else {
            let at = self.row_anchor(0, self.icons(cx));
            self.right_press_empty(at, window, cx);
            return self.opened();
        };
        let position = self.test_position(name, cx)?;
        let at = self.row_anchor(position, self.icons(cx));
        let target = self.rows_target(cx).ok_or("nothing is selected")?;
        self.show_menu(&target, at, window, cx);
        self.opened()
    }

    fn opened(&self) -> Result<(), String> {
        self.menu
            .entity()
            .map(|_| ())
            .ok_or_else(|| "there is no menu here".into())
    }

    /// The position of the row called `name`, which becomes the selection and the cursor unless
    /// it is already selected.
    fn test_position(&mut self, name: &str, cx: &mut Context<Self>) -> Result<usize, String> {
        let listing = self.listing.read(cx);
        let selected = listing
            .selected_positions(usize::MAX)
            .into_iter()
            .find(|&at| listing.row(at).is_some_and(|row| row.entry.name == name));
        if let Some(position) = selected {
            return Ok(position);
        }
        let found = self
            .listing
            .update(cx, |listing, cx| listing.select_name(name, cx));
        match self.listing.read(cx).cursor() {
            Some(position) if found => Ok(position),
            _ => Err(format!("no row called `{name}` in the folder shown")),
        }
    }

    /// The open menu's items, for `state`.
    pub(crate) fn test_menu(&self, cx: &gpui::App) -> Option<Value> {
        Some(self.menu.entity()?.read(cx).test_items())
    }

    /// The action of the item `label` of the open menu, so the caller can judge it first.
    pub(crate) fn test_menu_action(
        &self,
        label: &str,
        submenu: Option<&str>,
        cx: &gpui::App,
    ) -> Result<Box<dyn gpui::Action>, String> {
        let menu = self.menu.entity().ok_or("no menu is open")?;
        menu.read(cx)
            .test_find(label, submenu)
            .map(|(_, _, action)| action)
    }

    /// Chooses the item `label` of the open menu.
    pub(crate) fn test_menu_pick(
        &mut self,
        label: &str,
        submenu: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let menu = self.menu.entity().ok_or("no menu is open")?;
        menu.update(cx, |menu, cx| {
            let (sub, at, _) = menu.test_find(label, submenu)?;
            menu.test_choose(sub, at, window, cx);
            Ok(())
        })
    }

    /// Goes into the folder or archive called `name`, as a double click does. A file is refused:
    /// it would open in another program.
    pub(crate) fn test_enter(&mut self, name: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let position = self.test_position(name, cx)?;
        let listing = self.listing.read(cx);
        let folder = listing
            .row(position)
            .is_some_and(|row| row.entry.is_browsable() || listing.is_archive_row(position));
        if !folder || listing.is_package_row(position, cx) {
            return Err(format!("`{name}` is not a folder or an archive"));
        }
        self.listing
            .update(cx, |listing, cx| listing.activate(position, cx));
        Ok(())
    }

    /// Types `secret` into the unlock sheet and sends it.
    pub(crate) fn test_unlock(
        &mut self,
        secret: &str,
        recovery: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.unlock_sheet.update(cx, |sheet, cx| {
            sheet.test_submit(secret, recovery, window, cx)
        })
    }

    /// The rename that is open: the row's name and what has been typed, for `state`.
    pub(crate) fn test_name_edit_state(&self) -> Option<Value> {
        let renaming = self.renaming.as_ref()?;
        Some(json!({ "name": renaming.name, "text": renaming.edit.text() }))
    }

    /// Replaces the name being typed with `text` and ends the rename, as Enter does.
    pub(crate) fn test_name_edit(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let renaming = self.renaming.as_mut().ok_or("no rename is open")?;
        let mut edit = RenameEdit::new("");
        edit.insert(text);
        renaming.edit = edit;
        self.commit_rename(window, cx);
        Ok(())
    }

    /// The account of the last operation, for `state`.
    pub(crate) fn test_notice(&self) -> Option<String> {
        self.ops_notice.as_ref().map(ToString::to_string)
    }
}
