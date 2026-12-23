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

//! The Transfers window (`x9-transfers-write-polish.md` 2.2): one row per job of the shared
//! [`Transfers`] queue, stacked in the order the jobs were added.
//!
//! [`watch`] opens it when the queue asks for it and brings it forward when a job joins. Closing
//! it hides it: the jobs go on, and the footer's words ask for it again. It closes itself when no
//! row is left. Its height follows the rows up to [`metrics::TRANSFERS_MAX_ROWS`], then the list
//! scrolls.

use std::collections::HashMap;
use std::time::Instant;

use gpui::{
    AnyElement, AnyWindowHandle, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    Global, IntoElement, Pixels, Render, ScrollHandle, SharedString, Stateful, Subscription,
    Window, div, prelude::*, relative, size, svg,
};

use crate::assets::icon;
use crate::components::copy_ui;
use crate::components::sidebar::tooltip;
use crate::keymap::workspace::{FocusNext, FocusPrev};
use crate::keymap::{BUTTON, controls};
use crate::state::transfers::{JobId, Kind, Row, RowState, Transfers, TransfersEvent};
use crate::theme::{
    Colors, Icon, Theme, metrics, motion,
    scale::{radius, size as sizes, space, text},
};
use crate::views::aux_window::{self, AuxOptions};

const BOUNDS_KEY: &str = "window.transfers";
const TITLE: &str = "Transfers";

// ---- plain functions -----------------------------------------------------------------------

/// A button a row can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowButton {
    Pause,
    Resume,
    Cancel,
    Details,
    Dismiss,
}

/// Focus handles a row keeps: Pause and Resume are one button, so they share one.
const SLOTS: usize = 4;

impl RowButton {
    fn slot(self) -> usize {
        match self {
            Self::Pause | Self::Resume => 0,
            Self::Cancel => 1,
            Self::Details => 2,
            Self::Dismiss => 3,
        }
    }
}

/// The buttons of a row, left to right.
fn buttons_of(state: RowState, has_details: bool) -> &'static [RowButton] {
    use RowButton::{Cancel, Details, Dismiss, Pause, Resume};
    match state {
        RowState::Running => &[Pause, Cancel],
        RowState::Paused => &[Resume, Cancel],
        RowState::Waiting(_) => &[Cancel],
        RowState::Done | RowState::Stopped => &[],
        RowState::Problems | RowState::Failed if has_details => &[Details, Dismiss],
        RowState::Problems | RowState::Failed => &[Dismiss],
    }
}

/// The buttons of `row`: a Hop transfer cannot be paused (the other device is waiting on it).
fn buttons_for(row: &crate::state::transfers::Row) -> &'static [RowButton] {
    if matches!(row.kind, Kind::Send | Kind::Receive) && row.state == RowState::Running {
        return &[RowButton::Cancel];
    }
    buttons_of(row.state, row.details.is_some())
}

/// The height of the window's content (its title bar included) for `rows` rows, `expanded` of
/// them with their details open. Past the height of the most rows shown, the list scrolls.
fn window_height(rows: usize, expanded: usize) -> Pixels {
    let content = metrics::TRANSFERS_ROW_HEIGHT * rows.max(1) as f32
        + metrics::TRANSFERS_DETAILS_HEIGHT * expanded as f32;
    let most = metrics::TRANSFERS_ROW_HEIGHT * metrics::TRANSFERS_MAX_ROWS as f32;
    metrics::AUX_BAR_HEIGHT + content.min(most)
}

fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Copy => Icon::Copy,
        Kind::Move => Icon::MoveTo,
        Kind::Extract => Icon::FolderOpen,
        Kind::Compress => Icon::Compress,
        Kind::CopyIn => Icon::Phone,
        Kind::Permissions => Icon::Properties,
        Kind::Send | Kind::Receive => Icon::Share,
    }
}

// ---- opening -------------------------------------------------------------------------------

/// The window last opened, so a second request brings it forward.
#[derive(Default)]
struct Slot(Option<AnyWindowHandle>);

impl Global for Slot {}

fn open_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<Slot>()
        .and_then(|slot| slot.0)
        .filter(|handle| cx.windows().contains(handle))
}

/// Shows the window of `transfers` when the queue asks. Call once, where the entity is made.
pub fn watch(transfers: &Entity<Transfers>, cx: &mut App) {
    cx.subscribe(transfers, |transfers, event: &TransfersEvent, cx| {
        match event {
            TransfersEvent::Show => show(transfers, cx),
            TransfersEvent::Busy => {
                if crate::state::settings::Settings::get(cx).choice_of("transfers_view") == "window"
                {
                    show(transfers, cx);
                }
            }
            // To the front when it is open; a new job never opens it.
            TransfersEvent::Joined => {
                if let Some(handle) = open_window(cx) {
                    raise(handle, cx);
                }
            }
            TransfersEvent::Finished(_) => {}
        }
    })
    .detach();
}

fn raise(handle: AnyWindowHandle, cx: &mut App) {
    handle
        .update(cx, |_, window, _| crate::platform::raise(window))
        .ok();
}

/// Opens the window, or brings the open one to the front.
fn show(transfers: Entity<Transfers>, cx: &mut App) {
    if let Some(handle) = open_window(cx) {
        raise(handle, cx);
        return;
    }
    let rows = transfers.read(cx).rows().len();
    if rows == 0 {
        return;
    }
    let options = AuxOptions {
        bounds_key: BOUNDS_KEY,
        title: TITLE.into(),
        size: size(metrics::TRANSFERS_WIDTH, window_height(rows, 0)),
        min_size: size(metrics::TRANSFERS_MIN_WIDTH, window_height(1, 0)),
        cascade: false,
        minimizable: false,
        pin_setting: None,
        full_screen: false,
    };
    let opened = aux_window::open(options, cx, move |window, cx| {
        cx.new(|cx| TransfersWindow::new(transfers, window, cx))
    });
    match opened {
        Ok(handle) => cx.default_global::<Slot>().0 = Some(handle),
        Err(error) => tracing::error!(%error, "could not open the transfers window"),
    }
}

// ---- the view ------------------------------------------------------------------------------

/// The bar of a row on its way to a new value.
#[derive(Debug, Clone, Copy)]
struct Bar {
    from: f32,
    to: f32,
    tween: Option<motion::Tween>,
}

impl Bar {
    fn at(&self, now: Instant) -> f32 {
        self.tween
            .and_then(|tween| tween.at(now))
            .map_or(self.to, |t| motion::lerp(self.from, self.to, t))
    }

    /// Eases to `to`; with reduced motion it is there at once.
    fn set(&mut self, to: f32, now: Instant, reduced: bool) {
        if to == self.to {
            return;
        }
        self.from = self.at(now);
        self.to = to;
        self.tween = (!reduced).then(|| motion::Tween::new(now, motion::STANDARD));
    }
}

/// What the window keeps for a row beyond what the queue says.
struct RowView {
    /// The row growing and fading in.
    entering: Option<motion::Disclosure>,
    bar: Bar,
    /// A row about to be removed, fading out.
    fading: Option<motion::Tween>,
    /// The details are open (or on their way to be).
    expanded: bool,
    unfolding: Option<motion::Disclosure>,
    focus: [FocusHandle; SLOTS],
}

impl RowView {
    /// The details block takes room: it is open or still closing.
    fn details_shown(&self) -> bool {
        self.expanded || self.unfolding.is_some()
    }

    fn animating(&self, now: Instant) -> bool {
        self.entering.is_some()
            || self.unfolding.is_some()
            || self.bar.tween.is_some_and(|tween| tween.at(now).is_some())
            || self.fading.is_some_and(|tween| tween.at(now).is_some())
    }
}

/// The body of the Transfers window.
struct TransfersWindow {
    transfers: Entity<Transfers>,
    /// The queue's rows as of its last change.
    rows: Vec<Row>,
    views: HashMap<JobId, RowView>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The height last asked of the window.
    fitted: Option<Pixels>,
    _subscription: Subscription,
}

impl Focusable for TransfersWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TransfersWindow {
    fn new(transfers: Entity<Transfers>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe_in(&transfers, window, |this, _, window, cx| {
            this.sync(true, window, cx);
            if this.rows.is_empty() {
                aux_window::close_window(window, cx);
            }
            cx.notify();
        });
        let mut this = Self {
            transfers,
            rows: Vec::new(),
            views: HashMap::new(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            fitted: None,
            _subscription: subscription,
        };
        // The rows there at the start are drawn at rest.
        this.sync(false, window, cx);
        this
    }

    /// Reads the rows again and brings what is kept for them up to date. With `animate`, a row
    /// not seen before grows in.
    fn sync(&mut self, animate: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.rows = self.transfers.read(cx).rows();
        let (now, reduced) = (Instant::now(), motion::reduced(cx));
        for row in &self.rows {
            let value = row.fraction.unwrap_or(0.0);
            let view = self.views.entry(row.id).or_insert_with(|| RowView {
                entering: animate.then(|| motion::Disclosure::new(true, now, reduced)),
                bar: Bar {
                    from: value,
                    to: value,
                    tween: None,
                },
                fading: None,
                expanded: false,
                unfolding: None,
                focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            });
            view.bar.set(value, now, reduced);
            if row.leaving && view.fading.is_none() {
                let fade = motion::timing_for(motion::EMPHASIZED, reduced).exit();
                view.fading = Some(motion::Tween::new(now, fade));
            }
        }
        // A button that is no longer offered gives the keyboard back to the window.
        if let Some(focused) = window.focused(cx) {
            let gone = self.views.iter().any(|(id, view)| {
                view.focus
                    .iter()
                    .position(|handle| *handle == focused)
                    .is_some_and(|slot| {
                        !self.rows.iter().any(|row| {
                            row.id == *id
                                && buttons_for(row).iter().any(|button| button.slot() == slot)
                        })
                    })
            });
            if gone {
                window.focus(&self.focus);
            }
        }
        let rows = &self.rows;
        self.views
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
    }

    fn press(&mut self, id: JobId, button: RowButton, cx: &mut Context<Self>) {
        match button {
            RowButton::Pause => self.transfers.update(cx, |queue, cx| queue.pause(id, cx)),
            RowButton::Resume => self.transfers.update(cx, |queue, cx| queue.resume(id, cx)),
            RowButton::Cancel => self
                .transfers
                .update(cx, |queue, cx| queue.cancel_job(id, cx)),
            RowButton::Dismiss => self
                .transfers
                .update(cx, |queue, cx| queue.dismiss_row(id, cx)),
            RowButton::Details => self.toggle_details(id, cx),
        }
    }

    fn toggle_details(&mut self, id: JobId, cx: &mut Context<Self>) {
        let reduced = motion::reduced(cx);
        if let Some(view) = self.views.get_mut(&id) {
            view.expanded = !view.expanded;
            view.unfolding = Some(motion::Disclosure::new(
                view.expanded,
                Instant::now(),
                reduced,
            ));
            if view.expanded {
                self.reveal(id);
            }
            cx.notify();
        }
    }

    /// Scrolls the list so that the row of `id` is in view.
    fn reveal(&self, id: JobId) {
        if let Some(at) = self.rows.iter().position(|row| row.id == id) {
            self.scroll.scroll_to_item(at);
        }
    }

    /// Moves the keyboard to the next or the previous button and brings its row into view.
    fn step_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if forward {
            window.focus_next();
        } else {
            window.focus_prev();
        }
        if let Some(focused) = window.focused(cx)
            && let Some(id) = self
                .views
                .iter()
                .find_map(|(id, view)| view.focus.contains(&focused).then_some(*id))
        {
            self.reveal(id);
        }
        cx.notify();
    }

    /// Gives the window the height its rows ask for, when that changed.
    fn fit(&mut self, window: &mut Window) {
        if window.is_maximized() || self.rows.is_empty() {
            return;
        }
        let expanded = self
            .views
            .values()
            .filter(|view| view.details_shown())
            .count();
        let height = window_height(self.rows.len(), expanded);
        if self.fitted != Some(height) {
            self.fitted = Some(height);
            window.resize(size(window.viewport_size().width, height));
        }
    }

    fn button(
        &self,
        id: JobId,
        button: RowButton,
        view: &RowView,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ink = colors.ink;
        let (name, tip, glyph): (_, _, Option<&'static str>) = match button {
            RowButton::Pause => ("transfer-pause", "Pause", Some(icon::MEDIA_PAUSE)),
            RowButton::Resume => ("transfer-resume", "Resume", Some(icon::MEDIA_PLAY)),
            RowButton::Cancel => ("transfer-cancel", "Cancel", Some(Icon::CloseSmall.path())),
            RowButton::Dismiss => ("transfer-dismiss", "Dismiss", Some(Icon::CloseSmall.path())),
            RowButton::Details => ("transfer-details", "Details", None),
        };
        let element = div()
            .id((name, id.0))
            .key_context(BUTTON)
            .track_focus(&view.focus[button.slot()])
            .on_action(cx.listener(move |this, _: &controls::Press, _, cx| {
                this.press(id, button, cx);
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.press(id, button, cx)))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(sizes::BAR_BUTTON)
            .rounded(radius::row())
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(|style| style.bg(colors.hover))
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(ink))
            });
        match glyph {
            Some(path) => element
                .w(sizes::BAR_BUTTON)
                .tooltip(move |_, cx| tooltip(SharedString::new_static(tip), cx))
                .child(
                    svg()
                        .path(path)
                        .size(metrics::ICON_SMALL)
                        .text_color(colors.ink),
                ),
            None => {
                let chevron = if view.expanded {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                };
                element
                    .px(space::S8)
                    .gap(space::S4)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink)
                    .child(tip)
                    .child(
                        svg()
                            .path(chevron.path())
                            .size(metrics::ICON_CAPTION)
                            .text_color(colors.ink2),
                    )
            }
        }
    }

    fn row(
        &self,
        row: &Row,
        view: &RowView,
        now: Instant,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id;
        // Growing in: height and opacity together; with reduced motion the opacity alone.
        let (extent, entered) = view
            .entering
            .and_then(|entering| Some((entering.reduced, entering.at(now)?)))
            .map_or((1.0, 1.0), |(reduced, frame)| {
                if reduced {
                    (1.0, frame.opacity)
                } else {
                    (frame.extent, frame.extent)
                }
            });
        let left = view
            .fading
            .map_or(1.0, |fading| fading.at(now).map_or(0.0, |t| 1.0 - t));
        let (open, details_opacity) = view
            .unfolding
            .and_then(|unfolding| unfolding.at(now))
            .map_or((if view.expanded { 1.0 } else { 0.0 }, 1.0), |frame| {
                (frame.extent, frame.opacity)
            });
        let details = row.details.as_ref().filter(|_| view.details_shown());
        let details_height = match details {
            Some(_) => metrics::TRANSFERS_DETAILS_HEIGHT * open,
            None => Pixels::ZERO,
        };

        let ended_badly = matches!(row.state, RowState::Problems | RowState::Failed);
        let fill = match row.state {
            RowState::Paused | RowState::Stopped | RowState::Failed => colors.ink3,
            _ => colors.ink,
        };
        let title = SharedString::from(row.title.clone());
        let route = SharedString::from(row.route.clone());
        let status = SharedString::from(row.status.clone());
        let (route_tip, status_tip) = (route.clone(), status.clone());

        // Two lines: a running row's numbers and the words for what went wrong are both long.
        let status_line = div()
            .id(("transfer-status", id.0))
            .flex_1()
            .min_w_0()
            .line_clamp(2)
            .text_size(text::SMALL.size)
            .line_height(space::S16)
            .text_color(if ended_badly {
                colors.ink2
            } else {
                colors.ink3
            })
            .child(status)
            .when(ended_badly, |line| {
                line.tooltip(move |_, cx| tooltip(status_tip.clone(), cx))
            });

        let mut bottom = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .gap(space::S4)
            .child(status_line);
        for &button in buttons_for(row) {
            bottom = bottom.child(self.button(id, button, view, colors, cx));
        }
        if row.state == RowState::Done {
            bottom = bottom.child(
                svg()
                    .path(Icon::Check.path())
                    .flex_none()
                    .size(metrics::ICON)
                    .text_color(colors.ink),
            );
        }

        let main = div()
            .flex_none()
            .h(metrics::TRANSFERS_ROW_HEIGHT)
            .flex()
            .gap(space::S12)
            .px(space::S16)
            .py(space::S8)
            .child(
                div().flex_none().pt(space::S2).child(
                    svg()
                        .path(kind_icon(row.kind).path())
                        .size(metrics::ICON)
                        .text_color(colors.ink2),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BODY.size)
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id(("transfer-route", id.0))
                            .truncate()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .tooltip(move |_, cx| tooltip(route_tip.clone(), cx))
                            .child(route),
                    )
                    .child(
                        div()
                            .flex_none()
                            .mt(space::S8)
                            .mb(space::S4)
                            .w_full()
                            .h(metrics::TRANSFERS_BAR_HEIGHT)
                            .rounded(radius::mark())
                            .bg(colors.track)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(view.bar.at(now)))
                                    .rounded(radius::mark())
                                    .bg(fill),
                            ),
                    )
                    .child(bottom),
            );

        let mut frame = div()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .h((metrics::TRANSFERS_ROW_HEIGHT + details_height) * extent)
            .opacity(entered * left)
            .border_b_1()
            .border_color(colors.line)
            .child(main);
        if let Some(details) = details {
            let body = div()
                .id(("transfer-details-body", id.0))
                .size_full()
                .flex()
                .flex_col()
                .gap(space::S8)
                .px(space::S16)
                .py(space::S12)
                .overflow_y_scroll()
                .text_size(text::SMALL.size);
            frame = frame.child(
                div()
                    .flex_none()
                    .h(details_height)
                    .overflow_hidden()
                    .opacity(details_opacity)
                    .bg(colors.well)
                    .child(copy_ui::details_body(body, details.clone(), &colors)),
            );
        }
        frame.into_any_element()
    }
}

impl Render for TransfersWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        for view in self.views.values_mut() {
            if view.entering.is_some_and(|motion| motion.at(now).is_none()) {
                view.entering = None;
            }
            if view
                .unfolding
                .is_some_and(|motion| motion.at(now).is_none())
            {
                view.unfolding = None;
            }
        }
        // After a closing movement ended, so the window shrinks once the details are gone.
        self.fit(window);
        if self.views.values().any(|view| view.animating(now)) {
            window.request_animation_frame();
        }
        let colors = Theme::get(cx).colors;
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .filter_map(|row| {
                let view = self.views.get(&row.id)?;
                Some(self.row(row, view, now, colors, cx))
            })
            .collect();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.step_focus(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusPrev, window, cx| {
                this.step_focus(false, window, cx);
            }))
            .child(
                // A row per job the user started: too few to need a virtual list.
                div()
                    .id("transfers-list")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use disk_atlas_lib::archive::WriteFormat;
    use gpui::TestAppContext;

    use super::*;
    use crate::state::settings::Settings;
    use crate::state::transfers::{DRAIN_INTERVAL, Spec, Work};

    #[test]
    fn each_state_has_its_buttons() {
        use RowButton::{Cancel, Details, Dismiss, Pause, Resume};
        assert_eq!(buttons_of(RowState::Running, false), [Pause, Cancel]);
        assert_eq!(buttons_of(RowState::Paused, false), [Resume, Cancel]);
        assert_eq!(buttons_of(RowState::Waiting(1), false), [Cancel]);
        assert!(buttons_of(RowState::Done, false).is_empty());
        assert!(buttons_of(RowState::Stopped, false).is_empty());
        assert_eq!(buttons_of(RowState::Problems, true), [Details, Dismiss]);
        assert_eq!(buttons_of(RowState::Failed, false), [Dismiss]);
    }

    #[test]
    fn the_window_grows_with_its_rows_up_to_five() {
        let bar = metrics::AUX_BAR_HEIGHT;
        let row = metrics::TRANSFERS_ROW_HEIGHT;
        assert_eq!(window_height(1, 0), bar + row);
        assert_eq!(window_height(3, 0), bar + row * 3.0);
        assert_eq!(window_height(9, 0), bar + row * 5.0);
        assert_eq!(
            window_height(1, 1),
            bar + row + metrics::TRANSFERS_DETAILS_HEIGHT
        );
        assert_eq!(window_height(5, 1), bar + row * 5.0);
    }

    #[gpui::test]
    fn show_opens_one_window_which_closes_when_the_rows_are_gone(cx: &mut TestAppContext) {
        cx.update(|cx| {
            // Fonts may not load in a test; the palette is installed first.
            crate::theme::init(cx).ok();
            cx.set_global(Settings::defaults());
            crate::keymap::init(cx);
        });
        let transfers = cx.update(|cx| {
            let transfers = cx.new(|_| Transfers::new());
            watch(&transfers, cx);
            transfers
        });
        // Queued and never started: nothing on this computer is touched.
        let id = transfers.update(cx, |transfers, cx| {
            let id = transfers.push_spec(Spec {
                work: Work::Compress {
                    format: WriteFormat::Zip,
                    sources: vec![PathBuf::from("in/a.txt")],
                    level: 6,
                    password: None,
                    split: None,
                },
                dest: PathBuf::from("out/a.zip"),
                total_bytes: None,
                resource_forks: false,
                origin: None,
                place: None,
            });
            transfers.show_window(cx);
            id
        });
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        transfers.update(cx, |transfers, cx| transfers.show_window(cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        // Cancelled while waiting: its row stays for a moment, then goes, and the window with it.
        transfers.update(cx, |transfers, cx| transfers.cancel_job(id, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        for _ in 0..60 {
            cx.executor().advance_clock(DRAIN_INTERVAL);
            cx.run_until_parked();
        }
        assert!(cx.windows().is_empty());
    }
}
