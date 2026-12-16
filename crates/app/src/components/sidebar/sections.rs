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

//! Sections the user can arrange (Y5 U4): their headings (close, rename, drag), the user's own
//! sections, rows moved between sections, and Recent folders. The saved form of all of it is in
//! `state::sidebar_layout`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use gpui::{Action, AnyElement, App, SharedString, actions};

use super::*;
use crate::components::rename_text::{rename_text, word_actions};
use crate::keymap::RENAMING;
use crate::state::rename::RenameEdit;
use crate::state::sidebar_layout::{Move, UserSection};

actions!(
    sidebar_menu,
    [
        /// Put the row back in the section it came from.
        MoveRowHome,
        /// Make a new section and put the row in it.
        MoveRowNew,
        /// Make a new, empty section.
        NewSection,
        /// Pin the folder the menu was opened on.
        PinFolder,
        /// Rename the section the menu was opened on.
        RenameSection,
        /// Close or open the section the menu was opened on.
        ToggleSection,
        /// Hide the section the menu was opened on.
        HideSection,
        /// Move the section the menu was opened on up one place.
        SectionUp,
        /// Move the section the menu was opened on down one place.
        SectionDown,
        /// Delete the user's section the menu was opened on.
        DeleteSection,
        /// Put the sidebar back the way a new install has it.
        ResetSidebar,
    ]
);

/// Put the row in Pinned (`section` 0) or in the user section of that number.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = sidebar_menu, no_json)]
pub(super) struct MoveRow {
    pub section: u16,
}

/// What a drag of a row that can change section carries.
#[derive(Debug, Clone)]
pub(super) struct DragRow {
    pub key: String,
    pub name: SharedString,
}

/// The rows of each section as built, and the ones the user moved, waiting for their new place.
#[derive(Default)]
pub(super) struct Buckets {
    rows: HashMap<Section, Vec<AnyElement>>,
    moved: HashMap<String, AnyElement>,
}

impl Buckets {
    pub(super) fn add(&mut self, section: Section, row: AnyElement) {
        self.rows.entry(section).or_default().push(row);
    }
}

/// The saved layout of one frame.
pub(super) struct Arrangement {
    pub users: Vec<UserSection>,
    pub titles: BTreeMap<Section, String>,
    pub collapsed: BTreeSet<Section>,
    pub moves: Vec<Move>,
}

impl Arrangement {
    pub(super) fn read(cx: &App) -> Self {
        let settings = Settings::get(cx);
        let users = layout::parse_user(settings.text_of(layout::USER_KEY));
        Self {
            titles: layout::parse_titles(settings.text_of(layout::TITLES_KEY)),
            collapsed: layout::parse_collapsed(settings.text_of(layout::COLLAPSED_KEY)),
            moves: layout::parse_moves(settings.text_of(layout::MOVED_KEY), &users),
            users,
        }
    }

    pub(super) fn title(&self, section: Section) -> SharedString {
        match section {
            Section::User(id) => self.users.iter().find(|user| user.id == id).map_or_else(
                || SharedString::from(section.title()),
                |user| user.name.clone().into(),
            ),
            _ => self.titles.get(&section).map_or_else(
                || SharedString::from(section.title()),
                |name| name.clone().into(),
            ),
        }
    }

    pub(super) fn is_moved(&self, key: &str) -> bool {
        self.moves.iter().any(|moved| moved.item == key)
    }
}

/// The section a row belongs to before the user moves it; `None` for a folder kept on its own.
pub(super) fn home_of(key: &str) -> Option<Section> {
    match key.split_once(':')?.0 {
        "p" => Some(Section::Pinned),
        "c" => Some(Section::Cloud),
        "x" => Some(Section::Extras),
        "h" => Some(Section::ThisComputer),
        "r" => Some(Section::Recent),
        _ => None,
    }
}

/// The folder a row's key stands for, for the keys that name one.
fn folder_of(key: &str) -> Option<PathBuf> {
    let (kind, id) = key.split_once(':')?;
    matches!(kind, "p" | "r" | "f").then(|| match id {
        pins::HOME_MARK => pins::home().unwrap_or_default(),
        other => PathBuf::from(other),
    })
}

/// The name of a folder, the whole path for a drive root.
fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Writes a saved line; an empty one removes it.
fn save(cx: &mut App, key: &'static str, text: String) {
    if text.is_empty() {
        Settings::reset(cx, key);
    } else {
        Settings::set(cx, key, SettingValue::Text(text));
    }
}

/// Puts `key` in `to` (home for `None`), before the row `before` of that section. A recent folder
/// put in Pinned is pinned; put in a user section it stays as a folder of its own.
pub(super) fn move_row(cx: &mut App, key: &str, to: Option<Section>, before: Option<String>) {
    let key = key.to_owned();
    history::sidebar(cx, "Move in sidebar", move |cx| {
        let arranged = Arrangement::read(cx);
        let mut moves = arranged.moves;
        let folder = folder_of(&key);
        let mut key = key;
        if let Some(path) = &folder
            && (key.starts_with("r:") || key.starts_with("f:"))
        {
            match to {
                Some(Section::Pinned) => {
                    layout::move_item(&mut moves, &key, None, None);
                    save(cx, layout::MOVED_KEY, layout::serialize_moves(&moves));
                    pins::pin(cx, path);
                    return;
                }
                Some(Section::User(_)) => {
                    key = layout::folder_key(&path.display().to_string());
                }
                _ => {}
            }
        }
        // A pin put back in Pinned is just not moved; Pinned is its home.
        let to = to.filter(|to| home_of(&key) != Some(*to));
        if layout::move_item(&mut moves, &key, to, before.as_deref()) {
            save(cx, layout::MOVED_KEY, layout::serialize_moves(&moves));
        }
    });
}

impl Sidebar {
    // ---- changes ----

    /// Makes a section, with `key` in it when given, and starts renaming it.
    pub(super) fn new_section(
        &mut self,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let arranged = Arrangement::read(cx);
        let Some(id) = layout::new_user_id(&arranged.users) else {
            return;
        };
        history::sidebar(cx, "New sidebar section", |cx| {
            let mut users = arranged.users;
            users.push(UserSection {
                id,
                name: "New section".into(),
            });
            save(cx, layout::USER_KEY, layout::serialize_user(&users));
            // Above Pinned, where its name field is in sight, not at the far end.
            let users = Arrangement::read(cx).users;
            let mut order = layout::parse_order(Settings::get(cx).text_of(SECTIONS_KEY), &users);
            order.retain(|section| *section != Section::User(id));
            let at = order
                .iter()
                .position(|section| *section == Section::Pinned)
                .unwrap_or(order.len());
            order.insert(at, Section::User(id));
            save(cx, SECTIONS_KEY, layout::serialize_order(&order));
        });
        if let Some(key) = key {
            move_row(cx, &key, Some(Section::User(id)), None);
        }
        self.begin_rename(Section::User(id), window, cx);
    }

    fn delete_section(&mut self, id: u16, cx: &mut Context<Self>) {
        history::sidebar(cx, "Delete sidebar section", |cx| {
            let arranged = Arrangement::read(cx);
            let mut users = arranged.users;
            users.retain(|user| user.id != id);
            let mut moves = arranged.moves;
            moves.retain(|moved| moved.to != Section::User(id));
            save(cx, layout::USER_KEY, layout::serialize_user(&users));
            save(cx, layout::MOVED_KEY, layout::serialize_moves(&moves));
            let mut order = layout::parse_order(Settings::get(cx).text_of(SECTIONS_KEY), &users);
            order.retain(|section| *section != Section::User(id));
            save(cx, SECTIONS_KEY, layout::serialize_order(&order));
            let mut collapsed = arranged.collapsed;
            collapsed.remove(&Section::User(id));
            save(
                cx,
                layout::COLLAPSED_KEY,
                layout::serialize_collapsed(&collapsed),
            );
        });
    }

    /// Closes an open section, or opens a closed one, with the movement of any fold.
    pub(super) fn toggle_section(&mut self, section: Section, cx: &mut Context<Self>) {
        let mut collapsed = Arrangement::read(cx).collapsed;
        let opening = collapsed.remove(&section);
        if !opening {
            collapsed.insert(section);
        }
        self.start_fold(Fold::Section(section), opening, cx);
        // Not an undo step: a click opens it again, as for a disk.
        save(
            cx,
            layout::COLLAPSED_KEY,
            layout::serialize_collapsed(&collapsed),
        );
        cx.notify();
    }

    /// Moves `section` one place up or down among all the sections.
    fn step_section(&mut self, section: Section, down: bool, cx: &mut Context<Self>) {
        let users = Arrangement::read(cx).users;
        let order = layout::parse_order(Settings::get(cx).text_of(SECTIONS_KEY), &users);
        let Some(at) = order.iter().position(|s| *s == section) else {
            return;
        };
        let slot = if down { at + 2 } else { at.saturating_sub(1) };
        self.reorder_to_slot(section, slot, cx);
    }

    // ---- renaming ----

    pub(super) fn begin_rename(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut edit = RenameEdit::new(&Arrangement::read(cx).title(section));
        edit.select_all();
        self.renaming = Some((section, edit));
        window.focus(&self.rename_focus);
        cx.notify();
    }

    /// Ends renaming; with `keep`, the typed name is saved. A built-in section given an empty
    /// name or its own gets its usual one back.
    pub(super) fn end_rename(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some((section, edit)) = self.renaming.take() else {
            return;
        };
        cx.notify();
        if !keep {
            return;
        }
        let name = layout::clean_title(edit.text());
        history::sidebar(cx, "Rename section", |cx| {
            let arranged = Arrangement::read(cx);
            match section {
                Section::User(id) => {
                    if name.is_empty() {
                        return;
                    }
                    let mut users = arranged.users;
                    if let Some(user) = users.iter_mut().find(|user| user.id == id) {
                        user.name = name;
                    }
                    save(cx, layout::USER_KEY, layout::serialize_user(&users));
                }
                _ => {
                    let mut titles = arranged.titles;
                    if name.is_empty() || name == section.title() {
                        titles.remove(&section);
                    } else {
                        titles.insert(section, name);
                    }
                    save(cx, layout::TITLES_KEY, layout::serialize_titles(&titles));
                }
            }
        });
    }

    fn rename_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let (shift, command) = (modifiers.shift, modifiers.secondary());
        let Some((_, edit)) = self.renaming.as_mut() else {
            return;
        };
        match keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                return self.end_rename(true, cx);
            }
            "escape" => {
                cx.stop_propagation();
                return self.end_rename(false, cx);
            }
            "left" if modifiers.control || modifiers.alt => edit.word_left(shift),
            "right" if modifiers.control || modifiers.alt => edit.word_right(shift),
            "left" => edit.left(shift),
            "right" => edit.right(shift),
            "home" => edit.home(shift),
            "end" => edit.end(shift),
            "backspace" => edit.backspace(),
            "delete" => edit.delete(),
            "a" if command => edit.select_all(),
            "v" if command => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    edit.insert(pasted.lines().next().unwrap_or_default());
                }
            }
            "c" | "x" if command => {
                let range = edit.selection();
                if !range.is_empty() {
                    let text = edit.text().get(range).unwrap_or_default().to_owned();
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    if keystroke.key == "x" {
                        edit.backspace();
                    }
                }
            }
            _ if modifiers.control || modifiers.alt || modifiers.platform => return,
            _ => match crate::state::rename::typed(keystroke) {
                Some(typed) => edit.insert(typed),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn rename_field(&self, edit: &RenameEdit, colors: &Colors, cx: &Context<Self>) -> AnyElement {
        let field = div()
            .id("sidebar-rename")
            .key_context(RENAMING)
            .track_focus(&self.rename_focus)
            .flex_1()
            .min_w_0()
            .text_size(text::SMALL_BOLD.size)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.end_rename(true, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.rename_key(event, cx);
            }));
        word_actions(field, cx, |this: &mut Self| {
            this.renaming.as_mut().map(|(_, edit)| edit)
        })
        .child(rename_text(
            "sidebar-rename-text",
            edit,
            colors,
            motion::reduced(cx),
            false,
            true,
            Some(std::rc::Rc::new(cx.listener(
                |this: &mut Self, pointer: &crate::components::text_line::FieldPointer, _, cx| {
                    if let Some((_, edit)) = &mut this.renaming {
                        pointer.apply(edit);
                        cx.notify();
                    }
                },
            ))),
        ))
        .into_any_element()
    }

    // ---- rows ----

    /// `row` as a row the user can move: it can be dragged, and a right click remembers what it
    /// stands for so the menu can offer to move it. `drag` is false for a pin, which drags
    /// already.
    pub(super) fn movable(
        &self,
        key: String,
        name: SharedString,
        path: Option<PathBuf>,
        drag: bool,
        row: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let sidebar = cx.entity();
        let right_key = key.clone();
        let wrapper = div()
            .id(SharedString::from(format!("sidebar-movable-{key}")))
            .flex_none()
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, _| {
                if event.button == MouseButton::Right {
                    this.hit_key = Some(right_key.clone());
                    this.hit_path = path.clone();
                }
            }))
            .child(row);
        if !drag {
            return wrapper.into_any_element();
        }
        wrapper
            .on_drag(DragRow { key, name }, move |drag, _, _, cx| {
                sidebar.update(cx, |this, cx| {
                    this.row_dragging = true;
                    cx.notify();
                });
                cx.new(|_| DragGhost::plain(drag.name.clone(), Glyph::Folder, 1))
            })
            .into_any_element()
    }

    /// Adds a movable row to its section, or keeps it aside for the section the user put it in.
    #[allow(
        clippy::too_many_arguments,
        reason = "a row is placed from exactly these parts"
    )]
    pub(super) fn place(
        &self,
        buckets: &mut Buckets,
        arranged: &Arrangement,
        home: Section,
        key: String,
        name: SharedString,
        path: Option<PathBuf>,
        row: AnyElement,
        cx: &Context<Self>,
    ) {
        let drag = !key.starts_with("p:");
        let row = self.movable(key.clone(), name, path, drag, row, cx);
        if arranged.is_moved(&key) {
            buckets.moved.insert(key, row);
        } else {
            buckets.add(home, row);
        }
    }

    /// The row of a folder that stands on its own in a user section or in Pinned.
    fn folder_row(
        &self,
        index: usize,
        key: &str,
        here: Option<&Path>,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let path = folder_of(key)?;
        let name = folder_name(&path);
        let current = here.is_some_and(|here| {
            pins::same(&here.display().to_string(), &path.display().to_string())
        });
        let row = self
            .place_row(
                ("sidebar-folder", index),
                Hit::Folder,
                &name,
                path.clone(),
                pins::pin_icon(&path.display().to_string()),
                None,
                current,
                false,
                colors,
                cx,
            )
            .into_any_element();
        Some(self.movable(key.to_owned(), name.into(), Some(path), true, row, cx))
    }

    /// The folders opened last, without the ones already pinned (Recent folders).
    pub(super) fn recent_rows(
        &self,
        buckets: &mut Buckets,
        arranged: &Arrangement,
        here: Option<&Path>,
        lay: &Layout,
        colors: &Colors,
        cx: &Context<Self>,
    ) {
        let settings = Settings::get(cx);
        let count = usize::try_from(settings.int_of(layout::RECENT_COUNT_KEY)).unwrap_or(10);
        let pinned: Vec<String> = settings.list_of("pinned").to_vec();
        let paths = extras::recent_folders(
            settings.list_of(extras::FOLDERS_KEY),
            count.saturating_add(pinned.len()),
        );
        let shown = paths
            .into_iter()
            .filter(|path| !pinned.iter().any(|pin| pins::same(pin, path)))
            .take(count);
        for (index, path) in shown.enumerate() {
            let target = PathBuf::from(&path);
            let name = folder_name(&target);
            let current = here.is_some_and(|here| pins::same(&here.display().to_string(), &path));
            let row = self
                .place_row(
                    ("sidebar-recent", index),
                    Hit::Folder,
                    &name,
                    target.clone(),
                    pins::pin_icon(&path),
                    None,
                    current,
                    false,
                    colors,
                    cx,
                )
                .into_any_element();
            let key = layout::row_key('r', &path);
            if let Some(row) = self.hideable(key.clone(), row, lay, colors, cx) {
                self.place(
                    buckets,
                    arranged,
                    Section::Recent,
                    key,
                    name.into(),
                    Some(target),
                    row,
                    cx,
                );
            }
        }
    }

    /// Puts every moved row after the others of its section, in the saved order. A row whose
    /// thing is gone (a drive unplugged) is left out and stays saved.
    fn place_moved(
        &self,
        buckets: &mut Buckets,
        arranged: &Arrangement,
        here: Option<&Path>,
        colors: &Colors,
        cx: &Context<Self>,
    ) {
        for (index, moved) in arranged.moves.iter().enumerate() {
            let row = match buckets.moved.remove(&moved.item) {
                Some(row) => row,
                None if moved.item.starts_with("f:") => {
                    match self.folder_row(index, &moved.item, here, colors, cx) {
                        Some(row) => row,
                        None => continue,
                    }
                }
                None => continue,
            };
            let (to, before) = (moved.to, moved.item.clone());
            let line = colors.mark;
            // A row dropped on a moved row goes before it.
            let row = div()
                .id(("sidebar-slot", index))
                .flex_none()
                .border_t_1()
                .border_color(gpui::transparent_black())
                .drag_over::<DragRow>(move |style, _, _, _| style.border_color(line))
                .on_drop(cx.listener(move |_, drag: &DragRow, _, cx| {
                    cx.stop_propagation();
                    move_row(cx, &drag.key, Some(to), Some(before.clone()));
                }))
                .child(row)
                .into_any_element();
            buckets.add(to, row);
        }
    }

    // ---- headings and blocks ----

    fn section_header(
        &self,
        section: Section,
        arranged: &Arrangement,
        lay: &Layout,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let index = section.index();
        let group = SharedString::from(format!("sidebar-header-{index}"));
        let title = arranged.title(section);
        let renaming = self
            .renaming
            .as_ref()
            .filter(|(renamed, _)| *renamed == section);
        let closed = arranged.collapsed.contains(&section);
        let row = div()
            .id(("sidebar-header", index))
            .group(group.clone())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(space::S4)
            .px(space::S8)
            .mb(space::S4)
            .rounded(radius::row())
            .text_size(text::SMALL_BOLD.size)
            .font_weight(text::SMALL_BOLD.weight)
            .text_color(colors.ink3);
        if let Some((_, edit)) = renaming {
            return row
                .child(self.rename_field(edit, colors, cx))
                .into_any_element();
        }
        let (ink, hover) = (colors.ink2, colors.ink);
        let sidebar = cx.entity();
        let position = lay.order.iter().position(|s| *s == section).unwrap_or(0);
        let ghost = title.clone();
        row.cursor_pointer()
            .tab_stop(true)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(hover))
            })
            .hover(move |style| style.text_color(ink))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let hit = match section {
                        Section::Pinned => Hit::PinHeader,
                        _ => Hit::Section(section),
                    };
                    this.open_menu_for(hit, event.position, window, cx);
                }),
            )
            .on_drag(DragSection(section), move |_, _, _, cx| {
                sidebar.update(cx, |this, cx| {
                    this.begin_reflow(reflow::Kind::Section, position, cx);
                });
                cx.new(|_| customize::ItemGhost {
                    icon: None,
                    name: ghost.clone(),
                })
            })
            .child(div().min_w_0().truncate().child(title))
            .child(
                div()
                    .flex_none()
                    .when(!closed, |mark| {
                        mark.invisible().group_hover(group, |style| style.visible())
                    })
                    .child(chevron(!closed, colors)),
            )
            .into_any_element()
    }

    /// One section: its heading and, unless closed, its rows. Rows can be dropped on it where it
    /// takes them.
    fn section_block(
        &self,
        section: Section,
        rows: Vec<AnyElement>,
        arranged: &Arrangement,
        lay: &Layout,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let index = section.index();
        let rows = if rows.is_empty() {
            vec![
                div()
                    .flex_none()
                    .px(space::S8)
                    .py(space::S4)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child("Drag folders here")
                    .into_any_element(),
            ]
        } else {
            rows
        };
        let frame = self.fold_frame(Fold::Section(section));
        let body = (frame.is_some() || !arranged.collapsed.contains(&section))
            .then(|| self.fold(Fold::Section(section), rows, frame));
        let block = div()
            .id(("sidebar-block", index))
            .flex()
            .flex_col()
            .flex_none()
            .rounded(radius::row())
            .child(self.section_header(section, arranged, lay, colors, cx))
            .children(body);
        match section {
            Section::Pinned => self.pinned_drops(block, cx).into_any_element(),
            Section::User(_) => {
                let tint = colors.sidebar_hover;
                block
                    .drag_over::<DragRow>(move |style, _, _, _| style.bg(tint))
                    .drag_over::<DragPin>(move |style, _, _, _| style.bg(tint))
                    .drag_over::<DragPaths>(|style, _, _, cx| {
                        crate::state::dnd::drop_style(style, cx)
                    })
                    .on_drop(cx.listener(move |_, drag: &DragRow, _, cx| {
                        move_row(cx, &drag.key, Some(section), None);
                    }))
                    .on_drop(cx.listener(move |this, drag: &DragPin, _, cx| {
                        this.reflow = None;
                        if let Some(key) = pin_key(cx, drag.0) {
                            move_row(cx, &key, Some(section), None);
                        }
                    }))
                    .on_drop(move |dragged: &DragPaths, _, cx| {
                        crate::state::drag_flight::note_drop();
                        for item in dragged.get() {
                            if item.path().is_dir() {
                                let key = layout::folder_key(&item.path().display().to_string());
                                move_row(cx, &key, Some(section), None);
                            }
                        }
                    })
                    .into_any_element()
            }
            // A row dragged back to the section it came from goes home.
            _ => {
                let tint = colors.sidebar_hover;
                block
                    .drag_over::<DragRow>(move |style, drag, _, _| {
                        if home_of(&drag.key) == Some(section) {
                            style.bg(tint)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |_, drag: &DragRow, _, cx| {
                        if home_of(&drag.key) == Some(section) {
                            move_row(cx, &drag.key, None, None);
                        }
                    }))
                    .into_any_element()
            }
        }
    }

    /// Pinned takes a pin dragged within it (to reorder), a pin or another row dragged into it,
    /// and folders dropped from the list (which are pinned).
    fn pinned_drops(&self, block: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let tint = Theme::get(cx).colors.sidebar_hover;
        block
            .on_drag_move::<DragPin>(cx.listener(
                |this, event: &gpui::DragMoveEvent<DragPin>, _, cx| {
                    this.point_reflow(reflow::Kind::Pin, event.event.position.y.into(), cx);
                },
            ))
            .drag_over::<DragRow>(move |style, _, _, _| style.bg(tint))
            .on_drop(cx.listener(|_, drag: &DragRow, _, cx| {
                move_row(cx, &drag.key, Some(Section::Pinned), None);
            }))
            .on_drop(cx.listener(|this, drag: &DragPin, _, cx| {
                let slot = this.reflow.take().map(|reflow| reflow.slot);
                if let Some(key) = pin_key(cx, drag.0)
                    && Arrangement::read(cx).is_moved(&key)
                {
                    move_row(cx, &key, None, None);
                } else if let Some(slot) = slot {
                    let len = Settings::get(cx).list_of("pinned").len();
                    pins::edit(cx, drag.0, Some(reflow::final_index(drag.0, slot, len)));
                }
            }))
            .drag_over::<DragPaths>(|style, _, _, cx| crate::state::dnd::drop_style(style, cx))
            .on_drop(|dragged: &DragPaths, _, cx| {
                // A folder dropped on the header (or between rows) is pinned.
                crate::state::drag_flight::note_drop();
                for item in dragged.get() {
                    if item.path().is_dir() {
                        pins::pin(cx, item.path());
                    }
                }
            })
    }

    /// The sections in the user's order, each with its heading, as the children of the list.
    #[allow(
        clippy::too_many_arguments,
        reason = "the list is assembled from exactly these parts"
    )]
    pub(super) fn assemble(
        &self,
        mut list: Stateful<Div>,
        mut buckets: Buckets,
        arranged: &Arrangement,
        here: Option<&Path>,
        lay: &Layout,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let now = self.frame_now;
        self.place_moved(&mut buckets, arranged, here, colors, cx);
        let drag = self
            .reflow
            .as_ref()
            .filter(|reflow| reflow.kind == reflow::Kind::Section);
        for (position, section) in lay.order.iter().copied().enumerate() {
            let rows = buckets.rows.remove(&section).unwrap_or_default();
            // The user's own sections show even when empty, to be dropped on.
            let kept = matches!(section, Section::User(_))
                || (section == Section::Pinned && (lay.editing || self.row_dragging));
            if rows.is_empty() && !kept {
                continue;
            }
            let hidden = lay.hidden.contains(&section.hidden_key());
            if hidden && !lay.editing && !lay.show_hidden {
                continue;
            }
            let block = self.section_block(section, rows, arranged, lay, colors, cx);
            let frame = self.section_frame(section, block, hidden, colors, lay, cx);
            let Some(drag) = drag else {
                list = list.child(frame);
                continue;
            };
            // One block per section keeps the list's spacing; the gap rides in front of it.
            let frame = if drag.from == position {
                drag.source(frame, now)
            } else {
                frame
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .children(drag.gap(position, colors, now))
                    .child(frame),
            );
        }
        if let Some(gap) = drag.and_then(|drag| drag.gap(reflow::END, colors, now)) {
            list = list.child(gap);
        }
        // While a row is dragged, a place to drop it for a section of its own.
        if self.row_dragging && arranged.users.len() < layout::MAX_USER_SECTIONS {
            list = list.child(self.new_section_target(colors, cx));
        }
        list
    }

    fn new_section_target(&self, colors: &Colors, cx: &Context<Self>) -> AnyElement {
        let (tint, mark) = (colors.sidebar_hover, colors.mark);
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        div()
            .id("sidebar-new-section")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(Density::default().sidebar_row_height())
            .rounded(radius::row())
            .border_1()
            .border_dashed()
            .border_color(colors.line)
            .text_size(text::SMALL.size)
            .text_color(colors.ink3)
            .child("New section")
            .drag_over::<DragRow>(move |style, _, _, _| style.bg(tint).border_color(mark))
            .drag_over::<DragPin>(move |style, _, _, _| style.bg(tint).border_color(mark))
            .on_drop(cx.listener(|this, drag: &DragRow, window, cx| {
                this.new_section(Some(drag.key.clone()), window, cx);
            }))
            .on_drop(cx.listener(|this, drag: &DragPin, window, cx| {
                this.reflow = None;
                if let Some(key) = pin_key(cx, drag.0) {
                    this.new_section(Some(key), window, cx);
                }
            }))
            .with_animation("sidebar-new-section-in", timing.animation(), |zone, t| {
                zone.opacity(t)
            })
            .into_any_element()
    }

    // ---- menus ----

    /// The items the sidebar adds to the menu of `hit`: what its section or row can do.
    pub(super) fn extra_menu_items(&self, hit: Hit, cx: &Context<Self>) -> Vec<MenuItem> {
        use crate::theme::Icon;
        let arranged = Arrangement::read(cx);
        let mut items = Vec::new();
        match hit {
            Hit::Section(_) | Hit::PinHeader => {
                let section = match hit {
                    Hit::Section(section) => section,
                    _ => Section::Pinned,
                };
                let closed = arranged.collapsed.contains(&section);
                items.push(MenuItem::action("Rename\u{2026}", RenameSection).icon(Icon::Rename));
                items.push(MenuItem::action(
                    if closed { "Open" } else { "Close" },
                    ToggleSection,
                ));
                items.push(MenuItem::action("Hide", HideSection).icon(Icon::EyeOff));
                items.push(MenuItem::action("Move up", SectionUp).icon(Icon::ChevronUp));
                items.push(MenuItem::action("Move down", SectionDown).icon(Icon::ChevronDown));
                if matches!(section, Section::User(_)) {
                    items
                        .push(MenuItem::action("Delete section", DeleteSection).icon(Icon::Delete));
                }
                items.push(MenuItem::Separator);
                items.push(MenuItem::action("New section", NewSection).icon(Icon::Plus));
                items.push(MenuItem::action("Reset sidebar", ResetSidebar).icon(Icon::Refresh));
            }
            _ => {
                let Some(key) = &self.hit_key else {
                    return items;
                };
                let current = arranged
                    .moves
                    .iter()
                    .find(|moved| &moved.item == key)
                    .map(|moved| moved.to)
                    .or_else(|| home_of(key));
                if key.starts_with("r:") {
                    items.push(MenuItem::action("Pin to sidebar", PinFolder).icon(Icon::Pin));
                }
                let mut targets: Vec<MenuItem> = std::iter::once(Section::Pinned)
                    .chain(arranged.users.iter().map(|user| Section::User(user.id)))
                    .filter(|section| Some(*section) != current)
                    .map(|section| {
                        let number = match section {
                            Section::User(id) => id,
                            _ => 0,
                        };
                        MenuItem::action(arranged.title(section), MoveRow { section: number })
                    })
                    .collect();
                if arranged.users.len() < layout::MAX_USER_SECTIONS {
                    if !targets.is_empty() {
                        targets.push(MenuItem::Separator);
                    }
                    targets.push(MenuItem::action("New section", MoveRowNew).icon(Icon::Plus));
                }
                items.push(MenuItem::submenu("Move to", targets));
                if arranged.is_moved(key) {
                    let label = if key.starts_with("f:") {
                        "Remove from sidebar"
                    } else {
                        "Move back"
                    };
                    items.push(MenuItem::action(label, MoveRowHome));
                }
            }
        }
        items
    }

    /// The section the open menu is about.
    fn menu_section(&self) -> Option<Section> {
        match self.hit? {
            Hit::Section(section) => Some(section),
            Hit::PinHeader => Some(Section::Pinned),
            _ => None,
        }
    }

    /// Registers what the menu items above do.
    pub(super) fn section_actions(&self, root: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, action: &MoveRow, _, cx| {
            let to = match action.section {
                0 => Section::Pinned,
                id => Section::User(id),
            };
            if let Some(key) = this.hit_key.clone() {
                move_row(cx, &key, Some(to), None);
            }
        }))
        .on_action(cx.listener(|this, _: &MoveRowHome, _, cx| {
            if let Some(key) = this.hit_key.clone() {
                move_row(cx, &key, None, None);
            }
        }))
        .on_action(cx.listener(|this, _: &MoveRowNew, window, cx| {
            if let Some(key) = this.hit_key.clone() {
                this.new_section(Some(key), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &NewSection, window, cx| {
            this.new_section(None, window, cx);
        }))
        .on_action(cx.listener(|this, _: &PinFolder, _, cx| {
            if let Some(path) = &this.hit_path {
                pins::pin(cx, path);
            }
        }))
        .on_action(cx.listener(|this, _: &RenameSection, window, cx| {
            if let Some(section) = this.menu_section() {
                this.begin_rename(section, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleSection, _, cx| {
            if let Some(section) = this.menu_section() {
                this.toggle_section(section, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &HideSection, _, cx| {
            if let Some(section) = this.menu_section() {
                this.set_entry_hidden(section.hidden_key(), true, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &SectionUp, _, cx| {
            if let Some(section) = this.menu_section() {
                this.step_section(section, false, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &SectionDown, _, cx| {
            if let Some(section) = this.menu_section() {
                this.step_section(section, true, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &DeleteSection, _, cx| {
            if let Some(Section::User(id)) = this.menu_section() {
                this.delete_section(id, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ResetSidebar, _, cx| this.restore_layout(cx)))
    }
}

/// The key of the pin at `index` of the saved list.
fn pin_key(cx: &App, index: usize) -> Option<String> {
    Settings::get(cx)
        .list_of("pinned")
        .get(index)
        .map(|path| layout::row_key('p', path))
}
