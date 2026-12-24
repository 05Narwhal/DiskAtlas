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

//! The one menu component (`r10-everyday.md` 6.1): a list of items that opens at a point, with
//! one level of submenus. The search filter menus use it; the context menus of R11.2 will.
//!
//! The owner builds the [`MenuItem`]s, creates a [`Menu`] entity, draws it as a child of one of
//! its own elements and listens for [`MenuEvent::Closed`] to drop it. A chosen item's action is
//! dispatched to the element that was focused before the menu opened (`return_to`), so a menu
//! item and its key binding are the same code path; the shortcut shown beside an item is read
//! from the keymap for that element, never typed.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Action, AnimationExt, AnyElement, App, Bounds, Context, Corner, Div, Entity, EventEmitter,
    FocusHandle, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, Render, ScrollWheelEvent, SharedString, Stateful, Subscription, Task, Window, anchored,
    canvas, deferred, div, point, prelude::*, px, svg,
};

use crate::assets::icon;
use crate::components::sidebar::tooltip;
use crate::keymap::{MENU, menu};
use crate::theme::{
    Colors, Glyph, Icon, Theme, metrics, motion,
    scale::{elevation, radius, space, text},
};

/// Whether an item can be chosen.
pub enum Enabled {
    Yes,
    /// Greyed; `reason` is its tooltip ("Nothing to paste").
    No {
        reason: SharedString,
    },
}

/// One row of a menu.
pub enum MenuItem {
    Action {
        label: SharedString,
        /// Dispatched to the element that was focused before the menu opened.
        action: Box<dyn Action>,
        glyph: Option<&'static str>,
        /// A filled dot in this colour replaces the glyph (the Label menu, X2 L4).
        dot: Option<gpui::Hsla>,
        /// `Some(true)` draws a check mark; `Some(false)` and `None` draw nothing.
        checked: Option<bool>,
        enabled: Enabled,
        /// The menu stays open after the item is chosen (a toggle in a list of toggles).
        keep_open: bool,
    },
    /// Opens a menu to the right (or left, at the window's edge). One level deep only.
    Submenu {
        label: SharedString,
        glyph: Option<&'static str>,
        items: Vec<MenuItem>,
    },
    /// An icon button. Consecutive ones draw as one action row at the top of a menu; `tip` is the
    /// tooltip (the shortcut is added to it). Left and Right move along the row.
    IconButton {
        icon: Icon,
        tip: SharedString,
        action: Box<dyn Action>,
        enabled: Enabled,
    },
    Separator,
}

impl MenuItem {
    /// An enabled item that dispatches `action`.
    pub fn action(label: impl Into<SharedString>, action: impl Action) -> Self {
        MenuItem::Action {
            label: label.into(),
            action: Box::new(action),
            glyph: None,
            dot: None,
            checked: None,
            enabled: Enabled::Yes,
            keep_open: false,
        }
    }

    /// An enabled item that dispatches an action already boxed.
    pub fn boxed(label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        MenuItem::Action {
            label: label.into(),
            action,
            glyph: None,
            dot: None,
            checked: None,
            enabled: Enabled::Yes,
            keep_open: false,
        }
    }

    /// A submenu.
    pub fn submenu(label: impl Into<SharedString>, items: Vec<MenuItem>) -> Self {
        MenuItem::Submenu {
            label: label.into(),
            glyph: None,
            items,
        }
    }

    /// An icon button of the action row.
    #[allow(dead_code, reason = "the context menus of E2 use it")]
    pub fn icon_button(icon: Icon, tip: impl Into<SharedString>, action: impl Action) -> Self {
        MenuItem::IconButton {
            icon,
            tip: tip.into(),
            action: Box::new(action),
            enabled: Enabled::Yes,
        }
    }

    /// Puts a kind glyph in the icon column.
    #[allow(dead_code, reason = "the context menus of E2 use it")]
    pub fn glyph(self, new: Glyph) -> Self {
        self.with_icon_path(new.path())
    }

    /// Puts `icon` in the icon column.
    #[allow(dead_code, reason = "the context menus of E2 use it")]
    pub fn icon(self, icon: Icon) -> Self {
        self.with_icon_path(icon.path())
    }

    fn with_icon_path(mut self, path: &'static str) -> Self {
        match &mut self {
            MenuItem::Action { glyph, .. } | MenuItem::Submenu { glyph, .. } => *glyph = Some(path),
            MenuItem::IconButton { .. } | MenuItem::Separator => {}
        }
        self
    }

    /// Draws a filled dot in `colour` in the icon column.
    pub fn dot(mut self, colour: gpui::Hsla) -> Self {
        if let MenuItem::Action { dot, .. } = &mut self {
            *dot = Some(colour);
        }
        self
    }

    /// Draws a check mark when `on`.
    pub fn checked(mut self, on: bool) -> Self {
        if let MenuItem::Action { checked, .. } = &mut self {
            *checked = Some(on);
        }
        self
    }

    /// Keeps the menu open when this item is chosen.
    pub fn keep_open(mut self) -> Self {
        if let MenuItem::Action { keep_open, .. } = &mut self {
            *keep_open = true;
        }
        self
    }

    /// Greys the item; `reason` is its tooltip.
    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        if let MenuItem::Action { enabled, .. } | MenuItem::IconButton { enabled, .. } = &mut self {
            *enabled = Enabled::No {
                reason: reason.into(),
            };
        }
        self
    }

    fn label(&self) -> Option<&str> {
        match self {
            MenuItem::Action { label, .. } | MenuItem::Submenu { label, .. } => Some(label),
            MenuItem::IconButton { .. } | MenuItem::Separator => None,
        }
    }

    fn is_icon_button(&self) -> bool {
        matches!(self, MenuItem::IconButton { .. })
    }

    /// True when the keyboard can stop on the item.
    fn is_selectable(&self) -> bool {
        match self {
            MenuItem::Action { enabled, .. } | MenuItem::IconButton { enabled, .. } => {
                matches!(enabled, Enabled::Yes)
            }
            MenuItem::Submenu { .. } => true,
            MenuItem::Separator => false,
        }
    }
}

/// Why a menu closed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CloseReason {
    /// An item was chosen.
    Chosen,
    /// Escape on the top level.
    Escape,
    /// A left click outside; it was not passed on.
    Outside,
    /// A right click outside, at this point of the window; it was not passed on, so the owner may
    /// open the menu of that place.
    OutsideRight(Point<Pixels>),
    /// The wheel turned outside the menu.
    Scroll,
    /// The window lost the focus.
    Blur,
    /// The focus went to something else.
    FocusLost,
    /// Tab: closed, and the focus moved to the next control.
    TabNext,
    /// Shift+Tab: closed, and the focus moved to the previous control.
    TabPrev,
    /// The owner closed it (navigation).
    Owner,
}

/// What a [`Menu`] tells its owner.
pub enum MenuEvent {
    /// The menu is over; drop it.
    Closed(CloseReason),
}

// ---- pure logic ----------------------------------------------------------------------------

/// The first selectable row.
fn first_selectable(selectable: &[bool]) -> Option<usize> {
    selectable.iter().position(|s| *s)
}

/// The last selectable row.
fn last_selectable(selectable: &[bool]) -> Option<usize> {
    selectable.iter().rposition(|s| *s)
}

/// The row one step from `from` in the given direction, skipping rows the keyboard cannot stop
/// on. At the end it wraps to the other end when `wrap`, otherwise it gives `None` (the cursor
/// stays). From no row, forward is the first and backward the last.
fn step(selectable: &[bool], from: Option<usize>, forward: bool, wrap: bool) -> Option<usize> {
    let n = selectable.len();
    let ok = |i: &usize| selectable.get(*i).copied().unwrap_or(false);
    match (from, forward) {
        (None, true) => first_selectable(selectable),
        (None, false) => last_selectable(selectable),
        (Some(i), true) => {
            let i = i.min(n);
            (i + 1..n).find(ok).or_else(|| {
                if wrap {
                    (0..=i.min(n.saturating_sub(1))).find(ok)
                } else {
                    None
                }
            })
        }
        (Some(i), false) => {
            let i = i.min(n);
            (0..i).rev().find(ok).or_else(|| {
                if wrap {
                    (i.min(n)..n).rev().find(ok)
                } else {
                    None
                }
            })
        }
    }
}

/// Where a vertical step lands when it leaves the action row: `row[i]` is true for an icon button.
/// The row is one stop for Up and Down, so a step from inside it starts from its edge.
fn step_edge(row: &[bool], from: usize, forward: bool) -> usize {
    let mut at = from;
    if forward {
        while row.get(at + 1).copied().unwrap_or(false) {
            at += 1;
        }
    } else {
        while at > 0 && row.get(at - 1).copied().unwrap_or(false) {
            at -= 1;
        }
    }
    at
}

/// The neighbour of icon button `from` in the row (Left or Right), or `None` at the row's end.
fn row_neighbour(row: &[bool], selectable: &[bool], from: usize, right: bool) -> Option<usize> {
    let mut at = from;
    loop {
        at = if right { at + 1 } else { at.checked_sub(1)? };
        if !row.get(at).copied().unwrap_or(false) {
            return None;
        }
        if selectable.get(at).copied().unwrap_or(false) {
            return Some(at);
        }
    }
}

/// The height each item adds to a panel: the action row counts once, on its first button.
fn row_heights(items: &[MenuItem], item: f32, separator: f32) -> Vec<f32> {
    let mut previous_button = false;
    items
        .iter()
        .map(|it| {
            let button = it.is_icon_button();
            let h = match it {
                MenuItem::Separator => separator,
                _ if button && previous_button => 0.0,
                _ => item,
            };
            previous_button = button;
            h
        })
        .collect()
}

/// The next selectable row after `from` (wrapping, `from` last) whose label starts with `typed`,
/// ignoring case.
fn jump_letter(
    labels: &[Option<&str>],
    selectable: &[bool],
    from: Option<usize>,
    typed: char,
) -> Option<usize> {
    let n = labels.len();
    let start = from.map_or(0, |i| i + 1);
    (0..n).map(|k| (start + k) % n.max(1)).find(|&i| {
        selectable.get(i).copied().unwrap_or(false)
            && labels[i]
                .and_then(|label| label.chars().next())
                .is_some_and(|first| first.to_lowercase().eq(typed.to_lowercase()))
    })
}

/// Which side of its parent a submenu opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Right,
    Left,
}

/// Right of the parent unless it would pass the window's edge (less `margin`) and the left has
/// more room. All numbers are window pixels.
fn submenu_side(
    parent_left: f32,
    parent_right: f32,
    width: f32,
    window_width: f32,
    margin: f32,
) -> Side {
    let room_right = window_width - margin - parent_right;
    let room_left = parent_left - margin;
    if room_right >= width || room_right >= room_left {
        Side::Right
    } else {
        Side::Left
    }
}

/// Distance from the top of a menu's content to the top of row `index`, given each item's height.
fn item_top(heights: &[f32], index: usize) -> f32 {
    heights.iter().take(index).sum()
}

/// A keystroke as shown at the right of an item: "Ctrl+Shift+C", or "⌃⇧C" on macOS.
fn shortcut_text(modifiers: &Modifiers, key: &str, mac: bool) -> String {
    let mut out = String::new();
    let mut part = |mac_symbol: &str, name: &str| {
        if mac {
            out.push_str(mac_symbol);
        } else {
            out.push_str(name);
            out.push('+');
        }
    };
    if modifiers.control {
        part("\u{2303}", "Ctrl");
    }
    if modifiers.alt {
        part("\u{2325}", "Alt");
    }
    if modifiers.shift {
        part("\u{21E7}", "Shift");
    }
    if modifiers.platform {
        part(
            "\u{2318}",
            if cfg!(target_os = "windows") {
                "Win"
            } else {
                "Super"
            },
        );
    }
    out.push_str(&key_label(key));
    out
}

/// The name of a key: letters upper case, the rest as a word.
fn key_label(key: &str) -> String {
    match key {
        "escape" => "Esc".into(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDn".into(),
        "backspace" => "Backspace".into(),
        _ => {
            let mut chars = key.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// The text at the right of each item of `items`, from the keymap as it applies to `target`
/// (the element the action will be dispatched to).
fn shortcuts_for(
    items: &[MenuItem],
    target: Option<&FocusHandle>,
    window: &Window,
) -> Vec<Option<SharedString>> {
    items
        .iter()
        .map(|item| {
            let (MenuItem::Action { action, .. } | MenuItem::IconButton { action, .. }) = item
            else {
                return None;
            };
            let bindings = match target {
                Some(target) => window.bindings_for_action_in(action.as_ref(), target),
                None => window.bindings_for_action(action.as_ref()),
            };
            let binding = bindings.last()?;
            let text = binding
                .keystrokes()
                .iter()
                .map(|k| shortcut_text(k.modifiers(), k.key(), cfg!(target_os = "macos")))
                .collect::<Vec<_>>()
                .join(" ");
            Some(SharedString::from(text))
        })
        .collect()
}

// ---- the slot an owner keeps its menu in ------------------------------------------------

/// The context menu an owner has open, if any. The owner draws [`MenuSlot::entity`] as a child of
/// one of its elements and clears the slot when the menu closes.
#[derive(Default)]
pub struct MenuSlot {
    open: Option<(Entity<Menu>, Subscription)>,
}

impl MenuSlot {
    /// The menu to draw.
    pub fn entity(&self) -> Option<Entity<Menu>> {
        self.open.as_ref().map(|(menu, _)| menu.clone())
    }

    /// Forgets the menu. Call it from the `on_closed` of [`MenuSlot::show`].
    pub fn clear(&mut self) {
        self.open = None;
    }

    /// Closes the menu from outside (navigation) and forgets it.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut App) {
        if let Some((menu, _)) = self.open.take() {
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
    }

    /// Opens a menu of `items` at `position` (replacing one that is open). `return_to` is the
    /// element chosen actions go to and the focus goes back to. `on_closed` hears why it closed
    /// and must call [`MenuSlot::clear`]. A right click outside closes the menu and still reaches
    /// what lies under the pointer (the backdrop does not block it), so the menu of that place
    /// opens in its owner.
    pub fn show<T: 'static>(
        &mut self,
        items: Vec<MenuItem>,
        position: Point<Pixels>,
        return_to: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<T>,
        on_closed: impl Fn(&mut T, CloseReason, &mut Window, &mut Context<T>) + 'static,
    ) {
        let menu = cx.new(|cx| Menu::new(items, position, return_to, window, cx));
        let subscription = cx.subscribe_in(
            &menu,
            window,
            move |this, _, event: &MenuEvent, window, cx| {
                let MenuEvent::Closed(reason) = event;
                on_closed(this, *reason, window, cx);
            },
        );
        self.open = Some((menu, subscription));
        cx.notify();
    }
}

// ---- the view ------------------------------------------------------------------------------

/// An open menu. See the module documentation.
pub struct Menu {
    items: Vec<MenuItem>,
    /// The shortcut text of each top-level item, and of each item of each submenu.
    shortcuts: Vec<Option<SharedString>>,
    sub_shortcuts: Vec<Vec<Option<SharedString>>>,
    position: Point<Pixels>,
    return_to: Option<FocusHandle>,
    focus: FocusHandle,
    /// The highlighted top-level row.
    cursor: Option<usize>,
    /// The top-level row whose submenu is open.
    open_sub: Option<usize>,
    /// The highlighted row of the open submenu.
    sub_cursor: Option<usize>,
    /// True while the keyboard works in the submenu.
    in_sub: bool,
    wrap: bool,
    /// True once the keyboard moved the highlight: only then does the focus ring draw (a mouse
    /// hover is a fill, never a ring).
    keyboard: bool,
    reduced_motion: bool,
    closed: bool,
    /// Where the top-level panel was last drawn, for placing a submenu.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    rest: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<MenuEvent> for Menu {}

impl Menu {
    /// A menu of `items` opening at `position` (window pixels, its top-left corner). Takes the
    /// focus; gives it back to `return_to` when it closes, and dispatches chosen actions there.
    pub fn new(
        items: Vec<MenuItem>,
        position: Point<Pixels>,
        return_to: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let return_to = return_to.or_else(|| window.focused(cx));
        let focus = cx.focus_handle();
        let subscriptions = vec![
            // Focus moving anywhere else (Ctrl+F, a click that reached another window) ends the
            // menu without taking the focus back.
            cx.on_focus_out(&focus, window, |this, _, window, cx| {
                this.close(CloseReason::FocusLost, window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.close(CloseReason::Blur, window, cx);
                }
            }),
        ];
        let mut menu = Self {
            items: Vec::new(),
            shortcuts: Vec::new(),
            sub_shortcuts: Vec::new(),
            position,
            return_to,
            focus,
            cursor: None,
            open_sub: None,
            sub_cursor: None,
            in_sub: false,
            wrap: true,
            keyboard: false,
            reduced_motion: motion::reduced(cx),
            closed: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            rest: None,
            _subscriptions: subscriptions,
        };
        menu.install(items, window);
        window.focus(&menu.focus);
        menu
    }

    /// Whether Up on the first row goes to the last (and Down the other way). Default true.
    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    /// The row highlighted when the menu opens.
    pub fn cursor(mut self, cursor: Option<usize>) -> Self {
        self.cursor = cursor;
        self
    }

    /// Replaces the items (a toggle was chosen and the checks changed); the cursor stays.
    pub fn set_items(&mut self, items: Vec<MenuItem>, window: &Window, cx: &mut Context<Self>) {
        self.install(items, window);
        let n = self.items.len();
        self.cursor = self.cursor.filter(|i| *i < n);
        if self.open_sub.is_some_and(|i| i >= n) {
            self.open_sub = None;
            self.sub_cursor = None;
            self.in_sub = false;
        }
        cx.notify();
    }

    fn install(&mut self, items: Vec<MenuItem>, window: &Window) {
        let target = self.return_to.as_ref();
        self.shortcuts = shortcuts_for(&items, target, window);
        self.sub_shortcuts = items
            .iter()
            .map(|item| match item {
                MenuItem::Submenu { items, .. } => shortcuts_for(items, target, window),
                _ => Vec::new(),
            })
            .collect();
        self.items = items;
    }

    /// Closes the menu from outside (navigation).
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(CloseReason::Owner, window, cx);
    }

    fn close(&mut self, reason: CloseReason, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.rest = None;
        let gives_focus_back = !matches!(reason, CloseReason::Blur | CloseReason::FocusLost);
        if gives_focus_back && let Some(target) = &self.return_to {
            window.focus(target);
        }
        match reason {
            CloseReason::TabNext => window.focus_next(),
            CloseReason::TabPrev => window.focus_prev(),
            _ => {}
        }
        cx.emit(MenuEvent::Closed(reason));
        cx.notify();
    }

    /// The items the keyboard is working in.
    fn level(&self, in_sub: bool) -> &[MenuItem] {
        if in_sub
            && let Some(MenuItem::Submenu { items, .. }) =
                self.open_sub.and_then(|i| self.items.get(i))
        {
            return items;
        }
        &self.items
    }

    fn selectable(items: &[MenuItem]) -> Vec<bool> {
        items.iter().map(MenuItem::is_selectable).collect()
    }

    fn current(&self) -> Option<usize> {
        if self.in_sub {
            self.sub_cursor
        } else {
            self.cursor
        }
    }

    fn set_current(&mut self, index: Option<usize>) {
        if self.in_sub {
            self.sub_cursor = index;
        } else {
            self.cursor = index;
        }
    }

    fn move_cursor(&mut self, forward: bool, cx: &mut Context<Self>) {
        let items = self.level(self.in_sub);
        let selectable = Self::selectable(items);
        let row: Vec<bool> = items.iter().map(MenuItem::is_icon_button).collect();
        // The action row is one stop: leave it from its edge in the direction of travel.
        let from = self.current().map(|at| {
            if row.get(at).copied().unwrap_or(false) {
                step_edge(&row, at, forward)
            } else {
                at
            }
        });
        if let Some(mut next) = step(&selectable, from, forward, self.wrap) {
            // Arriving from below lands on the row's first button, as arriving from above does.
            if forward || !row.get(next).copied().unwrap_or(false) {
                self.set_current(Some(next));
            } else {
                while let Some(prev) = next.checked_sub(1) {
                    if !row.get(prev).copied().unwrap_or(false) || !selectable[prev] {
                        break;
                    }
                    next = prev;
                }
                self.set_current(Some(next));
            }
            self.keyboard = true;
            cx.notify();
        }
    }

    fn move_to_end(&mut self, last: bool, cx: &mut Context<Self>) {
        let selectable = Self::selectable(self.level(self.in_sub));
        let target = if last {
            last_selectable(&selectable)
        } else {
            first_selectable(&selectable)
        };
        if target.is_some() {
            self.set_current(target);
            self.keyboard = true;
            cx.notify();
        }
    }

    /// Opens the submenu of top-level row `index`; with `keyboard` the keyboard goes into it.
    fn open_submenu(&mut self, index: usize, keyboard: bool, cx: &mut Context<Self>) {
        let Some(MenuItem::Submenu { items, .. }) = self.items.get(index) else {
            return;
        };
        let first = first_selectable(&Self::selectable(items));
        self.rest = None;
        self.cursor = Some(index);
        self.open_sub = Some(index);
        if keyboard {
            self.keyboard = true;
            self.in_sub = true;
            self.sub_cursor = first;
        }
        cx.notify();
    }

    fn close_submenu(&mut self, cx: &mut Context<Self>) {
        self.open_sub = None;
        self.sub_cursor = None;
        self.in_sub = false;
        cx.notify();
    }

    /// Left or Right on an icon button: the neighbour in the action row. False when the cursor is
    /// not on one (the key then works on submenus).
    fn move_along_row(&mut self, right: bool, cx: &mut Context<Self>) -> bool {
        let items = self.level(self.in_sub);
        let Some(at) = self.current() else {
            return false;
        };
        if !items.get(at).is_some_and(MenuItem::is_icon_button) {
            return false;
        }
        let row: Vec<bool> = items.iter().map(MenuItem::is_icon_button).collect();
        let selectable = Self::selectable(items);
        if let Some(next) = row_neighbour(&row, &selectable, at, right) {
            self.set_current(Some(next));
            self.keyboard = true;
            cx.notify();
        }
        true
    }

    /// Right: into the submenu of the row under the cursor.
    fn on_right(&mut self, cx: &mut Context<Self>) {
        if self.move_along_row(true, cx) {
            return;
        }
        if !self.in_sub
            && let Some(index) = self.cursor
        {
            self.open_submenu(index, true, cx);
        }
    }

    /// Left: out of an open submenu.
    fn on_left(&mut self, cx: &mut Context<Self>) {
        if self.move_along_row(false, cx) {
            return;
        }
        if self.open_sub.is_some() {
            self.close_submenu(cx);
        }
    }

    /// Escape: closes one level.
    fn on_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_sub.is_some() {
            self.close_submenu(cx);
        } else {
            self.close(CloseReason::Escape, window, cx);
        }
    }

    /// Enter or Space: chooses the row under the cursor.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.current() {
            self.choose(self.in_sub, index, window, cx);
        }
    }

    /// Chooses row `index` of the top level or of the open submenu.
    fn choose(&mut self, in_sub: bool, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (action, keep_open) = match self.level(in_sub).get(index) {
            Some(MenuItem::Action {
                action,
                enabled: Enabled::Yes,
                keep_open,
                ..
            }) => (action.boxed_clone(), *keep_open),
            Some(MenuItem::IconButton {
                action,
                enabled: Enabled::Yes,
                ..
            }) => (action.boxed_clone(), false),
            Some(MenuItem::Submenu { .. }) if !in_sub => {
                self.open_submenu(index, true, cx);
                return;
            }
            _ => return,
        };
        if !keep_open {
            self.close(CloseReason::Chosen, window, cx);
        }
        // After the current update: the action's handler may touch the menu's owner.
        let target = self.return_to.clone();
        window.defer(cx, move |window, cx| match target {
            Some(target) => target.dispatch_action(action.as_ref(), window, cx),
            None => window.dispatch_action(action, cx),
        });
    }

    /// The pointer moved over top-level row `index`.
    fn hover_top(&mut self, index: usize, cx: &mut Context<Self>) {
        self.keyboard = false;
        let selectable = self.items.get(index).is_some_and(MenuItem::is_selectable);
        if !selectable {
            if self.cursor.is_some() || self.in_sub {
                self.cursor = None;
                self.in_sub = false;
                self.rest = None;
                cx.notify();
            }
            return;
        }
        if self.cursor == Some(index) && !self.in_sub {
            return;
        }
        self.cursor = Some(index);
        self.in_sub = false;
        if self.open_sub != Some(index) {
            self.open_sub = None;
            self.sub_cursor = None;
            self.rest = None;
            if matches!(self.items.get(index), Some(MenuItem::Submenu { .. })) {
                self.rest = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(motion::SUBMENU_REST).await;
                    this.update(cx, |this, cx| {
                        if this.cursor == Some(index) && this.open_sub.is_none() {
                            this.open_submenu(index, false, cx);
                        }
                    })
                    .ok();
                }));
            }
        }
        cx.notify();
    }

    /// The pointer moved over row `index` of the open submenu.
    fn hover_sub(&mut self, index: usize, cx: &mut Context<Self>) {
        self.keyboard = false;
        let selectable = self
            .level(true)
            .get(index)
            .is_some_and(MenuItem::is_selectable);
        let next = selectable.then_some(index);
        if self.in_sub && self.sub_cursor == next {
            return;
        }
        self.in_sub = true;
        self.sub_cursor = next;
        cx.notify();
    }

    /// A letter jumps to the next row that starts with it.
    fn type_letter(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = &event.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let mut chars = event.keystroke.key_char.as_deref().unwrap_or("").chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            return;
        };
        if !typed.is_alphanumeric() {
            return;
        }
        let items = self.level(self.in_sub);
        let labels: Vec<Option<&str>> = items.iter().map(MenuItem::label).collect();
        let selectable = Self::selectable(items);
        if let Some(found) = jump_letter(&labels, &selectable, self.current(), typed) {
            self.set_current(Some(found));
            self.keyboard = true;
            cx.stop_propagation();
            cx.notify();
        }
    }

    // ---- drawing ----

    fn render_row(
        &self,
        (in_sub, index): (bool, usize),
        item: &MenuItem,
        shortcut: Option<&SharedString>,
        highlighted: bool,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dot = match item {
            MenuItem::Action { dot, .. } => *dot,
            _ => None,
        };
        let (label, glyph, checked, enabled) = match item {
            MenuItem::Separator => {
                return div()
                    .my(space::S4)
                    .h(metrics::HAIRLINE)
                    .bg(colors.line)
                    .into_any_element();
            }
            MenuItem::Action {
                label,
                glyph,
                checked,
                enabled,
                ..
            } => (label, glyph, *checked == Some(true), Some(enabled)),
            MenuItem::Submenu { label, glyph, .. } => (label, glyph, false, None),
            // Drawn by `render_action_row`, never as a row of its own.
            MenuItem::IconButton { .. } => return div().into_any_element(),
        };
        let usable = !matches!(enabled, Some(Enabled::No { .. }));
        let id = (if in_sub { "menu-sub-item" } else { "menu-item" }, index);

        let mut mark = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(metrics::MENU_CHECK_WIDTH)
            .h(metrics::MENU_CHECK_WIDTH);
        if let Some(colour) = dot {
            mark = mark.child(
                div()
                    .size(metrics::LABEL_DOT + px(2.))
                    .rounded_full()
                    .bg(colour),
            );
        } else if checked {
            mark = mark.child("\u{2713}");
        } else if let Some(glyph) = glyph {
            mark = mark.child(
                svg()
                    .path(*glyph)
                    .size(metrics::MENU_CHECK_WIDTH)
                    .text_color(colors.ink2),
            );
        }

        let mut row: Stateful<Div> = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .h(metrics::MENU_ITEM_HEIGHT)
            .px(space::S8)
            .rounded(radius::row())
            .whitespace_nowrap()
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(label.clone()));
        // A coloured row keeps its check at the end, where a shortcut would be.
        if dot.is_some() && checked {
            row = row.child(div().flex_none().text_color(colors.ink2).child("\u{2713}"));
        }
        if let Some(shortcut) = shortcut {
            row = row.child(
                div()
                    .flex_none()
                    .text_color(colors.ink3)
                    .child(shortcut.clone()),
            );
        }
        if matches!(item, MenuItem::Submenu { .. }) {
            row = row.child(
                svg()
                    .path(icon::CHEVRON)
                    .flex_none()
                    .w(metrics::CHEVRON_WIDTH)
                    .h(metrics::CHEVRON_HEIGHT)
                    .text_color(colors.ink2),
            );
        }

        if usable {
            row = row
                .cursor_pointer()
                // `hover` is the same shade as `raised` at night, so the row under the cursor
                // would not show: `field` is darker than the panel in both themes.
                .when(highlighted, |row| row.bg(colors.field))
                .when(highlighted && self.keyboard, |row| {
                    row.border_1().border_color(colors.ink)
                })
                .active(|style| style.bg(colors.line))
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if in_sub {
                        this.hover_sub(index, cx);
                    } else {
                        this.hover_top(index, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose(in_sub, index, window, cx);
                }));
        } else {
            row = row.text_color(colors.ink3).on_mouse_move(cx.listener(
                move |this, _: &MouseMoveEvent, _, cx| {
                    if in_sub {
                        this.hover_sub(index, cx);
                    } else {
                        this.hover_top(index, cx);
                    }
                },
            ));
            if let Some(Enabled::No { reason }) = enabled {
                let reason = reason.clone();
                row = row.tooltip(move |_, cx| tooltip(reason.clone(), cx));
            }
        }
        row.into_any_element()
    }

    /// The action row: the icon buttons `range` of `items`, side by side, equal widths, with a
    /// tooltip each. A keyboard-focused button draws the ring; a hovered one only fills.
    #[allow(clippy::too_many_arguments)]
    fn render_action_row(
        &self,
        in_sub: bool,
        range: std::ops::Range<usize>,
        items: &[MenuItem],
        shortcuts: &[Option<SharedString>],
        cursor: Option<usize>,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let buttons: Vec<AnyElement> = range
            .map(|index| {
                let MenuItem::IconButton {
                    icon, tip, enabled, ..
                } = &items[index]
                else {
                    return div().into_any_element();
                };
                let usable = matches!(enabled, Enabled::Yes);
                let lit = usable && cursor == Some(index);
                let tip = match (enabled, shortcuts.get(index).and_then(Option::as_ref)) {
                    (Enabled::No { reason }, _) => reason.clone(),
                    (Enabled::Yes, Some(keys)) => SharedString::from(format!("{tip} ({keys})")),
                    (Enabled::Yes, None) => tip.clone(),
                };
                let mut button = div()
                    .id(("menu-action", index))
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(metrics::MENU_ITEM_HEIGHT)
                    .rounded(radius::row())
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .child(
                        // The colour goes on the svg itself: it does not inherit one.
                        svg()
                            .path(icon.path())
                            .size(metrics::MENU_CHECK_WIDTH)
                            .text_color(if usable { colors.ink } else { colors.ink3 }),
                    )
                    .tooltip(move |_, cx| tooltip(tip.clone(), cx));
                if usable {
                    let hover = colors.field;
                    let pressed = colors.line;
                    button = button
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(pressed))
                        .when(lit, |b| b.bg(colors.field))
                        .when(lit && self.keyboard, |b| b.border_color(colors.ink))
                        .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                            if in_sub {
                                this.hover_sub(index, cx);
                            } else {
                                this.hover_top(index, cx);
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose(in_sub, index, window, cx);
                        }));
                }
                button.into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_row()
            .gap(space::S4)
            .children(buttons)
            .into_any_element()
    }

    /// One panel: the card with its rows.
    fn render_panel(
        &self,
        in_sub: bool,
        items: &[MenuItem],
        shortcuts: &[Option<SharedString>],
        cursor: Option<usize>,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let appearance = theme.appearance;
        let (edge, corner) = (theme.edge(), theme.shape.radius_large);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        while index < items.len() {
            if items[index].is_icon_button() {
                let end = items[index..]
                    .iter()
                    .position(|item| !item.is_icon_button())
                    .map_or(items.len(), |n| index + n);
                rows.push(self.render_action_row(
                    in_sub,
                    index..end,
                    items,
                    shortcuts,
                    cursor,
                    colors,
                    cx,
                ));
                index = end;
                continue;
            }
            let shortcut = shortcuts.get(index).and_then(Option::as_ref);
            let lit = cursor == Some(index);
            rows.push(self.render_row((in_sub, index), &items[index], shortcut, lit, colors, cx));
            index += 1;
        }
        div()
            .id(if in_sub { "menu-sub" } else { "menu" })
            .occlude()
            .min_w(metrics::MENU_MIN_WIDTH)
            .max_w(metrics::MENU_MAX_WIDTH)
            .flex()
            .flex_col()
            .p(space::S4)
            .bg(colors.raised)
            .shadow(elevation::popover(appearance, colors))
            .rounded(corner)
            .border_1()
            .border_color(edge)
            .text_color(colors.ink)
            .text_size(text::SMALL.size)
            .children(rows)
    }

    /// Fades `panel` in with a rise, or only fades it under reduced motion.
    fn entrance(&self, panel: Stateful<Div>, id: &'static str) -> AnyElement {
        if self.reduced_motion {
            return panel
                .with_animation(id, motion::QUICK.animation(), |panel, delta| {
                    panel.opacity(delta)
                })
                .into_any_element();
        }
        panel
            .relative()
            .with_animation(id, motion::QUICK.animation(), |panel, delta| {
                panel.opacity(delta).top(metrics::MENU_RISE * (1.0 - delta))
            })
            .into_any_element()
    }

    /// A transparent cover over the whole window under the menu: a click anywhere else closes
    /// the menu and does nothing more.
    fn render_backdrop(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let size = window.viewport_size();
        deferred(
            anchored()
                .position(point(Pixels::ZERO, Pixels::ZERO))
                .child(
                    div()
                        .id("menu-backdrop")
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                // Not passed on: the click that closes a menu does nothing else.
                                cx.stop_propagation();
                                this.close(CloseReason::Outside, window, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.close(CloseReason::OutsideRight(event.position), window, cx);
                            }),
                        )
                        .on_scroll_wheel(cx.listener(|this, _: &ScrollWheelEvent, window, cx| {
                            this.close(CloseReason::Scroll, window, cx);
                        })),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// The open submenu, beside its row.
    fn render_submenu(
        &self,
        parent: usize,
        colors: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let MenuItem::Submenu { items, .. } = self.items.get(parent)? else {
            return None;
        };
        let bounds = self.bounds.get();
        let item = f32::from(metrics::MENU_ITEM_HEIGHT);
        let separator = f32::from(metrics::HAIRLINE + space::S4 + space::S4);
        let inside = space::S4;
        let top = bounds.origin.y
            + inside
            + px(item_top(&row_heights(&self.items, item, separator), parent))
            - inside;
        let side = submenu_side(
            f32::from(bounds.left()),
            f32::from(bounds.right()),
            f32::from(bounds.size.width),
            f32::from(window.viewport_size().width),
            f32::from(metrics::MENU_WINDOW_MARGIN),
        );
        let (corner, x) = match side {
            Side::Right => (Corner::TopLeft, bounds.right()),
            Side::Left => (Corner::TopRight, bounds.left()),
        };
        let empty = Vec::new();
        let shortcuts = self.sub_shortcuts.get(parent).unwrap_or(&empty);
        let panel = self.render_panel(true, items, shortcuts, self.sub_cursor, colors, cx);
        Some(
            deferred(
                anchored()
                    .anchor(corner)
                    .position(point(x, top))
                    .snap_to_window_with_margin(metrics::MENU_WINDOW_MARGIN)
                    .child(self.entrance(panel, "menu-sub-open")),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div();
        if self.closed {
            return root;
        }
        let colors = Theme::get(cx).colors;
        let cell = Rc::clone(&self.bounds);
        let mut panel = self
            .render_panel(
                false,
                &self.items,
                &self.shortcuts,
                self.cursor,
                &colors,
                cx,
            )
            .key_context(MENU)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &menu::SelectPrevious, _, cx| {
                this.move_cursor(false, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| {
                this.move_cursor(true, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::SelectFirst, _, cx| {
                this.move_to_end(false, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::SelectLast, _, cx| {
                this.move_to_end(true, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::OpenSubmenu, _, cx| this.on_right(cx)))
            .on_action(cx.listener(|this, _: &menu::CloseSubmenu, _, cx| this.on_left(cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.confirm(window, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                this.on_escape(window, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::FocusNext, window, cx| {
                this.close(CloseReason::TabNext, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::FocusPrev, window, cx| {
                this.close(CloseReason::TabPrev, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.type_letter(event, cx);
            }));
        panel = panel.child(
            canvas(move |bounds, _, _| cell.set(bounds), |_, (), _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        );
        let top = deferred(
            anchored()
                .position(self.position)
                .snap_to_window_with_margin(metrics::MENU_WINDOW_MARGIN)
                .child(self.entrance(panel, "menu-open")),
        )
        .with_priority(2);
        let submenu = self
            .open_sub
            .and_then(|parent| self.render_submenu(parent, &colors, window, cx));
        root.child(self.render_backdrop(window, cx))
            .child(top)
            .children(submenu)
    }
}

// ---- the test pipe (`app/test_driver.rs`) --------------------------------------------------

/// A row the test pipe found: the submenu it is in, its place there and what it does.
#[cfg(feature = "test-driver")]
type TestFound = (Option<usize>, usize, Box<dyn Action>);

#[cfg(feature = "test-driver")]
impl Menu {
    /// The items as the pipe's `state` lists them; separators are left out.
    pub(crate) fn test_items(&self) -> serde_json::Value {
        test_json(&self.items)
    }

    /// The row called `label` (an action row button goes by its tip), in the submenu `submenu`
    /// when given: where it is and what it does. A greyed row and a submenu are errors.
    pub(crate) fn test_find(
        &self,
        label: &str,
        submenu: Option<&str>,
    ) -> Result<TestFound, String> {
        let (sub, items) = match submenu {
            None => (None, &self.items),
            Some(wanted) => self
                .items
                .iter()
                .enumerate()
                .find_map(|(at, item)| match item {
                    MenuItem::Submenu { label, items, .. } if label.as_ref() == wanted => {
                        Some((Some(at), items))
                    }
                    _ => None,
                })
                .ok_or_else(|| format!("no submenu called `{wanted}`"))?,
        };
        let (at, item) = items
            .iter()
            .enumerate()
            .find(|(_, item)| match item {
                MenuItem::Action { label: have, .. } | MenuItem::Submenu { label: have, .. } => {
                    have.as_ref() == label
                }
                MenuItem::IconButton { tip, .. } => tip.as_ref() == label,
                MenuItem::Separator => false,
            })
            .ok_or_else(|| format!("no item called `{label}`"))?;
        match item {
            MenuItem::Action {
                action, enabled, ..
            }
            | MenuItem::IconButton {
                action, enabled, ..
            } => match enabled {
                Enabled::Yes => Ok((sub, at, action.boxed_clone())),
                Enabled::No { reason } => Err(format!("`{label}` is greyed: {reason}")),
            },
            _ => Err(format!("`{label}` is a submenu; give it as `submenu`")),
        }
    }

    /// Chooses the row `test_find` found, as a click on it does.
    pub(crate) fn test_choose(
        &mut self,
        sub: Option<usize>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sub) = sub {
            self.open_submenu(sub, true, cx);
        }
        self.choose(sub.is_some(), at, window, cx);
    }
}

#[cfg(feature = "test-driver")]
fn test_json(items: &[MenuItem]) -> serde_json::Value {
    use serde_json::json;
    let reason = |enabled: &Enabled| match enabled {
        Enabled::Yes => None,
        Enabled::No { reason } => Some(reason.to_string()),
    };
    items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action {
                label,
                enabled,
                checked,
                ..
            } => Some(json!({
                "label": label.as_ref(),
                "enabled": matches!(enabled, Enabled::Yes),
                "reason": reason(enabled),
                "checked": checked.unwrap_or(false),
            })),
            MenuItem::IconButton { tip, enabled, .. } => Some(json!({
                "label": tip.as_ref(),
                "button": true,
                "enabled": matches!(enabled, Enabled::Yes),
                "reason": reason(enabled),
            })),
            MenuItem::Submenu { label, items, .. } => Some(json!({
                "label": label.as_ref(),
                "items": test_json(items),
            })),
            MenuItem::Separator => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: [bool; 5] = [true, false, true, true, false];

    #[test]
    fn down_skips_separators_and_disabled_rows() {
        assert_eq!(step(&ROWS, Some(0), true, false), Some(2));
        assert_eq!(step(&ROWS, Some(2), true, false), Some(3));
        assert_eq!(step(&ROWS, Some(3), false, false), Some(2));
        assert_eq!(step(&ROWS, Some(2), false, false), Some(0));
    }

    #[test]
    fn without_wrap_the_ends_stay_put() {
        assert_eq!(step(&ROWS, Some(3), true, false), None);
        assert_eq!(step(&ROWS, Some(0), false, false), None);
    }

    #[test]
    fn with_wrap_the_ends_meet() {
        assert_eq!(step(&ROWS, Some(3), true, true), Some(0));
        assert_eq!(step(&ROWS, Some(0), false, true), Some(3));
    }

    #[test]
    fn from_nowhere_down_is_first_and_up_is_last() {
        assert_eq!(step(&ROWS, None, true, false), Some(0));
        assert_eq!(step(&ROWS, None, false, false), Some(3));
        assert_eq!(first_selectable(&ROWS), Some(0));
        assert_eq!(last_selectable(&ROWS), Some(3));
    }

    #[test]
    fn nothing_selectable_gives_nowhere_to_go() {
        let none = [false, false];
        assert_eq!(step(&none, None, true, true), None);
        assert_eq!(step(&none, Some(0), true, true), None);
        assert_eq!(step(&[], None, false, true), None);
        assert_eq!(first_selectable(&none), None);
    }

    #[test]
    fn a_lone_row_wraps_onto_itself() {
        assert_eq!(step(&[true], Some(0), true, true), Some(0));
        assert_eq!(step(&[true], Some(0), false, true), Some(0));
    }

    #[test]
    fn a_stale_cursor_does_not_panic() {
        assert_eq!(step(&ROWS, Some(40), true, true), Some(0));
        assert_eq!(step(&ROWS, Some(40), false, true), Some(3));
    }

    #[test]
    fn a_letter_jumps_to_the_next_row_starting_with_it() {
        let labels = [
            Some("Open"),
            Some("Open with"),
            None,
            Some("Copy"),
            Some("Cut"),
        ];
        let selectable = [true, true, false, true, true];
        assert_eq!(jump_letter(&labels, &selectable, Some(0), 'o'), Some(1));
        // From the last match it wraps, and ignores case.
        assert_eq!(jump_letter(&labels, &selectable, Some(1), 'O'), Some(0));
        assert_eq!(jump_letter(&labels, &selectable, Some(3), 'c'), Some(4));
        assert_eq!(jump_letter(&labels, &selectable, None, 'c'), Some(3));
        assert_eq!(jump_letter(&labels, &selectable, Some(0), 'z'), None);
    }

    #[test]
    fn a_letter_skips_disabled_rows() {
        let labels = [Some("Paste"), Some("Properties")];
        assert_eq!(jump_letter(&labels, &[false, true], None, 'p'), Some(1));
        assert_eq!(jump_letter(&labels, &[false, false], None, 'p'), None);
        assert_eq!(jump_letter(&[], &[], None, 'p'), None);
    }

    #[test]
    fn a_submenu_opens_right_unless_the_window_ends() {
        // Room on the right.
        assert_eq!(submenu_side(100., 320., 220., 800., 8.), Side::Right);
        // Not enough on the right, plenty on the left.
        assert_eq!(submenu_side(500., 720., 220., 800., 8.), Side::Left);
        // Exactly fits, margin included.
        assert_eq!(submenu_side(100., 320., 220., 548., 8.), Side::Right);
        assert_eq!(submenu_side(500., 720., 220., 947., 8.), Side::Left);
        // Narrow window: neither fits, the larger side wins.
        assert_eq!(submenu_side(10., 240., 220., 300., 8.), Side::Right);
        assert_eq!(submenu_side(200., 290., 220., 300., 8.), Side::Left);
    }

    #[test]
    fn a_row_sits_below_the_rows_and_separators_before_it() {
        let heights = [28., 9., 28.];
        assert_eq!(item_top(&heights, 0), 0.);
        assert_eq!(item_top(&heights, 1), 28.);
        assert_eq!(item_top(&heights, 2), 37.);
        assert_eq!(item_top(&heights, 9), 65.);
    }

    #[test]
    fn the_action_row_is_one_stop_and_one_height() {
        // [btn btn btn][Open][sep][Paste]
        let row = [true, true, true, false, false, false];
        let selectable = [true, true, true, true, false, true];
        // Down from the middle button leaves from the row's end.
        assert_eq!(step_edge(&row, 1, true), 2);
        assert_eq!(
            step(&selectable, Some(step_edge(&row, 1, true)), true, false),
            Some(3)
        );
        // Up from the middle leaves from the row's start (nothing above: stays).
        assert_eq!(step_edge(&row, 1, false), 0);
        // Left and Right stop at the row's ends and skip disabled buttons.
        assert_eq!(row_neighbour(&row, &selectable, 0, true), Some(1));
        assert_eq!(row_neighbour(&row, &selectable, 2, true), None);
        assert_eq!(row_neighbour(&row, &selectable, 0, false), None);
        assert_eq!(
            row_neighbour(&row, &[true, false, true, true, false, true], 0, true),
            Some(2)
        );
    }

    #[test]
    fn shortcuts_read_as_text() {
        let ctrl_shift = Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(shortcut_text(&ctrl_shift, "c", false), "Ctrl+Shift+C");
        assert_eq!(shortcut_text(&ctrl_shift, "c", true), "\u{2303}\u{21E7}C");
        assert_eq!(shortcut_text(&Modifiers::default(), "f5", false), "F5");
        assert_eq!(
            shortcut_text(&Modifiers::default(), "enter", false),
            "Enter"
        );
        assert_eq!(
            shortcut_text(&Modifiers::default(), "pagedown", false),
            "PgDn"
        );
        assert_eq!(key_label(""), "");
    }
}
