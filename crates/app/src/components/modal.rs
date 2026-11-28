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

//! The one modal alert of the app (Y1 item 11). GPUI lets an app replace the renderer of
//! `Window::prompt`; [`install`] does that, so every `window.prompt(..)` in the app (delete,
//! replace / skip / keep both, Enable writing, eject, quit while copying) shows this modal and
//! no call site changed its shape: the answer is still the index of the chosen button.
//!
//! The modal dims the window, takes every key and click (GPUI paints a prompt last and sends
//! keys to its focus handle only), and fades and rises in and out; reduced motion keeps only
//! the fade.
//!
//! - **Esc** chooses the safe button: the one made with `PromptButton::cancel`, a button
//!   labelled "Cancel", else the last.
//! - **Enter** chooses the focused button. Focus starts on the safe button for a
//!   `PromptLevel::Critical` alert and when Cancel is listed first, else on the first button.
//! - **Tab**, **Shift+Tab**, **Left** and **Right** move between the checkbox, Details and the
//!   buttons; **Space** works like Enter.
//! - Optional extras, given with [`with_extras`] just before the `prompt` call: facts (two
//!   lines such as the existing and the new file's size and date), a "Do this for all"
//!   checkbox (read the answer with [`checked`]) and a Details disclosure for an error's text.

use gpui::{
    AnimationExt, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, PromptButton, PromptHandle, PromptLevel,
    PromptResponse, Render, RenderablePromptHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};

use crate::theme::{
    Appearance, Theme, fonts, motion,
    scale::{elevation, radius, size, space, text},
};

/// The key context of the modal.
const MODAL: &str = "Modal";

/// How much of the window the veil hides, at its fullest.
const VEIL: f32 = 0.72;

gpui::actions!(
    modal,
    [
        /// Chooses the safe button.
        Dismiss,
        /// Activates what has the focus.
        Activate,
        /// Moves the focus on.
        Next,
        /// Moves the focus back.
        Previous,
    ]
);

/// A line of the facts block: `label` in the quiet ink, `value` in the plain one.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub label: SharedString,
    pub value: SharedString,
}

impl Fact {
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// What a modal can show besides its message, detail and buttons.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    /// Lines under the detail, e.g. the two files of a name clash.
    pub facts: Vec<Fact>,
    /// The label of a checkbox ("Do this for all"); `None` shows no checkbox.
    pub check: Option<SharedString>,
    /// Text behind a "Details" disclosure, closed at first; `None` shows no disclosure.
    pub more: Option<SharedString>,
}

/// The extras for the next prompt, and whether the last answer had the box ticked.
#[derive(Default)]
struct State {
    pending: Option<Extras>,
    last_checked: bool,
}

impl Global for State {}

/// Makes this modal the renderer of every `Window::prompt`. Call once at startup.
pub fn install(cx: &mut App) {
    cx.set_global(State::default());
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(MODAL)),
        KeyBinding::new("enter", Activate, Some(MODAL)),
        KeyBinding::new("space", Activate, Some(MODAL)),
        KeyBinding::new("tab", Next, Some(MODAL)),
        KeyBinding::new("right", Next, Some(MODAL)),
        KeyBinding::new("shift-tab", Previous, Some(MODAL)),
        KeyBinding::new("left", Previous, Some(MODAL)),
    ]);
    cx.set_prompt_builder(build);
}

/// Opens a modal with `extras` and returns the index of the chosen button, `None` when the
/// window went away first. Prefer this to a bare `window.prompt(..)` whenever extras are wanted:
/// the extras can only reach this modal.
pub fn ask(
    window: &mut Window,
    cx: &mut App,
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    buttons: &[&str],
    extras: Extras,
) -> impl std::future::Future<Output = Option<usize>> + use<> {
    cx.global_mut::<State>().pending = Some(extras);
    let answer = window.prompt(level, message, detail, buttons, cx);
    async move { answer.await.ok() }
}

#[allow(dead_code)] // for the lanes that ask "Do this for all"
/// Whether the checkbox of the last answered modal was ticked.
pub fn checked(cx: &App) -> bool {
    cx.try_global::<State>().is_some_and(|state| state.last_checked)
}

fn build(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let extras = if cx.has_global::<State>() {
        cx.global_mut::<State>().pending.take().unwrap_or_default()
    } else {
        Extras::default()
    };
    let view = cx.new(|cx| Modal::new(level, message, detail, actions, extras, cx));
    handle.with_view(view, window, cx)
}

/// What the keyboard can rest on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Check,
    More,
    Button(usize),
}

/// Which button Esc chooses: an explicit cancel button, a "Cancel" label, else the last.
fn safe_button(actions: &[PromptButton]) -> usize {
    actions
        .iter()
        .position(|button| matches!(button, PromptButton::Cancel(_)))
        .or_else(|| {
            actions
                .iter()
                .position(|button| button.label().eq_ignore_ascii_case("cancel"))
        })
        .unwrap_or(actions.len().saturating_sub(1))
}

/// Which button has the focus first: the safe one for a critical alert or when Cancel is listed
/// first (the sidebar's "Enable writing"), else the first.
fn first_focus(level: PromptLevel, safe: usize) -> usize {
    if level == PromptLevel::Critical || safe == 0 {
        safe
    } else {
        0
    }
}

/// Which button is drawn in the warning colour: the first one that is not the safe one, on an
/// alert about something that cannot be undone or is risky.
fn danger_button(level: PromptLevel, safe: usize, count: usize) -> Option<usize> {
    (level == PromptLevel::Critical && count > 1)
        .then(|| (0..count).find(|&ix| ix != safe))
        .flatten()
}

/// The stop after (`forward`) or before `at`, wrapping.
fn step(stops: &[Stop], at: Stop, forward: bool) -> Stop {
    let Some(ix) = stops.iter().position(|&stop| stop == at) else {
        return stops.first().copied().unwrap_or(at);
    };
    let count = stops.len();
    stops[if forward {
        (ix + 1) % count
    } else {
        (ix + count - 1) % count
    }]
}

struct Modal {
    level: PromptLevel,
    message: SharedString,
    detail: Option<SharedString>,
    actions: Vec<PromptButton>,
    extras: Extras,
    focus: FocusHandle,
    at: Stop,
    safe: usize,
    ticked: bool,
    more_open: bool,
    /// The button chosen while the modal fades out; input is ignored meanwhile.
    leaving: Option<usize>,
}

impl Modal {
    fn new(
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        actions: &[PromptButton],
        extras: Extras,
        cx: &mut Context<Self>,
    ) -> Self {
        let safe = safe_button(actions);
        Self {
            level,
            message: message.to_owned().into(),
            detail: detail.filter(|d| !d.is_empty()).map(|d| d.to_owned().into()),
            actions: actions.to_vec(),
            extras,
            focus: cx.focus_handle(),
            at: Stop::Button(first_focus(level, safe)),
            safe,
            ticked: false,
            more_open: false,
            leaving: None,
        }
    }

    fn stops(&self) -> Vec<Stop> {
        let mut stops = Vec::new();
        if self.extras.check.is_some() {
            stops.push(Stop::Check);
        }
        if self.extras.more.is_some() {
            stops.push(Stop::More);
        }
        stops.extend((0..self.actions.len()).map(Stop::Button));
        stops
    }

    /// Answers with button `ix` once the fade-out is over.
    fn choose(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.leaving.is_some() || ix >= self.actions.len().max(1) {
            return;
        }
        self.leaving = Some(ix);
        let ticked = self.ticked;
        cx.global_mut::<State>().last_checked = ticked;
        let exit = motion::timing_for(motion::STANDARD, motion::reduced(cx)).exit();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(exit.duration).await;
            this.update(cx, |_, cx| cx.emit(PromptResponse(ix))).ok();
        })
        .detach();
    }

    fn activate(&mut self, at: Stop, cx: &mut Context<Self>) {
        match at {
            Stop::Check => self.ticked = !self.ticked,
            Stop::More => self.more_open = !self.more_open,
            Stop::Button(ix) => self.choose(ix, cx),
        }
        self.at = at;
        cx.notify();
    }

    fn button(&self, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let label = self.actions[ix].label().clone();
        let focused = self.at == Stop::Button(ix);
        let danger = danger_button(self.level, self.safe, self.actions.len()) == Some(ix);
        let (bg, fg) = if danger {
            (colors.log_error, colors.sheet)
        } else if ix == self.safe {
            (colors.field, colors.ink)
        } else {
            (colors.ink, colors.sheet)
        };
        div()
            .id(("modal-button", ix))
            .flex()
            .items_center()
            .justify_center()
            .h(size::CONTROL)
            .px(space::S16)
            .rounded(radius::field())
            .border_1()
            .border_color(if focused { colors.ink } else { colors.line })
            .bg(bg)
            .text_color(fg)
            .text_size(text::BODY.size)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|style| style.opacity(0.85))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.activate(Stop::Button(ix), cx)))
            .into_any_element()
    }
}

impl EventEmitter<PromptResponse> for Modal {}

impl Focusable for Modal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Modal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = motion::reduced(cx);
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let appearance: Appearance = theme.appearance;
        let timing = motion::timing_for(motion::STANDARD, reduced);
        let leaving = self.leaving.is_some();
        let timing = if leaving { timing.exit() } else { timing };
        let rise = if reduced { 0.0 } else { motion::FOLDER_SLIDE };
        let pass = usize::from(leaving);

        let buttons: Vec<_> = (0..self.actions.len()).map(|ix| self.button(ix, cx)).collect();

        let mut panel = div()
            .id("modal-panel")
            .flex()
            .flex_col()
            .gap(space::S12)
            .w(size::MODAL)
            .max_w_full()
            .p(space::S24)
            .rounded(radius::sheet())
            .bg(colors.sheet)
            .shadow(elevation::popover(appearance, &colors))
            .text_color(colors.ink)
            .child(
                div()
                    .text_size(text::HEADING.size)
                    .font_weight(text::HEADING.weight)
                    .child(self.message.clone()),
            );
        if let Some(detail) = self.detail.clone() {
            panel = panel.child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink2)
                    .child(detail),
            );
        }
        if !self.extras.facts.is_empty() {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::S4)
                    .p(space::S12)
                    .rounded(radius::well())
                    .bg(colors.well)
                    .children(self.extras.facts.iter().map(|fact| {
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(text::SMALL.size)
                                    .text_color(colors.ink3)
                                    .child(fact.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(text::BODY.size)
                                    .child(fact.value.clone()),
                            )
                    })),
            );
        }
        if let Some(more) = self.extras.more.clone() {
            let focused = self.at == Stop::More;
            panel = panel.child(
                div()
                    .id("modal-more")
                    .cursor_pointer()
                    .text_size(text::SMALL.size)
                    .text_color(if focused { colors.ink } else { colors.ink2 })
                    .child(if self.more_open {
                        "Hide details"
                    } else {
                        "Details"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.activate(Stop::More, cx))),
            );
            if self.more_open {
                panel = panel.child(
                    div()
                        .max_h(size::MODAL_DETAILS)
                        .overflow_hidden()
                        .p(space::S8)
                        .rounded(radius::row())
                        .bg(colors.well)
                        .font_family(fonts::mono_family())
                        .text_size(text::MONO.size)
                        .text_color(colors.ink2)
                        .child(more),
                );
            }
        }
        if let Some(label) = self.extras.check.clone() {
            let focused = self.at == Stop::Check;
            let ticked = self.ticked;
            panel = panel.child(
                div()
                    .id("modal-check")
                    .flex()
                    .items_center()
                    .gap(space::S8)
                    .cursor_pointer()
                    .text_size(text::BODY.size)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(size::CHECKBOX)
                            .rounded(radius::mark())
                            .border_1()
                            .border_color(if focused { colors.ink } else { colors.line })
                            .bg(if ticked { colors.ink } else { colors.field })
                            .text_color(colors.sheet)
                            .text_size(text::SMALL.size)
                            .child(if ticked { "\u{2713}" } else { "" }),
                    )
                    .child(label)
                    .on_click(cx.listener(|this, _, _, cx| this.activate(Stop::Check, cx))),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .justify_end()
                .gap(space::S8)
                .pt(space::S4)
                .children(buttons),
        );
        let panel = panel.with_animation(("modal-in", pass), timing.animation(), move |panel, t| {
            let t = if leaving { 1.0 - t } else { t };
            panel.opacity(t).mt(px(rise * (1.0 - t)))
        });

        let scrim = div().absolute().size_full().with_animation(
            ("modal-scrim", pass),
            timing.animation(),
            move |scrim, t| {
                let t = if leaving { 1.0 - t } else { t };
                scrim.bg(colors.desk.opacity(VEIL * t))
            },
        );

        div()
            .id("modal")
            .key_context(MODAL)
            .track_focus(&self.focus)
            .size_full()
            .occlude()
            .font_family(fonts::ui_family())
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                let safe = this.safe;
                this.activate(Stop::Button(safe), cx);
            }))
            .on_action(cx.listener(|this, _: &Activate, _, cx| {
                let at = this.at;
                this.activate(at, cx);
            }))
            .on_action(cx.listener(|this, _: &Next, _, cx| {
                this.at = step(&this.stops(), this.at, true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Previous, _, cx| {
                this.at = step(&this.stops(), this.at, false);
                cx.notify();
            }))
            .child(scrim)
            .child(
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(space::S24)
                    .child(panel),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labelled(labels: &[&str]) -> Vec<PromptButton> {
        labels.iter().map(|&l| PromptButton::from(l)).collect()
    }

    #[test]
    fn escape_is_the_cancel_button_wherever_it_stands() {
        assert_eq!(safe_button(&labelled(&["Delete", "Cancel"])), 1);
        assert_eq!(
            safe_button(&[PromptButton::cancel("Not now"), PromptButton::new("Enable")]),
            0
        );
        assert_eq!(safe_button(&labelled(&["Replace", "Keep both", "Skip", "Cancel"])), 3);
        // No cancel button: the last one.
        assert_eq!(safe_button(&labelled(&["Keep", "Quit"])), 1);
    }

    #[test]
    fn focus_starts_on_the_safe_choice_for_critical_alerts_and_cancel_first() {
        assert_eq!(first_focus(PromptLevel::Critical, 1), 1);
        assert_eq!(first_focus(PromptLevel::Warning, 1), 0);
        assert_eq!(first_focus(PromptLevel::Warning, 0), 0);
    }

    #[test]
    fn only_a_critical_alert_with_a_choice_draws_a_danger_button() {
        assert_eq!(danger_button(PromptLevel::Critical, 1, 2), Some(0));
        assert_eq!(danger_button(PromptLevel::Critical, 0, 2), Some(1));
        assert_eq!(danger_button(PromptLevel::Critical, 0, 1), None);
        assert_eq!(danger_button(PromptLevel::Warning, 1, 2), None);
    }

    #[test]
    fn tab_wraps_both_ways() {
        let stops = [Stop::Check, Stop::Button(0), Stop::Button(1)];
        assert_eq!(step(&stops, Stop::Button(1), true), Stop::Check);
        assert_eq!(step(&stops, Stop::Check, false), Stop::Button(1));
        assert_eq!(step(&stops, Stop::More, true), Stop::Check);
    }
}
