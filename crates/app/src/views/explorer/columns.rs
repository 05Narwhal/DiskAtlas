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

//! How the folder shown is presented: as a list, as icons, as the space map (`r1-redesign.md` 3.5), or as

//! The Columns view of the explorer (`design/y4-app.md` §11, "Changes during build" U5).
//!
//! One column per folder level of the window's location, then the contents of the selected
//! folder or the preview of the selected file. The explorer's own listing is the active column
//! (the last crumb), so selection, menus, rename, paste, drag and drop, the status bar and the
//! Details pane work as in the list. The columns to its left and the one to its right are drawn
//! from private listings on private navigations, kept in a small pool by folder so that a step
//! in either direction finds the column it moves to already read.

use gpui::{ScrollHandle, Stateful};

use super::*;
use crate::components::details::Details;
use crate::components::h_scrollbar::HScrollbar;
use crate::state::column_strip::{self, ColumnWidths};
use crate::state::columns::Widths;
use crate::state::navigation::{Location, Navigation};
use crate::theme::motion::Tween;

/// How many private listings are kept for a moment: a screenful of columns and a few steps back.
const POOL_LIMIT: usize = 10;

/// The most names a double click on a handle measures to fit a column.
const FIT_ROWS: usize = 3000;

/// One column drawn from a listing of its own.
pub(super) struct PrivateCol {
    location: Location,
    listing: Entity<Listing>,
    /// Keeps the navigation the listing follows alive.
    _nav: Entity<Navigation>,
    scroll: UniformListScrollHandle,
    /// The row to show selected: the folder the next column belongs to.
    highlight: Option<SharedString>,
    /// `highlight` has been selected in the loaded listing.
    applied: bool,
    /// The frame that last drew it.
    used: u64,
    _watch: Subscription,
}

impl PrivateCol {
    fn key(&self) -> (SourceId, NodeId) {
        (self.location.source(), self.location.node())
    }
}

/// An edge of the strip that is dragged to resize: a folder column's right edge, or the preview
/// column's left edge.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Column(usize),
    Preview,
}

/// A resize drag in progress.
pub(super) struct Resize {
    edge: Edge,
    start: f32,
    from: f32,
    all: bool,
}

/// Which handle the pointer is over, and the one it left: their lines fade in and out.
#[derive(Default)]
pub(super) struct HandleHover {
    now: Option<Edge>,
    before: Option<Edge>,
    since: Option<Instant>,
}

impl HandleHover {
    /// The pointer entered (`true`) or left `edge`.
    fn set(&mut self, edge: Edge, over: bool, at: Instant) {
        if over {
            if self.now != Some(edge) {
                self.before = self.now;
                self.now = Some(edge);
                self.since = Some(at);
            }
        } else if self.now == Some(edge) {
            self.before = Some(edge);
            self.now = None;
            self.since = Some(at);
        }
    }

    /// How lit the handle of `edge` is at `at`, `0.0..=1.0`, and whether it is still changing.
    fn glow(&self, edge: Edge, at: Instant, timing: crate::theme::motion::Timing) -> (f32, bool) {
        let Some(since) = self.since else {
            return (0.0, false);
        };
        let t = (at.saturating_duration_since(since).as_secs_f32()
            / timing.duration.as_secs_f32().max(f32::EPSILON))
        .min(1.0);
        let t = timing.easing.apply(t);
        let moving = t < 1.0;
        if self.now == Some(edge) {
            (t, moving)
        } else if self.before == Some(edge) {
            (1.0 - t, moving)
        } else {
            (0.0, false)
        }
    }
}

/// The strip scrolling to keep the active column and the one after it whole.
pub(super) struct Settle {
    from: f32,
    to: f32,
    tween: Tween,
}

/// A right-click in another column: the menu opens once the column is the active one.
pub(super) struct PendingMenu {
    folder: (SourceId, NodeId),
    name: SharedString,
    at: Point<Pixels>,
}

/// What stands after the active column.
#[derive(Clone, Copy)]
enum Trail {
    Nothing,
    /// The contents of the selected folder: an index into the pool.
    Folder(usize),
    /// The preview of the selected file.
    Preview,
}

/// The columns of one frame.
struct Plan {
    current: Location,
    /// Pool indexes, root first.
    before: Vec<usize>,
    after: Trail,
    /// The pool index of the active folder when the main listing has not shown it yet.
    stand_in: Option<usize>,
}

pub(super) struct ColumnsState {
    pool: Vec<PrivateCol>,
    frame: u64,
    widths: ColumnWidths,
    strip: ScrollHandle,
    bar: Entity<HScrollbar>,
    resize: Option<Resize>,
    settle: Option<Settle>,
    /// What the strip last settled for: the active folder and what follows it.
    settled_for: Option<(NodeId, u8)>,
    /// The width of the view and of the content when the strip last settled.
    settled_extent: Option<(f32, f32)>,
    /// The listing of each folder column drawn last frame, by depth: a double click on a handle
    /// fits the column to its names.
    lists: Vec<Entity<Listing>>,
    hover: HandleHover,
    /// The depth of the column the preview follows, while it is drawn.
    before_preview: Option<usize>,
    preview: Option<Entity<Details>>,
    pending_menu: Option<PendingMenu>,
    /// A folder entered with Right: its first item is selected once it is read.
    pending_first: Option<(SourceId, NodeId)>,
}

impl ColumnsState {
    pub(super) fn new(cx: &mut App) -> Self {
        let strip = ScrollHandle::new();
        let bar = {
            let handle = strip.clone();
            cx.new(|_| HScrollbar::new(handle))
        };
        Self {
            pool: Vec::new(),
            frame: 0,
            widths: ColumnWidths::default(),
            strip,
            bar,
            resize: None,
            settle: None,
            settled_for: None,
            settled_extent: None,
            lists: Vec::new(),
            hover: HandleHover::default(),
            before_preview: None,
            preview: None,
            pending_menu: None,
            pending_first: None,
        }
    }
}

impl Explorer {
    /// The preview column shows `details`.
    pub fn set_preview(&mut self, details: Entity<Details>) {
        self.columns.preview = Some(details);
    }

    /// True while the folder is drawn as columns (not for search results or the Recycle Bin).
    pub fn columns_drawn(&self, cx: &App) -> bool {
        let view = self.view.read(cx);
        column_strip::drawn(
            view.mode() == ViewMode::Columns,
            self.listing.read(cx).in_results(),
            view.recycle(),
        )
    }

    /// The pool index of the private column for `location`, made if it is not there.
    fn pool_column(
        &mut self,
        location: Location,
        highlight: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> usize {
        let key = (location.source(), location.node());
        let frame = self.columns.frame;
        if let Some(ix) = self.columns.pool.iter().position(|col| col.key() == key) {
            let col = &mut self.columns.pool[ix];
            col.used = frame;
            if col.highlight != highlight {
                col.highlight = highlight;
                col.applied = false;
            }
            return ix;
        }
        let sources = self.listing.read(cx).sources().clone();
        let nav = cx.new(|_| Navigation::new());
        let listing = cx.new(|cx| Listing::new(nav.clone(), sources, cx));
        let layout = self.layout.clone();
        listing.update(cx, |listing, cx| listing.follow_layout(layout, cx));
        nav.update(cx, |nav, cx| nav.navigate(location.clone(), cx));
        let watch = cx.observe(&listing, |_, _, cx| cx.notify());
        self.columns.pool.push(PrivateCol {
            location,
            listing,
            _nav: nav,
            scroll: UniformListScrollHandle::new(),
            highlight,
            applied: false,
            used: frame,
            _watch: watch,
        });
        self.columns.pool.len() - 1
    }

    /// Works out the columns of this frame, making the private listings they need.
    fn plan_columns(&mut self, cx: &mut Context<Self>) -> Option<Plan> {
        let current = self
            .listing
            .read(cx)
            .navigation()
            .read(cx)
            .current()?
            .clone();
        self.columns.frame += 1;
        while self.columns.pool.len() > POOL_LIMIT {
            let oldest = self
                .columns
                .pool
                .iter()
                .enumerate()
                .min_by_key(|(_, col)| col.used)
                .map(|(ix, _)| ix)?;
            self.columns.pool.remove(oldest);
        }
        let sort = self.listing.read(cx).sort();
        let crumbs = current.crumbs().to_vec();
        let mut before = Vec::new();
        for depth in 0..crumbs.len().saturating_sub(1) {
            let Some(location) = current.ancestor(depth) else {
                break;
            };
            let highlight = crumbs.get(depth + 1).map(|crumb| crumb.name.clone());
            before.push(self.pool_column(location, highlight, cx));
        }
        // What follows: the selected folder's contents, or the selected file's preview.
        let next = {
            let listing = self.listing.read(cx);
            match (listing.selected_count() == 1)
                .then(|| listing.cursor())
                .flatten()
                .and_then(|position| listing.row(position).map(|row| (position, row)))
            {
                Some((position, row)) => {
                    if row.entry.is_browsable() && !listing.is_package_row(position, cx) {
                        Some(Some((row.entry.node, row.entry.name.to_owned())))
                    } else {
                        Some(None)
                    }
                }
                None => None,
            }
        };
        let after = match next {
            Some(Some((node, name))) => {
                Trail::Folder(self.pool_column(current.child(node, name), None, cx))
            }
            // The Preview button hides the column; the folder columns stay.
            Some(None) if self.columns.preview.is_some() && self.details_shown => Trail::Preview,
            _ => Trail::Nothing,
        };
        // The main listing has not read the active folder yet: its old column keeps standing in.
        let ready = {
            let listing = self.listing.read(cx);
            listing
                .location()
                .is_some_and(|here| here.same_folder(&current))
                && (!listing.is_empty()
                    || !matches!(listing.state(), LoadState::Loading | LoadState::Idle))
        };
        let stand_in = if ready {
            None
        } else {
            let key = (current.source(), current.node());
            let frame = self.columns.frame;
            self.columns
                .pool
                .iter_mut()
                .enumerate()
                .find(|(_, col)| col.key() == key)
                .map(|(ix, col)| {
                    col.used = frame;
                    ix
                })
        };
        // Sorted as the window sorts; the highlighted folder selected and in view once read.
        for ix in before
            .iter()
            .copied()
            .chain(match after {
                Trail::Folder(ix) => Some(ix),
                _ => None,
            })
            .chain(stand_in)
        {
            let col = &mut self.columns.pool[ix];
            if col.listing.read(cx).sort() != sort {
                col.listing
                    .update(cx, |listing, cx| listing.set_sort(sort, cx));
            }
            if !col.applied && matches!(col.listing.read(cx).state(), LoadState::Ready) {
                col.applied = true;
                match col.highlight.clone() {
                    Some(name) => {
                        let found = col
                            .listing
                            .update(cx, |listing, cx| listing.select_name(&name, cx));
                        if found && let Some(position) = col.listing.read(cx).cursor() {
                            col.scroll.scroll_to_item(position, ScrollStrategy::Center);
                        }
                    }
                    None => col
                        .listing
                        .update(cx, |listing, cx| listing.clear_selection(cx)),
                }
            }
        }
        Some(Plan {
            current,
            before,
            after,
            stand_in,
        })
    }

    /// The rows of private column `ix` for `range`: names and icons, a chevron after a folder.
    fn private_rows(
        &mut self,
        ix: usize,
        width: f32,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(col) = self.columns.pool.get(ix) else {
            return Vec::new();
        };
        let (listing, folder) = (col.listing.clone(), col.location.clone());
        let widths = Widths::name_only(width - 2.0 * f32::from(metrics::ROW_INSET));
        let read = listing.read(cx);
        let mut rows = Vec::with_capacity(range.len());
        for position in range {
            let Some(row) = read.row(position) else {
                rows.push(row_frame().into_any_element());
                continue;
            };
            let is_folder = row.entry.is_browsable();
            let name: SharedString = row.entry.name.to_owned().into();
            let node = row.entry.node;
            let (here, there) = (folder.clone(), folder.clone());
            let (name_press, name_menu) = (name.clone(), name.clone());
            let glyph = if is_folder {
                Glyph::Folder
            } else {
                Glyph::from_class(classify_entry(row.entry.name, false, None))
            };
            let drag_item = HostPath::of_hit(read, position, cx);
            let this = cx.entity();
            // A folder row on the host takes drops like a breadcrumb does (held over, it opens).
            let target = is_folder
                .then(|| HostPath::of(read, position, cx))
                .flatten()
                .map(|target| target.path().to_path_buf());
            rows.push(
                FileRow::new(&row, position, false, false)
                    .widths(widths)
                    .compact(is_folder)
                    // The path to the active column is greyed: the accent marks where the keys act.
                    .quiet_selection(true)
                    .decorate({
                        // A click (a press that does not become a drag) makes the column the active
                        // one; a drag from the row carries the row itself.
                        let click =
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                if event.standard_click() {
                                    this.click_private(
                                        &here,
                                        node,
                                        &name_press,
                                        is_folder,
                                        event.click_count(),
                                        window,
                                        cx,
                                    );
                                }
                            });
                        move |element| {
                            let element = match target {
                                Some(target) => dnd::accept_drops(element, target),
                                None => element,
                            };
                            element.on_click(click)
                        }
                    })
                    .on_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus);
                    }))
                    .map(|file_row| match drag_item {
                        Some(item) => {
                            let drag_name = name.clone();
                            file_row.drag_source(move |element| {
                                element.on_drag(
                                    DragPaths::default(),
                                    move |dragged, _offset, _window, cx| {
                                        this.update(cx, |this, _| {
                                            this.departure.reset();
                                            this.slow_click.cancel();
                                        });
                                        dragged.set(vec![item.clone()], drag_name.clone(), glyph);
                                        DragGhost::rows(drag_name.clone(), glyph, 1, None, cx)
                                    },
                                )
                            })
                        }
                        None => file_row,
                    })
                    .on_context_menu(cx.listener(
                        move |this, event: &MouseDownEvent, window, cx| {
                            this.right_press_private(&there, &name_menu, event, window, cx);
                        },
                    ))
                    .into_any_element(),
            );
        }
        rows
    }

    /// A click on a row of a column that is not the active one: that column becomes the active
    /// one with the row selected; a double-click on a folder row opens the folder.
    #[allow(clippy::too_many_arguments)]
    fn click_private(
        &mut self,
        folder: &Location,
        node: NodeId,
        name: &SharedString,
        is_folder: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        let navigation = self.listing.read(cx).navigation().clone();
        if click_count >= 2 && is_folder {
            let to = folder.child(node, name.clone());
            navigation.update(cx, |navigation, cx| navigation.navigate(to, cx));
        } else {
            let (to, focus) = (folder.clone(), name.clone());
            navigation.update(cx, |navigation, cx| {
                navigation.navigate_focus(to, Some(focus), cx);
            });
        }
        cx.notify();
    }

    /// A right-click on a row of another column: it becomes the active column with the row
    /// selected, and the item menu opens there as soon as the folder is read.
    fn right_press_private(
        &mut self,
        folder: &Location,
        name: &SharedString,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus);
        self.columns.pending_menu = Some(PendingMenu {
            folder: (folder.source(), folder.node()),
            name: name.clone(),
            at: event.position,
        });
        let navigation = self.listing.read(cx).navigation().clone();
        let (to, focus) = (folder.clone(), name.clone());
        navigation.update(cx, |navigation, cx| {
            navigation.navigate_focus(to, Some(focus), cx);
        });
        cx.notify();
    }

    /// Opens the menu a right-click in another column asked for, once its folder is the active
    /// one and read.
    pub(super) fn apply_pending_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(folder) = self.columns.pending_first {
            let ready = {
                let listing = self.listing.read(cx);
                matches!(listing.state(), LoadState::Ready)
                    && listing
                        .location()
                        .is_some_and(|here| (here.source(), here.node()) == folder)
            };
            if ready {
                self.columns.pending_first = None;
                self.listing.update(cx, |listing, cx| {
                    if !listing.is_empty() && listing.selected_count() == 0 {
                        listing.move_cursor(Motion::First, false, cx);
                    }
                });
            }
        }
        let Some(pending) = self.columns.pending_menu.as_ref() else {
            return;
        };
        let (folder, name, at) = (pending.folder, pending.name.clone(), pending.at);
        let due = {
            let listing = self.listing.read(cx);
            matches!(listing.state(), LoadState::Ready)
                && listing
                    .location()
                    .is_some_and(|here| (here.source(), here.node()) == folder)
        };
        if !due {
            return;
        }
        self.columns.pending_menu = None;
        let selected = self
            .listing
            .update(cx, |listing, cx| listing.select_name(&name, cx));
        if selected && let Some(target) = self.rows_target(cx) {
            self.show_menu(&target, at, window, cx);
        }
    }

    /// Left: one column back. Right: into the selected folder.
    pub(super) fn columns_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let navigation = self.listing.read(cx).navigation().clone();
        if forward {
            let enter = {
                let listing = self.listing.read(cx);
                listing.cursor().is_some_and(|position| {
                    listing
                        .row(position)
                        .is_some_and(|row| row.entry.is_browsable())
                        && !listing.is_package_row(position, cx)
                })
            };
            if enter {
                let target = {
                    let listing = self.listing.read(cx);
                    let source = listing.location().map(|here| here.source());
                    let node = listing
                        .cursor()
                        .and_then(|position| listing.row(position))
                        .map(|row| row.entry.node);
                    source.zip(node)
                };
                self.columns.pending_first = target;
                self.listing
                    .update(cx, |listing, cx| listing.activate_cursor(cx));
            }
        } else {
            // Back a column, with the folder just left selected in it (its contents stay shown).
            let here = navigation.read(cx).current().cloned();
            match here
                .as_ref()
                .and_then(|here| Some((here.parent()?, here.name().clone())))
            {
                Some((parent, name)) => navigation.update(cx, |navigation, cx| {
                    navigation.navigate_focus(parent, Some(name), cx);
                }),
                None => navigation.update(cx, |navigation, cx| navigation.go_up(cx)),
            }
        }
    }

    /// The width of the active column, less the row insets.
    pub(super) fn active_width(&self, cx: &App) -> f32 {
        let depth = self
            .listing
            .read(cx)
            .navigation()
            .read(cx)
            .current()
            .map_or(0, |here| here.crumbs().len() - 1);
        self.column_width(depth) - 2.0 * f32::from(metrics::ROW_INSET)
    }

    /// The width of the column at `depth`.
    fn column_width(&self, depth: usize) -> f32 {
        self.columns.widths.get(depth)
    }

    /// A resize drag moved or ended.
    fn drag_column(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(resize) = self.columns.resize.as_ref() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.columns.resize = None;
            return;
        }
        let (edge, start, from, all) = (resize.edge, resize.start, resize.from, resize.all);
        let now = f32::from(event.position.x);
        match edge {
            Edge::Column(depth) => {
                let width = column_strip::dragged_width(start, from, now);
                self.columns.widths.set(depth, width, all);
            }
            Edge::Preview => self
                .columns
                .widths
                .set_preview(column_strip::dragged_preview(start, from, now)),
        }
        cx.notify();
    }

    /// A double click on the right edge of the column at `depth`: it takes the width of its
    /// widest name.
    fn fit_column_width(&mut self, depth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listing) = self.columns.lists.get(depth).cloned() else {
            return;
        };
        let listing = listing.read(cx);
        let mut widest = 0f32;
        for position in 0..listing.len().min(FIT_ROWS) {
            if let Some(row) = listing.row(position) {
                widest = widest.max(crate::components::file_row::fit_width_at(
                    window,
                    row.entry.name,
                    crate::theme::scale::text::BODY.size,
                ));
            }
        }
        // The icon, the gaps and the chevron room around the name, and the insets of the row.
        let chrome = f32::from(
            Density::default().icon_size()
                + metrics::ICON_GAP * 2.
                + metrics::ROW_PADDING * 2.
                + metrics::COLUMN_GAP
                + metrics::COLUMNS_CHEVRON_ROOM
                + metrics::ROW_INSET * 2.,
        ) + 4.0;
        let width = column_strip::fitted_width(widest, chrome, column_strip::DEFAULT_WIDTH);
        self.columns.widths.set(depth, width, false);
        cx.notify();
    }

    /// How lit the handle of `edge` is, and whether it is still changing.
    fn handle_glow(&self, edge: Edge, cx: &App) -> (f32, bool) {
        if self
            .columns
            .resize
            .as_ref()
            .is_some_and(|resize| resize.edge == edge)
        {
            return (1.0, false);
        }
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        self.columns.hover.glow(edge, Instant::now(), timing)
    }

    /// The grab handle on an edge of the strip: the right edge of a folder column, or the left
    /// edge of the preview. A grip sits at its foot, always there; the line along the edge and
    /// the grip light up under the pointer. A double click fits a folder column to its names (and
    /// gives the preview its usual width); Alt while dragging resizes every column.
    fn edge_handle(&self, edge: Edge, colors: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let (glow, _) = self.handle_glow(edge, cx);
        let (id, left): (gpui::ElementId, bool) = match edge {
            Edge::Column(depth) => (("column-handle", depth).into(), false),
            Edge::Preview => ("preview-handle".into(), true),
        };
        let handle = div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(column_strip::HANDLE))
            .cursor_col_resize();
        let handle = if left {
            handle.left_0()
        } else {
            handle.right_0()
        };
        let line = div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(2.0))
            .bg(colors.ink3.opacity(0.7 * glow));
        let line = if left { line.left_0() } else { line.right_0() };
        // The column before the preview shares its edge with the preview's handle: one grip there.
        let shared =
            matches!(edge, Edge::Column(depth) if self.columns.before_preview == Some(depth));
        let grip = div()
            .absolute()
            .bottom(px(14.0))
            .w(px(3.0))
            .h(px(22.0))
            .rounded_full()
            .bg(colors
                .ink3
                .opacity(if shared { 0.0 } else { 0.4 + 0.5 * glow }));
        let grip = if left {
            grip.left(px(2.0))
        } else {
            grip.right(px(2.0))
        };
        handle
            .child(line)
            .child(grip)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.columns.hover.set(edge, *over, Instant::now());
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count >= 2 {
                        this.columns.resize = None;
                        match edge {
                            Edge::Column(depth) => this.fit_column_width(depth, window, cx),
                            Edge::Preview => {
                                this.columns
                                    .widths
                                    .set_preview(column_strip::PREVIEW_DEFAULT);
                                cx.notify();
                            }
                        }
                        return;
                    }
                    let start = match edge {
                        Edge::Column(depth) => this.column_width(depth),
                        Edge::Preview => this.columns.widths.preview(),
                    };
                    this.columns.resize = Some(Resize {
                        edge,
                        start,
                        from: f32::from(event.position.x),
                        all: matches!(edge, Edge::Column(_))
                            && (event.modifiers.alt || event.modifiers.shift),
                    });
                }),
            )
    }

    /// A column of private listing `ix` at `depth`, `width` wide.
    fn private_column(
        &self,
        ix: usize,
        depth: usize,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = Theme::get(cx).colors;
        let Some(col) = self.columns.pool.get(ix) else {
            return div().id(("column", depth));
        };
        let count = col.listing.read(cx).len();
        let list = uniform_list(
            ("column-list", depth),
            count,
            cx.processor(move |this, range, _, cx| this.private_rows(ix, width, range, cx)),
        )
        .track_scroll(col.scroll.clone())
        .size_full();
        // The handle is drawn after the list, or the list takes the pointer over it.
        self.framed_column(depth, width, &colors)
            .child(list)
            .child(self.edge_handle(Edge::Column(depth), &colors, cx))
    }

    /// The box of a column: its width, its right edge line and its resize handle.
    fn framed_column(&self, depth: usize, width: f32, colors: &Colors) -> Stateful<Div> {
        div()
            .id(("column", depth))
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            .border_r(metrics::HAIRLINE)
            .border_color(colors.line)
    }

    /// The strip: every column, the active one drawn from `active`, scrolled to keep it whole.
    pub(super) fn render_strip(
        &mut self,
        active: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = Theme::get(cx).colors;
        let Some(plan) = self.plan_columns(cx) else {
            return active.into_any_element();
        };
        let active_depth = plan.current.crumbs().len() - 1;
        self.columns.before_preview = matches!(plan.after, Trail::Preview).then_some(active_depth);
        let mut strip = div()
            .id("column-strip")
            .flex()
            .flex_row()
            .size_full()
            .overflow_x_scroll()
            .track_scroll(&self.columns.strip)
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.drag_column(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.columns.resize = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.columns.resize = None),
            );
        let mut left = 0.0_f32;
        let mut lefts = Vec::new();
        for (depth, &ix) in plan.before.iter().enumerate() {
            let width = self.column_width(depth);
            lefts.push((left, left + width));
            left += width;
            strip = strip.child(self.private_column(ix, depth, width, cx));
        }
        // The active column.
        let width = self.column_width(active_depth);
        lefts.push((left, left + width));
        left += width;
        let active_col = match plan.stand_in {
            Some(ix) => self.private_column(ix, active_depth, width, cx),
            None => self
                .framed_column(active_depth, width, &colors)
                .flex()
                .flex_col()
                .child(active)
                .child(self.edge_handle(Edge::Column(active_depth), &colors, cx)),
        };
        strip = strip.child(active_col);
        // What follows it.
        let after_kind: u8 = match plan.after {
            Trail::Nothing => 0,
            Trail::Folder(_) => 1,
            Trail::Preview => 2,
        };
        match plan.after {
            Trail::Folder(ix) => {
                let width = self.column_width(active_depth + 1);
                lefts.push((left, left + width));
                left += width;
                strip = strip.child(self.private_column(ix, active_depth + 1, width, cx));
            }
            Trail::Preview => {
                let width = self.columns.widths.preview();
                lefts.push((left, left + width));
                left += width;
                if let Some(details) = self.columns.preview.clone() {
                    // The same pane as the Details pane, laid out for a column of this width.
                    details.update(cx, |details, cx| details.set_column(Some(width), cx));
                    strip = strip.child(
                        div()
                            .id("column-preview")
                            .relative()
                            .flex_none()
                            .w(px(width))
                            .h_full()
                            .child(details)
                            .child(self.edge_handle(Edge::Preview, &colors, cx)),
                    );
                }
            }
            Trail::Nothing => {}
        }
        // The columns drawn, by depth, for a double click on a handle.
        self.columns.lists.clear();
        for &ix in &plan.before {
            if let Some(col) = self.columns.pool.get(ix) {
                self.columns.lists.push(col.listing.clone());
            }
        }
        self.columns.lists.push(match plan.stand_in {
            Some(ix) => self.columns.pool[ix].listing.clone(),
            None => self.listing.clone(),
        });
        if let Trail::Folder(ix) = plan.after
            && let Some(col) = self.columns.pool.get(ix)
        {
            self.columns.lists.push(col.listing.clone());
        }
        if !matches!(plan.after, Trail::Preview)
            && let Some(details) = self.columns.preview.clone()
        {
            details.update(cx, |details, cx| details.set_column(None, cx));
        }
        // A handle is still fading: draw the next frame.
        let fading = std::iter::once(Edge::Preview)
            .chain((0..=active_depth + 1).map(Edge::Column))
            .any(|edge| self.handle_glow(edge, cx).1);
        if fading {
            window.request_animation_frame();
        }
        self.settle_strip(&plan, after_kind, &lefts, left, window, cx);
        div()
            .relative()
            .size_full()
            .child(strip)
            .child(self.columns.bar.clone())
            .into_any_element()
    }

    /// Scrolls the strip, animated, so that the active column and the one after it are whole
    /// when either changes; follows a running scroll frame by frame.
    fn settle_strip(
        &mut self,
        plan: &Plan,
        after_kind: u8,
        lefts: &[(f32, f32)],
        content: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = f32::from(self.columns.strip.bounds().size.width);
        if view <= 0.0 {
            // Not laid out yet: the next frame has its width.
            window.request_animation_frame();
            return;
        }
        let max = (content - view).max(0.0);
        let now = Instant::now();
        let offset = -f32::from(self.columns.strip.offset().x);
        let key = (plan.current.node(), after_kind);
        let extent = (view, content);
        let changed_place = self.columns.settled_for != Some(key);
        // Dragging a handle changes the content under the pointer; the strip stays where it is.
        let kind = column_strip::settle_kind(changed_place, self.columns.settled_extent, extent)
            .filter(|_| self.columns.resize.is_none());
        self.columns.settled_for = Some(key);
        self.columns.settled_extent = Some(extent);
        if let Some(kind) = kind {
            let active = plan.before.len();
            let right = lefts.last().map_or(0.0, |&(_, right)| right);
            let left = lefts.get(active).map_or(0.0, |&(left, _)| left);
            // The active column through whatever follows it, as far as the view allows.
            let target = column_strip::keep_whole(offset, view, left, right, max);
            match kind {
                column_strip::Settle::Glide => {
                    if (target - offset).abs() > 0.5 {
                        self.columns.settle = Some(Settle {
                            from: offset,
                            to: target,
                            tween: Tween::new(now, motion::STANDARD),
                        });
                    }
                }
                // The window is being resized: follow it at once, no glide behind it.
                column_strip::Settle::Snap => {
                    self.columns.settle = None;
                    self.columns.strip.set_offset(point(px(-target), px(0.0)));
                }
            }
        }
        if let Some(settle) = self.columns.settle.as_ref() {
            let reduced = motion::reduced(cx);
            match settle.tween.at(now).filter(|_| !reduced) {
                Some(t) => {
                    let at = motion::lerp(settle.from, settle.to, t);
                    self.columns.strip.set_offset(point(px(-at), px(0.0)));
                    window.request_animation_frame();
                    crate::frame_trace::note(cx, "columns-scroll");
                }
                None => {
                    let to = settle.to;
                    self.columns.strip.set_offset(point(px(-to), px(0.0)));
                    self.columns.settle = None;
                }
            }
        } else if offset > max {
            self.columns.strip.set_offset(point(px(-max), px(0.0)));
        }
    }
}
