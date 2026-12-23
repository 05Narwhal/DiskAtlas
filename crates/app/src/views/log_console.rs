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

//! The log console: the lines the app logged recently, with level chips, a find field, Copy,
//! "Open log folder" and a follow-the-tail toggle (`x1-explorer-parity.md` 2.1).
//!
//! The lines come from the in-memory ring of [`crate::logging`]. A 250 ms timer on the background
//! executor looks at the ring's push counter and copies the lines out only when it changed, so
//! the ring's lock is held for the copy and no longer. The list is virtualised. New lines do not
//! animate (`x1` 9): the console must not slow the app that fills it.

use std::time::Duration;

use gpui::{
    AnimationElement, AnimationExt, AnyElement, AnyWindowHandle, App, ClickEvent, ClipboardItem,
    Context, Div, FocusHandle, Focusable, FontWeight, Global, HighlightStyle, Hsla, IntoElement,
    KeyDownEvent, ListAlignment, ListState, Render, SharedString, Stateful, StyledText, Task,
    WeakEntity, Window, div, hsla, list, prelude::*, px, size, transparent_black,
};
use tracing::Level;

use crate::logging::{self, LogLine};
use crate::theme::{
    Colors, Theme, fonts, motion,
    scale::{radius, size as sizes, space, text},
};
use crate::views::aux_window::{self, AuxOptions};

const BOUNDS_KEY: &str = "window.log_console";
const WINDOW_SIZE: (f32, f32) = (900., 560.);
const MIN_SIZE: (f32, f32) = (480., 280.);
/// How often the ring is looked at.
const POLL: Duration = Duration::from_millis(250);
/// Longest find text, in bytes.
const MAX_QUERY_BYTES: usize = 200;

/// Which levels are shown. Debug covers Trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Levels {
    error: bool,
    warn: bool,
    info: bool,
    debug: bool,
}

impl Levels {
    const ALL: Levels = Levels {
        error: true,
        warn: true,
        info: true,
        debug: true,
    };

    fn allows(self, level: Level) -> bool {
        if level == Level::ERROR {
            self.error
        } else if level == Level::WARN {
            self.warn
        } else if level == Level::INFO {
            self.info
        } else {
            self.debug
        }
    }
}

/// The indices of the lines that pass the level set and contain `query`, ignoring case. An empty
/// query passes every line of an allowed level.
fn filter_indices(lines: &[LogLine], levels: Levels, query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            levels.allows(line.level)
                && (query.is_empty() || line.text.to_lowercase().contains(&query))
        })
        .map(|(index, _)| index)
        .collect()
}

/// One log line cut into the parts the window colours differently.
#[derive(Debug, PartialEq, Eq)]
struct Split<'a> {
    /// The leading timestamp, if the line starts with one.
    time: &'a str,
    /// The level word, target and `file:line`, up to the message.
    meta: String,
    message: &'a str,
}

/// The crate-relative form of a `file:line:` token: what follows `crates/`, with `\` as `/`.
fn shorten_location(token: &str) -> String {
    let unified = token.replace('\\', "/");
    match unified.find("crates/") {
        Some(at) => unified[at + "crates/".len()..].to_owned(),
        None => unified,
    }
}

/// Cuts `text` into timestamp, meta and message. It never fails: a line that does not look like
/// the usual format is all message. At most two `token:` words after the level are meta, so a
/// message that itself contains a colon is not eaten.
fn split_line(text: &str) -> Split<'_> {
    let mut rest = text.trim_start();
    let mut time = "";
    if let Some(end) = rest.find(char::is_whitespace) {
        let first = &rest[..end];
        let looks_like_time = first.len() >= 10
            && first.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && first.contains('-')
            && first.contains(':');
        if looks_like_time {
            time = first;
            rest = rest[end..].trim_start();
        }
    }
    let mut meta = String::new();
    let mut taken = 0usize;
    let mut level_seen = false;
    while let Some(end) = rest.find(char::is_whitespace) {
        let token = &rest[..end];
        let is_level =
            !level_seen && matches!(token, "ERROR" | "WARN" | "INFO" | "DEBUG" | "TRACE");
        if !is_level && !(token.ends_with(':') && token.len() > 1 && taken < 2) {
            break;
        }
        if !meta.is_empty() {
            meta.push(' ');
        }
        if is_level {
            level_seen = true;
            meta.push_str(token);
        } else {
            taken += 1;
            meta.push_str(&shorten_location(token));
        }
        rest = rest[end..].trim_start();
    }
    Split {
        time,
        meta,
        message: rest,
    }
}

/// The open console, so a second request brings it forward.
#[derive(Default)]
struct ConsoleSlot {
    handle: Option<AnyWindowHandle>,
}

impl Global for ConsoleSlot {}

/// Opens the log console, or brings the open one to the front.
pub fn open(cx: &mut App) {
    let live = cx
        .try_global::<ConsoleSlot>()
        .and_then(|slot| slot.handle)
        .filter(|handle| cx.windows().contains(handle));
    if let Some(handle) = live {
        handle
            .update(cx, |_, window, _| crate::platform::raise(window))
            .ok();
        return;
    }
    let options = AuxOptions {
        bounds_key: BOUNDS_KEY,
        title: "Log".into(),
        size: size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)),
        min_size: size(px(MIN_SIZE.0), px(MIN_SIZE.1)),
        cascade: false,
        minimizable: true,
        pin_setting: None,
        full_screen: false,
    };
    match aux_window::open(options, cx, |_, cx| cx.new(LogConsole::new)) {
        Ok(handle) => cx.default_global::<ConsoleSlot>().handle = Some(handle),
        Err(error) => tracing::error!(%error, "could not open the log window"),
    }
}

/// Debug builds: `DISK_ATLAS_OPEN_LOG` (any value) opens the console at start, for screenshots.
pub fn open_from_env(cx: &mut App) {
    if cfg!(debug_assertions) && std::env::var_os("DISK_ATLAS_OPEN_LOG").is_some() {
        open(cx);
    }
}

/// The body of the log window.
pub struct LogConsole {
    focus: FocusHandle,
    find_focus: FocusHandle,
    lines: Vec<LogLine>,
    /// Indices into `lines` that pass the filter.
    shown: Vec<usize>,
    levels: Levels,
    query: String,
    follow: bool,
    /// Long lines wrap (the default); off, each line is one clipped row.
    wrap: bool,
    /// The line (an index into `lines`) the user clicked.
    selected: Option<usize>,
    seen: u64,
    list: ListState,
    _poll: Task<()>,
}

impl LogConsole {
    fn new(cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        let mut console = Self {
            focus: cx.focus_handle(),
            find_focus: cx.focus_handle().tab_stop(true),
            lines: Vec::new(),
            shown: Vec::new(),
            levels: Levels::ALL,
            query: String::new(),
            follow: true,
            wrap: true,
            selected: None,
            seen: 0,
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            _poll: poll,
        };
        console.refresh(cx);
        console
    }

    /// Copies the ring when it has grown.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        // Under the lock: clone only the lines pushed since the last look.
        let (pushed, held, fresh) = {
            let ring = logging::ring();
            let held = ring.lines().len();
            if ring.pushed() == self.seen {
                return;
            }
            let new = usize::try_from(ring.pushed().saturating_sub(self.seen))
                .unwrap_or(usize::MAX)
                .min(held);
            let fresh: Vec<LogLine> = ring.lines().iter().skip(held - new).cloned().collect();
            (ring.pushed(), held, fresh)
        };
        self.seen = pushed;
        self.lines.extend(fresh);
        if self.lines.len() > held {
            let gone = self.lines.len() - held;
            self.lines.drain(..gone);
            self.selected = self.selected.and_then(|at| at.checked_sub(gone));
        }
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let before = self.list.logical_scroll_top();
        self.shown = filter_indices(&self.lines, self.levels, &self.query);
        // Row heights are measured, so a changed set re-measures; the place the user was reading
        // is kept unless the console follows the tail.
        self.list.reset(self.shown.len());
        if self.follow && !self.shown.is_empty() {
            self.list.scroll_to_reveal_item(self.shown.len() - 1);
        } else {
            self.list.scroll_to(before);
        }
        cx.notify();
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.refilter(cx);
    }

    /// Copies the clicked line, when there is one.
    fn copy_selected(&self, cx: &mut Context<Self>) -> bool {
        let Some(line) = self.selected.and_then(|at| self.lines.get(at)) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(line.text.clone()));
        true
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let text = self
            .shown
            .iter()
            .filter_map(|&index| self.lines.get(index))
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if keystroke.key == "backspace" {
            let mut query = self.query.clone();
            query.pop();
            self.set_query(query, cx);
        } else if modifiers.secondary() && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.append(&pasted, cx);
            }
        } else if !modifiers.control
            && !modifiers.platform
            && let Some(typed) = keystroke.key_char.as_deref()
        {
            self.append(typed, cx);
        }
    }

    fn append(&mut self, typed: &str, cx: &mut Context<Self>) {
        let mut query = self.query.clone();
        for ch in typed.chars().filter(|ch| !ch.is_control()) {
            if query.len() + ch.len_utf8() > MAX_QUERY_BYTES {
                break;
            }
            query.push(ch);
        }
        self.set_query(query, cx);
    }

    /// The row at `row` of the filtered list: dim time and place, the message in the level's
    /// colour. A click selects it (Ctrl+C copies it).
    fn render_row(&mut self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::get(cx).colors;
        let Some(&at) = self.shown.get(row) else {
            return div().into_any_element();
        };
        let Some(line) = self.lines.get(at) else {
            return div().into_any_element();
        };
        let parts = split_line(&line.text);
        let mut shown = String::new();
        let mut highlights = Vec::new();
        let dim = HighlightStyle {
            color: Some(colors.ink3),
            ..HighlightStyle::default()
        };
        for dimmed in [parts.time, parts.meta.as_str()] {
            if !dimmed.is_empty() {
                let start = shown.len();
                shown.push_str(dimmed);
                highlights.push((start..shown.len(), dim));
                shown.push(' ');
            }
        }
        shown.push_str(parts.message);
        let selected = self.selected == Some(at);
        div()
            .id(("log-line", row))
            .w_full()
            .px(space::S12)
            .py(px(1.))
            .font(fonts::mono_font())
            .text_size(text::SMALL.size)
            .text_color(level_colour(line.level, colors))
            .when(line.level == Level::ERROR, |row| {
                row.font_weight(FontWeight::BOLD)
            })
            .when(selected, |row| row.bg(colors.hover))
            .when(!self.wrap, |row| row.whitespace_nowrap().overflow_hidden())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected = Some(at);
                cx.notify();
            }))
            .child(StyledText::new(SharedString::from(shown)).with_highlights(highlights))
            .into_any_element()
    }

    /// A toggle or action button; `on` draws it filled, and a change of `on` cross-fades the
    /// fill and the text.
    fn chip(
        id: &'static str,
        label: &'static str,
        on: Option<bool>,
        enabled: bool,
        colors: Colors,
        reduced: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnimationElement<Stateful<Div>> {
        let look = |on: bool, enabled: bool| {
            if on {
                (colors.ink, colors.sheet)
            } else {
                (colors.field, if enabled { colors.ink } else { colors.ink3 })
            }
        };
        // A toggle fades when `on` changes; an action button when it is enabled or disabled.
        let (from, to, state) = match on {
            Some(on) => (look(!on, enabled), look(on, enabled), on),
            None => (look(false, !enabled), look(false, enabled), enabled),
        };
        let animation = motion::timing_for(motion::QUICK, reduced).animation();
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(sizes::CONTROL_SEGMENT)
            .px(space::S12)
            .rounded(radius::field())
            .text_size(text::BODY.size)
            .whitespace_nowrap()
            .when(enabled, |chip| {
                chip.cursor_pointer()
                    .tab_stop(true)
                    .focus(move |style| {
                        crate::theme::keyboard_only(style, |style| {
                            style.border_1().border_color(colors.ink)
                        })
                    })
                    .hover(|style| style.opacity(0.85))
                    .on_click(on_click)
            })
            .child(label)
            .with_animation((id, usize::from(state)), animation, move |chip, t| {
                chip.bg(mix(from.0, to.0, t))
                    .text_color(mix(from.1, to.1, t))
            })
    }
}

/// `a` to `b` by `t`, component by component (the theme's colours are near-greys, so no hue wrap).
pub(crate) fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    hsla(
        motion::lerp(a.h, b.h, t),
        motion::lerp(a.s, b.s, t),
        motion::lerp(a.l, b.l, t),
        motion::lerp(a.a, b.a, t),
    )
}

/// Colour per level, from the theme's tokens. The accent is not used (it means the selection);
/// errors are told apart by weight instead.
fn level_colour(level: Level, colors: Colors) -> Hsla {
    if level == Level::ERROR {
        colors.log_error
    } else if level == Level::WARN {
        colors.log_warn
    } else if level == Level::INFO {
        colors.log_info
    } else if level == Level::DEBUG {
        colors.log_debug
    } else {
        colors.log_trace
    }
}

impl Focusable for LogConsole {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LogConsole {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let levels = self.levels;
        let has_folder = logging::log_dir().is_some();
        let find_focused = self.find_focus.is_focused(window);
        let reduced = motion::reduced(cx);

        let level_chip = |id, label, on, flip: fn(&mut Levels)| {
            Self::chip(
                id,
                label,
                Some(on),
                true,
                colors,
                reduced,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    flip(&mut this.levels);
                    this.refilter(cx);
                }),
            )
        };
        let find = div()
            .id("log-find")
            .track_focus(&self.find_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.find_key(event, cx)))
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(sizes::CONTROL_SEGMENT)
            .px(space::S8)
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(transparent_black())
            .text_size(text::BODY.size)
            .overflow_hidden()
            .child(if self.query.is_empty() {
                div().text_color(colors.ink3).child("Find")
            } else {
                div()
                    .text_color(colors.ink)
                    .whitespace_nowrap()
                    .child(self.query.clone())
            })
            .with_animation(
                ("log-find-border", usize::from(find_focused)),
                motion::timing_for(motion::QUICK, reduced).animation(),
                move |field, t| {
                    let to = colors.ink;
                    let clear = hsla(colors.ink.h, colors.ink.s, colors.ink.l, 0.);
                    field.border_color(if find_focused {
                        mix(clear, to, t)
                    } else {
                        mix(to, clear, t)
                    })
                },
            );

        let toolbar = div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .p(space::S12)
            .bg(colors.chrome)
            .child(level_chip("log-error", "Error", levels.error, |l| {
                l.error = !l.error
            }))
            .child(level_chip("log-warn", "Warning", levels.warn, |l| {
                l.warn = !l.warn
            }))
            .child(level_chip("log-info", "Info", levels.info, |l| {
                l.info = !l.info
            }))
            .child(level_chip("log-debug", "Debug", levels.debug, |l| {
                l.debug = !l.debug
            }))
            .child(find)
            .child(Self::chip(
                "log-wrap",
                "Wrap",
                Some(self.wrap),
                true,
                colors,
                reduced,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.wrap = !this.wrap;
                    this.refilter(cx);
                }),
            ))
            .child(Self::chip(
                "log-follow",
                "Follow",
                Some(self.follow),
                true,
                colors,
                reduced,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.follow = !this.follow;
                    this.refilter(cx);
                }),
            ))
            .child(Self::chip(
                "log-copy",
                "Copy",
                None,
                !self.shown.is_empty(),
                colors,
                reduced,
                cx.listener(|this, _: &ClickEvent, _, cx| this.copy(cx)),
            ))
            .child(Self::chip(
                "log-folder",
                "Open log folder",
                None,
                has_folder,
                colors,
                reduced,
                cx.listener(|_, _: &ClickEvent, _, cx| {
                    if let Some(dir) = logging::log_dir() {
                        cx.open_with_system(&dir);
                    }
                }),
            ));

        let body = if self.shown.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(text::BODY.size)
                .text_color(colors.ink2)
                .child(if self.lines.is_empty() {
                    "Nothing has been logged yet."
                } else {
                    "No line matches the filters."
                })
                .into_any_element()
        } else {
            let console = cx.entity();
            list(self.list.clone(), move |row, _, cx| {
                console.update(cx, |this, cx| this.render_row(row, cx))
            })
            .flex_1()
            .into_any_element()
        };

        div()
            .id("log-console")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.secondary()
                    && key.key == "c"
                    && !this.find_focus.is_focused(window)
                {
                    this.copy_selected(cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.sheet)
            .text_color(colors.ink)
            .child(toolbar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(level: Level, text: &str) -> LogLine {
        LogLine {
            level,
            text: text.to_owned(),
        }
    }

    fn sample() -> Vec<LogLine> {
        vec![
            line(Level::ERROR, "Mount FAILED"),
            line(Level::INFO, "opened disk"),
            line(Level::DEBUG, "read block"),
            line(Level::TRACE, "tick"),
        ]
    }

    #[test]
    fn levels_filter_and_debug_covers_trace() {
        let lines = sample();
        let only_errors = Levels {
            error: true,
            warn: false,
            info: false,
            debug: false,
        };
        assert_eq!(filter_indices(&lines, only_errors, ""), vec![0]);
        let with_debug = Levels {
            debug: true,
            ..only_errors
        };
        assert_eq!(filter_indices(&lines, with_debug, ""), vec![0, 2, 3]);
    }

    #[test]
    fn a_line_splits_into_time_meta_and_message() {
        let parts = split_line(
            "2026-11-18T10:11:12.123456Z  INFO disk_atlas::x: crates/app/src/x.rs:12: opened: ok",
        );
        assert_eq!(parts.time, "2026-11-18T10:11:12.123456Z");
        assert_eq!(parts.meta, "INFO disk_atlas::x: app/src/x.rs:12:");
        assert_eq!(parts.message, "opened: ok");
    }

    #[test]
    fn odd_lines_are_all_message_and_never_panic() {
        for text in ["", " ", "plain words", "::: :", "é\u{0}ñ: x", "ERROR"] {
            let parts = split_line(text);
            assert!(parts.time.is_empty());
        }
        assert_eq!(split_line("plain words").message, "plain words");
        // A message that holds a colon is kept whole once two meta words are taken.
        let long = split_line("INFO a: b: c: d: e");
        assert_eq!(long.message, "c: d: e");
    }

    #[test]
    fn query_ignores_case() {
        let lines = sample();
        assert_eq!(filter_indices(&lines, Levels::ALL, "mount failed"), vec![0]);
        assert_eq!(filter_indices(&lines, Levels::ALL, "OPENED"), vec![1]);
        assert!(filter_indices(&lines, Levels::ALL, "absent").is_empty());
    }

    #[test]
    fn empty_query_keeps_every_allowed_line() {
        assert_eq!(filter_indices(&sample(), Levels::ALL, ""), vec![0, 1, 2, 3]);
    }
}
