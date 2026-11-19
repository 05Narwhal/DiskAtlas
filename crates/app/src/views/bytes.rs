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

//! The Bytes tab of Quick Look: the file's bytes as hex and text, 16 to a row, with a side column
//! that says what the selected bytes hold. Design: `m5-quicklook-copy.md` 4.1 and 4.2.
//!
//! The rules (which rows the list holds, which pages are in memory, what is selected, how a row
//! and a value are written) live in `state/bytes.rs` and are tested there. This file draws them
//! and runs the reads on the background executor: a page of 64 KiB at a time, asked for by the
//! row that needs it, answered under the generation it was asked in.
//!
//! The list is one 4 MiB window of the stream ([`ByteWindow`]); scrolling near an end moves the
//! window by half its size and the scroll offset by the same number of rows in the same update,
//! so the bytes under the eye do not move.
//!
//! Mouse: one handler on the grid turns a position into a byte (the list is uniform, so the row
//! follows from the scroll offset and the column from the character width of the mono face).
//! Keys: the grid has the `BytesGrid` context, deeper than the panel's, so its arrow keys move the
//! selection and not the file list's; the "Go to byte" field has `BytesGoTo` for the same reason.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use disk_atlas_lib::fs::{NodeId, Stream};
use disk_atlas_lib::io::block::BlockSource;
use gpui::{
    AnimationExt as _, AnyElement, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Render, ScrollStrategy, SharedString, Subscription, Task, TextRun, UniformListScrollHandle,
    Window, div, point, prelude::*, px, relative, transparent_black, uniform_list,
};

use crate::components::copy_ui::measure;
use crate::keymap::{BYTES_FIND, BYTES_GO_TO, BYTES_GRID, bytes as actions};
use crate::preview::structure::{Structure, describe};
use crate::state::byte_tools::{self, CopyAs, INSPECT_MAX};
use crate::state::byte_view::{self, ByteClass, FindMode, GROUPS, PerRow, ScanError};
use crate::state::bytes::{
    self, ByteWindow, GO_TO_MAX_CHARS, Item, MAX_ROW, Mark, Page, PageCache, Selection, Shift,
    Step, TextColumn,
};
use crate::state::quick_look::{LoadState, QuickLook};
use crate::theme::{
    Colors, Theme, fonts, metrics, motion,
    scale::{radius, space, text},
};

/// Bytes of the stream's start the structure explanations read.
const HEAD_BYTES: usize = 4096;

/// Characters between the offset and the hex column, between the hex and the text column.
const GAP_CHARS: usize = 2;

/// Narrowest the grid is assumed to be before the character width is measured.
const FALLBACK_CHAR_WIDTH: Pixels = px(7.8);

/// What the opened stream was opened for: the load of the panel it belongs to, the file and the
/// fork. A change of any of them is another stream.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    generation: u64,
    node: NodeId,
    stream: Stream,
}

/// The stream, once opened, and everything the view holds about it.
struct Data {
    source: Arc<dyn BlockSource>,
    len: u64,
    /// Which opening this is, so a page read for a stream that is gone is not taken for this one's.
    serial: u64,
    window: ByteWindow,
    pages: PageCache,
    selection: Option<Selection>,
    /// Header structures found at the start of the stream.
    structures: Vec<Structure>,
    /// Extents of the structure fields the selection touches, for the grid's field marks.
    touched: Vec<Range<u64>>,
    column: TextColumn,
    digits: usize,
    /// Byte class of each strip of the minimap; empty until sampled.
    minimap: Vec<ByteClass>,
}

/// Where the opening of the stream stands.
enum Load {
    /// Nothing to show yet: the file's details are still loading.
    Idle,
    Opening,
    Failed(SharedString),
    Ready(Box<Data>),
}

/// The "Go to byte" field.
struct GoTo {
    text: String,
    error: Option<String>,
}

/// The Find field and what its last search said.
struct FindState {
    text: String,
    mode: FindMode,
    /// What to say next to the field: an error, "No match", "Searching...".
    note: Option<String>,
    /// Matches in the whole stream, once counted, and whether the count stopped at its cap.
    count: Option<(u64, bool)>,
    /// The pattern the count was started for.
    counting: Option<Vec<u8>>,
}

/// The Bytes tab.
pub struct BytesView {
    quick_look: Entity<QuickLook>,
    key: Option<Key>,
    state: Load,
    serial: u64,
    open_task: Option<Task<()>>,
    /// The grid's focus: arrows move the selection while it holds.
    focus: FocusHandle,
    go_to: Option<GoTo>,
    go_to_focus: FocusHandle,
    /// Ctrl+G came before the stream was read.
    go_to_pending: bool,
    /// Bytes to a row: Auto, 8, 16 or 32.
    per_row: PerRow,
    /// Bytes grouped in the hex column: 1, 2, 4 or 8.
    group: u8,
    find: Option<FindState>,
    find_focus: FocusHandle,
    /// Set to stop the search in flight; replaced by a fresh flag for the next one.
    find_cancel: Arc<AtomicBool>,
    count_cancel: Arc<AtomicBool>,
    find_serial: u64,
    find_task: Option<Task<()>>,
    count_task: Option<Task<()>>,
    minimap_bounds: Rc<Cell<Bounds<Pixels>>>,
    minimap_dragging: bool,
    scroll: UniformListScrollHandle,
    /// Where the grid was last drawn, for turning a mouse position into a byte.
    grid_bounds: Rc<Cell<Bounds<Pixels>>>,
    char_width: Option<Pixels>,
    /// The mouse button is down on the grid: moving extends the selection.
    dragging: bool,
    /// A window move is scheduled; asking for it again before it happens would repeat it.
    shifting: bool,
    _subscription: Subscription,
}

impl BytesView {
    /// The view of whatever `quick_look` shows.
    pub fn new(quick_look: Entity<QuickLook>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&quick_look, |_, _, cx| cx.notify());
        Self {
            quick_look,
            key: None,
            state: Load::Idle,
            serial: 0,
            open_task: None,
            focus: cx.focus_handle().tab_stop(true),
            go_to: None,
            go_to_focus: cx.focus_handle(),
            go_to_pending: false,
            per_row: PerRow::Auto,
            group: 1,
            find: None,
            find_focus: cx.focus_handle(),
            find_cancel: Arc::new(AtomicBool::new(false)),
            count_cancel: Arc::new(AtomicBool::new(false)),
            find_serial: 0,
            find_task: None,
            count_task: None,
            minimap_bounds: Rc::new(Cell::new(Bounds::default())),
            minimap_dragging: false,
            scroll: UniformListScrollHandle::new(),
            grid_bounds: Rc::new(Cell::new(Bounds::default())),
            char_width: None,
            dragging: false,
            shifting: false,
            _subscription: subscription,
        }
    }

    /// The grid's tab stop.
    pub fn focus_stop(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Ctrl+G: opens the "Go to byte" field, when there is a stream to go in.
    pub fn open_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.state {
            Load::Ready(data) if data.len > 0 => {}
            // An empty stream has no offset to go to.
            Load::Ready(_) | Load::Failed(_) => return,
            // The tab was just opened: the stream is not read yet. Open the field when it is.
            Load::Idle | Load::Opening => {
                self.go_to_pending = true;
                cx.notify();
                return;
            }
        }
        if self.go_to.is_none() {
            self.go_to = Some(GoTo {
                text: String::new(),
                error: None,
            });
        }
        window.focus(&self.go_to_focus);
        cx.notify();
    }

    // ---- opening the stream ----------------------------------------------------------------

    /// Opens the stream the panel shows when it is not the one held. Called while drawing; it
    /// only starts a task.
    fn ensure_stream(&mut self, cx: &mut Context<Self>) {
        let (wanted, failed) = {
            let quick_look = self.quick_look.read(cx);
            match (quick_look.subject(), quick_look.details()) {
                (Some(subject), LoadState::Ready(details))
                    if details.stream == quick_look.stream() =>
                {
                    let key = Key {
                        generation: quick_look.generation(),
                        node: details.metadata.node,
                        stream: details.stream,
                    };
                    (Some((key, Arc::clone(&subject.fs))), None)
                }
                (_, LoadState::Failed(text)) => (None, Some(text.clone())),
                _ => (None, None),
            }
        };
        let Some((key, fs)) = wanted else {
            // The file's details are not here (yet): nothing to read, and whatever was read
            // before belongs to a file that is gone.
            if self.key.take().is_some() {
                self.serial += 1;
                self.open_task = None;
                self.go_to = None;
                self.close_find_state();
            }
            self.state = failed.map_or(Load::Idle, Load::Failed);
            return;
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key.clone());
        self.state = Load::Opening;
        self.go_to = None;
        self.close_find_state();
        self.dragging = false;
        self.serial += 1;
        let serial = self.serial;
        // `info` answers from memory. A classic HFS volume's text is Mac OS Roman.
        let column = if fs.info().format == Some("HFS") {
            TextColumn::MacRoman
        } else {
            TextColumn::Ascii
        };
        self.open_task = Some(cx.spawn(async move |this, cx| {
            let (node, stream) = (key.node, key.stream);
            let opened = cx
                .background_executor()
                .spawn(async move { fs.open(node, stream) })
                .await;
            this.update(cx, |this, cx| {
                if this.serial != serial {
                    return;
                }
                this.state = match opened {
                    Ok(source) => {
                        this.scroll
                            .0
                            .borrow()
                            .base_handle
                            .set_offset(point(Pixels::ZERO, Pixels::ZERO));
                        Load::Ready(Box::new(Data::new(source, serial, column)))
                    }
                    Err(error) => {
                        Load::Failed(format!("The bytes could not be read ({error}).").into())
                    }
                };
                if matches!(this.state, Load::Ready(_)) {
                    this.start_minimap(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- pages -----------------------------------------------------------------------------

    /// Starts reading `page` unless it is in memory or on its way.
    fn request_page(&mut self, page: u64, cx: &mut Context<Self>) {
        let Load::Ready(data) = &mut self.state else {
            return;
        };
        if !data.pages.want(page) {
            return;
        }
        let (generation, serial) = (data.pages.generation(), data.serial);
        let source = Arc::clone(&data.source);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { bytes::read_page(source.as_ref(), page) })
                .await;
            this.update(cx, |this, cx| {
                let Load::Ready(data) = &mut this.state else {
                    return;
                };
                if data.serial != serial || !data.pages.arrive(generation, page, result) {
                    return;
                }
                if page == 0
                    && let Some(Page::Ready(head)) = data.pages.get(0)
                {
                    let head = &head[..head.len().min(HEAD_BYTES)];
                    data.structures = describe(head, this_stream(&this.key), data.len);
                    data.refresh_touched();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- the window ------------------------------------------------------------------------

    /// The list row at the top of the grid.
    fn top_row(&self) -> usize {
        let offset = self.scroll.0.borrow().base_handle.offset().y;
        let rows = (-offset / metrics::BYTES_ROW_HEIGHT).floor();
        if rows.is_finite() && rows > 0.0 {
            rows as usize
        } else {
            0
        }
    }

    /// Moves the window one half, keeping the bytes under the eye where they are.
    fn shift_window(&mut self, shift: Shift, cx: &mut Context<Self>) {
        self.shifting = false;
        let top = self.top_row();
        let Load::Ready(data) = &mut self.state else {
            return;
        };
        let Some((next, index)) = data.window.shift_keeping(shift, top) else {
            return;
        };
        data.window = next;
        let handle = self.scroll.0.borrow().base_handle.clone();
        let offset = handle.offset();
        let rows = index as f32 - top as f32;
        handle.set_offset(point(offset.x, offset.y - metrics::BYTES_ROW_HEIGHT * rows));
        cx.notify();
    }

    /// Makes `offset` visible: moves the window when it does not hold it, then scrolls.
    fn reveal(&mut self, offset: u64, strategy: ScrollStrategy, strict: bool) {
        let Load::Ready(data) = &mut self.state else {
            return;
        };
        let moved = !data.window.contains(offset);
        if moved {
            data.window = ByteWindow::around(data.len, offset).with_row(data.window.row_bytes());
        }
        if let Some(index) = data.window.index_of(offset) {
            if moved || strict {
                self.scroll.scroll_to_item_strict(index, strategy);
            } else {
                self.scroll.scroll_to_item(index, strategy);
            }
        }
    }

    // ---- selection -------------------------------------------------------------------------

    fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if let Load::Ready(data) = &mut self.state {
            data.selection = Some(selection);
            data.refresh_touched();
        }
        cx.notify();
    }

    /// The first byte of the row at the top of the grid.
    fn first_visible_byte(&self) -> u64 {
        let top = self.top_row();
        match &self.state {
            Load::Ready(data) => match data.window.item(top) {
                Some(Item::Row(offset)) => offset,
                _ => data.window.start(),
            },
            _ => 0,
        }
    }

    /// An arrow key: one byte or one row, from the head of the selection.
    fn step(&mut self, step: Step, extend: bool, cx: &mut Context<Self>) {
        let first = self.first_visible_byte();
        let Load::Ready(data) = &self.state else {
            return;
        };
        if data.len == 0 {
            return;
        }
        let Some(current) = data.selection else {
            // The first key press selects the byte at the top of the grid.
            self.set_selection(Selection::at(first), cx);
            return;
        };
        let next = current.moved(step, extend, data.len, data.window.row_bytes());
        let forward = matches!(step, Step::Right | Step::Down);
        self.set_selection(next, cx);
        let strategy = if forward {
            ScrollStrategy::Bottom
        } else {
            ScrollStrategy::Top
        };
        self.reveal(next.head, strategy, false);
    }

    /// Page Up and Page Down: the head moves by the rows the grid shows.
    fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        let first = self.first_visible_byte();
        let rows = (self.grid_bounds.get().size.height / metrics::BYTES_ROW_HEIGHT)
            .floor()
            .max(1.0) as u64;
        let Load::Ready(data) = &self.state else {
            return;
        };
        if data.len == 0 {
            return;
        }
        let Some(current) = data.selection else {
            self.set_selection(Selection::at(first), cx);
            return;
        };
        let by = rows.saturating_mul(data.window.row_bytes());
        let head = if down {
            current.head.saturating_add(by).min(data.len - 1)
        } else {
            current.head.saturating_sub(by)
        };
        let next = Selection::at(head);
        self.set_selection(next, cx);
        let strategy = if down {
            ScrollStrategy::Bottom
        } else {
            ScrollStrategy::Top
        };
        self.reveal(head, strategy, false);
    }

    /// Home and End: the first and the last byte of the stream.
    fn jump(&mut self, to_end: bool, cx: &mut Context<Self>) {
        let Load::Ready(data) = &self.state else {
            return;
        };
        if data.len == 0 {
            return;
        }
        let target = if to_end { data.len - 1 } else { 0 };
        self.set_selection(Selection::at(target), cx);
        let strategy = if to_end {
            ScrollStrategy::Bottom
        } else {
            ScrollStrategy::Top
        };
        self.reveal(target, strategy, true);
    }

    /// Ctrl+C: the selected bytes as hex text, at most 1 MiB of them.
    fn copy(&mut self, cx: &mut Context<Self>) {
        self.copy_as(CopyAs::SpacedHex, cx);
    }

    /// The selected bytes (at most 1 MiB) on the clipboard in `form`.
    fn copy_as(&mut self, form: CopyAs, cx: &mut Context<Self>) {
        let Load::Ready(data) = &self.state else {
            return;
        };
        let Some(selection) = data.selection else {
            return;
        };
        let range = selection.range();
        let wanted = bytes::copy_len(range.end - range.start);
        let source = Arc::clone(&data.source);
        cx.spawn(async move |this, cx| {
            let text = cx
                .background_executor()
                .spawn(async move {
                    // At most MAX_COPY, 1 MiB.
                    let mut buf = vec![0u8; wanted as usize];
                    source
                        .read_at(range.start, &mut buf)
                        .map(|()| byte_tools::copy_as(&buf, form))
                })
                .await;
            this.update(cx, |_, cx| match text {
                Ok(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Err(error) => tracing::warn!(%error, "the selected bytes could not be copied"),
            })
            .ok();
        })
        .detach();
    }

    // ---- the mouse -------------------------------------------------------------------------

    /// The byte under `position`. With `clamp`, a position outside the columns or past the rows
    /// gives the nearest byte (a drag that leaves the grid); without, `None`.
    fn byte_at(&self, position: gpui::Point<Pixels>, clamp: bool) -> Option<u64> {
        let Load::Ready(data) = &self.state else {
            return None;
        };
        if data.len == 0 {
            return None;
        }
        let bounds = self.grid_bounds.get();
        let ch = self.char_width.unwrap_or(FALLBACK_CHAR_WIDTH);
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        let y = position.y - bounds.origin.y - scrolled;
        let mut index = (y / metrics::BYTES_ROW_HEIGHT).floor();
        if !index.is_finite() {
            return None;
        }
        let rows = data.window.list_len();
        if rows == 0 {
            return None;
        }
        if clamp {
            index = index.clamp(0.0, (rows - 1) as f32);
        } else if index < 0.0 {
            return None;
        }
        let row = match data.window.item(index as usize)? {
            Item::Row(row) => row,
            // The "more" rows hold no bytes; a drag onto one stops at the window's edge.
            Item::Earlier if clamp => data.window.start(),
            Item::Later if clamp => data.window.end().saturating_sub(1),
            _ => return None,
        };
        let per_row = data.window.row_bytes() as usize;
        let group = usize::from(self.group);
        let x = position.x - bounds.origin.x - space::S16;
        let hex_start = ch * (data.digits + GAP_CHARS) as f32;
        let hex_end = hex_start + ch * bytes::hex_row_chars(per_row, group) as f32;
        let text_start = hex_end + ch * GAP_CHARS as f32;
        let column = if x >= hex_start && x < hex_end {
            bytes::hex_column_at(((x - hex_start) / ch).floor() as usize, group, per_row)
        } else if x >= text_start && x < text_start + ch * per_row as f32 {
            (((x - text_start) / ch).floor() as usize).min(per_row - 1)
        } else if clamp {
            if x < hex_start { 0 } else { per_row - 1 }
        } else {
            return None;
        };
        let offset = row.saturating_add(column as u64);
        if offset >= data.len {
            return clamp.then(|| data.len - 1);
        }
        Some(offset)
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        let Some(offset) = self.byte_at(event.position, false) else {
            return;
        };
        let anchor = match &self.state {
            Load::Ready(data) if event.modifiers.shift => {
                data.selection.map_or(offset, |selection| selection.anchor)
            }
            _ => offset,
        };
        self.dragging = true;
        self.set_selection(
            Selection {
                anchor,
                head: offset,
            },
            cx,
        );
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(offset) = self.byte_at(event.position, true) else {
            return;
        };
        let Load::Ready(data) = &self.state else {
            return;
        };
        let Some(selection) = data.selection else {
            return;
        };
        if selection.head != offset {
            self.set_selection(
                Selection {
                    anchor: selection.anchor,
                    head: offset,
                },
                cx,
            );
        }
    }

    // ---- layout ----------------------------------------------------------------------------

    fn set_per_row(&mut self, choice: PerRow, cx: &mut Context<Self>) {
        self.per_row = choice;
        cx.notify();
    }

    fn set_group(&mut self, group: u8, cx: &mut Context<Self>) {
        self.group = group;
        cx.notify();
    }

    // ---- Find ------------------------------------------------------------------------------

    /// Ctrl+F: opens the Find field, when there is a stream to search.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(&self.state, Load::Ready(data) if data.len > 0) {
            return;
        }
        if self.find.is_none() {
            self.find = Some(FindState {
                text: String::new(),
                mode: FindMode::Text,
                note: None,
                count: None,
                counting: None,
            });
        }
        window.focus(&self.find_focus);
        cx.notify();
    }

    /// Stops the searches in flight and forgets the field.
    fn close_find_state(&mut self) {
        self.stop_searches();
        self.find = None;
    }

    fn stop_searches(&mut self) {
        self.find_cancel.store(true, Ordering::Relaxed);
        self.count_cancel.store(true, Ordering::Relaxed);
        self.find_cancel = Arc::new(AtomicBool::new(false));
        self.count_cancel = Arc::new(AtomicBool::new(false));
        self.find_serial += 1;
        self.find_task = None;
        self.count_task = None;
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_some() {
            self.close_find_state();
            window.focus(&self.focus);
            cx.notify();
        }
    }

    /// The pattern changed: whatever was found or counted is no longer about it.
    fn find_edited(&mut self, cx: &mut Context<Self>) {
        self.stop_searches();
        if let Some(find) = &mut self.find {
            find.note = None;
            find.count = None;
            find.counting = None;
        }
        cx.notify();
    }

    fn find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control || keystroke.modifiers.platform || keystroke.modifiers.alt {
            return;
        }
        let mode = find.mode;
        if keystroke.key == "backspace" {
            find.text.pop();
        } else if let Some(typed) = &keystroke.key_char {
            for c in typed.chars().filter(|&c| byte_view::find_accepts(c, mode)) {
                if find.text.chars().count() < byte_view::FIND_MAX_CHARS {
                    find.text.push(c);
                }
            }
        } else {
            return;
        }
        self.find_edited(cx);
    }

    fn find_paste(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let mode = find.mode;
        for c in pasted.chars().filter(|&c| byte_view::find_accepts(c, mode)) {
            if find.text.chars().count() < byte_view::FIND_MAX_CHARS {
                find.text.push(c);
            }
        }
        self.find_edited(cx);
    }

    fn toggle_find_mode(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            find.mode = match find.mode {
                FindMode::Text => FindMode::Hex,
                FindMode::Hex => FindMode::Text,
            };
            // Characters hex mode does not take do not carry over.
            let mode = find.mode;
            find.text.retain(|c| byte_view::find_accepts(c, mode));
            self.find_edited(cx);
        }
    }

    /// Next or Previous: from the selection, round the ends of the stream. The scan runs on the
    /// background executor and stops when the pattern changes or the field closes.
    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let first = self.first_visible_byte();
        let Load::Ready(data) = &self.state else {
            return;
        };
        let Some(find) = &mut self.find else {
            return;
        };
        let pattern = match byte_view::parse_pattern(&find.text, find.mode) {
            Ok(pattern) => pattern,
            Err(error) => {
                find.note = Some(error.message().to_owned());
                cx.notify();
                return;
            }
        };
        let len = data.len;
        let source = Arc::clone(&data.source);
        // Forward goes past the start of the selected match, backward stops before it. With no
        // selection it starts from the top of the grid.
        let from = match data.selection {
            Some(selection) => selection.range().start,
            None if forward => first.checked_sub(1).unwrap_or(len.saturating_sub(1)),
            None => first,
        };
        find.note = Some("Searching\u{2026}".to_owned());
        let start_count = find.counting.as_ref() != Some(&pattern);
        if start_count {
            find.counting = Some(pattern.clone());
            find.count = None;
        }
        self.find_cancel.store(true, Ordering::Relaxed);
        self.find_cancel = Arc::new(AtomicBool::new(false));
        self.find_serial += 1;
        let (serial, cancel) = (self.find_serial, Arc::clone(&self.find_cancel));
        let pattern_len = pattern.len() as u64;
        self.find_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut read = |at: u64, out: &mut [u8]| {
                        source.read_at(at, out).map_err(|e| e.to_string())
                    };
                    byte_view::find_next(
                        &mut read,
                        len,
                        &pattern,
                        from,
                        forward,
                        byte_view::CHUNK,
                        &cancel,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                if this.find_serial == serial {
                    this.find_done(pattern_len, result, cx);
                }
            })
            .ok();
        }));
        if start_count {
            self.start_count(cx);
        }
        cx.notify();
    }

    fn find_done(
        &mut self,
        len: u64,
        result: Result<Option<u64>, ScanError>,
        cx: &mut Context<Self>,
    ) {
        let Some(find) = &mut self.find else {
            return;
        };
        match result {
            Ok(Some(hit)) => {
                find.note = None;
                // The whole match is selected.
                let head = hit.saturating_add(len.saturating_sub(1));
                self.set_selection(Selection { anchor: hit, head }, cx);
                self.reveal(hit, ScrollStrategy::Center, true);
            }
            Ok(None) => find.note = Some("No match".to_owned()),
            Err(ScanError::Cancelled) => {}
            Err(ScanError::Read(error)) => {
                find.note = Some(format!("The bytes could not be read ({error})"));
            }
        }
        cx.notify();
    }

    /// Counts the matches of the pattern the field is searching for, in the background.
    fn start_count(&mut self, cx: &mut Context<Self>) {
        let (Load::Ready(data), Some(find)) = (&self.state, &self.find) else {
            return;
        };
        let Some(pattern) = find.counting.clone() else {
            return;
        };
        let (len, source) = (data.len, Arc::clone(&data.source));
        self.count_cancel.store(true, Ordering::Relaxed);
        self.count_cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.count_cancel);
        self.count_task = Some(cx.spawn(async move |this, cx| {
            let wanted = pattern.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut read = |at: u64, out: &mut [u8]| {
                        source.read_at(at, out).map_err(|e| e.to_string())
                    };
                    byte_view::count(
                        &mut read,
                        len,
                        &pattern,
                        byte_view::COUNT_CAP,
                        byte_view::CHUNK,
                        &cancel,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(find) = &mut this.find
                    && find.counting.as_ref() == Some(&wanted)
                    && let Ok(count) = result
                {
                    find.count = Some(count);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    // ---- the minimap -----------------------------------------------------------------------

    /// Samples the start of each strip of the stream, on the background executor, and keeps the
    /// classes. A strip that cannot be read stays unknown.
    fn start_minimap(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(data) = &self.state else {
            return;
        };
        let (source, len, serial) = (Arc::clone(&data.source), data.len, data.serial);
        if len == 0 {
            return;
        }
        cx.spawn(async move |this, cx| {
            let classes = cx
                .background_executor()
                .spawn(async move {
                    (0..byte_view::MINIMAP_STRIPS)
                        .map(|strip| {
                            let at = byte_view::strip_offset(strip, byte_view::MINIMAP_STRIPS, len);
                            let n = len.saturating_sub(at).min(byte_view::MINIMAP_SAMPLE as u64);
                            let mut buf = vec![0u8; n as usize];
                            match source.read_at(at, &mut buf) {
                                Ok(()) => byte_view::classify(&buf),
                                Err(_) => ByteClass::Unknown,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                if let Load::Ready(data) = &mut this.state
                    && data.serial == serial
                {
                    data.minimap = classes;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// A click or drag on the minimap: the grid scrolls to that part of the stream.
    fn minimap_to(&mut self, position: gpui::Point<Pixels>) {
        let bounds = self.minimap_bounds.get();
        let Load::Ready(data) = &self.state else {
            return;
        };
        if bounds.size.height <= Pixels::ZERO {
            return;
        }
        let at = (position.y - bounds.origin.y) / bounds.size.height;
        let offset = byte_view::offset_at(at, data.len);
        self.reveal(offset, ScrollStrategy::Top, true);
    }

    // ---- Go to byte ------------------------------------------------------------------------

    fn close_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.go_to.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
        }
    }

    fn confirm_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(go_to), Load::Ready(data)) = (&mut self.go_to, &self.state) else {
            return;
        };
        let current = data.selection.map_or(0, |selection| selection.head);
        match byte_tools::go_to_from(&go_to.text, data.len, current) {
            Ok(target) => {
                self.go_to = None;
                self.set_selection(Selection::at(target), cx);
                self.reveal(target, ScrollStrategy::Center, true);
                window.focus(&self.focus);
            }
            Err(error) => {
                go_to.error = Some(error.message());
                cx.notify();
            }
        }
    }

    /// Typing into the field: the characters an offset is written with, and Backspace.
    fn go_to_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(go_to) = &mut self.go_to else {
            return;
        };
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control || keystroke.modifiers.platform || keystroke.modifiers.alt {
            return;
        }
        if keystroke.key == "backspace" {
            go_to.text.pop();
        } else if let Some(typed) = &keystroke.key_char {
            for c in typed.chars().filter(|&c| byte_tools::go_to_accepts(c)) {
                if go_to.text.chars().count() < GO_TO_MAX_CHARS {
                    go_to.text.push(c);
                }
            }
        } else {
            return;
        }
        go_to.error = None;
        cx.notify();
    }
}

/// The stream the held key is of.
fn this_stream(key: &Option<Key>) -> Stream {
    key.as_ref().map_or(Stream::Data, |key| key.stream)
}

impl Data {
    fn new(source: Arc<dyn BlockSource>, serial: u64, column: TextColumn) -> Self {
        let len = source.len();
        let mut pages = PageCache::default();
        pages.reset();
        Self {
            source,
            len,
            serial,
            window: ByteWindow::new(len),
            pages,
            selection: None,
            structures: Vec::new(),
            touched: Vec::new(),
            column,
            digits: bytes::offset_digits(len),
            minimap: Vec::new(),
        }
    }

    /// Recomputes which structure fields the selection touches.
    fn refresh_touched(&mut self) {
        self.touched = match self.selection {
            Some(selection) => bytes::fields_at(&self.structures, &selection.range())
                .into_iter()
                .map(|(_, field)| field.range.clone())
                .collect(),
            None => Vec::new(),
        };
    }
}

// ---- drawing -------------------------------------------------------------------------------

/// A piece of a row's text in the grid's face, drawn in `mark`'s colours.
fn piece(text: &str, mark: Mark, colors: &Colors) -> Div {
    let piece = div()
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .child(SharedString::from(text.to_owned()));
    match mark {
        Mark::None => piece,
        Mark::Field => piece.bg(colors.field),
        Mark::Same => piece.bg(colors.hover),
        Mark::Selected => piece.bg(colors.mark).text_color(colors.on_mark),
    }
}

/// `text` cut into pieces at the ends of the marked runs; `span` turns a run of byte columns into
/// the range of characters of `text` it covers.
fn pieces(
    text: &str,
    runs: &[(Range<usize>, Mark)],
    span: impl Fn(&Range<usize>) -> Range<usize>,
    colors: &Colors,
) -> Vec<Div> {
    let mut out = Vec::new();
    let mut at = 0;
    for (columns, mark) in runs {
        let range = span(columns);
        let (start, end) = (range.start.min(text.len()), range.end.min(text.len()));
        if start < at || start >= end {
            continue;
        }
        if start > at {
            out.push(piece(&text[at..start], Mark::None, colors));
        }
        out.push(piece(&text[start..end], *mark, colors));
        at = end;
    }
    if at < text.len() {
        out.push(piece(&text[at..], Mark::None, colors));
    }
    out
}

/// The row of `Earlier bytes` or `Later bytes`.
fn more_row(label: &'static str, id: &'static str, colors: &Colors) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w_full()
        .h(metrics::BYTES_ROW_HEIGHT)
        .flex()
        .items_center()
        .px(space::S16)
        .text_color(colors.ink3)
        .font(fonts::ui_font())
        .cursor_pointer()
        .hover(|style| style.bg(colors.field))
        .child(label)
}

impl BytesView {
    /// The rows of the list that are on screen.
    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = Theme::get(cx).colors;
        let ch = self.char_width.unwrap_or(FALLBACK_CHAR_WIDTH);
        let mut wanted: Vec<u64> = Vec::new();
        let mut shift = None;
        let mut rows = Vec::with_capacity(range.len());
        let group = usize::from(self.group);
        if let Load::Ready(data) = &mut self.state {
            let per_row = data.window.row_bytes() as usize;
            let hex_chars = bytes::hex_row_chars(per_row, group);
            // The value of the byte under the cursor: equal bytes are marked.
            let same = data
                .selection
                .filter(|selection| selection.anchor == selection.head)
                .and_then(|selection| {
                    let mut one = [0u8; 1];
                    data.pages.copy(selection.head, &mut one).then_some(one[0])
                });
            if !self.shifting {
                shift = data.window.edge(range.start, range.end);
            }
            let selection = data.selection.map(|selection| selection.range());
            let mut hex = String::with_capacity(hex_chars);
            let mut text = String::with_capacity(per_row);
            for index in range.clone() {
                let Some(item) = data.window.item(index) else {
                    continue;
                };
                let offset = match item {
                    Item::Earlier => {
                        rows.push(
                            more_row("Earlier bytes", "bytes-earlier", &colors)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shift_window(Shift::Earlier, cx);
                                }))
                                .into_any_element(),
                        );
                        continue;
                    }
                    Item::Later => {
                        rows.push(
                            more_row("Later bytes", "bytes-later", &colors)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shift_window(Shift::Later, cx);
                                }))
                                .into_any_element(),
                        );
                        continue;
                    }
                    Item::Row(offset) => offset,
                };
                let page = bytes::page_of(offset);
                let page_state = data.pages.get(page).cloned();
                let mut offset_text = String::new();
                bytes::write_offset(offset, data.digits, &mut offset_text);
                let row = div()
                    .flex_none()
                    .w_full()
                    .h(metrics::BYTES_ROW_HEIGHT)
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(space::S16)
                    .child(
                        div()
                            .flex_none()
                            .w(ch * (data.digits + GAP_CHARS) as f32)
                            .text_color(colors.ink3)
                            .child(SharedString::from(offset_text)),
                    );
                let row = match page_state {
                    None => {
                        wanted.push(page);
                        row
                    }
                    Some(Page::Failed(_)) => row.child(
                        div()
                            .flex_none()
                            .text_color(colors.ink3)
                            .font(fonts::ui_font())
                            .child("unreadable"),
                    ),
                    Some(Page::Ready(page_bytes)) => {
                        let from = (offset % bytes::PAGE) as usize;
                        let row_bytes = page_bytes.get(from..).unwrap_or(&[]);
                        let row_bytes = &row_bytes[..row_bytes.len().min(per_row)];
                        hex.clear();
                        text.clear();
                        bytes::write_hex_row(row_bytes, per_row, group, &mut hex);
                        let mut starts = [0usize; MAX_ROW + 1];
                        bytes::write_text_row(row_bytes, data.column, &mut text, &mut starts);
                        let marks = bytes::row_marks(
                            offset,
                            row_bytes,
                            selection.as_ref(),
                            &data.touched,
                            same,
                        );
                        let runs = bytes::mark_runs(&marks[..row_bytes.len()]);
                        let hex_pieces = pieces(
                            &hex,
                            &runs,
                            |columns| {
                                bytes::hex_column_start(columns.start, group)
                                    ..bytes::hex_column_start(columns.end - 1, group) + 2
                            },
                            &colors,
                        );
                        let text_pieces = pieces(
                            &text,
                            &runs,
                            |columns| starts[columns.start]..starts[columns.end],
                            &colors,
                        );
                        row.child(
                            div()
                                .flex_none()
                                .w(ch * hex_chars as f32)
                                .h_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .children(hex_pieces),
                        )
                        .child(div().flex_none().w(ch * GAP_CHARS as f32))
                        .child(
                            div()
                                .flex_none()
                                .w(ch * per_row as f32)
                                .h_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .children(text_pieces),
                        )
                    }
                };
                rows.push(row.into_any_element());
            }
        }
        if let Some(shift) = shift {
            self.shifting = true;
            cx.defer_in(window, move |this, _, cx| this.shift_window(shift, cx));
        }
        for page in wanted {
            self.request_page(page, cx);
        }
        rows
    }

    /// "Offset   00 01 02 ... 0F   Text" above the grid.
    fn render_head(&self, ch: Pixels, digits: usize, per_row: usize, colors: &Colors) -> Div {
        let group = usize::from(self.group);
        let mut hex = String::new();
        let columns: Vec<u8> = (0..per_row as u8).collect();
        bytes::write_hex_row(&columns, per_row, group, &mut hex);
        div()
            .flex_none()
            .w_full()
            .h(metrics::BYTES_ROW_HEIGHT)
            .flex()
            .flex_row()
            .items_center()
            .px(space::S16)
            .whitespace_nowrap()
            .text_color(colors.ink3)
            .border_b_1()
            .border_color(colors.line)
            .child(
                div()
                    .flex_none()
                    .w(ch * (digits + GAP_CHARS) as f32)
                    .child("Offset"),
            )
            .child(
                div()
                    .flex_none()
                    .w(ch * bytes::hex_row_chars(per_row, group) as f32)
                    .child(SharedString::from(hex)),
            )
            .child(div().flex_none().w(ch * GAP_CHARS as f32))
            .child(div().flex_none().child("Text"))
    }

    /// A small button of a segmented control or the Find bar: `selected` takes the raised fill.
    fn chip(
        id: SharedString,
        label: SharedString,
        selected: bool,
        colors: &Colors,
    ) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .px(space::S8)
            .h(metrics::QUICK_LOOK_FORK_HEIGHT)
            .flex()
            .items_center()
            .rounded(radius::row())
            .cursor_pointer()
            .font(fonts::ui_font())
            .text_size(text::SMALL.size)
            .when(selected, |chip| {
                chip.bg(colors.raised).text_color(colors.ink)
            })
            .when(!selected, |chip| {
                chip.text_color(colors.ink2)
                    .hover(|style| style.text_color(colors.ink))
            })
            .child(label)
    }

    /// "Per row  Auto 8 16 32   Group  1 2 4 8   Find" above the grid.
    fn render_options(&self, colors: &Colors, cx: &mut Context<Self>) -> Div {
        let track = |children: Vec<gpui::Stateful<Div>>| {
            div()
                .flex()
                .flex_row()
                .gap(space::S2)
                .p(space::S2)
                .rounded(radius::row())
                .bg(colors.field)
                .children(children)
        };
        let label = |text: &'static str| div().text_color(colors.ink3).child(text);
        let per_row = PerRow::ALL.into_iter().map(|choice| {
            Self::chip(
                SharedString::from(format!("bytes-per-row-{}", choice.label())),
                choice.label().into(),
                self.per_row == choice,
                colors,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_per_row(choice, cx)))
        });
        let group = GROUPS.into_iter().map(|group| {
            Self::chip(
                SharedString::from(format!("bytes-group-{group}")),
                group.to_string().into(),
                self.group == group,
                colors,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_group(group, cx)))
        });
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .px(space::S16)
            .py(space::S4)
            .border_b_1()
            .border_color(colors.line)
            .text_size(text::SMALL.size)
            .font(fonts::ui_font())
            .child(label("Per row"))
            .child(track(per_row.collect()))
            .child(label("Group"))
            .child(track(group.collect()))
            .child(div().flex_1())
            .child(
                Self::chip("bytes-find-open".into(), "Find".into(), false, colors)
                    .on_click(cx.listener(|this, _, window, cx| this.open_find(window, cx))),
            )
    }

    /// The Find field above the grid: the text, Text / Hex, Previous and Next, and what the last
    /// search said or how many matches there are.
    fn render_find(&self, find: &FindState, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let ink = colors.ink;
        let typed = if find.text.is_empty() {
            div().text_color(colors.ink3).child(match find.mode {
                FindMode::Text => "Text to find",
                FindMode::Hex => "Hex bytes, like DE AD BE EF",
            })
        } else {
            div().child(SharedString::from(find.text.clone()))
        };
        let status = match (&find.note, find.count) {
            (Some(note), _) => Some(note.clone()),
            (None, Some((n, true))) => Some(format!("{}+ matches", crate::format::grouped(n))),
            (None, Some((1, false))) => Some("1 match".to_owned()),
            (None, Some((n, false))) => Some(format!("{} matches", crate::format::grouped(n))),
            (None, None) if find.counting.is_some() => Some("Counting\u{2026}".to_owned()),
            (None, None) => None,
        };
        let mode_chip = |mode: FindMode, label: &'static str| {
            Self::chip(
                SharedString::from(format!("bytes-find-{label}")),
                label.into(),
                find.mode == mode,
                colors,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.find.as_ref().is_some_and(|find| find.mode != mode) {
                    this.toggle_find_mode(cx);
                }
            }))
        };
        div()
            .id("bytes-find-bar")
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .px(space::S16)
            .py(space::S8)
            .border_b_1()
            .border_color(colors.line)
            .text_size(text::SMALL.size)
            .child(div().flex_none().text_color(colors.ink2).child("Find"))
            .child(
                div()
                    .id("bytes-find")
                    .key_context(BYTES_FIND)
                    .track_focus(&self.find_focus)
                    .on_action(cx.listener(|this, _: &actions::FindNext, _, cx| {
                        this.find_step(true, cx);
                    }))
                    .on_action(cx.listener(|this, _: &actions::FindPrevious, _, cx| {
                        this.find_step(false, cx);
                    }))
                    .on_action(cx.listener(|this, _: &actions::FindClose, window, cx| {
                        this.close_find(window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &actions::FindMode, _, cx| {
                        this.toggle_find_mode(cx);
                    }))
                    .on_action(cx.listener(|this, _: &actions::FindPaste, _, cx| {
                        this.find_paste(cx);
                    }))
                    .on_action(cx.listener(|_, _: &actions::Ignore, _, _| {}))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        this.find_key(event, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                    .px(space::S8)
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(radius::row())
                    .bg(colors.field)
                    .border_1()
                    .border_color(transparent_black())
                    .focus(move |style| style.border_color(ink))
                    .child(typed),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(space::S2)
                    .p(space::S2)
                    .rounded(radius::row())
                    .bg(colors.field)
                    .child(mode_chip(FindMode::Text, "Text"))
                    .child(mode_chip(FindMode::Hex, "Hex")),
            )
            .child(
                Self::chip("bytes-find-prev".into(), "Previous".into(), false, colors)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))),
            )
            .child(
                Self::chip("bytes-find-next".into(), "Next".into(), false, colors)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))),
            )
            .children(status.map(|status| {
                div()
                    .flex_none()
                    .text_color(colors.ink2)
                    .child(SharedString::from(status))
            }))
            .with_animation(
                "bytes-find-bar-in",
                motion::QUICK.animation(),
                |bar, delta| bar.opacity(delta),
            )
            .into_any_element()
    }

    /// The strip beside the grid: one band per slice of the stream coloured by what its sample
    /// holds, with the part the grid shows marked.
    fn render_minimap(
        &self,
        data: &Data,
        first: u64,
        shown: u64,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class_color = |class: ByteClass| match class {
            ByteClass::Unknown => transparent_black(),
            ByteClass::Zero => colors.track,
            ByteClass::Text => colors.ink3.opacity(0.55),
            ByteClass::Ones => colors.water_line,
            ByteClass::Binary => colors.ink2,
        };
        let top = byte_view::fraction(first, data.len);
        let height = byte_view::fraction(shown, data.len);
        div()
            .id(SharedString::from(format!(
                "bytes-minimap-{}",
                data.minimap.is_empty()
            )))
            .relative()
            .flex_none()
            .w(metrics::BYTES_MINIMAP_WIDTH)
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(colors.line)
            .cursor_pointer()
            .children(
                data.minimap
                    .iter()
                    .map(|&class| div().w_full().flex_1().bg(class_color(class))),
            )
            .child(measure(Rc::clone(&self.minimap_bounds)))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w_full()
                    .top(relative(top))
                    .h(relative(height))
                    .min_h(px(3.))
                    .border_1()
                    .border_color(colors.pin)
                    .bg(colors.pin.opacity(0.18)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.minimap_dragging = true;
                    this.minimap_to(event.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.minimap_dragging && event.pressed_button == Some(MouseButton::Left) {
                    this.minimap_to(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.minimap_dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.minimap_dragging = false),
            )
            .with_animation(
                SharedString::from(format!("bytes-minimap-in-{}", data.minimap.is_empty())),
                motion::QUICK.animation(),
                |strip, delta| strip.opacity(delta),
            )
            .into_any_element()
    }

    /// The "Go to byte" field above the grid.
    fn render_go_to(&self, go_to: &GoTo, colors: &Colors, cx: &mut Context<Self>) -> Div {
        let ink = colors.ink;
        let typed = if go_to.text.is_empty() {
            div()
                .text_color(colors.ink3)
                .child("Offset, 0x hex, +/- from here, or 50%")
        } else {
            div().child(SharedString::from(go_to.text.clone()))
        };
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .px(space::S16)
            .py(space::S8)
            .border_b_1()
            .border_color(colors.line)
            .text_size(text::SMALL.size)
            .child(
                div()
                    .flex_none()
                    .text_color(colors.ink2)
                    .child("Go to byte"),
            )
            .child(
                div()
                    .id("bytes-go-to")
                    .key_context(BYTES_GO_TO)
                    .track_focus(&self.go_to_focus)
                    .on_action(cx.listener(|this, _: &actions::GoToConfirm, window, cx| {
                        this.confirm_go_to(window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &actions::GoToClose, window, cx| {
                        this.close_go_to(window, cx);
                    }))
                    .on_action(cx.listener(|_, _: &actions::Ignore, _, _| {}))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        this.go_to_key(event, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                    .px(space::S8)
                    .flex()
                    .items_center()
                    .rounded(radius::row())
                    .bg(colors.field)
                    .border_1()
                    .border_color(transparent_black())
                    .focus(move |style| style.border_color(ink))
                    .child(typed),
            )
            .children(go_to.error.clone().map(|error| {
                div()
                    .flex_none()
                    .text_color(colors.ink2)
                    .child(SharedString::from(error))
            }))
    }

    /// What the selection holds, in words: its place, its value, and the structure fields it
    /// touches.
    fn render_side(&mut self, colors: &Colors, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let side = div()
            .id("bytes-side")
            .flex_none()
            .w(metrics::BYTES_SIDE_WIDTH)
            .h_full()
            .flex()
            .flex_col()
            .gap(space::S12)
            .p(space::S16)
            .border_l_1()
            .border_color(colors.line)
            .overflow_y_scroll()
            .whitespace_normal()
            .text_size(text::SMALL.size);
        let Load::Ready(data) = &mut self.state else {
            return side;
        };
        let fact = |label: &str, value: String| {
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_color(colors.ink3)
                        .child(SharedString::from(label.to_owned())),
                )
                .child(div().child(SharedString::from(value)))
        };
        let mut side = side.child(fact("Stream", format_len(data.len)));
        let Some(selection) = data.selection else {
            return side.child(
                div()
                    .text_color(colors.ink3)
                    .child("Click a byte to see what it holds. Ctrl+G goes to an offset."),
            );
        };
        let range = selection.range();
        side = side.children(
            bytes::selection_facts(&range)
                .into_iter()
                .map(|(label, value)| fact(label, value)),
        );
        let len = range.end - range.start;
        if len <= INSPECT_MAX {
            let mut buf = [0u8; INSPECT_MAX as usize];
            let slice = &mut buf[..len as usize];
            if data.pages.copy(range.start, slice) {
                side = side.children(
                    bytes::value_facts(slice)
                        .into_iter()
                        .chain(byte_tools::extra_facts(slice))
                        .map(|(label, value)| fact(label, value)),
                );
            }
        }
        for (structure, field) in bytes::fields_at(&data.structures, &range) {
            side = side.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::S2)
                    .child(
                        div()
                            .text_color(colors.ink3)
                            .child(SharedString::from(structure.title)),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(field.name)),
                    )
                    .child(div().child(SharedString::from(field.value.clone())))
                    .child(
                        div()
                            .text_color(colors.ink2)
                            .child(SharedString::from(field.note)),
                    ),
            );
        }
        side = side.child(
            div()
                .flex()
                .flex_col()
                .gap(space::S4)
                .child(div().text_color(colors.ink3).child("Copy as"))
                .child(div().flex().flex_row().flex_wrap().gap(space::S4).children(
                    CopyAs::ALL.into_iter().map(|form| {
                        div()
                            .id(SharedString::from(format!("bytes-copy-{}", form.label())))
                            .px(space::S8)
                            .h(metrics::QUICK_LOOK_FORK_HEIGHT)
                            .flex()
                            .items_center()
                            .rounded(radius::row())
                            .bg(colors.field)
                            .cursor_pointer()
                            .hover(|style| style.text_color(colors.ink))
                            .text_color(colors.ink2)
                            .child(form.label())
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_as(form, cx)))
                    }),
                )),
        );
        let Load::Ready(data) = &mut self.state else {
            return side;
        };
        if let Some((page, error)) = data.pages.last_failure() {
            side = side.child(
                div()
                    .text_color(colors.ink2)
                    .child(SharedString::from(format!(
                        "Bytes from {} could not be read: {error}",
                        bytes::number_text(page.saturating_mul(bytes::PAGE))
                    ))),
            );
        }
        side
    }
}

/// The width of one character of the grid's face at its size, from shaping a run of them (the
/// width the text is laid out with, which the font's own advance table does not always match).
fn measure_char(window: &Window) -> Pixels {
    const SAMPLE: &str = "0000000000000000";
    let run = TextRun {
        len: SAMPLE.len(),
        font: fonts::mono_font(),
        color: transparent_black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::new_static(SAMPLE),
        metrics::BYTES_TEXT_SIZE,
        &[run],
        None,
    );
    let width = line.width / SAMPLE.len() as f32;
    if width > Pixels::ZERO {
        width
    } else {
        FALLBACK_CHAR_WIDTH
    }
}

/// "1,204 bytes (0x4B4)"
fn format_len(len: u64) -> String {
    if len == 1 {
        "1 byte (0x1)".to_owned()
    } else {
        format!("{} bytes (0x{len:X})", crate::format::grouped(len))
    }
}

impl Focusable for BytesView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BytesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.char_width.is_none() {
            self.char_width = Some(measure_char(window));
        }
        self.ensure_stream(cx);
        if self.go_to_pending && matches!(&self.state, Load::Ready(_)) {
            self.go_to_pending = false;
            self.open_go_to(window, cx);
        }
        let colors = Theme::get(cx).colors;
        let message = |text: &str| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(colors.ink3)
                .child(SharedString::from(text.to_owned()))
        };
        let digits = match &self.state {
            Load::Ready(data) => data.digits,
            _ => 8,
        };
        let ch = self.char_width.unwrap_or(FALLBACK_CHAR_WIDTH);
        // How many bytes a row holds, and whether the side column fits beside it.
        let group = usize::from(self.group);
        let room = window.viewport_size().width - metrics::QUICK_LOOK_WELL_MARGIN * 2.0;
        let minimap = metrics::BYTES_MINIMAP_WIDTH;
        let chars_in = |width: Pixels| ((width - space::S16 * 2.0) / ch).floor().max(0.0) as usize;
        let need = |n: usize| {
            space::S16 * 2.0
                + ch * (digits + GAP_CHARS + bytes::hex_row_chars(n, group) + GAP_CHARS + n) as f32
                + minimap
        };
        let beside = byte_view::per_row(
            self.per_row,
            chars_in(room - metrics::BYTES_SIDE_WIDTH - minimap),
            digits,
            group,
        );
        let (per_row, show_side) = if need(beside) + metrics::BYTES_SIDE_WIDTH <= room {
            (beside, true)
        } else {
            let alone = byte_view::per_row(self.per_row, chars_in(room - minimap), digits, group);
            (alone, false)
        };
        if matches!(&self.state, Load::Ready(data) if data.window.row_bytes() != per_row as u64) {
            // The same bytes stay at the top when the rows change width.
            let first = self.first_visible_byte();
            if let Load::Ready(data) = &mut self.state {
                data.window = data.window.with_row(per_row as u64);
                if let Some(index) = data.window.index_of(first) {
                    self.scroll
                        .scroll_to_item_strict(index, ScrollStrategy::Top);
                }
            }
        }
        let (count, digits) = match &self.state {
            Load::Idle => return message("Reading the file\u{2026}").into_any_element(),
            Load::Opening => return message("Opening the bytes\u{2026}").into_any_element(),
            Load::Failed(text) => return message(text).into_any_element(),
            Load::Ready(data) if data.len == 0 => {
                return message("This stream is empty.").into_any_element();
            }
            Load::Ready(data) => (data.window.list_len(), data.digits),
        };
        let ink2 = colors.ink2;

        let list = uniform_list("bytes-grid", count, cx.processor(Self::render_rows))
            .track_scroll(self.scroll.clone())
            .size_full();
        let grid = div()
            .id("bytes-grid-area")
            .key_context(BYTES_GRID)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &actions::Left, _, cx| this.step(Step::Left, false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &actions::Right, _, cx| this.step(Step::Right, false, cx)),
            )
            .on_action(cx.listener(|this, _: &actions::Up, _, cx| this.step(Step::Up, false, cx)))
            .on_action(
                cx.listener(|this, _: &actions::Down, _, cx| this.step(Step::Down, false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &actions::ExtendLeft, _, cx| this.step(Step::Left, true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &actions::ExtendRight, _, cx| {
                    this.step(Step::Right, true, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &actions::ExtendUp, _, cx| this.step(Step::Up, true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &actions::ExtendDown, _, cx| this.step(Step::Down, true, cx)),
            )
            .on_action(cx.listener(|this, _: &actions::PageUp, _, cx| this.page(false, cx)))
            .on_action(cx.listener(|this, _: &actions::PageDown, _, cx| this.page(true, cx)))
            .on_action(cx.listener(|this, _: &actions::Start, _, cx| this.jump(false, cx)))
            .on_action(cx.listener(|this, _: &actions::End, _, cx| this.jump(true, cx)))
            .on_action(cx.listener(|this, _: &actions::Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &actions::CopyHex, _, cx| {
                this.copy_as(CopyAs::Hex, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::CopyCArray, _, cx| {
                this.copy_as(CopyAs::CArray, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::CopyBase64, _, cx| {
                this.copy_as(CopyAs::Base64, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::CopyText, _, cx| {
                this.copy_as(CopyAs::Text, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::Find, window, cx| {
                this.open_find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &actions::FindNext, _, cx| this.find_step(true, cx)))
            .on_action(
                cx.listener(|this, _: &actions::FindPrevious, _, cx| this.find_step(false, cx)),
            )
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.mouse_down(event, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.mouse_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .relative()
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(transparent_black())
            .focus(move |style| style.border_color(ink2))
            .child(measure(Rc::clone(&self.grid_bounds)))
            .child(list);
        let go_to = self
            .go_to
            .as_ref()
            .map(|go_to| self.render_go_to(go_to, &colors, cx));
        // The side column gives way when the window is too narrow for the whole grid.
        let side = show_side.then(|| self.render_side(&colors, cx));
        let find = self
            .find
            .as_ref()
            .map(|find| self.render_find(find, &colors, cx));
        let first = self.first_visible_byte();
        let shown = ((self.grid_bounds.get().size.height / metrics::BYTES_ROW_HEIGHT).ceil()
            as u64)
            .saturating_mul(per_row as u64);
        let map = match &self.state {
            Load::Ready(data) => Some(self.render_minimap(data, first, shown, &colors, cx)),
            _ => None,
        };
        let options = self.render_options(&colors, cx);

        div()
            .size_full()
            .flex()
            .flex_row()
            .font(fonts::mono_font())
            .text_size(metrics::BYTES_TEXT_SIZE)
            .whitespace_nowrap()
            .text_color(colors.ink)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(options)
                    .children(find)
                    .children(go_to)
                    .child(self.render_head(ch, digits, per_row, &colors))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_row()
                            .child(grid)
                            .children(map),
                    ),
            )
            .children(side.map(|side| side.font(fonts::ui_font())))
            .into_any_element()
    }
}
