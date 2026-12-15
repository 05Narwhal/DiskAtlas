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

//! The Compress sheet (`x2-look-reach-preview.md` 3.5): format, level, name and, for zip and 7z,
//! a password. It floats over the top of the file list like the toast does, rises in and fades,
//! and leaves the same way. The name is a [`RenameEdit`]; the password is the same masked box the
//! archive password strip uses. Enter compresses, Esc closes, Tab walks the controls.
//!
//! The sheet only collects the choices: on Compress it emits [`CompressSheetEvent::Submit`] and
//! the explorer queues the job.

use std::time::Instant;

use disk_atlas_lib::archive::WriteFormat;
use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, EventEmitter, FocusHandle, IntoElement,
    KeyDownEvent, Render, SharedString, Stateful, Window, div, prelude::*, px,
};

use crate::components::copy_ui::outline_button;
use crate::components::rename_text::rename_text;
use crate::keymap::{BUTTON, COMPRESS_SHEET, PDF_INPUT, RENAMING, controls, host_ops, pdf};
use crate::state::compress::{self, DEFAULT_LEVEL_INDEX, FORMATS, LEVELS, Request, SPLITS};
use crate::state::rename::RenameEdit;
use crate::theme::{
    Colors, Theme, metrics, motion,
    scale::{elevation, radius, space, text},
};
use crate::views::log_console::mix;

/// Longest password taken.
const MAX_PASSWORD_CHARS: usize = 200;

/// Element ids of the format and level chips (one per option, in order).
const FORMAT_IDS: [&str; 6] = [
    "compress-format-0",
    "compress-format-1",
    "compress-format-2",
    "compress-format-3",
    "compress-format-4",
    "compress-format-5",
];
/// Element ids of the split-size chips.
const SPLIT_IDS: [&str; 5] = [
    "compress-split-0",
    "compress-split-1",
    "compress-split-2",
    "compress-split-3",
    "compress-split-4",
];
const LEVEL_IDS: [&str; 4] = [
    "compress-level-0",
    "compress-level-1",
    "compress-level-2",
    "compress-level-3",
];

/// What the sheet tells its owner.
pub enum CompressSheetEvent {
    /// The user pressed Compress.
    Submit(Request),
}

impl EventEmitter<CompressSheetEvent> for CompressSheet {}

/// Where the sheet is in its life.
#[derive(Debug, Clone, Copy)]
enum Phase {
    Closed,
    /// Open since.
    Open(Instant),
    /// Leaving since.
    Closing(Instant),
}

/// The sheet.
pub struct CompressSheet {
    phase: Phase,
    name: RenameEdit,
    format: usize,
    level: usize,
    /// Index into [`SPLITS`].
    split: usize,
    password: String,
    name_focus: FocusHandle,
    password_focus: FocusHandle,
    cancel_focus: FocusHandle,
    ok_focus: FocusHandle,
    format_focus: [FocusHandle; 6],
    level_focus: [FocusHandle; 4],
    split_focus: [FocusHandle; 5],
    /// Where the keyboard was before the sheet took it.
    previous: Option<FocusHandle>,
    /// The heading: [`TITLE`] or [`ADD_TITLE`].
    title: &'static str,
}

/// The heading for the selection.
pub const TITLE: &str = "Compress";
/// The heading when files were dropped onto an archive: they go into a new one beside it.
pub const ADD_TITLE: &str = "Add to a new archive";

impl CompressSheet {
    /// A closed sheet.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            phase: Phase::Closed,
            name: RenameEdit::new(""),
            format: 0,
            level: DEFAULT_LEVEL_INDEX,
            split: 0,
            password: String::new(),
            name_focus: cx.focus_handle().tab_stop(true),
            password_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
            ok_focus: cx.focus_handle().tab_stop(true),
            format_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            level_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            split_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            previous: None,
            title: TITLE,
        }
    }

    /// The sheet is showing (or about to).
    pub fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Open(_))
    }

    /// Opens the sheet headed `title` on `stem` (the name without its ending), with zip at the
    /// normal level.
    pub fn open(
        &mut self,
        title: &'static str,
        stem: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_open() {
            return;
        }
        self.title = title;
        self.previous = window.focused(cx);
        self.name = RenameEdit::new(stem);
        self.name.select_all();
        self.format = 0;
        self.level = DEFAULT_LEVEL_INDEX;
        self.split = 0;
        self.password.clear();
        self.phase = Phase::Open(Instant::now());
        window.focus(&self.name_focus);
        cx.notify();
    }

    /// Starts the sheet leaving and gives the keyboard back.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open() {
            return;
        }
        self.phase = Phase::Closing(Instant::now());
        self.password.clear();
        if let Some(previous) = self.previous.take()
            && self.holds_focus(window)
        {
            window.focus(&previous);
        }
        cx.notify();
    }

    fn holds_focus(&self, window: &Window) -> bool {
        [
            &self.name_focus,
            &self.password_focus,
            &self.cancel_focus,
            &self.ok_focus,
        ]
        .into_iter()
        .chain(self.format_focus.iter())
        .chain(self.level_focus.iter())
        .chain(self.split_focus.iter())
        .any(|handle| handle.is_focused(window))
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open() {
            return;
        }
        let format = FORMATS[self.format.min(FORMATS.len() - 1)];
        let password = (compress::takes_password(format) && !self.password.is_empty())
            .then(|| self.password.clone());
        let request = Request {
            format,
            level: LEVELS[self.level.min(LEVELS.len() - 1)].1,
            name: self.name.text().to_owned(),
            password,
            split: SPLITS[self.split.min(SPLITS.len() - 1)].1,
        };
        cx.emit(CompressSheetEvent::Submit(request));
        self.close(window, cx);
    }

    fn pick_format(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < FORMATS.len() && self.format != index {
            self.format = index;
            cx.notify();
        }
    }

    fn pick_split(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < SPLITS.len() && self.split != index {
            self.split = index;
            cx.notify();
        }
    }

    fn pick_level(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < LEVELS.len() && self.level != index {
            self.level = index;
            cx.notify();
        }
    }

    /// Typed characters and paste in the name box. Editing keys are the `Edit*` actions.
    fn name_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.secondary() && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.name.insert(pasted.lines().next().unwrap_or_default());
            }
        } else if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        } else if let Some(typed) = crate::state::rename::typed(keystroke) {
            self.name.insert(typed);
        } else {
            return;
        }
        cx.notify();
    }

    /// Typed characters and paste in the password box.
    fn password_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let add = |text: &str, password: &mut String| {
            for c in text.chars().filter(|c| !c.is_control()) {
                if password.chars().count() < MAX_PASSWORD_CHARS {
                    password.push(c);
                }
            }
        };
        if modifiers.secondary() && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                add(&pasted, &mut self.password);
            }
        } else if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        } else if keystroke.key == "backspace" {
            self.password.pop();
        } else if let Some(typed) = &keystroke.key_char {
            add(typed, &mut self.password);
        } else {
            return;
        }
        cx.notify();
    }

    /// `(offset, opacity)` of the card now, and whether the next frame is wanted. `None` when the
    /// sheet is gone.
    fn frame(&mut self, reduced: bool) -> Option<(f32, f32, bool)> {
        let now = Instant::now();
        match self.phase {
            Phase::Closed => None,
            Phase::Open(since) => {
                let entrance =
                    motion::Entrance::new(motion::FOLDER_SLIDE, motion::STANDARD, since, reduced);
                Some(match entrance.at(now) {
                    Some((offset, opacity)) => (offset, opacity, true),
                    None => (0.0, 1.0, false),
                })
            }
            Phase::Closing(since) => {
                let exit = motion::timing_for(motion::STANDARD, reduced).exit();
                match motion::Tween::new(since, exit).at(now) {
                    Some(t) => {
                        let rise = if reduced { 0.0 } else { motion::FOLDER_SLIDE };
                        Some((rise * t, 1.0 - t, true))
                    }
                    None => {
                        self.phase = Phase::Closed;
                        None
                    }
                }
            }
        }
    }
}

/// A choice chip without its colours: those fade with [`fade_chip`].
fn chip(
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    colors: &Colors,
) -> Stateful<gpui::Div> {
    let ink = colors.ink;
    div()
        .id(id)
        .key_context(BUTTON)
        .track_focus(focus)
        .flex_none()
        .h(metrics::QUICK_LOOK_FORK_HEIGHT)
        .px(space::S12)
        .flex()
        .items_center()
        .rounded(radius::row())
        .border_1()
        .border_color(colors.line)
        .text_size(text::SMALL.size)
        .cursor_pointer()
        .focus(move |style| crate::theme::keyboard_only(style, |style| style.border_color(ink)))
        .child(label)
}

/// The chip filled with ink when chosen and plain when not, cross-fading when that flips.
fn fade_chip(
    chip: Stateful<gpui::Div>,
    id: &'static str,
    chosen: bool,
    colors: &Colors,
    reduced: bool,
) -> AnyElement {
    let look = |on: bool| {
        if on {
            (colors.ink, colors.sheet)
        } else {
            (colors.field, colors.ink)
        }
    };
    let (from, to) = (look(!chosen), look(chosen));
    let animation = motion::timing_for(motion::QUICK, reduced).animation();
    chip.with_animation((id, usize::from(chosen)), animation, move |chip, t| {
        chip.bg(mix(from.0, to.0, t))
            .text_color(mix(from.1, to.1, t))
    })
    .into_any_element()
}

/// A labelled row of the sheet.
fn row(label: &'static str, colors: &Colors) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::S12)
        .child(
            div()
                .flex_none()
                .w(metrics::COMPRESS_LABEL_WIDTH)
                .text_size(text::SMALL.size)
                .text_color(colors.ink2)
                .child(label),
        )
}

impl Render for CompressSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = motion::reduced(cx);
        let Some((offset, opacity, moving)) = self.frame(reduced) else {
            return div().into_any_element();
        };
        if moving {
            window.request_animation_frame();
        }
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let ink = colors.ink;
        let format = FORMATS[self.format.min(FORMATS.len() - 1)];

        // The name, with the ending the format adds.
        let name_focused = self.name_focus.is_focused(window);
        let field = if name_focused {
            rename_text(
                "compress-name-text",
                &self.name,
                &colors,
                reduced,
                false,
                true,
                Some(std::rc::Rc::new(cx.listener(
                    |this: &mut Self,
                     pointer: &crate::components::text_line::FieldPointer,
                     _,
                     cx| {
                        pointer.apply(&mut this.name);
                        cx.notify();
                    },
                ))),
            )
            .flex_1()
            .min_w_0()
            .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .px(metrics::HAIRLINE * 4.0)
                .rounded(radius::mark())
                .bg(colors.field)
                .border(metrics::HAIRLINE)
                .border_color(colors.line)
                .child(SharedString::from(self.name.text().to_owned()))
                .into_any_element()
        };
        let name = row("Name", &colors).child(
            crate::components::rename_text::word_actions(
                div()
                    .id("compress-name")
                    .key_context(RENAMING)
                    .track_focus(&self.name_focus)
                    .on_action(cx.listener(|this, _: &host_ops::EditLeft, _, cx| {
                        this.name.left(false);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditRight, _, cx| {
                        this.name.right(false);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditSelectLeft, _, cx| {
                        this.name.left(true);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditSelectRight, _, cx| {
                        this.name.right(true);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditHome, _, cx| {
                        this.name.home(false);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditEnd, _, cx| {
                        this.name.end(false);
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditBackspace, _, cx| {
                        this.name.backspace();
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditDelete, _, cx| {
                        this.name.delete();
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditSelectAll, _, cx| {
                        this.name.select_all();
                        cx.notify();
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditCommit, window, cx| {
                        this.submit(window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &host_ops::EditCancel, window, cx| {
                        this.close(window, cx);
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        this.name_key(event, cx);
                    })),
                cx,
                |this: &mut Self| Some(&mut this.name),
            )
            .flex_1()
            .min_w_0()
            .h(metrics::QUICK_LOOK_FORK_HEIGHT + space::S4)
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S4)
            .child(field)
            .child(
                div()
                    .flex_none()
                    .text_color(colors.ink3)
                    .child(SharedString::from(format!(".{}", format.extension()))),
            ),
        );

        let mut formats = row("Format", &colors).gap(space::S4);
        for (index, option) in FORMATS.iter().enumerate() {
            let id = FORMAT_IDS[index];
            let label = format_label(*option);
            let button = chip(id, label, &self.format_focus[index], &colors)
                .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                    this.pick_format(index, cx);
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        this.pick_format(index, cx);
                        // A mouse pick hands the keys back to the name, so typing and Enter work.
                        window.focus(&this.name_focus);
                    }
                }));
            formats = formats.child(fade_chip(
                button,
                id,
                index == self.format,
                &colors,
                reduced,
            ));
        }

        let mut levels = row("Level", &colors).gap(space::S4);
        for (index, (word, _)) in LEVELS.iter().enumerate() {
            let id = LEVEL_IDS[index];
            let button = chip(id, word, &self.level_focus[index], &colors)
                .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                    this.pick_level(index, cx);
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        this.pick_level(index, cx);
                        window.focus(&this.name_focus);
                    }
                }));
            levels = levels.child(fade_chip(button, id, index == self.level, &colors, reduced));
        }

        let mut splits = row("Split", &colors).gap(space::S4);
        for (index, (word, _)) in SPLITS.iter().enumerate() {
            let id = SPLIT_IDS[index];
            let button = chip(id, word, &self.split_focus[index], &colors)
                .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                    this.pick_split(index, cx);
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        this.pick_split(index, cx);
                        window.focus(&this.name_focus);
                    }
                }));
            splits = splits.child(fade_chip(button, id, index == self.split, &colors, reduced));
        }
        // What a split makes, said once a size is chosen.
        let split_hint = SPLITS[self.split.min(SPLITS.len() - 1)].1.map(|_| {
            div()
                .pl(metrics::COMPRESS_LABEL_WIDTH + space::S12)
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(SharedString::from(format!(
                    "A larger archive is cut into name.{0}.001, .002 \u{2026} Open the .001 in 7-Zip, or join the parts with copy /b or cat.",
                    format.extension()
                )))
        });

        // The password box, for the formats that can be encrypted.
        let password = compress::takes_password(format).then(|| {
            let focused = self.password_focus.is_focused(window);
            let dots = SharedString::from("\u{2022}".repeat(self.password.chars().count()));
            row("Password", &colors).child(
                div()
                    .id("compress-password")
                    .key_context(PDF_INPUT)
                    .track_focus(&self.password_focus)
                    .on_action(cx.listener(|this, _: &pdf::Confirm, window, cx| {
                        this.submit(window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &pdf::Close, window, cx| {
                        this.close(window, cx);
                    }))
                    .on_action(cx.listener(|_, _: &pdf::Ignore, _, _| {}))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        this.password_key(event, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .h(metrics::QUICK_LOOK_FORK_HEIGHT + space::S4)
                    .px(space::S8)
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(radius::field())
                    .bg(colors.field)
                    .border_1()
                    .border_color(colors.line)
                    .focus(move |style| style.border_color(ink))
                    .text_color(colors.ink)
                    .child(if self.password.is_empty() {
                        div()
                            .text_color(colors.ink3)
                            .child("Optional")
                            .into_any_element()
                    } else {
                        div().whitespace_nowrap().child(dots).into_any_element()
                    })
                    .when(focused, |field| {
                        field.child(div().flex_none().w(px(1.)).h(px(14.)).ml(px(1.)).bg(ink))
                    }),
            )
        });

        let cancel = outline_button("compress-cancel", "Cancel", &self.cancel_focus, &colors)
            .on_action(cx.listener(|this, _: &controls::Press, window, cx| this.close(window, cx)))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.close(window, cx);
                }
            }));
        let make = outline_button("compress-ok", "Compress", &self.ok_focus, &colors)
            .on_action(cx.listener(|this, _: &controls::Press, window, cx| this.submit(window, cx)))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.submit(window, cx);
                }
            }));

        let card = div()
            .id("compress-sheet")
            .key_context(COMPRESS_SHEET)
            .on_action(cx.listener(|this, _: &pdf::Close, window, cx| this.close(window, cx)))
            .occlude()
            .relative()
            .top(px(offset))
            .opacity(opacity)
            .w(metrics::COMPRESS_SHEET_WIDTH)
            .flex()
            .flex_col()
            .gap(space::S12)
            .p(space::S16)
            .rounded(theme.shape.radius_large)
            .border_1()
            .border_color(theme.edge())
            .bg(colors.raised)
            .shadow(elevation::popover(theme.appearance, &colors))
            .text_size(text::BODY.size)
            .text_color(colors.ink)
            .child(
                div()
                    .font_weight(text::HEADING.weight)
                    .text_size(text::HEADING.size)
                    .child(self.title),
            )
            .child(name)
            .child(formats)
            .when(compress::takes_level(format), |card| card.child(levels))
            .child(splits)
            .children(split_hint)
            .children(password)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(space::S8)
                    .child(cancel)
                    .child(make),
            );

        div()
            .absolute()
            .left_0()
            .right_0()
            .top(space::S24)
            .flex()
            .justify_center()
            .child(card)
            .into_any_element()
    }
}

/// The word on a format chip.
fn format_label(format: WriteFormat) -> &'static str {
    match format {
        WriteFormat::Zip => "zip",
        WriteFormat::SevenZ => "7z",
        WriteFormat::Tar => "tar",
        WriteFormat::TarGz => "tar.gz",
        WriteFormat::TarXz => "tar.xz",
        _ => "tar.zst",
    }
}
