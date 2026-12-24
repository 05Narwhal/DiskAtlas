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

//! Selectable text for the previews (Y4 U4, item 14; design `y4-app.md` §10). GPUI has no
//! selectable text element, so this is built on `StyledText`: each painted row records its
//! bounds and text layout, a press or drag turns a pointer position into a (row, byte column)
//! position, and the selection is painted as a background run merged into the row's syntax runs.
//!
//! The selection is kept in the *source* row's bytes, never in displayed ones: a tab is shown as
//! four spaces ([`display_line`](super::details::display_line)), and what is copied is the
//! file's own text. Rows are contiguous in the text (a long line cut into rows has no newline
//! between its pieces, a real line end has exactly one), so a copy is one slice of the text.
//!
//! - drag selects, double click a word, triple click a row, Shift+click extends, a drag past the
//!   top or bottom scrolls;
//! - the view's `select_all` and `copy` back Ctrl+A and Ctrl+C.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Entity, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, ScrollHandle,
    Stateful, Styled, TextLayout, canvas, div, point, px,
};

use crate::components::details::code_line_selected;
use crate::preview::TextPreview;
use crate::theme::{Colors, Syntax, metrics};

/// A position in the text: a row and a byte column inside that row's source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

/// What a drag selects by: characters, words (after a double click) or rows (a triple click).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char,
    Word,
    Row,
}

/// The selection: where it began and where it is now (either may be the earlier one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    /// The two ends, the earlier first.
    pub fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// The source column that is shown at displayed column `display` of `row`, where a tab takes
/// four columns. A point inside a tab snaps to the nearer side of it.
pub fn display_to_raw(row: &str, display: usize) -> usize {
    let mut shown = 0usize;
    for (raw, ch) in row.char_indices() {
        let width = if ch == '\t' { 4 } else { ch.len_utf8() };
        if display < shown + width {
            return if ch == '\t' && display - shown >= 2 {
                raw + 1
            } else {
                raw
            };
        }
        shown += width;
    }
    row.len()
}

/// The displayed column of source column `raw` (each tab before it adds three).
pub fn raw_to_display(row: &str, raw: usize) -> usize {
    let raw = raw.min(row.len());
    let tabs = row
        .get(..raw)
        .map_or(0, |before| before.bytes().filter(|&b| b == b'\t').count());
    raw + tabs * 3
}

/// The word (or the run of spaces, or the run of punctuation) that contains source column `col`
/// of `row`. A column at the end of the row belongs to the last character.
pub fn word_at(row: &str, col: usize) -> Range<usize> {
    #[derive(PartialEq)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |ch: char| {
        if ch.is_alphanumeric() || ch == '_' {
            Class::Word
        } else if ch.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut col = col.min(row.len());
    while col > 0 && !row.is_char_boundary(col) {
        col -= 1;
    }
    let at = if col < row.len() {
        col
    } else {
        match row.char_indices().next_back() {
            Some((last, _)) => last,
            None => return 0..0,
        }
    };
    let Some(here) = row[at..].chars().next().map(class) else {
        return 0..0;
    };
    let start = row[..at]
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| class(ch) == here)
        .last()
        .map_or(at, |(i, _)| i);
    let end = row[at..]
        .char_indices()
        .find(|&(_, ch)| class(ch) != here)
        .map_or(row.len(), |(i, _)| at + i);
    start..end
}

/// The selected text, the file's own bytes between the two ends. `None` for an empty selection
/// or one that does not fit the text.
pub fn selected_text(text: &TextPreview, selection: &Selection) -> Option<String> {
    if selection.is_empty() {
        return None;
    }
    let (from, to) = selection.ordered();
    let start = text.row_range(from.row)?.start.checked_add(from.col)?;
    let end = text.row_range(to.row)?.start.checked_add(to.col)?;
    text.text().get(start..end).map(str::to_owned)
}

/// The whole text, from the first row's start to the last row's end.
pub fn select_all(text: &TextPreview) -> Option<Selection> {
    let last = text.row_count().checked_sub(1)?;
    Some(Selection {
        anchor: Pos { row: 0, col: 0 },
        head: Pos {
            row: last,
            col: text.row(last)?.len(),
        },
    })
}

/// The part of row `index` the selection covers, as source columns.
fn row_part(selection: &Selection, index: usize, row_len: usize) -> Option<Range<usize>> {
    let (from, to) = selection.ordered();
    if selection.is_empty() || index < from.row || index > to.row {
        return None;
    }
    let start = if index == from.row { from.col } else { 0 };
    let end = if index == to.row { to.col } else { row_len };
    (start < end).then_some(start..end.min(row_len))
}

/// The selection that covers the span the press began on (`origin`) and `span`, the one under
/// the pointer: the end that was pressed stays, the other follows the pointer.
fn extend(origin: &Range<Pos>, span: Range<Pos>) -> Selection {
    if span.start < origin.start {
        Selection {
            anchor: origin.end,
            head: span.start,
        }
    } else {
        Selection {
            anchor: origin.start,
            head: span.end.max(origin.end),
        }
    }
}

/// One painted row, as the last frame left it.
struct RowHit {
    row: usize,
    bounds: Bounds<Pixels>,
    layout: TextLayout,
}

/// What the last frame painted: the rows and the area they are in.
#[derive(Default)]
struct Hits {
    rows: Vec<RowHit>,
    area: Bounds<Pixels>,
}

/// The selection of one text view, with what hit-testing needs. A view keeps one and clears it
/// when the file changes ([`TextSelect::follow`]).
pub struct TextSelect {
    selection: Option<Selection>,
    unit: Unit,
    /// The span the press began on (the word or row of a double or triple click).
    origin: Range<Pos>,
    dragging: bool,
    generation: u64,
    hits: Rc<RefCell<Hits>>,
    scroll: Option<ScrollHandle>,
}

impl Default for TextSelect {
    fn default() -> Self {
        Self {
            selection: None,
            unit: Unit::Char,
            origin: Pos { row: 0, col: 0 }..Pos { row: 0, col: 0 },
            dragging: false,
            generation: 0,
            hits: Rc::default(),
            scroll: None,
        }
    }
}

impl TextSelect {
    /// Drops the selection when the file shown is another one.
    pub fn follow(&mut self, generation: u64) {
        if self.generation != generation {
            self.generation = generation;
            self.selection = None;
            self.dragging = false;
        }
    }

    /// The list's scroll handle, so a drag past its edge can scroll it.
    pub fn scrolls(&mut self, handle: ScrollHandle) {
        self.scroll = Some(handle);
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some_and(|s| !s.is_empty())
    }

    pub fn select_all(&mut self, text: &TextPreview) {
        self.selection = select_all(text);
    }

    /// Writes the selected text to the clipboard. False when nothing is selected.
    pub fn copy(&self, text: &TextPreview, cx: &mut App) -> bool {
        let Some(copied) = self
            .selection
            .as_ref()
            .and_then(|selection| selected_text(text, selection))
        else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(copied));
        true
    }

    /// The position under `at`, from the rows the last frame painted. Above the first row is its
    /// start, below the last its end.
    fn hit(&self, text: &TextPreview, at: Point<Pixels>) -> Option<Pos> {
        let hits = self.hits.borrow();
        let first = hits.rows.first()?;
        let last = hits.rows.last()?;
        let (hit, past_end) = if at.y < first.bounds.top() {
            return Some(Pos {
                row: first.row,
                col: 0,
            });
        } else if at.y >= last.bounds.bottom() {
            (last, true)
        } else {
            let hit = hits
                .rows
                .iter()
                .find(|hit| at.y < hit.bounds.bottom())
                .unwrap_or(last);
            (hit, false)
        };
        let row = text.row(hit.row)?;
        if past_end {
            return Some(Pos {
                row: hit.row,
                col: row.len(),
            });
        }
        let line = hit.layout.bounds();
        let inside = point(at.x, line.top() + line.size.height / 2.0);
        let shown = match hit.layout.index_for_position(inside) {
            Ok(index) | Err(index) => index,
        };
        Some(Pos {
            row: hit.row,
            col: display_to_raw(row, shown),
        })
    }

    /// The span a position stands for at the current unit.
    fn span(&self, text: &TextPreview, at: Pos) -> Range<Pos> {
        let Some(row) = text.row(at.row) else {
            return at..at;
        };
        match self.unit {
            Unit::Char => at..at,
            Unit::Word => {
                let word = word_at(row, at.col);
                Pos {
                    row: at.row,
                    col: word.start,
                }..Pos {
                    row: at.row,
                    col: word.end,
                }
            }
            Unit::Row => {
                Pos {
                    row: at.row,
                    col: 0,
                }..Pos {
                    row: at.row,
                    col: row.len(),
                }
            }
        }
    }

    /// A left press: starts a selection (a word for a double click, a row for a triple click),
    /// or with Shift moves the end of the one there is. Returns whether anything changed.
    pub fn press(&mut self, text: &TextPreview, event: &MouseDownEvent) -> bool {
        let Some(at) = self.hit(text, event.position) else {
            return false;
        };
        self.unit = match event.click_count {
            0 | 1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Row,
        };
        self.dragging = true;
        if event.modifiers.shift
            && let Some(selection) = self.selection
        {
            self.origin = selection.anchor..selection.anchor;
            self.selection = Some(Selection {
                anchor: selection.anchor,
                head: at,
            });
            return true;
        }
        let span = self.span(text, at);
        self.origin = span.clone();
        self.selection = Some(Selection {
            anchor: span.start,
            head: span.end,
        });
        true
    }

    /// The pointer moved with the button down: moves the end, and scrolls when it is past the
    /// list's top or bottom. Returns whether anything changed.
    pub fn drag(&mut self, text: &TextPreview, at: Point<Pixels>) -> bool {
        if !self.dragging {
            return false;
        }
        self.autoscroll(at);
        let Some(pos) = self.hit(text, at) else {
            return false;
        };
        let span = self.span(text, pos);
        let next = extend(&self.origin, span);
        let changed = self.selection != Some(next);
        self.selection = Some(next);
        changed
    }

    pub fn release(&mut self) {
        self.dragging = false;
    }

    /// Scrolls the list a little per move while the pointer is above or below it.
    fn autoscroll(&self, at: Point<Pixels>) {
        let Some(handle) = &self.scroll else {
            return;
        };
        let area = self.hits.borrow().area;
        let step = if at.y < area.top() {
            f32::from(area.top() - at.y)
        } else if at.y > area.bottom() {
            -f32::from(at.y - area.bottom())
        } else {
            return;
        };
        let step = step.clamp(-metrics::SELECT_SCROLL_MAX, metrics::SELECT_SCROLL_MAX);
        let offset = handle.offset();
        let lowest = -f32::from(handle.max_offset().height);
        let y = (f32::from(offset.y) + step).clamp(lowest.min(0.0), 0.0);
        handle.set_offset(point(offset.x, px(y)));
    }

    /// The selected span of row `index` as displayed columns, for painting.
    fn painted(&self, text: &TextPreview, index: usize) -> Option<Range<usize>> {
        let selection = self.selection.as_ref()?;
        let row = text.row(index)?;
        let part = row_part(selection, index, row.len())?;
        Some(raw_to_display(row, part.start)..raw_to_display(row, part.end))
    }

    /// Row `index` as a line: coloured by the highlighter, the selected part behind the theme's
    /// selection colour. It records itself for hit-testing when it is painted.
    pub fn row(
        &self,
        text: &TextPreview,
        index: usize,
        syntax: &Syntax,
        colors: &Colors,
    ) -> Option<impl IntoElement + use<>> {
        let selected = self
            .painted(text, index)
            .map(|range| (range, colors.mark.opacity(metrics::FIELD_SELECTION_ALPHA)));
        let line = code_line_selected(text, index, syntax, selected)?;
        let layout = line.layout().clone();
        let hits = Rc::clone(&self.hits);
        Some(
            div().relative().child(line).child(
                canvas(
                    move |bounds, _, _| {
                        hits.borrow_mut().rows.push(RowHit {
                            row: index,
                            bounds,
                            layout,
                        });
                    },
                    |_, _, _, _| {},
                )
                // Both insets: without them an absolute child sits where it would have flowed,
                // below the line, and every press found the row above (Y6 B1).
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            ),
        )
    }

    /// The area the rows are drawn in. It forgets last frame's rows (the rows below repaint them),
    /// takes the presses, and while a drag is on follows the pointer wherever it goes, also
    /// outside the window's list. `access` finds the selection in the view `entity`.
    pub fn surface<V: 'static>(
        &self,
        id: &'static str,
        entity: Entity<V>,
        text: &TextPreview,
        access: fn(&mut V) -> &mut TextSelect,
        child: impl IntoElement,
    ) -> Stateful<gpui::Div> {
        let hits = Rc::clone(&self.hits);
        let dragging = self.dragging;
        let text_for_listeners = text.clone();
        let for_press = (entity.clone(), text.clone());
        let tracker = canvas(
            move |bounds, _, _| {
                let mut hits = hits.borrow_mut();
                hits.rows.clear();
                hits.area = bounds;
            },
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                let moved = (entity.clone(), text_for_listeners.clone());
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if !phase.capture() {
                        return;
                    }
                    let (entity, text) = &moved;
                    let held = event.pressed_button == Some(MouseButton::Left);
                    entity.update(cx, |view, cx| {
                        let select = access(view);
                        let changed = if held {
                            select.drag(text, event.position)
                        } else {
                            select.release();
                            false
                        };
                        if changed {
                            cx.notify();
                        }
                    });
                });
                let ended = entity.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && event.button == MouseButton::Left {
                        ended.update(cx, |view, cx| {
                            access(view).release();
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .id(id)
            .relative()
            .size_full()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                let (entity, text) = &for_press;
                entity.update(cx, |view, cx| {
                    if access(view).press(text, event) {
                        cx.notify();
                    }
                });
            })
            .child(tracker)
            .child(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(source: &str) -> TextPreview {
        TextPreview::new(source.to_owned(), "UTF-8", false)
    }

    #[test]
    fn a_tab_is_four_displayed_columns_and_a_point_in_it_snaps() {
        let row = "\tab";
        assert_eq!(raw_to_display(row, 1), 4);
        assert_eq!(raw_to_display(row, 3), 6);
        assert_eq!(display_to_raw(row, 0), 0);
        assert_eq!(display_to_raw(row, 1), 0);
        assert_eq!(display_to_raw(row, 2), 1);
        assert_eq!(display_to_raw(row, 4), 1);
        assert_eq!(display_to_raw(row, 5), 2);
        assert_eq!(display_to_raw(row, 99), 3);
    }

    #[test]
    fn display_columns_inside_a_wide_character_land_on_its_start() {
        let row = "aé\u{4e2d}b";
        for raw in [0, 1, 3, 6, 7] {
            assert_eq!(display_to_raw(row, raw), raw);
        }
        assert_eq!(display_to_raw(row, 2), 1);
        assert_eq!(display_to_raw(row, 4), 3);
    }

    #[test]
    fn words_are_runs_of_one_kind_and_stay_on_character_boundaries() {
        let row = "let é\u{e9}_x = 5;";
        assert_eq!(&row[word_at(row, 1)], "let");
        assert_eq!(&row[word_at(row, 3)], " ");
        assert_eq!(&row[word_at(row, 5)], "é\u{e9}_x");
        // Inside the two-byte character: the word it belongs to.
        assert_eq!(&row[word_at(row, 5)], &row[word_at(row, 4)]);
        assert_eq!(&row[word_at(row, row.len())], ";");
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn a_copy_across_rows_keeps_the_line_ends_and_the_tabs() {
        let text = text("one\n\ttwo\nthree");
        let selection = Selection {
            anchor: Pos { row: 0, col: 1 },
            head: Pos { row: 2, col: 2 },
        };
        assert_eq!(
            selected_text(&text, &selection).as_deref(),
            Some("ne\n\ttwo\nth")
        );
        // Backwards is the same text.
        let reversed = Selection {
            anchor: selection.head,
            head: selection.anchor,
        };
        assert_eq!(
            selected_text(&text, &reversed),
            selected_text(&text, &selection)
        );
        assert_eq!(
            selected_text(
                &text,
                &Selection {
                    anchor: selection.anchor,
                    head: selection.anchor
                }
            ),
            None
        );
    }

    #[test]
    fn a_copy_across_the_pieces_of_a_long_line_has_no_line_end_inside() {
        let long = "x".repeat(crate::preview::MAX_LINE_BYTES + 10);
        let text = text(&format!("{long}\nend"));
        assert_eq!(text.row_count(), 3);
        let all = select_all(&text).expect("a selection");
        let copied = selected_text(&text, &all).expect("text");
        assert_eq!(copied, format!("{long}\nend"));
        let across = Selection {
            anchor: Pos {
                row: 0,
                col: crate::preview::MAX_LINE_BYTES - 2,
            },
            head: Pos { row: 1, col: 3 },
        };
        assert_eq!(selected_text(&text, &across).as_deref(), Some("xxxxx"));
    }

    #[test]
    fn a_selection_that_does_not_fit_the_text_copies_nothing() {
        let text = text("ab");
        let outside = Selection {
            anchor: Pos { row: 0, col: 1 },
            head: Pos { row: 5, col: 0 },
        };
        assert_eq!(selected_text(&text, &outside), None);
        let past = Selection {
            anchor: Pos { row: 0, col: 0 },
            head: Pos { row: 0, col: 9 },
        };
        assert_eq!(selected_text(&text, &past), None);
        assert!(select_all(&self::text("")).is_none());
    }

    #[test]
    fn each_row_gets_its_part_of_the_selection() {
        let selection = Selection {
            anchor: Pos { row: 2, col: 3 },
            head: Pos { row: 0, col: 1 },
        };
        assert_eq!(row_part(&selection, 0, 5), Some(1..5));
        assert_eq!(row_part(&selection, 1, 4), Some(0..4));
        assert_eq!(row_part(&selection, 2, 9), Some(0..3));
        assert_eq!(row_part(&selection, 3, 9), None);
        assert_eq!(row_part(&selection, 1, 0), None);
    }

    #[test]
    fn extending_by_words_backwards_keeps_the_pressed_word() {
        let text = text(
            "alpha beta
gamma",
        );
        let select = TextSelect {
            unit: Unit::Word,
            ..TextSelect::default()
        };
        let origin = Pos { row: 0, col: 6 }..Pos { row: 0, col: 10 };
        let before = select.span(&text, Pos { row: 0, col: 1 });
        assert_eq!(before, Pos { row: 0, col: 0 }..Pos { row: 0, col: 5 });
        let flipped = extend(&origin, before);
        assert_eq!(flipped.anchor, origin.end);
        assert_eq!(
            selected_text(&text, &flipped).as_deref(),
            Some("alpha beta")
        );
        let after = select.span(&text, Pos { row: 1, col: 2 });
        let forward = extend(&origin, after);
        assert_eq!(
            selected_text(&text, &forward).as_deref(),
            Some(
                "beta
gamma"
            )
        );
        // Back on the pressed word: just that word.
        let same = extend(&origin, select.span(&text, Pos { row: 0, col: 7 }));
        assert_eq!(selected_text(&text, &same).as_deref(), Some("beta"));
    }
}
