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

//! The data and the rules of the second step of the conflict dialog (Y2 D3, item 24):
//! "Which files do you want to keep?". One row per clashing file, two columns, a checkbox in
//! each. The modal draws it ([`super::modal`]); this file holds what can be tested without a
//! window: what each combination of ticks means, the header boxes, "Skip N files with the same
//! date and size", and the keyboard cursor.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::SharedString;

use crate::ops::Conflict;

/// One side of a clash, as the dialog shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub size: SharedString,
    pub date: SharedString,
}

/// A file that exists in both places.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: SharedString,
    pub incoming: Side,
    pub existing: Side,
    /// Same size and modified time on both sides.
    pub same: bool,
    /// Where each side is on disk, for its thumbnail; `None` for a folder.
    pub incoming_path: Option<PathBuf>,
    pub existing_path: Option<PathBuf>,
}

/// What the second step is asked to show, and where it leaves the answer.
#[derive(Clone)]
pub struct Chooser {
    /// The folder the files come from, for the left column's title.
    pub source: SharedString,
    /// The destination folder, for the right column's title.
    pub dest: SharedString,
    pub rows: Arc<Vec<Row>>,
    /// Filled when Continue is chosen: `(keep the incoming file, keep the existing one)` per row.
    pub result: Arc<Mutex<Vec<(bool, bool)>>>,
}

/// The first line of step 1: "Copying 3 items from A to B".
pub fn heading(moving: bool, items: usize, source: &str, dest: &str) -> String {
    format!(
        "{} {items} {} from {source} to {dest}",
        if moving { "Moving" } else { "Copying" },
        if items == 1 { "item" } else { "items" },
    )
}

/// The second line of step 1: how many files have the same names.
pub fn same_names(files: usize) -> String {
    if files == 1 {
        "The destination has 1 file with the same name".to_owned()
    } else {
        format!("The destination has {files} files with the same names")
    }
}

/// What the ticks of one row mean.
pub fn verdict(ticks: (bool, bool)) -> Conflict {
    match ticks {
        // Only the incoming file: it takes the place of the other.
        (true, false) => Conflict::Replace,
        // Both: the incoming one gets " (2)".
        (true, true) => Conflict::KeepBoth,
        // Only the existing one, or neither: nothing is written.
        (false, _) => Conflict::Skip,
    }
}

/// The ticks of every row, and the rules that act on a whole column.
#[derive(Clone, Debug, PartialEq)]
pub struct Picks {
    ticks: Vec<(bool, bool)>,
    same: Vec<bool>,
}

impl Picks {
    /// Nothing ticked; `same[i]` is true for a row whose two files match in size and date.
    pub fn new(same: Vec<bool>) -> Self {
        Self {
            ticks: vec![(false, false); same.len()],
            same,
        }
    }

    pub fn len(&self) -> usize {
        self.ticks.len()
    }

    pub fn ticks(&self) -> &[(bool, bool)] {
        &self.ticks
    }

    pub fn get(&self, row: usize, column: usize) -> bool {
        self.ticks
            .get(row)
            .is_some_and(|ticks| if column == 0 { ticks.0 } else { ticks.1 })
    }

    pub fn toggle(&mut self, row: usize, column: usize) {
        if let Some(ticks) = self.ticks.get_mut(row) {
            if column == 0 {
                ticks.0 = !ticks.0;
            } else {
                ticks.1 = !ticks.1;
            }
        }
    }

    /// True when every row has `column` ticked (the header box is on).
    pub fn column_on(&self, column: usize) -> bool {
        !self.ticks.is_empty() && (0..self.ticks.len()).all(|row| self.get(row, column))
    }

    /// The header box: ticks the whole column, or clears it when it was all ticked.
    pub fn toggle_column(&mut self, column: usize) {
        let value = !self.column_on(column);
        for ticks in &mut self.ticks {
            if column == 0 {
                ticks.0 = value;
            } else {
                ticks.1 = value;
            }
        }
    }

    /// How many rows have matching files.
    pub fn same_count(&self) -> usize {
        self.same.iter().filter(|&&same| same).count()
    }

    /// True when every matching row keeps only the existing file.
    pub fn same_skipped(&self) -> bool {
        self.same_count() > 0
            && self
                .ticks
                .iter()
                .zip(&self.same)
                .filter(|(_, same)| **same)
                .all(|(ticks, _)| *ticks == (false, true))
    }

    /// "Skip N files with the same date and size": those rows keep the existing file only; again,
    /// and they are cleared.
    pub fn toggle_same(&mut self) {
        let on = !self.same_skipped();
        for (ticks, _) in self
            .ticks
            .iter_mut()
            .zip(&self.same)
            .filter(|(_, same)| **same)
        {
            *ticks = if on { (false, true) } else { (false, false) };
        }
    }

    /// Continue needs a decision: at least one box ticked.
    pub fn any(&self) -> bool {
        self.ticks.iter().any(|ticks| ticks.0 || ticks.1)
    }
}

/// A key the cursor of the grid answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
}

/// The cursor after `key`: `(row, column)`, where row `-1` is the header's boxes. It stops at the
/// edges.
pub fn step(cursor: (isize, usize), key: Move, rows: usize) -> (isize, usize) {
    let last = isize::try_from(rows).unwrap_or(isize::MAX) - 1;
    let (row, column) = cursor;
    match key {
        Move::Up => ((row - 1).max(-1), column),
        Move::Down => ((row + 1).min(last), column),
        Move::Left => (row, 0),
        Move::Right => (row, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_step_reads_like_windows() {
        assert_eq!(
            heading(false, 3, "src", "dst"),
            "Copying 3 items from src to dst"
        );
        assert_eq!(heading(true, 1, "a", "b"), "Moving 1 item from a to b");
        assert_eq!(
            same_names(1),
            "The destination has 1 file with the same name"
        );
        assert_eq!(
            same_names(4),
            "The destination has 4 files with the same names"
        );
    }

    #[test]
    fn what_the_ticks_mean() {
        assert_eq!(verdict((true, false)), Conflict::Replace);
        assert_eq!(verdict((false, true)), Conflict::Skip);
        assert_eq!(verdict((true, true)), Conflict::KeepBoth);
        assert_eq!(verdict((false, false)), Conflict::Skip);
    }

    #[test]
    fn the_header_box_ticks_a_whole_column_and_clears_it_again() {
        let mut picks = Picks::new(vec![false; 3]);
        picks.toggle(1, 0);
        assert!(!picks.column_on(0));
        picks.toggle_column(0);
        assert!(picks.column_on(0) && !picks.column_on(1));
        picks.toggle_column(0);
        assert!(!picks.any());
        // An empty list never has a header box on.
        assert!(!Picks::new(Vec::new()).column_on(0));
    }

    #[test]
    fn skip_same_keeps_the_existing_file_of_matching_rows_only() {
        let mut picks = Picks::new(vec![true, false, true]);
        picks.toggle(0, 0);
        picks.toggle(1, 0);
        picks.toggle_same();
        assert_eq!(picks.ticks(), [(false, true), (true, false), (false, true)]);
        assert!(picks.same_skipped());
        picks.toggle_same();
        assert_eq!(
            picks.ticks(),
            [(false, false), (true, false), (false, false)]
        );
        assert_eq!(Picks::new(vec![false; 2]).same_count(), 0);
        assert!(!Picks::new(vec![false; 2]).same_skipped());
    }

    #[test]
    fn the_cursor_stops_at_the_edges_and_the_header() {
        assert_eq!(step((0, 0), Move::Up, 3), (-1, 0));
        assert_eq!(step((-1, 0), Move::Up, 3), (-1, 0));
        assert_eq!(step((2, 1), Move::Down, 3), (2, 1));
        assert_eq!(step((0, 1), Move::Left, 3), (0, 0));
        assert_eq!(step((-1, 0), Move::Right, 3), (-1, 1));
        assert_eq!(step((-1, 0), Move::Down, 0), (-1, 0));
    }
}
