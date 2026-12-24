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

//! The file list: a column header and a virtualized list of the current folder's rows.
//!
//! Rows are built only for the visible range, straight from `Listing::row`. The view holds no
//! data of its own beyond the scroll position and focus.

mod columns;
#[cfg(feature = "test-driver")]
mod test_hooks;

use crate::components::rename_text::{field_key, field_line};
use std::cell::Cell;
use std::f32::consts::FRAC_PI_2;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use disk_atlas_lib::archive::WriteFormat;
use disk_atlas_lib::fs::{NodeId, NodeKind};
use disk_atlas_lib::mac::bundle;
use disk_atlas_lib::search::match_ranges;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, DispatchPhase, Div, Entity, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, ScrollStrategy, SharedString, Subscription,
    Transformation, UniformListScrollHandle, Window, canvas, div, point, prelude::*, px, radians,
    svg, uniform_list,
};

use crate::assets::icon;
use crate::components::bar_items;
use crate::components::command_bar::{self, BarFacts, Cmd, Press};
use crate::components::compress_sheet::{self, CompressSheet, CompressSheetEvent};
use crate::components::customize;
use crate::components::drag_ghost::{DragGhost, Look as DragLook};
use crate::components::unlock_sheet::UnlockSheet;

/// What an item drag that reaches the window's edge carries.
enum Leaving {
    /// Rows of the computer's own filesystem: their paths, and the ghost for the OS drag.
    Host(Vec<std::path::PathBuf>, Option<DragLook>),
    /// Rows of a disk, an image or an archive (`None` when nothing could be read): staged
    /// before the drop (x9 D1).
    Volume(Option<transfers::Selection>, Option<DragLook>),
}
use crate::components::file_row::{
    FileRow, FolderCache, columns, fit_width, folder_cell, kind_cell, modified_cell, name_cell,
    resizable, resource_cell, row_frame, size_cell, wide_row_frame,
};
use crate::components::icon_tile::IconTile;
use crate::components::menu::MenuSlot;
use crate::components::name_bar::{self, Mode as NameBarMode};
use crate::components::permission;
use crate::components::toast::Toast;
use crate::components::toolbar::FilterRow;
use crate::elevation;
use crate::keymap::{
    BUTTON, FILE_LIST, RENAMING, context, controls, file_list, host_ops, menu as menu_keys,
    name_bar as name_bar_keys, quick_look,
};
use crate::ops::host_job::HostOp;
use crate::ops::{self, Conflict, DeletePlan, HostPath, Step};
use crate::state::archives::{self, ExtractMode};
use crate::state::columns::{self as col_widths, Col, ListKind};
use crate::state::compress;
use crate::state::device_access::DeviceAccess;
use crate::state::dnd::{self, DragEntries, DragPaths};
use crate::state::drag_flight;
use crate::state::file_clipboard::{self, Content, FileClipboard, Held, Plan};
use crate::state::history::History;
use crate::state::icon_grid;
use crate::state::listing::{Click, Listing, ListingEvent, LoadState, Motion, PortableTarget};
use crate::state::marquee;
use crate::state::menus::{BUILT, MAX_ROW_FACTS, MenuState, MenuTarget, RowFacts, build};
use crate::state::navigation::Location;
use crate::state::order::{SortColumn, SortSpec};
use crate::state::portable;
use crate::state::rename::{ANY_LENGTH, FieldKey, RenameEdit};
use crate::state::search::{Search, SearchEvent};
use crate::state::selection::Selection;
use crate::state::sources::{Availability, ExtractRequest, SourceId, SourcesEvent};
use crate::state::spring::{self, Key as SpringKey, SpringState};
use crate::state::thumbnails::{self, Key, Origin, Thumbnails, Wait, Want};
use crate::state::transfers::{
    self, Finished, FromVolume, Place, Spec, Transfers, TransfersEvent, Work,
};
use crate::state::view::{ViewEvent, ViewMode, ViewState};
use crate::state::window_layout::WindowLayout;
use crate::theme::Glyph;
use crate::theme::{
    Colors, Theme, metrics,
    motion::{self, Entrance, Tween},
    scale::{Density, radius, size, space, text},
};
use disk_atlas_lib::search::kind::classify_entry;
use gpui::{AnimationExt as _, ExternalPaths, Stateful};

/// What a row or tile is wrapped in for drag and drop.
type Decorate = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div> + 'static>;

/// How long a pause ends the name being typed: a keystroke later than this starts a new one.
/// The settings key of the command bar's collapsed state ("on" when collapsed).
pub const BAR_COLLAPSED_KEY: &str = "command_bar.collapsed";
/// The command bar's items and the words beside its icons, as the customizer saves them.
pub const TOOLBAR_ITEMS_KEY: &str = "toolbar.items";
pub const TOOLBAR_LABELS_KEY: &str = "toolbar.labels";

const TYPE_TO_SELECT_TIMEOUT: Duration = Duration::from_secs(1);

/// The selection plate gliding from row `from` to row `to` after a one-step keyboard move.
#[derive(Debug, Clone, Copy)]
struct Glide {
    from: usize,
    to: usize,
    tween: Tween,
}

/// The new folder's listing coming in (`r1-redesign.md` 2.2).
#[derive(Debug, Clone, Copy)]
enum Slide {
    /// The folder changed and nothing of it is drawn yet: the slide starts with its first rows
    /// (or its state message), from `offset` pixels away.
    Waiting { offset: f32 },
    /// Sliding in.
    Running(Entrance),
}

/// Where the new listing slides in from: the right when going deeper or sideways, the left when
/// going up towards the root. Depths are crumb counts.
fn slide_offset(old_depth: usize, new_depth: usize) -> f32 {
    if new_depth < old_depth {
        -motion::FOLDER_SLIDE
    } else {
        motion::FOLDER_SLIDE
    }
}

/// The list position under the pointer at `pointer`, given the list's `bounds` and vertical
/// scroll offset (zero or negative) as last laid out. `None` outside the list or past its rows.
fn row_under(
    pointer: Point<Pixels>,
    bounds: Bounds<Pixels>,
    scroll_y: Pixels,
    row_height: Pixels,
    count: usize,
) -> Option<usize> {
    if !bounds.contains(&pointer) || row_height <= Pixels::ZERO {
        return None;
    }
    let content_y = f32::from(pointer.y - bounds.origin.y - scroll_y);
    if content_y < 0.0 {
        return None;
    }
    let position = (content_y / f32::from(row_height)) as usize;
    (position < count).then_some(position)
}

/// True when the row at `position` is wholly inside a list `height` tall scrolled by `scroll_y`.
fn row_fully_visible(
    position: usize,
    scroll_y: Pixels,
    height: Pixels,
    row_height: Pixels,
) -> bool {
    let top = row_height * position as f32 + scroll_y;
    top >= Pixels::ZERO && top + row_height <= height
}

/// The text typed so far for type-to-select, and when the last character arrived.
///
/// Plain data: the caller passes the current time in and a closure that says whether a prefix
/// matches a row, so the rules can be tested without a window or a clock.
#[derive(Debug, Default)]
struct TypeBuffer {
    text: String,
    last: Option<Instant>,
}

impl TypeBuffer {
    /// True when a name is being typed: the buffer is not empty and the last keystroke was at
    /// most [`TYPE_TO_SELECT_TIMEOUT`] before `now`.
    fn is_active(&self, now: Instant) -> bool {
        !self.text.is_empty()
            && self
                .last
                .is_some_and(|last| now.saturating_duration_since(last) <= TYPE_TO_SELECT_TIMEOUT)
    }

    /// Forgets what was typed.
    fn clear(&mut self) {
        self.text.clear();
        self.last = None;
    }

    /// Adds `ch` typed at `now` and asks `matches` whether the buffer now names a row (the
    /// closure also moves the cursor there). When it does not and the buffer holds more than
    /// `ch`, starts again with `ch` alone and tries once more.
    ///
    /// Returns false when the key was ignored (a space with no name being typed) or nothing
    /// matched.
    fn type_char(&mut self, ch: char, now: Instant, mut matches: impl FnMut(&str) -> bool) -> bool {
        let active = self.is_active(now);
        // Space is reserved for Quick Look unless it continues a name.
        if ch == ' ' && !active {
            return false;
        }
        if !active {
            self.text.clear();
        }
        self.text.push(ch);
        self.last = Some(now);
        if matches(&self.text) {
            return true;
        }
        if self.text.chars().nth(1).is_some() {
            self.text.clear();
            self.text.push(ch);
            return matches(&self.text);
        }
        false
    }
}

/// The sort a click on the header label of `clicked` asks for.
///
/// In a folder the same column flips direction and another column starts ascending. In search
/// results the same column goes ascending, then descending, then back to `Relevance`, which
/// shows no arrow.
fn next_sort(current: SortSpec, clicked: SortColumn, in_results: bool) -> SortSpec {
    let ascending = |column| SortSpec {
        column,
        descending: false,
        ..current
    };
    if current.column != clicked || clicked == SortColumn::Relevance {
        return ascending(clicked);
    }
    match (in_results, current.descending) {
        (true, true) => ascending(SortColumn::Relevance),
        (_, descending) => SortSpec {
            column: clicked,
            descending: !descending,
            ..current
        },
    }
}

/// What the list says when a search found nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NoResults {
    /// The first line.
    message: String,
    /// True when filters are set: a second line and the "Clear filters" button follow.
    filters_on: bool,
}

impl NoResults {
    /// `query` is the text typed; `has_terms` says whether it held any word to look for (a query
    /// of spaces has none, and only the filters are narrowing).
    fn new(query: &str, has_terms: bool, filters_on: bool) -> Self {
        let message = if has_terms {
            format!("No names contain \u{201c}{}\u{201d}.", query.trim())
        } else {
            "Nothing matches these filters.".to_owned()
        };
        Self {
            message,
            filters_on,
        }
    }
}

/// A state's words (`ui-design.md` 1.8): what happened in the heading style, and what to do next
/// or where it happened under it in `ink3`.
fn state_message(title: SharedString, detail: Option<SharedString>, colors: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(space::S4)
        .text_center()
        .child(
            div()
                .text_size(text::HEADING.size)
                .font_weight(text::HEADING.weight)
                .text_color(colors.ink2)
                .child(title),
        )
        .children(detail.map(|detail| div().text_color(colors.ink3).child(detail)))
}

/// The empty-folder detail: where nothing is stored.
fn empty_folder_detail(folder: &str, volume: &str, at_root: bool) -> String {
    if at_root {
        format!("Nothing is stored on {volume}.")
    } else {
        format!("Nothing is stored in {folder} on {volume}.")
    }
}

/// The row of `len` that `is_target`, looking where it was first.
fn moved_row(was: usize, len: usize, is_target: impl Fn(usize) -> bool) -> Option<usize> {
    if was < len && is_target(was) {
        return Some(was);
    }
    (0..len).find(|&position| is_target(position))
}

/// The title over a volume of a format with no reader.
fn unsupported_title(format: &str) -> String {
    match format {
        "Unknown" => "Disk Atlas does not recognise this volume".to_owned(),
        "Empty" => "Nothing is stored here".to_owned(),
        other => format!("Disk Atlas cannot read {other} yet"),
    }
}

/// Widest the permission buttons grow in the unavailable state.
const PERMISSION_WIDTH: Pixels = px(360.);

/// What a source that needs permission says (`ui-design.md` 1.8). Windows has its own reason.
fn permission_detail() -> &'static str {
    if cfg!(windows) {
        "Windows lets only administrators read a whole disk. Disk Atlas asks once, through the Windows prompt, and only ever reads."
    } else {
        "Reading a whole disk needs administrator rights. Disk Atlas only ever reads."
    }
}

/// What a "Copy as" action puts on the clipboard for each selected row.
#[derive(Debug, Clone, Copy)]
enum CopyKind {
    Name,
    Path,
    PathQuoted,
    MacPath,
    NodeId,
}

/// A disk image or sparse bundle by its name: what "Open in Disk Atlas" can take.
/// A picture the system can use as a desktop background.
fn is_picture(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        ".jpg", ".jpeg", ".png", ".bmp", ".gif", ".webp", ".tif", ".tiff",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn is_disk_image(name: &str, folder: bool) -> bool {
    if folder {
        name.to_ascii_lowercase().ends_with(".sparsebundle")
    } else {
        crate::format::kind(name, disk_atlas_lib::fs::NodeKind::File) == "Disk image"
    }
}

/// Whether the listing that has just loaded (`shown`, its host folder) is the one a pending
/// selection waits for. `None` for `wanted` means the folder already shown.
fn select_is_due(wanted: Option<&std::path::Path>, shown: Option<&std::path::Path>) -> bool {
    wanted.is_none() || wanted == shown
}

/// In the file picker: true for a file the chosen filter leaves out (drawn dimmed, cannot be
/// picked). Folders always fit.
fn picker_dims(row: &crate::state::listing::Row<'_>) -> bool {
    !row.entry.is_browsable() && crate::picker::dims_file(row.entry.name)
}

/// A picker row or tile whose dimming just changed (the filter changed) fades between the two
/// opacities; anything else is returned as it is. `set` puts the opacity on the element.
fn fade_dim<T: IntoElement + 'static>(
    element: T,
    position: usize,
    name: &str,
    set: fn(T, f32) -> T,
    cx: &App,
) -> AnyElement {
    let reduced = crate::theme::motion::reduced(cx);
    let timing = crate::theme::motion::timing_for(crate::theme::motion::QUICK, reduced);
    let Some((change, was, now)) = crate::picker::dim_change(name, timing.duration * 2) else {
        return element.into_any_element();
    };
    if timing.duration.is_zero() {
        return element.into_any_element();
    }
    let level = |dimmed: bool| {
        if dimmed {
            crate::theme::metrics::SYSTEM_ITEM_OPACITY
        } else {
            1.0
        }
    };
    let (from, to) = (level(was), level(now));
    element
        .with_animation(
            ("dim-fade", position * 65_536 + change % 65_536),
            timing.animation(),
            move |element, t| set(element, crate::theme::motion::lerp(from, to, t)),
        )
        .into_any_element()
}

/// A folder's name for a sentence, the whole path for a drive root.
fn name_or_path(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// One side of a clash as the conflict dialog shows it.
fn clash_side(facts: &ops::merge::Facts) -> crate::components::conflict_list::Side {
    let date = facts
        .modified
        .map(|seconds| {
            crate::format::date_time(disk_atlas_lib::fs::Timestamp::from_unix(seconds, 0))
        })
        .unwrap_or_default();
    crate::components::conflict_list::Side {
        size: if facts.dir {
            "Folder".into()
        } else {
            crate::format::size(facts.size).into()
        },
        date: date.into(),
    }
}

/// The row of the conflict dialog for `clash`, named by its path below the destination `dir`.
fn clash_row(
    clash: &ops::merge::Clash,
    dir: &std::path::Path,
) -> crate::components::conflict_list::Row {
    let name = clash.to.strip_prefix(dir).unwrap_or(&clash.to);
    crate::components::conflict_list::Row {
        name: name.display().to_string().into(),
        incoming: clash_side(&clash.incoming),
        existing: clash_side(&clash.existing),
        same: clash.incoming.same_as(&clash.existing),
        incoming_path: (!clash.incoming.dir).then(|| clash.from.clone()),
        existing_path: (!clash.existing.dir).then(|| clash.to.clone()),
    }
}

/// The tile side, in pixels, from which a folder tile fans its pictures (spec 4.4).
const FAN_FROM: f32 = 96.0;

/// The thumbnail of `row` when it is a picture and the listing is a plain folder; a miss is
/// added to `wants` for the pipeline.
fn thumbnail_of(
    listing: &Listing,
    thumbnails: &Thumbnails,
    row: &crate::state::listing::Row<'_>,
    (position, edge, fan): (usize, u32, bool),
    wants: &mut Vec<Want>,
    cx: &App,
) -> (Option<std::sync::Arc<gpui::RenderImage>>, bool, Wait) {
    let entry = &row.entry;
    // A search hit is a picture or a file icon like any row, read by its path on the host; a hit
    // elsewhere has no picture (its index id is not the filesystem's).
    let hit_path = if listing.in_results() {
        match listing.pick_path_of(position, cx) {
            Some(path) => Some(path),
            None => return (None, false, Wait::None),
        }
    } else {
        None
    };
    let shell = thumbnails::shell_eligible(entry.name, entry.kind);
    let origin = if shell
        || thumbnails::eligible(entry.name, entry.kind, entry.size)
        || thumbnails::video_eligible(entry.name, entry.kind, entry.size)
        || thumbnails::model_eligible(entry.name, entry.kind, entry.size)
    {
        Origin::Picture
    } else if entry.kind == NodeKind::Directory {
        if bundle::is_package(entry.name, entry.kind, entry.flags) {
            Origin::PackageIcon
        } else {
            Origin::FolderIcon
        }
    } else if thumbnails::shell_icon_eligible(entry.name, entry.kind) {
        Origin::ShellIcon
    } else {
        return (None, false, Wait::None);
    };
    if hit_path.is_some() && origin != Origin::Picture && origin != Origin::ShellIcon {
        return (None, false, Wait::None);
    }
    let Some(location) = listing.location() else {
        return (None, false, Wait::None);
    };
    let key = Key {
        source: location.source(),
        node: hit_path.as_deref().map_or(entry.node, thumbnails::hit_node),
        edge,
        modified: entry.modified.map(|time| time.unix_nanos()),
        fan: fan && origin == Origin::FolderIcon,
    };
    let found = thumbnails.image(&key);
    // The path is built only for what is not made yet: it is what the disk cache and the shell
    // need, and rows already cached are only marked as used.
    let path = if found.is_none() && (origin == Origin::Picture || origin == Origin::ShellIcon) {
        hit_path.or_else(|| listing.host_path_of(position, cx))
    } else {
        None
    };
    wants.push(Want {
        key,
        fs: std::sync::Arc::clone(location.fs()),
        name: SharedString::from(entry.name.to_owned()),
        origin,
        path,
        size: entry.size.unwrap_or(0),
    });
    let fresh = found.is_some() && thumbnails.is_fresh(&key);
    // Only a file that can get a picture of its own shows that one is coming.
    let wait = if origin == Origin::Picture {
        thumbnails.wait(&key)
    } else {
        Wait::None
    };
    (found, fresh, wait)
}

/// The text a "Copy as" puts on the clipboard for the row at `position`. On the host a path is
/// the real one; elsewhere it starts with the volume's name, `/` between names (`:` for the Mac
/// form), as the breadcrumb and the Folder column of results show it.
fn row_text(listing: &Listing, position: usize, kind: CopyKind, cx: &App) -> Option<String> {
    let row = listing.row(position)?;
    if matches!(kind, CopyKind::PathQuoted) {
        // The plain path, in double quotes; a quote inside a name is doubled so it still parses.
        let plain = row_text(listing, position, CopyKind::Path, cx)?;
        return Some(format!("\"{}\"", plain.replace('"', "\"\"")));
    }
    let (separator, mac) = match kind {
        CopyKind::PathQuoted => return None,
        CopyKind::Name => return Some(row.entry.name.to_owned()),
        CopyKind::NodeId => return Some(row.entry.node.0.to_string()),
        CopyKind::Path => ('/', false),
        CopyKind::MacPath => (':', true),
    };
    if !mac && let Some(path) = listing.host_path_of(position, cx) {
        return Some(path.display().to_string());
    }
    let location = listing.location()?;
    let mut text = match listing.folder_of(position) {
        Some(folder) if !folder.is_empty() => folder.to_string(),
        Some(_) => location.crumbs().first()?.name.to_string(),
        None => location
            .crumbs()
            .iter()
            .map(|crumb| crumb.name.as_ref())
            .collect::<Vec<_>>()
            .join("/"),
    };
    if mac {
        text = text.replace('/', ":");
    }
    text.push(separator);
    text.push_str(row.entry.name);
    Some(text)
}

/// The file list view.
/// Most items one operation takes.
const MAX_OP_ITEMS: usize = 10_000;

/// A name being edited in place.
struct Renaming {
    target: RenameTarget,
    /// The row the editor is drawn on. [`Explorer::follow_rename`] keeps it on `target`.
    position: usize,
    /// The row's name when the edit began.
    name: String,
    edit: RenameEdit,
}

/// What the name being edited belongs to.
enum RenameTarget {
    /// A file or folder of this computer.
    Host(HostPath),
    /// An item of a volume that writing is on for: renamed through its writer.
    Volume {
        writer: crate::state::portable::PortableWriter,
        node: NodeId,
        dir: NodeId,
        name: String,
    },
}

/// The rows of `selection`, as a copy onto a volume takes them.
fn rows_of(selection: &transfers::Selection) -> Vec<(NodeId, String)> {
    selection
        .items
        .iter()
        .map(|item| (item.node, item.name.clone()))
        .collect()
}

/// Where the rows of `selection` are read from by a copy onto another volume.
fn from_volume(selection: &transfers::Selection) -> FromVolume {
    FromVolume {
        fs: Arc::clone(&selection.fs),
        place: selection.from.clone(),
    }
}

/// The folder a paste goes into.
enum PasteDest {
    Host(HostPath),
    Phone(PortableTarget),
    ReadOnly,
    Nowhere,
}

impl PasteDest {
    fn kind(&self) -> file_clipboard::Target {
        match self {
            Self::Host(_) => file_clipboard::Target::Host,
            Self::Phone(target) if target.writer.is_volume() => file_clipboard::Target::Volume {
                writable: target.writer.writable(),
            },
            Self::Phone(target) => file_clipboard::Target::Phone {
                writable: target.writer.writable(),
            },
            Self::ReadOnly => file_clipboard::Target::ReadOnly,
            Self::Nowhere => file_clipboard::Target::Nowhere,
        }
    }
}

/// What a finished operation tells the explorer.
#[derive(Default)]
struct OpOutcome {
    /// Steps to remember for undo, oldest first.
    steps: Vec<Step>,
    /// A sentence for the user when something failed.
    error: Option<String>,
    /// A name to select once the folder is read again, and whether to start renaming it.
    select: Option<(String, bool)>,
    /// A toast to show: what happened, with Undo.
    toast: Option<String>,
    /// The step an undo (`false`) or a redo (`true`) just did: once it worked it goes to the
    /// other side of the history.
    history: Option<(Step, bool)>,
    /// Search hits (index entries) the operation deleted: they leave the results at once.
    gone: Vec<u32>,
}

pub struct Explorer {
    listing: Entity<Listing>,
    /// Whether the folder is drawn as a list or as tiles.
    view: Entity<ViewState>,
    /// The name being edited in place.
    renaming: Option<Renaming>,
    /// The pointer is over the emoji bar (shown while renaming), so a press there is not "outside".
    emoji_hover: bool,
    /// The name bar: the live filter or select by pattern (Y5 Q2). The text is typed with the
    /// list focused, so the arrow keys keep moving through the rows it leaves.
    name_bar: Option<(NameBarMode, RenameEdit)>,
    /// How many steps the history had recorded when this window last looked: a newer one that
    /// came from the sidebar is announced here with a toast.
    seen_steps: u64,
    /// True while a confirmation prompt waits for an answer; Ctrl+Z does nothing then.
    prompt_open: bool,
    /// What Ctrl+C or Ctrl+X remembered.
    /// A plain press on a row of a multiple selection waits for the release: a drag takes the
    /// whole selection, a click narrows it to the row.
    collapse_on_release: Option<usize>,
    /// Slow-click rename timing (Y1 item 19).
    slow_click: crate::state::slow_click::SlowClick,
    /// The last operation's failure, shown under the list until the next action.
    ops_notice: Option<SharedString>,
    /// The toast over the bottom of the list ("Moved to Recycle Bin · Undo").
    toast: Option<Toast>,
    /// What the toast's button does: `None` is Undo, a path is "Show" (select that item).
    toast_show: Option<std::path::PathBuf>,
    /// A name to select (and start renaming) when the folder has been read again.
    pending_select: Option<(String, bool)>,
    /// The host folder `pending_select` is in, when the window may still be on its way there:
    /// another folder that finishes loading first must not use the selection up.
    pending_folder: Option<std::path::PathBuf>,
    /// The jobs of the app: every copy, move, extract and compress is queued here.
    transfers: Entity<Transfers>,
    /// The Compress sheet.
    compress_sheet: Entity<CompressSheet>,
    /// The sheet that asks an encrypted volume's password.
    unlock_sheet: Entity<UnlockSheet>,
    /// Files dropped onto an archive row, with the folder the new archive goes in: what the
    /// open sheet compresses instead of the selection.
    compress_drop: Option<(Vec<HostPath>, std::path::PathBuf)>,
    /// Pictures' thumbnails, for tiles and list rows.
    thumbnails: Entity<Thumbnails>,
    /// Width of the area the tiles fill, as the last frame measured it.
    grid_width: Rc<Cell<Pixels>>,
    /// Tiles across in the icon view, from `grid_width`.
    grid_columns: usize,
    search: Entity<Search>,
    /// The filter controls above the column header, shown while a search is active.
    filter_row: Entity<FilterRow>,
    /// The details pane is open (set by the window), for the Preview button.
    pub details_shown: bool,
    /// This window's layout: the column widths and the hidden-item switches (Y2 L1).
    layout: Entity<WindowLayout>,
    /// Width of the command bar, as the last frame measured it.
    bar_width: Rc<Cell<Pixels>>,
    /// The command bar's buttons that went into its "more" menu, as the last frame laid out.
    bar_hidden: Vec<Cmd>,
    /// The command bar opening or closing, while it does.
    bar_motion: Option<motion::Disclosure>,
    /// The command bar is in edit mode, with the palette under it (X2 L6).
    customizing: bool,
    /// The palette opening or closing, while it does.
    sheet_motion: Option<motion::Disclosure>,
    /// The height of the palette as the last frame laid it out, which its opening grows to.
    sheet_height: Rc<Cell<Pixels>>,
    /// Byte ranges of the name being drawn that the search terms matched, reused row to row.
    ranges: Vec<Range<usize>>,
    /// The width of the Name column as the rows last drew it, for the hit test of a press.
    name_width: Rc<Cell<Pixels>>,
    /// The positions the list drew last, for fitting a column to its widest visible value.
    visible_rows: Cell<(usize, usize)>,
    /// Folder paths cut to the Folder column's width, for the visible result rows.
    folder_cache: FolderCache,
    /// What the Size column of the open folder showed, so a changed number cross-fades.
    size_fades: crate::state::size_fade::SizeFades,
    /// Focus of the "Clear filters" button, a tab stop while it is shown.
    clear_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The sideways scrollbar over the list's bottom edge (Y4 U3).
    h_scrollbar: Entity<crate::components::h_scrollbar::HScrollbar>,
    focus: FocusHandle,
    /// The folder the scroll position belongs to.
    shown: Option<(SourceId, NodeId)>,
    /// Where the folders left lately were scrolled to (x9 item 20).
    scroll_memory:
        crate::state::scroll_memory::ScrollMemory<(SourceId, NodeId), gpui::Point<Pixels>>,
    /// A remembered offset to put back once the folder shown is listed.
    scroll_restore: Option<gpui::Point<Pixels>>,
    /// The folder the label pass ran over (S8 part c), and the pass while it runs.
    label_pass: Option<(SourceId, NodeId)>,
    label_task: Option<gpui::Task<()>>,
    /// The Finder tag colours of the Mac disk folder shown, by node (read-only).
    mac_labels: std::collections::HashMap<NodeId, u8>,
    /// What the user has typed to jump to a row.
    typed: TypeBuffer,
    /// Focus of "Allow once" and "Always allow", tab stops while they are shown.
    allow_focus: [FocusHandle; 2],
    /// The context menu, while one is open.
    menu: MenuSlot,
    /// The row the pointer is over and when it got there, for the hover fade. Only this row is
    /// animated, however long the list.
    hover: Option<(usize, Instant)>,
    /// How much hover fill `render_rows` draws on which row this frame.
    hover_paint: Option<(usize, f32)>,
    /// The selection plate, while it glides.
    glide: Option<Glide>,
    /// The row whose selection fill the plate draws this frame, and the plate's top in list
    /// content coordinates.
    glide_paint: Option<(usize, Pixels)>,
    /// When the last one-step keyboard move happened, to tell a held key from a press.
    last_step: Option<Instant>,
    /// Crumb count of the folder shown, for the direction of the next slide.
    shown_depth: usize,
    /// The new folder's listing coming in.
    slide: Option<Slide>,
    /// What a drag over the list would drop on (x9 item 10), drawn while the drag lasts.
    drop_target: Option<DropTarget>,
    /// Folders a drag has sprung open since it started; the window steps back that many when it
    /// ends (x9 item 16).
    spring_opens: usize,
    /// Whether a task waits for the drag to end to step back.
    spring_watch: bool,
    /// When the list last auto-scrolled under a drag.
    last_edge_scroll: Option<Instant>,
    /// The marquee, from the press that may start it to the release (x9 item 19).
    marquee: Option<Marquee>,
    /// The item drag leaving the window, handed to the OS drag once (spec x8 §3).
    departure: dnd::Departure,
    /// The Columns view's private listings, widths and scroll (Y4 U5).
    columns: columns::ColumnsState,
    _subscriptions: Vec<Subscription>,
}

/// A press that may turn into a marquee, and the marquee once the pointer has moved
/// (x9 item 19; the maths is in `state::marquee`).
struct Marquee {
    /// Where the press landed, in window coordinates.
    press: Point<Pixels>,
    /// The press in content space: x from the list's left edge, y from the top of the first row,
    /// so the rectangle keeps its corner while the list scrolls.
    origin: (f32, f32),
    /// The pointer now, in window coordinates.
    pointer: Point<Pixels>,
    /// The selection the marquee starts again from at every move: nothing for a plain marquee,
    /// the selection at the press for Ctrl and Shift.
    base: Selection,
    mode: marquee::Mode,
    /// The pointer has moved far enough: the rectangle is drawn and selects.
    running: bool,
    last_tick: Instant,
    /// The grid rows and columns (the rows only, in the list) last selected, so a move that
    /// changes nothing costs nothing.
    last_hits: Option<(Range<usize>, Range<usize>)>,
}

/// How often the marquee scrolls the list while the pointer waits near an edge.
const MARQUEE_TICK: Duration = Duration::from_millis(16);

/// What a drag held over the list would drop on (x9 item 10): the folder row or tile under the
/// pointer (a row only in its Name column), or else the folder the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropTarget {
    Row(usize),
    Here,
}

/// The band at the list's top and bottom edge where a drag scrolls it, and the pause between
/// steps.
const EDGE_BAND: f32 = 28.0;
const EDGE_STEP: Duration = Duration::from_millis(70);

impl Explorer {
    /// Shows the rows of `listing`, with the filter controls of `filter_row` above them while
    /// `search` is active. `transfers` takes the jobs it starts.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        listing: Entity<Listing>,
        view: Entity<ViewState>,
        thumbnails: Entity<Thumbnails>,
        search: Entity<Search>,
        filter_row: Entity<FilterRow>,
        transfers: Entity<Transfers>,
        layout: Entity<WindowLayout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let compress_sheet = cx.new(CompressSheet::new);
        let sources = listing.read(cx).sources().clone();
        let unlock_sheet = cx.new(|cx| UnlockSheet::new(sources.clone(), window, cx));
        let subscriptions = vec![
            // Writing turned on or off: the toolbar's New, Paste, Rename and Delete change.
            cx.subscribe(&sources, |_, _, event: &SourcesEvent, cx| {
                if matches!(event, SourcesEvent::WritingChanged) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &transfers,
                window,
                |this, _, event: &TransfersEvent, window, cx| match event {
                    TransfersEvent::Finished(done) => this.job_finished(done, window, cx),
                    // The Transfers window follows these.
                    TransfersEvent::Show | TransfersEvent::Joined | TransfersEvent::Busy => {}
                },
            ),
            cx.subscribe_in(
                &compress_sheet,
                window,
                |this, _, event: &CompressSheetEvent, window, cx| match event {
                    CompressSheetEvent::Submit(request) => {
                        let drop = this.compress_drop.take();
                        this.compress_with(request.clone(), drop, window, cx);
                    }
                },
            ),
            cx.observe(&compress_sheet, |_, _, cx| cx.notify()),
            cx.observe(&unlock_sheet, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |_, _, _: &SearchEvent, cx| cx.notify()),
            cx.observe(&thumbnails, |_, _, cx| cx.notify()),
            cx.observe(&layout, |_, _, cx| cx.notify()),
            cx.observe_global_in::<dnd::DropRequests>(window, |this, window, cx| {
                for (items, target) in dnd::DropRequests::take(cx) {
                    let items = items.into_iter().map(HostPath::external).collect();
                    this.drop_into(items, HostPath::external(target), window, cx);
                }
                for (selection, target) in dnd::DropRequests::take_entries(cx) {
                    this.copy_out_to(selection, target, window, cx);
                }
                for items in dnd::DropRequests::take_bins(cx) {
                    let items: Vec<HostPath> = items.into_iter().map(HostPath::external).collect();
                    if this.guard_open(&items, cx) {
                        this.recycle(items, window, cx);
                    }
                }
                for selection in dnd::DropRequests::take_disk_bins(cx) {
                    this.trash_dropped(selection, window, cx);
                }
            }),
            cx.observe_global_in::<SpringState>(window, |this, window, cx| {
                if let Some(key) = SpringState::take_fired(cx, window.window_handle().window_id()) {
                    this.spring_open(key, window, cx);
                }
            }),
            cx.observe_global::<DeviceAccess>(|_, cx| cx.notify()),
            // The history is shared by every window: its labels are on this window's menus, and
            // a sidebar change made here is announced here (file steps announce themselves).
            cx.observe_global_in::<History>(window, |this, window, cx| {
                let (recorded, from_sidebar) = History::recorded(cx);
                if recorded != this.seen_steps {
                    this.seen_steps = recorded;
                    if from_sidebar
                        && window.is_window_active()
                        && let Some(label) = History::label_of(cx, false)
                    {
                        this.show_toast(label.to_owned(), cx);
                    }
                }
                cx.notify();
            }),
            cx.subscribe(&view, |this, _, _: &ViewEvent, cx| {
                // The other layout has other row heights: start at the top.
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }),
            cx.observe_in(&listing, window, |this, listing, window, cx| {
                // A menu belongs to the folder it was opened in.
                if this.follow_folder(&listing, cx) {
                    this.menu.dismiss(window, cx);
                    this.renaming = None;
                    this.emoji_hover = false;
                    this.name_bar = None;
                    this.label_pass = None;
                    this.label_task = None;
                    this.mac_labels.clear();
                }
                this.follow_rename(&listing, cx);
                this.start_label_pass(&listing, cx);
                this.apply_pending_select(&listing, window, cx);
                this.apply_pending_menu(window, cx);
                if this.scroll_restore.is_some()
                    && matches!(listing.read(cx).state(), LoadState::Ready)
                    && let Some(offset) = this.scroll_restore.take()
                {
                    this.scroll.0.borrow().base_handle.set_offset(offset);
                }
                cx.notify();
            }),
            cx.subscribe(
                &listing,
                |this, _listing, event: &ListingEvent, cx| match event {
                    ListingEvent::CursorMoved => this.reveal_cursor(cx),
                    // `Search` resets on this; the list has nothing to do.
                    ListingEvent::ResultsDropped | ListingEvent::HitsDeleted(_) => {}
                },
            ),
        ];
        let scroll = UniformListScrollHandle::new();
        let h_scrollbar = {
            let handle = scroll.0.borrow().base_handle.clone();
            cx.new(|_| crate::components::h_scrollbar::HScrollbar::new(handle))
        };
        Self {
            listing,
            view,
            renaming: None,
            emoji_hover: false,
            name_bar: None,
            seen_steps: crate::state::history::History::recorded(cx).0,
            prompt_open: false,
            collapse_on_release: None,
            slow_click: Default::default(),
            ops_notice: None,
            toast: None,
            toast_show: None,
            pending_select: None,
            pending_folder: None,
            transfers,
            compress_sheet,
            unlock_sheet,
            compress_drop: None,
            thumbnails,
            grid_width: Rc::new(Cell::new(Pixels::ZERO)),
            grid_columns: icon_grid::UNMEASURED_COLUMNS,
            search,
            filter_row,
            details_shown: true,
            layout,
            bar_width: Rc::new(Cell::new(Pixels::ZERO)),
            bar_hidden: Vec::new(),
            bar_motion: None,
            customizing: false,
            sheet_motion: None,
            sheet_height: Rc::new(Cell::new(Pixels::ZERO)),
            ranges: Vec::new(),
            name_width: Rc::new(Cell::new(Pixels::ZERO)),
            visible_rows: Cell::new((0, 0)),
            folder_cache: FolderCache::default(),
            size_fades: Default::default(),
            clear_focus: cx.focus_handle().tab_stop(true),
            scroll,
            h_scrollbar,
            focus: cx.focus_handle(),
            shown: None,
            scroll_memory: Default::default(),
            scroll_restore: None,
            typed: TypeBuffer::default(),
            allow_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            menu: MenuSlot::default(),
            hover: None,
            hover_paint: None,
            glide: None,
            glide_paint: None,
            last_step: None,
            shown_depth: 0,
            label_pass: None,
            label_task: None,
            mac_labels: std::collections::HashMap::new(),
            slide: None,
            drop_target: None,
            spring_opens: 0,
            spring_watch: false,
            last_edge_scroll: None,
            marquee: None,
            departure: dnd::Departure::default(),
            columns: columns::ColumnsState::new(cx),
            _subscriptions: subscriptions,
        }
    }

    /// A new folder starts at the top. True when the folder changed.
    fn follow_folder(&mut self, listing: &Entity<Listing>, cx: &App) -> bool {
        let location = listing.read(cx).location();
        let shown = location.map(|location| (location.source(), location.node()));
        let depth = location.map_or(0, |location| location.crumbs().len());
        if shown != self.shown {
            // The first folder of the window appears as it is; every later one slides in.
            self.slide = self.shown.and(shown).map(|_| Slide::Waiting {
                offset: slide_offset(self.shown_depth, depth),
            });
            let now = Instant::now();
            let left = self.scroll.0.borrow().base_handle.offset();
            if let Some(old) = self.shown {
                self.scroll_memory.leave(old, left, now);
            }
            self.scroll_restore = shown.and_then(|key| self.scroll_memory.arrive(&key, now));
            self.shown = shown;
            self.shown_depth = depth;
            self.hover = None;
            self.glide = None;
            self.typed.clear();
            // A refusal belongs to the folder it was said about (another tab included).
            self.ops_notice = None;
            self.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(Pixels::ZERO, Pixels::ZERO));
            return true;
        }
        false
    }

    /// Starts the label pass over the folder shown once it is listed (spec 3.8, S8 part c): on
    /// this computer a throttled read-back of the files' own labels, on a Mac disk the Finder
    /// tags as row colours. Once per folder; leaving the folder drops the task.
    fn start_label_pass(&mut self, listing: &Entity<Listing>, cx: &mut Context<Self>) {
        use crate::state::label_pass;
        let shown = listing.read(cx);
        if shown.in_results() || *shown.state() != LoadState::Ready {
            return;
        }
        let Some(location) = shown.location() else {
            return;
        };
        let key = (location.source(), location.node());
        if self.label_pass == Some(key) {
            return;
        }
        self.label_pass = Some(key);
        if let Some(folder) = shown.host_folder_path(cx) {
            // Windows keeps no labels on folders; Unix ones may carry xattrs.
            let names: Vec<String> = (0..shown.len())
                .filter_map(|position| shown.row(position))
                .filter(|row| cfg!(unix) || row.entry.kind != NodeKind::Directory)
                .take(label_pass::MAX_HOST_ITEMS)
                .map(|row| row.entry.name.to_owned())
                .collect();
            self.label_task = Some(cx.spawn(async move |this, cx| {
                for chunk in names.chunks(label_pass::HOST_CHUNK) {
                    let paths: Vec<std::path::PathBuf> =
                        chunk.iter().map(|name| folder.join(name)).collect();
                    let done = cx
                        .background_executor()
                        .spawn(async move { label_pass::host_chunk(&paths) })
                        .await;
                    if done.took > 0
                        && this
                            .update(cx, |_, cx| {
                                crate::state::labels::touch(cx);
                                cx.notify();
                            })
                            .is_err()
                    {
                        return;
                    }
                    if done.reads > 0 {
                        cx.background_executor()
                            .timer(label_pass::PER_FILE * done.reads)
                            .await;
                    }
                }
            }));
        } else {
            let fs = std::sync::Arc::clone(location.fs());
            let nodes: Vec<NodeId> = (0..shown.len())
                .filter_map(|position| shown.row(position))
                .take(label_pass::MAX_MAC_ITEMS)
                .map(|row| row.entry.node)
                .collect();
            self.label_task = Some(cx.spawn(async move |this, cx| {
                for chunk in nodes.chunks(label_pass::MAC_CHUNK) {
                    let (fs, chunk) = (std::sync::Arc::clone(&fs), chunk.to_vec());
                    let found = cx
                        .background_executor()
                        .spawn(async move { label_pass::mac_chunk(fs.as_ref(), &chunk) })
                        .await;
                    if found.is_empty() {
                        continue;
                    }
                    let alive = this.update(cx, |this, cx| {
                        if this.label_pass == Some(key) {
                            this.mac_labels.extend(found);
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// True while the folder is drawn as tiles.
    fn icons(&self, cx: &App) -> bool {
        self.view.read(cx).mode() == ViewMode::Icons
    }

    /// Side of a tile: the roomy density draws larger ones.
    fn tile_side() -> f32 {
        match Density::default() {
            Density::Roomy => icon_grid::TILE_ROOMY,
            Density::Compact | Density::Regular => icon_grid::TILE_REGULAR,
        }
    }

    /// Height of one scrolled item: a list row, or a row of tiles.
    fn item_height(&self, cx: &App) -> Pixels {
        if self.icons(cx) {
            px(icon_grid::row_height(Self::tile_side()))
        } else {
            Density::default().row_height()
        }
    }

    /// The scrolled item that holds list `position`.
    fn item_of(&self, position: usize, cx: &App) -> usize {
        if self.icons(cx) {
            icon_grid::row_of(position, self.grid_columns)
        } else {
            position
        }
    }

    /// Scrolls the cursor row into view with the smallest movement: nothing if it is fully
    /// visible, otherwise to the nearer edge.
    fn reveal_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(position) = self.listing.read(cx).cursor() else {
            return;
        };
        let item = self.item_of(position, cx);
        let item_height = self.item_height(cx);
        let above = {
            let state = self.scroll.0.borrow();
            let top = -state.base_handle.offset().y;
            item_height * item < top
        };
        // A non-strict scroll does nothing for a fully visible row; for one out of view, the
        // strategy names the edge it lands on.
        let strategy = if above {
            ScrollStrategy::Top
        } else {
            ScrollStrategy::Bottom
        };
        self.scroll.scroll_to_item(item, strategy);
        cx.notify();
    }

    /// Whole positions visible in the list, at least one: in the icon view, whole rows of tiles.
    fn page_rows(&self, cx: &App) -> usize {
        let height = self
            .scroll
            .0
            .borrow()
            .last_item_size
            .map(|size| size.item.height);
        let rows = height.map_or(1, |height| {
            (height / self.item_height(cx)).floor().max(1.0) as usize
        });
        if self.icons(cx) {
            rows * self.grid_columns
        } else {
            rows
        }
    }

    fn move_cursor(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        let from = self.listing.read(cx).cursor();
        self.listing
            .update(cx, |listing, cx| listing.move_cursor(motion, extend, cx));
        let to = self.listing.read(cx).cursor();
        let one_step = !extend && matches!(motion, Motion::Up | Motion::Down) && !self.icons(cx);
        let now = Instant::now();
        self.glide = None;
        if one_step
            && let (Some(from), Some(to)) = (from, to)
            && from.abs_diff(to) == 1
            && motion::glides(self.last_step, now, motion::reduced(cx))
        {
            // The plate glides only between two rows already on screen; a move that scrolls is
            // shown at once.
            let (scroll_y, height) = {
                let state = self.scroll.0.borrow();
                (
                    state.base_handle.offset().y,
                    state.base_handle.bounds().size.height,
                )
            };
            let row_height = Density::default().row_height();
            if row_fully_visible(from, scroll_y, height, row_height)
                && row_fully_visible(to, scroll_y, height, row_height)
            {
                self.glide = Some(Glide {
                    from,
                    to,
                    tween: Tween::new(now, motion::QUICK),
                });
            }
        }
        self.last_step = one_step.then_some(now);
    }

    /// One step up (`forward == false`) or down: a row of the list, or a whole row of tiles.
    fn step_vertical(&mut self, forward: bool, extend: bool, cx: &mut Context<Self>) {
        let motion = if !self.icons(cx) {
            if forward { Motion::Down } else { Motion::Up }
        } else if forward {
            Motion::PageDown(self.grid_columns)
        } else {
            Motion::PageUp(self.grid_columns)
        };
        self.move_cursor(motion, extend, cx);
    }

    /// One tile left or right. Does nothing in the list, where the keys are not bound.
    fn step_across(&mut self, forward: bool, extend: bool, cx: &mut Context<Self>) {
        if self.columns_drawn(cx) {
            // Columns: Left goes back a column, Right into the selected folder.
            if !extend {
                self.columns_step(forward, cx);
            }
            return;
        }
        if !self.icons(cx) {
            cx.propagate();
            return;
        }
        self.move_cursor(if forward { Motion::Down } else { Motion::Up }, extend, cx);
    }

    fn move_up(&mut self, _: &file_list::MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step_vertical(false, false, cx);
    }

    fn move_down(&mut self, _: &file_list::MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step_vertical(true, false, cx);
    }

    fn move_left(&mut self, _: &file_list::MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.step_across(false, false, cx);
    }

    fn move_right(&mut self, _: &file_list::MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.step_across(true, false, cx);
    }

    fn select_left(&mut self, _: &file_list::SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.step_across(false, true, cx);
    }

    fn select_right(&mut self, _: &file_list::SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.step_across(true, true, cx);
    }

    fn page_up(&mut self, _: &file_list::PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(Motion::PageUp(self.page_rows(cx)), false, cx);
    }

    fn page_down(&mut self, _: &file_list::PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(Motion::PageDown(self.page_rows(cx)), false, cx);
    }

    fn move_to_first(
        &mut self,
        _: &file_list::MoveToFirst,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_cursor(Motion::First, false, cx);
    }

    fn move_to_last(&mut self, _: &file_list::MoveToLast, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(Motion::Last, false, cx);
    }

    fn select_up(&mut self, _: &file_list::SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step_vertical(false, true, cx);
    }

    fn select_down(&mut self, _: &file_list::SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step_vertical(true, true, cx);
    }

    fn select_page_up(
        &mut self,
        _: &file_list::SelectPageUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_cursor(Motion::PageUp(self.page_rows(cx)), true, cx);
    }

    fn select_page_down(
        &mut self,
        _: &file_list::SelectPageDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_cursor(Motion::PageDown(self.page_rows(cx)), true, cx);
    }

    fn select_to_first(
        &mut self,
        _: &file_list::SelectToFirst,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_cursor(Motion::First, true, cx);
    }

    fn select_to_last(
        &mut self,
        _: &file_list::SelectToLast,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_cursor(Motion::Last, true, cx);
    }

    /// Enter: a folder is opened; a file is left for the window, which opens Quick Look on it.
    fn open(&mut self, _: &file_list::Open, _: &mut Window, cx: &mut Context<Self>) {
        let on_file = {
            let listing = self.listing.read(cx);
            listing.cursor().is_some_and(|position| {
                (listing
                    .row(position)
                    .is_some_and(|row| !row.entry.is_browsable())
                    && !listing.is_archive_row(position))
                    || listing.is_package_row(position, cx)
            })
        };
        if on_file {
            cx.propagate();
        } else {
            self.listing
                .update(cx, |listing, cx| listing.activate_cursor(cx));
        }
    }

    /// Ctrl+Enter: in search results, shows the file under the cursor in its folder (what Enter
    /// did before it opened Quick Look). Nothing in a plain folder.
    fn show_in_folder(
        &mut self,
        _: &file_list::ShowInFolder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.listing.read(cx).in_results() {
            self.listing
                .update(cx, |listing, cx| listing.activate_cursor(cx));
        }
    }

    /// "Show original": goes to what the link or alias under the cursor points at.
    fn show_original(
        &mut self,
        _: &file_list::ShowOriginal,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.listing
            .update(cx, |listing, cx| listing.show_original_cursor(cx));
    }

    /// "Show package contents": goes inside the package under the cursor.
    fn show_package_contents(
        &mut self,
        _: &file_list::ShowPackageContents,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.listing
            .update(cx, |listing, cx| listing.open_package_cursor(cx));
    }

    /// Shift+Enter: opens the file under the cursor in its own app, for files of this computer.
    fn open_in_app(&mut self, _: &file_list::OpenInApp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.listing.read(cx).host_path_of_cursor(cx) {
            cx.open_with_system(&path);
        }
    }

    /// Space: Quick Look, unless it continues a name being typed. The window handles it.
    fn toggle_quick_look(
        &mut self,
        _: &quick_look::Toggle,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.name_bar.is_some() {
            self.bar_insert(" ", cx);
        } else if self.typed.is_active(Instant::now()) {
            self.type_text(" ", cx);
        } else {
            cx.propagate();
        }
    }

    fn select_all(&mut self, _: &file_list::SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.listing
            .update(cx, |listing, cx| listing.select_all(cx));
    }

    /// Opens the name bar in `mode`, or closes it when it is open in that mode already. A filter
    /// that is on stays on while the bar is switched to selecting.
    fn toggle_name_bar(&mut self, mode: NameBarMode, cx: &mut Context<Self>) {
        if self.search.read(cx).is_active() || self.renaming.is_some() {
            return;
        }
        match &self.name_bar {
            Some((open, _)) if *open == mode => self.close_name_bar(cx),
            Some((NameBarMode::Filter, _)) => {
                self.name_bar = Some((mode, RenameEdit::at_end("")));
                self.listing
                    .update(cx, |listing, cx| listing.set_filter("", cx));
            }
            _ => self.name_bar = Some((mode, RenameEdit::at_end(""))),
        }
        cx.notify();
    }

    /// Ends the bar, and the filter with it.
    fn close_name_bar(&mut self, cx: &mut Context<Self>) {
        if self.name_bar.take().is_some() {
            self.listing
                .update(cx, |listing, cx| listing.set_filter("", cx));
        }
        cx.notify();
    }

    /// Types `typed` into the name bar. Returns false when no bar is open.
    fn bar_insert(&mut self, typed: &str, cx: &mut Context<Self>) -> bool {
        let Some((_, text)) = self.name_bar.as_mut() else {
            return false;
        };
        text.insert(typed);
        self.bar_changed(cx);
        true
    }

    /// The bar's text changed: a filter narrows the folder at once.
    fn bar_changed(&mut self, cx: &mut Context<Self>) {
        if let Some((NameBarMode::Filter, text)) = &self.name_bar {
            let text = text.text().to_owned();
            self.listing
                .update(cx, |listing, cx| listing.set_filter(&text, cx));
        }
        cx.notify();
    }

    fn filter_folder(
        &mut self,
        _: &file_list::FilterFolder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_name_bar(NameBarMode::Filter, cx);
    }

    fn select_by_pattern(
        &mut self,
        _: &file_list::SelectByPattern,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_name_bar(NameBarMode::Select, cx);
    }

    fn invert_selection(
        &mut self,
        _: &file_list::InvertSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.listing
            .update(cx, |listing, cx| listing.invert_selection(cx));
    }

    fn bar_backspace(
        &mut self,
        _: &name_bar_keys::Backspace,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, text)) = self.name_bar.as_mut() {
            text.backspace();
            self.bar_changed(cx);
        }
    }

    fn bar_delete_word(
        &mut self,
        _: &name_bar_keys::DeleteWord,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, text)) = self.name_bar.as_mut() {
            let kept = text
                .text()
                .trim_end()
                .rfind(char::is_whitespace)
                .map_or(0, |at| at + 1);
            *text = RenameEdit::at_end(&text.text()[..kept]);
            self.bar_changed(cx);
        }
    }

    fn bar_clear(&mut self, _: &name_bar_keys::Clear, _: &mut Window, cx: &mut Context<Self>) {
        self.close_name_bar(cx);
    }

    /// Enter in the bar. Select: selects the matches and closes. Filter: opens the item under the
    /// cursor, or the first one left when there is no cursor.
    fn bar_commit(
        &mut self,
        _: &name_bar_keys::Commit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((mode, text)) = self.name_bar.clone() else {
            return;
        };
        match mode {
            NameBarMode::Select => {
                self.name_bar = None;
                let count = self
                    .listing
                    .update(cx, |listing, cx| listing.select_matching(text.text(), cx));
                let said = match count {
                    0 => "Nothing matches".to_owned(),
                    1 => "Selected 1 item".to_owned(),
                    n => format!("Selected {n} items"),
                };
                self.show_toast_with(said, None, None, cx);
                cx.notify();
            }
            NameBarMode::Filter => {
                self.listing.update(cx, |listing, cx| {
                    if listing.selected_positions(1).is_empty() {
                        listing.select_first(cx);
                    }
                });
                window.dispatch_action(Box::new(file_list::Open), cx);
            }
        }
    }

    /// Type-to-select. Keys bound to actions never get here: GPUI runs the bindings first and
    /// only offers the key to `on_key_down` listeners when no action handled it.
    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if let Some(renaming) = &mut self.renaming {
            // Typing and the clipboard keys; the caret keys are the `Edit*` actions.
            if field_key(&mut renaming.edit, keystroke, ANY_LENGTH, cx) != FieldKey::Ignored {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        // The pattern bar is a text field: typing, the caret and the clipboard are its own.
        if let Some((NameBarMode::Select, edit)) = &mut self.name_bar {
            if field_key(edit, keystroke, ANY_LENGTH, cx) != FieldKey::Ignored {
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        // Shift is how capitals are typed; the rest make the key a shortcut, not text.
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let Some(text) = keystroke.key_char.as_deref() else {
            return;
        };
        if self.name_bar.is_some() {
            if self.bar_insert(text, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.type_text(text, cx) {
            cx.stop_propagation();
        }
    }

    /// Feeds typed `text` to type-to-select. Returns true when the key was used.
    fn type_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let mut handled = false;
        for ch in text.chars().filter(|ch| !ch.is_control()) {
            let listing = self.listing.clone();
            self.typed.type_char(ch, now, |prefix| {
                listing.update(cx, |listing, cx| listing.select_prefix(prefix, cx))
            });
            // A space that is not part of a name is left for Quick Look.
            handled |= ch != ' ' || self.typed.is_active(now);
        }
        handled
    }

    // ---- context menus ----

    /// Opens `target`'s menu at `at`. Nothing opens when the target holds nothing.
    fn show_menu(
        &mut self,
        target: &MenuTarget,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visibility = self.layout.read(cx).visibility();
        let state = MenuState {
            built: BUILT,
            can_paste: false,
            sort: self.listing.read(cx).sort(),
            can_paste_files: FileClipboard::held(cx) != Held::Nothing,
            show_hidden: visibility.show_hidden,
            show_system: visibility.show_system,
            show_sidebar_hidden: false,
            mode: None,
            show_system_volumes: false,
            columns_unavailable: false,
        };
        let items = build(target, &state);
        self.show_items(items, at, window, cx);
    }

    /// Opens a menu of `items` at `at`. Nothing opens when there are none.
    fn show_items(
        &mut self,
        items: Vec<crate::components::menu::MenuItem>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            self.menu.clear();
            return;
        }
        // In the space map this view is not drawn, so its focus is not in the dispatch tree and
        // a chosen action would go nowhere (X4 item 12): leave the menu on the window's focus.
        let map = {
            let view = self.view.read(cx);
            view.mode() == ViewMode::SpaceMap && view.disk().is_none() && !view.recycle()
        };
        let focus = (!map).then(|| self.focus.clone());
        self.menu
            .show(items, at, focus, window, cx, |this, _, _, cx| {
                this.menu.clear();
                cx.notify();
            });
    }

    /// The target for the selected rows, when any are selected.
    fn rows_target(&self, cx: &App) -> Option<MenuTarget> {
        let listing = self.listing.read(cx);
        let source = listing.source_facts(cx)?;
        let in_search = listing.in_results();
        let rows: Vec<RowFacts> = listing
            .selected_positions(MAX_ROW_FACTS)
            .into_iter()
            .filter_map(|position| listing.row(position).map(|row| (position, row)))
            .map(|(position, row)| {
                let folder = row.entry.is_browsable();
                RowFacts {
                    folder,
                    disk_image: is_disk_image(row.entry.name, folder),
                    package: listing.is_package_row(position, cx),
                    original: listing.is_link_row(position),
                    picture: !folder && is_picture(row.entry.name),
                    label: row.entry.flags.label(),
                    archive: listing
                        .is_archive_row(position)
                        .then(|| archives::archive_stem(row.entry.name)),
                }
            })
            .collect();
        (!rows.is_empty()).then(|| MenuTarget::Rows {
            source,
            rows,
            in_search,
            compress_name: self.compress_stem(cx),
        })
    }

    /// The archive name the one-click Compress makes for the selection, without its ending.
    fn compress_stem(&self, cx: &App) -> String {
        let listing = self.listing.read(cx);
        let single = (listing.selected_count() == 1)
            .then(|| listing.selected_positions(1).first().copied())
            .flatten()
            .and_then(|position| listing.row(position))
            .map(|row| (row.entry.name.to_owned(), row.entry.is_browsable()));
        let parent = listing.host_folder_path(cx).and_then(|folder| {
            folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        compress::default_stem(
            single
                .as_ref()
                .map(|(name, folder)| (name.as_str(), *folder)),
            parent.as_deref(),
        )
    }

    /// A right press on the row at `position`: a row that is not selected is selected first; one
    /// that is selected keeps the selection it is part of.
    fn right_press_row(
        &mut self,
        position: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.slow_click.cancel();
        let selected = self
            .listing
            .read(cx)
            .row(position)
            .is_some_and(|row| row.selected);
        if !selected {
            self.listing.update(cx, |listing, cx| {
                listing.click(position, Click::Replace, cx)
            });
        }
        if let Some(target) = self.rows_target(cx) {
            self.show_menu(&target, event.position, window, cx);
        }
    }

    /// The item menu for the folder's item called `name`, opened from the space map: the item
    /// is selected first, then the menu is the one a list row gets.
    pub fn menu_for_name(
        &mut self,
        name: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self
            .listing
            .update(cx, |listing, cx| listing.select_name(name, cx));
        if !found {
            return;
        }
        if let Some(target) = self.rows_target(cx) {
            self.show_menu(&target, at, window, cx);
        }
    }

    /// A name is being edited in place: the command palette keeps out of its way.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// The open menu, for a view that stands in for the list (the space map).
    pub fn menu_layer(&self) -> Option<AnyElement> {
        self.menu.entity().map(IntoElement::into_any_element)
    }

    /// A right press on empty space: the selection clears and the folder's menu opens.
    fn right_press_empty(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.listing
            .update(cx, |listing, cx| listing.clear_selection(cx));
        let Some(source) = self.listing.read(cx).source_facts(cx) else {
            return;
        };
        let in_search = self.listing.read(cx).in_results();
        self.show_menu(&MenuTarget::Folder { source, in_search }, at, window, cx);
    }

    /// A right press on the column header.
    fn right_press_header(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let listing = self.listing.read(cx);
        let target = MenuTarget::ColumnHeader {
            in_search: listing.in_results(),
            resource_fork: listing.resource_forks(),
        };
        self.show_menu(&target, at, window, cx);
    }

    /// The Menu key and Shift+F10: the menu of the cursor row, or of the folder when the list
    /// has no cursor.
    fn open_menu(&mut self, _: &menu_keys::Open, window: &mut Window, cx: &mut Context<Self>) {
        let (cursor, selected) = {
            let listing = self.listing.read(cx);
            (listing.cursor(), listing.selected_count())
        };
        let Some(position) = cursor else {
            let at = self.row_anchor(0, self.icons(cx));
            self.right_press_empty(at, window, cx);
            return;
        };
        if selected == 0 {
            self.listing.update(cx, |listing, cx| {
                listing.click(position, Click::Replace, cx)
            });
        }
        let at = self.row_anchor(position, self.icons(cx));
        if let Some(target) = self.rows_target(cx) {
            self.show_menu(&target, at, window, cx);
        }
    }

    /// Where a menu opened from the keyboard goes: inside the name column, under the row's
    /// middle, so the menu does not cover the row.
    fn row_anchor(&self, position: usize, icons: bool) -> Point<Pixels> {
        let state = self.scroll.0.borrow();
        let bounds = state.base_handle.bounds();
        let offset = state.base_handle.offset();
        if icons {
            let side = Self::tile_side();
            let columns = self.grid_columns.max(1);
            let (row, column) = (position / columns, position % columns);
            return point(
                bounds.left()
                    + px(icon_grid::INSET + (side + icon_grid::GAP) * column as f32 + side / 2.0),
                bounds.top() + offset.y + px(icon_grid::row_height(side)) * row as f32 + px(side),
            );
        }
        let row = Density::default().row_height();
        point(
            bounds.left() + space::S48,
            bounds.top() + offset.y + row * position + row,
        )
    }

    fn sort_column(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        self.listing.update(cx, |listing, cx| {
            let spec = SortSpec {
                column,
                ..listing.sort()
            };
            listing.set_sort(spec, cx);
        });
        self.remember_sort(cx);
    }

    fn sort_direction(&mut self, descending: bool, cx: &mut Context<Self>) {
        self.listing.update(cx, |listing, cx| {
            let spec = SortSpec {
                descending,
                ..listing.sort()
            };
            listing.set_sort(spec, cx);
        });
        self.remember_sort(cx);
    }

    fn sort_folders_first(&mut self, cx: &mut Context<Self>) {
        self.listing.update(cx, |listing, cx| {
            let spec = SortSpec {
                folders_first: !listing.sort().folders_first,
                ..listing.sort()
            };
            listing.set_sort(spec, cx);
        });
        self.remember_sort(cx);
    }

    /// Saves the folder sort chosen here as the default for windows opened later. Search results
    /// keep their own order and write nothing.
    fn remember_sort(&mut self, cx: &mut Context<Self>) {
        let listing = self.listing.read(cx);
        if listing.in_results() {
            return;
        }
        let sort = listing.sort();
        self.layout.update(cx, |layout, cx| {
            if let Some(write) = layout.set_sort(sort) {
                layout.save(write, cx);
            }
        });
    }

    /// Puts one line per selected row on the clipboard.
    fn copy_rows(&mut self, kind: CopyKind, cx: &mut Context<Self>) {
        let listing = self.listing.read(cx);
        let lines: Vec<String> = listing
            .selected_positions(usize::MAX)
            .into_iter()
            .filter_map(|position| row_text(listing, position, kind, cx))
            .collect();
        if !lines.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        }
    }

    /// "Duplicate": a copy of each selected item beside it, named "name (2)".
    fn duplicate(&mut self, _: &context::Duplicate, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.selected_host_paths(cx);
        if items.is_empty() || !self.guard_open(&items, cx) {
            return;
        }
        let Some(parent) = items
            .iter()
            .find_map(|item| item.path().parent())
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
        self.queue_host(
            items,
            parent,
            HostOp::Duplicate,
            Conflict::KeepBoth,
            window,
            cx,
        );
    }

    /// Queues a copy, move or duplicate of files of this computer. How it ends comes back to
    /// [`Self::job_finished`].
    fn queue_host(
        &mut self,
        items: Vec<HostPath>,
        dest: std::path::PathBuf,
        op: HostOp,
        conflict: impl Into<ops::Resolve>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ops_notice = None;
        let spec = Spec {
            work: Work::Host {
                items,
                op,
                conflict: conflict.into(),
            },
            dest,
            total_bytes: None,
            resource_forks: false,
            origin: Some(window.window_handle()),
            place: None,
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
        cx.notify();
    }

    /// "Open in terminal": in the selected folder, else the folder shown.
    fn open_terminal(&mut self, _: &context::OpenTerminal, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected_host_paths(cx);
        let dir = match selected.as_slice() {
            [one] if one.path().is_dir() => Some(one.path().to_path_buf()),
            _ => self.listing.read(cx).host_folder_path(cx),
        };
        let Some(dir) = dir else {
            self.ops_notice =
                Some("A terminal opens in a folder of this computer, and this is not one.".into());
            cx.notify();
            return;
        };
        if let Err(error) = ops::launch::open_terminal(&dir) {
            self.ops_notice = Some(format!("The terminal did not open: {error}").into());
            cx.notify();
        }
    }

    /// "Checksum...": the file's Properties, where the Checksum section calculates it.
    fn checksum_item(
        &mut self,
        _: &context::ChecksumItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.dispatch_action(Box::new(crate::keymap::workspace::Properties), cx);
    }

    /// "Hide or show": flips each selected item. Where it means a rename (no hidden attribute),
    /// the user is asked first.
    fn toggle_hidden(
        &mut self,
        _: &context::ToggleHidden,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.selected_host_paths(cx);
        if items.is_empty() || !self.guard_open(&items, cx) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            if !cfg!(windows) {
                let answer = this
                    .update_in(cx, |this, window, cx| {
                        this.prompt_open = true;
                        window.prompt(
                            gpui::PromptLevel::Warning,
                            "Hiding renames the item",
                            Some("Here an item is hidden by a dot at the start of its name. Its name changes."),
                            &["Rename", "Cancel"],
                            cx,
                        )
                    })
                    .ok();
                let Some(answer) = answer else {
                    return;
                };
                let result = answer.await;
                this.update(cx, |this, _| this.prompt_open = false).ok();
                if !matches!(result, Ok(0)) {
                    return;
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.run_op(window, cx, move || {
                    let mut outcome = OpOutcome::default();
                    for item in &items {
                        let now = ops::launch::is_hidden(item.path());
                        if let Err(error) = ops::launch::toggle_hidden(item.path(), now) {
                            outcome.error = Some(error.to_string());
                            break;
                        }
                    }
                    outcome
                });
            })
            .ok();
        })
        .detach();
    }

    /// "Select all of this kind".
    fn select_same_kind(
        &mut self,
        _: &context::SelectSameKind,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.listing.update(cx, |listing, cx| {
            listing.select_same_kind(cx);
        });
    }

    fn copy_folder_path(
        &mut self,
        _: &context::CopyFolderPath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listing = self.listing.read(cx);
        let text = listing.host_folder_path(cx).map_or_else(
            || {
                listing.location().map(|location| {
                    let names: Vec<&str> = location
                        .crumbs()
                        .iter()
                        .map(|crumb| crumb.name.as_ref())
                        .collect();
                    names.join("/")
                })
            },
            |path| Some(path.display().to_string()),
        );
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// "Pin to sidebar" on a folder row.
    fn pin_folder(&mut self, _: &context::PinFolder, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_host_paths(cx);
        if let Some(item) = paths.first() {
            crate::state::pins::pin(cx, item.path());
        }
    }

    /// "Pin to sidebar" on the folder shown.
    fn pin_current_folder(
        &mut self,
        _: &context::PinCurrentFolder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.listing.read(cx).host_folder_path(cx) {
            crate::state::pins::pin(cx, &path);
        }
    }

    /// "Share": the system share sheet for the selected host files.
    fn share(&mut self, _: &context::Share, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<std::path::PathBuf> = self
            .selected_host_paths(cx)
            .iter()
            .map(|item| item.path().to_path_buf())
            .collect();
        if !paths.is_empty() && !crate::platform::shell::share(window, &paths) {
            self.ops_notice = Some("Sharing is not available here yet.".into());
            cx.notify();
        }
    }

    /// "Send with Hop": the selected host files go to a paired device the user picks.
    fn send_with_hop(&mut self, _: &context::SendWithHop, _: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<std::path::PathBuf> = self
            .selected_host_paths(cx)
            .iter()
            .map(|item| item.path().to_path_buf())
            .collect();
        if paths.is_empty() {
            return;
        }
        if let Some(hop) = crate::state::hop::Hop::shared(cx) {
            hop.update(cx, |hop, cx| hop.choose_and_send(paths, cx));
        }
    }

    /// "Open with": the system chooser of apps for the file under the cursor.
    fn open_with(&mut self, _: &context::OpenWith, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.listing.read(cx).host_path_of_cursor(cx) {
            crate::state::extras::note_file(cx, &path);
            if !crate::platform::shell::open_with(window, &path) {
                self.ops_notice = Some("The app chooser is not available here yet.".into());
                cx.notify();
            }
        }
    }

    /// "Set as desktop background": the picture under the cursor, set off the UI thread.
    fn set_wallpaper(
        &mut self,
        _: &context::SetWallpaper,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.listing.read(cx).host_path_of_cursor(cx) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { crate::platform::shell::set_wallpaper(&path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ops_notice = Some(match done {
                    Ok(()) => "Desktop background changed.".into(),
                    Err(e) => format!("Could not change the desktop background: {e}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Label the selection with `colour` (1 to 7), or clear it (0). The table is in memory; the
    /// file is written off the UI thread.
    fn label_selection(&mut self, colour: u8, cx: &mut Context<Self>) {
        let paths: Vec<std::path::PathBuf> = self
            .selected_host_paths(cx)
            .iter()
            .map(|item| item.path().to_path_buf())
            .collect();
        if paths.is_empty() || !crate::state::labels::set(&paths, colour) {
            return;
        }
        crate::state::labels::touch(cx);
        cx.notify();
        // The store is saved and each file written through off the UI thread; a refusing kind of
        // file (Unsupported) is silent, a real failure is one toast.
        cx.spawn(async move |this, cx| {
            let failures = cx
                .background_executor()
                .spawn(async move {
                    crate::state::labels::save();
                    let mut failures: Vec<String> = Vec::new();
                    for path in &paths {
                        if let Err(error) = crate::state::label_sync::write_through(path) {
                            let name = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            failures.push(format!("Could not save the label to {name}: {error}"));
                        }
                    }
                    crate::state::labels::save();
                    failures
                })
                .await;
            let Some(first) = failures.first().cloned() else {
                return;
            };
            let text = match failures.len() {
                1 => first,
                more => format!("{first} and {} more", more - 1),
            };
            this.update(cx, |this, cx| this.show_toast_with(text, None, None, cx))
                .ok();
        })
        .detach();
    }

    /// Rotate the picture under the cursor a quarter turn, off the UI thread.
    fn rotate(&mut self, quarters: i8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.listing.read(cx).host_path_of_cursor(cx) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { ops::rotate::rotate_file(&path, quarters) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ops_notice = done
                    .err()
                    .map(|e| format!("Could not rotate the picture: {e}").into());
                // The thumbnail and the modified time changed: read the folder again.
                this.listing.update(cx, |listing, cx| listing.refresh(cx));
                cx.notify();
            });
        })
        .detach();
    }

    /// One-click Compress: the selection into "<name>.zip" beside it, at the normal level, as a
    /// job in the footer's queue.
    fn compress_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = compress::Request {
            format: WriteFormat::Zip,
            level: compress::DEFAULT_LEVEL,
            name: self.compress_stem(cx),
            password: None,
            split: None,
        };
        self.compress_with(request, None, window, cx);
    }

    /// "Compress...": the sheet for the selection, starting on the same name.
    fn compress_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_host_paths(cx).is_empty() {
            return;
        }
        let stem = self.compress_stem(cx);
        self.compress_drop = None;
        self.compress_sheet.update(cx, |sheet, cx| {
            sheet.open(compress_sheet::TITLE, &stem, window, cx);
        });
    }

    /// Queues the compress of the selection with what the sheet (or the one-click item) chose.
    fn compress_with(
        &mut self,
        request: compress::Request,
        drop: Option<(Vec<HostPath>, std::path::PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (items, folder) = match drop {
            Some((items, folder)) => (items, Some(folder)),
            None => (self.selected_host_paths(cx), None),
        };
        if items.is_empty() || !self.guard_open(&items, cx) {
            return;
        }
        let sources: Vec<std::path::PathBuf> =
            items.iter().map(|item| item.path().to_path_buf()).collect();
        let file = compress::file_name(&request.name, request.format);
        let dest = match folder {
            Some(folder) => folder.join(&file),
            None => match compress::destination(&sources, &file) {
                Some(dest) => dest,
                None => return,
            },
        };
        self.ops_notice = None;
        let spec = Spec {
            work: Work::Compress {
                format: request.format,
                sources,
                level: request.level,
                password: request.password,
                split: request.split,
            },
            dest,
            total_bytes: None,
            resource_forks: false,
            origin: Some(window.window_handle()),
            place: None,
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
        cx.notify();
    }

    /// Extracts each selected archive: into the folder shown (`choose` false), or into a folder
    /// the system prompt asks for. Each archive is one job.
    fn extract_selected(
        &mut self,
        mode: ExtractMode,
        choose: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (archives, folder, sources) = {
            let listing = self.listing.read(cx);
            let archives: Vec<std::path::PathBuf> = listing
                .selected_positions(MAX_OP_ITEMS)
                .into_iter()
                .filter(|position| listing.is_archive_row(*position))
                .filter_map(|position| listing.host_path_of(position, cx))
                .collect();
            (
                archives,
                listing.host_folder_path(cx),
                listing.sources().clone(),
            )
        };
        if archives.is_empty() {
            return;
        }
        let transfers = self.transfers.clone();
        let origin = Some(window.window_handle());
        let start = move |dest: std::path::PathBuf, cx: &mut App| {
            for path in archives {
                let request = ExtractRequest {
                    mode,
                    dest: dest.clone(),
                    transfers: transfers.clone(),
                    origin,
                };
                sources.update(cx, |sources, cx| sources.extract_archive(path, request, cx));
            }
        };
        if choose {
            self.transfers.update(cx, |transfers, cx| {
                transfers.pick_folder("Extract here", cx, move |_, dest, cx| start(dest, cx));
            });
        } else if let Some(folder) = folder {
            start(folder, cx);
        }
    }

    /// A job ended: a window showing a folder it changed reads it again, and the window that
    /// asked says so, with "Show" for an extract or a compress and "Undo" for a copy or a move.
    fn job_finished(&mut self, done: &Finished, window: &mut Window, cx: &mut Context<Self>) {
        let listing = self.listing.read(cx);
        let on_device = done.device.is_some_and(|(source, dir)| {
            listing
                .location()
                .is_some_and(|location| location.source() == source && location.node() == dir)
        });
        let changed = on_device
            || done
                .folders
                .iter()
                .any(|folder| listing.shows_host_folder(folder, cx));
        let ours = done.origin == Some(window.window_handle());
        let host = done.host.as_ref().filter(|_| ours);
        if let Some(host) = host {
            // A cut holding what was moved is used up. One cut since then stays.
            FileClipboard::spend(&host.spent, cx);
            // Only where it can be seen: the window may have moved on while the job ran.
            if self.listing.read(cx).shows_host_folder(&host.dest, cx) {
                self.pending_select = host.select.clone().map(|name| (name, false));
            }
        }
        if changed || host.is_some() {
            self.listing.update(cx, |listing, cx| listing.refresh(cx));
        }
        if !ours {
            return;
        }
        match &done.text {
            Some(text) if done.host.as_ref().is_some_and(|host| host.undoable) => {
                self.show_toast(text.clone(), cx)
            }
            Some(text) => self.show_toast_with(
                text.clone(),
                done.reveal.as_ref().map(|_| "Show"),
                done.reveal.clone(),
                cx,
            ),
            None => self.dismiss_toast(cx),
        }
        cx.notify();
    }

    /// The toast's "Show": selects `path` in its folder, going there first when this window shows
    /// another.
    pub fn show_result(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        self.pending_select = Some((name.to_string_lossy().into_owned(), false));
        self.pending_folder = Some(parent.to_path_buf());
        if self.listing.read(cx).shows_host_folder(parent, cx) {
            self.listing.update(cx, |listing, cx| listing.refresh(cx));
        } else {
            let parent = parent.to_path_buf();
            self.listing
                .update(cx, |listing, cx| listing.show_host_folder(parent, cx));
        }
    }

    /// A double-click on the row at `position`, the same in every view that shows items. A folder
    /// (or an archive) opens in place. A file does what Enter does: a file of this computer opens
    /// in its own app; any other goes to Quick Look through the window (X8 B1: the double-click
    /// on a file used to do nothing).
    fn open_row(&mut self, position: usize, cx: &mut Context<Self>) {
        let (file, path) = {
            let listing = self.listing.read(cx);
            let file = listing
                .row(position)
                .is_some_and(|row| !row.entry.is_browsable() && !listing.is_archive_row(position))
                || listing.is_package_row(position, cx);
            let path = if file && !listing.is_package_row(position, cx) {
                listing.pick_path_of(position, cx)
            } else {
                None
            };
            (file, path)
        };
        if !file {
            self.listing
                .update(cx, |listing, cx| listing.activate(position, cx));
        } else if let Some(path) = path {
            cx.open_with_system(&path);
        } else {
            // Enter's route: the list's `open` hands a file to the window, which opens Quick Look
            // on the cursor row.
            if self.listing.read(cx).cursor() != Some(position) {
                self.listing.update(cx, |listing, cx| {
                    listing.click(position, Click::Replace, cx)
                });
            }
            cx.dispatch_action(&file_list::Open);
        }
    }

    /// A left press on the row at `position`.
    fn press_row(
        &mut self,
        position: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The empty area below the rows clears the selection; a row press must not reach it.
        cx.stop_propagation();
        let modifiers = event.modifiers;
        let (alone, on_name) = {
            let listing = self.listing.read(cx);
            (
                listing.selected_count() == 1 && listing.row(position).is_some_and(|r| r.selected),
                self.icons(cx) || self.in_name_column(event.position.x),
            )
        };
        let delay = crate::state::slow_click::double_click_time();
        let name = self
            .listing
            .read(cx)
            .row(position)
            .map(|row| row.entry.name.to_owned())
            .unwrap_or_default();
        let slow = self.slow_click.press(
            (position, &name),
            event.click_count,
            !modifiers.shift && !modifiers.secondary(),
            on_name,
            alone,
            (Instant::now(), delay),
        );
        if let Some(token) = slow {
            let name = name.clone();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(delay).await;
                this.update_in(cx, |this, window, cx| {
                    let still = this.slow_click.due(token)
                        && this.renaming.is_none()
                        && !cx.has_active_drag()
                        && this
                            .listing
                            .read(cx)
                            .row(position)
                            .is_some_and(|row| row.entry.name == name)
                        && this.listing.read(cx).selected_count() == 1
                        && this.listing.read(cx).cursor() == Some(position);
                    if still {
                        this.start_rename(window, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
        if event.click_count >= 2 && !modifiers.shift && !modifiers.secondary() {
            // In the file picker a double-click on a file picks it; a folder opens as usual.
            let on_file = crate::picker::active().is_some()
                && !self.listing.read(cx).in_results()
                && self
                    .listing
                    .read(cx)
                    .row(position)
                    .is_some_and(|row| !row.entry.is_browsable());
            if on_file {
                cx.dispatch_action(&crate::keymap::pick::Accept);
            } else {
                self.open_row(position, cx);
            }
            return;
        }
        self.collapse_on_release = None;
        // A press on the row outside its Name column can start a marquee; the selection it
        // starts from is the one before this press changes it.
        if !self.icons(cx) && !self.in_name_column(event.position.x) {
            self.begin_marquee(event, cx);
        }
        let in_selection = {
            let listing = self.listing.read(cx);
            listing.selected_count() > 1 && listing.row(position).is_some_and(|row| row.selected)
        };
        if in_selection && !modifiers.shift && !modifiers.secondary() {
            self.collapse_on_release = Some(position);
            return;
        }
        let click = if modifiers.shift {
            Click::Extend
        } else if modifiers.secondary() {
            Click::Toggle
        } else {
            Click::Replace
        };
        self.listing
            .update(cx, |listing, cx| listing.click(position, click, cx));
    }

    /// The rows of the visible `range`. Exactly one element per position.
    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let end = range.end;
        let range_for_visible = range.clone();
        let listing = self.listing.read(cx);
        let resource_column = listing.resource_forks();
        let in_results = listing.in_results();
        if !in_results {
            self.folder_cache.clear();
        }
        self.visible_rows.set((range.start, range.end));
        let thumbs = self.thumbnails.read(cx);
        let mut wants = Vec::new();
        let edge = thumbnails::edge_for(f32::from(Density::default().icon_size()));
        // Disk Atlas's own labels live on host files; the folder is looked up once per paint.
        let label_folder = (!in_results)
            .then(|| listing.host_folder_path(cx))
            .flatten();
        let list_kind = if in_results {
            ListKind::Results
        } else if label_folder.is_some() {
            ListKind::Host
        } else {
            ListKind::Disk
        };
        let columns_on = self.columns_drawn(cx);
        let widths = if columns_on {
            col_widths::Widths::name_only(self.active_width(cx))
        } else {
            self.layout.read(cx).column_widths(list_kind)
        };
        let folder_width = widths.of(Col::Folder);
        self.name_width.set(widths.of(Col::Name));
        let known_here = label_folder
            .as_deref()
            .map(crate::state::pins::known_children)
            .unwrap_or_default();
        let rows = range
            .map(|position| match listing.row(position) {
                Some(row) => {
                    let hover = self
                        .hover_paint
                        .and_then(|(at, amount)| (at == position).then_some(amount));
                    let under_plate = self.glide_paint.is_some_and(|(to, _)| to == position);
                    let (picture, fresh, wait) = thumbnail_of(
                        listing,
                        thumbs,
                        &row,
                        (position, edge, false),
                        &mut wants,
                        cx,
                    );
                    let folder_icon = (row.entry.kind == NodeKind::Directory)
                        .then(|| crate::state::pins::known_icon(&known_here, row.entry.name))
                        .flatten();
                    let file_row =
                        FileRow::new(&row, position, resource_column, listing.local_times())
                            .widths(widths);
                    let file_row = if columns_on {
                        file_row.compact(row.entry.is_browsable())
                    } else {
                        file_row
                    };
                    let swap = self.size_fades.note(
                        label_folder.as_deref(),
                        row.entry.name,
                        file_row.size_text(),
                        Instant::now(),
                        crate::theme::motion::QUICK.duration,
                    );
                    let mut file_row = file_row
                        .folder_icon(folder_icon)
                        .size_swap(swap)
                        .system(listing.system_of(&row))
                        .dimmed(picker_dims(&row))
                        .label(match label_folder.as_ref() {
                            Some(folder) => crate::state::labels::get(&folder.join(row.entry.name)),
                            None => self.mac_labels.get(&row.entry.node).copied().unwrap_or(0),
                        })
                        .thumbnail(picture)
                        .fresh(fresh)
                        .wait(wait)
                        .hover(hover)
                        .under_plate(under_plate)
                        .editing(self.edit_of(position))
                        .on_rename_outside(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            // A press on the emoji bar picks an emoji; the rename goes on.
                            if !this.emoji_hover {
                                this.commit_rename(window, cx);
                            }
                        }))
                        .on_rename_pointer(cx.listener(
                            |this, pointer: &crate::components::text_line::FieldPointer, _, cx| {
                                this.edit(cx, |edit| pointer.apply(edit));
                            },
                        ));
                    if in_results {
                        match_ranges(row.entry.name, listing.terms(), &mut self.ranges);
                        let folder = listing.folder_of(position).unwrap_or_default();
                        // The end of a path tells two results apart: cut from the middle.
                        let fitted = self.folder_cache.fit(window, folder.clone(), folder_width);
                        let full = (fitted != folder).then_some(folder);
                        file_row = file_row
                            .in_results(fitted, self.ranges.clone())
                            .folder_full(full);
                    }
                    if let Some(decorate) = self.dnd_decorate(position, cx) {
                        file_row = file_row.decorate(decorate);
                    }
                    if let Some(drag) = self.drag_source(position, cx) {
                        file_row = file_row.drag_source(drag);
                    }
                    let file_row = file_row
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.hover_row(position, *hovered, cx);
                        }))
                        .on_mouse_down(cx.listener(
                            move |this, event: &MouseDownEvent, window, cx| {
                                this.press_row(position, event, window, cx);
                            },
                        ))
                        .on_context_menu(cx.listener(
                            move |this, event: &MouseDownEvent, window, cx| {
                                this.right_press_row(position, event, window, cx);
                            },
                        ));
                    fade_dim(file_row, position, row.entry.name, FileRow::dim_level, cx)
                }
                None => row_frame().into_any_element(),
            })
            .collect();
        let thumbnails = self.thumbnails.clone();
        cx.defer(move |cx| thumbnails.update(cx, |t, cx| t.want(wants, cx)));
        if in_results {
            // Sorting the rest of a large result set starts work; keep that out of the paint.
            let listing = self.listing.clone();
            cx.defer(move |cx| {
                listing.update(cx, |listing, cx| listing.ensure_sorted_through(end, cx));
            });
        }
        // The folder rows on screen are measured first (host sizes); the listing waits for
        // scrolling to settle before it asks, and does the asking off the paint.
        let listing = self.listing.clone();
        let visible = range_for_visible;
        cx.defer(move |cx| {
            listing.update(cx, |listing, cx| listing.note_visible(visible, cx));
        });
        rows
    }

    // ---------------------------------------------------------------------------------------
    // Host file operations (R8)
    // ---------------------------------------------------------------------------------------

    // ---------------------------------------------------------------------------------------
    // Drag and drop (x1 3.7)
    // ---------------------------------------------------------------------------------------

    /// What to hang on a row or tile. A host row drags the selection as paths and, when it is a
    /// folder, takes drops; a host archive row takes drops for a new archive. A row of a disk,
    /// an image or an archive drags its selection out (copied, never moved).
    fn dnd_decorate(&self, position: usize, cx: &Context<Self>) -> Option<Decorate> {
        let listing = self.listing.read(cx);
        let row = listing.row(position)?;
        let folder = row.entry.kind == NodeKind::Directory;
        if HostPath::of(listing, position, cx).is_none() {
            // The release of a press inside a selection (x9 item 11) must reach every row, drag
            // source or not: without it a plain click after Ctrl+A never narrows the selection.
            let on_release_only = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                this.release_row(position, cx);
            });
            // Not the host's: only a plain row of a disk, image or archive drags out.
            if listing.in_results() || listing.source_facts(cx).is_none_or(|facts| facts.host) {
                return Some(Box::new(move |element: Stateful<Div>| {
                    element.on_click(on_release_only)
                }));
            }
            // A writable folder of a phone or camera also takes host files dropped on it.
            let takes_files = listing
                .portable_row_folder(position, cx)
                .is_some_and(|target| target.writer.writable());
            let on_files = cx.listener(move |this, dragged: &DragPaths, window, cx| {
                crate::state::drag_flight::note_drop();
                if !this.drop_is_for_row(position, window, cx) {
                    this.drop_paths_here(dragged, window, cx);
                } else if let Some(target) = this.listing.read(cx).portable_row_folder(position, cx)
                {
                    let paths = dragged
                        .get()
                        .iter()
                        .map(|item| item.path().to_path_buf())
                        .collect();
                    this.copy_to_device(paths, target, window, cx);
                }
            });
            let on_external_files =
                cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
                    crate::state::drag_flight::note_drop();
                    if !this.drop_is_for_row(position, window, cx) {
                        this.drop_external_here(dropped, window, cx);
                    } else if let Some(target) =
                        this.listing.read(cx).portable_row_folder(position, cx)
                    {
                        if this.take_dragged_rows(dropped, &target, window, cx) {
                            return;
                        }
                        this.copy_to_device(dropped.paths().to_vec(), target, window, cx);
                    }
                });
            let on_rows = cx.listener(move |this, dragged: &DragEntries, window, cx| {
                crate::state::drag_flight::note_drop();
                let Some(selection) = dragged.get() else {
                    return;
                };
                let target = if this.drop_is_for_row(position, window, cx) {
                    this.listing.read(cx).portable_row_folder(position, cx)
                } else {
                    this.listing.read(cx).portable_here(cx)
                };
                if let Some(target) = target {
                    this.drop_rows_on(&selection, target, window, cx);
                }
            });
            let (mark, colors) = (self.row_mark(position, cx), Theme::get(cx).colors);
            return Some(Box::new(move |element: Stateful<Div>| {
                let element = element.on_click(on_release_only);
                if takes_files {
                    let element = match mark {
                        Some(strength) => dnd::mark(element, &colors, strength),
                        None => element,
                    };
                    element
                        .on_drop(on_files)
                        .on_drop(on_external_files)
                        .on_drop(on_rows)
                } else {
                    element
                }
            }));
        }
        let archive = listing.is_archive_row(position);
        // A drop on the rest of the row, outside its Name column, is for the open folder.
        let on_entries = cx.listener(move |this, dragged: &DragEntries, window, cx| {
            crate::state::drag_flight::note_drop();
            if !this.drop_is_for_row(position, window, cx) {
                this.drop_entries_here(dragged, window, cx);
                return;
            }
            let target = HostPath::of(this.listing.read(cx), position, cx);
            if let (Some(target), Some(selection)) = (target, dragged.get()) {
                this.copy_out_to(selection, target.path().to_path_buf(), window, cx);
            }
        });
        let on_archive = cx.listener(move |this, dragged: &DragPaths, window, cx| {
            crate::state::drag_flight::note_drop();
            if !this.drop_is_for_row(position, window, cx) {
                this.drop_paths_here(dragged, window, cx);
                return;
            }
            let target = HostPath::of(this.listing.read(cx), position, cx);
            if let Some(target) = target {
                this.add_to_new_archive(dragged.get(), target, window, cx);
            }
        });
        let on_archive_external = cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
            crate::state::drag_flight::note_drop();
            if !this.drop_is_for_row(position, window, cx) {
                this.drop_external_here(dropped, window, cx);
                return;
            }
            let target = HostPath::of(this.listing.read(cx), position, cx);
            if let Some(target) = target {
                if this.refuse_direct_drop(dropped, cx) {
                    return;
                }
                let items = dropped.paths().iter().cloned().map(HostPath::external);
                this.add_to_new_archive(items.collect(), target, window, cx);
            }
        });
        let on_drop = cx.listener(move |this, dragged: &DragPaths, window, cx| {
            crate::state::drag_flight::note_drop();
            if !this.drop_is_for_row(position, window, cx) {
                this.drop_paths_here(dragged, window, cx);
                return;
            }
            let target = HostPath::of(this.listing.read(cx), position, cx);
            if let Some(target) = target {
                this.drop_into(dragged.get(), target, window, cx);
            }
        });
        let on_external = cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
            crate::state::drag_flight::note_drop();
            if !this.drop_is_for_row(position, window, cx) {
                this.drop_external_here(dropped, window, cx);
                return;
            }
            let target = HostPath::of(this.listing.read(cx), position, cx);
            if let Some(target) = target {
                if let Some(selection) = crate::state::drag_stage::claim(dropped.paths()) {
                    this.copy_out_to(selection, target.path().to_path_buf(), window, cx);
                    return;
                }
                let items = dropped.paths().iter().cloned().map(HostPath::external);
                this.drop_into(items.collect(), target, window, cx);
            }
        });
        let on_release = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            this.release_row(position, cx);
        });
        let (mark, colors) = (self.row_mark(position, cx), Theme::get(cx).colors);
        Some(Box::new(move |element: Stateful<Div>| {
            let mut element = element.on_click(on_release);
            if (folder || archive)
                && let Some(strength) = mark
            {
                element = dnd::mark(element, &colors, strength);
            }
            if folder {
                element = element
                    .on_drop(on_drop)
                    .on_drop(on_external)
                    .on_drop(on_entries);
            } else if archive {
                // Never into the archive itself: the drop makes a new one beside it.
                element = element.on_drop(on_archive).on_drop(on_archive_external);
            }
            element
        }))
    }

    /// The drag source of the row or tile at `position`: a host row drags the selection as
    /// paths; a row of a disk, an image or an archive drags its selection out (copied, never
    /// moved); a result row on the host drags like one. A list row hangs it on its Name column only, so a
    /// press on the rest of the row can start the marquee (x9 item 19); a tile hangs it on the
    /// whole tile ([`Explorer::tile_decorate`]).
    fn drag_source(&self, position: usize, cx: &Context<Self>) -> Option<Decorate> {
        let listing = self.listing.read(cx);
        let row = listing.row(position)?;
        let name = SharedString::from(row.entry.name.to_owned());
        let glyph = if row.entry.kind == NodeKind::Directory {
            Glyph::Folder
        } else {
            Glyph::from_class(classify_entry(row.entry.name, false, None))
        };
        let this = cx.entity();
        // A search hit on the host drags out like a row of the folder: it is a real file.
        if HostPath::of_hit(listing, position, cx).is_none() {
            if listing.in_results() || listing.source_facts(cx).is_none_or(|facts| facts.host) {
                return None;
            }
            return Some(Box::new(move |element: Stateful<Div>| {
                element.on_drag(
                    DragEntries::default(),
                    move |dragged, offset, window, cx| {
                        let selection =
                            this.update(cx, |this, cx| this.drag_start_entries(position, cx));
                        let count = selection.as_ref().map_or(1, |s| s.items.len().max(1));
                        dragged.set(selection, name.clone(), glyph);
                        let flight = this.read(cx).gather_flight(position, offset, window, cx);
                        DragGhost::rows(name.clone(), glyph, count, flight, cx)
                    },
                )
            }));
        }
        Some(Box::new(move |element: Stateful<Div>| {
            element.on_drag(DragPaths::default(), move |dragged, offset, window, cx| {
                let paths = this.update(cx, |this, cx| this.drag_start(position, cx));
                let count = paths.len().max(1);
                dragged.set(paths, name.clone(), glyph);
                let flight = this.read(cx).gather_flight(position, offset, window, cx);
                DragGhost::rows(name.clone(), glyph, count, flight, cx)
            })
        }))
    }

    /// The gather of a drag that starts on `position` (Y2 item 28): the grabbed item and the
    /// selected rows or tiles in view near it fly from where they sit to the stack at the
    /// pointer. `offset` is the pointer minus the grabbed element's origin. Work is bounded by
    /// the rows in view, never by the selection, so the drag starts at once.
    fn gather_flight(
        &self,
        position: usize,
        offset: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<drag_flight::Flight> {
        let listing = self.listing.read(cx);
        let icons = self.icons(cx);
        let item = f32::from(self.item_height(cx)).max(1.);
        let (top, height) = {
            let state = self.scroll.0.borrow();
            (
                -f32::from(state.base_handle.offset().y),
                f32::from(state.base_handle.bounds().size.height),
            )
        };
        let first = (top.max(0.) / item).floor() as usize;
        let last = (((top + height) / item).ceil() as usize).min(first + 512);
        let columns = self.grid_columns.max(1);
        let visible = if icons {
            first * columns..last * columns
        } else {
            first..last
        };
        let picked = drag_flight::pick(
            position,
            visible,
            |at| listing.is_position_selected(at),
            drag_flight::MAX_FLYERS,
        );
        let pointer = window.mouse_position();
        let origin = (
            f32::from(pointer.x - offset.x),
            f32::from(pointer.y - offset.y),
        );
        let (tile, icon) = (Self::tile_side(), f32::from(metrics::ICON));
        let flyers = picked
            .into_iter()
            .filter_map(|at| {
                let row = listing.row(at)?;
                let glyph = if row.entry.kind == NodeKind::Directory {
                    Glyph::Folder
                } else {
                    Glyph::from_class(classify_entry(row.entry.name, false, None))
                };
                // The icon's spot in its cell: left and centred in a list row, centred at the
                // top of a tile.
                let (delta, inset) = if icons {
                    (
                        drag_flight::tile_delta(at, position, columns, tile),
                        ((tile - icon) / 2., (tile - icon) / 2.),
                    )
                } else {
                    (
                        drag_flight::list_delta(at, position, item),
                        (0., (item - icon) / 2.),
                    )
                };
                Some(drag_flight::Flyer {
                    from: (origin.0 + delta.0 + inset.0, origin.1 + delta.1 + inset.1),
                    glyph,
                })
            })
            .collect::<Vec<_>>();
        (!flyers.is_empty()).then(|| drag_flight::Flight {
            start: Instant::now(),
            window: window.window_handle().window_id(),
            cursor_offset: (f32::from(offset.x), f32::from(offset.y)),
            flyers,
            drops: drag_flight::drops(),
        })
    }

    /// The release flight (Y2 item 28): the stack's icons fly back to their rows, or shrink into
    /// the drop, for as long as it lasts. Never takes input.
    fn spread_overlay(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let spread = cx.try_global::<drag_flight::Spread>()?.clone();
        if spread.window != window.window_handle().window_id() {
            return None;
        }
        let elapsed = spread.start.elapsed();
        if drag_flight::finished(elapsed, spread.icons.len(), false) {
            cx.remove_global::<drag_flight::Spread>();
            return None;
        }
        window.request_animation_frame();
        let theme = Theme::get(cx);
        // The card goes at once, a little faster than the icons.
        let card_alpha = 1. - drag_flight::progress(elapsed, 0, false).min(1.);
        let (dx, dy) = crate::components::drag_ghost::card_offset();
        let mut layers = vec![
            gpui::deferred(
                gpui::anchored()
                    .position(point(px(spread.pointer.0 + dx), px(spread.pointer.1 + dy)))
                    .child(crate::components::drag_ghost::stack(
                        &spread.name,
                        spread.count,
                        card_alpha,
                        theme,
                    )),
            )
            .into_any_element(),
        ];
        for (index, icon) in spread.icons.iter().enumerate() {
            let t = drag_flight::progress(elapsed, index, false);
            let (alpha, scale) = drag_flight::spread_look(spread.kind, t);
            // The icons behind the front one appear as they leave the stack.
            let alpha = if index == 0 {
                alpha
            } else {
                alpha * (t / 0.25).min(1.)
            };
            let at = (
                icon.from.0 + (icon.to.0 - icon.from.0) * t,
                icon.from.1 + (icon.to.1 - icon.from.1) * t,
            );
            layers.push(
                gpui::deferred(
                    gpui::anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .relative()
                            .size_0()
                            .child(crate::components::drag_ghost::icon(
                                icon.glyph, at, scale, alpha, theme,
                            )),
                    ),
                )
                .into_any_element(),
            );
        }
        Some(
            div()
                .absolute()
                .size_0()
                .children(layers)
                .into_any_element(),
        )
    }

    /// What a tile of the icon view hangs on itself: the row's decoration and its drag source.
    fn tile_decorate(&self, position: usize, cx: &Context<Self>) -> Option<Decorate> {
        match (
            self.dnd_decorate(position, cx),
            self.drag_source(position, cx),
        ) {
            (Some(frame), Some(drag)) => {
                Some(Box::new(move |element: Stateful<Div>| drag(frame(element))))
            }
            (frame, None) => frame,
            (None, drag) => drag,
        }
    }

    /// A drag of disk, image or archive rows starts on row `position`: it carries the
    /// selection (the row alone when it was not selected).
    fn drag_start_entries(
        &mut self,
        position: usize,
        cx: &mut Context<Self>,
    ) -> Option<transfers::Selection> {
        self.departure.reset();
        self.slow_click.cancel();
        let selected = self.listing.read(cx).selected_positions(MAX_OP_ITEMS);
        if !selected.contains(&position) {
            self.listing.update(cx, |listing, cx| {
                listing.click(position, Click::Replace, cx)
            });
        }
        transfers::Selection::from_listing(self.listing.read(cx), cx)
            .map(|selection| selection.with_options_of(self.transfers.read(cx)))
    }

    /// Rows dragged out of a disk, image or archive land in the host folder `dest`: a copy-out
    /// job in the footer's queue (the source is only read).
    fn copy_out_to(
        &mut self,
        selection: transfers::Selection,
        dest: std::path::PathBuf,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ops_notice = None;
        self.transfers
            .update(cx, |transfers, cx| transfers.enqueue(selection, dest, cx));
        cx.notify();
    }

    /// Files dropped onto the archive `archive`: the Compress sheet, titled "Add to a new
    /// archive", for those files, writing beside the archive. The archive is never changed; the
    /// writer picks a free name ("name (2).zip") when the one asked for is taken.
    fn add_to_new_archive(
        &mut self,
        items: Vec<HostPath>,
        archive: HostPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<HostPath> = items
            .into_iter()
            .filter(|item| item.path() != archive.path())
            .collect();
        if items.is_empty() || !self.guard_open(&items, cx) {
            return;
        }
        let Some(folder) = archive.path().parent().map(std::path::Path::to_path_buf) else {
            return;
        };
        let stem = compress::archive_stem(archive.path());
        self.compress_drop = Some((items, folder));
        self.compress_sheet.update(cx, |sheet, cx| {
            sheet.open(compress_sheet::ADD_TITLE, &stem, window, cx);
        });
    }

    /// Whether the row at `position` takes a drop on itself: a folder or an archive of the host
    /// (a drop on an archive makes a new one beside it), or a writable folder of a phone or
    /// camera.
    fn row_takes_drop(&self, position: usize, cx: &App) -> bool {
        let listing = self.listing.read(cx);
        let Some(row) = listing.row(position) else {
            return false;
        };
        if HostPath::of(listing, position, cx).is_some() {
            return row.entry.kind == NodeKind::Directory || listing.is_archive_row(position);
        }
        !listing.in_results()
            && listing.source_facts(cx).is_some_and(|facts| !facts.host)
            && listing
                .portable_row_folder(position, cx)
                .is_some_and(|target| target.writer.writable())
    }

    /// Whether a drop on the list's empty space (or anywhere that is not a target row) goes into
    /// the open folder.
    fn here_takes_drop(&self, cx: &App) -> bool {
        let listing = self.listing.read(cx);
        HostPath::folder_of(listing, cx).is_some() || listing.portable_here(cx).is_some()
    }

    /// What a drop at window point `at` would land on (x9 item 10): a folder row only under the
    /// pointer inside its Name column (an icon tile: its picture and label), and the open folder
    /// everywhere else.
    fn target_at(&self, at: Point<Pixels>, cx: &App) -> DropTarget {
        let (bounds, scroll_y) = self.list_frame();
        let count = self.listing.read(cx).len();
        let icons = self.icons(cx);
        let position = if icons {
            let point = self.content_point(at);
            let rect = marquee::Rect::spanning(point, point);
            let columns = self.grid_columns;
            let (rows, across) = marquee::tile_span(&rect, columns, Self::tile_side(), count);
            marquee::tile_positions(rows, across, columns, count).next()
        } else {
            row_under(at, bounds, scroll_y, Density::default().row_height(), count)
        };
        let Some(position) = position else {
            return DropTarget::Here;
        };
        // A tile is a target all over its picture and label; a list row only in its Name column.
        let in_column = icons || self.in_name_column(at.x);
        if spring::row_is_target(self.row_takes_drop(position, cx), in_column) {
            DropTarget::Row(position)
        } else {
            DropTarget::Here
        }
    }

    /// Whether a drop that a row's handler received is for that row: the pointer is where
    /// [`Self::target_at`] says the row is the target.
    fn drop_is_for_row(&self, position: usize, window: &Window, cx: &App) -> bool {
        self.target_at(window.mouse_position(), cx) == DropTarget::Row(position)
    }

    /// The outline strength of row `position` while a drag is held over it as a target, `None`
    /// when it is not the target. It dips while the folder is about to spring open.
    fn row_mark(&self, position: usize, cx: &App) -> Option<f32> {
        (self.drop_target == Some(DropTarget::Row(position)) && cx.has_active_drag())
            .then(|| SpringState::strength(cx, &SpringKey::Row(position), motion::reduced(cx)).0)
    }

    /// A drag moves over (or off) the list at `at`: updates what a drop would land on, and the
    /// spring-loaded folder under the pointer.
    fn drag_over_list(
        &mut self,
        bounds: Bounds<Pixels>,
        at: Point<Pixels>,
        window: gpui::WindowId,
        cx: &mut Context<Self>,
    ) {
        self.watch_drag(cx);
        let target = bounds
            .contains(&at)
            .then(|| self.target_at(at, cx))
            .filter(|target| match target {
                DropTarget::Row(_) => true,
                DropTarget::Here => self.here_takes_drop(cx),
            });
        if self.drop_target != target {
            self.drop_target = target;
            cx.notify();
        }
        match target {
            Some(DropTarget::Row(position)) if self.is_folder_row(position, cx) => {
                SpringState::over(cx, SpringKey::Row(position), window);
            }
            _ => SpringState::leave_rows(cx),
        }
    }

    fn is_folder_row(&self, position: usize, cx: &App) -> bool {
        self.listing
            .read(cx)
            .row(position)
            .is_some_and(|row| row.entry.kind == NodeKind::Directory)
    }

    /// Runs while a drag is held over this window's list: when the drag ends (dropped, escaped
    /// or handed to the OS) the spring and the target are forgotten, and the folders the drag
    /// opened are closed again by stepping back, as Finder returns to where the drag began.
    fn watch_drag(&mut self, cx: &mut Context<Self>) {
        if self.spring_watch {
            return;
        }
        self.spring_watch = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let ended = this
                    .update(cx, |this, cx| {
                        if cx.has_active_drag() {
                            return false;
                        }
                        this.spring_watch = false;
                        this.drop_target = None;
                        SpringState::leave_all(cx);
                        let opened = std::mem::take(&mut this.spring_opens);
                        if opened > 0 {
                            let navigation = this.listing.read(cx).navigation().clone();
                            for _ in 0..opened {
                                navigation.update(cx, |navigation, cx| navigation.go_back(cx));
                            }
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(true);
                if ended {
                    break;
                }
            }
        })
        .detach();
    }

    /// A spring-loaded target waited long enough: opens its folder while the drag goes on.
    fn spring_open(&mut self, key: SpringKey, _: &mut Window, cx: &mut Context<Self>) {
        // Not `is_window_active`: a drag from another window or program hovers a window that is
        // not the active one, and the folder opens in it all the same (Y2 item 25).
        if !cx.has_active_drag() {
            return;
        }
        match key {
            SpringKey::Bin => {
                self.view.update(cx, |view, cx| view.show_recycle(cx));
            }
            SpringKey::Row(position) => {
                if !self.is_folder_row(position, cx) {
                    return;
                }
                self.listing
                    .update(cx, |listing, cx| listing.activate(position, cx));
            }
            SpringKey::Path(path) => {
                let listing = self.listing.read(cx);
                if listing.host_folder_path(cx).as_deref() == Some(path.as_path()) {
                    return;
                }
                let sources = listing.sources().clone();
                let navigation = listing.navigation().clone();
                crate::state::goto::go_to_host(&sources, &navigation, path, cx);
            }
        }
        self.spring_opens += 1;
        self.drop_target = None;
        cx.notify();
    }

    /// The paths of an item drag dropped in the open folder.
    fn drop_paths_here(
        &mut self,
        dragged: &DragPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::state::drag_flight::note_drop();
        if let Some(dir) = HostPath::folder_of(self.listing.read(cx), cx) {
            self.drop_into(dragged.get(), dir, window, cx);
        } else if let Some(target) = self.listing.read(cx).portable_here(cx) {
            let paths = dragged
                .get()
                .iter()
                .map(|item| item.path().to_path_buf())
                .collect();
            self.copy_to_device(paths, target, window, cx);
        }
    }

    /// Rows of a disk dragged from one of our windows dropped where only host files go: the
    /// drop is claimed (the stage stops) and the user is told. `true` when it was one.
    fn refuse_direct_drop(&mut self, dropped: &ExternalPaths, cx: &mut Context<Self>) -> bool {
        if crate::state::drag_stage::claim(dropped.paths()).is_none() {
            return false;
        }
        self.ops_notice = Some(dnd::NO_DIRECT_DROP.into());
        cx.notify();
        true
    }

    /// Rows of a disk dragged from another of our windows onto a device: copied straight
    /// across to a writable volume, refused where only host files go. `true` when the drop was
    /// one of those (the stage stops either way).
    fn take_dragged_rows(
        &mut self,
        dropped: &ExternalPaths,
        target: &PortableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(selection) = crate::state::drag_stage::claim(dropped.paths()) else {
            return false;
        };
        if !self.drop_rows_on(&selection, target.clone(), window, cx) {
            self.ops_notice = Some(dnd::NO_DIRECT_DROP.into());
            cx.notify();
        }
        true
    }

    /// Files from another program dropped in the open folder.
    fn drop_external_here(
        &mut self,
        dropped: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::state::drag_flight::note_drop();
        if let Some(dir) = HostPath::folder_of(self.listing.read(cx), cx) {
            if let Some(selection) = crate::state::drag_stage::claim(dropped.paths()) {
                self.copy_out_to(selection, dir.path().to_path_buf(), window, cx);
                return;
            }
            let items = dropped.paths().iter().cloned().map(HostPath::external);
            self.drop_into(items.collect(), dir, window, cx);
        } else if let Some(target) = self.listing.read(cx).portable_here(cx) {
            if self.take_dragged_rows(dropped, &target, window, cx) {
                return;
            }
            self.copy_to_device(dropped.paths().to_vec(), target, window, cx);
        }
    }

    /// Rows of a disk, image or archive dropped in the open folder.
    fn drop_entries_here(
        &mut self,
        dragged: &DragEntries,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::state::drag_flight::note_drop();
        let Some(selection) = dragged.get() else {
            return;
        };
        if let Some(dir) = HostPath::folder_of(self.listing.read(cx), cx) {
            self.copy_out_to(selection, dir.path().to_path_buf(), window, cx);
        } else if let Some(target) = self.listing.read(cx).portable_here(cx) {
            self.drop_rows_on(&selection, target, window, cx);
        }
    }

    /// The outline round the whole list while a drop would go into the folder it shows.
    fn drop_here_overlay(&self, colors: &Colors, cx: &App) -> Option<AnyElement> {
        if self.drop_target != Some(DropTarget::Here) || !cx.has_active_drag() {
            return None;
        }
        let outline = div()
            .id("drop-here")
            .absolute()
            .inset_0()
            .border_1()
            .border_color(colors.mark)
            .bg(colors.mark.opacity(0.06));
        Some(if motion::reduced(cx) {
            outline.into_any_element()
        } else {
            outline
                .with_animation("drop-here", motion::QUICK.animation(), |outline, t| {
                    outline.opacity(t)
                })
                .into_any_element()
        })
    }

    /// A drag moves over the list: near its top or bottom edge the list scrolls.
    fn edge_scroll(&mut self, event: &gpui::DragMoveEvent<DragPaths>, cx: &mut Context<Self>) {
        let (bounds, at) = (event.bounds, event.event.position);
        let band = gpui::px(EDGE_BAND);
        let up = at.y < bounds.top() + band;
        let down = at.y > bounds.bottom() - band;
        if !(up || down)
            || self
                .last_edge_scroll
                .is_some_and(|last| last.elapsed() < EDGE_STEP)
        {
            return;
        }
        self.last_edge_scroll = Some(Instant::now());
        let top = self.scroll.0.borrow().base_handle.logical_scroll_top().0;
        let target = if up { top.saturating_sub(1) } else { top + 1 };
        self.scroll.scroll_to_item(target, ScrollStrategy::Top);
        cx.notify();
    }

    /// The list's bounds on screen and how far it is scrolled (zero or negative).
    fn list_frame(&self) -> (Bounds<Pixels>, Pixels) {
        let state = self.scroll.0.borrow();
        (state.base_handle.bounds(), state.base_handle.offset().y)
    }

    /// Whether a press at window `x` is in the Name column of a list row: the one rule that
    /// splits a row between taking the item (drag, and the drop of unit B5) and the marquee.
    fn in_name_column(&self, x: Pixels) -> bool {
        let (bounds, _) = self.list_frame();
        // The list may be scrolled sideways: the rows moved with it.
        let scrolled = self.scroll.0.borrow().base_handle.offset().x;
        let left = bounds.left() + scrolled + metrics::ROW_INSET + metrics::ROW_PADDING;
        marquee::in_name_column(
            f32::from(x),
            f32::from(left),
            f32::from(self.name_width.get()),
        )
    }

    /// A window point in content space (see [`Marquee::origin`]).
    fn content_point(&self, at: Point<Pixels>) -> (f32, f32) {
        let (bounds, scroll_y) = self.list_frame();
        (
            f32::from(at.x - bounds.left()),
            f32::from(at.y - bounds.top() - scroll_y),
        )
    }

    /// A left press that may turn into a marquee: on empty space, or on a list row outside its
    /// Name column. Nothing is drawn or selected until the pointer has moved
    /// ([`marquee::THRESHOLD`]). The file picker allows it only when it takes many files.
    fn begin_marquee(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.marquee = None;
        let single_pick = crate::picker::active()
            .is_some_and(|args| args.mode != crate::picker::PickMode::OpenMultiple);
        if single_pick || self.listing.read(cx).is_empty() {
            return;
        }
        let mode = marquee::Mode::of(event.modifiers.secondary(), event.modifiers.shift);
        let base = match mode {
            marquee::Mode::Replace => Selection::new(),
            marquee::Mode::Toggle | marquee::Mode::Add => {
                self.listing.read(cx).selection_snapshot()
            }
        };
        self.marquee = Some(Marquee {
            press: event.position,
            origin: self.content_point(event.position),
            pointer: event.position,
            base,
            mode,
            running: false,
            last_tick: Instant::now(),
            last_hits: None,
        });
        // The next frame hangs the window-level listeners that follow the pointer.
        cx.notify();
    }

    /// The pointer moved while a marquee is pressed for or running.
    fn marquee_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(marquee) = self.marquee.as_mut() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The release was missed (outside the window, or before the listeners were hung).
            self.marquee = None;
            cx.notify();
            return;
        }
        marquee.pointer = event.position;
        if !marquee.running {
            let press = (f32::from(marquee.press.x), f32::from(marquee.press.y));
            let now = (f32::from(event.position.x), f32::from(event.position.y));
            if !marquee::started(press, now) {
                return;
            }
            marquee.running = true;
            marquee.last_tick = Instant::now();
            // The press that waited for its release (a click inside a selection) is now a marquee.
            self.collapse_on_release = None;
            self.marquee_ticker(window, cx);
        }
        self.marquee_update(cx);
    }

    /// The button went up: the selection stays as the marquee left it.
    fn marquee_end(&mut self, cx: &mut Context<Self>) {
        if self.marquee.take().is_some() {
            cx.notify();
        }
    }

    /// Selects what the rectangle from the press to the pointer covers.
    fn marquee_update(&mut self, cx: &mut Context<Self>) {
        let Some(marquee) = self.marquee.as_ref().filter(|marquee| marquee.running) else {
            return;
        };
        let rect = marquee::Rect::spanning(marquee.origin, self.content_point(marquee.pointer));
        let count = self.listing.read(cx).len();
        let icons = self.icons(cx);
        let columns = self.grid_columns;
        let hits = if icons {
            marquee::tile_span(&rect, columns, Self::tile_side(), count)
        } else {
            let row = f32::from(Density::default().row_height());
            (marquee::rows_in(&rect, row, count), 0..0)
        };
        cx.notify();
        let Some(marquee) = self.marquee.as_mut() else {
            return;
        };
        if marquee.last_hits.as_ref() == Some(&hits) {
            return;
        }
        let toggle = marquee.mode == marquee::Mode::Toggle;
        let base = std::mem::take(&mut marquee.base);
        let (rows, across) = hits.clone();
        let positions: Box<dyn Iterator<Item = usize>> = if icons {
            Box::new(marquee::tile_positions(rows, across, columns, count))
        } else {
            Box::new(rows)
        };
        self.listing.update(cx, |listing, cx| {
            listing.marquee_select(&base, positions, toggle, cx);
        });
        if let Some(marquee) = self.marquee.as_mut() {
            marquee.base = base;
            marquee.last_hits = Some(hits);
        }
    }

    /// While the marquee runs: scrolls the list when the pointer waits near its top or bottom
    /// edge, faster the further it is, and keeps the rectangle's selection current.
    fn marquee_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(MARQUEE_TICK).await;
                let going = this
                    .update(cx, |this, cx| this.marquee_tick(cx))
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        })
        .detach();
    }

    /// One step of the auto-scroll. False once the marquee is over.
    fn marquee_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(marquee) = self.marquee.as_mut().filter(|marquee| marquee.running) else {
            return false;
        };
        let now = Instant::now();
        let seconds = now
            .duration_since(marquee.last_tick)
            .as_secs_f32()
            .min(0.05);
        marquee.last_tick = now;
        let pointer_y = f32::from(marquee.pointer.y);
        let (bounds, scroll_y) = self.list_frame();
        let speed = marquee::scroll_speed(
            pointer_y,
            f32::from(bounds.top()),
            f32::from(bounds.bottom()),
        );
        if speed != 0.0 {
            // The list clamps the far end itself when it paints.
            let target = (scroll_y - px(speed * seconds)).min(Pixels::ZERO);
            if target != scroll_y {
                let handle = self.scroll.0.borrow().base_handle.clone();
                handle.set_offset(point(handle.offset().x, target));
                self.marquee_update(cx);
            }
        }
        true
    }

    /// The elements of a pressed-for or running marquee: the window-level listeners that follow
    /// the pointer, and the rectangle, clipped to the list.
    fn marquee_overlay(&self, colors: &Colors, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(marquee) = self.marquee.as_ref() else {
            return Vec::new();
        };
        let view = cx.entity();
        // Window-level listeners: the pointer is followed past the edge of the list, where the
        // list itself is no longer hovered.
        let follow = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved.update(cx, |this, cx| this.marquee_move(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        view.update(cx, |this, cx| this.marquee_end(cx));
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let mut out = vec![follow.into_any_element()];
        if marquee.running {
            let (bounds, scroll_y) = self.list_frame();
            let (width, height) = (bounds.size.width, bounds.size.height);
            let corner = |x: Pixels, y: Pixels| {
                (x.clamp(Pixels::ZERO, width), y.clamp(Pixels::ZERO, height))
            };
            let (x0, y0) = corner(px(marquee.origin.0), px(marquee.origin.1) + scroll_y);
            let (x1, y1) = corner(
                marquee.pointer.x - bounds.left(),
                marquee.pointer.y - bounds.top(),
            );
            out.push(
                div()
                    .absolute()
                    .left(x0.min(x1))
                    .top(y0.min(y1))
                    .w((x0 - x1).abs())
                    .h((y0 - y1).abs())
                    .rounded(radius::mark() / 2.)
                    .border_1()
                    .border_color(colors.mark.opacity(0.8))
                    .bg(colors.mark.opacity(0.12))
                    // Selected rows are solid accent, so an accent edge alone vanishes over
                    // them: a light ring inside it keeps the rectangle readable (y1 item 22).
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .rounded(radius::mark() / 2.)
                            .border_1()
                            .border_color(colors.on_mark.opacity(0.7)),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// The release of a plain press that waited (see `collapse_on_release`).
    fn release_row(&mut self, position: usize, cx: &mut Context<Self>) {
        if self.collapse_on_release.take() == Some(position) {
            self.listing.update(cx, |listing, cx| {
                listing.click(position, Click::Replace, cx)
            });
        }
    }

    /// A drag starts on `position`: the selection travels, or the row alone when it is not in it.
    fn drag_start(&mut self, position: usize, cx: &mut Context<Self>) -> Vec<HostPath> {
        self.departure.reset();
        self.slow_click.cancel();
        let selected = self.listing.read(cx).selected_positions(MAX_OP_ITEMS);
        if !selected.contains(&position) {
            self.listing.update(cx, |listing, cx| {
                listing.click(position, Click::Replace, cx)
            });
        }
        let listing = self.listing.read(cx);
        listing
            .selected_positions(MAX_OP_ITEMS)
            .into_iter()
            .filter_map(|position| HostPath::of_hit(listing, position, cx))
            .collect()
    }

    /// An item drag moved: when it has left the window it hands over to the OS drag, so it can
    /// land in another Disk Atlas window, on the desktop or in another app (spec x8 §3). Rows
    /// of a disk, an image or an archive are staged in the cache first (x9 D1); a drag with
    /// nothing to hand over ends at the edge with a toast. Windows only; elsewhere the drag
    /// stays inside the window.
    fn leave_window(
        &mut self,
        at: gpui::Point<Pixels>,
        leaving: Leaving,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(windows) {
            return;
        }
        let can_leave = match &leaving {
            Leaving::Host(paths, _) => !paths.is_empty(),
            Leaving::Volume(selection, _) => {
                selection.is_some() && crate::state::drag_stage::root().is_some()
            }
        };
        let step = self.departure.step(at, window.viewport_size(), can_leave);
        if step == dnd::HandOver::Stay {
            return;
        }
        // GPUI's drag ends here: the OS drag loop takes the capture and GPUI never sees the
        // release that would have ended it.
        crate::state::drag_flight::hand_over();
        cx.stop_active_drag(window);
        self.collapse_on_release = None;
        self.drop_target = None;
        if step == dnd::HandOver::Refuse {
            self.ops_notice = Some(dnd::NO_HOST_DRAG.into());
            cx.notify();
            return;
        }
        let (paths, look) = match leaving {
            Leaving::Host(paths, look) => (paths, look),
            Leaving::Volume(Some(selection), look) => {
                self.stage_out(selection, look, window, cx);
                return;
            }
            Leaving::Volume(None, _) => return,
        };
        let Some(drag) = crate::platform::shell::DragOut::new(window, paths, look) else {
            return;
        };
        // Never inside this handler (spec x8 §1): the task runs from GPUI's posted message,
        // with nothing borrowed, so the drag loop's nested messages reach GPUI safely. The item
        // IDs are made on the background executor first: they touch the disk (A2b).
        cx.spawn_in(window, async move |this, cx| {
            let drag = cx
                .background_executor()
                .spawn(async move { drag.prepare() })
                .await;
            let outcome = drag.run();
            tracing::debug!(?outcome, "drag out ended");
            this.update(cx, |this, cx| this.dragged_out(outcome, cx))
                .ok();
        })
        .detach();
    }

    /// Rows of a disk, an image or an archive left the window (x9 D1): they are copied into a
    /// stage folder while the OS drag runs, and the drop waits for that copy.
    fn stage_out(
        &mut self,
        selection: transfers::Selection,
        look: Option<DragLook>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = crate::platform::shell::StagedDragOut::new(window, selection, look) else {
            return;
        };
        // As for host paths: never inside this handler (spec x8 §1).
        cx.spawn_in(window, async move |this, cx| {
            let drag = cx
                .background_executor()
                .spawn(async move { drag.prepare() })
                .await;
            let (outcome, notice) = drag.run();
            tracing::debug!(?outcome, "staged drag out ended");
            if let Some(notice) = notice {
                this.update(cx, |this, cx| {
                    this.ops_notice = Some(notice.into());
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// The OS drag ended. A move took the items out of the folder shown, so it lists again.
    /// Undo does not cover drops outside the app.
    fn dragged_out(
        &mut self,
        outcome: crate::platform::shell::DragOutcome,
        cx: &mut Context<Self>,
    ) {
        if outcome == crate::platform::shell::DragOutcome::Moved {
            self.listing.update(cx, |listing, cx| listing.refresh(cx));
        }
    }

    /// Drop of `items` onto the folder `target`: move on one volume, copy across, Ctrl copies,
    /// Shift moves; refused with a sentence when it makes no sense.
    fn drop_into(
        &mut self,
        items: Vec<HostPath>,
        target: HostPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        let modifiers = window.modifiers();
        let paths: Vec<std::path::PathBuf> =
            items.iter().map(|item| item.path().to_path_buf()).collect();
        match dnd::decide(&paths, target.path(), modifiers.control, modifiers.shift) {
            Ok(effect) => {
                self.transfer(items, target, effect == dnd::Effect::Move, window, cx);
            }
            Err(refusal) => {
                self.ops_notice = Some(refusal.message().into());
                cx.notify();
            }
        }
    }

    /// The selected rows as host paths; empty in a folder that is not the host's.
    fn selected_host_paths(&self, cx: &App) -> Vec<HostPath> {
        let listing = self.listing.read(cx);
        listing
            .selected_positions(MAX_OP_ITEMS)
            .into_iter()
            .filter_map(|position| HostPath::of_hit(listing, position, cx))
            .collect()
    }

    /// Refuses (with a notice) when an item is, or holds, a disk or image that is open.
    fn guard_open(&mut self, items: &[HostPath], cx: &mut Context<Self>) -> bool {
        let open = self.listing.read(cx).open_disk_paths(cx);
        match ops::open_conflict(items, &open) {
            Some(item) => {
                let name = item
                    .path()
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                self.ops_notice = Some(
                    format!("\u{201c}{name}\u{201d} is open in Disk Atlas. Close it first.").into(),
                );
                cx.notify();
                false
            }
            None => true,
        }
    }

    /// Runs `job` on the background executor and applies its outcome here.
    fn run_op(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> OpOutcome + Send + 'static,
    ) {
        self.ops_notice = None;
        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx.background_executor().spawn(async move { job() }).await;
            this.update_in(cx, |this, _, cx| this.finish_op(outcome, cx))
                .ok();
        })
        .detach();
    }

    fn finish_op(&mut self, outcome: OpOutcome, cx: &mut Context<Self>) {
        // What was done is announced with its name and an Undo, unless the operation has words
        // of its own.
        let announce = outcome.steps.last().map(|step| step.label().to_owned());
        for step in outcome.steps {
            History::record(cx, step);
        }
        if let Some((step, redo)) = outcome.history
            && outcome.error.is_none()
        {
            History::finished(cx, step, redo);
        }
        self.ops_notice = outcome.error.map(SharedString::from);
        // Search results come back by themselves when the index has caught up with the change.
        let in_results = self.listing.read(cx).in_results();
        self.pending_select = outcome.select.filter(|_| !in_results);
        self.pending_folder = None;
        match outcome.toast.or(announce) {
            Some(text) => self.show_toast(text, cx),
            None => self.dismiss_toast(cx),
        }
        self.listing.update(cx, |listing, cx| {
            listing.drop_hits(&outcome.gone, cx);
            listing.refresh(cx)
        });
        cx.notify();
    }

    /// After a re-read: selects the name an operation asked for, and starts renaming it when
    /// that was asked.
    fn apply_pending_select(
        &mut self,
        listing: &Entity<Listing>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, rename)) = self.pending_select.clone() else {
            return;
        };
        if !matches!(listing.read(cx).state(), LoadState::Ready) {
            return;
        }
        let shown = listing.read(cx).host_folder_path(cx);
        if !select_is_due(self.pending_folder.as_deref(), shown.as_deref()) {
            return;
        }
        self.pending_select = None;
        self.pending_folder = None;
        let selected = listing.update(cx, |listing, cx| listing.select_name(&name, cx));
        if selected && rename {
            self.start_rename(window, cx);
        }
    }

    /// F2: edits the name of the row under the cursor in place.
    fn rename(&mut self, _: &host_ops::Rename, window: &mut Window, cx: &mut Context<Self>) {
        self.start_rename(window, cx);
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (position, target, name) = {
            let listing = self.listing.read(cx);
            let Some(position) = listing.cursor() else {
                return;
            };
            let Some(row) = listing.row(position) else {
                return;
            };
            let name = row.entry.name.to_owned();
            let target = match HostPath::of_hit(listing, position, cx) {
                Some(path) => RenameTarget::Host(path),
                // Not on this computer: only a volume that writing is on for renames.
                None => match listing.portable_here(cx) {
                    Some(here) if here.writer.can_rename() => RenameTarget::Volume {
                        writer: here.writer,
                        node: row.entry.node,
                        dir: here.dir,
                        name: name.clone(),
                    },
                    _ => return,
                },
            };
            (position, target, name)
        };
        if let RenameTarget::Host(path) = &target
            && !self.guard_open(std::slice::from_ref(path), cx)
        {
            return;
        }
        self.ops_notice = None;
        self.renaming = Some(Renaming {
            target,
            position,
            edit: RenameEdit::new(&name),
            name,
        });
        window.focus(&self.focus);
        self.reveal_cursor(cx);
        cx.notify();
    }

    /// Rows move under an open editor when the folder changes outside (a download finishes):
    /// the editor goes with its item, and closes when the item is gone.
    fn follow_rename(&mut self, listing: &Entity<Listing>, cx: &App) {
        let Some(renaming) = &self.renaming else {
            return;
        };
        let shown = listing.read(cx);
        let is_target = |position| {
            shown.row(position).is_some_and(|row| {
                row.entry.name == renaming.name
                    && match &renaming.target {
                        RenameTarget::Host(path) => HostPath::of_hit(shown, position, cx)
                            .is_some_and(|at| at.path() == path.path()),
                        RenameTarget::Volume { node, .. } => row.entry.node == *node,
                    }
            })
        };
        let found = moved_row(renaming.position, shown.len(), is_target);
        let ready = *shown.state() == LoadState::Ready;
        if found.is_none() && ready {
            self.emoji_hover = false;
            self.renaming = None;
        } else if let Some(renaming) = &mut self.renaming {
            // Still listing: on no row until the item comes back.
            renaming.position = found.unwrap_or(usize::MAX);
        }
    }

    /// The name editor when `position` is the row being renamed.
    fn edit_of(&self, position: usize) -> Option<RenameEdit> {
        self.renaming
            .as_ref()
            .filter(|renaming| renaming.position == position)
            .map(|renaming| renaming.edit.clone())
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut RenameEdit)) {
        if let Some(renaming) = &mut self.renaming {
            change(&mut renaming.edit);
            cx.notify();
        }
    }

    /// A press outside the field, Escape and a lost focus cancel; Enter commits (X9 item 3).
    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.emoji_hover = false;
        if self.renaming.take().is_some() {
            cx.notify();
        }
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emoji_hover = false;
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        cx.notify();
        let name = renaming.edit.text().to_owned();
        let path = match renaming.target {
            RenameTarget::Host(path) => path,
            RenameTarget::Volume {
                writer,
                node,
                dir,
                name: old,
            } => {
                if old == name {
                    return;
                }
                // The name is checked first, then the volume renames; both on the background
                // executor (the check reads the volume).
                self.run_op(window, cx, move || {
                    match writer
                        .check_rename(dir, &old, &name)
                        .and_then(|()| writer.rename(node, dir, &old, &name))
                    {
                        Ok(()) => OpOutcome {
                            select: Some((name, false)),
                            ..OpOutcome::default()
                        },
                        Err(error) => OpOutcome {
                            error: Some(format!(
                                "Could not rename: {}",
                                crate::state::sources::write_error_text(&error)
                            )),
                            ..OpOutcome::default()
                        },
                    }
                });
                return;
            }
        };
        let unchanged = path
            .path()
            .file_name()
            .is_some_and(|old| old.to_string_lossy() == name);
        if unchanged {
            return;
        }
        self.run_op(window, cx, move || match ops::rename(&path, &name) {
            Ok(to) => OpOutcome {
                steps: vec![Step::Moved {
                    pairs: vec![(path.path().to_path_buf(), to)],
                }],
                select: Some((name, false)),
                ..OpOutcome::default()
            },
            Err(error) => OpOutcome {
                error: Some(error.to_string()),
                ..OpOutcome::default()
            },
        });
    }

    /// Ctrl+Shift+N: a new folder in the folder shown, named in place.
    fn new_folder(&mut self, _: &host_ops::NewFolder, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing.read(cx).in_results() {
            return;
        }
        let Some(parent) = HostPath::folder_of(self.listing.read(cx), cx) else {
            self.new_folder_on_device(window, cx);
            return;
        };
        self.run_op(window, cx, move || match ops::new_folder(&parent) {
            Ok(path) => OpOutcome {
                select: path
                    .file_name()
                    .map(|name| (name.to_string_lossy().into_owned(), true)),
                steps: vec![Step::NewFolder { path }],
                ..OpOutcome::default()
            },
            Err(error) => OpOutcome {
                error: Some(format!("Could not make a new folder: {error}")),
                ..OpOutcome::default()
            },
        });
    }

    /// The file picker's "New folder" button: the same as Ctrl+Shift+N.
    pub fn new_folder_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_folder(&host_ops::NewFolder, window, cx);
    }

    /// New folder in a folder of a phone or camera, or of a volume writing is on for: "New
    /// folder" or the first free "New folder (2)", made on the device, then selected once the
    /// listing is read again, with the rename field open where the device renames (a volume).
    fn new_folder_on_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.listing.read(cx).portable_here(cx) else {
            return;
        };
        if !self.can_write_device(&target, cx) {
            return;
        }
        let name = portable::free_name("New folder", |name| self.listing.read(cx).has_name(name));
        let PortableTarget { writer, dir, .. } = target;
        let rename = writer.can_rename();
        self.run_op(window, cx, move || match writer.create_folder(dir, &name) {
            Ok(_) => OpOutcome {
                select: Some((name, rename)),
                ..OpOutcome::default()
            },
            Err(error) => OpOutcome {
                error: Some(format!(
                    "Could not make a new folder: {}",
                    crate::state::sources::write_error_text(&error)
                )),
                ..OpOutcome::default()
            },
        });
    }

    /// False, with a line in the footer, when the storage takes no new files.
    fn can_write_device(&mut self, target: &PortableTarget, cx: &mut Context<Self>) -> bool {
        if target.writer.writable() {
            return true;
        }
        self.ops_notice = Some(portable::read_only_notice(&target.label).into());
        cx.notify();
        false
    }

    /// Delete on a disk or image mounted for writing: the item moves into the disk's own bin
    /// (`.Trashes/<uid>`), straight away, as a rename. A phone or camera has no bin: it asks, as
    /// Shift+Delete does everywhere (`delete_on_device`).
    fn trash_on_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (target, rows) = {
            let listing = self.listing.read(cx);
            (
                listing.portable_here(cx),
                listing.selected_named(MAX_OP_ITEMS),
            )
        };
        let Some(target) = target else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        if !target.writer.can_trash() {
            self.delete_on_device(window, cx);
            return;
        }
        let (writer, from, label) = (target.writer, target.dir, target.label);
        let from_path = target.path;
        writer.set_bin_context(crate::state::sources::bin_context(cx));
        self.run_op(window, cx, move || {
            match writer.trash(from, Some(&from_path), &rows) {
                Ok(()) => OpOutcome::default(),
                Err(error) => OpOutcome {
                    error: Some(format!(
                        "Could not move to the bin of {label}: {}. Shift+Delete deletes for good.",
                        crate::state::sources::write_error_text(&error)
                    )),
                    ..OpOutcome::default()
                },
            }
        });
    }

    /// Rows of a disk dropped on the sidebar's Recycle Bin row: they move into that disk's own bin,
    /// as Delete does (`trash_on_device`). The row only takes them when the disk is open for
    /// writing, so a drop that arrives without a route does nothing.
    fn trash_dropped(
        &mut self,
        selection: crate::state::transfers::Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(route) = selection.bin.clone() else {
            return;
        };
        let rows: Vec<_> = selection
            .items
            .iter()
            .map(|item| (item.node, item.name.clone()))
            .collect();
        let label = selection.from.label;
        route
            .writer
            .set_bin_context(crate::state::sources::bin_context(cx));
        self.run_op(window, cx, move || {
            match route.writer.trash(route.dir, Some(&route.path), &rows) {
                Ok(()) => OpOutcome::default(),
                Err(error) => OpOutcome {
                    error: Some(format!(
                        "Could not move to the bin of {label}: {}. Shift+Delete deletes for good.",
                        crate::state::sources::write_error_text(&error)
                    )),
                    ..OpOutcome::default()
                },
            }
        });
    }

    /// Delete on a phone or camera, and Shift+Delete on a disk: always asks, never uses a bin,
    /// records no undo.
    fn delete_on_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (target, rows) = {
            let listing = self.listing.read(cx);
            (
                listing.portable_here(cx),
                listing.selected_named(MAX_OP_ITEMS),
            )
        };
        let Some(target) = target else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        if !target.writer.can_delete() {
            self.ops_notice = Some(format!("{} does not allow deleting.", target.label).into());
            cx.notify();
            return;
        }
        let names: Vec<String> = rows.iter().map(|(_, name)| name.clone()).collect();
        // A disc's Delete only records a removal in its change list (Discard takes it back).
        let on_disc = self
            .listing
            .read(cx)
            .sources()
            .read(cx)
            .is_disc(target.source);
        let (question, detail) = portable::delete_prompt(&names, &target.label, on_disc);
        let answer = window.prompt(
            gpui::PromptLevel::Critical,
            &question,
            Some(detail),
            &["Delete", "Cancel"],
            cx,
        );
        let (writer, parent) = (target.writer, target.dir);
        self.after_prompt(answer, window, cx, move |this, window, cx| {
            this.run_op(window, cx, move || match writer.delete_in(parent, &rows) {
                Ok(()) => OpOutcome::default(),
                Err(error) => OpOutcome {
                    error: Some(format!(
                        "Could not delete: {}",
                        crate::state::sources::write_error_text(&error)
                    )),
                    ..OpOutcome::default()
                },
            });
        });
    }

    /// Host files go onto a phone, camera or volume: a job in the footer's queue with Cancel.
    /// On a volume, the names it cannot hold are found first (off the UI thread) and the user is
    /// asked once: rename them to names that fit, or leave them out (Y5 Q4).
    fn copy_to_device(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        target: PortableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || !self.can_write_device(&target, cx) {
            return;
        }
        if !target.writer.is_volume() {
            self.enqueue_copy_in(paths, Vec::new(), target, window, cx);
            return;
        }
        let (writer, dir, scanned) = (target.writer.clone(), target.dir, paths.clone());
        cx.spawn_in(window, async move |this, cx| {
            let refused = cx
                .background_executor()
                .spawn(async move { writer.refused_names(dir, &scanned) })
                .await
                // A scan that fails changes nothing: the copy itself reports the real error.
                .unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                if refused.is_empty() {
                    this.enqueue_copy_in(paths, Vec::new(), target, window, cx);
                    return;
                }
                this.ask_about_names(paths, refused, target, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks what to do with the names the volume cannot hold: Rename (to the suggestions),
    /// Skip (leave them out, as before) or Cancel.
    fn ask_about_names(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        refused: Vec<crate::state::hfs_writer::RefusedName>,
        target: PortableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (question, detail, can_rename) = portable::names_prompt(&refused, &target.label);
        let mut buttons = Vec::new();
        if can_rename {
            buttons.push("Rename");
        }
        buttons.push("Skip");
        buttons.push("Cancel");
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &question,
            Some(&detail),
            &buttons,
            cx,
        );
        self.prompt_open = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, _| this.prompt_open = false).ok();
            let Ok(chosen) = answer else { return };
            let label = buttons.get(chosen).copied().unwrap_or("Cancel");
            let renames: Vec<(std::path::PathBuf, String)> = match label {
                "Rename" => refused
                    .into_iter()
                    .filter_map(|r| r.suggestion.map(|name| (r.path, name)))
                    .collect(),
                "Skip" => Vec::new(),
                _ => return,
            };
            this.update_in(cx, |this, window, cx| {
                this.enqueue_copy_in(paths, renames, target, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn enqueue_copy_in(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        renames: Vec<(std::path::PathBuf, String)>,
        target: PortableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ops_notice = None;
        let sources = self.listing.read(cx).sources().clone();
        let place = Place {
            device: sources.read(cx).device_of(target.source),
            label: target.label.to_string(),
        };
        let spec = Spec {
            work: Work::CopyIn {
                writer: target.writer,
                source: target.source,
                dir: target.dir,
                sources: paths,
                renames,
                within: Vec::new(),
                from: None,
            },
            dest: std::path::PathBuf::from(target.label.replace(['/', '\\'], " ")),
            total_bytes: None,
            resource_forks: false,
            origin: Some(window.window_handle()),
            place: Some(place),
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
        cx.notify();
    }

    /// Rows of an open volume pasted or dropped into a folder of a writable one: a job in the
    /// footer's queue. Within one volume (`from` is `None`) a file shares its blocks with the
    /// original where the volume can (APFS: instant); from another one the bytes go straight
    /// across.
    fn copy_rows_into(
        &mut self,
        rows: Vec<(NodeId, String)>,
        from: Option<FromVolume>,
        target: PortableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if rows.is_empty() || !self.can_write_device(&target, cx) {
            return;
        }
        self.ops_notice = None;
        let sources = self.listing.read(cx).sources().clone();
        let place = Place {
            device: sources.read(cx).device_of(target.source),
            label: target.label.to_string(),
        };
        let spec = Spec {
            work: Work::CopyIn {
                writer: target.writer,
                source: target.source,
                dir: target.dir,
                sources: Vec::new(),
                renames: Vec::new(),
                within: rows,
                from,
            },
            dest: std::path::PathBuf::from(target.label.replace(['/', '\\'], " ")),
            total_bytes: None,
            resource_forks: false,
            origin: Some(window.window_handle()),
            place: Some(place),
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
        cx.notify();
    }

    /// Rows of an open volume, image or archive dropped on a folder of a writable volume go
    /// straight across. `false`: the target (a phone or camera) takes host files only. A drop
    /// back onto the rows' own volume does nothing: there a drag would move, not copy.
    fn drop_rows_on(
        &mut self,
        selection: &transfers::Selection,
        target: PortableTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !target.writer.is_volume() {
            return false;
        }
        if selection.source != target.source {
            self.copy_rows_into(
                rows_of(selection),
                Some(from_volume(selection)),
                target,
                window,
                cx,
            );
        }
        true
    }

    /// A drop on a sidebar volume row or a tab header of this window: into the folder `at`, as
    /// the drop on that folder's own listing would go.
    pub(crate) fn drop_onto(
        &mut self,
        payload: dnd::Payload,
        at: &Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (takes, host, target, label) = {
            let sources = self.listing.read(cx).sources().read(cx);
            let Some(source) = sources.source(at.source()) else {
                return;
            };
            (
                dnd::DropOn::of(source.id, sources).takes,
                crate::state::listing::host_path_at(at, sources),
                sources.writer_of(source.id).map(|writer| PortableTarget {
                    source: source.id,
                    writer: writer.clone(),
                    label: source.label.clone(),
                    dir: at.node(),
                    path: at.path_names(),
                }),
                source.label.clone(),
            )
        };
        match (takes, payload) {
            (dnd::Takes::Host, payload) => {
                let Some(dir) = host else {
                    return;
                };
                match payload {
                    dnd::Payload::Rows(selection) => {
                        self.copy_out_to(selection, dir, window, cx);
                    }
                    dnd::Payload::Paths(paths) => {
                        let items = paths.into_iter().map(HostPath::external).collect();
                        self.drop_into(items, HostPath::external(dir), window, cx);
                    }
                }
            }
            (dnd::Takes::ReadOnly, _) => {
                self.ops_notice = Some(portable::read_only_notice(&label).into());
                cx.notify();
            }
            (_, dnd::Payload::Rows(selection)) => {
                let Some(target) = target else {
                    return;
                };
                if !self.drop_rows_on(&selection, target, window, cx) {
                    self.ops_notice = Some(dnd::NO_DIRECT_DROP.into());
                    cx.notify();
                }
            }
            (_, dnd::Payload::Paths(paths)) => {
                if let Some(target) = target {
                    self.copy_to_device(paths, target, window, cx);
                }
            }
        }
    }

    /// The command bar's New > Text file: an empty file in the folder shown, named in place.
    fn new_text_file(
        &mut self,
        _: &host_ops::NewTextFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.listing.read(cx).in_results() {
            return;
        }
        let Some(parent) = HostPath::folder_of(self.listing.read(cx), cx) else {
            return;
        };
        self.run_op(window, cx, move || match ops::new_text_file(&parent) {
            Ok(path) => OpOutcome {
                select: path
                    .file_name()
                    .map(|name| (name.to_string_lossy().into_owned(), true)),
                steps: vec![Step::NewFile { path }],
                ..OpOutcome::default()
            },
            Err(error) => OpOutcome {
                error: Some(format!("Could not make a new text file: {error}")),
                ..OpOutcome::default()
            },
        });
    }

    // ---- command bar ----

    /// What the command bar needs to know, from the list as it is now.
    fn bar_facts(&self, cx: &App) -> BarFacts {
        let listing = self.listing.read(cx);
        let source = listing.source_facts(cx);
        let host = source.as_ref().is_some_and(|source| source.host);
        let selected = listing.selected_count();
        let only = (selected == 1)
            .then(|| listing.selected_positions(1).first().copied())
            .flatten()
            .and_then(|position| listing.row(position));
        let (picture, disk_image) = only.map_or((false, false), |row| {
            let folder = row.entry.is_browsable();
            (
                !folder && is_picture(row.entry.name),
                is_disk_image(row.entry.name, folder),
            )
        });
        let archive = selected > 0 && {
            let positions = listing.selected_positions(MAX_ROW_FACTS);
            positions.len() == selected
                && positions
                    .iter()
                    .all(|position| listing.is_archive_row(*position))
        };
        BarFacts {
            host,
            in_results: listing.in_results(),
            selected,
            can_paste: FileClipboard::held(cx) != Held::Nothing,
            phone_writable: listing
                .portable_here(cx)
                .is_some_and(|target| target.writer.writable()),
            device_delete: !listing.in_results()
                && source.as_ref().is_some_and(|source| source.portable_delete),
            device_rename: !listing.in_results()
                && source.as_ref().is_some_and(|source| source.writing),
            picture,
            disk_image,
            archive,
            details_open: self.details_shown,
            copy_to_computer: BUILT.copy_to_computer,
            undo: History::label_of(cx, false),
            redo: History::label_of(cx, true),
        }
    }

    /// The menu state the bar's Sort and View menus are built from.
    fn bar_menu_state(&self, cx: &App) -> MenuState {
        let visibility = self.layout.read(cx).visibility();
        MenuState {
            built: BUILT,
            can_paste: false,
            sort: self.listing.read(cx).sort(),
            can_paste_files: FileClipboard::held(cx) != Held::Nothing,
            show_hidden: visibility.show_hidden,
            show_system: visibility.show_system,
            show_sidebar_hidden: crate::state::settings::Settings::get(cx)
                .text_of("sidebar.show_hidden")
                == Some("on"),
            mode: Some(self.view.read(cx).mode()),
            show_system_volumes: crate::state::settings::Settings::get(cx)
                .bool_of("show_system_volumes"),
            columns_unavailable: self.listing.read(cx).in_results() || self.view.read(cx).recycle(),
        }
    }

    fn sort_menu_items(&self, cx: &App) -> Vec<crate::components::menu::MenuItem> {
        let listing = self.listing.read(cx);
        let in_results = listing.in_results();
        crate::state::menus::sort_items(
            &self.bar_menu_state(cx),
            in_results,
            listing.resource_forks(),
            in_results,
        )
    }

    /// The command bar in its slot: the bar, or the strip it collapses to, or the box it grows
    /// or shrinks in between. The window draws it over the space map too.
    pub fn bar_slot(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let full = theme.density.bar_height;
        let settings = crate::state::settings::Settings::get(cx);
        let collapsed = !self.customizing && settings.text_of(BAR_COLLAPSED_KEY) == Some("on");
        let items = bar_items::parse(settings.text_of(TOOLBAR_ITEMS_KEY));
        let labels = bar_items::Labels::parse(settings.text_of(TOOLBAR_LABELS_KEY));
        let facts = self.bar_facts(cx);
        let this = cx.entity();
        let on_press: command_bar::OnPress = Rc::new(move |press, at, window, cx| {
            this.update(cx, |explorer, cx| explorer.press_bar(press, at, window, cx));
        });
        let mut hidden = Vec::new();
        let look = command_bar::Look {
            items: &items,
            labels,
            editing: self.customizing,
            available: self.bar_width.get(),
            height: full,
        };
        let bar = command_bar::bar(&facts, look, colors, on_press.clone(), &mut hidden, cx);
        self.bar_hidden = hidden;
        // Measures the width the bar lays out in; a change draws the next frame again.
        let width = self.bar_width.clone();
        let bar = bar.relative().child(
            canvas(
                move |bounds, window, _| {
                    if width.replace(bounds.size.width) != bounds.size.width {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        let reveal = self.bar_motion.and_then(|motion| motion.at(Instant::now()));
        if reveal.is_some() {
            window.request_animation_frame();
        } else {
            self.bar_motion = None;
        }
        let slot = command_bar::slot(
            bar,
            command_bar::reveal_strip(colors, on_press.clone()),
            full,
            collapsed,
            reveal,
        );
        let sheet_reveal = self
            .sheet_motion
            .and_then(|motion| motion.at(Instant::now()));
        if sheet_reveal.is_some() {
            window.request_animation_frame();
        } else {
            self.sheet_motion = None;
        }
        if !self.customizing && sheet_reveal.is_none() {
            return slot;
        }
        let sheet =
            customize::toolbar_sheet(&items, labels, colors, on_press, self.sheet_height.clone());
        div()
            .w_full()
            .flex()
            .flex_col()
            .flex_none()
            .child(slot)
            .child(customize::reveal_box(
                sheet,
                self.sheet_height.get(),
                sheet_reveal,
            ))
            .into_any_element()
    }

    /// Puts the command bar into edit mode, or leaves it.
    fn set_customizing(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.customizing == on {
            return;
        }
        self.customizing = on;
        self.sheet_motion = Some(motion::Disclosure::new(
            on,
            Instant::now(),
            motion::reduced(cx),
        ));
        cx.notify();
    }

    fn customize_toolbar(
        &mut self,
        _: &context::CustomizeToolbar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_customizing(true, cx);
    }

    /// One change the customizer made to the bar. Every change is saved at once.
    fn edit_bar(&mut self, op: command_bar::EditOp, cx: &mut Context<Self>) {
        use crate::state::settings::{SettingValue, Settings};
        use command_bar::EditOp;
        let mut items = bar_items::parse(Settings::get(cx).text_of(TOOLBAR_ITEMS_KEY));
        let changed = match op {
            EditOp::Insert { item, at } => bar_items::insert(&mut items, at, item),
            EditOp::Move { from, to } => bar_items::move_to(&mut items, from, to),
            EditOp::Remove(index) => bar_items::remove(&mut items, index),
            EditOp::Labels(labels) => {
                let text = if labels == bar_items::Labels::default() {
                    String::new()
                } else {
                    labels.key().to_owned()
                };
                Settings::set(cx, TOOLBAR_LABELS_KEY, SettingValue::Text(text));
                cx.notify();
                return;
            }
            EditOp::Restore => {
                Settings::reset(cx, TOOLBAR_ITEMS_KEY);
                Settings::reset(cx, TOOLBAR_LABELS_KEY);
                cx.notify();
                return;
            }
            EditOp::Done => {
                self.set_customizing(false, cx);
                return;
            }
        };
        if changed {
            Settings::set(
                cx,
                TOOLBAR_ITEMS_KEY,
                SettingValue::Text(bar_items::serialize(&items)),
            );
            cx.notify();
        }
    }

    /// A press on the command bar. A button that opens a menu opens it under the press.
    fn press_bar(
        &mut self,
        press: Press,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let facts = self.bar_facts(cx);
        // Under the button would need its bounds; below the pointer is close enough.
        let at = point(at.x, at.y + space::S16);
        match press {
            Press::Collapse => {
                let collapse = !crate::state::settings::Settings::get(cx)
                    .text_of(BAR_COLLAPSED_KEY)
                    .is_some_and(|v| v == "on");
                self.bar_motion = Some(motion::Disclosure::new(
                    !collapse,
                    Instant::now(),
                    motion::reduced(cx),
                ));
                crate::state::settings::Settings::set(
                    cx,
                    BAR_COLLAPSED_KEY,
                    crate::state::settings::SettingValue::Text(
                        if collapse { "on" } else { "off" }.into(),
                    ),
                );
                cx.notify();
            }
            Press::Menu => {
                let items = vec![
                    crate::components::menu::MenuItem::action(
                        "Customize toolbar\u{2026}",
                        context::CustomizeToolbar,
                    )
                    .icon(crate::theme::Icon::Settings),
                ];
                self.show_items(items, at, window, cx);
            }
            Press::Edit(op) => self.edit_bar(op, cx),
            Press::More => {
                let folder_image = !cx.can_select_mixed_files_and_dirs();
                let items = command_bar::more_items(
                    &self.bar_hidden,
                    &facts,
                    folder_image,
                    self.sort_menu_items(cx),
                    crate::state::menus::view_items(&self.bar_menu_state(cx)),
                );
                self.show_items(items, at, window, cx);
            }
            Press::Cmd(Cmd::New) => {
                self.show_items(command_bar::new_items(&facts), at, window, cx);
            }
            Press::Cmd(Cmd::Sort) => {
                let items = self.sort_menu_items(cx);
                self.show_items(items, at, window, cx);
            }
            Press::Cmd(Cmd::View) => {
                let items = crate::state::menus::view_items(&self.bar_menu_state(cx));
                self.show_items(items, at, window, cx);
            }
            Press::Cmd(cmd) => {
                if let Some(action) = cmd.action() {
                    window.focus(&self.focus);
                    window.dispatch_action(action, cx);
                }
            }
        }
    }

    /// The toast and its frame for this render; clears it once it has left and asks for the next
    /// frame while it moves.
    fn toast_frame(
        &mut self,
        window: &mut Window,
    ) -> Option<(Toast, crate::components::toast::Frame)> {
        let toast = self.toast.as_ref()?;
        match toast.frame(Instant::now()) {
            Some(frame) => {
                if frame.moving {
                    window.request_animation_frame();
                }
                Some((toast.clone(), frame))
            }
            None => {
                self.toast = None;
                None
            }
        }
    }

    /// Shows `text` with an Undo button, and arranges for it to leave after its lifetime.
    fn show_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.show_toast_with(text, Some("Undo"), None, cx);
    }

    /// Shows `text` with a button labelled `action`. A `show` path makes it "Show" for that item;
    /// without one the button is Undo.
    fn show_toast_with(
        &mut self,
        text: String,
        action: Option<&str>,
        show: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.toast_show = show;
        let toast = Toast::new(text, action, Instant::now(), motion::reduced(cx));
        let wait = toast.gone_at().saturating_duration_since(Instant::now());
        self.toast = Some(toast);
        // One redraw when it is gone; frames in between come from the render itself.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
        cx.notify();
    }

    /// Starts the toast on its way out.
    fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        if let Some(toast) = self.toast.as_mut() {
            toast.dismiss(Instant::now());
            cx.notify();
        }
    }

    /// The Recycle Bin or Trash, as the user knows it.
    fn bin_name() -> &'static str {
        if cfg!(target_os = "windows") {
            "Recycle Bin"
        } else {
            "Trash"
        }
    }

    /// Delete: straight to the Recycle Bin with a toast, or after a question when the setting
    /// asks for one (`x1-explorer-parity.md` X9).
    fn move_to_trash(
        &mut self,
        _: &host_ops::MoveToTrash,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.selected_host_paths(cx);
        if items.is_empty() {
            self.trash_on_device(window, cx);
            return;
        }
        if !self.guard_open(&items, cx) {
            return;
        }
        let confirm = crate::state::settings::Settings::get(cx).bool_of("confirm_recycle");
        match ops::plan_delete(confirm, false) {
            DeletePlan::Straight => self.recycle(items, window, cx),
            _ => {
                let bin = Self::bin_name();
                let question = match items.as_slice() {
                    [one] => format!("Move \u{201c}{}\u{201d} to the {bin}?", leaf(one)),
                    many => format!("Move {} items to the {bin}?", many.len()),
                };
                let move_label = format!("Move to the {bin}");
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    &question,
                    Some("You can put them back with Ctrl+Z, or from the bin."),
                    &[move_label.as_str(), "Cancel"],
                    cx,
                );
                self.after_prompt(answer, window, cx, move |this, window, cx| {
                    this.recycle(items, window, cx);
                });
            }
        }
    }

    /// Shift+Delete: always asks, then deletes for good.
    fn delete_permanently(
        &mut self,
        _: &host_ops::DeletePermanently,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.selected_host_paths(cx);
        if items.is_empty() {
            self.delete_on_device(window, cx);
            return;
        }
        if !self.guard_open(&items, cx) {
            return;
        }
        self.ask_permanent(items, None, window, cx);
    }

    /// The one alert for deleting `items` for good; `reason` is why the bin did not take them.
    fn ask_permanent(
        &mut self,
        items: Vec<HostPath>,
        reason: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bin = Self::bin_name();
        let question = match (items.as_slice(), &reason) {
            ([one], None) => format!("Delete \u{201c}{}\u{201d} permanently?", leaf(one)),
            (many, None) => format!("Delete {} items permanently?", many.len()),
            ([one], Some(_)) => format!(
                "\u{201c}{}\u{201d} cannot go to the {bin}. Delete it permanently?",
                leaf(one)
            ),
            (many, Some(_)) => format!(
                "{} items cannot go to the {bin}. Delete them permanently?",
                many.len()
            ),
        };
        let detail = match reason {
            Some(reason) if !reason.is_empty() => format!("{reason}\n\nThis cannot be undone."),
            _ => "This cannot be undone.".to_owned(),
        };
        let answer = window.prompt(
            gpui::PromptLevel::Critical,
            &question,
            Some(detail.as_str()),
            &["Delete permanently", "Cancel"],
            cx,
        );
        self.after_prompt(answer, window, cx, move |this, window, cx| {
            let hits = this.listing.read(cx).selected_hit_entries();
            this.run_op(window, cx, move || match ops::delete_permanently(&items) {
                Ok(()) => OpOutcome {
                    gone: hits,
                    ..OpOutcome::default()
                },
                Err(error) => OpOutcome {
                    error: Some(error),
                    ..OpOutcome::default()
                },
            });
        });
    }

    /// Waits for an alert; runs `then` when the first button was chosen.
    fn after_prompt<E: 'static>(
        &mut self,
        answer: impl std::future::Future<Output = Result<usize, E>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.prompt_open = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, _| this.prompt_open = false).ok();
            if !matches!(answer, Ok(0)) {
                return;
            }
            this.update_in(cx, |this, window, cx| then(this, window, cx))
                .ok();
        })
        .detach();
    }

    /// Moves `items` to the bin on a background thread. A refusal from the system (a file too
    /// large for the bin, a drive with none) turns into the one alert that offers a permanent
    /// delete of what is left; what the bin did take stays undoable.
    fn recycle(&mut self, items: Vec<HostPath>, window: &mut Window, cx: &mut Context<Self>) {
        self.ops_notice = None;
        let hits = self.listing.read(cx).selected_hit_entries();
        cx.spawn_in(window, async move |this, cx| {
            let background = items.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let result = ops::trash(&background);
                    let split = result.is_err().then(|| ops::split_by_presence(&background));
                    (result, split)
                })
                .await;
            this.update_in(cx, |this, window, cx| match result {
                (Ok(()), _) => {
                    let toast = Some(format!("Moved to {}", Self::bin_name()));
                    this.finish_op(
                        OpOutcome {
                            steps: vec![Step::Trashed {
                                originals: paths_of(&items),
                            }],
                            toast,
                            gone: hits,
                            ..OpOutcome::default()
                        },
                        cx,
                    );
                }
                (Err(error), split) => {
                    let (taken, left) = split.unwrap_or_default();
                    let steps = if taken.is_empty() {
                        Vec::new()
                    } else {
                        vec![Step::Trashed {
                            originals: paths_of(&taken),
                        }]
                    };
                    this.finish_op(
                        OpOutcome {
                            steps,
                            ..OpOutcome::default()
                        },
                        cx,
                    );
                    if !left.is_empty() {
                        this.ask_permanent(left, Some(error), window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Ctrl+Z: takes back the newest step of the history, whichever window did it.
    fn undo(&mut self, _: &host_ops::Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, window, cx);
    }

    /// Ctrl+Y and Ctrl+Shift+Z: does the step that was taken back again.
    fn redo(&mut self, _: &host_ops::Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, window, cx);
    }

    /// Undoes or redoes one step. The sidebar's steps are settings and apply here at once; file
    /// steps run on the background executor like the operation did, and a refusal says why.
    fn step_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_open {
            return;
        }
        let Some(step) = History::take(cx, redo) else {
            return;
        };
        self.dismiss_toast(cx);
        if let Step::Sidebar { before, after, .. } = &step {
            crate::state::history::apply(cx, if redo { after } else { before });
            History::finished(cx, step, redo);
            return;
        }
        self.run_op(window, cx, move || {
            let done = if redo { step.redo() } else { step.undo() };
            match done {
                Ok(()) => OpOutcome {
                    history: Some((step, redo)),
                    ..OpOutcome::default()
                },
                Err(error) => OpOutcome {
                    error: Some(error),
                    ..OpOutcome::default()
                },
            }
        });
    }

    /// Ctrl+C and Ctrl+X: remember the selected items for Paste, in every window. Items of this
    /// computer also go on the system clipboard as files; rows of a disk, an image, an archive
    /// or a phone are offered to other programs and only copied out when one asks.
    fn remember_items(&mut self, cut: bool, cx: &mut Context<Self>) {
        let listing = self.listing.read(cx);
        if listing.selected_count() == 0 {
            return;
        }
        let mut refused = None;
        if listing.source_facts(cx).is_some_and(|facts| facts.host) {
            // Search hits too: copying only reads.
            let items: Vec<HostPath> = listing
                .selected_positions(MAX_OP_ITEMS)
                .into_iter()
                .filter_map(|position| HostPath::of_hit(listing, position, cx))
                .collect();
            if items.is_empty() {
                return;
            }
            FileClipboard::set_host(items, cut, cx);
        } else if cut {
            refused = Some(if listing.portable_here(cx).is_some() {
                file_clipboard::CUT_FROM_PHONE
            } else {
                file_clipboard::READ_ONLY
            });
        } else {
            let source = listing.location().map(|location| location.source());
            let selection = transfers::Selection::from_listing(listing, cx)
                .map(|selection| selection.with_options_of(self.transfers.read(cx)));
            let (Some(source), Some(selection)) = (source, selection) else {
                return;
            };
            FileClipboard::set_volume(selection, source, cx);
        }
        self.ops_notice = refused.map(Into::into);
        cx.notify();
    }

    /// Where a paste goes: the folder shown, or with `into_selected` the one folder selected.
    fn paste_dest(&self, into_selected: bool, cx: &App) -> PasteDest {
        let listing = self.listing.read(cx);
        if listing.location().is_none() {
            return PasteDest::Nowhere;
        }
        let host = listing.source_facts(cx).is_some_and(|facts| facts.host);
        if into_selected {
            let Some(position) = (listing.selected_count() == 1)
                .then(|| listing.selected_positions(1).first().copied())
                .flatten()
            else {
                return PasteDest::Nowhere;
            };
            if !listing
                .row(position)
                .is_some_and(|row| row.entry.kind == NodeKind::Directory)
            {
                return PasteDest::Nowhere;
            }
            if host {
                return HostPath::of_hit(listing, position, cx)
                    .map_or(PasteDest::Nowhere, PasteDest::Host);
            }
            return listing
                .portable_row_folder(position, cx)
                .map_or(PasteDest::ReadOnly, PasteDest::Phone);
        }
        if listing.in_results() {
            return PasteDest::Nowhere;
        }
        if let Some(dir) = HostPath::folder_of(listing, cx) {
            PasteDest::Host(dir)
        } else if let Some(target) = listing.portable_here(cx) {
            PasteDest::Phone(target)
        } else if !host {
            PasteDest::ReadOnly
        } else {
            PasteDest::Nowhere
        }
    }

    /// Ctrl+V: pastes into the folder shown.
    fn paste_items(
        &mut self,
        _: &host_ops::PasteItems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste(false, window, cx);
    }

    /// Ctrl+Shift+V: pastes into the selected folder.
    fn paste_into_items(
        &mut self,
        _: &host_ops::PasteIntoItems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste(true, window, cx);
    }

    /// Pastes what Copy or Cut remembered, or the files another program put on the system
    /// clipboard.
    fn paste(&mut self, into_selected: bool, window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.paste_dest(into_selected, cx);
        let held = FileClipboard::held(cx);
        // Rows of a volume into a folder of that same volume, when it shares blocks (APFS):
        // a copy within the volume, instant for files.
        if let (PasteDest::Phone(target), Some(Content::Volume { selection, source })) = (
            &dest,
            FileClipboard::current(cx).map(|record| &record.content),
        ) && *source == target.source
            && target.writer.can_copy_within()
        {
            let rows = rows_of(selection);
            let target = target.clone();
            self.copy_rows_into(rows, None, target, window, cx);
            return;
        }
        match file_clipboard::plan(held, dest.kind(), portable::READ_ONLY_WRITE) {
            Plan::Nothing => {}
            Plan::Refuse(words) => {
                self.ops_notice = Some(words.into());
                cx.notify();
            }
            Plan::ReadSystem => self.paste_system(dest, window, cx),
            Plan::RowsToVolume => {
                let (PasteDest::Phone(target), Some(Content::Volume { selection, source })) = (
                    dest,
                    FileClipboard::current(cx).map(|record| &record.content),
                ) else {
                    return;
                };
                // The same volume, and it cannot copy within itself without losing something.
                if *source == target.source {
                    self.ops_notice = Some(file_clipboard::ROWS_TO_VOLUME.into());
                    cx.notify();
                    return;
                }
                let (rows, from) = (rows_of(selection), from_volume(selection));
                self.copy_rows_into(rows, Some(from), target, window, cx);
            }
            Plan::Host | Plan::HostToPhone => {
                let Some(Content::Host { items, cut }) =
                    FileClipboard::current(cx).map(|record| &record.content)
                else {
                    return;
                };
                let (items, cut) = (items.clone(), *cut);
                self.paste_host(items, cut, dest, window, cx);
            }
            Plan::Rows => {
                let Some(Content::Volume { selection, .. }) =
                    FileClipboard::current(cx).map(|record| &record.content)
                else {
                    return;
                };
                let selection = selection.clone();
                if let PasteDest::Host(dir) = dest {
                    self.copy_out_to(selection, dir.path().to_path_buf(), window, cx);
                }
            }
        }
    }

    /// Copies or moves host items to where a paste goes.
    fn paste_host(
        &mut self,
        items: Vec<HostPath>,
        cut: bool,
        dest: PasteDest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match dest {
            PasteDest::Host(dir) => self.transfer(items, dir, cut, window, cx),
            PasteDest::Phone(target) => {
                let paths = items.iter().map(|item| item.path().to_path_buf()).collect();
                self.copy_to_device(paths, target, window, cx);
            }
            PasteDest::ReadOnly | PasteDest::Nowhere => {}
        }
    }

    /// Reads the files another program copied or cut (off the UI thread: it may have to write
    /// them first), then pastes them.
    fn paste_system(&mut self, dest: PasteDest, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async { crate::platform::clipboard::read_files() })
                .await;
            let Some(files) = read else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                let items: Vec<HostPath> =
                    files.paths.into_iter().map(HostPath::external).collect();
                if files.cut {
                    if let PasteDest::Phone(target) = &dest {
                        this.ops_notice = Some(
                            if target.writer.is_volume() {
                                file_clipboard::CUT_TO_VOLUME
                            } else {
                                file_clipboard::CUT_TO_PHONE
                            }
                            .into(),
                        );
                        cx.notify();
                        return;
                    }
                    // Remembered, so the move that ends empties the system clipboard.
                    FileClipboard::adopt_cut(items.clone(), files.stamp, cx);
                }
                this.paste_host(items, files.cut, dest, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Copies (or moves, when `cut`) `items` into `dir`, asking once about names that are taken.
    /// Shared by paste and by drag and drop.
    fn transfer(
        &mut self,
        items: Vec<HostPath>,
        dir: HostPath,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_open(&items, cx) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let (scanned_items, scanned_dir) = (items.clone(), dir.clone());
            let found = cx
                .background_executor()
                .spawn(async move { ops::merge::scan(&scanned_items, &scanned_dir) })
                .await;
            // The Windows flow (Y2 D3): a folder meeting a folder merges, and the files that
            // clash are decided for all at once (replace, skip) or one by one.
            let mut resolve = ops::Resolve::from(Conflict::KeepBoth);
            resolve.merge = true;
            if !found.merges.is_empty() {
                let question = match found.merges.as_slice() {
                    [one] => format!(
                        "This folder already has a folder called \u{201c}{}\u{201d}.",
                        name_or_path(one)
                    ),
                    many => format!("{} folders with those names are already here.", many.len()),
                };
                let answer = Self::ask_clash(
                    &this,
                    cx,
                    question,
                    Some("Their contents are merged. Files with the same names are asked about next."),
                    &["Merge", "Cancel"],
                    crate::components::modal::Extras::default(),
                )
                .await;
                if answer != Some(0) {
                    return;
                }
            }
            if !found.clashes.is_empty() {
                let source = items
                    .iter()
                    .filter_map(|item| item.path().parent())
                    .map(name_or_path)
                    .next()
                    .unwrap_or_default();
                let dest = name_or_path(dir.path());
                let files = found.clashes.len();
                let first = crate::components::conflict_list::heading(cut, items.len(), &source, &dest);
                let extras = crate::components::modal::Extras {
                    options: vec![
                        (
                            "Replace the files in the destination".into(),
                            "The old files go to the Recycle Bin.".into(),
                        ),
                        (
                            if files == 1 {
                                "Skip this file".into()
                            } else {
                                format!("Skip these {files} files").into()
                            },
                            "Keep the files that are already there.".into(),
                        ),
                        (
                            "Let me decide for each file".into(),
                            "Compare them and pick which to keep.".into(),
                        ),
                    ],
                    ..Default::default()
                };
                let answer = Self::ask_clash(
                    &this,
                    cx,
                    first,
                    Some(&crate::components::conflict_list::same_names(files)),
                    &[
                        "Replace the files in the destination",
                        "Skip these files",
                        "Let me decide for each file",
                        "Cancel",
                    ],
                    extras,
                )
                .await;
                match answer {
                    Some(0) => resolve.default = Conflict::Replace,
                    Some(1) => resolve.default = Conflict::Skip,
                    Some(2) => {
                        let rows = found
                            .clashes
                            .iter()
                            .map(|clash| clash_row(clash, dir.path()))
                            .collect();
                        let result = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                        let chooser = crate::components::conflict_list::Chooser {
                            source: source.clone().into(),
                            dest: dest.clone().into(),
                            rows: std::sync::Arc::new(rows),
                            result: std::sync::Arc::clone(&result),
                        };
                        let answer = Self::ask_clash(
                            &this,
                            cx,
                            "Which files do you want to keep?".to_owned(),
                            Some("If you select both versions of a file, the copied file will have a number added to its name."),
                            &["Continue", "Cancel"],
                            crate::components::modal::Extras {
                                chooser: Some(chooser),
                                ..Default::default()
                            },
                        )
                        .await;
                        if answer != Some(0) {
                            return;
                        }
                        let ticks = result.lock().map(|ticks| ticks.clone()).unwrap_or_default();
                        resolve.default = Conflict::Skip;
                        resolve.per = std::sync::Arc::new(
                            found
                                .clashes
                                .iter()
                                .zip(ticks)
                                .map(|(clash, ticks)| {
                                    (
                                        clash.to.clone(),
                                        crate::components::conflict_list::verdict(ticks),
                                    )
                                })
                                .collect(),
                        );
                    }
                    _ => return,
                }
            }
            this.update_in(cx, |this, window, cx| {
                let op = if cut { HostOp::Move } else { HostOp::Copy };
                let dest = dir.path().to_path_buf();
                this.queue_host(items, dest, op, resolve, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks one of the conflict dialog's questions; the index of the chosen button, `None` when
    /// the window went away.
    async fn ask_clash(
        this: &gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
        message: String,
        detail: Option<&str>,
        buttons: &[&str],
        extras: crate::components::modal::Extras,
    ) -> Option<usize> {
        let answer = this
            .update_in(cx, |this, window, cx| {
                this.prompt_open = true;
                crate::components::modal::ask(
                    window,
                    cx,
                    gpui::PromptLevel::Warning,
                    &message,
                    detail,
                    buttons,
                    extras,
                )
            })
            .ok()?;
        let result = answer.await;
        this.update(cx, |this, _| this.prompt_open = false).ok();
        result
    }

    /// The rows of tiles in the visible `range`: one element per grid row.
    fn render_tiles(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let columns = self.grid_columns;
        let side = Self::tile_side();
        let folder_contents = crate::state::settings::Settings::get(cx).bool_of("folder_contents");
        let listing = self.listing.read(cx);
        let thumbs = self.thumbnails.read(cx);
        let mut wants = Vec::new();
        let edge = thumbnails::edge_for(side - 16.0);
        let label_folder = (!listing.in_results())
            .then(|| listing.host_folder_path(cx))
            .flatten();
        let len = listing.len();
        let known_here = label_folder
            .as_deref()
            .map(crate::state::pins::known_children)
            .unwrap_or_default();
        let rows = range
            .clone()
            .map(|grid_row| {
                let tiles = icon_grid::positions(grid_row, columns, len)
                    .filter_map(|position| {
                        let row = listing.row(position)?;
                        let (picture, fresh, wait) = thumbnail_of(
                            listing,
                            thumbs,
                            &row,
                            (position, edge, side >= FAN_FROM && folder_contents),
                            &mut wants,
                            cx,
                        );
                        let decorate = self.tile_decorate(position, cx);
                        Some(fade_dim(
                            IconTile::new(&row, position, px(side))
                                .folder_icon(
                                    (row.entry.kind == NodeKind::Directory)
                                        .then(|| {
                                            crate::state::pins::known_icon(
                                                &known_here,
                                                row.entry.name,
                                            )
                                        })
                                        .flatten(),
                                )
                                .decorate_with(decorate)
                                .label(match label_folder.as_ref() {
                                    Some(folder) => {
                                        crate::state::labels::get(&folder.join(row.entry.name))
                                    }
                                    None => {
                                        self.mac_labels.get(&row.entry.node).copied().unwrap_or(0)
                                    }
                                })
                                .thumbnail(picture)
                                .fresh(fresh)
                                .wait(wait)
                                .system(listing.system_of(&row))
                                .dimmed(picker_dims(&row))
                                .editing(self.edit_of(position))
                                .on_rename_outside(cx.listener(
                                    |this, _: &MouseDownEvent, window, cx| {
                                        if !this.emoji_hover {
                                            this.commit_rename(window, cx);
                                        }
                                    },
                                ))
                                .on_rename_pointer(cx.listener(
                                    |this,
                                     pointer: &crate::components::text_line::FieldPointer,
                                     _,
                                     cx| {
                                        this.edit(cx, |edit| pointer.apply(edit));
                                    },
                                ))
                                .on_mouse_down(cx.listener(
                                    move |this, event: &MouseDownEvent, window, cx| {
                                        this.press_row(position, event, window, cx);
                                    },
                                ))
                                .on_context_menu(cx.listener(
                                    move |this, event: &MouseDownEvent, window, cx| {
                                        this.right_press_row(position, event, window, cx);
                                    },
                                )),
                            position,
                            row.entry.name,
                            IconTile::dim_level,
                            cx,
                        ))
                    })
                    .collect::<Vec<_>>();
                div()
                    .w_full()
                    .h(px(icon_grid::row_height(side)))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .gap(px(icon_grid::GAP))
                    .px(px(icon_grid::INSET))
                    .children(tiles)
                    .into_any_element()
            })
            .collect();
        let thumbnails = self.thumbnails.clone();
        cx.defer(move |cx| thumbnails.update(cx, |t, cx| t.want(wants, cx)));
        let first = icon_grid::positions(range.start, columns, len).start;
        let last = icon_grid::positions(range.end.saturating_sub(1), columns, len).end;
        let listing = self.listing.clone();
        cx.defer(move |cx| {
            listing.update(cx, |listing, cx| listing.note_visible(first..last, cx));
        });
        rows
    }

    /// The pointer came onto (`hovered`) or left the row at `position`.
    fn hover_row(&mut self, position: usize, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            if self.hover.is_none_or(|(at, _)| at != position) {
                self.hover = Some((position, Instant::now()));
                cx.notify();
            }
        } else if self.hover.is_some_and(|(at, _)| at == position) {
            self.hover = None;
            cx.notify();
        }
    }

    /// Works out this frame's hover fill, selection plate and slide (`r1-redesign.md` 2.2) for
    /// `render_rows` and `render`, and asks for another frame while any of them moves.
    /// `content_shown` says whether anything of the current folder is drawn (rows or a state).
    /// Returns the slide's `(offset, opacity)` while it runs.
    fn motion_frame(
        &mut self,
        count: usize,
        content_shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(f32, f32)> {
        let now = Instant::now();
        let reduced = motion::reduced(cx);
        let row_height = Density::default().row_height();
        let (scroll_y, bounds) = {
            let state = self.scroll.0.borrow();
            (state.base_handle.offset().y, state.base_handle.bounds())
        };

        // Hover: only the row the pointer is over now. After a scroll the remembered row has
        // moved away from the pointer; it shows nothing until the pointer moves again.
        let under = row_under(window.mouse_position(), bounds, scroll_y, row_height, count);
        self.hover_paint = None;
        if let Some((position, since)) = self.hover.filter(|(at, _)| Some(*at) == under) {
            let amount = Tween::new(since, motion::QUICK).at(now);
            if amount.is_some() {
                window.request_animation_frame();
                crate::frame_trace::note(cx, "hover");
            }
            self.hover_paint = Some((position, amount.unwrap_or(1.0)));
        }

        // Selection plate.
        self.glide_paint = None;
        if let Some(glide) = self.glide {
            match glide.tween.at(now).filter(|_| !reduced) {
                Some(t) if self.listing.read(cx).cursor() == Some(glide.to) => {
                    let from = f32::from(row_height) * glide.from as f32;
                    let to = f32::from(row_height) * glide.to as f32;
                    self.glide_paint = Some((glide.to, px(motion::lerp(from, to, t))));
                    window.request_animation_frame();
                    crate::frame_trace::note(cx, "selection-glide");
                }
                _ => self.glide = None,
            }
        }

        // Folder navigation.
        if let Some(Slide::Waiting { offset }) = self.slide
            && content_shown
        {
            self.slide = Some(Slide::Running(Entrance::new(
                offset,
                motion::STANDARD,
                now,
                reduced,
            )));
        }
        match self.slide {
            Some(Slide::Running(entrance)) => match entrance.at(now) {
                Some(frame) => {
                    window.request_animation_frame();
                    crate::frame_trace::note(cx, "folder-slide");
                    Some(frame)
                }
                None => {
                    self.slide = None;
                    None
                }
            },
            Some(Slide::Waiting { .. }) | None => None,
        }
    }

    /// A click on a column title.
    fn sort_by(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        self.listing.update(cx, |listing, cx| {
            if listing.in_results() {
                let spec = next_sort(listing.sort(), column, true);
                listing.set_sort(spec, cx);
            } else {
                listing.toggle_sort(column, cx);
            }
        });
        self.remember_sort(cx);
    }

    /// "Clear filters": drops the filters and returns focus to the list.
    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.clear_filters(cx));
        window.focus(&self.focus);
    }

    /// The designed state for a source that cannot be browsed, centred in the content area.
    /// `label` names the volume or disk.
    fn render_unavailable(
        &self,
        availability: &Availability,
        label: SharedString,
        colors: Colors,
        cx: &Context<Self>,
    ) -> Div {
        let state = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .gap(space::S16)
            .items_center()
            .justify_center()
            .px(space::S16);
        match availability {
            // Browsable sources are never in this state.
            Availability::Browsable => state,
            Availability::Unsupported { format } => state.child(state_message(
                unsupported_title(format).into(),
                Some(label),
                &colors,
            )),
            Availability::Failed(text) => state.child(
                div()
                    .text_color(colors.ink3)
                    .text_center()
                    .child(text.clone()),
            ),
            Availability::NoDisc => state.child(state_message(
                "No disc".into(),
                Some(format!("Insert a disc in {label}.").into()),
                &colors,
            )),
            Availability::Locked => state
                .child(state_message(
                    format!("{label} is encrypted").into(),
                    Some("Enter its password to read the files on it. Nothing is written to it.".into()),
                    &colors,
                ))
                .child(
                    div()
                        .id("unlock-volume")
                        .key_context(BUTTON)
                        .track_focus(&self.clear_focus)
                        .on_action(cx.listener(|this, _: &controls::Press, _, cx| {
                            this.ask_unlock(cx);
                        }))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(size::CONTROL)
                        .px(space::S16)
                        .rounded(radius::field())
                        .border_1()
                        .border_color(colors.line)
                        .text_color(colors.ink)
                        .cursor_pointer()
                        .hover(move |style| style.bg(colors.hover))
                        .active(move |style| style.bg(colors.field))
                        .focus(move |style| {
                            crate::theme::keyboard_only(style, |style| {
                                style.border_color(colors.ink)
                            })
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.ask_unlock(cx)))
                        .child("Unlock\u{2026}"),
                ),
            Availability::DeviceLocked => state.child(state_message(
                format!("Unlock {label}").into(),
                Some(
                    "Unlock the phone and allow access to its files (on Android: USB \u{203a} File transfer). It shows up here a few seconds later."
                        .into(),
                ),
                &colors,
            )),
            Availability::DeviceWaiting { title, detail } => state.child(state_message(
                title.clone(),
                Some(detail.clone()),
                &colors,
            )),
            Availability::Disconnected => state
                .child(state_message(
                    "Disconnected".into(),
                    Some(
                        format!("{label} was removed. Plug it back in, or pick another place.")
                            .into(),
                    ),
                    &colors,
                ))
                .child(
                    div()
                        .id("go-home")
                        .key_context(BUTTON)
                        .track_focus(&self.clear_focus)
                        .on_action(cx.listener(|this, _: &controls::Press, _, cx| {
                            this.listing.update(cx, |listing, cx| listing.go_home(cx));
                        }))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(size::CONTROL)
                        .px(space::S16)
                        .rounded(radius::field())
                        .border_1()
                        .border_color(colors.line)
                        .text_color(colors.ink)
                        .cursor_pointer()
                        .hover(move |style| style.bg(colors.hover))
                        .active(move |style| style.bg(colors.field))
                        .focus(move |style| {
                            crate::theme::keyboard_only(style, |style| {
                                style.border_color(colors.ink)
                            })
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.listing.update(cx, |listing, cx| listing.go_home(cx));
                        }))
                        .child("Go to Home"),
                ),
            Availability::NeedsElevation => {
                let offer = DeviceAccess::offer(cx);
                let detail: SharedString = if offer.any_button() {
                    permission_detail().into()
                } else {
                    format!("{} {}", permission_detail(), elevation::manual_hint()).into()
                };
                state
                    .child(state_message(
                        format!("{label} needs permission").into(),
                        Some(detail),
                        &colors,
                    ))
                    .child(
                        permission::actions(
                            "explorer",
                            &offer,
                            colors,
                            motion::reduced(cx),
                            Some(&self.allow_focus),
                        )
                        .max_w(PERMISSION_WIDTH),
                    )
            }
        }
    }

    /// "Unlock...": the password question for the encrypted volume this window shows.
    fn ask_unlock(&self, cx: &mut Context<Self>) {
        let (listing, sources) = {
            let listing = self.listing.read(cx);
            (
                listing.location().map(|location| location.source()),
                listing.sources().clone(),
            )
        };
        if let Some(id) = listing {
            sources.update(cx, |sources, cx| sources.ask_unlock(id, cx));
        }
    }

    /// A clickable column title; the active one is darker and shows the direction.
    fn header_label(
        &self,
        column: SortColumn,
        text: &'static str,
        sort: SortSpec,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Div {
        let mut label = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S4)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.sort_by(column, cx);
                }),
            );
        if sort.column != column {
            return label.child(text);
        }
        // The chevron points right; a quarter turn points it down, the other way up.
        let turn = if sort.descending {
            FRAC_PI_2
        } else {
            -FRAC_PI_2
        };
        let chevron = svg()
            .path(icon::CHEVRON)
            .flex_none()
            .w(metrics::CHEVRON_WIDTH)
            .h(metrics::CHEVRON_HEIGHT)
            .text_color(colors.ink)
            .with_transformation(Transformation::rotate(radians(turn)));
        label = label.text_color(colors.ink);
        // In the right-aligned Size and Resource fork columns the text stays flush right.
        if matches!(column, SortColumn::Size | SortColumn::ResourceFork) {
            label.child(chevron).child(text)
        } else {
            label.child(text).child(chevron)
        }
    }

    /// The state of a search that found nothing, centred in the content area. With filters on,
    /// it also offers to clear them.
    fn render_no_results(&self, no_results: &NoResults, colors: Colors, cx: &Context<Self>) -> Div {
        let lines = div()
            .flex()
            .flex_col()
            .items_center()
            .child(no_results.message.clone())
            .when(no_results.filters_on, |lines| {
                lines.child("Filters are on.")
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .gap(space::S16)
            .items_center()
            .justify_center()
            .px(space::S16)
            .text_color(colors.ink3)
            .child(lines)
            .when(no_results.filters_on, |state| {
                state.child(
                    div()
                        .id("clear-filters")
                        .key_context(BUTTON)
                        .track_focus(&self.clear_focus)
                        .on_action(cx.listener(|this, _: &controls::Press, window, cx| {
                            this.clear_filters(window, cx);
                        }))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(size::CONTROL)
                        .px(space::S16)
                        .rounded(radius::field())
                        .border_1()
                        .border_color(colors.line)
                        .text_color(colors.ink)
                        .cursor_pointer()
                        .hover(move |style| style.bg(colors.hover))
                        .active(move |style| style.bg(colors.field))
                        .focus(move |style| {
                            crate::theme::keyboard_only(style, |style| {
                                style.border_color(colors.ink)
                            })
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_filters(window, cx);
                        }))
                        .child("Clear filters"),
                )
            })
    }

    /// Which saved widths the open list uses.
    fn list_kind(&self, cx: &App) -> ListKind {
        let listing = self.listing.read(cx);
        if listing.in_results() {
            ListKind::Results
        } else if listing.host_folder_path(cx).is_some() {
            ListKind::Host
        } else {
            ListKind::Disk
        }
    }

    /// Sets `column` to the width of its widest value among the rows drawn last (item 24).
    fn fit_column(&mut self, column: Col, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.list_kind(cx);
        let listing = self.listing.read(cx);
        let resource_column = listing.resource_forks();
        let local_times = listing.local_times();
        let mut widest = 0f32;
        let (first, last) = self.visible_rows.get();
        for position in first..last {
            if let Some(row) = listing.row(position) {
                let cell = FileRow::new(&row, position, resource_column, local_times);
                widest = widest.max(fit_width(window, cell.column_text(column)));
            }
        }
        // The text plus a hairline of slack, so the fit is not itself cut.
        let widest = if column == Col::Name {
            // The icon and the gaps around it, and the label dot, sit in the cell too.
            widest
                + f32::from(
                    Density::default().icon_size() + metrics::ICON_GAP * 2. + metrics::LABEL_DOT,
                )
        } else {
            widest
        };
        let width = col_widths::fit_target(widest, column);
        self.layout.update(cx, |layout, cx| {
            let write = layout.fit_column(kind, column, width);
            layout.save(write, cx);
        });
        cx.notify();
    }

    fn render_header(
        &self,
        sort: SortSpec,
        resource_column: bool,
        in_results: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Div {
        let label = |column, text| self.header_label(column, text, sort, colors, cx);
        let kind = self.list_kind(cx);
        let widths = self.layout.read(cx).column_widths(kind);
        let line = colors.line;
        let handle = |column: Col, cell: Div| {
            resizable(
                kind,
                column,
                widths.of(column),
                cell,
                self.layout.clone(),
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        this.fit_column(column, window, cx);
                    }
                }),
                line,
            )
        };
        // The header scrolls sideways with the rows below it.
        let scrolled = self.scroll.0.borrow().base_handle.offset().x;
        let content = widths.content(in_results, resource_column);
        wide_row_frame(content)
            .text_size(text::SMALL.size)
            .text_color(colors.ink3)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.right_press_header(event.position, window, cx);
                }),
            )
            .child(
                columns(Pixels::ZERO)
                    .relative()
                    .left(scrolled)
                    .child(handle(
                        Col::Name,
                        name_cell(widths.of(Col::Name)).child(label(SortColumn::Name, "Name")),
                    ))
                    .when(in_results, |header| {
                        header.child(handle(
                            Col::Folder,
                            folder_cell(widths.of(Col::Folder))
                                .child(label(SortColumn::Folder, "Folder")),
                        ))
                    })
                    .child(handle(
                        Col::Modified,
                        modified_cell(widths.of(Col::Modified))
                            .child(label(SortColumn::Modified, "Modified")),
                    ))
                    .child(handle(
                        Col::Size,
                        size_cell(widths.of(Col::Size)).child(label(SortColumn::Size, "Size")),
                    ))
                    .when(resource_column, |header| {
                        header.child(handle(
                            Col::Resource,
                            resource_cell(widths.of(Col::Resource))
                                .child(label(SortColumn::ResourceFork, "Resource fork")),
                        ))
                    })
                    .child(handle(
                        Col::Kind,
                        kind_cell(widths.of(Col::Kind)).child(label(SortColumn::Kind, "Kind")),
                    )),
            )
    }
}

impl Focusable for Explorer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The last component of a path, for sentences.
fn leaf(item: &HostPath) -> String {
    item.path()
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The plain paths of `items`.
fn paths_of(items: &[HostPath]) -> Vec<std::path::PathBuf> {
    items.iter().map(|item| item.path().to_path_buf()).collect()
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = crate::watchdog::scope("explorer.render");
        let colors = Theme::get(cx).colors;
        let columns_on = self.columns_drawn(cx);
        let slide = {
            let listing = self.listing.read(cx);
            let count = listing.len();
            let content_shown = count > 0
                || listing.show_loading()
                || !matches!(listing.state(), LoadState::Loading | LoadState::Idle);
            self.motion_frame(count, content_shown, window, cx)
        }
        // Columns keep their places: no folder slide.
        .filter(|_| !columns_on);
        let plate = self.glide_paint.map(|(_, top)| {
            let scroll_y = self.scroll.0.borrow().base_handle.offset().y;
            // Under the rows: the row it is moving to leaves its own fill to it.
            div()
                .absolute()
                .top(top + scroll_y)
                .left(metrics::ROW_INSET)
                .right(metrics::ROW_INSET)
                .h(Density::default().row_height())
                .rounded(radius::row())
                .bg(colors.mark)
        });
        let listing = self.listing.read(cx);
        let count = listing.len();
        let sort = listing.sort();
        let resource_column = listing.resource_forks();
        let in_results = listing.in_results();
        let searching = self.search.read(cx).is_active();
        let no_results = (in_results && listing.is_empty()).then(|| {
            let search = self.search.read(cx);
            NoResults::new(
                search.text(),
                !listing.terms().is_empty(),
                search.filters().is_active(),
            )
        });
        let unavailable = match listing.state() {
            LoadState::Unavailable(availability) => Some(availability.clone()),
            _ => None,
        };
        let volume_label: SharedString = listing
            .location()
            .and_then(|location| location.crumbs().first())
            .map_or_else(|| "This disk".into(), |crumb| crumb.name.clone());
        let message: Option<(SharedString, Option<SharedString>)> = if no_results.is_some() {
            None
        } else if listing.show_loading() {
            Some(("Reading this folder\u{2026}".into(), None))
        } else {
            match listing.state() {
                LoadState::Ready if listing.is_empty() && listing.filtered() => Some((
                    "No names match".into(),
                    Some("Clear the filter with Esc to see the folder again.".into()),
                )),
                LoadState::Ready if listing.is_empty() => {
                    let location = listing.location();
                    let folder = location.map(|location| location.name().clone());
                    let at_root = location.is_none_or(|location| location.crumbs().len() <= 1);
                    // With hidden items in it, "nothing is stored" would be false; the status
                    // bar counts them.
                    let detail = (listing.hidden_count() == 0).then(|| {
                        empty_folder_detail(
                            folder.as_ref().map_or("", |name| name.as_ref()),
                            &volume_label,
                            at_root,
                        )
                    });
                    Some((
                        "This folder is empty".into(),
                        detail.map(SharedString::from),
                    ))
                }
                LoadState::Failed(text) => Some((text.clone(), None)),
                LoadState::Idle
                | LoadState::Loading
                | LoadState::Ready
                | LoadState::Unavailable(_) => None,
            }
        };
        let note = self.ops_notice.clone().or_else(|| listing.note().cloned());

        let icons = self.icons(cx);
        let list = if icons {
            let width = f32::from(self.grid_width.get());
            self.grid_columns = icon_grid::columns_for(width, Self::tile_side());
            uniform_list(
                "icon-grid",
                icon_grid::row_count(count, self.grid_columns),
                cx.processor(Self::render_tiles),
            )
        } else {
            // The columns may add up to more than the view: the list scrolls sideways.
            let rows = uniform_list("file-list", count, cx.processor(Self::render_rows));
            if columns_on {
                rows
            } else {
                rows.with_horizontal_sizing_behavior(
                    gpui::ListHorizontalSizingBehavior::Unconstrained,
                )
            }
        }
        .track_scroll(self.scroll.clone())
        .size_full()
        .on_drag_move(
            cx.listener(|this, event: &gpui::DragMoveEvent<DragPaths>, window, cx| {
                this.edge_scroll(event, cx);
                let at = event.event.position;
                this.drag_over_list(event.bounds, at, window.window_handle().window_id(), cx);
                if dnd::outside(at, window.viewport_size()) {
                    let drag = event.drag(cx);
                    let (items, face) = (drag.get(), drag.face());
                    let paths: Vec<_> =
                        items.iter().map(|item| item.path().to_path_buf()).collect();
                    let look = face.map(|(name, glyph)| {
                        DragLook::new(&name, glyph, paths.len().max(1), window, cx)
                    });
                    this.leave_window(at, Leaving::Host(paths, look), window, cx);
                }
            }),
        )
        .on_drag_move(cx.listener(
            |this, event: &gpui::DragMoveEvent<DragEntries>, window, cx| {
                let at = event.event.position;
                this.drag_over_list(event.bounds, at, window.window_handle().window_id(), cx);
                if dnd::outside(at, window.viewport_size()) {
                    let drag = event.drag(cx);
                    let selection = drag.get();
                    let count = selection.as_ref().map_or(1, |s| s.items.len().max(1));
                    let look = drag
                        .face()
                        .map(|(name, glyph)| DragLook::new(&name, glyph, count, window, cx));
                    this.leave_window(at, Leaving::Volume(selection, look), window, cx);
                }
            },
        ))
        .on_drag_move(cx.listener(
            |this, event: &gpui::DragMoveEvent<ExternalPaths>, window, cx| {
                let id = window.window_handle().window_id();
                this.drag_over_list(event.bounds, event.event.position, id, cx);
            },
        ))
        .on_drop(cx.listener(|this, dragged: &DragPaths, window, cx| {
            this.drop_paths_here(dragged, window, cx);
        }))
        .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
            this.drop_external_here(dropped, window, cx);
        }))
        .on_drop(cx.listener(|this, dragged: &DragEntries, window, cx| {
            this.drop_entries_here(dragged, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.begin_marquee(event, cx);
                // Ctrl and Shift keep the selection: the marquee adds to it.
                if !(event.modifiers.secondary() || event.modifiers.shift) {
                    this.listing
                        .update(cx, |listing, cx| listing.clear_selection(cx));
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.right_press_empty(event.position, window, cx);
            }),
        );

        let toast_view = self.toast_frame(window).map(|(toast, frame)| {
            toast.view(
                frame,
                cx.listener(|this, _, window, cx| match this.toast_show.take() {
                    Some(path) => {
                        this.show_result(&path, cx);
                        this.dismiss_toast(cx);
                    }
                    None => this.undo(&host_ops::Undo, window, cx),
                }),
                cx,
            )
        });
        // The target's outline dips while its folder is about to spring open: one frame after
        // another until it has.
        if let Some(DropTarget::Row(position)) = self.drop_target
            && cx.has_active_drag()
            && SpringState::strength(cx, &SpringKey::Row(position), motion::reduced(cx)).1
        {
            window.request_animation_frame();
        }
        let list_area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .when_some(slide, |area, (offset, opacity)| {
                area.left(px(offset)).opacity(opacity)
            })
            .children(plate)
            .child(list)
            .when(!icons && !columns_on, |area| {
                area.child(self.h_scrollbar.clone())
            })
            .children(self.marquee_overlay(&colors, cx))
            .children(self.drop_here_overlay(&colors, cx))
            .children(self.spread_overlay(window, cx))
            .children(toast_view)
            .child(self.compress_sheet.clone())
            .when(icons, |area| {
                // Measures the width the tiles flow in; a change draws the next frame again.
                let width = self.grid_width.clone();
                area.child(
                    canvas(
                        move |bounds, window, _| {
                            if width.replace(bounds.size.width) != bounds.size.width {
                                window.refresh();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .children(message.map(|(title, detail)| {
                let area = div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(space::S16)
                    .text_color(colors.ink3);
                if detail.is_none() {
                    area.child(title)
                } else {
                    area.child(state_message(title, detail, &colors))
                }
            }))
            .children(
                no_results
                    .as_ref()
                    .map(|no_results| self.render_no_results(no_results, colors, cx)),
            )
            .children(unavailable.as_ref().map(|availability| {
                self.render_unavailable(availability, volume_label.clone(), colors, cx)
            }))
            // Last, so it draws above the empty-state text of a locked or unreadable volume (the text sat on
            // top of the sheet's buttons when the card grew, found driving a VeraCrypt system drive).
            .child(self.unlock_sheet.clone());

        let list_area: AnyElement = if columns_on {
            self.render_strip(list_area, window, cx)
        } else {
            list_area.into_any_element()
        };
        let list_view = div()
            .key_context(if self.renaming.is_some() {
                RENAMING
            } else if let Some((mode, _)) = &self.name_bar {
                // Two identifiers: the list's keys stay, the name bar's come on top.
                match mode {
                    NameBarMode::Filter => "FileList NameBar",
                    NameBarMode::Select => "FileList NameBar NameSelect",
                }
            } else {
                FILE_LIST
            })
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, _| {
                window.focus(&this.focus);
            }))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::move_to_first))
            .on_action(cx.listener(Self::move_to_last))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::select_to_first))
            .on_action(cx.listener(Self::select_to_last))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::new_folder))
            .on_action(cx.listener(Self::new_text_file))
            .on_action(cx.listener(Self::move_to_trash))
            .on_action(cx.listener(Self::delete_permanently))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::paste_items))
            .on_action(cx.listener(Self::paste_into_items))
            .on_action(cx.listener(|this, _: &host_ops::CopyItems, _, cx| {
                this.remember_items(false, cx);
            }))
            .on_action(cx.listener(|this, _: &host_ops::CutItems, _, cx| {
                this.remember_items(true, cx);
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditLeft, _, cx| {
                this.edit(cx, |e| e.left(false));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditRight, _, cx| {
                this.edit(cx, |e| e.right(false));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectLeft, _, cx| {
                this.edit(cx, |e| e.left(true));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectRight, _, cx| {
                this.edit(cx, |e| e.right(true));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditHome, _, cx| {
                this.edit(cx, |e| e.home(false));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditEnd, _, cx| {
                this.edit(cx, |e| e.end(false));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditBackspace, _, cx| {
                this.edit(cx, |e| e.backspace());
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditDelete, _, cx| {
                this.edit(cx, |e| e.delete());
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectAll, _, cx| {
                this.edit(cx, |e| e.select_all());
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditWordLeft, _, cx| {
                this.edit(cx, |e| e.word_left(false));
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditWordRight, _, cx| {
                this.edit(cx, |e| e.word_right(false));
            }))
            .on_action(
                cx.listener(|this, _: &host_ops::EditSelectWordLeft, _, cx| {
                    this.edit(cx, |e| e.word_left(true));
                }),
            )
            .on_action(
                cx.listener(|this, _: &host_ops::EditSelectWordRight, _, cx| {
                    this.edit(cx, |e| e.word_right(true));
                }),
            )
            .on_action(
                cx.listener(|this, _: &host_ops::EditDeleteWordBack, _, cx| {
                    this.edit(cx, |e| e.delete_word_back());
                }),
            )
            .on_action(
                cx.listener(|this, _: &host_ops::EditDeleteWordForward, _, cx| {
                    this.edit(cx, |e| e.delete_word_forward());
                }),
            )
            .on_action(cx.listener(|this, _: &host_ops::EditCommit, window, cx| {
                this.commit_rename(window, cx);
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditCancel, _, cx| {
                this.cancel_rename(cx);
            }))
            .on_action(cx.listener(Self::show_in_folder))
            .on_action(cx.listener(Self::show_package_contents))
            .on_action(cx.listener(Self::show_original))
            .on_action(cx.listener(Self::open_in_app))
            .on_action(cx.listener(Self::toggle_quick_look))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::filter_folder))
            .on_action(cx.listener(Self::select_by_pattern))
            .on_action(cx.listener(Self::invert_selection))
            .on_action(cx.listener(Self::bar_backspace))
            .on_action(cx.listener(Self::bar_delete_word))
            .on_action(cx.listener(Self::bar_clear))
            .on_action(cx.listener(Self::bar_commit))
            .on_action(cx.listener(Self::open_menu))
            .on_action(cx.listener(Self::copy_folder_path))
            .on_action(cx.listener(Self::share))
            .on_action(cx.listener(Self::send_with_hop))
            .on_action(cx.listener(Self::open_with))
            .on_action(cx.listener(Self::set_wallpaper))
            .on_action(cx.listener(|this, _: &context::RotateLeft, w, cx| this.rotate(-1, w, cx)))
            .on_action(cx.listener(|this, _: &context::RotateRight, w, cx| this.rotate(1, w, cx)))
            .on_action(cx.listener(|this, _: &context::Compress, w, cx| {
                this.compress_selection(w, cx);
            }))
            .on_action(cx.listener(|this, _: &context::CompressDialog, w, cx| {
                this.compress_dialog(w, cx);
            }))
            .on_action(cx.listener(|this, _: &context::ExtractHere, w, cx| {
                this.extract_selected(ExtractMode::Smart, false, w, cx);
            }))
            .on_action(cx.listener(|this, _: &context::ExtractToFolder, w, cx| {
                this.extract_selected(ExtractMode::Folder, false, w, cx);
            }))
            .on_action(cx.listener(|this, _: &context::ExtractTo, w, cx| {
                this.extract_selected(ExtractMode::Smart, true, w, cx);
            }))
            .on_action(
                cx.listener(|this, _: &context::LabelRed, _, cx| this.label_selection(6, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::LabelOrange, _, cx| this.label_selection(7, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::LabelYellow, _, cx| this.label_selection(5, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::LabelGreen, _, cx| this.label_selection(2, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::LabelBlue, _, cx| this.label_selection(4, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::LabelPurple, _, cx| this.label_selection(3, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::LabelGray, _, cx| this.label_selection(1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &context::ClearLabel, _, cx| this.label_selection(0, cx)),
            )
            .on_action(cx.listener(|this, _: &context::CopyName, _, cx| {
                this.copy_rows(CopyKind::Name, cx);
            }))
            .on_action(cx.listener(|this, _: &context::CopyPathQuoted, _, cx| {
                this.copy_rows(CopyKind::PathQuoted, cx);
            }))
            .on_action(cx.listener(Self::duplicate))
            .on_action(cx.listener(Self::open_terminal))
            .on_action(cx.listener(Self::customize_toolbar))
            .on_action(cx.listener(Self::checksum_item))
            .on_action(cx.listener(Self::toggle_hidden))
            .on_action(cx.listener(Self::select_same_kind))
            .on_action(cx.listener(Self::pin_folder))
            .on_action(cx.listener(Self::pin_current_folder))
            .on_action(cx.listener(|this, _: &context::CopyPath, _, cx| {
                this.copy_rows(CopyKind::Path, cx);
            }))
            .on_action(cx.listener(|this, _: &context::CopyMacPath, _, cx| {
                this.copy_rows(CopyKind::MacPath, cx);
            }))
            .on_action(cx.listener(|this, _: &context::CopyNodeId, _, cx| {
                this.copy_rows(CopyKind::NodeId, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortByName, _, cx| {
                this.sort_column(SortColumn::Name, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortByModified, _, cx| {
                this.sort_column(SortColumn::Modified, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortBySize, _, cx| {
                this.sort_column(SortColumn::Size, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortByResourceFork, _, cx| {
                this.sort_column(SortColumn::ResourceFork, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortByKind, _, cx| {
                this.sort_column(SortColumn::Kind, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortByFolder, _, cx| {
                this.sort_column(SortColumn::Folder, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortByRelevance, _, cx| {
                this.sort_column(SortColumn::Relevance, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortAscending, _, cx| {
                this.sort_direction(false, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortDescending, _, cx| {
                this.sort_direction(true, cx);
            }))
            .on_action(cx.listener(|this, _: &context::SortFoldersFirst, _, cx| {
                this.sort_folders_first(cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.key_down(event, cx);
            }))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // A source that cannot be browsed has no columns to show.
            .when(unavailable.is_none() && !icons && !columns_on, |view| {
                view.child(self.render_header(sort, resource_column, in_results, &colors, cx))
            })
            .child(list_area)
            .children(self.menu.entity())
            .children(note.map(|text| {
                row_frame().child(
                    columns(Pixels::ZERO)
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink3)
                        // A note longer than the row is cut at its edge, and its last words
                        // are often the next step: hovering shows all of it (Z3).
                        .child({
                            let full = text.clone();
                            div()
                                .id("explorer-note")
                                .truncate()
                                .tooltip(move |_, cx| {
                                    crate::components::sidebar::tooltip(full.clone(), cx)
                                })
                                .child(text)
                        }),
                )
            }));

        let bar = self.bar_slot(window, cx);

        // The filter row sits outside the list's key context and focus capture, so a click in
        // its menus does not move focus to the list and its keys never reach type-to-select.
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Esc leaves the toolbar's edit mode wherever the focus is in this view.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.customizing && event.keystroke.key == "escape" {
                    this.set_customizing(false, cx);
                    cx.stop_propagation();
                }
            }))
            .when(crate::picker::active().is_none(), |view| view.child(bar))
            .when(searching, |view| view.child(self.filter_row.clone()))
            .children(
                self.name_bar
                    .as_ref()
                    .filter(|_| !searching)
                    .map(|(mode, text)| {
                        let listing = self.listing.read(cx);
                        let note = match mode {
                            NameBarMode::Filter => {
                                name_bar::filter_note(listing.len(), listing.unfiltered_len())
                            }
                            NameBarMode::Select => String::new(),
                        };
                        let field = (*mode == NameBarMode::Select).then(|| {
                            field_line(
                                "name-bar-text",
                                text,
                                false,
                                true,
                                &Theme::get(cx).colors,
                                cx,
                                |this: &mut Self| this.name_bar.as_mut().map(|(_, edit)| edit),
                            )
                            .into_any_element()
                        });
                        name_bar::view(*mode, text.text(), field, note.into(), cx)
                    }),
            )
            .when(self.renaming.is_some(), |view| {
                let this = cx.entity().downgrade();
                let hover = this.clone();
                view.child(crate::components::emoji_bar::view(
                    move |emoji, _, cx| {
                        this.update(cx, |this, cx| this.edit(cx, |edit| edit.insert(emoji)))
                            .ok();
                    },
                    move |over, _, cx| {
                        hover.update(cx, |this, _| this.emoji_hover = over).ok();
                    },
                    cx,
                ))
            })
            .child(list_view)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pending_selection_waits_for_its_own_folder() {
        use std::path::Path;
        let (home, wanted) = (Path::new("/home/a"), Path::new("/data/photos"));
        assert!(!super::select_is_due(Some(wanted), Some(home)));
        assert!(!super::select_is_due(Some(wanted), None));
        assert!(super::select_is_due(Some(wanted), Some(wanted)));
        assert!(super::select_is_due(None, Some(home)));
    }

    use super::*;

    /// A buffer and a clock to step by hand.
    struct Typist {
        buffer: TypeBuffer,
        start: Instant,
    }

    impl Typist {
        fn new() -> Self {
            Self {
                buffer: TypeBuffer::default(),
                start: Instant::now(),
            }
        }

        fn at(&self, millis: u64) -> Instant {
            self.start + Duration::from_millis(millis)
        }
    }

    /// The names the fake list holds, matched by prefix.
    fn names(prefix: &str) -> bool {
        ["alpha", "beta", "bravo", "x y"]
            .iter()
            .any(|name| name.starts_with(prefix))
    }

    #[test]
    fn deeper_slides_from_the_right_and_up_from_the_left() {
        assert_eq!(slide_offset(2, 3), motion::FOLDER_SLIDE);
        assert_eq!(slide_offset(3, 3), motion::FOLDER_SLIDE);
        assert_eq!(slide_offset(3, 1), -motion::FOLDER_SLIDE);
    }

    #[test]
    fn the_row_under_the_pointer_follows_the_scroll() {
        let bounds = Bounds::new(point(px(100.), px(50.)), gpui::size(px(400.), px(240.)));
        let row = px(24.);
        let at = |x: f32, y: f32| point(px(x), px(y));
        // Unscrolled: the first row, the third row.
        assert_eq!(row_under(at(200., 50.), bounds, px(0.), row, 100), Some(0));
        assert_eq!(
            row_under(at(200., 50. + 24. * 2. + 5.), bounds, px(0.), row, 100),
            Some(2)
        );
        // Scrolled down by ten rows: the same pointer is over row 12.
        assert_eq!(
            row_under(at(200., 105.), bounds, px(-240.), row, 100),
            Some(12)
        );
        // Outside the list, past the last row, or a zero row height: nothing.
        assert_eq!(row_under(at(50., 60.), bounds, px(0.), row, 100), None);
        assert_eq!(row_under(at(200., 40.), bounds, px(0.), row, 100), None);
        assert_eq!(row_under(at(200., 280.), bounds, px(0.), row, 3), None);
        assert_eq!(row_under(at(200., 60.), bounds, px(0.), px(0.), 100), None);
    }

    #[test]
    fn a_row_is_fully_visible_only_inside_the_list() {
        let (row, height) = (px(24.), px(240.));
        assert!(row_fully_visible(0, px(0.), height, row));
        assert!(row_fully_visible(9, px(0.), height, row));
        assert!(!row_fully_visible(10, px(0.), height, row));
        assert!(!row_fully_visible(0, px(-12.), height, row));
        assert!(row_fully_visible(10, px(-24.), height, row));
    }

    #[test]
    fn grows_within_the_timeout() {
        let mut typist = Typist::new();
        assert!(typist.buffer.type_char('b', typist.at(0), names));
        assert!(typist.buffer.type_char('r', typist.at(900), names));
        assert_eq!(typist.buffer.text, "br");
    }

    #[test]
    fn exactly_the_timeout_still_grows() {
        let mut typist = Typist::new();
        typist.buffer.type_char('b', typist.at(0), names);
        typist.buffer.type_char('r', typist.at(1000), names);
        assert_eq!(typist.buffer.text, "br");
    }

    #[test]
    fn starts_over_after_the_timeout() {
        let mut typist = Typist::new();
        typist.buffer.type_char('b', typist.at(0), names);
        assert!(typist.buffer.type_char('a', typist.at(1001), names));
        assert_eq!(typist.buffer.text, "a");
    }

    #[test]
    fn restarts_with_the_last_character_when_nothing_matches() {
        let mut typist = Typist::new();
        typist.buffer.type_char('z', typist.at(0), |_| false);
        let mut seen = Vec::new();
        let matched = typist.buffer.type_char('b', typist.at(100), |prefix| {
            seen.push(prefix.to_owned());
            names(prefix)
        });
        assert!(matched);
        assert_eq!(seen, ["zb", "b"]);
        assert_eq!(typist.buffer.text, "b");
    }

    #[test]
    fn a_single_unmatched_character_is_tried_once() {
        let mut typist = Typist::new();
        let mut tries = 0;
        let matched = typist.buffer.type_char('q', typist.at(0), |_| {
            tries += 1;
            false
        });
        assert!(!matched);
        assert_eq!(tries, 1);
        assert_eq!(typist.buffer.text, "q");
    }

    #[test]
    fn space_with_no_buffer_is_ignored() {
        let mut typist = Typist::new();
        let mut asked = false;
        let matched = typist.buffer.type_char(' ', typist.at(0), |_| {
            asked = true;
            true
        });
        assert!(!matched);
        assert!(!asked);
        assert!(typist.buffer.text.is_empty());
    }

    #[test]
    fn space_after_the_timeout_is_ignored() {
        let mut typist = Typist::new();
        typist.buffer.type_char('x', typist.at(0), names);
        assert!(!typist.buffer.type_char(' ', typist.at(2000), names));
        assert!(!typist.buffer.is_active(typist.at(2000)));
    }

    #[test]
    fn space_inside_a_name_is_part_of_it() {
        let mut typist = Typist::new();
        typist.buffer.type_char('x', typist.at(0), names);
        assert!(typist.buffer.type_char(' ', typist.at(300), names));
        assert!(typist.buffer.type_char('y', typist.at(600), names));
        assert_eq!(typist.buffer.text, "x y");
    }

    fn spec(column: SortColumn, descending: bool) -> SortSpec {
        SortSpec {
            column,
            descending,
            folders_first: false,
        }
    }

    #[test]
    fn results_cycle_ascending_descending_relevance() {
        let relevance = spec(SortColumn::Relevance, false);
        let name_up = next_sort(relevance, SortColumn::Name, true);
        assert_eq!(name_up, spec(SortColumn::Name, false));
        let name_down = next_sort(name_up, SortColumn::Name, true);
        assert_eq!(name_down, spec(SortColumn::Name, true));
        assert_eq!(next_sort(name_down, SortColumn::Name, true), relevance);
    }

    #[test]
    fn results_start_another_column_ascending() {
        let current = spec(SortColumn::Name, true);
        assert_eq!(
            next_sort(current, SortColumn::Folder, true),
            spec(SortColumn::Folder, false)
        );
        assert_eq!(
            next_sort(spec(SortColumn::Relevance, false), SortColumn::Folder, true),
            spec(SortColumn::Folder, false)
        );
    }

    #[test]
    fn a_folder_flips_the_direction_and_never_leaves_the_column() {
        let name_up = spec(SortColumn::Name, false);
        let name_down = next_sort(name_up, SortColumn::Name, false);
        assert_eq!(name_down, spec(SortColumn::Name, true));
        assert_eq!(next_sort(name_down, SortColumn::Name, false), name_up);
        assert_eq!(
            next_sort(name_up, SortColumn::Size, false),
            spec(SortColumn::Size, false)
        );
    }

    #[test]
    fn nothing_found_for_a_query_names_the_query() {
        assert_eq!(
            NoResults::new("report", true, false),
            NoResults {
                message: "No names contain \u{201c}report\u{201d}.".to_owned(),
                filters_on: false,
            }
        );
        // The query is shown as typed, minus the spaces around it.
        assert_eq!(
            NoResults::new("  two words ", true, false).message,
            "No names contain \u{201c}two words\u{201d}."
        );
    }

    #[test]
    fn filters_alone_have_their_own_sentence() {
        assert_eq!(
            NoResults::new("", false, true),
            NoResults {
                message: "Nothing matches these filters.".to_owned(),
                filters_on: true,
            }
        );
        // Spaces are not terms.
        assert_eq!(
            NoResults::new("   ", false, true).message,
            "Nothing matches these filters."
        );
    }

    #[test]
    fn filters_on_adds_the_clear_offer_to_either_sentence() {
        assert!(NoResults::new("report", true, true).filters_on);
        assert!(NoResults::new("", false, true).filters_on);
        assert!(!NoResults::new("report", true, false).filters_on);
        assert!(!NoResults::new("", false, false).filters_on);
    }

    #[test]
    fn clear_ends_the_name() {
        let mut typist = Typist::new();
        typist.buffer.type_char('b', typist.at(0), names);
        typist.buffer.clear();
        assert!(!typist.buffer.is_active(typist.at(10)));
        assert!(!typist.buffer.type_char(' ', typist.at(20), names));
    }

    #[test]
    fn a_partition_with_nothing_on_it_is_not_called_a_format() {
        assert_eq!(unsupported_title("Empty"), "Nothing is stored here");
        assert_eq!(unsupported_title("MFS"), "Disk Atlas cannot read MFS yet");
    }

    #[test]
    fn an_open_name_editor_follows_its_item() {
        let rows = |names: &'static [&'static str]| move |at: usize| names[at] == "new.txt";
        assert_eq!(moved_row(1, 3, rows(&["m", "new.txt", "z"])), Some(1));
        assert_eq!(moved_row(1, 4, rows(&["a", "m", "new.txt", "z"])), Some(2));
        assert_eq!(moved_row(2, 1, rows(&["new.txt"])), Some(0));
        assert_eq!(moved_row(1, 2, rows(&["m", "z"])), None);
    }
}
