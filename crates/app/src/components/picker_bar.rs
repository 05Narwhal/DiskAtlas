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

//! The bar at the foot of the window in the file picker (`x1-explorer-parity.md` 7): the file
//! name field (save), the filter choice, Cancel and the primary button. It also holds what
//! "accept" means for each mode, so Enter on a file and a double-click end up in
//! [`PickerBar::accept`].
//!
//! Nothing here touches a disk on the UI thread: the replace question's existence check and the
//! copy of a file out of a disk (`--allow-disks`) run on the background executor.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use disk_atlas_lib::extract::{CopyOptions, copy_out};
use gpui::{
    Action, AnimationExt, App, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle,
    FontWeight, IntoElement, KeyDownEvent, Pixels, PromptLevel, Render, SharedString, Stateful,
    Subscription, WeakEntity, Window, div, point, prelude::*, svg,
};

use crate::assets::icon;
use crate::components::copy_ui::{self, outline_button};
use crate::components::menu::{MenuItem, MenuSlot};
use crate::components::rename_text::rename_text;
use crate::keymap::{BUTTON, controls};
use crate::picker::{self, PickMode};
use crate::state::listing::Listing;
use crate::state::rename::RenameEdit;
use crate::state::transfers::items_of;
use crate::theme::{
    Colors, Theme, metrics,
    motion::{self, QUICK},
    scale::{radius, size, space, text},
};
use crate::views::explorer::Explorer;

/// Most rows one pick looks at.
const MAX_PICK: usize = 10_000;
/// Rows the bar reads while drawing: enough to tell whether the button is usable.
const PEEK: usize = 64;

/// Row `index` of the filter menu was chosen. Dispatched to the filter button.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = pick_filter, no_json)]
struct PickFilter {
    index: usize,
}

/// What the primary button would do now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    /// Nothing; the text says why.
    Disabled(&'static str),
    /// Go into the folder at this position.
    Enter(usize),
    /// Return these file rows.
    Files(Vec<usize>),
    /// Return the folder at this position, or the folder shown.
    Folder(Option<usize>),
    /// Return the folder shown with the typed name.
    Save,
}

impl Plan {
    fn enabled(&self) -> bool {
        !matches!(self, Plan::Disabled(_))
    }
}

/// The picker's bottom bar.
pub struct PickerBar {
    listing: Entity<Listing>,
    /// The list above, which makes and names a new folder.
    explorer: WeakEntity<Explorer>,
    name_focus: FocusHandle,
    new_folder_focus: FocusHandle,
    filter_focus: FocusHandle,
    cancel_focus: FocusHandle,
    primary_focus: FocusHandle,
    /// The save name being typed.
    edit: RenameEdit,
    /// The file the name was last copied from, so a repaint does not copy it again.
    last_selected: Option<String>,
    filter_at: Rc<Cell<Bounds<Pixels>>>,
    menu: MenuSlot,
    /// The line left of the buttons ("Pick a file on this computer"), and a counter that
    /// restarts its fade.
    note: Option<SharedString>,
    notes: usize,
    /// Whether the primary button was drawn usable last frame, and how often that changed.
    enabled_drawn: bool,
    flips: usize,
    /// A question or a copy is in flight; accept does nothing meanwhile.
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl PickerBar {
    pub fn new(
        listing: Entity<Listing>,
        explorer: WeakEntity<Explorer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let args = picker::active();
        let name = args.and_then(|args| args.name.as_deref()).unwrap_or("");
        let subscription = cx.observe(&listing, |this, _, cx| {
            this.sync_name(cx);
            cx.notify();
        });
        let bar = Self {
            listing,
            explorer,
            name_focus: cx.focus_handle(),
            new_folder_focus: cx.focus_handle(),
            filter_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            primary_focus: cx.focus_handle(),
            edit: RenameEdit::new(name),
            last_selected: None,
            filter_at: Rc::new(Cell::new(Bounds::default())),
            menu: MenuSlot::default(),
            note: None,
            notes: 0,
            enabled_drawn: false,
            flips: 0,
            busy: false,
            _subscriptions: vec![subscription],
        };
        // A save starts in the name field, so a typed name and Enter are enough.
        if args.is_some_and(|args| args.mode == PickMode::Save) {
            window.focus(&bar.name_focus);
        }
        bar
    }

    /// Save: selecting a file copies its name into the field.
    fn sync_name(&mut self, cx: &App) {
        if picker::active().is_none_or(|args| args.mode != PickMode::Save) {
            return;
        }
        let selected = {
            let listing = self.listing.read(cx);
            if listing.selected_count() == 1 {
                listing
                    .primary()
                    .filter(|entry| !entry.is_browsable())
                    .map(|entry| entry.name.to_owned())
            } else {
                None
            }
        };
        if selected != self.last_selected {
            if let Some(name) = &selected {
                self.edit = RenameEdit::new(name);
            }
            self.last_selected = selected;
        }
    }

    /// True when a new folder can be made here: save and folder modes, in a folder of this
    /// computer and not in search results.
    fn can_make_folder(&self, cx: &App) -> bool {
        let listing = self.listing.read(cx);
        picker::active().is_some_and(|args| matches!(args.mode, PickMode::Save | PickMode::Folder))
            && !listing.in_results()
            && listing.host_folder_path(cx).is_some()
    }

    /// The "New folder" button: the list makes the folder and names it in place.
    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_make_folder(cx) {
            return;
        }
        self.note = None;
        let explorer = self.explorer.clone();
        explorer
            .update(cx, |explorer, cx| explorer.new_folder_here(window, cx))
            .ok();
        cx.notify();
    }

    /// The name to save under now.
    fn save_name(&self) -> String {
        picker::save_name(self.edit.text(), picker::current_filter())
    }

    /// What the primary button would do, looking at no more than `limit` selected rows.
    fn plan(&self, limit: usize, cx: &App) -> Plan {
        let Some(args) = picker::active() else {
            return Plan::Disabled("");
        };
        let listing = self.listing.read(cx);
        match args.mode {
            PickMode::Open | PickMode::OpenMultiple => {
                let positions = listing.selected_positions(limit);
                let mut files = Vec::new();
                let mut hidden_by_filter = false;
                for &position in &positions {
                    let Some(row) = listing.row(position) else {
                        continue;
                    };
                    if row.entry.is_browsable() {
                        continue;
                    }
                    if picker::dims_file(row.entry.name) {
                        hidden_by_filter = true;
                    } else {
                        files.push(position);
                    }
                }
                if files.is_empty() && !hidden_by_filter {
                    return match positions.as_slice() {
                        [only] => Plan::Enter(*only),
                        [] if args.mode == PickMode::Open => Plan::Disabled("Select a file."),
                        [] => Plan::Disabled("Select at least one file."),
                        _ => Plan::Disabled("Select a file."),
                    };
                }
                if hidden_by_filter {
                    return Plan::Disabled("That file type is not in the chosen filter.");
                }
                if args.mode == PickMode::Open && positions.len() != 1 {
                    return Plan::Disabled("Select one file.");
                }
                Plan::Files(files)
            }
            PickMode::Folder => {
                if listing.host_folder_path(cx).is_none() {
                    return Plan::Disabled("Open a folder on this computer first.");
                }
                let positions = listing.selected_positions(2);
                match positions.as_slice() {
                    [only]
                        if listing
                            .row(*only)
                            .is_some_and(|row| row.entry.is_browsable()) =>
                    {
                        Plan::Folder(Some(*only))
                    }
                    _ => Plan::Folder(None),
                }
            }
            PickMode::Save => {
                if listing.host_folder_path(cx).is_none() {
                    Plan::Disabled("Open a folder on this computer first.")
                } else if !picker::valid_file_name(&self.save_name()) {
                    Plan::Disabled("Type a file name.")
                } else {
                    Plan::Save
                }
            }
        }
    }

    /// Shows `text` left of the buttons.
    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.note = Some(text.into());
        self.notes += 1;
        cx.notify();
    }

    /// Enter on a file, a double-click and the primary button.
    pub fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.plan(MAX_PICK, cx) {
            Plan::Disabled(reason) => {
                if !reason.is_empty() {
                    self.say(reason, cx);
                }
            }
            Plan::Enter(position) => {
                self.note = None;
                self.listing
                    .update(cx, |listing, cx| listing.activate(position, cx));
            }
            Plan::Files(positions) => self.accept_files(&positions, window, cx),
            Plan::Folder(position) => {
                let path = {
                    let listing = self.listing.read(cx);
                    position
                        .and_then(|position| listing.pick_path_of(position, cx))
                        .or_else(|| listing.host_folder_path(cx))
                };
                match path {
                    Some(path) => picker::finish(&[path]),
                    None => self.say("Pick a folder on this computer.", cx),
                }
            }
            Plan::Save => self.accept_save(window, cx),
        }
    }

    /// The rows are files: their paths, or (a disk, `--allow-disks`) copies of them.
    fn accept_files(&mut self, positions: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let (paths, on_host) = {
            let listing = self.listing.read(cx);
            let paths: Vec<PathBuf> = positions
                .iter()
                .filter_map(|&position| listing.pick_path_of(position, cx))
                .collect();
            let on_host = listing.source_facts(cx).is_none_or(|facts| facts.host);
            (paths, on_host)
        };
        if !paths.is_empty() && paths.len() == positions.len() {
            picker::finish(&paths);
        }
        if on_host {
            // A hit whose path the index cannot give.
            return self.say("Open the file's folder first, then pick it.", cx);
        }
        if !picker::active().is_some_and(|args| args.allow_disks) {
            return self.say("Pick a file on this computer.", cx);
        }
        let (fs, items) = {
            let listing = self.listing.read(cx);
            let Some(location) = listing.location() else {
                return;
            };
            let rows = positions
                .iter()
                .filter_map(|&position| listing.row(position));
            let (items, _) = items_of(rows.map(|row| {
                (
                    row.entry.node,
                    row.entry.name,
                    row.entry.kind,
                    row.entry.size,
                )
            }));
            (Arc::clone(location.fs()), items)
        };
        self.busy = true;
        self.say("Copying out of the disk\u{2026}", cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_spawn(async move {
                    let dir = std::env::temp_dir()
                        .join(format!("disk-atlas-pick-{}", std::process::id()));
                    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                    let cancel = AtomicBool::new(false);
                    let summary = copy_out(
                        fs.as_ref(),
                        &items,
                        &dir,
                        &CopyOptions::default(),
                        &cancel,
                        &mut |_| {},
                    )
                    .map_err(|error| error.to_string())?;
                    Ok::<_, String>(summary.created)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match done {
                    Ok(created) if !created.is_empty() => picker::finish(&created),
                    Ok(_) => this.say("Nothing could be copied out of the disk.", cx),
                    Err(error) => {
                        tracing::warn!(%error, "picker: copying out of the disk failed");
                        this.say("Could not copy that file out of the disk.", cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Save: the folder shown and the typed name. A name already there asks first.
    fn accept_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.listing.read(cx).host_folder_path(cx) else {
            return self.say("Open a folder on this computer first.", cx);
        };
        let name = self.save_name();
        if !picker::valid_file_name(&name) {
            return self.say("Type a file name.", cx);
        }
        let path = folder.join(&name);
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let target = path.clone();
            let found = cx
                .background_spawn(async move {
                    std::fs::symlink_metadata(&target)
                        .map(|meta| meta.is_dir())
                        .ok()
                })
                .await;
            let answer = match found {
                // Free: nothing to ask.
                None => Some(true),
                Some(true) => Some(false),
                Some(false) => {
                    let asked = this.update_in(cx, |_, window, cx| {
                        window.prompt(
                            PromptLevel::Warning,
                            &format!("Replace \u{201c}{name}\u{201d}?"),
                            Some("A file with that name is already in this folder."),
                            &["Replace", "Cancel"],
                            cx,
                        )
                    });
                    match asked {
                        Ok(answer) => (answer.await == Ok(0)).then_some(true),
                        Err(_) => return,
                    }
                }
            };
            this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Some(true) => picker::finish(&[path]),
                    Some(false) => this.say("A folder with that name is already here.", cx),
                    None => cx.notify(),
                }
            })
            .ok();
        })
        .detach();
    }

    /// The filter button: opens the menu of filters above it.
    fn open_filter_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.entity().is_some() {
            self.menu.dismiss(window, cx);
            cx.notify();
            return;
        }
        let Some(args) = picker::active() else { return };
        let chosen = picker::filter_index();
        let items: Vec<MenuItem> = args
            .filters
            .iter()
            .enumerate()
            .map(|(index, filter)| {
                MenuItem::action(filter.label.clone(), PickFilter { index })
                    .checked(index == chosen)
            })
            .collect();
        let at = self.filter_at.get();
        let height = metrics::MENU_ITEM_HEIGHT * items.len() as f32 + space::S8 * 2.0;
        let position = point(at.left(), at.top() - height - space::S4);
        let focus = self.filter_focus.clone();
        self.menu.show(
            items,
            position,
            Some(focus),
            window,
            cx,
            |this, _, _, cx| {
                this.menu.clear();
                cx.notify();
            },
        );
    }

    /// A filter was chosen: the list dims what does not fit it.
    fn set_filter(&mut self, index: usize, cx: &mut Context<Self>) {
        picker::set_filter_index(index);
        self.note = None;
        // The list repaints from the listing.
        self.listing.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn cancel(&mut self) {
        picker::cancel();
    }

    /// Keys typed in the name field.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let shift = modifiers.shift;
        let command = modifiers.secondary();
        match keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                return self.accept(window, cx);
            }
            "escape" => return self.cancel(),
            "left" if modifiers.control || modifiers.alt => self.edit.word_left(shift),
            "right" if modifiers.control || modifiers.alt => self.edit.word_right(shift),
            "backspace" if modifiers.control || modifiers.alt => self.edit.delete_word_back(),
            "delete" if modifiers.control || modifiers.alt => self.edit.delete_word_forward(),
            "left" => self.edit.left(shift),
            "right" => self.edit.right(shift),
            "home" => self.edit.home(shift),
            "end" => self.edit.end(shift),
            "backspace" => self.edit.backspace(),
            "delete" => self.edit.delete(),
            "a" if command => self.edit.select_all(),
            "v" if command => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.edit.insert(pasted.lines().next().unwrap_or_default());
                }
            }
            "c" | "x" if command => {
                let range = self.edit.selection();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.edit.text()[range].to_owned(),
                    ));
                    if keystroke.key == "x" {
                        self.edit.backspace();
                    }
                }
            }
            _ if modifiers.control || modifiers.alt || modifiers.platform => return,
            _ => match crate::state::rename::typed(keystroke) {
                Some(typed) => self.edit.insert(typed),
                None => return,
            },
        }
        self.note = None;
        cx.stop_propagation();
        cx.notify();
    }
}

/// The primary button's frame: filled like the details pane's copy button, so it reads as the
/// one action. Usable or not, the caller adds the handlers.
pub(crate) fn primary_frame(
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    colors: &Colors,
) -> Stateful<Div> {
    let ring = colors.sheet;
    div()
        .id(id)
        .key_context(BUTTON)
        .track_focus(focus)
        .flex_none()
        .px(space::S16)
        .h(size::CONTROL)
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::row())
        .bg(colors.ink)
        .text_color(colors.sheet)
        .font_weight(FontWeight::BOLD)
        .border_1()
        .border_color(colors.ink)
        .focus(move |style| crate::theme::keyboard_only(style, |style| style.border_color(ring)))
        .child(label)
}

impl Render for PickerBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let Some(args) = picker::active() else {
            return div().into_any_element();
        };
        let reduced = motion::reduced(cx);
        let timing = motion::timing_for(QUICK, reduced);
        let animate = !timing.duration.is_zero();

        // The primary button cross-fades between usable and not.
        let enabled = self.plan(PEEK, cx).enabled();
        if enabled != self.enabled_drawn {
            self.enabled_drawn = enabled;
            self.flips += 1;
        }
        let (rest, from) = if enabled { (1.0, 0.4) } else { (0.4, 1.0) };
        let primary = primary_frame(
            "picker-primary",
            args.mode.button(),
            &self.primary_focus,
            &colors,
        );
        let primary = if enabled {
            primary
                .cursor_pointer()
                .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                    this.accept(window, cx);
                }))
                .on_click(cx.listener(|this, _, window, cx| this.accept(window, cx)))
        } else {
            primary
        };
        let primary = if self.flips > 1 && animate {
            primary
                .with_animation(
                    ("picker-primary-fade", self.flips),
                    timing.animation(),
                    move |button, delta| button.opacity(motion::lerp(from, rest, delta)),
                )
                .into_any_element()
        } else {
            primary.opacity(rest).into_any_element()
        };

        let cancel = outline_button("picker-cancel", "Cancel", &self.cancel_focus, &colors)
            .on_action(cx.listener(|this, _: &controls::Press, _, _| this.cancel()))
            .on_click(cx.listener(|this, _, _, _| this.cancel()));

        let mut bar = div()
            .flex_none()
            .w_full()
            .px(space::S12)
            .py(space::S8)
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .border_t_1()
            .border_color(colors.line)
            .bg(colors.sheet)
            .text_size(text::BODY.size)
            .text_color(colors.ink);

        if matches!(args.mode, PickMode::Save | PickMode::Folder) {
            let usable = self.can_make_folder(cx);
            let button = outline_button(
                "picker-new-folder",
                "New folder",
                &self.new_folder_focus,
                &colors,
            )
            .when(usable, |button| {
                button
                    .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                        this.new_folder(window, cx);
                    }))
                    .on_click(cx.listener(|this, _, window, cx| this.new_folder(window, cx)))
            })
            .when(!usable, |button| button.cursor_default().opacity(0.4));
            bar = bar.child(button);
        }

        if args.mode == PickMode::Save {
            let focused = self.name_focus.is_focused(window);
            let field = if focused {
                rename_text(
                    "picker-name-text",
                    &self.edit,
                    &colors,
                    reduced,
                    false,
                    true,
                    Some(std::rc::Rc::new(cx.listener(
                        |this: &mut Self,
                         pointer: &crate::components::text_line::FieldPointer,
                         _,
                         cx| {
                            pointer.apply(&mut this.edit);
                            cx.notify();
                        },
                    ))),
                )
                .w_full()
                .into_any_element()
            } else {
                div()
                    .w_full()
                    .overflow_hidden()
                    .px(metrics::HAIRLINE * 4.0)
                    .rounded(radius::mark())
                    .bg(colors.field)
                    .border(metrics::HAIRLINE)
                    .border_color(colors.line)
                    .child(SharedString::from(self.edit.text().to_owned()))
                    .into_any_element()
            };
            bar = bar.child(
                div()
                    .id("picker-name")
                    .track_focus(&self.name_focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.key_down(event, window, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .h(size::CONTROL)
                    .flex()
                    .items_center()
                    .child(field),
            );
        }

        // The note takes the space the name field does not.
        let note = self.note.clone().map(|note| {
            let line = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(note);
            if animate {
                line.with_animation(
                    ("picker-note", self.notes),
                    timing.animation(),
                    |line, t| line.opacity(t),
                )
                .into_any_element()
            } else {
                line.into_any_element()
            }
        });
        if args.mode == PickMode::Save {
            bar = bar.children(note);
        } else {
            bar = bar.child(note.unwrap_or_else(|| div().flex_1().into_any_element()));
        }

        if let Some(filter) = picker::current_filter() {
            let ink = colors.ink;
            let button = div()
                .id("picker-filter")
                .key_context(BUTTON)
                .track_focus(&self.filter_focus)
                .relative()
                .flex_none()
                .h(size::CONTROL)
                .px(space::S12)
                .flex()
                .items_center()
                .gap(space::S8)
                .rounded(radius::row())
                .border_1()
                .border_color(colors.line)
                .cursor_pointer()
                .hover(|style| style.bg(colors.hover))
                .focus(move |style| {
                    crate::theme::keyboard_only(style, |style| style.border_color(ink))
                })
                .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                    this.open_filter_menu(window, cx);
                }))
                .on_action(cx.listener(|this, action: &PickFilter, _, cx| {
                    this.set_filter(action.index, cx);
                }))
                .on_click(cx.listener(|this, _, window, cx| this.open_filter_menu(window, cx)))
                .child(SharedString::from(filter.label.clone()))
                .child(
                    svg()
                        .path(icon::CHEVRON)
                        .w(metrics::CHEVRON_WIDTH)
                        .h(metrics::CHEVRON_HEIGHT)
                        .text_color(colors.ink3)
                        // The menu opens above the button.
                        .with_transformation(gpui::Transformation::rotate(gpui::radians(
                            -std::f32::consts::FRAC_PI_2,
                        ))),
                )
                .child(copy_ui::measure(Rc::clone(&self.filter_at)));
            let mut wrapper = div().relative().flex_none().child(button);
            if let Some(menu) = self.menu.entity() {
                wrapper = wrapper.child(menu);
            }
            bar = bar.child(wrapper);
        }

        bar.child(cancel).child(primary).into_any_element()
    }
}
