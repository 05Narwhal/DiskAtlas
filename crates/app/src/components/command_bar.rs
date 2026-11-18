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
    Action, AnimationExt, App, ClickEvent, Div, IntoElement, Pixels, Point, SharedString, Stateful,
    Window, div, prelude::*, px, svg,
};

use crate::components::menu::MenuItem;
use crate::components::sidebar::tooltip;
use crate::keymap::{context, file_list, host_ops, workspace};
use crate::theme::{
    Colors, Icon, metrics,
    motion::{self, QUICK},
    scale::{radius, size, space, text},
};

/// One button of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// Exactly one picture is selected.
    pub picture: bool,
    /// Exactly one disk image is selected.
    pub disk_image: bool,
    /// The details pane is open.
    pub details_open: bool,
    /// Rows of a disk Disk Atlas reads can be copied to this computer.
    pub copy_to_computer: bool,
}

/// The buttons that always show, in order.
pub const MAIN: [Cmd; 9] = [
    Cmd::New,
    Cmd::Cut,
    Cmd::Copy,
    Cmd::Paste,
    Cmd::Rename,
    Cmd::Share,
    Cmd::Delete,
    Cmd::Sort,
    Cmd::View,
];

impl Cmd {
    fn icon(self) -> Icon {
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
        }
    }

    /// The word beside the icon, for the buttons that open a menu; the rest are icon only.
    fn label(self) -> Option<&'static str> {
        match self {
            Self::New => Some("New"),
            Self::Sort => Some("Sort"),
            Self::View => Some("View"),
            _ => None,
        }
    }

    /// The tooltip, and the name in the "more" menu.
    fn name(self) -> &'static str {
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
            Self::New | Self::Sort | Self::View => return None,
        })
    }

    /// Why the button is greyed, or `None` when it works.
    pub fn disabled_reason(self, facts: &BarFacts) -> Option<&'static str> {
        let edit = matches!(
            self,
            Self::New
                | Self::Cut
                | Self::Copy
                | Self::Paste
                | Self::Rename
                | Self::Share
                | Self::Delete
        );
        if edit && !facts.host {
            return Some("Disk Atlas does not write to this disk yet");
        }
        match self {
            Self::New | Self::Paste if facts.in_results => Some("Not available in search results"),
            Self::New => None,
            Self::Cut | Self::Copy | Self::Share | Self::Delete if facts.selected == 0 => {
                Some("Select something first")
            }
            Self::Rename if facts.selected != 1 => Some("Select one item to rename"),
            Self::Paste if !facts.can_paste => Some("Nothing to paste"),
            _ => None,
        }
    }

    /// An estimate of the button's width, for deciding what fits. Not drawn from.
    fn width(self) -> f32 {
        let control = f32::from(size::BAR_BUTTON);
        match self.label() {
            // Icon, a gap, the word at about 7 px a letter, and the chevron.
            Some(label) => control + 4.0 + label.len() as f32 * 7.0 + 12.0,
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
    let mut items = vec![
        MenuItem::action("Folder", host_ops::NewFolder).icon(Icon::NewFolder),
        MenuItem::action("Text file", host_ops::NewTextFile).icon(Icon::NewFile),
    ];
    if let Some(reason) = reason {
        items = items
            .into_iter()
            .map(|item| item.disabled(reason))
            .collect();
    }
    items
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
                let name = cmd.name();
                let item = match cmd {
                    Cmd::Cut => MenuItem::action(name, host_ops::CutItems),
                    Cmd::Copy => MenuItem::action(name, host_ops::CopyItems),
                    Cmd::Paste => MenuItem::action(name, host_ops::PasteItems),
                    Cmd::Rename => MenuItem::action(name, host_ops::Rename),
                    Cmd::Share => MenuItem::action(name, context::Share),
                    Cmd::Delete => MenuItem::action(name, host_ops::MoveToTrash),
                    Cmd::SetWallpaper => MenuItem::action(name, context::SetWallpaper),
                    Cmd::RotateLeft => MenuItem::action(name, context::RotateLeft),
                    Cmd::RotateRight => MenuItem::action(name, context::RotateRight),
                    Cmd::OpenImage => MenuItem::action(name, context::OpenInDiskAtlas),
                    _ => MenuItem::action(name, workspace::CopyToComputer),
                }
                .icon(cmd.icon());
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
    items.push(MenuItem::action("Select all", file_list::SelectAll).icon(Icon::SelectAll));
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

/// A press on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Cmd(Cmd),
    More,
    Preview,
    /// The chevron: hides the bar, or shows it again from the strip.
    Collapse,
}

/// Called with the button pressed and where, for a button that opens a menu.
pub type OnPress = Rc<dyn Fn(Press, Point<Pixels>, &mut Window, &mut App)>;

/// The bar for `facts`, `available` wide. `hidden` is filled with the buttons that went into the
/// "more" menu, so the explorer can build that menu.
pub fn bar(
    facts: &BarFacts,
    available: Pixels,
    colors: Colors,
    height: Pixels,
    on_press: OnPress,
    hidden: &mut Vec<Cmd>,
    cx: &App,
) -> Div {
    let context = context_cmds(facts);
    let all: Vec<Cmd> = MAIN
        .iter()
        .copied()
        .chain(context.iter().copied())
        .collect();
    let widths: Vec<f32> = all.iter().map(|cmd| cmd.width()).collect();
    let control = f32::from(size::BAR_BUTTON);
    let divider = f32::from(space::S8) * 2.0 + 1.0;
    let preview = control + 4.0 + 7.0 * "Preview".len() as f32 + 12.0;
    // The chevron button at the right end is fixed too.
    let fixed = preview + control + divider * 2.0 + f32::from(space::S8) * 2.0;
    let shown = fit(&widths, control, fixed, f32::from(available));
    hidden.clear();
    hidden.extend(all[shown..].iter().copied());

    let button_for = |cmd: Cmd| command_button(cmd, facts, colors, on_press.clone());
    let main_shown = shown.min(MAIN.len());
    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .w_full()
        .h(height)
        .px(space::S8)
        .gap(space::S4);
    for cmd in &all[..main_shown] {
        let cmd = *cmd;
        // The divider after Delete and the one after View.
        row = row.child(button_for(cmd));
        if cmd == Cmd::Delete && main_shown > MAIN.len() - 2 {
            row = row.child(divider_line(colors));
        }
        if cmd == Cmd::View {
            row = row.child(divider_line(colors));
        }
    }
    let context_shown = &all[main_shown..shown];
    if !context.is_empty() {
        let key = context_key(&context);
        let timing = motion::timing_for(QUICK, motion::reduced(cx));
        let group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S4)
            .children(context_shown.iter().map(|cmd| button_for(*cmd)));
        row = row.child(if timing.duration.is_zero() {
            group.into_any_element()
        } else {
            group
                .with_animation(
                    ("command-context", key),
                    timing.animation(),
                    |group, delta| group.opacity(delta),
                )
                .into_any_element()
        });
    }
    row.child(div().flex_1())
        .child(more_button(colors, on_press.clone(), !hidden.is_empty()))
        .child(preview_button(facts.details_open, colors, on_press.clone()))
        .child(collapse_button(colors, on_press))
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

fn divider_line(colors: Colors) -> Div {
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
        .rounded(radius::ROW)
        .text_size(text::BODY.size)
        .text_color(colors.ink)
}

fn command_button(cmd: Cmd, facts: &BarFacts, colors: Colors, on_press: OnPress) -> Stateful<Div> {
    let reason = cmd.disabled_reason(facts);
    let ink = if reason.is_some() {
        colors.ink3
    } else {
        colors.ink
    };
    let mut tip: SharedString = cmd.name().into();
    if let Some(reason) = reason {
        tip = format!("{} ({reason})", cmd.name()).into();
    }
    let button = base_button(("command", cmd as usize), cmd.label().is_some(), &colors)
        .text_color(ink)
        .child(
            svg()
                .path(cmd.icon().path())
                .size(metrics::ICON_SMALL)
                .text_color(ink),
        )
        .children(cmd.label())
        .when(cmd.opens_menu(), |button| {
            button.child(
                svg()
                    .path(Icon::ChevronDown.path())
                    .size(px(10.))
                    .text_color(ink),
            )
        })
        // A button that already shows its name needs no tooltip saying it again; the tooltip
        // sat over the button and hid the icon and label.
        .when(cmd.label().is_none() || reason.is_some(), |button| {
            button.tooltip(move |_, cx| tooltip(tip.clone(), cx))
        });
    if reason.is_some() {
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

fn preview_button(open: bool, colors: Colors, on_press: OnPress) -> Stateful<Div> {
    let (hover, pressed) = (colors.hover, colors.field);
    base_button("command-preview", true, &colors)
        .when(open, |button| button.bg(colors.field))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(|_, cx| tooltip("Show or hide the preview pane".into(), cx))
        .child(
            svg()
                .path(Icon::Sidebar.path())
                .size(metrics::ICON_SMALL)
                .text_color(if open { colors.ink } else { colors.ink2 }),
        )
        .child("Preview")
        .on_click(move |event: &ClickEvent, window, cx| {
            on_press(Press::Preview, event.position(), window, cx);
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
