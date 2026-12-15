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

//! What one window remembers about its own layout (Y2 L1, items 19 and 20).
//!
//! Each main window owns one [`WindowLayout`]: the sidebar and preview widths, whether the preview
//! is open, the column widths, the hidden-item switches and the disk bar's expansion. A change
//! updates this window and is written to the settings as the **default for windows opened later**;
//! no other open window reads the settings for these, so none of them moves. The disk bar's
//! expansion is never written. The settings that are truly app-wide (theme, accent, units, the
//! keyboard preset) stay global and live.
//!
//! The change itself is plain data ([`WindowLayout::drag_sidebar`] and friends return the writes);
//! the methods taking a GPUI context apply them, notify the window and save.

use gpui::{App, Context, Pixels, px};

use crate::components::{pane_resize, sidebar};
use crate::state::columns::{Col, ColumnLayout, ColumnWrite, ListKind, Widths};
use crate::state::order::{SortColumn, SortSpec};
use crate::state::settings::{SettingValue, Settings};
use crate::state::view::ViewMode;
use crate::state::visibility::Visibility;

/// The key holding the preview pane's open state: `off` when closed, absent when open.
pub const DETAILS_OPEN_KEY: &str = "details.open";
const SIDEBAR_KEY: &str = "sidebar.width";
const DETAILS_KEY: &str = "details.width";
const MODE_KEY: &str = "view.mode";
const SORT_KEY: &str = "sort.order";

/// The name a column is saved under; `None` for the columns a folder can't be sorted by or that
/// only some volumes have.
fn sort_name(column: SortColumn) -> Option<&'static str> {
    match column {
        SortColumn::Name => Some("name"),
        SortColumn::Modified => Some("modified"),
        SortColumn::Size => Some("size"),
        SortColumn::Kind => Some("kind"),
        SortColumn::ResourceFork | SortColumn::Relevance | SortColumn::Folder => None,
    }
}

/// The mode saved text names; the list for anything else (a hand-edited file).
fn saved_mode(text: Option<&str>) -> ViewMode {
    match text {
        Some("icons") => ViewMode::Icons,
        Some("columns") => ViewMode::Columns,
        _ => ViewMode::List,
    }
}

/// The sort saved text names; name ascending for anything that doesn't parse.
fn saved_sort(text: Option<&str>) -> SortSpec {
    let mut words = text.unwrap_or_default().split_whitespace();
    let column = match words.next() {
        Some("modified") => SortColumn::Modified,
        Some("size") => SortColumn::Size,
        Some("kind") => SortColumn::Kind,
        Some("name") => SortColumn::Name,
        _ => return SortSpec::default(),
    };
    let descending = words.next() == Some("desc");
    SortSpec {
        column,
        descending,
        folders_first: words.next() == Some("folders"),
    }
}

/// A value to save as a default for new windows.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    /// A hidden text key; empty text removes it.
    Text(&'static str, String),
    /// A boolean setting.
    Bool(&'static str, bool),
    /// A column width (a family key); `None` removes it.
    Column(ColumnWrite),
}

/// One window's layout.
#[derive(Debug, Clone)]
pub struct WindowLayout {
    sidebar: f32,
    details: f32,
    details_open: bool,
    columns: ColumnLayout,
    visibility: Visibility,
    /// The view mode and folder sort this window opened with or last chose (a window's own
    /// `ViewState` and `Listing` hold the live ones; these are what is saved as the default).
    mode: ViewMode,
    sort: SortSpec,
    /// Whether the disk view's header is open. Per window; never saved.
    disk_header_open: bool,
    sidebar_dragging: bool,
    details_dragging: bool,
}

impl WindowLayout {
    /// The layout a window opened now starts with: the saved defaults.
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            sidebar: sidebar::saved_width(settings.text_of(SIDEBAR_KEY)),
            details: pane_resize::saved_width(settings.text_of(DETAILS_KEY)),
            details_open: settings.text_of(DETAILS_OPEN_KEY) != Some("off"),
            columns: ColumnLayout::from_settings(settings),
            visibility: Visibility::of(settings),
            mode: saved_mode(settings.text_of(MODE_KEY)),
            sort: saved_sort(settings.text_of(SORT_KEY)),
            disk_header_open: false,
            sidebar_dragging: false,
            details_dragging: false,
        }
    }

    /// [`WindowLayout::from_settings`] for the app's settings; the defaults where there are none
    /// (tests).
    pub fn current(cx: &App) -> Self {
        match cx.try_global::<Settings>() {
            Some(settings) => Self::from_settings(settings),
            None => Self::from_settings(&Settings::defaults()),
        }
    }

    // Sidebar.

    /// The sidebar's width.
    pub fn sidebar_width(&self) -> Pixels {
        px(self.sidebar)
    }

    /// The pointer drags the sidebar's edge to `x`. Saved when the drag ends.
    pub fn drag_sidebar(&mut self, x: f32) {
        self.sidebar = if x.is_finite() {
            x.clamp(sidebar::MIN_WIDTH, sidebar::MAX_WIDTH)
        } else {
            sidebar::DEFAULT_WIDTH
        };
        self.sidebar_dragging = true;
    }

    // Preview pane.

    /// The preview pane's width in a window `window` pixels wide.
    pub fn details_width(&self, window: Pixels) -> Pixels {
        px(pane_resize::clamp(self.details, f32::from(window)))
    }

    /// The pointer drags the preview pane's edge so it is `width` wide. Saved when the drag ends.
    pub fn drag_details(&mut self, width: f32, window: f32) {
        self.details = pane_resize::clamp(width, window);
        self.details_dragging = true;
    }

    /// Whether the preview pane is open.
    pub fn details_open(&self) -> bool {
        self.details_open
    }

    /// Opens or closes the preview pane. The write to save is returned.
    pub fn set_details_open(&mut self, open: bool) -> Write {
        self.details_open = open;
        Write::Text(
            DETAILS_OPEN_KEY,
            if open { String::new() } else { "off".into() },
        )
    }

    // Columns.

    /// The widths of the list of `kind`.
    pub fn column_widths(&self, kind: ListKind) -> Widths {
        self.columns.widths(kind)
    }

    /// A divider drag starts.
    pub fn begin_column(&mut self, kind: ListKind, column: Col, x: f32) {
        self.columns.begin(kind, column, x);
    }

    /// The pointer moves during a divider drag. True when a width changed.
    pub fn follow_column(&mut self, x: f32) -> bool {
        self.columns.follow(x)
    }

    /// Sets a column's width at once (a double click on its divider). The write to save.
    pub fn fit_column(&mut self, kind: ListKind, column: Col, width: f32) -> Write {
        Write::Column(self.columns.set_now(kind, column, width))
    }

    // Visibility.

    /// The hidden-item switches of this window.
    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    /// Flips the hidden-items switch of this window; the write to save.
    pub fn flip_hidden(&mut self) -> Write {
        self.visibility.show_hidden = !self.visibility.show_hidden;
        Write::Bool("show_hidden", self.visibility.show_hidden)
    }

    /// Flips the housekeeping-items switch of this window; the write to save.
    pub fn flip_system(&mut self) -> Write {
        self.visibility.show_system = !self.visibility.show_system;
        Write::Bool("show_system_items", self.visibility.show_system)
    }

    // View mode and sort.

    /// The view mode a window opens with.
    pub fn start_mode(&self) -> ViewMode {
        self.mode
    }

    /// The folder sort a window opens with.
    pub fn start_sort(&self) -> SortSpec {
        self.sort
    }

    /// The window chose `mode` (Ctrl+1, Ctrl+2). The map is never a default: a window opened
    /// later starts in a list or in icons. `None` when there is nothing to save.
    pub fn set_mode(&mut self, mode: ViewMode) -> Option<Write> {
        if mode == ViewMode::SpaceMap {
            return None;
        }
        self.mode = mode;
        Some(Write::Text(
            MODE_KEY,
            match mode {
                ViewMode::Icons => "icons".into(),
                ViewMode::Columns => "columns".into(),
                _ => String::new(),
            },
        ))
    }

    /// The window sorted its folder by `sort`. Search-only columns are not saved.
    pub fn set_sort(&mut self, sort: SortSpec) -> Option<Write> {
        let name = sort_name(sort.column)?;
        self.sort = sort;
        let text = if sort == SortSpec::default() {
            String::new()
        } else {
            format!(
                "{name} {}{}",
                if sort.descending { "desc" } else { "asc" },
                if sort.folders_first { " folders" } else { "" }
            )
        };
        Some(Write::Text(SORT_KEY, text))
    }

    // Disk bar.

    /// Whether the disk view's header is open.
    pub fn disk_header_open(&self) -> bool {
        self.disk_header_open
    }

    /// Opens or closes the disk view's header. Not saved.
    pub fn set_disk_header_open(&mut self, open: bool) {
        self.disk_header_open = open;
    }

    // Ending a drag.

    /// The mouse button is up: the writes of every drag that was under way.
    pub fn end_drags(&mut self) -> Vec<Write> {
        let mut writes = Vec::new();
        if std::mem::take(&mut self.sidebar_dragging) {
            let text = if (self.sidebar - sidebar::DEFAULT_WIDTH).abs() < 0.5 {
                String::new()
            } else {
                format!("{:.0}", self.sidebar)
            };
            writes.push(Write::Text(SIDEBAR_KEY, text));
        }
        if std::mem::take(&mut self.details_dragging) {
            let text = if (self.details - pane_resize::default_width()).abs() < 0.5 {
                String::new()
            } else {
                format!("{:.0}", self.details)
            };
            writes.push(Write::Text(DETAILS_KEY, text));
        }
        writes.extend(self.columns.end().map(Write::Column));
        writes
    }

    // With a context.

    /// The sidebar edge is dragged to `x`.
    pub fn follow_sidebar(&mut self, x: f32, cx: &mut Context<Self>) {
        self.drag_sidebar(x);
        cx.notify();
    }

    /// The preview pane's edge is dragged.
    pub fn follow_details(&mut self, width: f32, window: f32, cx: &mut Context<Self>) {
        self.drag_details(width, window);
        cx.notify();
    }

    /// A divider is dragged to `x`.
    pub fn follow_column_to(&mut self, x: f32, cx: &mut Context<Self>) {
        if self.follow_column(x) {
            cx.notify();
        }
    }

    /// Saves what was dragged as the defaults for new windows.
    pub fn finish_drags(&mut self, cx: &mut Context<Self>) {
        let writes = self.end_drags();
        commit(&writes, cx);
    }

    /// Applies one change's write: saves it as the default for new windows and repaints.
    pub fn save(&mut self, write: Write, cx: &mut Context<Self>) {
        commit(&[write], cx);
        cx.notify();
    }
}

/// Saves `writes` as the settings' defaults.
fn commit(writes: &[Write], cx: &mut App) {
    for write in writes {
        match write {
            Write::Text(key, text) => Settings::set(cx, key, SettingValue::Text(text.clone())),
            Write::Bool(key, on) => Settings::set(cx, key, SettingValue::Bool(*on)),
            Write::Column((key, value)) => Settings::set_dynamic(cx, key, value.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings after `writes`, as a file would hold them.
    fn saved(writes: &[Write]) -> Settings {
        let mut text = String::new();
        for write in writes {
            match write {
                Write::Text(key, value) if !value.is_empty() => {
                    text.push_str(&format!("{key} = {value}\n"))
                }
                Write::Bool(key, on) => text.push_str(&format!("{key} = {on}\n")),
                Write::Column((key, Some(value))) => text.push_str(&format!("{key} = {value}\n")),
                _ => {}
            }
        }
        Settings::parse(&text).0
    }

    #[test]
    fn a_change_in_one_window_leaves_the_other_alone_and_the_next_window_gets_it() {
        let defaults = Settings::defaults();
        let mut a = WindowLayout::from_settings(&defaults);
        let b = WindowLayout::from_settings(&defaults);
        a.drag_sidebar(333.);
        a.drag_details(410., 2000.);
        a.begin_column(ListKind::Host, Col::Size, 500.);
        assert!(a.follow_column(550.));
        let mut writes = a.end_drags();
        writes.push(a.flip_hidden());
        writes.push(a.set_details_open(false));
        assert_eq!(a.sidebar_width(), px(333.));
        assert_eq!(a.column_widths(ListKind::Host).of(Col::Size), px(146.));
        // The other window keeps what it had.
        assert_eq!(b.sidebar_width(), px(sidebar::DEFAULT_WIDTH));
        assert_eq!(
            b.column_widths(ListKind::Host).of(Col::Size),
            px(Col::Size.default_width())
        );
        assert!(!b.visibility().show_hidden);
        assert!(b.details_open());
        // A window opened afterwards starts from what was saved.
        let c = WindowLayout::from_settings(&saved(&writes));
        assert_eq!(c.sidebar_width(), px(333.));
        assert_eq!(c.details_width(px(2000.)), px(410.));
        assert_eq!(c.column_widths(ListKind::Host).of(Col::Size), px(146.));
        assert_eq!(
            c.column_widths(ListKind::Disk).of(Col::Size),
            px(Col::Size.default_width())
        );
        assert!(c.visibility().show_hidden);
        assert!(!c.details_open());
    }

    #[test]
    fn a_default_sized_drag_removes_the_saved_value_and_only_a_drag_writes() {
        let mut layout = WindowLayout::from_settings(&Settings::defaults());
        assert!(layout.end_drags().is_empty());
        layout.drag_sidebar(sidebar::DEFAULT_WIDTH);
        assert_eq!(
            layout.end_drags(),
            vec![Write::Text(SIDEBAR_KEY, String::new())]
        );
        assert!(layout.end_drags().is_empty());
    }

    #[test]
    fn hostile_pointer_values_are_clamped() {
        let mut layout = WindowLayout::from_settings(&Settings::defaults());
        layout.drag_sidebar(f32::NAN);
        assert_eq!(layout.sidebar_width(), px(sidebar::DEFAULT_WIDTH));
        layout.drag_sidebar(-5000.);
        assert_eq!(layout.sidebar_width(), px(sidebar::MIN_WIDTH));
        layout.drag_details(f32::INFINITY, 1000.);
        assert!(layout.details_width(px(1000.)) <= px(500.));
    }

    #[test]
    fn view_mode_and_sort_are_defaults_for_the_next_window_only() {
        let mut a = WindowLayout::from_settings(&Settings::defaults());
        let b = a.clone();
        let by_size = SortSpec {
            column: SortColumn::Size,
            descending: true,
            ..SortSpec::default()
        };
        let writes = vec![
            a.set_mode(ViewMode::Icons).unwrap(),
            a.set_sort(by_size).unwrap(),
        ];
        assert_eq!(b.start_mode(), ViewMode::List);
        assert_eq!(b.start_sort(), SortSpec::default());
        let c = WindowLayout::from_settings(&saved(&writes));
        assert_eq!(c.start_mode(), ViewMode::Icons);
        assert_eq!(c.start_sort(), by_size);
        // "Folders first" is saved with the sort and off in a plain default.
        let with_folders = SortSpec {
            folders_first: true,
            ..SortSpec::default()
        };
        let write = a.clone().set_sort(with_folders).unwrap();
        assert_eq!(
            WindowLayout::from_settings(&saved(&[write])).start_sort(),
            with_folders
        );
        // The map and the search-only columns are never a default.
        assert_eq!(a.set_mode(ViewMode::SpaceMap), None);
        assert_eq!(a.start_mode(), ViewMode::Icons);
        for column in [
            SortColumn::Relevance,
            SortColumn::Folder,
            SortColumn::ResourceFork,
        ] {
            assert_eq!(
                a.set_sort(SortSpec {
                    column,
                    descending: false,
                    ..SortSpec::default()
                }),
                None
            );
        }
        assert_eq!(a.start_sort(), by_size);
        // Going back to the plain defaults removes the keys.
        assert_eq!(
            a.set_sort(SortSpec::default()),
            Some(Write::Text(SORT_KEY, String::new()))
        );
        assert_eq!(
            a.set_mode(ViewMode::List),
            Some(Write::Text(MODE_KEY, String::new()))
        );
    }

    #[test]
    fn hostile_saved_view_text_falls_back_to_the_defaults() {
        for text in [
            "",
            "  ",
            "relevance asc",
            "size",
            "sideways desc",
            "\u{0}",
            "name desc extra",
        ] {
            let sort = saved_sort(Some(text));
            assert!(matches!(sort.column, SortColumn::Name | SortColumn::Size));
        }
        assert_eq!(saved_sort(Some("relevance desc")), SortSpec::default());
        assert_eq!(saved_mode(Some("spacemap")), ViewMode::List);
        assert_eq!(saved_mode(None), ViewMode::List);
    }

    #[test]
    fn the_disk_header_is_per_window_and_never_written() {
        let mut a = WindowLayout::from_settings(&Settings::defaults());
        let b = a.clone();
        a.set_disk_header_open(true);
        assert!(a.disk_header_open());
        assert!(!b.disk_header_open());
        assert!(a.end_drags().is_empty());
    }
}
