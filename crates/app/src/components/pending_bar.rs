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

//! The pending-changes bar (`y4-writers.md` 8.3, Y4 B5): a SquashFS or cramfs image under write
//! is rebuilt, not changed in place, so what the user did waits as a list until **Apply** builds
//! the new image (or **Discard** forgets it). The bar sits above the footer like the fork and
//! password strips and shows while the folder listed belongs to such an image with changes
//! recorded or an Apply running.
//!
//! Apply and Discard both ask first, in the bar itself (the question, what an Apply does, Cancel
//! first). The bar takes the keyboard for the question and gives it back when it goes; Escape
//! cancels it. Everything it does goes through [`Sources`]; nothing here touches a disk.
//!
//! The action's label is data ([`ACTION`]) so the disc **Burn** of lane F can use the same bar.

use std::time::Instant;

use gpui::{
    Animation, AnimationExt as _, Context, Entity, FocusHandle, IntoElement, Render, SharedString,
    Stateful, Subscription, Window, div, prelude::*, px, relative,
};

use crate::components::copy_ui::outline_button;
use crate::components::picker_bar::primary_frame;
use crate::components::sidebar::tooltip;
use crate::keymap::{COPY_STRIP, controls, transfers as actions};
use crate::state::listing::Listing;
use crate::state::sources::{
    BurnPhase, BurnView, DiscOption, DiscOptions, PendingState, SourceId, Sources,
};
use crate::theme::{
    Theme, metrics, motion,
    scale::{radius, space, text},
};

/// The button that carries the changes out.
const ACTION: &str = "Apply";

/// The same button on a disc (`y4-writers.md` section 10).
const BURN: &str = "Burn";

/// What the bar is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Apply(SourceId),
    Discard(SourceId),
}

/// The bar. One per explorer window.
pub struct PendingBar {
    listing: Entity<Listing>,
    sources: Entity<Sources>,
    discard: FocusHandle,
    apply: FocusHandle,
    cancel: FocusHandle,
    confirm: FocusHandle,
    finish: FocusHandle,
    verify: FocusHandle,
    eject: FocusHandle,
    skip: FocusHandle,
    asking: Option<Ask>,
    /// Whether the bar was showing at the last change, to slide it in once.
    shown: bool,
    /// Where the keyboard was before a question took it.
    previous: Option<FocusHandle>,
    entrance: Option<motion::Entrance>,
    _subscriptions: Vec<Subscription>,
}

impl PendingBar {
    /// The bar of the window that lists `listing`.
    pub fn new(listing: Entity<Listing>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sources = listing.read(cx).sources().clone();
        let subscriptions = vec![
            cx.observe_in(&sources, window, |this, _, window, cx| {
                this.changed(window, cx)
            }),
            cx.observe_in(&listing, window, |this, _, window, cx| {
                this.changed(window, cx)
            }),
        ];
        Self {
            listing,
            sources,
            discard: cx.focus_handle().tab_stop(true),
            apply: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            confirm: cx.focus_handle().tab_stop(true),
            finish: cx.focus_handle().tab_stop(true),
            verify: cx.focus_handle().tab_stop(true),
            eject: cx.focus_handle().tab_stop(true),
            skip: cx.focus_handle().tab_stop(true),
            asking: None,
            shown: false,
            previous: None,
            entrance: None,
            _subscriptions: subscriptions,
        }
    }

    /// The image the window lists and what waits on it.
    fn state(&self, cx: &gpui::App) -> Option<(SourceId, PendingState)> {
        let source = self.listing.read(cx).location()?.source();
        Some((source, self.sources.read(cx).pending_state(source)?))
    }

    fn holds_focus(&self, window: &Window) -> bool {
        [
            &self.discard,
            &self.apply,
            &self.cancel,
            &self.confirm,
            &self.finish,
            &self.verify,
            &self.eject,
            &self.skip,
        ]
        .iter()
        .any(|handle| handle.is_focused(window))
    }

    /// Sources or the listing changed: slide in or out, and drop a question about an image that
    /// has nothing waiting any more (the window moved on, or Apply ended).
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state(cx);
        let showing = state.is_some();
        if let Some(ask) = self.asking {
            let still = state.is_some_and(|(source, now)| {
                let id = match ask {
                    Ask::Apply(id) | Ask::Discard(id) => id,
                };
                id == source && !now.applying
            });
            if !still {
                self.end_ask(window);
            }
        }
        if showing && !self.shown {
            self.entrance = Some(motion::Entrance::new(
                motion::FOLDER_SLIDE,
                motion::STANDARD,
                Instant::now(),
                motion::reduced(cx),
            ));
        }
        self.shown = showing;
        cx.notify();
    }

    fn start_ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_none() {
            self.previous = window.focused(cx);
        }
        self.asking = Some(ask);
        self.entrance = Some(motion::Entrance::new(
            motion::FOLDER_SLIDE,
            motion::QUICK,
            Instant::now(),
            motion::reduced(cx),
        ));
        // Cancel first: Enter on the question never does the harder thing.
        window.focus(&self.cancel);
        cx.notify();
    }

    fn end_ask(&mut self, window: &mut Window) {
        self.asking = None;
        if let Some(previous) = self.previous.take()
            && self.holds_focus(window)
        {
            window.focus(&previous);
        }
    }

    fn cancel_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_ask(window);
        cx.notify();
    }

    fn confirm_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.asking else { return };
        self.end_ask(window);
        self.sources.update(cx, |sources, cx| match ask {
            Ask::Apply(id) => sources.apply_changes(id, cx),
            Ask::Discard(id) => sources.discard_changes(id, cx),
        });
        cx.notify();
    }
}

/// The button's label: a disc is burned, an image is applied.
fn action(state: &PendingState) -> &'static str {
    if state.disc.is_some() { BURN } else { ACTION }
}

/// "Burning… 41%", "Verifying… 12%" and the like, for the bar of a running burn.
fn burn_words(burn: &BurnView) -> String {
    let verb = match burn.phase {
        BurnPhase::Preparing => return "Reading the disc\u{2026}".to_owned(),
        BurnPhase::Burning => "Burning",
        BurnPhase::Verifying => "Verifying",
    };
    let stop = if burn.cancelling {
        " \u{b7} stopping\u{2026}"
    } else {
        ""
    };
    if burn.total == 0 {
        return format!("{verb}\u{2026}{stop}");
    }
    let percent = burn.done.saturating_mul(100) / burn.total;
    format!(
        "{verb}\u{2026} {}%{}{stop}",
        percent.min(100),
        rate_words(burn.done, burn.total, burn.elapsed_ms)
    )
}

/// " \u{b7} 6.2 MB/s \u{b7} 2 min left": the speed since the phase began and the time the rest
/// takes at that speed. Nothing for the first two seconds, when the numbers jump about.
fn rate_words(done: u64, total: u64, elapsed_ms: u64) -> String {
    if elapsed_ms < 2000 || done == 0 {
        return String::new();
    }
    let per_second = done.saturating_mul(1000) / elapsed_ms.max(1);
    if per_second == 0 {
        return String::new();
    }
    let speed = per_second as f64 / 1_000_000.0;
    let left = total.saturating_sub(done) / per_second;
    let left = match left {
        0..=59 => format!("{left} s left"),
        60..=3599 => format!("{} min left", left.div_ceil(60)),
        _ => format!("{} h {} min left", left / 3600, (left % 3600).div_ceil(60)),
    };
    format!(" \u{b7} {speed:.1} MB/s \u{b7} {left}")
}

/// The text of one choice's button: its state is in the words, so it reads without colour.
fn option_label(option: DiscOption, on: bool) -> &'static str {
    match (option, on) {
        (DiscOption::FinishDisc, true) => "Finish disc: on",
        (DiscOption::FinishDisc, false) => "Finish disc: off",
        (DiscOption::Verify, true) => "Verify: on",
        (DiscOption::Verify, false) => "Verify: off",
        (DiscOption::Eject, true) => "Eject when done: on",
        (DiscOption::Eject, false) => "Eject when done: off",
        (DiscOption::SkipChanged, true) => "Leave changed out: on",
        (DiscOption::SkipChanged, false) => "Leave changed out: off",
    }
}

/// What a choice does, for its tooltip.
fn option_tip(option: DiscOption) -> &'static str {
    match option {
        DiscOption::FinishDisc => {
            "Close the disc for good after this burn: nothing can be added to it afterwards."
        }
        DiscOption::Verify => "Read every file back from the disc and compare it with its source.",
        DiscOption::Eject => "Open the tray when the burn is done.",
        DiscOption::SkipChanged => {
            "Some files changed on this computer after you added them. Turn this on to burn \
             without them; off, Burn takes them as they are now."
        }
    }
}

impl PendingBar {
    /// The bar while a burn runs: what it is doing, how far it is, and Cancel.
    fn render_burn(
        &self,
        row: Stateful<gpui::Div>,
        source: SourceId,
        burn: BurnView,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let ratio = if burn.total == 0 {
            0.0
        } else {
            (burn.done as f32 / burn.total as f32).clamp(0.0, 1.0)
        };
        let cancel = outline_button("burn-cancel", "Cancel", &self.cancel, &colors)
            .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                this.sources
                    .update(cx, |sources, cx| sources.cancel_burn(source, cx));
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sources
                    .update(cx, |sources, cx| sources.cancel_burn(source, cx));
            }));
        row.child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(burn_words(&burn))),
        )
        .child(
            div()
                .relative()
                .overflow_hidden()
                .flex_none()
                .w(px(160.))
                .h(px(3.))
                .rounded(radius::mark())
                .bg(colors.line)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(relative(ratio))
                        .rounded(radius::mark())
                        .bg(colors.ink3),
                ),
        )
        .child(cancel)
    }
}

impl PendingBar {
    /// The three choices before Burn as buttons whose words say their state.
    fn option_buttons(
        &self,
        source: SourceId,
        options: DiscOptions,
        colors: &crate::theme::Colors,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut group = div().flex_none().flex().flex_row().gap(space::S8);
        let skip = (options.changed > 0).then_some((
            "burn-option-skip",
            DiscOption::SkipChanged,
            options.skip_changed,
            &self.skip,
        ));
        for (id, option, on, focus) in skip.into_iter().chain([
            (
                "burn-option-finish",
                DiscOption::FinishDisc,
                options.finish_disc,
                &self.finish,
            ),
            (
                "burn-option-verify",
                DiscOption::Verify,
                options.verify,
                &self.verify,
            ),
            (
                "burn-option-eject",
                DiscOption::Eject,
                options.eject,
                &self.eject,
            ),
        ]) {
            let tip = SharedString::new_static(option_tip(option));
            let flip = move |this: &mut Self, cx: &mut Context<Self>| {
                this.sources.update(cx, |sources, cx| {
                    sources.set_disc_option(source, option, !on, cx)
                });
            };
            let button = outline_button(id, option_label(option, on), focus, colors)
                .tooltip(move |_, cx| tooltip(tip.clone(), cx))
                .on_action(cx.listener(move |this, _: &controls::Press, _, cx| flip(this, cx)))
                .on_click(cx.listener(move |this, _, _, cx| flip(this, cx)));
            group = group.child(if on {
                button.text_color(colors.ink)
            } else {
                button.text_color(colors.ink2)
            });
        }
        group
    }
}

fn changes_text(count: usize) -> String {
    format!("{count} change{}", if count == 1 { "" } else { "s" })
}

impl Render for PendingBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((source, state)) = self.state(cx) else {
            return div().into_any_element();
        };
        let colors = Theme::get(cx).colors;
        let reduced = motion::reduced(cx);

        let frame = self
            .entrance
            .and_then(|entrance| entrance.at(Instant::now()));
        if frame.is_some() {
            window.request_animation_frame();
        }
        let (offset, opacity) = frame.unwrap_or((0.0, 1.0));
        let row = div()
            .id("pending-bar")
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
            .text_color(colors.ink)
            .whitespace_nowrap();

        if let Some(Some(burn)) = state.disc.filter(|_| state.applying) {
            return self.render_burn(row, source, burn, cx).into_any_element();
        }
        if state.applying {
            // The build runs on the background executor; the bar shows that it is working.
            let band = div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(metrics::BUSY_BAR_BAND))
                .rounded(radius::mark())
                .bg(colors.ink3);
            let band = if reduced {
                band.left(relative((1.0 - metrics::BUSY_BAR_BAND) / 2.0))
                    .into_any_element()
            } else {
                band.with_animation(
                    "pending-bar-busy",
                    Animation::new(motion::BUSY_PASS).repeat(),
                    |band, t| {
                        let travel = 1.0 + metrics::BUSY_BAR_BAND;
                        band.left(relative(-metrics::BUSY_BAR_BAND + t * travel))
                    },
                )
                .into_any_element()
            };
            return row
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("Applying {}\u{2026}", changes_text(state.count))),
                )
                .child(
                    div()
                        .relative()
                        .overflow_hidden()
                        .flex_none()
                        .w(px(120.))
                        .h(px(3.))
                        .rounded(radius::mark())
                        .bg(colors.line)
                        .child(band),
                )
                .into_any_element();
        }

        let sources = self.sources.read(cx);
        match self.asking {
            Some(Ask::Apply(id)) => {
                let (title, detail) = sources.apply_question(id).unwrap_or_default();
                let full = SharedString::from(format!("{title} {detail}"));
                let cancel = outline_button("pending-cancel", "Cancel", &self.cancel, &colors)
                    .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                        this.cancel_ask(window, cx);
                    }))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_ask(window, cx)));
                let confirm =
                    primary_frame("pending-confirm", action(&state), &self.confirm, &colors)
                        .cursor_pointer()
                        .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                            this.confirm_ask(window, cx);
                        }))
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_ask(window, cx)));
                row.key_context(COPY_STRIP)
                    .on_action(cx.listener(|this, _: &actions::CancelAsk, window, cx| {
                        this.cancel_ask(window, cx);
                    }))
                    .child(
                        div()
                            .id("pending-question")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .tooltip(move |_, cx| tooltip(full.clone(), cx))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .whitespace_normal()
                                    .text_color(colors.ink2)
                                    .child(SharedString::from(detail)),
                            ),
                    )
                    .child(cancel)
                    .child(confirm)
                    .into_any_element()
            }
            Some(Ask::Discard(_)) => {
                let cancel = outline_button("pending-cancel", "Cancel", &self.cancel, &colors)
                    .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                        this.cancel_ask(window, cx);
                    }))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_ask(window, cx)));
                let confirm =
                    outline_button("pending-confirm-discard", "Discard", &self.confirm, &colors)
                        .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                            this.confirm_ask(window, cx);
                        }))
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_ask(window, cx)));
                row.key_context(COPY_STRIP)
                    .on_action(cx.listener(|this, _: &actions::CancelAsk, window, cx| {
                        this.cancel_ask(window, cx);
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(format!(
                        "Discard {}? The image on disk stays as it is.",
                        changes_text(state.count)
                    )))
                    .child(cancel)
                    .child(confirm)
                    .into_any_element()
            }
            None => {
                let label = sources.write_label(source).unwrap_or_default();
                let words = SharedString::from(format!(
                    "{} not {} {label} yet",
                    changes_text(state.count),
                    if state.disc.is_some() {
                        "burned to"
                    } else {
                        "applied to"
                    }
                ));
                let full = words.clone();
                let discard = outline_button("pending-discard", "Discard", &self.discard, &colors)
                    .on_action(cx.listener(move |this, _: &controls::Press, window, cx| {
                        this.start_ask(Ask::Discard(source), window, cx);
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_ask(Ask::Discard(source), window, cx);
                    }));
                let options = state
                    .options
                    .map(|options| self.option_buttons(source, options, &colors, cx));
                let apply = primary_frame("pending-apply", action(&state), &self.apply, &colors)
                    .cursor_pointer()
                    .on_action(cx.listener(move |this, _: &controls::Press, window, cx| {
                        this.start_ask(Ask::Apply(source), window, cx);
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_ask(Ask::Apply(source), window, cx);
                    }));
                row.child(
                    div()
                        .id("pending-words")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tooltip(move |_, cx| tooltip(full.clone(), cx))
                        .child(words),
                )
                .children(options)
                .child(discard)
                .child(apply)
                .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_and_time_left_wait_two_seconds_and_say_what_they_are() {
        assert_eq!(rate_words(5_000_000, 100_000_000, 1999), "");
        assert_eq!(rate_words(0, 100_000_000, 9000), "");
        // 10 MB in 2 s is 5 MB/s: 90 MB left is 18 s.
        assert_eq!(
            rate_words(10_000_000, 100_000_000, 2000),
            " \u{b7} 5.0 MB/s \u{b7} 18 s left"
        );
        // 0.5 MB/s with 3 999 MB left is 7 998 s: 2 h 14 min.
        assert_eq!(
            rate_words(1_000_000, 4_000_000_000, 2000),
            " \u{b7} 0.5 MB/s \u{b7} 2 h 14 min left"
        );
    }

    #[test]
    fn a_choice_says_its_state_in_words() {
        assert_eq!(option_label(DiscOption::Verify, false), "Verify: off");
        assert_eq!(
            option_label(DiscOption::FinishDisc, true),
            "Finish disc: on"
        );
        assert!(option_tip(DiscOption::FinishDisc).contains("for good"));
    }
}
