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

//! Widths of the file list's resizable columns (X2 L4, item 24).
//!
//! Saved per kind of list as `columns.<kind>.<column>` (a family key of the settings file), as the
//! default a new window starts with. Each window keeps its own widths in a [`ColumnLayout`] (Y2 L1,
//! item 19): a drag in one window never moves another.
//!
//! The explorer reports how much room the row leaves the resizable columns ([`ColumnLayout::set_room`]). The
//! widths handed out never add up to more than that, so a narrow pane shrinks the columns (not
//! below [`MIN_WIDTH`]) instead of pushing them off the right edge, and a divider drag stops
//! where the Name column would fall below its own minimum (X4 item 23).

use gpui::{Pixels, px};

use crate::state::settings::Settings;

/// The kinds of list that keep their own widths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Host,
    Disk,
    Results,
}

impl ListKind {
    fn key(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Disk => "disk",
            Self::Results => "results",
        }
    }
}

/// The columns that can be resized. Name and Folder take what is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Modified,
    Size,
    Resource,
    Kind,
}

/// The narrowest any resizable column is dragged to.
pub const MIN_WIDTH: f32 = 48.;
/// The widest.
pub const MAX_WIDTH: f32 = 640.;

impl Col {
    fn key(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Size => "size",
            Self::Resource => "resource",
            Self::Kind => "kind",
        }
    }

    /// The width before anything is saved.
    pub fn default_width(self) -> f32 {
        match self {
            Self::Modified => 128.,
            Self::Size => 96.,
            Self::Resource => 84.,
            Self::Kind => 180.,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The widths of the four resizable columns of one list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Widths([f32; 4]);

impl Default for Widths {
    fn default() -> Self {
        Self([
            Col::Modified.default_width(),
            Col::Size.default_width(),
            Col::Resource.default_width(),
            Col::Kind.default_width(),
        ])
    }
}

impl Widths {
    pub fn of(&self, column: Col) -> Pixels {
        px(self.0[column.index()])
    }

    /// The sum of the columns `room` counts.
    fn total(&self, room: Room) -> f32 {
        ALL.iter()
            .filter(|column| room.counts(**column))
            .map(|column| self.0[column.index()])
            .sum()
    }

    /// These widths squeezed into `room`: when they add up to more, every counted column gives
    /// up the same share of what it has above [`MIN_WIDTH`]; see below for when even that is not enough.
    fn fitted(mut self, room: Room) -> Self {
        let total = self.total(room);
        let headroom: f32 = ALL
            .iter()
            .filter(|column| room.counts(**column))
            .map(|column| self.0[column.index()] - MIN_WIDTH)
            .sum();
        let excess = total - room.available;
        if excess <= 0. {
            return self;
        }
        // Past the minimums there is no room even for them: every column takes an equal share
        // of what is left, narrower than a column is ever dragged, so each still cuts its own
        // text to the width it really has.
        let counted = ALL.iter().filter(|column| room.counts(**column)).count() as f32;
        let keep = if excess >= headroom {
            None
        } else {
            Some(1. - excess / headroom)
        };
        for column in ALL {
            if room.counts(column) {
                let width = &mut self.0[column.index()];
                *width = match keep {
                    Some(keep) => MIN_WIDTH + (*width - MIN_WIDTH) * keep,
                    None => room.available / counted,
                };
            }
        }
        self
    }

    fn set(&mut self, column: Col, width: f32) {
        self.0[column.index()] = clamp(width, column);
    }
}

const ALL: [Col; 4] = [Col::Modified, Col::Size, Col::Resource, Col::Kind];

/// What the row leaves the resizable columns, as the explorer measured it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// Pixels for all the shown resizable columns together (their gaps already taken out).
    available: f32,
    /// Whether the Resource fork column is shown.
    resource: bool,
}

impl Room {
    /// The room in a row `content` pixels wide (inside its padding), with the Name column (and,
    /// in results, the Folder column) kept at their minimums and the gap between every column taken out.
    pub fn new(content: f32, in_results: bool, resource: bool) -> Self {
        let shown = 3 + usize::from(resource) + 1 + usize::from(in_results);
        let flexible = f32::from(crate::theme::metrics::COLUMN_NAME_MIN)
            + if in_results {
                f32::from(crate::theme::metrics::COLUMN_FOLDER_MIN)
            } else {
                0.
            };
        let gaps = f32::from(crate::theme::metrics::COLUMN_GAP) * (shown - 1) as f32;
        Self {
            available: (content - flexible - gaps).max(0.),
            resource,
        }
    }

    fn counts(self, column: Col) -> bool {
        column != Col::Resource || self.resource
    }
}

/// A saved or dragged width in range; the default for text that is not a finite number.
pub fn parse(text: Option<&str>, column: Col) -> f32 {
    text.and_then(|text| text.trim().parse::<f32>().ok())
        .filter(|width| width.is_finite())
        .map_or(column.default_width(), |width| clamp(width, column))
}

fn clamp(width: f32, column: Col) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_WIDTH, MAX_WIDTH)
    } else {
        column.default_width()
    }
}

fn setting_key(kind: ListKind, column: Col) -> String {
    format!("columns.{}.{}", kind.key(), column.key())
}

/// A column's divider being dragged: where the drag began, the pointer's x and the width then.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
    kind: ListKind,
    column: Col,
    anchor: (f32, f32),
}

/// One window's column widths (Y2 L1, item 19): the widths of the three lists, the room the
/// explorer measured, and the drag under way. The settings hold only the defaults for new windows.
#[derive(Debug, Clone, Default)]
pub struct ColumnLayout {
    lists: [Widths; 3],
    room: Option<Room>,
    drag: Option<Drag>,
}

/// A width to save as the default for new windows: the family key and its text (`None` removes it).
pub type ColumnWrite = (String, Option<String>);

impl ColumnLayout {
    /// The widths the settings hold now: what a window opened now starts with.
    pub fn from_settings(settings: &Settings) -> Self {
        let mut layout = Self::default();
        for kind in KINDS {
            for column in ALL {
                let text = settings.dynamic(&setting_key(kind, column));
                layout.lists[kind as usize].set(column, parse(text, column));
            }
        }
        layout
    }

    /// The widths of the list of `kind` now, squeezed into the room.
    pub fn widths(&self, kind: ListKind) -> Widths {
        let widths = self.lists[kind as usize];
        match self.room {
            Some(room) => widths.fitted(room),
            None => widths,
        }
    }

    /// The widest `column` of `kind` can be dragged to: what the others leave of the room.
    fn widest(&self, kind: ListKind, column: Col) -> f32 {
        let Some(room) = self.room else {
            return MAX_WIDTH;
        };
        let fitted = self.lists[kind as usize].fitted(room);
        let others = fitted.total(room) - fitted.0[column.index()];
        (room.available - others).clamp(MIN_WIDTH, MAX_WIDTH)
    }

    /// The explorer's measure of the room for the columns now. Not set before the first layout,
    /// and the widths are then unconstrained. True when it changed.
    pub fn set_room(&mut self, room: Room) -> bool {
        if self.room == Some(room) {
            return false;
        }
        self.room = Some(room);
        true
    }

    /// A drag of the left edge of `column` starts with the pointer at `x`. The width it starts
    /// from is the one on screen (squeezed into the room).
    pub fn begin(&mut self, kind: ListKind, column: Col, x: f32) {
        let width = f32::from(self.widths(kind).of(column));
        self.lists[kind as usize].set(column, width);
        self.drag = Some(Drag {
            kind,
            column,
            anchor: (x, width),
        });
    }

    /// The pointer is at `x`: the column grows as its left edge moves left. True when the width
    /// changed.
    pub fn follow(&mut self, x: f32) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        let (start, width) = drag.anchor;
        let room_for = self.widest(drag.kind, drag.column);
        let next = clamp(width - (x - start), drag.column).min(room_for);
        let list = &mut self.lists[drag.kind as usize];
        let changed = list.0[drag.column.index()] != next;
        list.0[drag.column.index()] = next;
        changed
    }

    /// The drag is over: the width to save as the default, if one was under way.
    pub fn end(&mut self) -> Option<ColumnWrite> {
        let drag = self.drag.take()?;
        Some(self.write_of(drag.kind, drag.column))
    }

    /// Sets a width at once (the double click that fits a column) and gives what to save.
    pub fn set_now(&mut self, kind: ListKind, column: Col, width: f32) -> ColumnWrite {
        self.lists[kind as usize].set(column, width);
        self.write_of(kind, column)
    }

    fn write_of(&self, kind: ListKind, column: Col) -> ColumnWrite {
        let width = self.lists[kind as usize].0[column.index()];
        let value = if (width - column.default_width()).abs() < 0.5 {
            None
        } else {
            Some(format!("{width:.0}"))
        };
        (setting_key(kind, column), value)
    }
}

const KINDS: [ListKind; 3] = [ListKind::Host, ListKind::Disk, ListKind::Results];

/// The width a double click fits `column` to, given the widest text drawn (0 when none was). A
/// column with nothing in it (Kind on a Mac disk) goes back to its default instead of being saved
/// at the minimum, where it stayed narrow for good (X9 item 7).
pub fn fit_target(widest: f32, column: Col) -> f32 {
    if widest > 0. {
        widest.ceil() + 2.
    } else {
        column.default_width()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_text_falls_back_and_values_clamp() {
        assert_eq!(parse(None, Col::Size), 96.);
        assert_eq!(parse(Some("200"), Col::Size), 200.);
        assert_eq!(parse(Some("3"), Col::Size), MIN_WIDTH);
        assert_eq!(parse(Some("1e30"), Col::Size), MAX_WIDTH);
        assert_eq!(parse(Some("NaN"), Col::Kind), 180.);
        assert_eq!(parse(Some("-inf"), Col::Kind), 180.);
        assert_eq!(parse(Some("wide"), Col::Modified), 128.);
    }

    #[test]
    fn a_narrow_row_squeezes_the_columns_and_never_below_the_minimum() {
        let room = Room {
            available: 300.,
            resource: false,
        };
        let squeezed = Widths::default().fitted(room);
        let total = squeezed.total(room);
        assert!((total - 300.).abs() < 0.01, "{total}");
        for column in [Col::Modified, Col::Size, Col::Kind] {
            assert!(f32::from(squeezed.of(column)) >= MIN_WIDTH);
        }
        // Wider than the columns need: nothing changes.
        let roomy = Room {
            available: 900.,
            resource: false,
        };
        assert_eq!(Widths::default().fitted(roomy), Widths::default());
        // Too narrow for even the minimums: an equal share of what there is.
        let tiny = Room {
            available: 60.,
            resource: true,
        };
        let shared = Widths::default().fitted(tiny);
        assert_eq!(shared.of(Col::Size), px(15.));
    }

    #[test]
    fn fitting_an_empty_column_restores_its_default() {
        assert_eq!(fit_target(0., Col::Kind), 180.);
        assert_eq!(fit_target(40.2, Col::Kind), 43.);
    }

    #[test]
    fn keys_are_family_keys() {
        assert_eq!(
            setting_key(ListKind::Results, Col::Resource),
            "columns.results.resource"
        );
    }
}
