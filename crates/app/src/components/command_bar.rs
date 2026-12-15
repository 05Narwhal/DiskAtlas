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

//! The command bar under the top bar (`x1-explorer-parity.md` 3.3): New, Cut, Copy, Paste,
//! Rename, Share, Delete, Sort, View, the actions that fit the selection, a "more" menu and the
//! Preview toggle.
//!
//! The decisions (what is enabled, which context actions show, how many buttons fit) are pure
//! functions of [`BarFacts`], so they are tested without a window. The explorer owns the bar:
//! it fills the facts, draws [`bar`] and handles a [`Cmd`] press, because the actions and the
//! menus live there.

use std::rc::Rc;

use gpui::{
    Action, AnimationExt, App, ClickEvent, Div, IntoElement, MouseButton, MouseDownEvent, Pixels,
    Point, SharedString, Stateful, Window, div, prelude::*, px, svg,
};

use crate::components::bar_items::{Item, Labels};
use crate::components::menu::MenuItem;
use crate::components::sidebar::tooltip;
use crate::keymap::{context, file_list, host_ops, workspace};
use crate::state::file_clipboard;
use crate::theme::{
    Colors, Icon, metrics,
    motion::{self, QUICK},
    scale::{radius, size, space, text},
};

/// One button of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmd {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Share,
    Delete,
    Sort,
    View,
    SetWallpaper,
    RotateLeft,
    RotateRight,
    OpenImage,
    CopyToComputer,
    Preview,
    Undo,
    SelectAll,
    QuickLook,
    Properties,
    Hidden,
    SpaceMap,
    Refresh,
    Up,
    Back,
    Forward,
    Terminal,
    Duplicate,
    Extract,
}

/// What the bar needs to know about the window. Filled by the explorer on every frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct BarFacts {
    /// The folder shown is on the host's own filesystem: the only place with file operations.
    pub host: bool,
    /// The list shows search results, not a folder.
    pub in_results: bool,
    /// How many rows are selected.
    pub selected: usize,
    /// Items are waiting to be pasted.
    pub can_paste: bool,
    /// The folder shown is of a phone or camera that takes files, or of a volume writing is on
    /// for: Paste and New folder work there.
    pub phone_writable: bool,
    /// The device of the folder shown deletes (a phone that allows it, a volume writing is on
    /// for).
    pub device_delete: bool,
    /// The device of the folder shown renames (a volume writing is on for).
    pub device_rename: bool,
    /// Exactly one picture is selected.
    pub picture: bool,
    /// Exactly one disk image is selected.
    pub disk_image: bool,
    /// Every selected row is an archive file of the host.
    pub archive: bool,
    /// The details pane is open.
    pub details_open: bool,
    /// Rows of a disk Disk Atlas reads can be copied to this computer.
    pub copy_to_computer: bool,
    /// What Undo would take back ("Move"), or `None` when there is nothing to undo.
    pub undo: Option<&'static str>,
    /// What Redo would do again, or `None`.
    pub redo: Option<&'static str>,
}

impl Cmd {
    pub(crate) fn icon(self) -> Icon {
        match self {
            Self::New => Icon::Plus,
            Self::Cut => Icon::Cut,
            Self::Copy => Icon::Copy,
            Self::Paste => Icon::Paste,
            Self::Rename => Icon::Rename,
            Self::Share => Icon::Share,
            Self::Delete => Icon::Delete,
            Self::Sort => Icon::Sort,
            Self::View => Icon::Sidebar,
            Self::SetWallpaper => Icon::Wallpaper,
            Self::RotateLeft => Icon::RotateLeft,
            Self::RotateRight => Icon::RotateRight,
            Self::OpenImage => Icon::Open,
            Self::CopyToComputer => Icon::CopyTo,
            Self::Preview => Icon::Sidebar,
            Self::Undo => Icon::Undo,
            Self::SelectAll => Icon::SelectAll,
            Self::QuickLook => Icon::QuickLook,
            Self::Properties => Icon::Properties,
            Self::Hidden => Icon::EyeOff,
            Self::SpaceMap => Icon::SpaceMap,
            Self::Refresh => Icon::Refresh,
            Self::Up => Icon::Up,
            Self::Back => Icon::Back,
            Self::Forward => Icon::Forward,
            Self::Terminal => Icon::Terminal,
            Self::Duplicate => Icon::Copy,
            Self::Extract => Icon::CopyTo,
        }
    }

    /// The commands the palette offers, in its order. The ones that follow the selection
    /// (wallpaper, rotate, open image, copy to this computer) come and go by themselves.
    pub const PALETTE: [Cmd; 22] = [
        Cmd::New,
        Cmd::Cut,
        Cmd::Copy,
        Cmd::Paste,
        Cmd::Duplicate,
        Cmd::Rename,
        Cmd::Delete,
        Cmd::Undo,
        Cmd::Share,
        Cmd::SelectAll,
        Cmd::Sort,
        Cmd::View,
        Cmd::Preview,
        Cmd::QuickLook,
        Cmd::Properties,
        Cmd::Hidden,
        Cmd::SpaceMap,
        Cmd::Refresh,
        Cmd::Terminal,
        Cmd::Back,
        Cmd::Forward,
        Cmd::Up,
    ];

    /// Whether the palette can hold it.
    pub fn customizable(self) -> bool {
        Self::PALETTE.contains(&self)
    }

    /// The word the saved bar uses for it.
    pub fn key(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::Rename => "rename",
            Self::Share => "share",
            Self::Delete => "delete",
            Self::Sort => "sort",
            Self::View => "view",
            Self::SetWallpaper => "wallpaper",
            Self::RotateLeft => "rotate_left",
            Self::RotateRight => "rotate_right",
            Self::OpenImage => "open_image",
            Self::CopyToComputer => "copy_to_computer",
            Self::Preview => "preview",
            Self::Undo => "undo",
            Self::SelectAll => "select_all",
            Self::QuickLook => "quick_look",
            Self::Properties => "properties",
            Self::Hidden => "hidden",
            Self::SpaceMap => "space_map",
            Self::Refresh => "refresh",
            Self::Up => "up",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Terminal => "terminal",
            Self::Duplicate => "duplicate",
            Self::Extract => "extract",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        const EVERY: [Cmd; 28] = [
            Cmd::New,
            Cmd::Cut,
            Cmd::Copy,
            Cmd::Paste,
            Cmd::Rename,
            Cmd::Share,
            Cmd::Delete,
            Cmd::Sort,
            Cmd::View,
            Cmd::SetWallpaper,
            Cmd::RotateLeft,
            Cmd::RotateRight,
            Cmd::OpenImage,
            Cmd::CopyToComputer,
            Cmd::Preview,
            Cmd::Undo,
            Cmd::SelectAll,
            Cmd::QuickLook,
            Cmd::Properties,
            Cmd::Hidden,
            Cmd::SpaceMap,
            Cmd::Refresh,
            Cmd::Up,
            Cmd::Back,
            Cmd::Forward,
            Cmd::Terminal,
            Cmd::Duplicate,
            Cmd::Extract,
        ];
        EVERY.into_iter().find(|cmd| cmd.key() == key)
    }

    /// The word beside the icon, for the buttons that open a menu; the rest are icon only.
    fn label(self) -> Option<&'static str> {
        match self {
            Self::New => Some("New"),
            Self::Sort => Some("Sort"),
            Self::View => Some("View"),
            Self::Preview => Some("Preview"),
            _ => None,
        }
    }

    /// The word beside the icon under the user's choice of labels.
    pub(crate) fn label_for(self, labels: Labels) -> Option<&'static str> {
        match labels {
            Labels::Menus => self.label(),
            Labels::Icon => None,
            // The selection-driven buttons have long names; they keep the default.
            Labels::Text if self.customizable() => Some(self.short_name()),
            Labels::Text => self.label(),
        }
    }

    pub(crate) fn short_name(self) -> &'static str {
        match self {
            Self::SelectAll => "Select all",
            Self::Terminal => "Terminal",
            Self::Hidden => "Hidden",
            Self::Duplicate => "Duplicate",
            other => other.name(),
        }
    }

    /// The tooltip, and the name in the "more" menu.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::Rename => "Rename",
            Self::Share => "Share",
            Self::Delete => "Delete",
            Self::Sort => "Sort",
            Self::View => "View",
            Self::SetWallpaper => "Set as desktop background",
            Self::RotateLeft => "Rotate left",
            Self::RotateRight => "Rotate right",
            Self::OpenImage => "Open disk image",
            Self::CopyToComputer => "Copy to this computer",
            Self::Preview => "Preview",
            Self::Undo => "Undo",
            Self::SelectAll => "Select all",
            Self::QuickLook => "Quick Look",
            Self::Properties => "Properties",
            Self::Hidden => "Hidden files",
            Self::SpaceMap => "Space map",
            Self::Refresh => "Refresh",
            Self::Up => "Up",
            Self::Back => "Back",
            Self::Forward => "Forward",
            Self::Terminal => "Open in terminal",
            Self::Duplicate => "Duplicate",
            Self::Extract => "Extract here",
        }
    }

    /// The menu this button opens, if it does not act at once.
    pub fn opens_menu(self) -> bool {
        matches!(self, Self::New | Self::Sort | Self::View)
    }

    /// The action a plain button runs.
    pub fn action(self) -> Option<Box<dyn Action>> {
        Some(match self {
            Self::Cut => host_ops::CutItems.boxed_clone(),
            Self::Copy => host_ops::CopyItems.boxed_clone(),
            Self::Paste => host_ops::PasteItems.boxed_clone(),
            Self::Rename => host_ops::Rename.boxed_clone(),
            Self::Share => context::Share.boxed_clone(),
            Self::Delete => host_ops::MoveToTrash.boxed_clone(),
            Self::SetWallpaper => context::SetWallpaper.boxed_clone(),
            Self::RotateLeft => context::RotateLeft.boxed_clone(),
            Self::RotateRight => context::RotateRight.boxed_clone(),
            Self::OpenImage => context::OpenInDiskAtlas.boxed_clone(),
            Self::CopyToComputer => workspace::CopyToComputer.boxed_clone(),
            Self::Preview => workspace::ToggleDetails.boxed_clone(),
            Self::Undo => host_ops::Undo.boxed_clone(),
            Self::SelectAll => file_list::SelectAll.boxed_clone(),
            Self::QuickLook => crate::keymap::quick_look::Toggle.boxed_clone(),
            Self::Properties => workspace::Properties.boxed_clone(),
            Self::Hidden => workspace::ToggleHidden.boxed_clone(),
            Self::SpaceMap => workspace::ShowSpaceMap.boxed_clone(),
            Self::Refresh => workspace::Refresh.boxed_clone(),
            Self::Up => workspace::GoUp.boxed_clone(),
            Self::Back => workspace::GoBack.boxed_clone(),
            Self::Forward => workspace::GoForward.boxed_clone(),
            Self::Terminal => context::OpenTerminal.boxed_clone(),
            Self::Duplicate => context::Duplicate.boxed_clone(),
            Self::Extract => context::ExtractHere.boxed_clone(),
            Self::New | Self::Sort | Self::View => return None,
        })
    }

    /// Why the button is greyed, or `None` when it works.
    pub fn disabled_reason(self, facts: &BarFacts) -> Option<&'static str> {
        // A disk, image or archive is only read: Copy works there, Cut and Paste say why not.
        if !facts.host {
            match self {
                Self::Cut => return Some(file_clipboard::READ_ONLY),
                Self::Paste if !facts.phone_writable => return Some(file_clipboard::READ_ONLY),
                _ => {}
            }
        }
        let edit = matches!(
            self,
            Self::New | Self::Rename | Self::Share | Self::Delete | Self::Duplicate
        );
        if edit && !facts.host {
            // A phone or a volume writing is on for does some of them, as its context menu does.
            let device = match self {
                Self::New => facts.phone_writable,
                Self::Delete => facts.device_delete,
                Self::Rename => facts.device_rename,
                _ => false,
            };
            if !device {
                return Some("Disk Atlas does not write to this disk yet");
            }
        }
        match self {
            Self::New | Self::Paste if facts.in_results => Some("Not available in search results"),
            Self::New => None,
            Self::Cut | Self::Copy | Self::Share | Self::Delete | Self::Duplicate
                if facts.selected == 0 =>
            {
                Some("Select something first")
            }
            Self::Undo if facts.undo.is_none() => Some("Nothing to undo"),
            Self::Rename if facts.selected != 1 => Some("Select one item to rename"),
            Self::Terminal if !facts.host => Some("Only for folders on this computer"),
            Self::QuickLook if facts.selected == 0 => Some("Select something first"),
            Self::Paste if !facts.can_paste => Some("Nothing to paste"),
            _ => None,
        }
    }

    /// An estimate of the button's width, for deciding what fits. Not drawn from.
    fn width(self, labels: Labels) -> f32 {
        let control = f32::from(size::BAR_BUTTON);
        match self.label_for(labels) {
            // Icon, a gap, the word at about 7 px a letter, and the chevron.
            Some(label) => {
                let chevron = if self.opens_menu() { 12.0 } else { 0.0 };
                control + 4.0 + label.len() as f32 * 7.0 + chevron
            }
            None => control,
        }
    }
}

/// The actions that fit the selection, in the order they show after the second divider.
pub fn context_cmds(facts: &BarFacts) -> Vec<Cmd> {
    let mut out = Vec::new();
    if facts.picture && facts.host {
        out.push(Cmd::SetWallpaper);
        out.push(Cmd::RotateLeft);
        out.push(Cmd::RotateRight);
    }
    if facts.disk_image && facts.host {
        out.push(Cmd::OpenImage);
    }
    if facts.archive && facts.host {
        out.push(Cmd::Extract);
    }
    if facts.copy_to_computer && !facts.host && facts.selected > 0 {
        out.push(Cmd::CopyToComputer);
    }
    out
}

/// A number that names a set of context actions, so a change of set restarts the cross-fade.
fn context_key(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .fold(0, |key, cmd| key * 16 + (*cmd as usize + 1))
}

/// How many of `widths` fit in `available` next to the "more" button (`more` wide) and `fixed`
/// pixels that never move (the Preview toggle and the gaps). The rest go into the menu,
/// rightmost first.
pub fn fit(widths: &[f32], more: f32, fixed: f32, available: f32) -> usize {
    let room = available - fixed;
    let mut used = 0.0;
    let mut count = 0;
    for width in widths {
        // Everything shown costs the "more" button too once something is left out.
        let last = count + 1 == widths.len();
        let reserve = if last { 0.0 } else { more };
        if used + width + reserve > room {
            break;
        }
        used += width;
        count += 1;
    }
    count
}

/// The items of the "New" menu.
pub fn new_items(facts: &BarFacts) -> Vec<MenuItem> {
    let reason = Cmd::New.disabled_reason(facts);
    let folder = MenuItem::action("Folder", host_ops::NewFolder).icon(Icon::NewFolder);
    let text = MenuItem::action("Text file", host_ops::NewTextFile).icon(Icon::NewFile);
    match reason {
        Some(reason) => vec![folder.disabled(reason), text.disabled(reason)],
        // A phone or a writing volume makes folders only.
        None if !facts.host => vec![folder, text.disabled("Only folders can be made here")],
        None => vec![folder, text],
    }
}

/// "Undo Move" or "Redo Move", greyed with `none` as its reason when there is nothing.
fn history_item(what: Option<&str>, verb: &str, none: &str, action: impl gpui::Action) -> MenuItem {
    match what {
        Some(what) => MenuItem::action(format!("{verb} {what}"), action),
        None => MenuItem::action(verb.to_owned(), action).disabled(none.to_owned()),
    }
}

/// The "more" menu: whatever did not fit, then the items that live only here.
pub fn more_items(
    hidden: &[Cmd],
    facts: &BarFacts,
    folder_image: bool,
    mut sort: Vec<MenuItem>,
    mut view: Vec<MenuItem>,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for cmd in hidden {
        let item = match cmd {
            Cmd::New => MenuItem::submenu("New", new_items(facts)).icon(cmd.icon()),
            Cmd::Sort => MenuItem::submenu("Sort by", std::mem::take(&mut sort)).icon(cmd.icon()),
            Cmd::View => MenuItem::submenu("View", std::mem::take(&mut view)).icon(cmd.icon()),
            _ => {
                let Some(action) = cmd.action() else {
                    continue;
                };
                let name = match (cmd, facts.undo) {
                    (Cmd::Undo, Some(what)) => format!("Undo {what}"),
                    _ => cmd.name().to_owned(),
                };
                let item = MenuItem::boxed(name, action).icon(cmd.icon());
                match cmd.disabled_reason(facts) {
                    Some(reason) => item.disabled(reason),
                    None => item,
                }
            }
        };
        items.push(item);
    }
    if !items.is_empty() {
        items.push(MenuItem::Separator);
    }
    // The Edit entries, named for what they act on. The bar's own Undo button, when it was
    // folded into this menu, is already above.
    if !hidden.contains(&Cmd::Undo) {
        items.push(
            history_item(facts.undo, "Undo", "Nothing to undo", host_ops::Undo).icon(Icon::Undo),
        );
    }
    items
        .push(history_item(facts.redo, "Redo", "Nothing to redo", host_ops::Redo).icon(Icon::Redo));
    items.push(MenuItem::action("Select all", file_list::SelectAll).icon(Icon::SelectAll));
    items.push(MenuItem::action(
        "Invert selection",
        file_list::InvertSelection,
    ));
    items.push(MenuItem::action(
        "Select by pattern\u{2026}",
        file_list::SelectByPattern,
    ));
    items.push(MenuItem::action(
        "Filter this folder",
        file_list::FilterFolder,
    ));
    items.push(MenuItem::action("Open disk image\u{2026}", workspace::OpenImage).icon(Icon::Open));
    if folder_image {
        items.push(
            MenuItem::action("Open disk image folder\u{2026}", workspace::OpenImageFolder)
                .icon(Icon::FolderOpen),
        );
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::action("New window", workspace::NewWindow).icon(Icon::NewWindow));
    items.push(MenuItem::action("Log", workspace::OpenLogConsole).icon(Icon::Documents));
    items.push(MenuItem::action("Settings", workspace::OpenSettings).icon(Icon::Settings));
    items
}

/// What the customizer asks the explorer to do to the bar (`x2-look-reach-preview.md` 2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOp {
    /// Put an item before position `at`.
    Insert { item: Item, at: usize },
    /// Move the item at `from` before the one at `to`.
    Move { from: usize, to: usize },
    /// Take the item at this position off.
    Remove(usize),
    /// Choose the words beside the icons.
    Labels(Labels),
    /// Back to the buttons a new install has.
    Restore,
    /// Leave the edit mode.
    Done,
}

/// A press on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Cmd(Cmd),
    More,
    /// The chevron: hides the bar, or shows it again from the strip.
    Collapse,
    /// A right click on the bar: its menu.
    Menu,
    Edit(EditOp),
}

/// Called with the button pressed and where, for a button that opens a menu.
pub type OnPress = Rc<dyn Fn(Press, Point<Pixels>, &mut Window, &mut App)>;

/// What the bar shows: the user's items, the words, and whether it is in edit mode.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    pub items: &'a [Item],
    pub labels: Labels,
    pub editing: bool,
    /// The width the bar lays out in, as the last frame measured it.
    pub available: Pixels,
    /// The height of one line of the bar.
    pub height: Pixels,
}

/// The items to lay out: the user's, with the buttons that follow the selection placed after
/// the last item before the first flexible space (or at the end).
fn flow(items: &[Item], context: &[Cmd]) -> Vec<Item> {
    let mut flow = items.to_vec();
    let at = flow
        .iter()
        .position(|item| *item == Item::Space)
        .unwrap_or(flow.len());
    for (offset, cmd) in context.iter().enumerate() {
        flow.insert(at + offset, Item::Cmd(*cmd));
    }
    flow
}

/// The bar for `facts`, `available` wide. `hidden` is filled with the buttons that went into the
/// "more" menu, so the explorer can build that menu.
pub fn bar(
    facts: &BarFacts,
    look: Look<'_>,
    colors: Colors,
    on_press: OnPress,
    hidden: &mut Vec<Cmd>,
    cx: &App,
) -> Div {
    hidden.clear();
    if look.editing {
        return crate::components::customize::edit_bar(facts, look, colors, on_press);
    }
    let context = context_cmds(facts);
    let all = flow(look.items, &context);
    let control = f32::from(size::BAR_BUTTON);
    let divider = f32::from(space::S8) * 2.0 + 1.0;
    let widths: Vec<f32> = all
        .iter()
        .map(|item| match item {
            Item::Cmd(cmd) => cmd.width(look.labels),
            Item::Divider => divider,
            Item::Space => 0.0,
        })
        .collect();
    // The chevron button at the right end is fixed too.
    let fixed = control + f32::from(space::S8) * 2.0 + f32::from(space::S4);
    let mut shown = fit(&widths, control, fixed, f32::from(look.available)).min(all.len());
    // A divider left at the cut points at nothing.
    while shown > 0 && all[shown - 1] == Item::Divider && shown < all.len() {
        shown -= 1;
    }
    hidden.extend(all[shown..].iter().filter_map(|item| match item {
        Item::Cmd(cmd) => Some(*cmd),
        _ => None,
    }));

    let key = context_key(&context);
    let timing = motion::timing_for(QUICK, motion::reduced(cx));
    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .w_full()
        .h(look.height)
        .px(space::S8)
        .gap(space::S4);
    for item in &all[..shown] {
        row = row.child(match item {
            Item::Cmd(cmd) => {
                let button =
                    command_button(*cmd, facts, look.labels, colors, on_press.clone(), true);
                if context.contains(cmd) && !timing.duration.is_zero() {
                    // A button that comes with the selection fades in.
                    button
                        .with_animation(
                            ("command-context", key * 32 + *cmd as usize),
                            timing.animation(),
                            |button, delta| button.opacity(delta),
                        )
                        .into_any_element()
                } else {
                    button.into_any_element()
                }
            }
            Item::Divider => divider_line(colors).into_any_element(),
            Item::Space => div().flex_1().into_any_element(),
        });
    }
    if !all[..shown].contains(&Item::Space) {
        row = row.child(div().flex_1());
    }
    let menu = on_press.clone();
    row.child(more_button(colors, on_press.clone(), !hidden.is_empty()))
        .child(collapse_button(colors, on_press))
        .on_mouse_down(
            MouseButton::Right,
            move |event: &MouseDownEvent, window, cx| {
                menu(Press::Menu, event.position, window, cx);
            },
        )
}

/// The bar in its slot: the bar, the strip when collapsed, or, while it opens or closes, the
/// bar in a box whose height follows `reveal`.
pub fn slot(
    bar: Div,
    strip: Stateful<Div>,
    full: Pixels,
    collapsed: bool,
    reveal: Option<motion::Reveal>,
) -> gpui::AnyElement {
    match reveal {
        Some(reveal) => div()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .h(Pixels::from(f32::from(full) * reveal.extent).max(size::REVEAL_STRIP))
            .child(bar.opacity(reveal.opacity))
            .into_any_element(),
        None if collapsed => strip.into_any_element(),
        None => bar.into_any_element(),
    }
}

/// What takes the bar's place while it is collapsed: a thin strip that opens it on a click.
pub fn reveal_strip(colors: Colors, on_press: OnPress) -> Stateful<Div> {
    let hover = colors.hover;
    div()
        .id("command-reveal")
        .flex_none()
        .w_full()
        .h(size::REVEAL_STRIP)
        .cursor_pointer()
        .border_b_1()
        .border_color(colors.line)
        .hover(move |style| style.bg(hover))
        .tooltip(|_, cx| tooltip("Show the toolbar".into(), cx))
        .on_click(move |event: &ClickEvent, window, cx| {
            on_press(Press::Collapse, event.position(), window, cx);
        })
}

fn collapse_button(colors: Colors, on_press: OnPress) -> Stateful<Div> {
    let (hover, pressed) = (colors.hover, colors.field);
    base_button("command-collapse", false, &colors)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(|_, cx| tooltip("Hide the toolbar".into(), cx))
        .child(
            svg()
                .path(Icon::ChevronUp.path())
                .size(metrics::ICON_SMALL)
                .text_color(colors.ink2),
        )
        .on_click(move |event: &ClickEvent, window, cx| {
            on_press(Press::Collapse, event.position(), window, cx);
        })
}

pub(crate) fn divider_line(colors: Colors) -> Div {
    div()
        .flex_none()
        .w(metrics::HAIRLINE)
        .h(space::S16)
        .mx(space::S8)
        .bg(colors.line)
}

fn base_button(id: impl Into<gpui::ElementId>, wide: bool, colors: &Colors) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(space::S4)
        .h(size::BAR_BUTTON)
        .min_w(size::BAR_BUTTON)
        .when(wide, |button| button.px(space::S8))
        .rounded(radius::row())
        .text_size(text::BODY.size)
        .text_color(colors.ink)
}

pub(crate) fn command_button(
    cmd: Cmd,
    facts: &BarFacts,
    labels: Labels,
    colors: Colors,
    on_press: OnPress,
    live: bool,
) -> Stateful<Div> {
    let reason = if live {
        cmd.disabled_reason(facts)
    } else {
        None
    };
    let ink = if reason.is_some() {
        colors.ink3
    } else {
        colors.ink
    };
    let mut tip: SharedString = cmd.name().into();
    if let Some(reason) = reason {
        tip = format!("{} ({reason})", cmd.name()).into();
    }
    let label = cmd.label_for(labels);
    let on = cmd == Cmd::Preview && facts.details_open;
    let icon_ink = if cmd == Cmd::Preview && !on {
        colors.ink2
    } else {
        ink
    };
    let button = base_button(("command", cmd as usize), label.is_some(), &colors)
        .text_color(ink)
        .when(on, |button| button.bg(colors.field))
        .child(
            svg()
                .path(cmd.icon().path())
                .size(metrics::ICON_SMALL)
                .text_color(icon_ink),
        )
        .children(label)
        .when(cmd.opens_menu() && labels != Labels::Icon, |button| {
            button.child(
                svg()
                    .path(Icon::ChevronDown.path())
                    .size(px(10.))
                    .text_color(ink),
            )
        })
        // A button that already shows its name needs no tooltip saying it again; the tooltip
        // sat over the button and hid the icon and label.
        .when(live && (label.is_none() || reason.is_some()), |button| {
            button.tooltip(move |_, cx| tooltip(tip.clone(), cx))
        });
    if reason.is_some() || !live {
        return button;
    }
    let (hover, pressed) = (colors.hover, colors.field);
    button
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .on_click(move |event: &ClickEvent, window, cx| {
            on_press(Press::Cmd(cmd), event.position(), window, cx);
        })
}

fn more_button(colors: Colors, on_press: OnPress, _has_hidden: bool) -> Stateful<Div> {
    let (hover, pressed) = (colors.hover, colors.field);
    base_button("command-more", false, &colors)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(|_, cx| tooltip("More".into(), cx))
        .child(
            svg()
                .path(Icon::More.path())
                .size(metrics::ICON_SMALL)
                .text_color(colors.ink),
        )
        .on_click(move |event: &ClickEvent, window, cx| {
            on_press(Press::More, event.position(), window, cx);
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> BarFacts {
        BarFacts {
            host: true,
            ..BarFacts::default()
        }
    }

    #[test]
    fn buttons_grey_instead_of_vanishing_when_nothing_is_selected() {
        let f = facts();
        for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Share, Cmd::Delete, Cmd::Rename] {
            assert!(cmd.disabled_reason(&f).is_some(), "{cmd:?}");
        }
        let one = BarFacts { selected: 1, ..f };
        for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Share, Cmd::Delete, Cmd::Rename] {
            assert!(cmd.disabled_reason(&one).is_none(), "{cmd:?}");
        }
        let two = BarFacts { selected: 2, ..f };
        assert!(Cmd::Rename.disabled_reason(&two).is_some());
        assert!(Cmd::Delete.disabled_reason(&two).is_none());
    }

    #[test]
    fn nothing_edits_a_disk_or_search_results() {
        let disk = BarFacts {
            host: false,
            selected: 1,
            can_paste: true,
            ..BarFacts::default()
        };
        for cmd in [Cmd::New, Cmd::Cut, Cmd::Paste, Cmd::Delete] {
            assert!(cmd.disabled_reason(&disk).is_some(), "{cmd:?}");
        }
        let results = BarFacts {
            in_results: true,
            can_paste: true,
            selected: 1,
            ..facts()
        };
        assert!(Cmd::New.disabled_reason(&results).is_some());
        assert!(Cmd::Paste.disabled_reason(&results).is_some());
        assert!(Cmd::Copy.disabled_reason(&results).is_none());
        // Sort and View work everywhere.
        assert!(Cmd::Sort.disabled_reason(&disk).is_none());
        assert!(Cmd::View.disabled_reason(&disk).is_none());
    }

    #[test]
    fn a_disk_gives_copy_and_says_why_not_cut_and_paste() {
        let disk = BarFacts {
            selected: 1,
            can_paste: true,
            ..BarFacts::default()
        };
        assert_eq!(Cmd::Copy.disabled_reason(&disk), None);
        for cmd in [Cmd::Cut, Cmd::Paste] {
            assert_eq!(cmd.disabled_reason(&disk), Some(file_clipboard::READ_ONLY));
        }
        let phone = BarFacts {
            phone_writable: true,
            ..disk
        };
        assert_eq!(Cmd::Paste.disabled_reason(&phone), None);
        assert_eq!(Cmd::New.disabled_reason(&phone), None);
        // A phone that does not delete or rename keeps those greyed.
        assert!(Cmd::Delete.disabled_reason(&phone).is_some());
        assert!(Cmd::Rename.disabled_reason(&phone).is_some());
    }

    #[test]
    fn a_volume_writing_is_on_for_gets_new_rename_and_delete() {
        let volume = BarFacts {
            selected: 1,
            phone_writable: true,
            device_delete: true,
            device_rename: true,
            ..BarFacts::default()
        };
        for cmd in [Cmd::New, Cmd::Rename, Cmd::Delete] {
            assert_eq!(cmd.disabled_reason(&volume), None, "{cmd:?}");
        }
        // Still nothing the host alone does.
        for cmd in [Cmd::Cut, Cmd::Duplicate, Cmd::Share, Cmd::Terminal] {
            assert!(cmd.disabled_reason(&volume).is_some(), "{cmd:?}");
        }
        let greyed = |item: &MenuItem| {
            matches!(
                item,
                MenuItem::Action {
                    enabled: crate::components::menu::Enabled::No { .. },
                    ..
                }
            )
        };
        let items = new_items(&volume);
        assert!(!greyed(&items[0]), "Folder");
        assert!(greyed(&items[1]), "Text file");
    }

    #[test]
    fn context_actions_follow_the_selection() {
        assert!(context_cmds(&facts()).is_empty());
        let picture = BarFacts {
            picture: true,
            selected: 1,
            ..facts()
        };
        assert_eq!(
            context_cmds(&picture),
            vec![Cmd::SetWallpaper, Cmd::RotateLeft, Cmd::RotateRight]
        );
        let disk_rows = BarFacts {
            host: false,
            copy_to_computer: true,
            selected: 2,
            ..BarFacts::default()
        };
        assert_eq!(context_cmds(&disk_rows), vec![Cmd::CopyToComputer]);
        let nothing_selected = BarFacts {
            selected: 0,
            ..disk_rows
        };
        assert!(context_cmds(&nothing_selected).is_empty());
    }

    #[test]
    fn selection_buttons_go_before_the_first_flexible_space() {
        let items = [Item::Cmd(Cmd::New), Item::Space, Item::Cmd(Cmd::Preview)];
        let laid = flow(&items, &[Cmd::RotateLeft, Cmd::RotateRight]);
        assert_eq!(
            laid,
            vec![
                Item::Cmd(Cmd::New),
                Item::Cmd(Cmd::RotateLeft),
                Item::Cmd(Cmd::RotateRight),
                Item::Space,
                Item::Cmd(Cmd::Preview)
            ]
        );
        // With no space they follow the last item; with no items they stand alone.
        assert_eq!(
            flow(&[Item::Cmd(Cmd::New)], &[Cmd::OpenImage]),
            vec![Item::Cmd(Cmd::New), Item::Cmd(Cmd::OpenImage)]
        );
        assert_eq!(
            flow(&[], &[Cmd::OpenImage]),
            vec![Item::Cmd(Cmd::OpenImage)]
        );
    }

    #[test]
    fn fit_moves_items_into_the_menu_from_the_right() {
        let widths = [32.0; 10];
        // Everything fits: no room reserved for the menu button.
        assert_eq!(fit(&widths, 32.0, 100.0, 500.0), 10);
        // 232 px of room: seven buttons (224) would leave no room for "more", six do.
        assert_eq!(fit(&widths, 32.0, 100.0, 332.0), 6);
        // Nothing fits, and a negative room never panics.
        assert_eq!(fit(&widths, 32.0, 100.0, 50.0), 0);
        assert_eq!(fit(&[], 32.0, 100.0, 500.0), 0);
    }
}
