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

//! The question above the footer for an encrypted archive (`x2-look-reach-preview.md` 3.5):
//! "<name> is password protected. [password] [Cancel] [Open]". A refused password asks again with
//! "Wrong password. Try again." It is the same strip the copy question uses: it takes the keyboard
//! when it appears and gives it back when it goes. The text box is the PDF viewer's kind (the
//! `PdfInput` key context), and the characters show as dots. Encrypted volumes ask in the unlock
//! sheet (`unlock_sheet.rs`).

use gpui::{
    Context, Entity, FocusHandle, IntoElement, KeyDownEvent, Render, SharedString, Subscription,
    Window, WindowId, div, prelude::*, px,
};
use std::time::Instant;

use crate::components::copy_ui::outline_button;
use crate::keymap::{PDF_INPUT, controls, pdf as actions};
use crate::state::sources::{PasswordQuestion, Sources};
use crate::theme::{
    Theme, metrics, motion,
    scale::{radius, space, text},
};

/// Longest password taken.
const MAX_CHARS: usize = 200;

/// The archive's question, unless `window` is showing the unlock sheet.
fn shown_question(sources: &Sources, window: &Window) -> Option<PasswordQuestion> {
    let here = window.window_handle().window_id();
    let sheet = sources
        .volume_question()
        .is_some_and(|question| question.window.is_none_or(|asked| asked == here));
    sources.archive_question(here).filter(|_| !sheet)
}

/// The strip. It shows while [`Sources::archive_question`] holds an archive.
pub struct PasswordStrip {
    sources: Entity<Sources>,
    /// The window it is in: it shows and answers that window's questions.
    window: WindowId,
    input: FocusHandle,
    cancel: FocusHandle,
    open: FocusHandle,
    password: String,
    /// The strip was showing at the last change, to move the focus once on each side.
    shown: bool,
    previous: Option<FocusHandle>,
    /// The strip coming in, from the moment it appeared.
    entrance: Option<motion::Entrance>,
    _subscription: Subscription,
}

impl PasswordStrip {
    /// The strip of `sources`.
    pub fn new(sources: Entity<Sources>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe_in(&sources, window, |this, sources, window, cx| {
            let showing = shown_question(sources.read(cx), window).is_some();
            if showing && !this.shown {
                this.previous = window.focused(cx);
                this.entrance = Some(motion::Entrance::new(
                    motion::FOLDER_SLIDE,
                    motion::STANDARD,
                    Instant::now(),
                    motion::reduced(cx),
                ));
                this.password.clear();
                window.focus(&this.input);
            } else if showing {
                // Asked again: the old text was refused.
                this.password.clear();
            } else if !showing
                && this.shown
                && let Some(previous) = this.previous.take()
                && this.holds_focus(window)
            {
                window.focus(&previous);
            }
            this.shown = showing;
            cx.notify();
        });
        Self {
            sources,
            window: window.window_handle().window_id(),
            input: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            open: cx.focus_handle().tab_stop(true),
            password: String::new(),
            shown: false,
            previous: None,
            entrance: None,
            _subscription: subscription,
        }
    }

    fn holds_focus(&self, window: &Window) -> bool {
        [&self.input, &self.cancel, &self.open]
            .iter()
            .any(|handle| handle.is_focused(window))
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.password.is_empty() {
            return;
        }
        let password = std::mem::take(&mut self.password);
        let window = self.window;
        self.sources.update(cx, |sources, cx| {
            sources.submit_archive_password(window, password, cx)
        });
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.password.clear();
        let window = self.window;
        self.sources.update(cx, |sources, cx| {
            sources.cancel_archive_password(window, cx)
        });
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.secondary() && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                for c in pasted.chars().filter(|c| !c.is_control()) {
                    if self.password.chars().count() < MAX_CHARS {
                        self.password.push(c);
                    }
                }
            }
        } else if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        } else if keystroke.key == "backspace" {
            self.password.pop();
        } else if let Some(typed) = &keystroke.key_char {
            for c in typed.chars().filter(|c| !c.is_control()) {
                if self.password.chars().count() < MAX_CHARS {
                    self.password.push(c);
                }
            }
        } else {
            return;
        }
        cx.notify();
    }
}

impl Render for PasswordStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let question = shown_question(self.sources.read(cx), window);
        let Some(PasswordQuestion { name, wrong, .. }) = question else {
            return div().into_any_element();
        };
        let colors = Theme::get(cx).colors;
        let ink = colors.ink;
        let message = if wrong {
            SharedString::from("Wrong password. Try again.")
        } else {
            SharedString::from(format!("{name} is password protected."))
        };
        let dots = SharedString::from("\u{2022}".repeat(self.password.chars().count()));
        let focused = self.input.is_focused(window);
        let field = div()
            .id("archive-password")
            .key_context(PDF_INPUT)
            .track_focus(&self.input)
            .on_action(cx.listener(|this, _: &actions::Confirm, _, cx| this.submit(cx)))
            .on_action(cx.listener(|this, _: &actions::Close, _, cx| this.dismiss(cx)))
            .on_action(cx.listener(|_, _: &actions::Ignore, _, _| {}))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.key_down(event, cx);
            }))
            // The field gives way before the words do, down to a width that still shows a
            // password's length (Z3: at the default width the words were cut at 34 characters).
            .flex_shrink()
            .min_w(px(120.))
            .w(metrics::PDF_FIELD_WIDTH)
            .h(metrics::PDF_BUTTON)
            .px(space::S8)
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus(move |style| style.border_color(ink))
            .text_size(text::SMALL.size)
            .text_color(colors.ink)
            .child(if self.password.is_empty() {
                div()
                    .text_color(colors.ink3)
                    .child("Password")
                    .into_any_element()
            } else {
                div().whitespace_nowrap().child(dots).into_any_element()
            })
            .when(focused, |field| {
                field.child(div().flex_none().w(px(1.)).h(px(14.)).ml(px(1.)).bg(ink))
            });
        let cancel = outline_button("archive-password-cancel", "Cancel", &self.cancel, &colors)
            .on_action(cx.listener(|this, _: &controls::Press, _, cx| this.dismiss(cx)))
            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)));
        let open = outline_button("archive-password-open", "Open", &self.open, &colors)
            .on_action(cx.listener(|this, _: &controls::Press, _, cx| this.submit(cx)))
            .on_click(cx.listener(|this, _, _, cx| this.submit(cx)));

        let frame = self
            .entrance
            .and_then(|entrance| entrance.at(Instant::now()));
        if frame.is_some() {
            window.request_animation_frame();
        }
        let (offset, opacity) = frame.unwrap_or((0.0, 1.0));
        div()
            .id("archive-password-strip")
            .relative()
            .top(px(offset))
            .opacity(opacity)
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .pl(metrics::ROW_INSET + metrics::ROW_PADDING)
            .pr(metrics::ROW_PADDING)
            .py(space::S8)
            .border_t_1()
            .border_color(colors.line)
            .bg(colors.well)
            .text_size(text::SMALL.size)
            .text_color(if wrong { colors.ink } else { colors.ink2 })
            .whitespace_nowrap()
            .child({
                // The strip is narrow next to the field and the buttons: a long name cuts the
                // words, so hovering shows all of them (Z3).
                let full = message.clone();
                div()
                    .id("password-message")
                    .min_w_0()
                    .truncate()
                    .tooltip(move |_, cx| crate::components::sidebar::tooltip(full.clone(), cx))
                    .child(message)
            })
            .child(field)
            .child(div().flex_1())
            .child(cancel)
            .child(open)
            .into_any_element()
    }
}

#[cfg(feature = "test-driver")]
impl PasswordStrip {
    /// The pipe's `password`: types `secret` into the field and presses Open.
    pub(crate) fn test_submit(&mut self, secret: &str, cx: &mut Context<Self>) {
        self.password.clear();
        self.password.extend(secret.chars().take(MAX_CHARS));
        self.submit(cx);
    }
}
