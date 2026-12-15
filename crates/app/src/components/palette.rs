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

//! The command palette (Y5 Q3): Ctrl+Shift+P opens a list of every command in the registry
//! (`state/keybinds.rs`) with its live shortcut. Typing narrows it by fuzzy match; recent commands
//! come first; Enter runs the one under the cursor in the view that had the focus before. It fades
//! in; reduced motion shows it at once. The palette only chooses: the window runs the command.

use gpui::{
    AnimationExt as _, AnyElement, App, Context, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, ScrollWheelEvent, SharedString, Window, div,
    prelude::*, px,
};

use crate::keymap::{PALETTE, palette};
use crate::state::keybinds::{self, Scope};
use crate::state::palette as rules;
use crate::state::rename;
use crate::state::settings::Settings;
use crate::theme::scale::{elevation, radius, size, space, text};
use crate::theme::{Theme, motion};

/// How many commands show at once.
const VISIBLE: usize = 10;

/// What the palette tells the window.
pub enum PaletteEvent {
    /// Run the command with this registry id.
    Run(&'static str),
    /// Nothing was chosen.
    Close,
}

/// One command as the palette lists it.
struct Entry {
    command: &'static keybinds::Command,
    /// The first live shortcut, as a person reads it; empty for a command without one.
    shortcut: SharedString,
}

/// The palette's state.
pub struct Palette {
    focus: FocusHandle,
    entries: Vec<Entry>,
    recent: Vec<String>,
    text: String,
    /// Positions in `entries`, best first, for the current text.
    shown: Vec<usize>,
    /// The cursor, as a position in `shown`.
    cursor: usize,
    /// The first row drawn, as a position in `shown`.
    top: usize,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Focusable for Palette {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Palette {
    /// A palette over the registry, with the shortcuts the settings say and the saved recents.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let settings = cx.try_global::<Settings>();
        let saved_of = |id: &str| match settings {
            Some(settings) => keybinds::read_saved(settings.dynamic(&keybinds::setting_key(id))),
            None => keybinds::Saved::Default,
        };
        let mac = cfg!(target_os = "macos");
        let entries = keybinds::COMMANDS
            .iter()
            .filter(|command| command.scope != Scope::QuickLook && command.id != "command_palette")
            .map(|command| Entry {
                command,
                shortcut: keybinds::chords(command, &saved_of(command.id))
                    .first()
                    .map(|chord| keybinds::display(chord, mac))
                    .unwrap_or_default()
                    .into(),
            })
            .collect();
        let recent = rules::read_recent(
            settings.and_then(|settings| settings.dynamic(rules::RECENT_KEY)),
            &|id| keybinds::command(id).is_some(),
        );
        let mut palette = Self {
            focus: cx.focus_handle(),
            entries,
            recent,
            text: String::new(),
            shown: Vec::new(),
            cursor: 0,
            top: 0,
        };
        palette.refilter();
        palette
    }

    /// Recomputes the list for the text and puts the cursor on the best match.
    fn refilter(&mut self) {
        let rows: Vec<rules::Row<'_>> = self
            .entries
            .iter()
            .map(|entry| rules::Row {
                id: entry.command.id,
                label: entry.command.label,
            })
            .collect();
        self.shown = rules::order(&rows, &self.text, &self.recent);
        self.cursor = 0;
        self.top = 0;
    }

    /// Moves the cursor by `by` rows, wrapping, and scrolls it into view.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.shown.len();
        if count == 0 {
            return;
        }
        let at = self.cursor as isize + by;
        self.cursor = at.rem_euclid(count as isize) as usize;
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + VISIBLE {
            self.top = self.cursor + 1 - VISIBLE;
        }
        cx.notify();
    }

    fn run_at(&mut self, position: usize, cx: &mut Context<Self>) {
        let Some(&entry) = self.shown.get(position) else {
            return;
        };
        let id = self.entries[entry].command.id;
        // Remembered now, so the next opening lists it first.
        let next = rules::push_recent(&self.recent, id);
        Settings::set_dynamic(cx, rules::RECENT_KEY, Some(next.join(",")));
        cx.emit(PaletteEvent::Run(id));
    }

    fn typed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text.extend(text.chars().filter(|ch| !ch.is_control()));
        self.refilter();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = rename::typed(&event.keystroke) {
            self.typed(text, cx);
        }
        // The palette is modal: no key reaches the list behind it.
        cx.stop_propagation();
    }

    fn render_row(&self, position: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let entry = &self.entries[self.shown[position]];
        let lit = position == self.cursor;
        div()
            .id(("palette-row", position))
            .flex_none()
            .h(size::CONTROL)
            .px(space::S12)
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .rounded(radius::mark())
            .text_color(colors.ink)
            .when(lit, |row| row.bg(colors.ink.opacity(0.10)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.cursor != position {
                    this.cursor = position;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.run_at(position, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(entry.command.label),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(entry.command.group),
            )
            .when(!entry.shortcut.is_empty(), |row| {
                row.child(
                    div()
                        .flex_none()
                        .px(space::S8)
                        .py(space::S2)
                        .rounded(radius::mark())
                        .bg(colors.field)
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink2)
                        .child(entry.shortcut.clone()),
                )
            })
            .into_any_element()
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.is_focused(window) && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus);
        }
        let rows: Vec<AnyElement> = (self.top..self.shown.len().min(self.top + VISIBLE))
            .map(|position| self.render_row(position, cx))
            .collect();
        let theme = Theme::get(cx);
        let (colors, appearance) = (theme.colors, theme.appearance);
        let empty = self.text.is_empty();
        let shown: SharedString = if empty {
            "Type a command".into()
        } else {
            self.text.clone().into()
        };
        let panel = div()
            .id("command-palette")
            .occlude()
            .w(px(560.))
            .max_h(px(520.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(theme.shape.radius_large)
            .bg(colors.raised)
            .shadow(elevation::popover(appearance, &colors))
            .text_color(colors.ink)
            .text_size(text::BODY.size)
            .child(
                div()
                    .flex_none()
                    .h(size::CONTROL + space::S16)
                    .px(space::S16)
                    .flex()
                    .flex_row()
                    .items_center()
                    .border_b_1()
                    .border_color(colors.line)
                    .text_color(if empty { colors.ink3 } else { colors.ink })
                    .child(div().min_w_0().truncate().child(shown))
                    .when(!empty, |field| {
                        field.child(
                            div()
                                .flex_none()
                                .ml(px(1.))
                                .w(px(1.5))
                                .h(px(16.))
                                .bg(colors.ink),
                        )
                    }),
            )
            .child(
                div()
                    .id("palette-list")
                    .flex()
                    .flex_col()
                    .p(space::S4)
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                        let lines = event.delta.pixel_delta(px(16.)).y / px(32.);
                        let by = if lines > 0. { -1 } else { 1 };
                        let last = this.shown.len().saturating_sub(VISIBLE);
                        this.top = this.top.saturating_add_signed(by).min(last);
                        cx.notify();
                    }))
                    .children(rows)
                    .when(self.shown.is_empty(), |list| {
                        list.child(
                            div()
                                .h(size::CONTROL)
                                .px(space::S12)
                                .flex()
                                .items_center()
                                .text_color(colors.ink3)
                                .child("No command matches"),
                        )
                    }),
            );
        let panel: AnyElement = if motion::reduced(cx) {
            panel.into_any_element()
        } else {
            panel
                .with_animation("palette-in", motion::QUICK.animation(), |panel, t| {
                    panel.opacity(t).mt(px(-8. * (1. - t)))
                })
                .into_any_element()
        };
        // The scrim closes it on a press; the panel keeps the press for itself (`occlude`).
        div()
            .id("palette-scrim")
            .key_context(PALETTE)
            .track_focus(&self.focus)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(72.))
            .bg(colors.desk.opacity(0.4))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.emit(PaletteEvent::Close)),
            )
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &palette::Previous, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &palette::Next, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &palette::Run, _, cx| this.run_at(this.cursor, cx)))
            .on_action(cx.listener(|_, _: &palette::Close, _, cx| cx.emit(PaletteEvent::Close)))
            .on_action(cx.listener(|this, _: &palette::Backspace, _, cx| {
                this.text.pop();
                this.refilter();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &palette::DeleteWord, _, cx| {
                let kept = this
                    .text
                    .trim_end()
                    .rfind(char::is_whitespace)
                    .map_or(0, |at| at + 1);
                this.text.truncate(kept);
                this.refilter();
                cx.notify();
            }))
            .child(panel)
    }
}
