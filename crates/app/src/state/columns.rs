//! Widths of the file list's columns (X2 L4, item 24; Y2 L2, item 21).
//!
//! Saved per kind of list as `columns.<kind>.<column>` (a family key of the settings file), as the
//! default a new window starts with. Each window keeps its own widths in a [`ColumnLayout`] (Y2 L1,
//! item 19): a drag in one window never moves another.
//!
//! Explorer's model (Y2 L2): every column, Name and Folder included, has its own width. The
//! divider on a column's right edge resizes that column only; the columns after it keep their
//! widths and move with it, and the total may be wider than the view (the list then scrolls
//! sideways). A column stops at [`MIN_WIDTH`]. This replaces X4's squeeze of every column into the
//! row, which made a divider change the wrong column and stretch the Name column instead.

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

/// The resizable columns, in the order they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Name,
    /// Search results only.
    Folder,
    Modified,
    Size,
    Resource,
    Kind,
}

/// The narrowest any column is dragged to.
pub const MIN_WIDTH: f32 = 40.;
/// The widest a Modified, Size, Resource or Kind column is.
pub const MAX_WIDTH: f32 = 640.;
/// The widest a Name or Folder column is.
pub const MAX_TEXT_WIDTH: f32 = 2000.;

impl Col {
    fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Folder => "folder",
            Self::Modified => "modified",
            Self::Size => "size",
            Self::Resource => "resource",
            Self::Kind => "kind",
        }
    }

    /// The width before anything is saved.
    pub fn default_width(self) -> f32 {
        match self {
            Self::Name => 320.,
            Self::Folder => 280.,
            Self::Modified => 128.,
            Self::Size => 96.,
            Self::Resource => 84.,
            Self::Kind => 180.,
        }
    }

    fn max_width(self) -> f32 {
        match self {
            Self::Name | Self::Folder => MAX_TEXT_WIDTH,
            _ => MAX_WIDTH,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

const ALL: [Col; 6] = [
    Col::Name,
    Col::Folder,
    Col::Modified,
    Col::Size,
    Col::Resource,
    Col::Kind,
];

/// The widths of the columns of one list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Widths([f32; 6]);

impl Default for Widths {
    fn default() -> Self {
        Self(ALL.map(Col::default_width))
    }
}

impl Widths {
    pub fn of(&self, column: Col) -> Pixels {
        px(self.0[column.index()])
    }

    /// The width of the columns shown and the gaps between them: how wide a row's content is.
    pub fn content(&self, in_results: bool, resource: bool) -> Pixels {
        let (count, sum) = ALL
            .iter()
            .filter(|c| shows(**c, in_results, resource))
            .fold((0usize, 0f32), |(n, w), c| (n + 1, w + self.0[c.index()]));
        px(sum + f32::from(crate::theme::metrics::COLUMN_GAP) * count.saturating_sub(1) as f32)
    }

    /// Widths for a row that shows only its name, `width` wide (a column of the Columns view).
    #[expect(
        dead_code,
        reason = "the Columns view that uses it is the rest of Y4 U5"
    )]
    pub fn name_only(width: f32) -> Self {
        let mut widths = Self::default();
        widths.0[Col::Name.index()] = width.max(1.0);
        widths
    }

    fn set(&mut self, column: Col, width: f32) {
        self.0[column.index()] = clamp(width, column);
    }
}

fn shows(column: Col, in_results: bool, resource: bool) -> bool {
    match column {
        Col::Folder => in_results,
        Col::Resource => resource,
        _ => true,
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
        width.clamp(MIN_WIDTH, column.max_width())
    } else {
        column.default_width()
    }
}

fn setting_key(kind: ListKind, column: Col) -> String {
    format!("columns.{}.{}", kind.key(), column.key())
}

/// A column's divider being dragged: where the drag began (the pointer's x and the width then).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
    kind: ListKind,
    column: Col,
    anchor: (f32, f32),
}

/// One window's column widths (Y2 L1, item 19): the widths of the three lists and the drag under way. The settings hold only the defaults for new windows.
#[derive(Debug, Clone, Default)]
pub struct ColumnLayout {
    lists: [Widths; 3],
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

    /// The widths of the list of `kind` now.
    pub fn widths(&self, kind: ListKind) -> Widths {
        self.lists[kind as usize]
    }

    /// A drag of the right edge of `column` starts with the pointer at `x`.
    pub fn begin(&mut self, kind: ListKind, column: Col, x: f32) {
        let width = self.lists[kind as usize].0[column.index()];
        self.drag = Some(Drag {
            kind,
            column,
            anchor: (x, width),
        });
    }

    /// The pointer is at `x`: the column grows as its right edge moves right and no other column
    /// changes. True when the width changed.
    pub fn follow(&mut self, x: f32) -> bool {
        let Some(drag) = self.drag.filter(|_| x.is_finite()) else {
            return false;
        };
        let (start, width) = drag.anchor;
        let next = clamp(width + (x - start), drag.column);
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

/// The width a double click fits `column` to, given the widest content drawn (0 when none was). A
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
        assert_eq!(parse(Some("1e30"), Col::Name), MAX_TEXT_WIDTH);
        assert_eq!(parse(Some("NaN"), Col::Kind), 180.);
        assert_eq!(parse(Some("-inf"), Col::Kind), 180.);
        assert_eq!(parse(Some("wide"), Col::Modified), 128.);
    }

    #[test]
    fn a_right_edge_drag_resizes_that_column_only() {
        let mut layout = ColumnLayout::default();
        let before = layout.widths(ListKind::Host);
        layout.begin(ListKind::Host, Col::Size, 500.);
        assert!(layout.follow(530.));
        let after = layout.widths(ListKind::Host);
        assert_eq!(after.of(Col::Size), px(126.));
        // Every other column keeps its width; the ones after it move by the same 30.
        for column in [Col::Name, Col::Modified, Col::Resource, Col::Kind] {
            assert_eq!(after.of(column), before.of(column));
        }
        let start = |w: &Widths, column: Col| {
            let mut x = 0.;
            for c in ALL {
                if c == column {
                    return x;
                }
                if shows(c, false, false) {
                    x += f32::from(w.of(c)) + f32::from(crate::theme::metrics::COLUMN_GAP);
                }
            }
            x
        };
        assert_eq!(start(&after, Col::Kind) - start(&before, Col::Kind), 30.);
        assert_eq!(start(&after, Col::Size), start(&before, Col::Size));
        // Dragging left shrinks it back: the direction is the pointer's.
        assert!(layout.follow(500.));
        assert_eq!(layout.widths(ListKind::Host), before);
        // Another list is untouched.
        assert_eq!(layout.widths(ListKind::Disk), before);
    }

    #[test]
    fn the_total_may_exceed_any_view() {
        let mut layout = ColumnLayout::default();
        layout.begin(ListKind::Results, Col::Name, 0.);
        layout.follow(5000.);
        layout.begin(ListKind::Results, Col::Folder, 0.);
        layout.follow(5000.);
        let widths = layout.widths(ListKind::Results);
        assert_eq!(widths.of(Col::Name), px(MAX_TEXT_WIDTH));
        assert!(f32::from(widths.content(true, true)) > 4000.);
        // Columns that are not shown are not counted.
        assert!(widths.content(false, false) < widths.content(true, true));
    }

    #[test]
    fn a_drag_stops_at_the_minimum_and_hostile_pointers_do_nothing() {
        let mut layout = ColumnLayout::default();
        layout.begin(ListKind::Host, Col::Kind, 400.);
        layout.follow(-9000.);
        assert_eq!(layout.widths(ListKind::Host).of(Col::Kind), px(MIN_WIDTH));
        let before = layout.widths(ListKind::Host);
        layout.follow(f32::NAN);
        assert_eq!(layout.widths(ListKind::Host), before);
        layout.follow(f32::INFINITY);
        assert_eq!(layout.widths(ListKind::Host), before);
        // No drag under way: nothing follows.
        assert!(!ColumnLayout::default().follow(10.));
    }

    #[test]
    fn the_name_column_is_saved_and_read_back() {
        let mut layout = ColumnLayout::default();
        layout.begin(ListKind::Host, Col::Name, 100.);
        layout.follow(250.);
        let (key, value) = layout.end().expect("a drag was under way");
        assert_eq!(key, "columns.host.name");
        assert_eq!(value.as_deref(), Some("470"));
        assert_eq!(parse(value.as_deref(), Col::Name), 470.);
        assert_eq!(fit_target(200.2, Col::Name), 203.);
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
