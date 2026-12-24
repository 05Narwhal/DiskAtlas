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
//! - The conflict dialog (Y2 D3, item 24) uses two more extras: `options` draws the first
//!   buttons as large rows (step 1, "Replace or skip files"), and `chooser` draws the grid of
//!   step 2 ("Which files do you want to keep?"; rules in [`super::conflict_list`]). In the grid
//!   the arrows move a cursor, **Space** ticks, **Enter** continues, **Esc** cancels.
//! - Optional extras, given with [`with_extras`] just before the `prompt` call: facts (two
//!   lines such as the existing and the new file's size and date), a "Do this for all"
//!   checkbox (read the answer with [`checked`]) and a Details disclosure for an error's text.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;

use gpui::{
    AnimationExt, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, Global,
    ImageSource, InteractiveElement, IntoElement, KeyBinding, ObjectFit, ParentElement,
    PromptButton, PromptHandle, PromptLevel, PromptResponse, Render, RenderImage,
    RenderablePromptHandle, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    StyledImage as _, UniformListScrollHandle, Window, div, img, px, uniform_list,
};

use super::conflict_list::{Chooser, Move, Picks};

use crate::theme::{
    Appearance, Theme, fonts, motion,
    scale::{elevation, radius, size, space, text},
};

/// The key context of the modal.
const MODAL: &str = "Modal";

/// The long side, in pixels, of the chooser's thumbnails (twice the slot, for sharp screens).
const THUMB_EDGE: u32 = 64;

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
        /// Space: toggles the box under the cursor, else activates like Enter.
        Toggle,
        /// Arrow keys: move through the chooser's grid, else move the focus.
        Up,
        Down,
        Left,
        Right,
    ]
);

/// A line of the facts block: `label` in the quiet ink, `value` in the plain one.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub label: SharedString,
    pub value: SharedString,
}

impl Fact {
    #[allow(dead_code)] // the conflict dialog moved to the chooser; other callers may want facts
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// What a modal can show besides its message, detail and buttons.
#[derive(Clone, Default)]
pub struct Extras {
    /// Titles and details of the first buttons, drawn as large rows instead of buttons.
    pub options: Vec<(SharedString, SharedString)>,
    /// A list of clashing files to tick; the answer is left in the chooser's `result`.
    pub chooser: Option<Chooser>,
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
    /// The dialogs made so far and still alive, with their windows (the test pipe answers one).
    #[cfg(feature = "test-driver")]
    open: Vec<(gpui::WindowId, gpui::WeakEntity<Modal>)>,
}

impl Global for State {}

/// Makes this modal the renderer of every `Window::prompt`. Call once at startup.
pub fn install(cx: &mut App) {
    cx.set_global(State::default());
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(MODAL)),
        KeyBinding::new("enter", Activate, Some(MODAL)),
        KeyBinding::new("space", Toggle, Some(MODAL)),
        KeyBinding::new("tab", Next, Some(MODAL)),
        KeyBinding::new("right", Right, Some(MODAL)),
        KeyBinding::new("down", Down, Some(MODAL)),
        KeyBinding::new("shift-tab", Previous, Some(MODAL)),
        KeyBinding::new("left", Left, Some(MODAL)),
        KeyBinding::new("up", Up, Some(MODAL)),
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
    cx.try_global::<State>()
        .is_some_and(|state| state.last_checked)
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
    #[cfg(feature = "test-driver")]
    if cx.has_global::<State>() {
        let entry = (window.window_handle().window_id(), view.downgrade());
        let open = &mut cx.global_mut::<State>().open;
        open.retain(|(_, modal)| modal.upgrade().is_some());
        open.push(entry);
    }
    handle.with_view(view, window, cx)
}

/// What the keyboard can rest on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// The chooser's grid (and its header boxes).
    Grid,
    /// "Skip N files with the same date and size".
    Same,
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
    /// The chooser's ticks, cursor (row -1 is the header) and scroll.
    picks: Picks,
    cursor: (isize, usize),
    scroll: UniformListScrollHandle,
    visible: Range<usize>,
    /// The chooser's thumbnails by path (`None`: the shell has none), and those being made.
    thumbs: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    thumbs_asked: HashSet<PathBuf>,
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
        let picks = Picks::new(
            extras
                .chooser
                .as_ref()
                .map(|chooser| chooser.rows.iter().map(|row| row.same).collect())
                .unwrap_or_default(),
        );
        let in_grid = extras.chooser.is_some();
        Self {
            level,
            message: message.to_owned().into(),
            detail: detail
                .filter(|d| !d.is_empty())
                .map(|d| d.to_owned().into()),
            actions: actions.to_vec(),
            extras,
            focus: cx.focus_handle(),
            at: if in_grid {
                Stop::Grid
            } else {
                Stop::Button(first_focus(level, safe))
            },
            safe,
            ticked: false,
            more_open: false,
            picks,
            cursor: (0, 0),
            scroll: UniformListScrollHandle::new(),
            visible: 0..0,
            thumbs: HashMap::new(),
            thumbs_asked: HashSet::new(),
            leaving: None,
        }
    }

    fn stops(&self) -> Vec<Stop> {
        let mut stops = Vec::new();
        if self.extras.chooser.is_some() {
            stops.push(Stop::Grid);
            if self.picks.same_count() > 0 {
                stops.push(Stop::Same);
            }
        }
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

    /// Continue of the chooser: needs one box ticked; leaves the ticks for the caller.
    fn proceed(&mut self, cx: &mut Context<Self>) {
        if !self.picks.any() {
            return;
        }
        if let Some(chooser) = &self.extras.chooser
            && let Ok(mut slot) = chooser.result.lock()
        {
            *slot = self.picks.ticks().to_vec();
        }
        self.choose(0, cx);
    }

    /// Moves the grid's cursor, scrolling it into view.
    fn move_cursor(&mut self, key: Move, cx: &mut Context<Self>) {
        self.cursor = super::conflict_list::step(self.cursor, key, self.picks.len());
        if let Ok(row) = usize::try_from(self.cursor.0)
            && !self.visible.contains(&row)
        {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        cx.notify();
    }

    /// An arrow key: the grid's cursor when it has the focus, else the focus moves on (Up and
    /// Left back, Down and Right forward).
    fn arrow(&mut self, key: Move, cx: &mut Context<Self>) {
        if self.extras.chooser.is_some() && self.at == Stop::Grid {
            self.move_cursor(key, cx);
        } else {
            let forward = matches!(key, Move::Down | Move::Right);
            self.at = step(&self.stops(), self.at, forward);
            cx.notify();
        }
    }

    /// Ticks the box at `(row, column)`; the header row (`-1`) ticks its whole column.
    fn toggle_cell(&mut self, row: isize, column: usize, cx: &mut Context<Self>) {
        self.at = Stop::Grid;
        self.cursor = (row, column);
        match usize::try_from(row) {
            Ok(row) => self.picks.toggle(row, column),
            Err(_) => self.picks.toggle_column(column),
        }
        cx.notify();
    }

    fn activate(&mut self, at: Stop, cx: &mut Context<Self>) {
        match at {
            Stop::Grid => self.proceed(cx),
            Stop::Same => self.picks.toggle_same(),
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
        // Continue of the chooser waits for a decision.
        let waiting = self.extras.chooser.is_some() && ix == 0 && !self.picks.any();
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
            .when(waiting, |button| button.opacity(0.45))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if ix == 0 && this.extras.chooser.is_some() {
                    this.proceed(cx);
                } else {
                    this.activate(Stop::Button(ix), cx);
                }
            }))
            .into_any_element()
    }

    /// One of the large rows of step 1: a title and what it does.
    fn option_row(&self, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let colors = Theme::get(cx).colors;
        let (title, detail) = self.extras.options[ix].clone();
        let focused = self.at == Stop::Button(ix);
        div()
            .id(("modal-option", ix))
            .flex()
            .flex_col()
            .gap(space::S4)
            .px(space::S16)
            .py(space::S12)
            .rounded(radius::field())
            .border_1()
            .border_color(if focused { colors.ink } else { colors.line })
            .bg(colors.field)
            .cursor_pointer()
            .hover(|style| style.bg(colors.well))
            .child(
                div()
                    .text_size(text::BODY.size)
                    .font_weight(text::HEADING.weight)
                    .child(title),
            )
            .child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(detail),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.activate(Stop::Button(ix), cx)))
            .into_any_element()
    }

    /// A checkbox box for the chooser.
    fn tick(&self, on: bool, focused: bool, cx: &App) -> gpui::Div {
        let colors = Theme::get(cx).colors;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size::CHECKBOX)
            .rounded(radius::mark())
            .border_1()
            .border_color(if focused { colors.ink } else { colors.line })
            .bg(if on { colors.ink } else { colors.field })
            .text_color(colors.sheet)
            .text_size(text::SMALL.size)
            .child(if on { "\u{2713}" } else { "" })
    }

    /// Starts the shell's thumbnail of every file of the rows in `range` that has none yet. The
    /// UI thread reads no disk: a background task makes each and the grid is told when it is in.
    fn load_thumbs(&mut self, chooser: &Chooser, range: Range<usize>, cx: &mut Context<Self>) {
        let wanted: Vec<PathBuf> = range
            .filter_map(|row| chooser.rows.get(row))
            .flat_map(|row| [&row.incoming_path, &row.existing_path])
            .flatten()
            .filter(|path| !self.thumbs_asked.contains(*path))
            .cloned()
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.thumbs_asked.extend(wanted.iter().cloned());
        cx.spawn(async move |this, cx| {
            for path in wanted {
                let asked = path.clone();
                let image = cx
                    .background_spawn(async move {
                        crate::platform::shell::thumbnail(&asked, THUMB_EDGE)
                            .and_then(crate::state::thumbnails::render_image)
                            .map(|(image, _)| image)
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.thumbs.insert(path, image);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    /// The thumbnail slot of one side: the picture when it is in, else an empty tile (a folder
    /// has none).
    fn thumb(&self, path: &Option<PathBuf>, tile: gpui::Hsla) -> gpui::AnyElement {
        let slot = div()
            .flex_none()
            .size(size::CHOOSER_THUMB)
            .rounded(radius::mark())
            .overflow_hidden();
        match path.as_ref().and_then(|path| self.thumbs.get(path)) {
            Some(Some(image)) => slot
                .child(
                    img(ImageSource::Render(Arc::clone(image)))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
            _ => slot.bg(tile).into_any_element(),
        }
    }

    /// The visible rows of the chooser's list.
    fn clash_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        self.visible = range.clone();
        let colors = Theme::get(cx).colors;
        let Some(chooser) = self.extras.chooser.clone() else {
            return Vec::new();
        };
        self.load_thumbs(&chooser, range.clone(), cx);
        range
            .filter_map(|row| {
                let data = chooser.rows.get(row)?;
                let cell = |column: usize| {
                    let side = if column == 0 {
                        &data.incoming
                    } else {
                        &data.existing
                    };
                    let on = self.picks.get(row, column);
                    let here = self.at == Stop::Grid && self.cursor == (row as isize, column);
                    div()
                        .id(("clash-cell", row * 2 + column))
                        .flex()
                        .flex_none()
                        .w_1_2()
                        .min_w_0()
                        .items_center()
                        .gap(space::S12)
                        .px(space::S12)
                        .h_full()
                        .cursor_pointer()
                        .when(here, |cell| cell.bg(colors.well))
                        .child(self.tick(on, here, cx))
                        .child(self.thumb(
                            if column == 0 {
                                &data.incoming_path
                            } else {
                                &data.existing_path
                            },
                            colors.well,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(text::BODY.size)
                                        .child(data.name.clone()),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(text::SMALL.size)
                                        .text_color(colors.ink2)
                                        .child(format!("{}  \u{b7}  {}", side.size, side.date)),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_cell(row as isize, column, cx);
                        }))
                };
                Some(
                    div()
                        .id(("clash-row", row))
                        .flex()
                        .w_full()
                        .h(size::CHOOSER_ROW)
                        .child(cell(0))
                        .child(cell(1))
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// The grid of step 2: column headers with their boxes, the rows, the "same" shortcut.
    fn chooser_panel(&mut self, chooser: &Chooser, cx: &mut Context<Self>) -> gpui::Div {
        let colors = Theme::get(cx).colors;
        let rows = chooser.rows.len();
        let header = |column: usize, title: String| {
            let here = self.at == Stop::Grid && self.cursor == (-1, column);
            div()
                .id(("clash-head", column))
                .flex()
                .flex_none()
                .w_1_2()
                .min_w_0()
                .items_center()
                .gap(space::S12)
                .px(space::S12)
                .h(size::CONTROL)
                .cursor_pointer()
                .when(here, |cell| cell.bg(colors.well))
                .child(self.tick(self.picks.column_on(column), here, cx))
                .child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(text::BODY.size)
                        .font_weight(text::HEADING.weight)
                        .child(title),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_cell(-1, column, cx)))
        };
        let list = uniform_list("clash-list", rows, cx.processor(Self::clash_rows))
            .track_scroll(self.scroll.clone())
            .h(size::CHOOSER_ROW * rows.min(size::CHOOSER_ROWS) as f32);
        let mut panel = div()
            .flex()
            .flex_col()
            .rounded(radius::well())
            .bg(colors.well.opacity(0.5))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .border_b_1()
                    .border_color(colors.line)
                    .child(header(0, format!("Files from {}", chooser.source)))
                    .child(header(1, format!("Files already in {}", chooser.dest))),
            )
            .child(list);
        if self.picks.same_count() > 0 {
            let on = self.picks.same_skipped();
            let focused = self.at == Stop::Same;
            let count = self.picks.same_count();
            panel = panel.child(
                div()
                    .id("clash-same")
                    .flex()
                    .items_center()
                    .gap(space::S12)
                    .px(space::S12)
                    .h(size::CONTROL)
                    .border_t_1()
                    .border_color(colors.line)
                    .cursor_pointer()
                    .text_size(text::BODY.size)
                    .child(self.tick(on, focused, cx))
                    .child(format!(
                        "Skip {count} {} with the same date and size",
                        if count == 1 { "file" } else { "files" }
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.activate(Stop::Same, cx))),
            );
        }
        panel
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

        let rows = self.extras.options.len().min(self.actions.len());
        let options: Vec<_> = (0..rows).map(|ix| self.option_row(ix, cx)).collect();
        let buttons: Vec<_> = (rows..self.actions.len())
            .map(|ix| self.button(ix, cx))
            .collect();
        let chooser = self.extras.chooser.clone();
        let chooser_panel = chooser
            .as_ref()
            .map(|chooser| self.chooser_panel(chooser, cx));

        let mut panel = div()
            .id("modal-panel")
            .flex()
            .flex_col()
            .gap(space::S12)
            .w(if chooser.is_some() {
                size::MODAL_WIDE
            } else {
                size::MODAL
            })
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
        if let Some(grid) = chooser_panel {
            panel = panel.child(grid);
        }
        if !options.is_empty() {
            panel = panel.child(div().flex().flex_col().gap(space::S8).children(options));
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
                            .child(div().text_size(text::BODY.size).child(fact.value.clone()))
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
        let panel =
            panel.with_animation(("modal-in", pass), timing.animation(), move |panel, t| {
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
                // Enter: Continue from anywhere in the chooser.
                let at = if this.extras.chooser.is_some() && this.at == Stop::Same {
                    Stop::Grid
                } else {
                    this.at
                };
                this.activate(at, cx);
            }))
            .on_action(cx.listener(|this, _: &Toggle, _, cx| {
                if this.extras.chooser.is_some() && this.at == Stop::Grid {
                    let (row, column) = this.cursor;
                    this.toggle_cell(row, column, cx);
                } else {
                    let at = this.at;
                    this.activate(at, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.arrow(Move::Up, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.arrow(Move::Down, cx)))
            .on_action(cx.listener(|this, _: &Left, _, cx| this.arrow(Move::Left, cx)))
            .on_action(cx.listener(|this, _: &Right, _, cx| this.arrow(Move::Right, cx)))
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

// ---- the test pipe (`app/test_driver.rs`) --------------------------------------------------

/// The dialog `window` shows now, the newest one that has not been answered.
#[cfg(feature = "test-driver")]
fn test_open(cx: &App, window: gpui::WindowId) -> Option<gpui::Entity<Modal>> {
    cx.try_global::<State>()?
        .open
        .iter()
        .rev()
        .filter(|(at, _)| *at == window)
        .filter_map(|(_, modal)| modal.upgrade())
        .find(|modal| modal.read(cx).leaving.is_none())
}

/// What the dialog of `window` says, for the pipe's `state`.
#[cfg(feature = "test-driver")]
pub(crate) fn test_state(cx: &App, window: gpui::WindowId) -> Option<serde_json::Value> {
    let modal = test_open(cx, window)?;
    let modal = modal.read(cx);
    Some(serde_json::json!({
        "message": modal.message.as_ref(),
        "detail": modal.detail.as_ref().map(|detail| detail.as_ref()),
        "buttons": modal.actions.iter().map(|b| b.label().to_string()).collect::<Vec<_>>(),
        "chooser": modal.extras.chooser.is_some(),
    }))
}

/// The pipe's `answer`: presses the button that reads `button`. `tick` ticks the conflict
/// chooser's columns first (0 the files coming, 1 those already there).
#[cfg(feature = "test-driver")]
pub(crate) fn test_answer(
    cx: &mut App,
    window: gpui::WindowId,
    button: &str,
    tick: &[usize],
) -> Result<(), String> {
    let modal = test_open(cx, window).ok_or("no dialog is open in this window")?;
    modal.update(cx, |modal, cx| {
        let ix = modal
            .actions
            .iter()
            .position(|b| b.label().as_ref() == button)
            .ok_or_else(|| format!("no button called `{button}`"))?;
        if !tick.is_empty() {
            if modal.extras.chooser.is_none() {
                return Err("this dialog has nothing to tick".to_owned());
            }
            for &column in tick {
                if !modal.picks.column_on(column) {
                    modal.picks.toggle_column(column);
                }
            }
        }
        if ix == 0 && modal.extras.chooser.is_some() {
            if !modal.picks.any() {
                return Err("tick a column first".to_owned());
            }
            modal.proceed(cx);
        } else {
            modal.choose(ix, cx);
        }
        Ok(())
    })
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
        assert_eq!(
            safe_button(&labelled(&["Replace", "Keep both", "Skip", "Cancel"])),
            3
        );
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
