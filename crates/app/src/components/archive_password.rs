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
//! "Wrong password. Try again." The same strip asks for an encrypted volume (`x3` 5.5): "<name>
//! is encrypted. [password] [Cancel] [Unlock]", with the volume's hint when it has one, and
//! "Unlocking <name>..." while the key is derived. It is the same strip the copy question uses:
//! it takes the keyboard when it appears and gives it back when it goes. The text box is the PDF viewer's
//! kind (the `PdfInput` key context), and the characters show as dots.

use gpui::{
    Animation, AnimationExt, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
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

/// The strip. It shows while [`Sources::password_ask`] holds an archive.
pub struct PasswordStrip {
    sources: Entity<Sources>,
    input: FocusHandle,
    cancel: FocusHandle,
    open: FocusHandle,
    password: String,
    /// The strip was showing at the last change, to move the focus once on each side.
    shown: bool,
    /// A password was being tried at the last change.
    trying: bool,
    previous: Option<FocusHandle>,
    /// The strip coming in, from the moment it appeared.
    entrance: Option<motion::Entrance>,
    _subscription: Subscription,
}

impl PasswordStrip {
    /// The strip of `sources`.
    pub fn new(sources: Entity<Sources>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe_in(&sources, window, |this, sources, window, cx| {
            let ask = sources.read(cx).password_ask();
            let showing = ask.is_some();
            let trying = ask.as_ref().is_some_and(|ask| ask.trying);
            if trying {
                // The password went to the key derivation; nothing is typed until it answers.
                this.password.clear();
            } else if this.trying && showing {
                // It answered: the field is back, empty, and takes the keyboard again.
                this.password.clear();
                window.focus(&this.input);
            } else if showing && !this.shown {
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
            this.trying = trying;
            this.shown = showing;
            cx.notify();
        });
        Self {
            sources,
            input: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            open: cx.focus_handle().tab_stop(true),
            password: String::new(),
            shown: false,
            trying: false,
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
        self.sources.update(cx, |sources, cx| {
            sources.submit_archive_password(password, cx)
        });
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.password.clear();
        self.sources
            .update(cx, |sources, cx| sources.cancel_archive_password(cx));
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
        let Some(question) = self.sources.read(cx).password_ask() else {
            return div().into_any_element();
        };
        let PasswordQuestion {
            name,
            wrong,
            volume,
            hint,
            trying,
            write,
        } = question;
        let colors = Theme::get(cx).colors;
        let ink = colors.ink;
        let message = if trying {
            SharedString::from(format!("Unlocking {name}\u{2026}"))
        } else if wrong {
            SharedString::from("Wrong password. Try again.")
        } else if write {
            SharedString::from(format!(
                "Password for {name}"
            ))
        } else if volume {
            SharedString::from(format!("{name} is encrypted."))
        } else {
            SharedString::from(format!("{name} is password protected."))
        };
        let hint = hint
            .filter(|_| volume && !trying)
            .map(|hint| SharedString::from(format!("Hint: {hint}")));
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
        let open = outline_button(
            "archive-password-open",
            if write {
                "Enable writing"
            } else if volume {
                "Unlock"
            } else {
                "Open"
            },
            &self.open,
            &colors,
        )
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
            .child(if trying {
                // The key derivation takes a moment by design: the words breathe until it ends.
                let words = div().min_w_0().truncate().child(message);
                if motion::reduced(cx) {
                    words.into_any_element()
                } else {
                    words
                        .with_animation(
                            "unlock-breath",
                            Animation::new(motion::SWEEP_PASS).repeat(),
                            |words, t| {
                                words.opacity(0.6 + 0.4 * (t * std::f32::consts::TAU).cos().abs())
                            },
                        )
                        .into_any_element()
                }
            } else {
                // The strip is narrow next to the field and the buttons: a long name cuts the
                // words, so hovering shows all of them (Z3).
                let full = message.clone();
                div()
                    .id("password-message")
                    .min_w_0()
                    .truncate()
                    .tooltip(move |_, cx| crate::components::sidebar::tooltip(full.clone(), cx))
                    .child(message)
                    .into_any_element()
            })
            .children(hint.map(|hint| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.ink3)
                    .child(hint)
            }))
            .when(!trying, |strip| strip.child(field))
            .child(div().flex_1())
            .child(cancel)
            .when(!trying, |strip| strip.child(open))
            .into_any_element()
    }
}
