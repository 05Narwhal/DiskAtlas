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

//! One row of the file list, and the column layout it shares with the column header.
//!
//! A row is built only for a visible position, from a borrowed entry; the only allocations are
//! the texts it shows.

use std::collections::HashMap;
use std::ops::Range;

use disk_atlas_lib::fs::NodeKind;
use disk_atlas_lib::mac::SystemItem;
use disk_atlas_lib::mac::bundle;
use disk_atlas_lib::search::kind::classify_entry;
use gpui::{
    AnimationExt, AnyElement, App, Div, ElementId, FontWeight, HighlightStyle, Hsla, IntoElement,
    MouseButton, MouseDownEvent, Pixels, RenderOnce, SharedString, StyledText, Window, div,
    prelude::*, px, svg,
};

use crate::components::sidebar::tooltip;
use crate::components::thumb_spinner::thumb_spinner;
use crate::format;
use crate::state::columns::{Col, ListKind, Widths};
use crate::state::listing::Row;
use crate::state::settings::Settings;
use crate::state::sizes::{LOWER_BOUND_TIP, SizeState, size_text};
use crate::state::thumbnails::Wait;
use crate::theme::colors::label_colour;
use crate::theme::{
    Glyph, Theme, metrics,
    scale::{Density, radius},
};

type Decorate = Box<dyn FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>>;
type MouseDownHandler = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;
type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// The outer box of a row or of the column header: full width, inset from the panel's edges.
pub fn row_frame() -> Div {
    div()
        .flex_none()
        .w_full()
        .h(Density::default().row_height())
        .px(metrics::ROW_INSET)
}

/// The inner box holding the columns, `outline` pixels of border inside its padding.
pub fn columns(outline: Pixels) -> Div {
    div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(metrics::COLUMN_GAP)
        .px(metrics::ROW_PADDING - outline)
}

/// The Name column, `width` wide.
pub fn name_cell(width: Pixels) -> Div {
    div()
        .flex_none()
        .w(width)
        .flex()
        .flex_row()
        .items_center()
        .overflow_hidden()
}

/// The Folder column of search results, `width` wide.
pub fn folder_cell(width: Pixels) -> Div {
    div().flex_none().w(width).truncate()
}

/// A row or header frame that is at least as wide as its columns (`content`): in a list that
/// scrolls sideways the frame grows past the view instead of squeezing them.
pub fn wide_row_frame(content: Pixels) -> Div {
    row_frame().min_w(content + metrics::ROW_INSET * 2. + metrics::ROW_PADDING * 2.)
}

/// What separates the names of a folder path in the Folder column. The listing builds the paths
/// with the same one.
const FOLDER_SEPARATOR: &str = "/";

/// How many fitted paths the cache keeps; a screenful is a few dozen.
const FOLDER_CACHE_CAPACITY: usize = 512;

/// Folder paths already cut to the width of the Folder column, so a repaint at the same width
/// and font size shapes no text.
///
/// Keyed by the path text. It forgets everything when the width or the font size changes, and
/// when it holds [`FOLDER_CACHE_CAPACITY`] paths.
#[derive(Debug, Default)]
pub struct FolderCache {
    /// The width and font size the entries were fitted for.
    fitted_for: Option<(Pixels, Pixels)>,
    entries: HashMap<SharedString, SharedString>,
}

impl FolderCache {
    /// Forgets every path.
    pub fn clear(&mut self) {
        self.fitted_for = None;
        self.entries.clear();
    }

    /// The text of `folder` in a column `width` wide: the path itself when it fits, otherwise
    /// with whole names cut from the middle (see [`format::elide_path_middle`]). Text is
    /// measured with the window's current text style, which is the one the cell inherits.
    /// A column not measured yet (`width` zero) shows the path as it is.
    pub fn fit(&mut self, window: &Window, folder: SharedString, width: Pixels) -> SharedString {
        // A hairline of slack, so a path measured to the exact width is not cut by rounding.
        let available = width - metrics::HAIRLINE;
        if folder.is_empty() || available <= Pixels::ZERO {
            return folder;
        }
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        self.get_or_fit(available, font_size, folder, |folder| {
            let system = window.text_system();
            let measure = |text: &str| {
                if text.is_empty() {
                    return 0.0;
                }
                let width = system
                    .layout_line(text, font_size, &[style.to_run(text.len())], None)
                    .width;
                f32::from(width)
            };
            format::elide_path_middle(folder, FOLDER_SEPARATOR, f32::from(available), measure)
                .into_owned()
        })
    }

    /// The cached text for `folder`, or what `elide` makes of it. `elide` runs only on a miss.
    fn get_or_fit(
        &mut self,
        width: Pixels,
        font_size: Pixels,
        folder: SharedString,
        elide: impl FnOnce(&str) -> String,
    ) -> SharedString {
        if self.fitted_for != Some((width, font_size)) {
            self.entries.clear();
            self.fitted_for = Some((width, font_size));
        }
        if let Some(fitted) = self.entries.get(&folder) {
            return fitted.clone();
        }
        let elided = elide(&folder);
        let fitted = if elided.as_str() == folder.as_ref() {
            folder.clone()
        } else {
            SharedString::from(elided)
        };
        if self.entries.len() >= FOLDER_CACHE_CAPACITY {
            self.entries.clear();
        }
        self.entries.insert(folder, fitted.clone());
        fitted
    }
}

/// The Modified column.
pub fn modified_cell(width: Pixels) -> Div {
    div().flex_shrink().min_w_0().w(width).truncate()
}

/// The Size column, right-aligned.
pub fn size_cell(width: Pixels) -> Div {
    div()
        .flex_shrink()
        .min_w_0()
        .w(width)
        .flex()
        .flex_row()
        .justify_end()
        .whitespace_nowrap()
        .overflow_hidden()
}

/// The text of a Size cell. With a `swap` the old text fades out over the new one fading in.
fn size_content(
    size: Option<SharedString>,
    swap: Option<(SharedString, u64)>,
    position: usize,
    cx: &App,
) -> AnyElement {
    let Some((old, id)) = swap else {
        return div().min_w_0().truncate().children(size).into_any_element();
    };
    let timing = crate::theme::motion::timing_for(
        crate::theme::motion::QUICK,
        crate::theme::motion::reduced(cx),
    );
    let key = (position as u64) << 32 | (id & 0xffff_ffff);
    div()
        .relative()
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .child(old)
                .with_animation(
                    ElementId::from(("size-old", key as usize)),
                    timing.animation(),
                    |old, delta| old.opacity(1.0 - delta),
                ),
        )
        .child(div().children(size).with_animation(
            ElementId::from(("size-new", key as usize)),
            timing.animation(),
            |new, delta| new.opacity(delta),
        ))
        .into_any_element()
}

/// The Resource fork column, right-aligned.
pub fn resource_cell(width: Pixels) -> Div {
    div()
        .flex_shrink()
        .min_w_0()
        .w(width)
        .flex()
        .flex_row()
        .justify_end()
        .whitespace_nowrap()
        .overflow_hidden()
}

/// The Kind column.
pub fn kind_cell(width: Pixels) -> Div {
    div().flex_shrink().min_w_0().w(width).truncate()
}

/// What a drag of a column's right edge carries.
pub struct ResizeColumn;

struct NoGhost;

impl gpui::Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A header cell with a drag handle on its right edge, in the gap after it.
pub fn resizable(
    kind: ListKind,
    column: Col,
    width: Pixels,
    cell: Div,
    layout: gpui::Entity<crate::state::window_layout::WindowLayout>,
    handle_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    line: Hsla,
) -> Div {
    let handle = div()
        .id(("col-resize", column as usize))
        .absolute()
        .top_0()
        .bottom_0()
        .right(-(metrics::COLUMN_GAP * 0.5 + px(4.)))
        .w(px(8.))
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        .child(
            div()
                .absolute()
                .top(px(5.))
                .bottom(px(5.))
                .left(px(3.5))
                .w(px(1.))
                // A hairline at rest, so a person can see where a column ends; the handle's own
                // band lights up under the pointer.
                .bg(line.opacity(0.7))
                .hover(move |style| style.bg(line)),
        )
        .hover(move |style| style.bg(line.opacity(0.45)))
        .on_drag(ResizeColumn, move |_, _, window, cx| {
            let x = f32::from(window.mouse_position().x);
            layout.update(cx, |layout, _| layout.begin_column(kind, column, x));
            cx.new(|_| NoGhost)
        })
        .on_click(handle_click);
    div()
        .flex_none()
        .w(width)
        .relative()
        .child(cell.w_full())
        .child(handle)
}

/// `text` cut to fit `width` in the window's current text style, ending in an ellipsis when it
/// was cut. GPUI's own truncation does not re-measure a cell once it has been laid out, so the
/// text cells cut their own text (X3 item 3, X4 item 25).
fn ellipsize(window: &Window, text: SharedString, width: Pixels) -> SharedString {
    match cut_point(window, &text, width) {
        Some(keep) => SharedString::from(format!("{}\u{2026}", &text[..keep])),
        None => text,
    }
}

/// The first of `candidates` (longest first) that fits `width`; when none does, the last one
/// cut with an ellipsis. A date or size drops to its short form before it would be cut.
fn shortest_fit(window: &Window, candidates: Vec<SharedString>, width: Pixels) -> SharedString {
    let last = candidates.len().saturating_sub(1);
    for (at, text) in candidates.into_iter().enumerate() {
        if at == last || !overflows(window, &text, width) {
            return ellipsize(window, text, width);
        }
    }
    SharedString::default()
}

/// The byte length of the longest prefix of `text` that fits `width` with an ellipsis after it,
/// or `None` when the whole text already fits.
fn cut_point(window: &Window, text: &str, width: Pixels) -> Option<usize> {
    if !overflows(window, text, width) {
        return None;
    }
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let fits = |keep: usize| {
        let candidate = format!("{}\u{2026}", &text[..keep]);
        window
            .text_system()
            .layout_line(
                &candidate,
                font_size,
                &[style.to_run(candidate.len())],
                None,
            )
            .width
            <= width
    };
    // Byte offsets after each character, plus 0: the prefixes to try, widest last.
    let mut cuts = vec![0usize];
    cuts.extend(text.char_indices().map(|(at, c)| at + c.len_utf8()));
    // Largest prefix that fits: binary search over `cuts` (the width grows with the prefix).
    let (mut lo, mut hi) = (0usize, cuts.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(cuts[mid]) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Some(cuts[lo])
}

/// True when `text` drawn in the window's current text style is wider than `width`.
fn overflows(window: &Window, text: &str, width: Pixels) -> bool {
    if text.is_empty() || width <= Pixels::ZERO {
        return false;
    }
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let measured = window
        .text_system()
        .layout_line(text, font_size, &[style.to_run(text.len())], None)
        .width;
    measured > width
}

/// The text of one cell as the width fit measures it.
pub fn fit_width(window: &Window, text: &str) -> f32 {
    let size = window.text_style().font_size.to_pixels(window.rem_size());
    fit_width_at(window, text, size)
}

/// [`fit_width`] at a given size: a handler runs outside the row's text style, so a caller that
/// knows the size the row draws at (a name in the Columns view) says it.
pub fn fit_width_at(window: &Window, text: &str, font_size: Pixels) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let style = window.text_style();
    f32::from(
        window
            .text_system()
            .layout_line(text, font_size, &[style.to_run(text.len())], None)
            .width,
    )
}

/// One entry of the folder, as a list row.
#[derive(IntoElement)]
pub struct FileRow {
    name: SharedString,
    /// Byte ranges of `name` shown in bold: where the search terms matched.
    highlights: Vec<Range<usize>>,
    /// The folder holding the entry. `Some` only in search results, which add the column.
    folder: Option<SharedString>,
    /// The folder's full path when `folder` was cut: shown in a tooltip.
    folder_full: Option<SharedString>,
    widths: Widths,
    modified: Option<SharedString>,
    size: Option<SharedString>,
    /// The size this row showed a moment ago and a counter that keys the cross-fade to the
    /// current one (`r1`/x1 §9: a number changes with a cross-fade).
    size_swap: Option<(SharedString, u64)>,
    /// True when `size` is a folder's lower bound: drawn in the quiet ink, with a tooltip.
    size_bound: bool,
    /// True when `size` is a folder's total so far, still being measured: drawn in the quiet ink.
    size_running: bool,
    /// `None` when the column is not shown; `Some(None)` for a row with no fork to report.
    resource: Option<Option<SharedString>>,
    kind: &'static str,
    glyph: Glyph,
    /// A known folder's own icon, drawn in place of the kind glyph.
    folder_icon: Option<crate::theme::Icon>,
    /// A picture's thumbnail, drawn in place of the glyph.
    thumbnail: Option<std::sync::Arc<gpui::RenderImage>>,
    /// The thumbnail just arrived: it fades in.
    fresh: bool,
    /// The thumbnail is still being made, or has just arrived after a spinner.
    wait: Wait,
    node: u64,
    /// The entry is a package: drawn as one item unless `packages_as_folders` is on.
    package: Option<&'static str>,
    /// The Finder label, 0 to 7.
    label: u8,
    link: bool,
    /// The name as it is being edited in place.
    editing: Option<crate::state::rename::RenameEdit>,
    /// A press anywhere outside the name field while it is open (X9 item 3).
    on_rename_outside: Option<MouseDownHandler>,
    on_rename_pointer: Option<crate::components::text_line::PointerHandler>,
    selected: bool,
    /// The selection is drawn in a neutral fill: the row is in a column that is not the active one.
    quiet: bool,
    cursor: bool,
    /// True for a housekeeping item: drawn quieter.
    system: bool,
    /// Drawn at the housekeeping opacity: a file the picker's chosen filter leaves out.
    dimmed: bool,
    /// Opacity while the dim animates after a filter change (overrides `dimmed`).
    dim_level: Option<f32>,
    /// The list position, which keys the row's element (its hover state).
    position: usize,
    /// How much of the hover fill to draw, `0.0..=1.0`; `None` for a row not under the pointer.
    /// The list owns hover so that only one row fades at a time (`r1-redesign.md` 2.2).
    hover: Option<f32>,
    /// True while the gliding selection plate under the list draws this row's fill.
    under_plate: bool,
    on_mouse_down: Option<MouseDownHandler>,
    /// Last word on the element: the explorer hangs drag and drop on it.
    decorate: Option<Decorate>,
    drag_source: Option<Decorate>,
    on_context_menu: Option<MouseDownHandler>,
    on_hover: Option<HoverHandler>,
    /// A row of the Columns view: the name alone, and a chevron after a folder's name.
    compact: Option<bool>,
}

impl FileRow {
    /// The row for `row` at list `position`; `resource_column` says whether the list shows the
    /// Resource fork column.
    pub fn new(row: &Row<'_>, position: usize, resource_column: bool, local_times: bool) -> Self {
        let entry = &row.entry;
        let browsable = entry.is_browsable();
        Self {
            name: SharedString::from(entry.name.to_owned()),
            highlights: Vec::new(),
            folder: None,
            folder_full: None,
            widths: Widths::default(),
            modified: entry
                .modified
                .map(|time| SharedString::from(format::date_time_on(time, local_times))),
            size: if browsable {
                size_text(row.size)
            } else {
                entry
                    .size
                    .map(|bytes| SharedString::from(format::size(bytes)))
            },
            size_swap: None,
            size_bound: browsable && matches!(row.size, SizeState::AtLeast(_)),
            size_running: browsable && matches!(row.size, SizeState::Running(_)),
            resource: resource_column.then(|| {
                entry
                    .resource_size
                    .filter(|&bytes| bytes > 0)
                    .map(|bytes| SharedString::from(format::size(bytes)))
            }),
            kind: format::kind(entry.name, entry.kind),
            glyph: Glyph::from_class(classify_entry(entry.name, browsable, None)),
            folder_icon: None,
            thumbnail: None,
            fresh: false,
            wait: Wait::None,
            node: entry.node.0,
            package: bundle::is_package(entry.name, entry.kind, entry.flags)
                .then(|| bundle::package_kind(entry.name)),
            label: entry.flags.label(),
            link: entry.kind == NodeKind::Symlink,
            editing: None,
            on_rename_outside: None,
            on_rename_pointer: None,
            selected: row.selected,
            quiet: false,
            cursor: row.cursor,
            system: false,
            dimmed: false,
            dim_level: None,
            position,
            hover: None,
            under_plate: false,
            on_mouse_down: None,
            decorate: None,
            drag_source: None,
            on_context_menu: None,
            on_hover: None,
            compact: None,
        }
    }

    /// Draws the row as one column of the Columns view: only the name (`widths` from
    /// `Widths::name_only`), and a chevron when `folder` is true.
    pub fn compact(mut self, folder: bool) -> Self {
        self.compact = Some(folder);
        self
    }

    /// The column widths of this list.
    pub fn widths(mut self, widths: Widths) -> Self {
        self.widths = widths;
        self
    }

    /// The text of `column` in this row, for fitting the column to its widest value.
    pub fn column_text(&self, column: Col) -> &str {
        match column {
            Col::Name => Some(self.name.as_ref()),
            Col::Folder => self
                .folder_full
                .as_ref()
                .or(self.folder.as_ref())
                .map(|text| text.as_ref()),
            Col::Modified => self.modified.as_ref().map(|text| text.as_ref()),
            Col::Size => self.size.as_ref().map(|text| text.as_ref()),
            Col::Resource => self
                .resource
                .as_ref()
                .and_then(|text| text.as_ref())
                .map(|text| text.as_ref()),
            Col::Kind => Some(self.kind),
        }
        .unwrap_or("")
    }

    /// The text the Size column shows.
    pub fn size_text(&self) -> Option<&SharedString> {
        self.size.as_ref()
    }

    /// Cross-fades from `previous` to the size now shown; `id` keys the animation so each
    /// change plays once.
    pub fn size_swap(mut self, swap: Option<(SharedString, u64)>) -> Self {
        self.size_swap = swap;
        self
    }

    /// Draws a known folder's own icon in place of the kind glyph.
    pub fn folder_icon(mut self, icon: Option<crate::theme::Icon>) -> Self {
        self.folder_icon = icon;
        self
    }

    /// Fades the thumbnail in (it arrived a moment ago).
    pub fn fresh(mut self, fresh: bool) -> Self {
        self.fresh = fresh;
        self
    }

    /// Shows the spinner of a thumbnail on its way.
    pub fn wait(mut self, wait: Wait) -> Self {
        self.wait = wait;
        self
    }

    /// Draws `image` in the icon tile in place of the glyph.
    pub fn thumbnail(mut self, image: Option<std::sync::Arc<gpui::RenderImage>>) -> Self {
        self.thumbnail = image;
        self
    }

    /// Draws the name as an edit field.
    pub fn editing(mut self, edit: Option<crate::state::rename::RenameEdit>) -> Self {
        self.editing = edit;
        self
    }

    /// Draws `amount` of the hover fill (`None`: the row is not under the pointer).
    pub fn hover(mut self, amount: Option<f32>) -> Self {
        self.hover = amount;
        self
    }

    /// Draws the selection neutral instead of in the accent (a column of the Columns view that is
    /// not the active one: Finder greys the path the same way).
    pub fn quiet_selection(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    /// Leaves the selection fill to the gliding plate drawn under the list.
    pub fn under_plate(mut self, under_plate: bool) -> Self {
        self.under_plate = under_plate;
        self
    }

    /// Called when the pointer starts (`true`) or stops (`false`) being over the row.
    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(handler));
        self
    }

    /// Overrides the label colour (0 to 7): Disk Atlas's own label on a host file.
    pub fn label(mut self, colour: u8) -> Self {
        if colour != 0 {
            self.label = colour;
        }
        self
    }

    /// Draws the row at the housekeeping opacity without changing its kind (the picker's filter).
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// An opacity that replaces the dimmed state's, for the fade after a filter change.
    pub fn dim_level(mut self, level: f32) -> Self {
        self.dim_level = Some(level);
        self
    }

    /// Marks the row as a housekeeping item: its Kind column says what it is, and it is drawn at
    /// [`metrics::SYSTEM_ITEM_OPACITY`].
    pub fn system(mut self, item: Option<SystemItem>) -> Self {
        if let Some(item) = item {
            self.kind = item.label();
            self.system = true;
        }
        self
    }

    /// Makes the row a search result: adds the Folder column with `folder` and shows the
    /// `highlights` (byte ranges of the name on character boundaries) in bold.
    pub fn in_results(mut self, folder: SharedString, highlights: Vec<Range<usize>>) -> Self {
        self.folder = Some(folder);
        self.highlights = highlights;
        self
    }

    /// The whole folder path of a result whose Folder cell was cut; shown in a tooltip.
    pub fn folder_full(mut self, full: Option<SharedString>) -> Self {
        self.folder_full = full;
        self
    }

    /// Called on a right press on the row, inset included.
    pub fn on_context_menu(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Box::new(handler));
        self
    }

    /// Runs `decorate` on the finished element (drag source, drop target).
    pub fn decorate(
        mut self,
        decorate: impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> + 'static,
    ) -> Self {
        self.decorate = Some(Box::new(decorate));
        self
    }

    /// Runs `decorate` on the Name column's cell: the drag source. A press on the rest of the row
    /// is left to the marquee (x9 item 19); `state::marquee::in_name_column` is the one rule for the column.
    pub fn drag_source(
        mut self,
        decorate: impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> + 'static,
    ) -> Self {
        self.drag_source = Some(Box::new(decorate));
        self
    }

    /// Called on a press outside the name field while the name is being edited.
    pub fn on_rename_outside(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_rename_outside = Some(Box::new(handler));
        self
    }

    /// Called on a press or drag inside the name field while the name is being edited.
    pub fn on_rename_pointer(
        mut self,
        handler: impl Fn(&crate::components::text_line::FieldPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_rename_pointer = Some(std::rc::Rc::new(handler));
        self
    }

    /// Called on a left press on the row, inset included.
    pub fn on_mouse_down(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mouse_down = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for FileRow {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let settings = cx.try_global::<Settings>();
        let as_folders = settings.is_some_and(|s| s.bool_of("packages_as_folders"));
        let label_dots = settings.is_none_or(|s| s.bool_of("label_dots"));
        if let Some(kind) = self.package
            && !as_folders
        {
            self.glyph = Glyph::Application;
            self.kind = kind;
        }
        let label_dot = label_dots
            .then(|| label_colour(self.label))
            .flatten()
            .map(|colour| {
                div()
                    .flex_none()
                    .size(metrics::LABEL_DOT)
                    .rounded_full()
                    .bg(colour)
                    .border_1()
                    .border_color(colors.line)
            });
        let size_id = self.name.clone();
        let (name_color, other_color, icon_color): (Hsla, Hsla, Hsla) =
            if self.selected && !self.quiet {
                (colors.on_mark, colors.on_mark, colors.on_mark)
            } else {
                (colors.ink, colors.ink2, colors.tint(self.glyph))
            };
        let density = Density::default();
        let icon_size = density.icon_size();
        // A compact row draws the 16 px glyph bare; a taller one sets it on its tile.
        let glyph_size = metrics::ICON.min(icon_size);
        // The cursor gets an outline unless the selection color already marks it.
        let outlined = self.cursor && !self.selected;
        let outline = if outlined {
            metrics::HAIRLINE
        } else {
            Pixels::ZERO
        };

        let mut inner = columns(outline).rounded(radius::row());
        if self.selected {
            if self.quiet {
                inner = inner.bg(colors.line);
            } else if !self.under_plate {
                inner = inner.bg(colors.mark);
            }
        } else if let Some(amount) = self.hover {
            inner = inner.bg(colors.hover.opacity(amount));
        }
        if outlined {
            inner = inner.border(metrics::HAIRLINE).border_color(colors.ink3);
        }

        let widths = self.widths;
        let compact = self.compact;
        let content = if compact.is_some() {
            widths.of(Col::Name)
        } else {
            widths.content(self.folder.is_some(), self.resource.is_some())
        };
        // A name wider than its cell gets its full text in a tooltip after the hover delay.
        // A compact row keeps room after the name for the folder chevron.
        let name_width = if compact.is_some() {
            widths.of(Col::Name)
                - metrics::ROW_PADDING * 2.
                - metrics::COLUMN_GAP
                - metrics::COLUMNS_CHEVRON_ROOM
        } else {
            widths.of(Col::Name)
        };
        let name_room = name_width
            - icon_size
            - metrics::ICON_GAP * 2.
            - if self.label > 0 {
                metrics::LABEL_DOT
            } else {
                Pixels::ZERO
            };
        let name_tip = (self.editing.is_none() && overflows(window, &self.name, name_room))
            .then(|| self.name.clone());
        // GPUI's `truncate()` keeps the first measure of a cell, so the name is cut here to the
        // room it was measured to have (X4 item 25). Not before the first layout, and never
        // while it is being edited.
        let (shown_name, highlights) = match self
            .editing
            .is_none()
            .then(|| cut_point(window, &self.name, name_room))
            .flatten()
        {
            Some(keep) => (
                SharedString::from(format!("{}\u{2026}", &self.name[..keep])),
                self.highlights
                    .iter()
                    .filter(|range| range.start < keep)
                    .map(|range| range.start..range.end.min(keep))
                    .collect::<Vec<_>>(),
            ),
            None => (self.name.clone(), self.highlights.clone()),
        };
        let position = self.position;
        let spinner = thumb_spinner(
            self.wait,
            self.node,
            crate::theme::motion::reduced(cx),
            &colors,
        );
        let mut name = div()
            .id(("row-name", position))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(name_color);
        if let Some(text) = name_tip {
            name = name.tooltip(move |_, cx| tooltip(text.clone(), cx));
        }
        name = if highlights.is_empty() {
            name.child(shown_name)
        } else {
            let bold = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..HighlightStyle::default()
            };
            name.child(
                StyledText::new(shown_name)
                    .with_highlights(highlights.into_iter().map(|range| (range, bold))),
            )
        };
        if self.link {
            name = name.italic();
        }
        // A narrow column keeps the end of a name: the number or the extension is what tells
        // two names apart ("Document number 1 ... .txt"), as in Finder's columns.
        if compact.is_some() && self.editing.is_none() && self.highlights.is_empty() {
            name = div()
                .id(("row-name", position))
                .flex_1()
                .min_w_0()
                .text_color(name_color)
                .child(crate::components::middle_text::file_name(
                    "column-row-name",
                    self.name.clone(),
                ));
            if self.link {
                name = name.italic();
            }
        }
        if let Some(edit) = &self.editing {
            let outside = self.on_rename_outside.take();
            name = div()
                .id(("row-name", position))
                .flex_1()
                .min_w_0()
                .when_some(outside, |name, handler| name.on_mouse_down_out(handler))
                .child(crate::components::rename_text::rename_text(
                    ("row-name-text", position),
                    edit,
                    &colors,
                    crate::theme::motion::reduced(cx),
                    self.selected,
                    true,
                    self.on_rename_pointer.take(),
                ));
        }

        let drag_source = self.drag_source.take();
        let inner = inner
            .child(
                name_cell(name_width)
                    .id(("row-name-cell", position))
                    .gap(metrics::ICON_GAP)
                    .child(
                        div()
                            .flex_none()
                            .relative()
                            .size(icon_size)
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(radius::mark())
                            .when(!self.selected && self.thumbnail.is_none(), |tile| {
                                tile.bg(colors.wash(self.glyph))
                            })
                            .child(match self.thumbnail {
                                Some(image) => {
                                    let picture = gpui::img(gpui::ImageSource::Render(image))
                                        .max_w(icon_size)
                                        .max_h(icon_size)
                                        .object_fit(gpui::ObjectFit::Contain);
                                    if self.fresh {
                                        let timing = crate::theme::motion::timing_for(
                                            crate::theme::motion::QUICK,
                                            crate::theme::motion::reduced(cx),
                                        );
                                        picture
                                            .with_animation(
                                                ElementId::from(("row-thumb", self.position)),
                                                timing.animation(),
                                                |picture, delta| picture.opacity(delta),
                                            )
                                            .into_any_element()
                                    } else {
                                        picture.into_any_element()
                                    }
                                }
                                None => svg()
                                    .path(self.folder_icon.map_or_else(
                                        || self.glyph.path(),
                                        crate::theme::Icon::path,
                                    ))
                                    .flex_none()
                                    .size(glyph_size)
                                    .text_color(icon_color)
                                    .into_any_element(),
                            })
                            // Last, so that it is painted over the icon.
                            .children(spinner),
                    )
                    .children(label_dot)
                    .child(name)
                    .map(|cell| match drag_source {
                        Some(decorate) => decorate(cell),
                        None => cell,
                    }),
            )
            .when(compact == Some(true), |row| {
                row.child(
                    svg()
                        .path(crate::assets::icon::CHEVRON)
                        .flex_none()
                        .w(metrics::COLUMNS_CHEVRON_W)
                        .h(metrics::COLUMNS_CHEVRON_H)
                        .text_color(other_color),
                )
            })
            .children(self.folder.filter(|_| compact.is_none()).map(|folder| {
                let cell = folder_cell(widths.of(Col::Folder))
                    .id(("row-folder", position))
                    .text_color(other_color)
                    .child(folder);
                match self.folder_full {
                    Some(full) => cell.tooltip(move |_, cx| tooltip(full.clone(), cx)),
                    None => cell,
                }
            }))
            .when(compact.is_none(), |row| {
                row.child({
                    let tip = self
                        .modified
                        .clone()
                        .filter(|text| overflows(window, text, widths.of(Col::Modified)));
                    let cell = modified_cell(widths.of(Col::Modified))
                        .id(("row-modified", position))
                        .text_color(other_color)
                        .children(self.modified.map(|text| {
                            let mut forms = vec![text.clone()];
                            forms.extend(
                                format::shorter_dates(&text)
                                    .into_iter()
                                    .map(SharedString::from),
                            );
                            shortest_fit(window, forms, widths.of(Col::Modified))
                        }));
                    match tip {
                        Some(text) => cell.tooltip(move |_, cx| tooltip(text.clone(), cx)),
                        None => cell,
                    }
                })
                .child({
                    let size_text = self.size.clone().map(|text| {
                        let mut forms = vec![text.clone()];
                        forms.extend(format::shorter_size(&text).map(SharedString::from));
                        shortest_fit(window, forms, widths.of(Col::Size))
                    });
                    if self.size_bound {
                        let tip = SharedString::new_static(LOWER_BOUND_TIP);
                        let quiet = if self.selected {
                            other_color
                        } else {
                            colors.ink3
                        };
                        size_cell(widths.of(Col::Size))
                            .id((ElementId::from("size-bound"), size_id))
                            .text_color(quiet)
                            .tooltip(move |_, cx| tooltip(tip.clone(), cx))
                            .child(size_content(
                                size_text.clone(),
                                self.size_swap.clone(),
                                self.position,
                                cx,
                            ))
                            .into_any_element()
                    } else if self.size_running {
                        // A total still growing: quiet, with no tooltip.
                        let quiet = if self.selected {
                            other_color
                        } else {
                            colors.ink3
                        };
                        size_cell(widths.of(Col::Size))
                            .text_color(quiet)
                            .child(size_content(
                                size_text.clone(),
                                self.size_swap.clone(),
                                self.position,
                                cx,
                            ))
                            .into_any_element()
                    } else {
                        size_cell(widths.of(Col::Size))
                            .text_color(other_color)
                            .child(size_content(
                                size_text.clone(),
                                self.size_swap.clone(),
                                self.position,
                                cx,
                            ))
                            .into_any_element()
                    }
                })
                .children(self.resource.map(|text| {
                    resource_cell(widths.of(Col::Resource))
                        .text_color(other_color)
                        .children(text)
                }))
                .child({
                    let kind = self.kind;
                    let tip = overflows(window, kind, widths.of(Col::Kind));
                    let cell = kind_cell(widths.of(Col::Kind))
                        .id(("row-kind", position))
                        .text_color(other_color)
                        .child(ellipsize(
                            window,
                            SharedString::new_static(kind),
                            widths.of(Col::Kind),
                        ));
                    if tip {
                        cell.tooltip(move |_, cx| tooltip(SharedString::new_static(kind), cx))
                    } else {
                        cell
                    }
                })
            });

        let inner = match self.dim_level {
            Some(level) => inner.opacity(level),
            None if self.system || self.dimmed => inner.opacity(metrics::SYSTEM_ITEM_OPACITY),
            None => inner,
        };
        let mut frame = wide_row_frame(content)
            .id(("file-row", self.position))
            .child(inner);
        if let Some(handler) = self.on_hover {
            frame = frame.on_hover(handler);
        }
        if let Some(handler) = self.on_mouse_down {
            frame = frame.on_mouse_down(MouseButton::Left, handler);
        }
        if let Some(handler) = self.on_context_menu {
            frame = frame.on_mouse_down(MouseButton::Right, handler);
        }
        match self.decorate {
            Some(decorate) => decorate(frame),
            None => frame,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui::px;

    use super::*;

    fn cut(text: &str) -> String {
        text.replace("middle/", "")
    }

    #[test]
    fn a_repeated_path_at_the_same_width_is_not_fitted_again() {
        let mut cache = FolderCache::default();
        let calls = Cell::new(0);
        let fit = |cache: &mut FolderCache, width| {
            cache.get_or_fit(width, px(13.), "a/middle/b".into(), |text| {
                calls.set(calls.get() + 1);
                cut(text)
            })
        };
        assert_eq!(fit(&mut cache, px(100.)), "a/b");
        assert_eq!(fit(&mut cache, px(100.)), "a/b");
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_new_width_or_font_size_fits_again() {
        let mut cache = FolderCache::default();
        let calls = Cell::new(0);
        let mut fit = |width, size| {
            cache.get_or_fit(width, size, "a/middle/b".into(), |text| {
                calls.set(calls.get() + 1);
                cut(text)
            })
        };
        fit(px(100.), px(13.));
        fit(px(90.), px(13.));
        fit(px(90.), px(14.));
        fit(px(90.), px(14.));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn a_path_that_fits_comes_back_as_the_same_shared_text() {
        let mut cache = FolderCache::default();
        let path = SharedString::from("a/b");
        let fitted = cache.get_or_fit(px(100.), px(13.), path.clone(), |text| text.to_owned());
        assert_eq!(fitted, path);
        assert!(std::ptr::eq(fitted.as_ref(), path.as_ref()));
    }

    #[test]
    fn the_cache_is_bounded() {
        let mut cache = FolderCache::default();
        for index in 0..FOLDER_CACHE_CAPACITY * 3 {
            let path = SharedString::from(format!("volume/{index}/leaf"));
            cache.get_or_fit(px(100.), px(13.), path, |text| text.to_owned());
        }
        assert!(cache.entries.len() <= FOLDER_CACHE_CAPACITY);
    }

    #[test]
    fn clear_forgets_everything() {
        let mut cache = FolderCache::default();
        cache.get_or_fit(px(100.), px(13.), "a/b".into(), |text| text.to_owned());
        cache.clear();
        assert!(cache.entries.is_empty());
    }
}
