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

//! The unlock sheet (`design/y4-crypto-images.md` §2.3), one for every encrypted volume: the
//! password (as dots) or, where the format has one, the recovery key behind a "Use recovery key"
//! switch, grouped as it is typed; the volume's hint; "Unlock" (or "Enable writing" when an
//! unlocked volume asks again); and the states: unlocking, wrong secret, and why it cannot open.
//! It floats over the top of the file list like the Compress sheet, rises in and fades, takes the
//! keyboard and gives it back. Enter unlocks, Esc cancels, Tab walks the controls.

use crate::components::rename_text::{field_key, field_line};
use crate::state::rename::{FieldKey, Limit, RenameEdit, Rules};
use std::path::PathBuf;
use std::time::Instant;

use disk_atlas_lib::crypt::veracrypt::{KEYFILES_MAX, VeraSecret};

use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Entity, FocusHandle, IntoElement,
    KeyDownEvent, Keystroke, PathPromptOptions, Render, SharedString, Stateful, Subscription,
    Window, div, prelude::*, px, transparent_black,
};

use crate::components::copy_ui::outline_button;
use crate::keymap::{BUTTON, UNLOCK_INPUT, UNLOCK_SHEET, controls, pdf, unlock};
use crate::state::sources::{PasswordQuestion, Sources};
use crate::state::unlock::RecoveryLayout;
use crate::theme::{
    Colors, Theme, metrics, motion,
    scale::{elevation, radius, space, text},
};

/// Longest password taken.
const MAX_PASSWORD_CHARS: usize = 200;

/// Where the sheet is in its life.
#[derive(Debug, Clone, Copy)]
enum Phase {
    Closed,
    /// Open since.
    Open(Instant),
    /// Leaving since.
    Closing(Instant),
}

/// Which text field takes the typing: the password (or recovery key), or one of VeraCrypt's extras.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Main,
    /// The PIM (digits).
    Pim,
    /// The hidden volume's password, to protect it while writing the outer volume.
    Hidden,
}

/// Most digits of a PIM.
const PIM_DIGITS: usize = 8;

/// The sheet. It shows while [`Sources::volume_question`] holds a volume this window asked about.
pub struct UnlockSheet {
    sources: Entity<Sources>,
    phase: Phase,
    /// The question shown: kept while the sheet leaves.
    question: Option<PasswordQuestion>,
    password: RenameEdit,
    /// The recovery key as typed, without hyphens.
    recovery: String,
    /// Select all was pressed on the recovery key.
    recovery_all: bool,
    use_recovery: bool,
    /// VeraCrypt: the PIM as typed, the keyfiles chosen, the hidden volume's password and the field typing goes to.
    pim: RenameEdit,
    keyfiles: Vec<PathBuf>,
    hidden: RenameEdit,
    slot: Slot,
    add_key: FocusHandle,
    clear_keys: FocusHandle,
    /// Counts flips of the switch, so each one animates once.
    flips: usize,
    input: FocusHandle,
    switch: FocusHandle,
    cancel: FocusHandle,
    ok: FocusHandle,
    /// Where the keyboard was before the sheet took it.
    previous: Option<FocusHandle>,
    _subscription: Subscription,
}

impl UnlockSheet {
    /// The sheet of `sources`.
    pub fn new(sources: Entity<Sources>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe_in(&sources, window, |this, sources, window, cx| {
            // Only the window that asked shows the sheet.
            let here = window.window_handle().window_id();
            let ask = sources
                .read(cx)
                .volume_question()
                .filter(|question| question.window.is_none_or(|asked| asked == here));
            this.follow(ask, window, cx);
        });
        Self {
            sources,
            phase: Phase::Closed,
            question: None,
            password: RenameEdit::default(),
            recovery: String::new(),
            recovery_all: false,
            use_recovery: false,
            pim: RenameEdit::default(),
            keyfiles: Vec::new(),
            hidden: RenameEdit::default(),
            slot: Slot::Main,
            add_key: cx.focus_handle().tab_stop(true),
            clear_keys: cx.focus_handle().tab_stop(true),
            flips: 0,
            input: cx.focus_handle().tab_stop(true),
            switch: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            ok: cx.focus_handle().tab_stop(true),
            previous: None,
            _subscription: subscription,
        }
    }

    /// Takes the question now asked: opens, empties the field after a try, or leaves.
    fn follow(
        &mut self,
        ask: Option<PasswordQuestion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = matches!(self.phase, Phase::Open(_));
        let Some(ask) = ask else {
            if open {
                self.phase = Phase::Closing(Instant::now());
                self.forget();
                if let Some(previous) = self.previous.take()
                    && self.holds_focus(window)
                {
                    window.focus(&previous);
                }
                cx.notify();
            }
            return;
        };
        let other = self
            .question
            .as_ref()
            .is_none_or(|had| had.source != ask.source || had.write != ask.write);
        let answered = self.question.as_ref().is_some_and(|had| had.trying) && !ask.trying;
        if !open || other {
            if !open {
                self.previous = window.focused(cx);
                self.phase = Phase::Open(Instant::now());
            }
            self.forget();
            self.use_recovery = false;
            self.pim.clear();
            self.keyfiles.clear();
            self.slot = Slot::Main;
            window.focus(&self.input);
        } else if ask.trying {
            // The secret went to the key derivation; nothing is typed until it answers.
            self.forget();
        } else if answered {
            self.forget();
            self.slot = Slot::Main;
            window.focus(&self.input);
        } else if self.question.as_ref() == Some(&ask) {
            return;
        }
        self.question = Some(ask);
        cx.notify();
    }

    fn forget(&mut self) {
        self.password.clear();
        self.recovery.clear();
        self.recovery_all = false;
        self.hidden.clear();
    }

    /// The volume asked about is VeraCrypt: PIM and keyfiles, no recovery key.
    fn vera(&self) -> bool {
        self.question
            .as_ref()
            .is_some_and(|question| question.format.starts_with("VeraCrypt"))
    }

    /// The text fields shown, top to bottom.
    fn slots(&self) -> Vec<Slot> {
        let mut slots = vec![Slot::Main];
        if self.vera() {
            slots.push(Slot::Pim);
            if self
                .question
                .as_ref()
                .is_some_and(|question| question.write && question.format == "VeraCrypt")
            {
                // A system-encrypted drive has no hidden volume to protect.
                slots.push(Slot::Hidden);
            }
        }
        slots
    }

    /// Moves the typing to the next field (`by` of 1) or the one before (`by` of -1).
    fn move_slot(&mut self, by: isize, cx: &mut Context<Self>) {
        let slots = self.slots();
        let at = slots
            .iter()
            .position(|slot| *slot == self.slot)
            .unwrap_or(0);
        let next = (at as isize + by).rem_euclid(slots.len() as isize) as usize;
        self.slot = slots[next];
        cx.notify();
    }

    /// "Add keyfile…": the system's file prompt; the files chosen join the list.
    fn add_keyfile(&mut self, cx: &mut Context<Self>) {
        if self.trying() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                this.update(cx, |this, cx| {
                    for path in paths {
                        if this.keyfiles.len() < KEYFILES_MAX && !this.keyfiles.contains(&path) {
                            this.keyfiles.push(path);
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn clear_keyfiles(&mut self, cx: &mut Context<Self>) {
        self.keyfiles.clear();
        cx.notify();
    }

    fn holds_focus(&self, window: &Window) -> bool {
        [
            &self.input,
            &self.switch,
            &self.cancel,
            &self.ok,
            &self.add_key,
            &self.clear_keys,
        ]
        .iter()
        .any(|handle| handle.is_focused(window))
    }

    /// The recovery key layout of the volume asked about.
    fn layout(&self) -> Option<RecoveryLayout> {
        self.question
            .as_ref()
            .and_then(|question| RecoveryLayout::of(&question.format))
    }

    /// The secret to try, when enough of it is typed.
    fn secret(&self) -> Option<String> {
        if self.vera() {
            // The keyfiles may carry the whole secret.
            return (!self.password.is_empty() || !self.keyfiles.is_empty()).then(|| {
                VeraSecret {
                    password: self.password.text().to_owned(),
                    pim: self.pim.text().parse().unwrap_or(0),
                    keyfiles: self.keyfiles.clone(),
                    hidden_password: Some(self.hidden.text().to_owned())
                        .filter(|hidden| !hidden.is_empty()),
                }
                .encode()
            });
        }
        match self.layout().filter(|_| self.use_recovery) {
            Some(layout) => {
                (self.recovery.len() == layout.length()).then(|| layout.grouped(&self.recovery))
            }
            None => (!self.password.is_empty()).then(|| self.password.text().to_owned()),
        }
    }

    fn trying(&self) -> bool {
        self.question
            .as_ref()
            .is_some_and(|question| question.trying)
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open(_)) || self.trying() {
            return;
        }
        let Some(secret) = self.secret() else {
            return;
        };
        self.forget();
        self.sources
            .update(cx, |sources, cx| sources.submit_volume_password(secret, cx));
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.forget();
        self.sources
            .update(cx, |sources, cx| sources.cancel_volume_ask(cx));
    }

    fn flip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout().is_none() || self.trying() {
            return;
        }
        self.use_recovery = !self.use_recovery;
        self.flips += 1;
        self.forget();
        window.focus(&self.input);
        cx.notify();
    }

    /// Every key of the field the keyboard is in. The keys the contexts around the sheet bind
    /// (Space, Backspace, Ctrl+V) are unbound in `UnlockInput`, so they arrive here too.
    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.trying() {
            return;
        }
        let keystroke = &event.keystroke;
        let digit = |c: char| c.is_ascii_digit().then_some(c);
        let (edit, rules) = match self.layout().filter(|_| self.use_recovery) {
            _ if self.slot == Slot::Pim => (
                &mut self.pim,
                Rules {
                    limit: Limit::Chars(PIM_DIGITS),
                    accept: &digit,
                    secret: false,
                },
            ),
            _ if self.slot == Slot::Hidden => (
                &mut self.hidden,
                Rules::secret(Limit::Chars(MAX_PASSWORD_CHARS)),
            ),
            Some(layout) => return self.recovery_key(layout, keystroke, cx),
            None => (
                &mut self.password,
                Rules::secret(Limit::Chars(MAX_PASSWORD_CHARS)),
            ),
        };
        if field_key(edit, keystroke, rules, cx) != FieldKey::Ignored {
            cx.notify();
        }
    }

    /// The recovery key is typed in its groups, from left to right: there is no caret. Select
    /// all marks the whole key, and the next typing, paste or Backspace replaces it. It is a
    /// secret, so it is never copied.
    fn recovery_key(
        &mut self,
        layout: RecoveryLayout,
        keystroke: &Keystroke,
        cx: &mut Context<Self>,
    ) {
        let command = keystroke.modifiers.secondary() && !keystroke.modifiers.alt;
        let pasted;
        let text = match keystroke.key.as_str() {
            "a" if command => {
                self.recovery_all = !self.recovery.is_empty();
                return cx.notify();
            }
            "v" if command => {
                pasted = cx.read_from_clipboard().and_then(|item| item.text());
                pasted.as_deref()
            }
            "backspace" => {
                if std::mem::take(&mut self.recovery_all) {
                    self.recovery.clear();
                } else {
                    self.recovery.pop();
                }
                return cx.notify();
            }
            _ => crate::state::rename::typed(keystroke),
        };
        let Some(text) = text else {
            return;
        };
        if std::mem::take(&mut self.recovery_all) {
            self.recovery.clear();
        }
        layout.push(&mut self.recovery, text);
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
                        self.question = None;
                        None
                    }
                }
            }
        }
    }

    /// The field: dots for a password, the grouped text for a recovery key.
    fn field(&self, window: &Window, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let ink = colors.ink;
        let trying = self.trying();
        let layout = self.layout().filter(|_| self.use_recovery);
        let focused = self.input.is_focused(window) && !trying && self.slot == Slot::Main;
        let (empty, blank) = match layout {
            Some(layout) => (
                SharedString::from(layout.pattern()),
                self.recovery.is_empty(),
            ),
            None => (SharedString::from("Password"), self.password.is_empty()),
        };
        let content = if blank && (!focused || layout.is_some()) {
            div()
                .min_w_0()
                .truncate()
                .text_color(colors.ink3)
                .child(empty)
                .into_any_element()
        } else if let Some(layout) = layout {
            div()
                .whitespace_nowrap()
                .when(self.recovery_all, |key| {
                    key.bg(colors.mark.opacity(metrics::FIELD_SELECTION_ALPHA))
                })
                .child(SharedString::from(layout.grouped(&self.recovery)))
                .into_any_element()
        } else {
            field_line(
                "unlock-password-line",
                &self.password,
                true,
                focused,
                colors,
                cx,
                |this: &mut Self| Some(&mut this.password),
            )
            .into_any_element()
        };
        div()
            .id("unlock-field")
            .key_context(UNLOCK_INPUT)
            .track_focus(&self.input)
            .on_action(cx.listener(|this, _: &pdf::Confirm, _, cx| this.submit(cx)))
            .on_action(cx.listener(|this, _: &pdf::Close, _, cx| this.dismiss(cx)))
            .on_action(cx.listener(|this, _: &unlock::NextField, _, cx| this.move_slot(1, cx)))
            .on_action(cx.listener(|this, _: &unlock::PreviousField, _, cx| this.move_slot(-1, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.key_down(event, cx);
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.slot = Slot::Main;
                window.focus(&this.input);
                cx.notify();
            }))
            .w_full()
            .h(metrics::PDF_BUTTON)
            .px(space::S8)
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(if focused { ink } else { colors.line })
            .text_size(if layout.is_some() {
                text::SMALL.size
            } else {
                text::BODY.size
            })
            .when(trying, |field| field.opacity(0.5))
            .child(content)
            .when(focused && layout.is_some(), |field| {
                field.child(div().flex_none().w(px(1.)).h(px(14.)).ml(px(1.)).bg(ink))
            })
            .into_any_element()
    }

    /// The line under the field: unlocking, a refused secret, a failure, or the hint.
    fn status(&self, colors: &Colors, reduced: bool) -> Option<AnyElement> {
        let question = self.question.as_ref()?;
        if question.trying {
            let words = div().text_color(colors.ink2).child("Unlocking\u{2026}");
            return Some(if reduced {
                words.into_any_element()
            } else {
                // The key derivation takes a moment by design: the word breathes until it ends.
                words
                    .with_animation(
                        "unlock-breath",
                        Animation::new(motion::SWEEP_PASS).repeat(),
                        |words, t| {
                            words.opacity(0.6 + 0.4 * (t * std::f32::consts::TAU).cos().abs())
                        },
                    )
                    .into_any_element()
            });
        }
        if let Some(failure) = &question.failure {
            return Some(
                div()
                    .text_color(colors.ink)
                    .child(failure.clone())
                    .into_any_element(),
            );
        }
        let wrong = question.wrong.then(|| {
            div().text_color(colors.ink).child(if self.use_recovery {
                "Wrong recovery key. Try again."
            } else if self.vera() {
                "Wrong password, PIM or keyfiles. Try again."
            } else {
                "Wrong password. Try again."
            })
        });
        let hint = question
            .hint
            .as_ref()
            .filter(|_| !self.use_recovery)
            .map(|hint| {
                div()
                    .text_color(colors.ink2)
                    .child(SharedString::from(format!("Hint: {hint}")))
            });
        (wrong.is_some() || hint.is_some()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(space::S4)
                .children(wrong)
                .children(hint)
                .into_any_element()
        })
    }

    /// One of VeraCrypt's extra text fields: the PIM, or the hidden volume's password.
    fn extra_field(
        &self,
        slot: Slot,
        window: &Window,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.slot == slot && self.input.is_focused(window) && !self.trying();
        type EditOf = fn(&mut UnlockSheet) -> Option<&mut RenameEdit>;
        let (id, line_id, empty, edit, secret, edit_of): (_, _, _, _, _, EditOf) = match slot {
            Slot::Hidden => (
                "unlock-hidden",
                "unlock-hidden-line",
                "Hidden volume password (optional: protects it)",
                &self.hidden,
                true,
                |this| Some(&mut this.hidden),
            ),
            _ => (
                "unlock-pim",
                "unlock-pim-line",
                "PIM (optional)",
                &self.pim,
                false,
                |this| Some(&mut this.pim),
            ),
        };
        let content = if edit.is_empty() && !active {
            div()
                .min_w_0()
                .truncate()
                .text_color(colors.ink3)
                .child(empty)
                .into_any_element()
        } else {
            field_line(line_id, edit, secret, active, colors, cx, edit_of).into_any_element()
        };
        let ink = colors.ink;
        div()
            .id(id)
            .w_full()
            .h(metrics::PDF_BUTTON)
            .px(space::S8)
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(if active { ink } else { colors.line })
            .text_size(text::SMALL.size)
            .cursor_text()
            .when(self.trying(), |field| field.opacity(0.5))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.slot = slot;
                window.focus(&this.input);
                cx.notify();
            }))
            .child(content)
            .into_any_element()
    }

    /// VeraCrypt's keyfile row: what was chosen, "Add keyfile…" and "Clear".
    fn keyfile_row(&self, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let names = self
            .keyfiles
            .iter()
            .map(|path| {
                path.file_name()
                    .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
                    .into_owned()
            })
            .collect::<Vec<_>>()
            .join(", ");
        let summary = if names.is_empty() {
            "No keyfiles".to_owned()
        } else {
            names
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .child(Self::button(
                "unlock-addkey",
                "Add keyfile\u{2026}",
                &self.add_key,
                colors,
                Self::add_keyfile,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(SharedString::from(summary)),
            )
            .when(!self.keyfiles.is_empty(), |row| {
                row.child(Self::button(
                    "unlock-clearkeys",
                    "Clear",
                    &self.clear_keys,
                    colors,
                    Self::clear_keyfiles,
                    cx,
                ))
            })
            .into_any_element()
    }

    /// The "Use recovery key" switch, for a format that has one.
    fn recovery_switch(&self, colors: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.layout()?;
        let on = self.use_recovery;
        let ink = colors.ink;
        let travel =
            metrics::UNLOCK_SWITCH_WIDTH - metrics::UNLOCK_SWITCH_THUMB - space::S2 * 2. - px(2.);
        let thumb = div()
            .relative()
            .flex_none()
            .size(metrics::UNLOCK_SWITCH_THUMB)
            .rounded_full()
            .bg(if on { colors.sheet } else { colors.ink3 });
        // The thumb slides when flipped; the first drawing is already at its place.
        let thumb = if self.flips == 0 {
            thumb
                .left(if on { travel } else { px(0.) })
                .into_any_element()
        } else {
            let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
            thumb
                .with_animation(
                    ("unlock-switch", self.flips),
                    timing.animation(),
                    move |thumb, t| thumb.left(travel * if on { t } else { 1.0 - t }),
                )
                .into_any_element()
        };
        let track = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .w(metrics::UNLOCK_SWITCH_WIDTH)
            .h(metrics::UNLOCK_SWITCH_HEIGHT)
            .px(space::S2)
            .rounded_full()
            .border_1()
            .border_color(colors.line)
            .bg(if on { colors.ink } else { colors.field })
            .child(thumb);
        Some(
            div()
                .id("unlock-recovery")
                .key_context(BUTTON)
                .track_focus(&self.switch)
                .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                    this.flip(window, cx);
                }))
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        this.flip(window, cx);
                    }
                }))
                .flex()
                .flex_row()
                .items_center()
                .gap(space::S8)
                .px(space::S4)
                .py(space::S2)
                .rounded(radius::field())
                .border_1()
                .border_color(transparent_black())
                .focus(move |style| {
                    crate::theme::keyboard_only(style, |style| style.border_color(ink))
                })
                .cursor_pointer()
                .text_size(text::SMALL.size)
                .text_color(colors.ink2)
                .child(track)
                .child("Use recovery key")
                .into_any_element(),
        )
    }

    /// An outline button that does `act` on click or key.
    fn button(
        id: &'static str,
        label: &'static str,
        focus: &FocusHandle,
        colors: &Colors,
        act: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        outline_button(id, label, focus, colors)
            .on_action(cx.listener(move |this, _: &controls::Press, _, cx| act(this, cx)))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    act(this, cx);
                }
            }))
    }
}

impl Render for UnlockSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = motion::reduced(cx);
        let Some((offset, opacity, moving)) = self.frame(reduced) else {
            return div().into_any_element();
        };
        if moving {
            window.request_animation_frame();
        }
        let Some(question) = self.question.clone() else {
            return div().into_any_element();
        };
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let edge = theme.edge();
        let corner = theme.shape.radius_large;
        let shadow = elevation::popover(theme.appearance, &colors);
        let title = if question.write {
            format!("Enable writing to \u{201c}{}\u{201d}", question.name)
        } else {
            format!("Unlock \u{201c}{}\u{201d}", question.name)
        };
        // Named with its disk or image: two images may both have a "Partition 1".
        let volume = match &question.on {
            Some(on) => format!("volume on {on}"),
            None => "volume".to_owned(),
        };
        let about = if question.write {
            format!(
                "The {volume} stays encrypted. Its password is needed once more to write to it."
            )
        } else {
            format!("This {} {volume} is encrypted.", question.format)
        };
        let field = self.field(window, &colors, cx);
        let mut extras: Vec<AnyElement> = Vec::new();
        if self.vera() {
            for slot in self.slots().into_iter().filter(|slot| *slot != Slot::Main) {
                extras.push(self.extra_field(slot, window, &colors, cx));
            }
            extras.push(self.keyfile_row(&colors, cx));
        }
        let status = self.status(&colors, reduced);
        let switch = self.recovery_switch(&colors, cx);
        let cancel = Self::button(
            "unlock-cancel",
            "Cancel",
            &self.cancel,
            &colors,
            Self::dismiss,
            cx,
        );
        let label = if question.write {
            "Enable writing"
        } else {
            "Unlock"
        };
        let ready = self.secret().is_some();
        let ok = (!question.trying).then(|| {
            Self::button("unlock-ok", label, &self.ok, &colors, Self::submit, cx)
                .when(!ready, |button| button.opacity(0.5))
        });

        let card = div()
            .id("unlock-sheet")
            .key_context(UNLOCK_SHEET)
            .on_action(cx.listener(|this, _: &pdf::Close, _, cx| this.dismiss(cx)))
            .occlude()
            .relative()
            .top(px(offset))
            .opacity(opacity)
            .w(metrics::UNLOCK_SHEET_WIDTH)
            .flex()
            .flex_col()
            .gap(space::S12)
            .p(space::S16)
            .rounded(corner)
            .border_1()
            .border_color(edge)
            .bg(colors.raised)
            .shadow(shadow)
            .text_size(text::BODY.size)
            .text_color(colors.ink)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::S4)
                    .child(
                        div()
                            .w(metrics::UNLOCK_SHEET_WIDTH - space::S16 * 2.)
                            .truncate()
                            .font_weight(text::HEADING.weight)
                            .text_size(text::HEADING.size)
                            .child(SharedString::from(title)),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .child(SharedString::from(about)),
                    ),
            )
            .child(field)
            .children(extras)
            .children(status.map(|status| div().text_size(text::SMALL.size).child(status)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .children(switch)
                    .child(div().flex_1())
                    .child(cancel)
                    .children(ok),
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

#[cfg(feature = "test-driver")]
impl UnlockSheet {
    /// The pipe's `password`: types `secret` into the field (the recovery key's with `recovery`)
    /// and presses the button, as a person does.
    pub(crate) fn test_submit(
        &mut self,
        secret: &str,
        recovery: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !matches!(self.phase, Phase::Open(_)) {
            return Err("the unlock sheet is not open".into());
        }
        if self.trying() {
            return Err("a password is being tried".into());
        }
        if recovery != self.use_recovery {
            if self.layout().is_none() {
                return Err("this volume takes no recovery key".into());
            }
            self.flip(window, cx);
        }
        self.slot = Slot::Main;
        self.forget();
        match self.layout().filter(|_| self.use_recovery) {
            Some(layout) => layout.push(&mut self.recovery, secret),
            None => {
                let rules = Rules::secret(Limit::Chars(MAX_PASSWORD_CHARS));
                self.password.insert_within(secret, rules);
            }
        }
        if self.secret().is_none() {
            self.forget();
            return Err("that is not a whole secret for this volume".into());
        }
        self.submit(cx);
        Ok(())
    }
}
