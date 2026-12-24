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

//! The sidebar: the places the user can browse, grouped, with the current one marked.
//!
//! Disks and disk images list each device as a collapsible heading (model, size and a thin bar of
//! its partitions to scale) with its readable volumes indented below it, the filesystem name at
//! the right of each. System partitions, formats with no reader and partitions that failed to
//! mount sit behind a quiet "N other partitions" row. A disk whose volumes the host already
//! mounts is left out of Disks; its volumes show under This computer with the disk's model. A
//! device that could not be opened is one selectable row, and a notice under Disks offers to
//! restart with the rights to read it (`r1-redesign.md` 3.1 and 3.2). Host folders and drives are plain rows. Opening a disk image lives in the command
//! bar's "more" menu, in `Ctrl+O`, and in dropping a file on the window.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnimationExt, AnyElement, AnyView, App, ClipboardItem, Context, Div, ElementId, Entity,
    EventEmitter, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Point, Render, RenderImage, SharedString, Stateful, Subscription, Transformation,
    Window, canvas, div, prelude::*, px, radians, relative, svg,
};

use crate::assets::icon;
use crate::components::customize;
use crate::components::drag_ghost::DragGhost;
use crate::components::menu::{CloseReason, MenuItem, MenuSlot};
use crate::components::permission;
use crate::components::reflow::{self, Reflow};
use crate::elevation;
use crate::format;
use crate::keymap::workspace::Search;
use crate::keymap::{SIDEBAR, context, menu as menu_keys};
use crate::platform::shell;
use crate::state::device_access::DeviceAccess;
use crate::state::dnd::{DragPaths, DragPin, DropOn, GlowKey, Payload, accept_drops, accept_onto};
use crate::state::extras::{self, Extra};
use crate::state::goto;
use crate::state::history;
use crate::state::hop::{Hop, Status as HopStatus};
use crate::state::menus::{
    BUILT, DiskFacts, LockOffer, MenuState, MenuTarget, UseRealtimeDevice, VolumeFacts, build,
};
use crate::state::navigation::{Location, Navigation};
use crate::state::order::SortSpec;
use crate::state::pins::{self, CloudPlace, SyncRequests};
use crate::state::properties::{PropertiesTarget, PropertiesWindows, Request};
use crate::state::rename::RenameEdit;
use crate::state::row_priority::{Rank, shrink_factor};
use crate::state::settings::{SettingValue, Settings};
use crate::state::sidebar_layout::{self as layout, HIDDEN_KEY, SECTIONS_KEY, Section};
use crate::state::sources::{
    Availability, Disk, DiskId, Source, SourceGroup, SourceId, SourceKind, Sources, SystemKind,
    is_quiet_role,
};
use crate::state::sources::{SourcesEvent, WriteOffer, confirm_text_for};
use crate::state::view::{ViewMode, ViewState};
use crate::state::window_layout::WindowLayout;
use crate::theme::Glyph;
use crate::theme::{
    Colors, Theme, metrics,
    motion::{self, Disclosure, Entrance, Reveal},
    scale::{Density, radius, size, space, text},
};
use disk_atlas_lib::fs::SnapshotInfo;
use disk_atlas_lib::fs::probe::VolumeRole;
use disk_atlas_lib::mac::trash::TrashFolder;

/// The groups in the order the sidebar draws them.
const GROUP_ORDER: [SourceGroup; 3] = [
    SourceGroup::Disks,
    SourceGroup::DiskImages,
    SourceGroup::ThisComputer,
];

mod sections;
use sections::{Arrangement, Buckets};

/// For each group in `GROUP_ORDER` that has at least one entry, the positions in `groups` that
/// belong to it, in their original order. Groups with no entries are left out.
fn group_indices(groups: &[SourceGroup]) -> Vec<(SourceGroup, Vec<usize>)> {
    GROUP_ORDER
        .iter()
        .filter_map(|&group| {
            let indices: Vec<usize> = groups
                .iter()
                .enumerate()
                .filter(|(_, candidate)| **candidate == group)
                .map(|(index, _)| index)
                .collect();
            (!indices.is_empty()).then_some((group, indices))
        })
        .collect()
}

/// Where a partition of a disk is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Placement {
    /// A row of its own under the disk.
    Listed,
    /// Behind the disk's "N other partitions" row, with this one-line reason.
    Other(SharedString),
}

/// Decides where a partition goes (`r1-redesign.md` 3.2): a system partition is behind "other
/// partitions" even when readable; so is one with no reader, unknown content or a failed mount.
fn placement(system: Option<SystemKind>, availability: &Availability) -> Placement {
    if let Some(kind) = system {
        return Placement::Other(kind.reason().into());
    }
    match availability {
        Availability::Browsable
        | Availability::NeedsElevation
        | Availability::NoDisc
        | Availability::Locked
        | Availability::DeviceLocked
        | Availability::DeviceWaiting { .. }
        | Availability::Disconnected => Placement::Listed,
        Availability::Unsupported { format: name } => {
            Placement::Other(unsupported_reason(name).into())
        }
        Availability::Failed(text) => Placement::Other(text.clone()),
    }
}

/// The one-line reason a format with no reader is not listed.
fn unsupported_reason(format: &str) -> String {
    match format {
        "Unknown" => "Disk Atlas does not recognise what is stored here.".to_owned(),
        "Empty" => "Nothing is stored here.".to_owned(),
        other => format!("{other}. Disk Atlas cannot read {other} yet."),
    }
}

/// The role set after a container volume's name, in `ink3`: only when the name does not already
/// say it ("Macintosh HD - Data" needs no "Data").
fn role_note(label: &str, role: Option<VolumeRole>) -> Option<&'static str> {
    let name = role?.name();
    (!label.to_lowercase().contains(&name.to_lowercase())).then_some(name)
}

/// The text of the row that folds a volume's snapshots.
fn snapshot_title(count: usize) -> String {
    if count == 1 {
        "1 snapshot".to_owned()
    } else {
        format!("{count} snapshots")
    }
}

/// The text of "N other partitions".
fn other_title(count: usize) -> String {
    if count == 1 {
        "1 other partition".to_owned()
    } else {
        format!("{count} other partitions")
    }
}

/// The line for the space of a disk that no partition covers.
fn unallocated_title(bytes: u64) -> String {
    format!("Unallocated, {}", format::size(bytes))
}

/// The space no partition covers, listed with the other partitions. It holds nothing to open, so
/// it takes no hover and no click.
fn unallocated_item(title: SharedString, colors: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .py(space::S4)
        .pl(metrics::ROW_PADDING + space::S8 + space::S16)
        .pr(space::S8)
        .child(div().text_color(colors.ink2).child(title))
        .child(
            div()
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child("No partition uses this space."),
        )
}

/// The notice under Disks when `count` disks cannot be read without permission.
fn permission_notice(count: usize) -> String {
    if count == 1 {
        "1 disk needs permission before Disk Atlas can read it.".to_owned()
    } else {
        format!("{count} disks need permission before Disk Atlas can read them.")
    }
}

/// One piece of a disk's usage bar: where it starts, how wide it is (both as fractions of the
/// disk), and whether it is the volume being browsed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Segment {
    left: f32,
    width: f32,
    current: bool,
}

/// The partitions `(start, len, is_current)` of a disk of `total` bytes, to scale. Pieces that
/// lie outside the disk are clamped; empty ones are dropped.
fn bar_segments(parts: &[(u64, u64, bool)], total: u64) -> Vec<Segment> {
    if total == 0 {
        return Vec::new();
    }
    let total = total as f64;
    parts
        .iter()
        .filter_map(|&(start, len, current)| {
            let left = (start as f64 / total).clamp(0.0, 1.0);
            let right = (start.saturating_add(len) as f64 / total).clamp(0.0, 1.0);
            (right > left).then_some(Segment {
                left: left as f32,
                width: (right - left) as f32,
                current,
            })
        })
        .collect()
}

/// One thing a group lists: a host root, or a disk with its volumes.
enum Entry<'a> {
    Host(&'a Source),
    Disk(&'a Disk),
}

impl Entry<'_> {
    fn group(&self) -> SourceGroup {
        match self {
            Self::Host(source) => source.group,
            Self::Disk(disk) => disk.group,
        }
    }
}

/// What a context menu of the sidebar was opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    /// A disk heading.
    Disk(DiskId),
    /// A source row.
    Source(SourceId),
    /// A pinned folder, by its place in the list.
    Pin(usize),
    /// The heading of the pinned section.
    PinHeader,
    /// The heading of any other section.
    Heading,
    /// A cloud or app place, by its place in the list.
    Cloud(usize),
    /// A folder row that is none of the above (a recent, an extra or a moved folder).
    Folder,
    /// The heading of a section.
    Section(Section),
}

/// A part of the sidebar that opens and closes: a disk's volumes, its other partitions, or a
/// volume's snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Fold {
    Disk(DiskId),
    Others(DiskId),
    Snapshots(SourceId),
    Section(Section),
}

/// A drag dropped on a volume's row: it goes into that volume's top folder.
pub struct SidebarDrop {
    /// What was dropped.
    pub payload: Payload,
    /// The folder it goes into.
    pub at: Location,
}

impl EventEmitter<SidebarDrop> for Sidebar {}

/// The sidebar: the sources, grouped.
pub struct Sidebar {
    sources: Entity<Sources>,
    navigation: Entity<Navigation>,
    /// Choosing a disk heading opens the disk view.
    view: Entity<ViewState>,
    search: Entity<crate::state::search::Search>,
    /// Disks the user opened or closed by hand. Any other disk is open when it holds the
    /// current source.
    open: HashMap<DiskId, bool>,
    /// Disks whose "other partitions" row the user has clicked.
    others_open: HashSet<DiskId>,
    /// The disks drawn so far, so one that appears later (a plug-in) fades in.
    seen_disks: HashSet<DiskId>,
    /// True after the first frame: disks seen before it do not fade.
    primed: bool,
    /// Disks fading in.
    arrivals: HashMap<DiskId, Entrance>,
    /// Volumes whose snapshots the user opened or closed by hand. Any other is open when one of
    /// its snapshots is current.
    snapshots_open: HashMap<SourceId, bool>,
    /// Folds opening or closing (`r1-redesign.md` 2.2).
    folds: HashMap<Fold, Disclosure>,
    /// The height of each fold's content as last laid out, which its opening grows to.
    fold_heights: Rc<RefCell<HashMap<Fold, Pixels>>>,
    /// The clock of the frame being drawn, so every fold reads the same time.
    frame_now: Instant,
    /// Holds the focus while a context menu opened here is open, so a chosen item reaches this
    /// view.
    focus: FocusHandle,
    /// The file list's focus, which gets the keyboard back after a click here.
    list_focus: Option<FocusHandle>,
    /// The context menu, while one is open.
    menu: MenuSlot,
    /// What the open menu is about.
    hit: Option<Hit>,
    /// Where the focus was before the menu took it here.
    previous: Option<FocusHandle>,
    /// Cloud and app places found at start and on each sync, with their icons once read.
    cloud: Vec<(CloudPlace, Option<Arc<RenderImage>>)>,
    /// Which look for cloud places is the latest; an older result is dropped.
    cloud_generation: u64,
    /// The places the customizer can add to "More places": known folders and Libraries, then
    /// WSL distros (found later, since listing them can wake WSL).
    extras_found: Vec<Extra>,
    wsl_found: Vec<Extra>,
    /// The host folder last counted in the history, so one visit counts once.
    last_visited: Option<PathBuf>,
    /// The size of each host drive, asked of the system once and off the UI thread (Y5 U1).
    host_sizes: HashMap<SourceId, SharedString>,
    host_sizes_asked: HashSet<SourceId>,
    /// The tab stops of the permission notice's Allow once and Always allow.
    allow_focus: [FocusHandle; 2],
    /// The sidebar is in edit mode (X2 L6).
    editing: bool,
    /// The press that may become a hold (X4 L3): where it began, and which press it is, so a
    /// timer of an earlier press does nothing.
    hold: Option<Point<Pixels>>,
    hold_id: u64,
    /// Edit mode opening or closing, while it does.
    edit_motion: Option<Disclosure>,
    /// Where the draggable rows and sections were as last laid out: top and height in the
    /// window, by list and index.
    measured: Rc<RefCell<reflow::Measured>>,
    /// The drag in progress that moves the others out of the way (X3 L3).
    reflow: Option<Reflow>,
    /// A row that can change section is being dragged (Y5 U4).
    row_dragging: bool,
    /// The row and the folder the open menu is about, for the items that move or pin it.
    hit_key: Option<String>,
    hit_path: Option<PathBuf>,
    /// The section being renamed and its field.
    renaming: Option<(Section, RenameEdit)>,
    rename_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Sidebar {
    /// Lists `sources` and opens the one the user picks through `navigation`.
    pub fn new(
        sources: Entity<Sources>,
        navigation: Entity<Navigation>,
        view: Entity<ViewState>,
        search: Entity<crate::state::search::Search>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = vec![
            cx.observe_global::<crate::state::labels::LabelRevision>(|_, cx| cx.notify()),
            cx.observe(&sources, |_, _, cx| cx.notify()),
            cx.observe(&view, |_, _, cx| cx.notify()),
            cx.observe_global::<Settings>(|_, cx| cx.notify()),
            cx.observe_global::<SyncRequests>(|this, cx| this.look_for_cloud(cx)),
            cx.observe_global::<DeviceAccess>(|_, cx| cx.notify()),
            cx.observe_in(&navigation, window, |this, _, window, cx| {
                // A menu belongs to the place it was opened in.
                this.menu.dismiss(window, cx);
                this.count_visit(cx);
                cx.notify();
            }),
        ];
        if let Some(hop) = Hop::shared(cx) {
            subscriptions.push(cx.observe(&hop, |_, _, cx| cx.notify()));
        }
        pins::first_run(cx);
        pins::migrate(cx);
        let mut this = Self {
            cloud: Vec::new(),
            cloud_generation: 0,
            extras_found: Vec::new(),
            wsl_found: Vec::new(),
            last_visited: None,
            host_sizes: HashMap::new(),
            host_sizes_asked: HashSet::new(),
            focus: cx.focus_handle(),
            list_focus: None,
            menu: MenuSlot::default(),
            hit: None,
            previous: None,
            allow_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            editing: false,
            hold: None,
            hold_id: 0,
            edit_motion: None,
            sources,
            navigation,
            view,
            search,
            open: HashMap::new(),
            others_open: HashSet::new(),
            seen_disks: HashSet::new(),
            primed: false,
            arrivals: HashMap::new(),
            snapshots_open: HashMap::new(),
            folds: HashMap::new(),
            fold_heights: Rc::new(RefCell::new(HashMap::new())),
            measured: Rc::new(RefCell::new(reflow::Measured::new())),
            reflow: None,
            row_dragging: false,
            hit_key: None,
            hit_path: None,
            renaming: None,
            rename_focus: cx.focus_handle(),
            frame_now: Instant::now(),
            _subscriptions: subscriptions,
        };
        this.look_for_cloud(cx);
        this.look_for_extras(cx);
        this
    }

    /// Counts the host folder now shown as a visit, once per arrival (the history behind
    /// "Frequent folders").
    fn count_visit(&mut self, cx: &mut Context<Self>) {
        let path = self
            .navigation
            .read(cx)
            .current()
            .and_then(|location| self.sources.read(cx).host_path_of(location));
        if path != self.last_visited {
            if let Some(path) = &path {
                extras::note_folder(cx, path);
            }
            self.last_visited = path;
        }
    }

    /// Finds the places the customizer offers, off the UI thread: known folders and Libraries
    /// first, WSL distros after (listing them can start WSL, so the first paint never waits).
    fn look_for_extras(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async { extras::discover() })
                .await;
            this.update(cx, |this, cx| {
                this.extras_found = found;
                cx.notify();
            })
            .ok();
            let wsl = cx
                .background_executor()
                .spawn(async { extras::wsl_distros() })
                .await;
            this.update(cx, |this, cx| {
                this.wsl_found = wsl;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks the system for the size of every host drive not asked about yet, off the UI thread
    /// (a drive that cannot say, or a network share that hangs, never holds the sidebar).
    fn ask_host_sizes(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<_> = self
            .sources
            .read(cx)
            .items()
            .iter()
            .filter(|source| matches!(source.kind, SourceKind::Host) && source.system.is_none())
            .filter(|source| !self.host_sizes_asked.contains(&source.id))
            .map(|source| (source.id, source.fs.clone()))
            .collect();
        for (id, fs) in wanted {
            self.host_sizes_asked.insert(id);
            cx.spawn(async move |this, cx| {
                let total = cx
                    .background_executor()
                    .spawn(async move { fs.info().total_bytes })
                    .await;
                if let Some(total) = total.filter(|total| *total > 0) {
                    this.update(cx, |this, cx| {
                        this.host_sizes
                            .insert(id, SharedString::from(format::size(total)));
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// Looks for cloud and app places off the UI thread, then reads their icons.
    fn look_for_cloud(&mut self, cx: &mut Context<Self>) {
        let Some(home) = pins::home() else { return };
        self.cloud_generation += 1;
        let generation = self.cloud_generation;
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    pins::detect_cloud_places(&home)
                        .into_iter()
                        .map(|place| {
                            let icon = place
                                .icon
                                .as_deref()
                                .and_then(|resource| shell::icon(resource, 16))
                                .and_then(render_image);
                            (place, icon)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                let same = this.cloud.len() == found.len()
                    && this.cloud.iter().zip(&found).all(|(a, b)| a.0 == b.0);
                if this.cloud_generation == generation && !same {
                    this.cloud = found;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- context menus ----

    /// The menu target for `hit`.
    fn target_of(&self, hit: Hit, cx: &Context<Self>) -> Option<MenuTarget> {
        let sources = self.sources.read(cx);
        let disk_facts = |disk: &Disk| DiskFacts {
            image: disk.group == SourceGroup::DiskImages,
            can_show: disk.first_source().is_some(),
            can_ask_permission: DeviceAccess::offer(cx).allow_once
                && disk
                    .whole
                    .and_then(|id| sources.source(id))
                    .is_some_and(|source| source.availability == Availability::NeedsElevation),
            can_eject: disk.can_eject(),
            can_close_tray: disk.can_close_tray(),
            // A blank disc has no volume row: its whole-disk row offers Enable writing.
            write: disk
                .whole
                .filter(|_| disk.optical)
                .and_then(|id| sources.write_offer(id, cx)),
        };
        match hit {
            Hit::Pin(index) => {
                let count = Settings::get(cx).list_of("pinned").len();
                (index < count).then_some(MenuTarget::SidebarPin {
                    first: index == 0,
                    last: index + 1 == count,
                })
            }
            Hit::PinHeader => Some(MenuTarget::SidebarPins),
            Hit::Heading | Hit::Folder | Hit::Section(_) => Some(MenuTarget::SidebarHeading),
            Hit::Cloud(index) => (index < self.cloud.len()).then_some(MenuTarget::SidebarCloud),
            Hit::Disk(id) => Some(MenuTarget::SidebarDisk(disk_facts(sources.disk(id)?))),
            Hit::Source(id) => {
                let source = sources.source(id)?;
                match source.kind {
                    SourceKind::Host => Some(MenuTarget::SidebarPlace),
                    // The sidebar never lists an archive.
                    SourceKind::Archive { .. } => None,
                    SourceKind::Volume { .. } | SourceKind::Portable { .. } => {
                        Some(MenuTarget::SidebarVolume(VolumeFacts {
                            image: source.group == SourceGroup::DiskImages,
                            browsable: source.availability.is_browsable(),
                            write: sources.write_offer(id, cx),
                            lock: if sources.is_locked(id) {
                                Some(LockOffer::Unlock)
                            } else if sources.can_lock(id) {
                                Some(LockOffer::Lock)
                            } else if sources.can_open_as_veracrypt_system(id) {
                                Some(LockOffer::OpenAsVeraCryptOrSystem)
                            } else if sources.can_open_as_veracrypt(id) {
                                Some(LockOffer::OpenAsVeraCrypt)
                            } else {
                                None
                            },
                            realtime: sources.realtime_offer(id),
                        }))
                    }
                    SourceKind::WholeDisk { disk } => {
                        Some(MenuTarget::SidebarDisk(disk_facts(sources.disk(disk)?)))
                    }
                }
            }
        }
    }

    /// Opens the menu of `hit` at `at`. The sidebar takes the focus for as long as it is open.
    fn open_menu_for(
        &mut self,
        hit: Hit,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(target) = self.target_of(hit, cx) else {
            return;
        };
        let state = MenuState {
            built: BUILT,
            can_paste: false,
            sort: SortSpec::default(),
            can_paste_files: false,
            show_hidden: false,
            show_system: false,
            show_sidebar_hidden: false,
            mode: None,
            show_system_volumes: false,
            columns_unavailable: false,
        };
        let mut items = build(&target, &state);
        if matches!(hit, Hit::Folder) && self.hit_path.is_some() {
            let open = MenuItem::action("Open", context::Open).icon(crate::theme::Icon::Open);
            items.splice(0..0, [open, MenuItem::Separator]);
        }
        let extra = self.extra_menu_items(hit, cx);
        if !extra.is_empty() {
            // A heading's own items come first; a row's come before "Customize sidebar", after
            // what the row does itself.
            let at = match hit {
                Hit::Section(_) | Hit::PinHeader => 0,
                _ => items
                    .iter()
                    .rposition(|item| matches!(item, MenuItem::Separator))
                    .map_or(0, |at| at + 1),
            };
            let mut added = extra;
            added.push(MenuItem::Separator);
            items.splice(at..at, added);
        }
        if items.is_empty() {
            return;
        }
        self.hit = Some(hit);
        if !self.focus.is_focused(window) {
            self.previous = window.focused(cx);
        }
        window.focus(&self.focus);
        let focus = self.focus.clone();
        self.menu.show(
            items,
            at,
            Some(focus),
            window,
            cx,
            |this, reason, window, cx| {
                this.menu.clear();
                // Back to where the focus was, unless the menu closed because it moved elsewhere.
                let moved = matches!(
                    reason,
                    CloseReason::FocusLost
                        | CloseReason::Blur
                        | CloseReason::TabNext
                        | CloseReason::TabPrev
                );
                if let Some(previous) = this.previous.take()
                    && !moved
                {
                    window.focus(&previous);
                }
                cx.notify();
            },
        );
    }

    /// The Menu key and Shift+F10: the menu of the place being browsed.
    fn open_menu(&mut self, _: &menu_keys::Open, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self
            .navigation
            .read(cx)
            .current()
            .map(|location| location.source())
        else {
            return;
        };
        let at = window.mouse_position();
        self.open_menu_for(Hit::Source(id), at, window, cx);
    }

    /// The disk the open menu is about.
    fn menu_disk(&self, cx: &Context<Self>) -> Option<DiskId> {
        let sources = self.sources.read(cx);
        match self.hit? {
            Hit::Pin(_) | Hit::Cloud(_) | Hit::PinHeader | Hit::Heading => None,
            Hit::Folder | Hit::Section(_) => None,
            Hit::Disk(id) => Some(id),
            Hit::Source(id) => match sources.source(id)?.kind {
                SourceKind::Volume { disk, .. }
                | SourceKind::WholeDisk { disk }
                | SourceKind::Portable { disk, .. } => Some(disk),
                SourceKind::Host | SourceKind::Archive { .. } => None,
            },
        }
    }

    /// The source the open menu opens.
    fn menu_source(&self, cx: &Context<Self>) -> Option<Source> {
        let sources = self.sources.read(cx);
        match self.hit? {
            Hit::Pin(_) | Hit::Cloud(_) | Hit::PinHeader | Hit::Heading => None,
            Hit::Folder | Hit::Section(_) => None,
            Hit::Disk(id) => sources.source(sources.disk(id)?.first_source()?),
            Hit::Source(id) => sources.source(id),
        }
        .cloned()
    }

    /// The path of the pinned folder or cloud place the open menu is about.
    fn menu_place_path(&self, cx: &Context<Self>) -> Option<PathBuf> {
        match self.hit? {
            Hit::Pin(index) => match Settings::get(cx).list_of("pinned").get(index)?.as_str() {
                pins::HOME_MARK => pins::home(),
                pins::BIN_MARK => None,
                path => Some(PathBuf::from(path)),
            },
            Hit::Cloud(index) => self.cloud.get(index).map(|(place, _)| place.path.clone()),
            Hit::Folder => self.hit_path.clone(),
            Hit::Disk(_) | Hit::Source(_) | Hit::PinHeader | Hit::Heading | Hit::Section(_) => None,
        }
    }

    fn open_hit(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(Hit::Pin(index)) = self.hit
            && Settings::get(cx)
                .list_of("pinned")
                .get(index)
                .map(String::as_str)
                == Some(pins::BIN_MARK)
        {
            self.view.update(cx, |view, cx| view.show_recycle(cx));
            return true;
        }
        if let Some(path) = self.menu_place_path(cx) {
            self.view.update(cx, |view, cx| view.leave_recycle(cx));
            goto::go_to_host(&self.sources, &self.navigation, path, cx);
            return true;
        }
        let Some(source) = self.menu_source(cx) else {
            return false;
        };
        self.view.update(cx, |view, cx| view.leave_recycle(cx));
        let to = Location::root(&source);
        self.navigation
            .update(cx, |navigation, cx| navigation.navigate(to, cx));
        true
    }

    // ---- customize (X2 L6) ----

    /// Puts the sidebar into edit mode, or leaves it.
    fn set_editing(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.editing == on {
            return;
        }
        self.editing = on;
        self.edit_motion = Some(Disclosure::new(on, Instant::now(), motion::reduced(cx)));
        cx.notify();
    }

    /// A press on the sidebar starts the hold clock; held for `HOLD` without moving, it opens
    /// the customizer (X4 L3). A release, a move past `HOLD_SLOP` or a drag cancels it.
    fn begin_hold(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.editing {
            return;
        }
        self.hold = Some(at);
        self.hold_id += 1;
        let id = self.hold_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD).await;
            this.update(cx, |this, cx| {
                if this.hold.take().is_some() && this.hold_id == id {
                    this.set_editing(true, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn move_hold(&mut self, to: Point<Pixels>) {
        if let Some(from) = self.hold {
            let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
            if dx.hypot(dy) > HOLD_SLOP {
                self.hold = None;
            }
        }
    }

    fn context_customize(
        &mut self,
        _: &context::CustomizeSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_editing(true, cx);
    }

    /// Hides or shows one entry of the hidden list and saves the list.
    fn set_entry_hidden(&mut self, key: String, hide: bool, cx: &mut Context<Self>) {
        let label = if hide {
            "Hide in sidebar"
        } else {
            "Show in sidebar"
        };
        history::sidebar(cx, label, |cx| {
            // An extra is opt-in: the list holds what is shown, so hiding removes it.
            if let Some(id) = key.strip_prefix("x:") {
                let mut shown = layout::parse_hidden(Settings::get(cx).text_of(extras::EXTRAS_KEY));
                if layout::set_hidden(&mut shown, id.to_owned(), !hide) {
                    Settings::set(
                        cx,
                        extras::EXTRAS_KEY,
                        SettingValue::Text(layout::serialize_hidden(&shown)),
                    );
                }
                return;
            }
            let mut hidden = layout::parse_hidden(Settings::get(cx).text_of(HIDDEN_KEY));
            if layout::set_hidden(&mut hidden, key, hide) {
                Settings::set(
                    cx,
                    HIDDEN_KEY,
                    SettingValue::Text(layout::serialize_hidden(&hidden)),
                );
            }
        });
    }

    /// Puts `from` before the section at `slot` of the saved order and saves it.
    fn reorder_to_slot(&mut self, from: Section, slot: usize, cx: &mut Context<Self>) {
        history::sidebar(cx, "Move section", |cx| {
            let users = Arrangement::read(cx).users;
            let mut order = layout::parse_order(Settings::get(cx).text_of(SECTIONS_KEY), &users);
            let Some(position) = order.iter().position(|s| *s == from) else {
                return;
            };
            if layout::move_section(&mut order, position, slot) {
                Settings::set(
                    cx,
                    SECTIONS_KEY,
                    SettingValue::Text(layout::serialize_order(&order)),
                );
            }
        });
    }

    /// The order and the hidden list back to what a new install has (the pins have their own
    /// "Restore default pins").
    fn restore_layout(&mut self, cx: &mut Context<Self>) {
        history::sidebar(cx, "Reset sidebar layout", |cx| {
            Settings::reset(cx, SECTIONS_KEY);
            Settings::reset(cx, HIDDEN_KEY);
            Settings::reset(cx, extras::EXTRAS_KEY);
            Settings::reset(cx, layout::USER_KEY);
            Settings::reset(cx, layout::TITLES_KEY);
            Settings::reset(cx, layout::COLLAPSED_KEY);
            Settings::reset(cx, layout::MOVED_KEY);
        });
    }

    /// A drag of an item of `kind` starts: the layout before it is kept and the gap opens.
    fn begin_reflow(&mut self, kind: reflow::Kind, from: usize, cx: &mut Context<Self>) {
        let items = self
            .measured
            .borrow()
            .iter()
            .filter(|((k, _), _)| *k == kind)
            .map(|((_, index), (top, height))| reflow::Item {
                index: *index,
                top: *top,
                height: *height,
            })
            .collect();
        self.reflow = Reflow::begin(kind, from, items, Instant::now(), motion::reduced(cx));
        cx.notify();
    }

    /// The pointer of a drag of `kind` is at `y`.
    fn point_reflow(&mut self, kind: reflow::Kind, y: f32, cx: &mut Context<Self>) {
        if let Some(reflow) = self.reflow.as_mut()
            && reflow.kind == kind
            && reflow.point(y, Instant::now())
        {
            cx.notify();
        }
    }

    /// Reports where an element is, for [`Self::begin_reflow`].
    fn measure(&self, kind: reflow::Kind, index: usize) -> gpui::Canvas<()> {
        let measured = Rc::clone(&self.measured);
        canvas(
            move |bounds, _, _| {
                measured.borrow_mut().insert(
                    (kind, index),
                    (bounds.origin.y.into(), bounds.size.height.into()),
                );
            },
            |_, (), _, _| {},
        )
    }

    /// The eye of an entry: its look says whether the entry is hidden; a press flips that.
    fn eye(
        &self,
        id: (&'static str, usize),
        hidden: bool,
        key: String,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (hover, ink) = (colors.sidebar_hover, colors.ink);
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(radius::row())
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tab_stop(true)
            .focus(move |style| crate::theme::keyboard_only(style, |style| style.border_color(ink)))
            .tooltip(move |_, cx| {
                tooltip(
                    if hidden {
                        "Show in the sidebar"
                    } else {
                        "Hide from the sidebar"
                    }
                    .into(),
                    cx,
                )
            })
            .child(
                svg()
                    .path(
                        if hidden {
                            crate::theme::Icon::EyeOff
                        } else {
                            crate::theme::Icon::Eye
                        }
                        .path(),
                    )
                    .size(metrics::ICON_SMALL)
                    .text_color(if hidden { colors.ink3 } else { colors.ink2 }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_entry_hidden(key.clone(), !hidden, cx);
            }))
    }

    /// A row or block the user can hide. `None` when it is hidden and stays out of sight. While
    /// editing it carries an eye; hidden but revealed, it is dim. The change of look fades.
    fn hideable(
        &self,
        key: String,
        element: AnyElement,
        lay: &Layout,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let hidden = lay.hidden.contains(&key);
        if hidden && !lay.editing && !lay.show_hidden {
            return None;
        }
        if !hidden && !lay.editing {
            return Some(element);
        }
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        let id = customize_id(&key);
        let body = div()
            .when(lay.editing, |body| body.pr(px(24.)))
            .child(element)
            .with_animation(
                ("sidebar-dim", id * 2 + usize::from(hidden)),
                timing.animation(),
                move |body, delta| {
                    body.opacity(if hidden {
                        1.0 - 0.55 * delta
                    } else {
                        0.45 + 0.55 * delta
                    })
                },
            );
        let frame = div().relative().flex_none().child(body);
        Some(if lay.editing {
            frame
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(space::S4)
                        .flex()
                        .items_center()
                        .child(self.eye(("sidebar-eye", id), hidden, key, colors, cx)),
                )
                .into_any_element()
        } else {
            frame.into_any_element()
        })
    }

    /// The default pins the user removed (Home, the Recycle Bin, the known folders), dim, each
    /// with a plus that puts it back (X4 L3). Only while the sidebar is being customized.
    fn removed_pin_rows(
        &self,
        pinned: &[String],
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let missing = pins::missing_defaults(pinned, &pins::default_list());
        missing
            .into_iter()
            .filter(|item| item != pins::BIN_MARK || crate::state::recycle::SUPPORTED)
            .enumerate()
            .map(|(n, item)| {
                let glyph = match item.as_str() {
                    pins::HOME_MARK => crate::theme::Icon::Home,
                    pins::BIN_MARK => crate::theme::Icon::RecycleBin,
                    other => pins::pin_icon(other),
                };
                let name = pins::display_name(&item);
                let (hover, ink) = (colors.sidebar_hover, colors.ink);
                let add = div()
                    .id(("sidebar-restore-pin", n))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(radius::row())
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .tab_stop(true)
                    .focus(move |style| {
                        crate::theme::keyboard_only(style, |style| style.border_color(ink))
                    })
                    .tooltip(|_, cx| tooltip("Put back in the sidebar".into(), cx))
                    .child(
                        svg()
                            .path(crate::theme::Icon::Plus.path())
                            .size(metrics::ICON_SMALL)
                            .text_color(colors.ink2),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| pins::restore_pin(cx, &item)));
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .pr(space::S4)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .opacity(0.55)
                            .child(self.group_label(&name, glyph, colors)),
                    )
                    .child(add)
                    .into_any_element()
            })
            .collect()
    }

    /// A section in its place. In edit mode it carries its eye and a grip to drag it by, and
    /// takes another section dropped on it.
    fn section_frame(
        &self,
        section: Section,
        element: AnyElement,
        hidden: bool,
        colors: &Colors,
        lay: &Layout,
        cx: &Context<Self>,
    ) -> AnyElement {
        let index = lay.order.iter().position(|s| *s == section).unwrap_or(0);
        let measure = |frame: Stateful<Div>| {
            frame.child(
                self.measure(reflow::Kind::Section, index)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
        };
        if !lay.editing && !hidden {
            return measure(
                div()
                    .id(("sidebar-section", section.index()))
                    .relative()
                    .flex_none()
                    .child(element),
            )
            .into_any_element();
        }
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        let body = div().child(element).with_animation(
            (
                "sidebar-section-dim",
                section.index() * 2 + usize::from(hidden),
            ),
            timing.animation(),
            move |body, delta| {
                body.opacity(if hidden {
                    1.0 - 0.55 * delta
                } else {
                    0.45 + 0.55 * delta
                })
            },
        );
        let frame = measure(
            div()
                .id(("sidebar-section", section.index()))
                .relative()
                .flex_none()
                .child(body),
        );
        if !lay.editing {
            return frame.into_any_element();
        }
        let grip_ink = colors.ink3;
        let grip = div()
            .id(("sidebar-grip", section.index()))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .cursor(gpui::CursorStyle::OpenHand)
            .tooltip(|_, cx| tooltip("Drag to move this section".into(), cx))
            .on_drag(DragSection(section), {
                let sidebar = cx.entity();
                let title = Arrangement::read(cx).title(section);
                let index = lay.order.iter().position(|s| *s == section).unwrap_or(0);
                move |_, _, _, cx| {
                    sidebar.update(cx, |this, cx| {
                        this.begin_reflow(reflow::Kind::Section, index, cx);
                    });
                    cx.new(|_| customize::ItemGhost {
                        icon: None,
                        name: title.clone(),
                    })
                }
            })
            .child(
                svg()
                    .path(crate::theme::Icon::Grip.path())
                    .size(metrics::ICON_SMALL)
                    .text_color(grip_ink),
            );
        frame
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right(space::S4)
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(self.eye(
                        ("sidebar-eye-section", section.index()),
                        hidden,
                        section.hidden_key(),
                        colors,
                        cx,
                    ))
                    .child(grip),
            )
            .into_any_element()
    }

    /// The strip at the top of the sidebar in edit mode.
    fn edit_header(&self, colors: &Colors, cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(space::S4)
            .h(EDIT_HEADER)
            .px(space::S8)
            .border_b_1()
            .border_color(colors.line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(text::SMALL_BOLD.weight)
                    .text_size(text::BODY.size)
                    .text_color(colors.ink)
                    .child("Customize"),
            )
            .child(
                customize::chip("sidebar-restore", "Restore", false, colors)
                    .tooltip(|_, cx| {
                        tooltip("Restore the default order and show everything".into(), cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.restore_layout(cx))),
            )
            .child(
                customize::chip("sidebar-done", "Done", false, colors)
                    .bg(colors.field)
                    .on_click(cx.listener(|this, _, _, cx| this.set_editing(false, cx))),
            )
            .into_any_element()
    }

    fn context_unpin(&mut self, _: &context::Unpin, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Hit::Pin(index)) = self.hit {
            pins::edit(cx, index, None);
        }
    }

    fn context_restore_pins(
        &mut self,
        _: &context::RestorePins,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        pins::restore(cx);
    }

    fn context_pin_up(&mut self, _: &context::MovePinUp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Hit::Pin(index)) = self.hit {
            pins::edit(cx, index, Some(index.saturating_sub(1)));
        }
    }

    fn context_pin_down(
        &mut self,
        _: &context::MovePinDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Pin(index)) = self.hit {
            pins::edit(cx, index, Some(index + 1));
        }
    }

    fn context_open(&mut self, _: &context::Open, _: &mut Window, cx: &mut Context<Self>) {
        self.open_hit(cx);
    }

    /// "Search this volume": opens it, then starts a search as Ctrl+F does.
    fn context_search(
        &mut self,
        _: &context::SearchVolume,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_hit(cx) {
            window.dispatch_action(Box::new(Search), cx);
        }
    }

    /// "Properties": a disk, or a volume (a place on this computer included). A whole-disk row
    /// stands for its disk.
    fn context_properties(
        &mut self,
        _: &context::Properties,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hit) = self.hit else {
            return;
        };
        let target = match hit {
            Hit::Pin(_) | Hit::Cloud(_) | Hit::PinHeader | Hit::Heading => return,
            Hit::Folder | Hit::Section(_) => return,
            Hit::Disk(disk) => PropertiesTarget::Disk { disk },
            Hit::Source(source) => {
                match self.sources.read(cx).source(source).map(|s| s.kind.clone()) {
                    Some(SourceKind::WholeDisk { disk }) => PropertiesTarget::Disk { disk },
                    Some(
                        SourceKind::Host
                        | SourceKind::Archive { .. }
                        | SourceKind::Volume { .. }
                        | SourceKind::Portable { .. },
                    ) => PropertiesTarget::Volume { source },
                    None => return,
                }
            }
        };
        PropertiesWindows::open_here(target, Request::default(), cx);
    }

    /// "Enable writing…": looks at the volume first (reads only), asks, and only after the
    /// button opens anything for writing.
    fn context_enable_writing(
        &mut self,
        _: &context::EnableWriting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Hit::Source(id)) = self.hit else {
            return;
        };
        let (label, look) = {
            let sources = self.sources.read(cx);
            if sources.write_offer(id, cx) != Some(WriteOffer::Enable) {
                return;
            }
            let (Some(label), Some(look)) =
                (sources.write_label(id), sources.preflight_write(id, cx))
            else {
                return;
            };
            (label, look)
        };
        cx.spawn_in(window, async move |this, cx| {
            let found = look.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(why) = found.refused {
                    this.sources.update(cx, |_, cx| {
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: {why}."
                            ),
                            failed: true,
                        });
                    });
                    return;
                }
                let (question, detail) = confirm_text_for(&label, &found);
                // Cancel comes first: it is the default button and Escape.
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    &question,
                    Some(&detail),
                    &[
                        gpui::PromptButton::cancel("Cancel"),
                        gpui::PromptButton::new("Enable writing"),
                    ],
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    if answer.await == Ok(1) {
                        this.update(cx, |this, cx| {
                            this.sources
                                .update(cx, |sources, cx| sources.enable_writing(id, cx));
                        })
                        .ok();
                    }
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    /// "Unlock…": asks the password of the locked volume.
    fn context_unlock_volume(
        &mut self,
        _: &context::UnlockVolume,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Source(id)) = self.hit {
            self.sources
                .update(cx, |sources, cx| sources.ask_unlock(id, cx));
        }
    }

    /// "Realtime device": the volume's realtime files are read from the picked volume.
    fn context_use_realtime_device(
        &mut self,
        action: &UseRealtimeDevice,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Source(id)) = self.hit {
            self.sources.update(cx, |sources, cx| {
                sources.use_realtime_device(id, action.device, cx);
            });
        }
    }

    /// "Open as VeraCrypt volume…": the row becomes a locked VeraCrypt volume and asks its password.
    fn context_open_as_veracrypt(
        &mut self,
        _: &context::OpenAsVeraCrypt,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Source(id)) = self.hit {
            self.sources
                .update(cx, |sources, cx| sources.open_as_veracrypt(id, cx));
        }
    }

    /// "Open as VeraCrypt system volume…": the whole drive is what unlocks (its header is in the boot track).
    fn context_open_as_veracrypt_system(
        &mut self,
        _: &context::OpenAsVeraCryptSystem,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Source(id)) = self.hit {
            self.sources
                .update(cx, |sources, cx| sources.open_as_veracrypt_system(id, cx));
        }
    }

    /// "Lock": the volume leaves its windows, its key is let go and its row asks for the password.
    fn context_lock_volume(
        &mut self,
        _: &context::LockVolume,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Source(id)) = self.hit {
            self.sources
                .update(cx, |sources, cx| sources.lock_volume(id, cx));
        }
    }

    /// "Turn writing off": closes the writer and mounts the volume read-only again.
    fn context_turn_writing_off(
        &mut self,
        _: &context::TurnWritingOff,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Hit::Source(id)) = self.hit {
            self.sources
                .update(cx, |sources, cx| sources.disable_writing(id, cx));
        }
    }

    fn context_allow(
        &mut self,
        _: &context::AllowReadingDisks,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        DeviceAccess::allow_once(cx);
    }

    fn context_eject(
        &mut self,
        _: &context::EjectDisk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.menu_disk(cx) {
            self.ask_eject(id, window, cx);
        }
    }

    fn context_close_tray(
        &mut self,
        _: &context::CloseTray,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.menu_disk(cx) {
            self.sources
                .update(cx, |sources, cx| sources.close_tray(id, cx));
        }
    }

    /// The Eject command: the disk being browsed, when it can be ejected.
    pub fn eject_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let disk = {
            let sources = self.sources.read(cx);
            self.navigation
                .read(cx)
                .current()
                .and_then(|location| sources.source(location.source()))
                .and_then(|source| match source.kind {
                    SourceKind::Volume { disk, .. }
                    | SourceKind::WholeDisk { disk }
                    | SourceKind::Portable { disk, .. } => Some(disk),
                    SourceKind::Host | SourceKind::Archive { .. } => None,
                })
        };
        if let Some(id) = disk {
            self.ask_eject(id, window, cx);
        }
    }

    /// Asks once, then ejects. An optical drive with no disc has nothing to lose: its tray just
    /// opens.
    fn ask_eject(&mut self, id: DiskId, window: &mut Window, cx: &mut Context<Self>) {
        let (label, ask) = {
            let sources = self.sources.read(cx);
            let Some(disk) = sources.disk(id).filter(|disk| disk.can_eject()) else {
                return;
            };
            (
                sources.disk_label(disk),
                !(disk.optical && !disk.media_present),
            )
        };
        if !ask {
            self.sources
                .update(cx, |sources, cx| sources.eject_disk(id, cx));
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("Eject {label}?"),
            Some("Disk Atlas closes anything it has open on this disk first."),
            &["Eject", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| {
                    this.sources
                        .update(cx, |sources, cx| sources.eject_disk(id, cx));
                })
                .ok();
            }
        })
        .detach();
    }

    /// The small eject button at the right of a disk's row: faint until the row is hovered or
    /// holds the place being browsed. `None` for a disk that cannot be ejected.
    fn eject_button(
        &self,
        disk: &Disk,
        index: usize,
        group: SharedString,
        shown: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !disk.can_eject() {
            return None;
        }
        let id = disk.id;
        let field = colors.field;
        Some(
            div()
                .id(("sidebar-eject", index))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .p(space::S4)
                .rounded(radius::row())
                .cursor_pointer()
                .opacity(if shown { 1.0 } else { 0.0 })
                .group_hover(group, |style| style.opacity(1.0))
                .hover(move |style| style.bg(field))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.ask_eject(id, window, cx);
                }))
                .tooltip(|_, cx| tooltip(SharedString::new_static("Eject"), cx))
                .child(
                    gpui::svg()
                        .path(crate::theme::Icon::Eject.path())
                        .size(metrics::MENU_CHECK_WIDTH)
                        .text_color(colors.ink2),
                )
                .into_any_element(),
        )
    }

    fn context_copy_device_path(
        &mut self,
        _: &context::CopyDevicePath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self
            .menu_disk(cx)
            .and_then(|id| self.sources.read(cx).disk(id).map(|disk| disk.path.clone()));
        if let Some(path) = path {
            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        }
    }

    /// The file list's focus handle, once there is a list.
    pub fn set_list_focus(&mut self, list: FocusHandle) {
        self.list_focus = Some(list);
    }

    /// A click on a row leaves the keyboard with the file list, so Ctrl+V and the other file
    /// keys work right after it. Not while a menu or edit mode needs the sidebar's keys, and
    /// not when another view is where the list would be: focus on a list that is not drawn
    /// reaches no key binding at all.
    fn return_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view.read(cx);
        let list_shown =
            !view.recycle() && view.disk().is_none() && view.mode() != ViewMode::SpaceMap;
        if !list_shown
            || self.editing
            || self.menu.entity().is_some()
            || !self.focus.is_focused(window)
        {
            return;
        }
        if let Some(list) = &self.list_focus {
            window.focus(list);
        }
    }

    /// Rows and files dragged onto a volume's, disk's or phone's row go into its top folder.
    fn accept_on_source(
        &self,
        row: Stateful<Div>,
        source: &Source,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let disk_side = matches!(
            source.kind,
            SourceKind::Volume { .. } | SourceKind::WholeDisk { .. } | SourceKind::Portable { .. }
        );
        if !disk_side || source.availability != Availability::Browsable {
            return row;
        }
        let on = DropOn::of(source.id, self.sources.read(cx));
        let at = Location::root(source);
        let sidebar = cx.entity().downgrade();
        accept_onto(row, GlowKey::Source(source.id), on, move |payload, cx| {
            let at = at.clone();
            sidebar
                .update(cx, |_, cx| cx.emit(SidebarDrop { payload, at }))
                .ok();
        })
    }

    /// One selectable row: dot, label, and `detail` at the right (a filesystem name or a size).
    /// `indent` moves a volume in under its disk.
    #[allow(
        clippy::too_many_arguments,
        reason = "a row is built from exactly these parts"
    )]
    fn row(
        &self,
        index: usize,
        source: &Source,
        detail: Option<Detail>,
        indent: bool,
        is_current: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let target = source.clone();
        let id = source.id;
        let left = if indent {
            metrics::ROW_PADDING + space::S8
        } else {
            metrics::ROW_PADDING
        };
        // A disk that is one row (no volumes, or an empty drive) carries its own Eject.
        let group = SharedString::from(format!("sidebar-row-{index}"));
        let eject = match source.kind {
            SourceKind::WholeDisk { disk } if !indent => {
                self.sources.read(cx).disk(disk).and_then(|disk| {
                    self.eject_button(disk, index, group.clone(), is_current, colors, cx)
                })
            }
            _ => None,
        };
        // Keyed by the source, not the row's place: the element state under it (the "Writing
        // on" fade) survives a disk plugged in or out above the row.
        let row = div()
            .id(gpui::ElementId::Name(SharedString::from(format!(
                "sidebar-row-{id:?}"
            ))))
            .group(group)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(left)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            // Preboot, Recovery and VM are rarely what anyone wants: dimmed.
            .text_color(if is_quiet_role(source.role) {
                colors.ink3
            } else {
                colors.ink
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.view.update(cx, |view, cx| view.leave_recycle(cx));
                let to = Location::root(&target);
                this.navigation
                    .update(cx, |navigation, cx| navigation.navigate(to, cx));
                // An encrypted volume asks for its password at once.
                this.sources
                    .update(cx, |sources, cx| sources.ask_unlock(id, cx));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu_for(Hit::Source(id), event.position, window, cx);
                }),
            )
            .child(if indent {
                div()
                    .flex_none()
                    .size(metrics::DOT)
                    .rounded_full()
                    .bg(if is_current { colors.pin } else { colors.line })
                    .into_any_element()
            } else {
                // A drive of this computer or a disk that failed to open: its glyph.
                let sources = self.sources.read(cx);
                let glyph = match source.kind {
                    SourceKind::WholeDisk { disk } => sources
                        .disk(disk)
                        .map_or(crate::theme::Icon::DiskInternal, disk_glyph),
                    SourceKind::Host if source.label == "Home" => crate::theme::Icon::Home,
                    _ => crate::theme::Icon::DiskInternal,
                };
                gpui::svg()
                    .path(glyph.path())
                    .flex_none()
                    .size(metrics::MENU_CHECK_WIDTH)
                    .text_color(colors.ink2)
                    .into_any_element()
            })
            .child({
                let label =
                    name_frame(div()).when(is_current, |label| label.font_weight(FontWeight::BOLD));
                match role_note(&source.label, source.role) {
                    // "Macintosh HD System": the role after the name, quieter. The name is what
                    // gives way.
                    Some(role) => label.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(space::S4)
                            .child(crate::components::middle_text::end_label(
                                ("sidebar-label", index),
                                source.label.clone(),
                            ))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(colors.ink3)
                                    .font_weight(FontWeight::NORMAL)
                                    .child(role),
                            ),
                    ),
                    None => label.child(crate::components::middle_text::end_label(
                        ("sidebar-label", index),
                        source.label.clone(),
                    )),
                }
            })
            .children(
                self.sources
                    .read(cx)
                    .is_writing(id)
                    .then(|| writing_mark(index, id, colors, cx)),
            )
            .children(
                self.sources.read(cx).writing_starts(id).then(|| {
                    note_text(SharedString::new_static("Enabling writing\u{2026}"), colors)
                }),
            )
            // While writing is being enabled the note takes the detail's place: both do not
            // fit, and the note was cut to "Enabling w…".
            .children(
                detail
                    .filter(|_| !self.sources.read(cx).writing_starts(id))
                    .into_iter()
                    .flat_map(|detail| match detail {
                        Detail::Fact(text) => {
                            vec![
                                detail_text(("sidebar-detail", index), text, colors)
                                    .into_any_element(),
                            ]
                        }
                        Detail::Note(text) => vec![note_text(text, colors).into_any_element()],
                        Detail::Both { note, fact } => vec![
                            note_text(note, colors).into_any_element(),
                            detail_text(("sidebar-detail", index), fact, colors).into_any_element(),
                        ],
                    }),
            )
            .children(eject);
        let row = if is_current {
            row.bg(colors.sidebar_hover)
        } else {
            let (hover, pressed) = (colors.sidebar_hover, colors.field);
            row.hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
        };
        self.accept_on_source(row, source, cx)
    }

    /// One colour in use: its dot, its name and how many items carry it. Clicking searches for
    /// them (`label:<name>`), as Ctrl+F then the tag would.
    fn label_row(
        &self,
        colour: u8,
        count: usize,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        let name = crate::state::labels::name(colour);
        let dot = crate::theme::colors::label_colour(colour).unwrap_or(colors.ink3);
        div()
            .id(("sidebar-label", usize::from(colour)))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_color(colors.ink)
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.dispatch_action(Box::new(Search), cx);
                let Some(mut chip) = crate::state::search_tags::typed(
                    "label",
                    crate::state::labels::default_name(colour).unwrap_or(""),
                    chrono::Local::now(),
                ) else {
                    return;
                };
                chip.label = format!("Label: {}", crate::state::labels::name(colour));
                this.search.update(cx, |search, cx| {
                    let mut filters = search.filters().clone();
                    filters.add_chip(chip);
                    search.set_filters(filters, cx);
                });
            }))
            .child(
                div()
                    .flex_none()
                    .size(metrics::LABEL_DOT)
                    .rounded_full()
                    .bg(dot)
                    .border_1()
                    .border_color(colors.line),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(SharedString::from(count.to_string())),
            )
            .into_any_element()
    }

    /// The row that stands for a group of extras (Frequent folders, Recent files) while the
    /// sidebar is being customized: it has no place of its own to open.
    fn group_label(
        &self,
        name: &str,
        glyph: crate::theme::Icon,
        colors: &Colors,
    ) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING)
            .pr(space::S8)
            .gap(space::S8)
            .text_color(colors.ink)
            .child(
                gpui::svg()
                    .path(glyph.path())
                    .flex_none()
                    .size(metrics::MENU_CHECK_WIDTH)
                    .text_color(colors.ink2),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name.to_owned())),
            )
    }

    /// The rows of "More places": every place the user added, and while customizing every
    /// place that could be added, dim, each with an eye. Empty when nothing is shown.
    fn extras_rows(
        &self,
        buckets: &mut Buckets,
        arranged: &Arrangement,
        here: Option<&std::path::Path>,
        lay: &Layout,
        colors: &Colors,
        cx: &Context<Self>,
    ) {
        let settings = Settings::get(cx);
        let shown = layout::parse_hidden(settings.text_of(extras::EXTRAS_KEY));
        let pinned: Vec<String> = settings.list_of("pinned").to_vec();
        // Music and Videos are default pins; a place already pinned is not offered twice.
        let candidates: Vec<&Extra> = self
            .extras_found
            .iter()
            .chain(&self.wsl_found)
            .filter(|extra| {
                let path = extra.path.display().to_string();
                !pinned.iter().any(|pin| pins::same(pin, &path))
            })
            .collect();
        let hidden = candidates
            .iter()
            .map(|extra| extra.id.as_str())
            .chain([extras::FREQUENT, extras::RECENT])
            .filter(|id| !shown.contains(*id))
            .map(|id| layout::row_key('x', id))
            .collect();
        let extra_lay = Layout {
            order: Vec::new(),
            hidden,
            show_hidden: lay.show_hidden,
            editing: lay.editing,
        };
        for (index, extra) in candidates.iter().enumerate() {
            let current = here.is_some_and(|here| {
                pins::same(
                    &here.display().to_string(),
                    &extra.path.display().to_string(),
                )
            });
            let row = self
                .place_row(
                    ("sidebar-extra", index),
                    Hit::Heading,
                    &extra.name,
                    extra.path.clone(),
                    extra.icon,
                    None,
                    current,
                    false,
                    colors,
                    cx,
                )
                .into_any_element();
            let key = layout::row_key('x', &extra.id);
            if let Some(row) = self.hideable(key.clone(), row, &extra_lay, colors, cx) {
                self.place(
                    buckets,
                    arranged,
                    Section::Extras,
                    key,
                    extra.name.clone().into(),
                    Some(extra.path.clone()),
                    row,
                    cx,
                );
            }
        }
        for (id, title, glyph, list_key, base) in [
            (
                extras::FREQUENT,
                "Frequent folders",
                crate::theme::Icon::FolderPin,
                extras::FOLDERS_KEY,
                1000,
            ),
            (
                extras::RECENT,
                "Recent files",
                crate::theme::Icon::Documents,
                extras::FILES_KEY,
                2000,
            ),
        ] {
            if lay.editing {
                let toggle = self.group_label(title, glyph, colors).into_any_element();
                if let Some(row) =
                    self.hideable(layout::row_key('x', id), toggle, &extra_lay, colors, cx)
                {
                    buckets.add(Section::Extras, row);
                }
            }
            if !shown.contains(id) {
                continue;
            }
            let list = settings.list_of(list_key);
            let paths = if id == extras::FREQUENT {
                extras::frequent(list, extras::GROUP_ROWS)
            } else {
                extras::recent(list, extras::GROUP_ROWS)
            };
            for (n, path) in paths.into_iter().enumerate() {
                let path = PathBuf::from(path);
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                // A recent file opens the folder that holds it.
                let target = if id == extras::RECENT {
                    path.parent()
                        .map(std::path::Path::to_path_buf)
                        .unwrap_or_default()
                } else {
                    path.clone()
                };
                // While customizing, the rows sit under their toggle, indented.
                let row = self.place_row(
                    ("sidebar-extra-history", base + n),
                    Hit::Heading,
                    &name,
                    target,
                    glyph,
                    None,
                    false,
                    false,
                    colors,
                    cx,
                );
                buckets.add(
                    Section::Extras,
                    div()
                        .flex_none()
                        .when(lay.editing, |row| row.pl(space::S8))
                        .child(row)
                        .into_any_element(),
                );
            }
        }
    }

    /// A pinned folder or a cloud place: an icon, the name, and a click that opens the folder.
    /// `current` marks the folder shown.
    #[allow(
        clippy::too_many_arguments,
        reason = "a row is built from exactly these parts"
    )]
    fn place_row(
        &self,
        id: (&'static str, usize),
        hit: Hit,
        name: &str,
        path: PathBuf,
        glyph: crate::theme::Icon,
        image: Option<Arc<RenderImage>>,
        current: bool,
        bin: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        let drop_path = path.clone();
        let row = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_color(colors.ink)
            .on_click(cx.listener(move |this, _, _, cx| {
                if bin {
                    this.view.update(cx, |view, cx| view.show_recycle(cx));
                } else {
                    this.view.update(cx, |view, cx| view.leave_recycle(cx));
                    goto::go_to_host(&this.sources, &this.navigation, path.clone(), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu_for(hit, event.position, window, cx);
                }),
            )
            .child(match image {
                Some(image) => gpui::img(image)
                    .flex_none()
                    .size(metrics::MENU_CHECK_WIDTH)
                    .into_any_element(),
                None => gpui::svg()
                    .path(glyph.path())
                    .flex_none()
                    .size(metrics::MENU_CHECK_WIDTH)
                    .text_color(colors.ink2)
                    .into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(current, |label| label.font_weight(FontWeight::BOLD))
                    .child(SharedString::from(name.to_owned())),
            );
        let row = if current {
            row.bg(colors.sidebar_hover)
        } else {
            row.hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
        };
        // Files dropped on a place go into that folder; a pinned row also reorders by drag.
        let row = if bin {
            crate::state::dnd::accept_bin_drops(row)
        } else {
            accept_drops(row, drop_path)
        };
        match hit {
            Hit::Pin(index) => {
                let ghost_name = SharedString::from(name.to_owned());
                let sidebar = cx.entity();
                row.on_drag(DragPin(index), move |_, _, _, cx| {
                    sidebar.update(cx, |this, cx| {
                        this.row_dragging = true;
                        this.begin_reflow(reflow::Kind::Pin, index, cx);
                    });
                    cx.new(|_| DragGhost::plain(ghost_name.clone(), Glyph::Folder, 1))
                })
            }
            _ => row,
        }
    }

    /// A Trash or Desktop row under a volume: it opens that folder of the volume.
    fn trash_row(
        &self,
        index: usize,
        source: &Source,
        folder: &TrashFolder,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let to = Location::root(source).child(folder.node, folder.label.clone());
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        div()
            .id(("sidebar-trash-row", index))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING + space::S8 + space::S8)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_color(colors.ink2)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.view.update(cx, |view, cx| view.leave_recycle(cx));
                let to = to.clone();
                this.navigation
                    .update(cx, |navigation, cx| navigation.navigate(to, cx));
            }))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(folder.label.clone())),
            )
    }

    /// The rows of one disk: a heading with its bar, its listed volumes and, when there are any,
    /// its "other partitions". A disk that failed to open is one row. `next_index` numbers the
    /// rows for their element ids.
    fn disk_rows(
        &self,
        disk: &Disk,
        next_index: &mut usize,
        current: Option<SourceId>,
        sources: &Sources,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        if let Some(source) = disk.whole.and_then(|id| sources.source(id)) {
            *next_index += 1;
            let size = if source.availability == Availability::NoDisc {
                Some(SharedString::from("No disc"))
            } else {
                disk_size(disk)
            };
            let detail = match (sources.disk_twin_note(disk), size) {
                (Some(note), Some(fact)) => Some(Detail::Both {
                    note: note.into(),
                    fact,
                }),
                (Some(note), None) => Some(Detail::Note(note.into())),
                (None, fact) => fact.map(Detail::Fact),
            };
            let row = self.row(
                *next_index,
                source,
                detail,
                false,
                current == Some(source.id),
                colors,
                cx,
            );
            return vec![row.into_any_element()];
        }

        let volumes: Vec<&Source> = disk
            .volumes
            .iter()
            .filter_map(|&id| sources.source(id))
            .collect();
        // A snapshot being browsed counts as its volume for the heading and the fold.
        let live = current.map(|id| sources.live_volume(id));
        let holds_current = volumes.iter().any(|source| Some(source.id) == live);
        let is_open = self.open.get(&disk.id).copied().unwrap_or(holds_current);
        let disk_fold = self.fold_frame(Fold::Disk(disk.id));

        // Every partition has a row or sits behind "other partitions" (X8 §4).
        let empty = volumes.is_empty() && disk.unallocated == 0;

        *next_index += 1;
        let fold = (!empty).then_some(is_open);
        let heading = self
            .disk_heading(disk, sources, live, fold, *next_index, colors, cx)
            .into_any_element();
        // Closing, the volumes stay drawn until they have folded away.
        if empty || (!is_open && disk_fold.is_none()) {
            return vec![heading];
        }
        let mut rows = Vec::new();

        let mut others: Vec<(&Source, SharedString)> = Vec::new();
        for source in volumes {
            match placement(source.system, &source.availability) {
                Placement::Listed => {
                    *next_index += 1;
                    rows.push(
                        self.row(
                            *next_index,
                            source,
                            if source.availability == Availability::Locked {
                                Some(SharedString::from("Unlock\u{2026}"))
                            } else {
                                source.format.clone()
                            }
                            .map(Detail::Fact),
                            true,
                            current == Some(source.id),
                            colors,
                            cx,
                        )
                        .into_any_element(),
                    );
                    if BUILT.trash_rows {
                        for folder in sources.trash(source.id) {
                            *next_index += 1;
                            rows.push(
                                self.trash_row(*next_index, source, folder, colors, cx)
                                    .into_any_element(),
                            );
                        }
                    }
                    if let Some(snapshots) = sources.snapshots(source.id) {
                        rows.extend(self.snapshot_rows(
                            source.id, snapshots, next_index, current, sources, colors, cx,
                        ));
                    }
                }
                Placement::Other(reason) => others.push((source, reason)),
            }
        }
        if !others.is_empty() || disk.unallocated > 0 {
            let free = (disk.unallocated > 0).then(|| unallocated_title(disk.unallocated));
            // The set holds the rows the user has clicked: each flips the setting's default.
            let others_open = self.others_open.contains(&disk.id)
                != Settings::get(cx).bool_of("other_partitions_open");
            let others_fold = self.fold_frame(Fold::Others(disk.id));
            *next_index += 1;
            rows.push(
                self.others_row(
                    disk.id,
                    &others,
                    free.as_deref(),
                    others_open,
                    *next_index,
                    colors,
                    cx,
                )
                .into_any_element(),
            );
            if others_open || others_fold.is_some() {
                let mut items = Vec::new();
                for (source, reason) in others {
                    *next_index += 1;
                    items.push(
                        self.other_item(*next_index, source, reason, current, colors, cx)
                            .into_any_element(),
                    );
                }
                if let Some(free) = free {
                    items.push(unallocated_item(free.into(), colors).into_any_element());
                }
                rows.push(self.fold(Fold::Others(disk.id), items, others_fold));
            }
        }
        vec![heading, self.fold(Fold::Disk(disk.id), rows, disk_fold)]
    }

    /// Under a volume with snapshots: the quiet "N snapshots" row and, opened, one row per
    /// snapshot, newest first.
    #[expect(
        clippy::too_many_arguments,
        reason = "the rows are built from exactly these parts"
    )]
    fn snapshot_rows(
        &self,
        volume: SourceId,
        snapshots: &[SnapshotInfo],
        next_index: &mut usize,
        current: Option<SourceId>,
        sources: &Sources,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let holds_current = current.is_some_and(|id| {
            sources
                .source(id)
                .and_then(|source| source.snapshot)
                .is_some_and(|snapshot| snapshot.volume == volume)
        });
        let is_open = self
            .snapshots_open
            .get(&volume)
            .copied()
            .unwrap_or(holds_current);
        let fold = Fold::Snapshots(volume);
        let frame = self.fold_frame(fold);
        let hover = colors.sidebar_hover;
        *next_index += 1;
        let title = div()
            .id(("sidebar-snapshots", *next_index))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING + space::S8 + space::S16)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_size(text::SMALL.size)
            .text_color(colors.ink3)
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                let now = this.snapshots_open.get(&volume).copied().unwrap_or(is_open);
                this.snapshots_open.insert(volume, !now);
                this.start_fold(fold, !now, cx);
                cx.notify();
            }))
            .child(chevron(is_open, colors))
            .child(snapshot_title(snapshots.len()));
        let mut rows = vec![title.into_any_element()];
        if is_open || frame.is_some() {
            let items = snapshots
                .iter()
                .map(|snapshot| {
                    *next_index += 1;
                    let opened = sources.snapshot_source(volume, snapshot.id);
                    let is_current = opened.is_some() && opened == current;
                    self.snapshot_item(*next_index, volume, snapshot, is_current, colors, cx)
                        .into_any_element()
                })
                .collect();
            rows.push(self.fold(fold, items, frame));
        }
        rows
    }

    /// One snapshot: its name, and when it was taken under it. Choosing it opens the snapshot
    /// in the background and then shows it.
    fn snapshot_item(
        &self,
        index: usize,
        volume: SourceId,
        snapshot: &SnapshotInfo,
        is_current: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = snapshot.id;
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        let item = div()
            .id(("sidebar-snapshot", index))
            .flex()
            .flex_col()
            .flex_none()
            .py(space::S4)
            .pl(metrics::ROW_PADDING + space::S8 + space::S16 + space::S16)
            .pr(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.view.update(cx, |view, cx| view.leave_recycle(cx));
                this.sources
                    .update(cx, |sources, cx| sources.open_snapshot(volume, id, cx));
            }))
            .child(
                div()
                    .truncate()
                    .text_color(colors.ink2)
                    .when(is_current, |name| name.font_weight(FontWeight::BOLD))
                    .child(snapshot.name.clone()),
            )
            .children(snapshot.created.map(|created| {
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(format::date_time(created))
            }));
        if is_current {
            item.bg(hover)
        } else {
            item.hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
        }
    }

    /// This frame of `fold`'s opening or closing, `None` at rest.
    /// A heading over a column of rows.
    /// A section whose heading `header` may decorate (a menu on right click).
    /// The Nearby section: this device's Hop state and the devices on the network.
    fn nearby_rows(&self, colors: &Colors, cx: &Context<Self>) -> Vec<AnyElement> {
        use crate::theme::Icon;
        let mut rows: Vec<AnyElement> = Vec::new();
        let Some(hop) = Hop::shared(cx) else {
            return rows;
        };
        let hop = hop.read(cx);
        match hop.status() {
            HopStatus::Off => rows.push(
                Self::hop_row(
                    ("sidebar-hop", 0),
                    Icon::Network,
                    "Turn on Hop".to_owned(),
                    Some("Off".to_owned()),
                    colors,
                    Hop::turn_on,
                )
                .into_any_element(),
            ),
            HopStatus::Starting => rows.push(Self::hop_note("Starting\u{2026}".to_owned(), colors)),
            HopStatus::Failed(why) => rows.push(Self::hop_note(why, colors)),
            HopStatus::Running => {
                let timing = motion::timing_for(motion::STANDARD, motion::reduced(cx));
                for (index, device) in hop.nearby().iter().enumerate() {
                    let detail = match &device.trusted {
                        Some(trusted) if hop.needs_pairing_again(&trusted.fingerprint) => {
                            Some("Pair again".to_owned())
                        }
                        Some(_) => None,
                        None => Some("Pair".to_owned()),
                    };
                    let fingerprint = device.trusted.as_ref().map(|trusted| trusted.fingerprint);
                    let again = fingerprint.is_some_and(|fp| hop.needs_pairing_again(&fp));
                    let name = device.name.clone();
                    let chosen = device.clone();
                    let mut row = Self::hop_row(
                        ("sidebar-hop-device", index),
                        Icon::Network,
                        device.name.clone(),
                        detail,
                        colors,
                        move |cx| {
                            let Some(hop) = Hop::shared(cx) else { return };
                            hop.update(cx, |hop, cx| match fingerprint {
                                Some(fp) if !again => hop.pick_and_send(fp, cx),
                                Some(_) => hop.pair_again(&chosen, cx),
                                None => hop.pair(&chosen, cx),
                            });
                        },
                    );
                    if let Some(fp) = fingerprint.filter(|_| !again) {
                        // A right-click opens the device's choices; files dropped on it are sent.
                        row = row
                            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                                let Some(hop) = Hop::shared(cx) else { return };
                                let name = name.clone();
                                hop.update(cx, |hop, cx| hop.device_menu(fp, name, cx));
                            })
                            .drag_over::<DragPaths>(|style, _, _, cx| {
                                crate::state::dnd::drop_style(style, cx)
                            })
                            .drag_over::<gpui::ExternalPaths>(|style, _, _, cx| {
                                crate::state::dnd::drop_style(style, cx)
                            })
                            .on_drop(move |dragged: &DragPaths, _, cx| {
                                crate::state::drag_flight::note_drop();
                                let paths = dragged
                                    .get()
                                    .iter()
                                    .map(|item| item.path().to_path_buf())
                                    .collect();
                                if let Some(hop) = Hop::shared(cx) {
                                    hop.update(cx, |hop, cx| hop.send(fp, paths, cx));
                                }
                            })
                            .on_drop(move |dropped: &gpui::ExternalPaths, _, cx| {
                                crate::state::drag_flight::note_drop();
                                let paths = dropped.paths().to_vec();
                                if let Some(hop) = Hop::shared(cx) {
                                    hop.update(cx, |hop, cx| hop.send(fp, paths, cx));
                                }
                            });
                    }
                    // A device that shows up fades in.
                    rows.push(
                        div()
                            .child(row)
                            .with_animation(
                                ("sidebar-hop-in", index),
                                timing.animation(),
                                |frame, delta| frame.opacity(delta),
                            )
                            .into_any_element(),
                    );
                }
                let pairing = match hop.pairing_left() {
                    Some(left) => Self::hop_row(
                        ("sidebar-hop", 1),
                        Icon::Plus,
                        "Visible for pairing".to_owned(),
                        Some(format!(
                            "{}:{:02}",
                            left.as_secs() / 60,
                            left.as_secs() % 60
                        )),
                        colors,
                        |cx| {
                            if let Some(hop) = Hop::shared(cx) {
                                hop.update(cx, |hop, cx| hop.close_pairing(cx));
                            }
                        },
                    ),
                    None => Self::hop_row(
                        ("sidebar-hop", 1),
                        Icon::Plus,
                        "Pair a new device".to_owned(),
                        None,
                        colors,
                        |cx| {
                            if let Some(hop) = Hop::shared(cx) {
                                hop.update(cx, |hop, cx| hop.open_pairing(cx));
                            }
                        },
                    ),
                };
                rows.push(pairing.into_any_element());
                if hop.nearby().is_empty() {
                    rows.push(Self::hop_note(
                        if hop.public_network() {
                            "Windows calls this network Public, so other devices cannot reach this one. Mark it Private in Windows network settings."
                                .to_owned()
                        } else {
                            "No devices found. Open Disk Atlas on the other device and turn on Hop."
                                .to_owned()
                        },
                        colors,
                    ));
                }
            }
        }
        rows
    }

    /// A row of the Nearby section.
    fn hop_row(
        id: (&'static str, usize),
        glyph: crate::theme::Icon,
        name: String,
        detail: Option<String>,
        colors: &Colors,
        on_click: impl Fn(&mut App) + 'static,
    ) -> Stateful<Div> {
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_color(colors.ink)
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .on_click(move |_, _, cx| on_click(cx))
            .child(
                gpui::svg()
                    .path(glyph.path())
                    .flex_none()
                    .size(metrics::MENU_CHECK_WIDTH)
                    .text_color(colors.ink2),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name)),
            )
            .when_some(detail, |row, detail| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink3)
                        .child(SharedString::from(detail)),
                )
            })
    }

    /// A line of explanation under the Nearby rows.
    fn hop_note(text: String, colors: &Colors) -> AnyElement {
        div()
            .px(space::S8)
            .py(space::S4)
            .text_size(text::SMALL.size)
            .text_color(colors.ink3)
            .child(SharedString::from(text))
            .into_any_element()
    }

    fn fold_frame(&self, fold: Fold) -> Option<Reveal> {
        self.folds
            .get(&fold)
            .and_then(|disclosure| disclosure.at(self.frame_now))
    }

    /// Opens or closes `fold`, animated.
    fn start_fold(&mut self, fold: Fold, opening: bool, cx: &Context<Self>) {
        self.folds.insert(
            fold,
            Disclosure::new(opening, Instant::now(), motion::reduced(cx)),
        );
    }

    /// The disclosed `rows` of `fold`. While it opens or closes its height is a share of the
    /// content's height as last measured (the content is clipped, not reflowed), or under
    /// reduced motion its content fades at full height.
    fn fold(&self, fold: Fold, rows: Vec<AnyElement>, frame: Option<Reveal>) -> AnyElement {
        let heights = Rc::clone(&self.fold_heights);
        let content = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .gap(metrics::HAIRLINE)
            .children(rows)
            .child(
                canvas(
                    move |bounds, _, _| {
                        heights.borrow_mut().insert(fold, bounds.size.height);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        let Some(frame) = frame else {
            return content.into_any_element();
        };
        let mut outer = div()
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .opacity(frame.opacity);
        if frame.extent < 1.0 {
            let full = self
                .fold_heights
                .borrow()
                .get(&fold)
                .copied()
                .unwrap_or(Pixels::ZERO);
            outer = outer.h(full * frame.extent);
        }
        outer.child(content).into_any_element()
    }

    /// The heading of a disk that has volumes: chevron, model, size, and the partitions to
    /// scale in a thin bar. Clicking it opens or closes the disk.
    #[allow(
        clippy::too_many_arguments,
        reason = "a heading is built from exactly these parts"
    )]
    fn disk_heading(
        &self,
        disk: &Disk,
        sources: &Sources,
        current: Option<SourceId>,
        // `None` when the disk has no rows to fold.
        fold: Option<bool>,
        index: usize,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = disk.id;
        let is_open = fold.unwrap_or(false);
        // One part per partition: the volumes of a container share theirs.
        let parts: Vec<(u64, u64, bool)> = sources
            .spans(disk)
            .iter()
            .map(|span| (span.start, span.len, span.holds(current)))
            .collect();
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        let showing = self.view.read(cx).disk() == Some(id);
        let group = SharedString::from(format!("sidebar-disk-{index}"));
        div()
            .id(("sidebar-disk", index))
            .group(group.clone())
            .flex()
            .flex_col()
            .flex_none()
            .gap(space::S4)
            .py(space::S4)
            .px(metrics::ROW_PADDING)
            .rounded(radius::row())
            .cursor_pointer()
            .text_color(colors.ink2)
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .when(showing, |row| row.bg(hover))
            // The heading opens the disk view (and the disk's volumes, when they are folded);
            // the chevron alone folds and unfolds.
            .on_click(cx.listener(move |this, _, _, cx| {
                let now = this.open.get(&id).copied().unwrap_or(is_open);
                if !now {
                    this.open.insert(id, true);
                    this.start_fold(Fold::Disk(id), true, cx);
                }
                this.view.update(cx, |view, cx| view.show_disk(id, cx));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu_for(Hit::Disk(id), event.position, window, cx);
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(space::S8)
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id(("sidebar-fold", index))
                            .flex_none()
                            .mt(space::S4)
                            .cursor_pointer()
                            // Kept for its width, so the disk glyphs stay in one column.
                            .when(fold.is_none(), |chevron| chevron.invisible())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let now = this.open.get(&id).copied().unwrap_or(is_open);
                                this.open.insert(id, !now);
                                this.start_fold(Fold::Disk(id), !now, cx);
                                cx.notify();
                            }))
                            .child(chevron(is_open, colors)),
                    )
                    .child(
                        gpui::svg()
                            .path(disk_glyph(disk).path())
                            .flex_none()
                            .mt(space::S4)
                            .size(metrics::MENU_CHECK_WIDTH)
                            .text_color(colors.ink2),
                    )
                    .child(
                        name_frame(div()).child(crate::components::middle_text::end_label(
                            ("sidebar-disk-label", index),
                            disk.label.clone(),
                        )),
                    )
                    // The drive letter goes first, then the size; the name last (Y5 U1).
                    .children(
                        sources
                            .disk_twin_note(disk)
                            .map(|twin| note_text(SharedString::from(twin), colors)),
                    )
                    .children(
                        disk_size(disk)
                            .map(|size| detail_text(("sidebar-disk-fact", index), size, colors)),
                    )
                    .children(self.eject_button(
                        disk,
                        index,
                        group,
                        parts.iter().any(|part| part.2),
                        colors,
                        cx,
                    )),
            )
            // A set with members missing or out of date, or an iPhone seen only through WPD. Cut
            // by `end_label`: GPUI's own `truncate` shows only the ellipsis here.
            .children(sources.disk_hint(disk).map(|hint| {
                div()
                    .pl(metrics::MENU_CHECK_WIDTH)
                    .min_w_0()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(crate::components::middle_text::end_label(
                        ("sidebar-disk-hint", index),
                        hint,
                    ))
            }))
            .child(usage_bar(&bar_segments(&parts, disk.size), colors))
    }

    /// The quiet "N other partitions" row. Closed, hovering it lists the reasons.
    #[expect(
        clippy::too_many_arguments,
        reason = "the row is built from exactly these parts"
    )]
    fn others_row(
        &self,
        disk: DiskId,
        others: &[(&Source, SharedString)],
        unallocated: Option<&str>,
        is_open: bool,
        index: usize,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let reasons: SharedString = others
            .iter()
            .map(|(source, reason)| format!("{}: {reason}", source.label))
            .chain(unallocated.map(str::to_owned))
            .collect::<Vec<_>>()
            .join("\n")
            .into();
        let hover = colors.sidebar_hover;
        let row = div()
            .id(("sidebar-others", index))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(Density::default().sidebar_row_height())
            .pl(metrics::ROW_PADDING + space::S8)
            .pr(space::S8)
            .gap(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .text_size(text::SMALL.size)
            .text_color(colors.ink3)
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.others_open.remove(&disk) {
                    this.others_open.insert(disk);
                }
                this.start_fold(Fold::Others(disk), !is_open, cx);
                cx.notify();
            }))
            .child(chevron(is_open, colors))
            .child(if others.is_empty() {
                "Unallocated space".to_owned()
            } else {
                other_title(others.len())
            });
        if is_open {
            row
        } else {
            row.tooltip(move |_, cx| tooltip(reasons.clone(), cx))
        }
    }

    /// One partition behind "other partitions": its name and the reason, selectable so the
    /// content area can say the same thing at more length.
    fn other_item(
        &self,
        index: usize,
        source: &Source,
        reason: SharedString,
        current: Option<SourceId>,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let target = source.clone();
        let id = source.id;
        let is_current = current == Some(source.id);
        let (hover, pressed) = (colors.sidebar_hover, colors.field);
        let item = div()
            .id(("sidebar-other", index))
            .flex()
            .flex_col()
            .flex_none()
            .py(space::S4)
            .pl(metrics::ROW_PADDING + space::S8 + space::S16)
            .pr(space::S8)
            .rounded(radius::row())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.view.update(cx, |view, cx| view.leave_recycle(cx));
                let to = Location::root(&target);
                this.navigation
                    .update(cx, |navigation, cx| navigation.navigate(to, cx));
            }))
            // A volume no format recognises lives here, and "Open as VeraCrypt volume…" is in its menu.
            // A system partition (ESP, Recovery, Preboot) keeps no menu: Enable writing is not for it.
            .when(source.system.is_none(), |item| {
                item.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu_for(Hit::Source(id), event.position, window, cx);
                    }),
                )
            })
            .child(
                div()
                    .text_color(colors.ink2)
                    .when(is_current, |name| name.font_weight(FontWeight::BOLD))
                    .child(source.label.clone()),
            )
            .child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(reason),
            );
        let item = if is_current {
            item.bg(hover)
        } else {
            item.hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
        };
        self.accept_on_source(item, source, cx)
    }

    /// The notice under Disks: how many disks need permission, and the way to give it.
    fn permission_notice(&self, count: usize, colors: &Colors, cx: &Context<Self>) -> Div {
        let offer = DeviceAccess::offer(cx);
        let text = if offer.any_button() {
            permission_notice(count)
        } else {
            format!("{} {}", permission_notice(count), elevation::manual_hint())
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(space::S8)
            .mx(space::S8)
            .my(space::S4)
            .p(space::S12)
            .rounded(radius::well())
            .bg(colors.raised)
            .child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(text),
            )
            .child(permission::actions(
                "sidebar",
                &offer,
                *colors,
                motion::reduced(cx),
                Some(&self.allow_focus),
            ))
    }
}

/// The disclosure chevron: pointing right when closed, down when open.
fn chevron(is_open: bool, colors: &Colors) -> gpui::Svg {
    let turn = if is_open { FRAC_PI_2 } else { 0.0 };
    svg()
        .path(icon::CHEVRON)
        .flex_none()
        .w(metrics::CHEVRON_WIDTH)
        .h(metrics::CHEVRON_HEIGHT)
        .text_color(colors.ink3)
        .with_transformation(Transformation::rotate(radians(turn)))
}

/// The partitions of a disk to scale, in a bar `DISK_BAR_HEIGHT` tall. The volume being browsed
/// is darker than the rest.
fn usage_bar(segments: &[Segment], colors: &Colors) -> Div {
    let (track, current, other) = (colors.track, colors.ink2, colors.ink3);
    div()
        .relative()
        .w_full()
        .h(metrics::DISK_BAR_HEIGHT)
        .rounded(radius::mark())
        .overflow_hidden()
        .bg(track)
        .children(segments.iter().map(|segment| {
            div()
                .absolute()
                .top_0()
                .h_full()
                .left(relative(segment.left))
                .w(relative(segment.width))
                .border_l(metrics::HAIRLINE)
                .border_color(track)
                .bg(if segment.current { current } else { other })
        }))
}

/// The tooltip view: `text` in a small raised box.
struct Tooltip {
    text: SharedString,
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        div()
            .max_w(size::TOOLTIP_MAX_WIDTH)
            .px(space::S8)
            .py(space::S4)
            .rounded(theme.shape.radius)
            .border_1()
            .border_color(theme.edge())
            .bg(colors.raised)
            .text_size(text::SMALL.size)
            .text_color(colors.ink)
            .child(self.text.clone())
    }
}

pub(crate) fn tooltip(text: SharedString, cx: &mut gpui::App) -> AnyView {
    cx.new(|_| Tooltip { text }).into()
}

/// What a row says at its right.
enum Detail {
    /// A size, a format or a state: shown whole while the row holds it, else not at all.
    Fact(SharedString),
    /// The model of the disk a drive is on, or a drive letter: it gives way first, with an
    /// ellipsis.
    Note(SharedString),
    /// A note and a fact: the note gives way first, then the fact, then the name.
    Both {
        note: SharedString,
        fact: SharedString,
    },
}

/// The box of a row's name. It takes the room the other texts leave and is the last to give
/// way (Y5 U1: the note goes first, then the fact), down to [`NAME_FLOOR`].
fn name_frame(frame: Div) -> Div {
    let mut frame = frame.flex_grow().min_w(NAME_FLOOR).overflow_hidden();
    frame.style().flex_shrink = Some(shrink_factor(Rank::Name));
    frame
}

/// The box of the right-aligned secondary text of a row.
fn detail_frame(rank: Rank, colors: &Colors) -> Div {
    let mut frame = div();
    frame.style().flex_shrink = Some(shrink_factor(rank));
    frame
        .min_w_0()
        .overflow_hidden()
        .ml(DETAIL_MARGIN)
        .text_size(text::SMALL.size)
        .text_color(colors.ink3)
        .font_weight(FontWeight::NORMAL)
}

/// A fact at the right of a row. It stays whole while the name can still give way; when even the
/// shortest name leaves it no room it fades out, and back in when the sidebar widens.
fn detail_text(id: impl Into<ElementId>, text: SharedString, colors: &Colors) -> Div {
    detail_frame(Rank::Fact, colors).child(crate::components::middle_text::whole_line(id, text))
}

/// A note at the right of a row: it gives way with the name, with an ellipsis.
fn note_text(text: SharedString, colors: &Colors) -> Div {
    detail_frame(Rank::Note, colors).child(crate::components::middle_text::note_line(text))
}

/// The least a name is cut to: a letter and its ellipsis.
const NAME_FLOOR: Pixels = px(20.);

/// Added to the row's 8 px gap, so a name and its detail are never closer than 12 px.
const DETAIL_MARGIN: Pixels = space::S4;

/// The small "Writing on" at the right of a volume that writing is enabled for. It fades in
/// when it appears; with reduced motion the fade is the short one. The fade is keyed by the
/// volume, not the row's place: a disk plugged in or out above it moves the row, and a fade
/// keyed by place started again from nothing (a mark seen missing after a disk went away).
fn writing_mark(
    index: usize,
    id: crate::state::sources::SourceId,
    colors: &Colors,
    cx: &gpui::App,
) -> impl IntoElement {
    let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
    detail_text(
        ("sidebar-writing-fact", index),
        SharedString::new_static("Writing on"),
        colors,
    )
    .text_color(colors.ink2)
    .with_animation(
        gpui::ElementId::Name(SharedString::from(format!("sidebar-writing-{id:?}"))),
        timing.animation(),
        |mark, delta| mark.opacity(delta),
    )
}

/// A disk's size as text; nothing for a disk whose size is unknown.
fn disk_size(disk: &Disk) -> Option<SharedString> {
    (disk.size > 0).then(|| SharedString::from(format::size(disk.size)))
}

/// How long a press on the sidebar must last to open the customizer, and how far it may drift.
const HOLD: std::time::Duration = std::time::Duration::from_millis(800);
const HOLD_SLOP: f32 = 4.0;

/// The height of the strip at the top of the sidebar in edit mode.
const EDIT_HEADER: Pixels = px(44.);

/// How this frame draws the user's layout: what is hidden, whether hidden things show dim, and
/// whether the sidebar is in edit mode.
struct Layout {
    order: Vec<Section>,
    hidden: BTreeSet<String>,
    show_hidden: bool,
    editing: bool,
}

/// What a drag of a section's grip carries.
#[derive(Debug, Clone, Copy)]
struct DragSection(Section);

/// A number for an element id, from the entry it belongs to.
fn customize_id(key: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    (hasher.finish() >> 4) as usize
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = crate::watchdog::scope("sidebar.render");
        let colors = Theme::get(cx).colors;
        let now = Instant::now();
        self.frame_now = now;
        // A drag that ended anywhere (dropped outside, released) leaves nothing behind.
        if !cx.has_active_drag() {
            self.reflow = None;
            self.row_dragging = false;
        }
        if self
            .reflow
            .as_ref()
            .is_some_and(|reflow| reflow.animating(now))
        {
            window.request_animation_frame();
        }
        self.folds
            .retain(|_, disclosure| disclosure.at(now).is_some());
        if !self.folds.is_empty() {
            window.request_animation_frame();
            crate::frame_trace::note(cx, "sidebar-group");
        }
        // While the Recycle Bin stands in place of the folder, its row is the only current one.
        let bin_open = self.view.read(cx).recycle();
        let current: Option<SourceId> = self
            .navigation
            .read(cx)
            .current()
            .filter(|_| !bin_open)
            .map(|location| location.source());
        self.ask_host_sizes(cx);
        let sources = self.sources.clone();
        let sources = sources.read(cx);

        // A disk that shows up after the first frame fades in (a plug-in).
        let reduced = motion::reduced(cx);
        for disk in sources.disks() {
            if self.seen_disks.insert(disk.id) && self.primed {
                self.arrivals
                    .insert(disk.id, Entrance::new(0.0, motion::STANDARD, now, reduced));
            }
        }
        self.primed = true;
        self.arrivals
            .retain(|_, entrance| entrance.at(now).is_some());
        if !self.arrivals.is_empty() {
            window.request_animation_frame();
        }

        // Host roots and disks, each in the order it was added. Every physical disk is listed,
        // also when the host mounts all of it (Julian, 2026-11-18: hiding those made the list
        // change with admin rights, and the second of two twin disks looked lost).
        let entries: Vec<Entry<'_>> = sources
            .items()
            .iter()
            .filter(|source| matches!(source.kind, SourceKind::Host))
            .map(Entry::Host)
            .chain(sources.disks().iter().map(Entry::Disk))
            .collect();
        let groups: Vec<SourceGroup> = entries.iter().map(Entry::group).collect();
        // Sparse bundles are folders: where the prompt cannot pick files and folders together,
        // they need a control of their own.

        let mut list = div()
            .id("sidebar-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(space::S16)
            .pt(space::S8)
            .px(space::S8)
            .pb(metrics::ROW_PADDING)
            .overflow_y_scroll();

        let settings = Settings::get(cx);
        let arranged = Arrangement::read(cx);
        let lay = Layout {
            order: layout::parse_order(settings.text_of(SECTIONS_KEY), &arranged.users),
            hidden: layout::parse_hidden(settings.text_of(HIDDEN_KEY)),
            show_hidden: settings.text_of("sidebar.show_hidden") == Some("on"),
            editing: self.editing,
        };
        let home = std::env::home_dir();
        let mut buckets = Buckets::default();
        let mut next_index = 0usize;
        for (group, indices) in group_indices(&groups) {
            let section = match group {
                SourceGroup::Disks => Section::Disks,
                SourceGroup::DiskImages => Section::DiskImages,
                SourceGroup::ThisComputer => Section::ThisComputer,
                // Never listed here: `entries` holds hosts and disks only.
                SourceGroup::Archives => continue,
            };
            for entry in indices.into_iter().filter_map(|index| entries.get(index)) {
                match entry {
                    // Home is a pinned place; it is not a drive (X3 item 15).
                    Entry::Host(source)
                        if home.is_some()
                            && sources
                                .host_root(source.id)
                                .map(std::path::Path::to_path_buf)
                                == home =>
                    {
                        continue;
                    }
                    // Volumes the host keeps without a letter stay out until asked for.
                    Entry::Host(source)
                        if source.system.is_some()
                            && !settings.bool_of("show_system_volumes")
                            && current != Some(source.id) =>
                    {
                        continue;
                    }
                    Entry::Host(source) => {
                        next_index += 1;
                        // The name first, then the size, then the physical disk's name (Y5 U1).
                        let fact = self
                            .host_sizes
                            .get(&source.id)
                            .cloned()
                            .or_else(|| source.format.clone());
                        let detail = match (sources.host_disk_label(source.id), fact) {
                            (Some(note), Some(fact)) => Some(Detail::Both { note, fact }),
                            (Some(note), None) => Some(Detail::Note(note)),
                            (None, fact) => fact.map(Detail::Fact),
                        };
                        let row = self.row(
                            next_index,
                            source,
                            detail,
                            false,
                            current == Some(source.id),
                            &colors,
                            cx,
                        );
                        let key = layout::row_key(
                            'h',
                            &sources.host_root(source.id).map_or_else(
                                || source.label.to_string(),
                                |root| root.display().to_string(),
                            ),
                        );
                        let row = match sources.host_root(source.id) {
                            Some(root) => accept_drops(row, root.to_path_buf()),
                            None => row,
                        };
                        if let Some(row) =
                            self.hideable(key.clone(), row.into_any_element(), &lay, &colors, cx)
                        {
                            self.place(
                                &mut buckets,
                                &arranged,
                                section,
                                key,
                                source.label.clone(),
                                sources.host_root(source.id).map(PathBuf::from),
                                row,
                                cx,
                            );
                        }
                    }
                    Entry::Disk(disk) => {
                        let opacity = self
                            .arrivals
                            .get(&disk.id)
                            .and_then(|entrance| entrance.at(now))
                            .map_or(1.0, |(_, opacity)| opacity);
                        let block = div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .gap(metrics::HAIRLINE)
                            .opacity(opacity)
                            .children(self.disk_rows(
                                disk,
                                &mut next_index,
                                current,
                                sources,
                                &colors,
                                cx,
                            ))
                            .into_any_element();
                        let key = layout::row_key('d', &disk.path.display().to_string());
                        if let Some(block) = self.hideable(key, block, &lay, &colors, cx) {
                            buckets.add(section, block);
                        }
                    }
                }
            }
            let locked = if group == SourceGroup::Disks {
                sources
                    .disks()
                    .iter()
                    .filter(|disk| disk.group == SourceGroup::Disks)
                    .filter_map(|disk| disk.whole.and_then(|id| sources.source(id)))
                    .filter(|source| source.availability == Availability::NeedsElevation)
                    .count()
            } else {
                0
            };
            // The file picker only picks: no way to give permission there.
            if locked > 0 && crate::picker::active().is_none() {
                buckets.add(
                    section,
                    self.permission_notice(locked, &colors, cx)
                        .into_any_element(),
                );
            }
        }

        let here = self
            .navigation
            .read(cx)
            .current()
            .filter(|_| !bin_open)
            .and_then(|location| sources.host_path_of(location));
        let pinned = Settings::get(cx).list_of("pinned").to_vec();
        if !pinned.is_empty() || lay.editing {
            let names = pins::display_names(&pinned);
            let pin_drag = self
                .reflow
                .as_ref()
                .filter(|reflow| reflow.kind == reflow::Kind::Pin);
            for (index, path) in pinned.iter().enumerate() {
                if path.as_str() == pins::BIN_MARK && !crate::state::recycle::SUPPORTED {
                    continue;
                }
                let bin = path == pins::BIN_MARK;
                let (target, glyph) = match path.as_str() {
                    pins::HOME_MARK => (pins::home().unwrap_or_default(), crate::theme::Icon::Home),
                    pins::BIN_MARK => (PathBuf::new(), crate::theme::Icon::RecycleBin),
                    other => (PathBuf::from(other), pins::pin_icon(other)),
                };
                let current = if bin {
                    self.view.read(cx).recycle()
                } else {
                    here.as_deref().is_some_and(|here| {
                        pins::same(&here.display().to_string(), &target.display().to_string())
                    })
                };
                let row = self
                    .place_row(
                        ("sidebar-pin", index),
                        Hit::Pin(index),
                        &names[index],
                        target.clone(),
                        glyph,
                        None,
                        current,
                        bin,
                        &colors,
                        cx,
                    )
                    .into_any_element();
                let key = layout::row_key('p', path);
                let Some(row) = self.hideable(key.clone(), row, &lay, &colors, cx) else {
                    continue;
                };
                let path = (!bin).then_some(target);
                if arranged.is_moved(&key) {
                    let name = names[index].clone().into();
                    self.place(
                        &mut buckets,
                        &arranged,
                        Section::Pinned,
                        key,
                        name,
                        path,
                        row,
                        cx,
                    );
                    continue;
                }
                let row = div()
                    .relative()
                    .flex_none()
                    .child(self.movable(key, names[index].clone().into(), path, false, row, cx))
                    .child(
                        self.measure(reflow::Kind::Pin, index)
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .into_any_element();
                // A pin being dragged: its place closes and the gap opens where it lands.
                let Some(drag) = pin_drag else {
                    buckets.add(Section::Pinned, row);
                    continue;
                };
                if let Some(gap) = drag.gap(index, &colors, now) {
                    buckets.add(Section::Pinned, gap);
                }
                let row = if drag.from == index {
                    drag.source(row, now)
                } else {
                    row
                };
                buckets.add(Section::Pinned, row);
            }
            if let Some(gap) = pin_drag.and_then(|drag| drag.gap(reflow::END, &colors, now)) {
                buckets.add(Section::Pinned, gap);
            }
            // While customizing, a default pin the user removed waits to be put back.
            if lay.editing {
                for row in self.removed_pin_rows(&pinned, &colors, cx) {
                    buckets.add(Section::Pinned, row);
                }
            }
        }
        self.recent_rows(&mut buckets, &arranged, here.as_deref(), &lay, &colors, cx);
        for (index, (place, image)) in self.cloud.iter().enumerate() {
            let row = self
                .place_row(
                    ("sidebar-cloud", index),
                    Hit::Cloud(index),
                    &place.name,
                    place.path.clone(),
                    crate::theme::Icon::Cloud,
                    image.clone(),
                    false,
                    false,
                    &colors,
                    cx,
                )
                .into_any_element();
            let key = layout::row_key('c', &place.path.display().to_string());
            if let Some(row) = self.hideable(key.clone(), row, &lay, &colors, cx) {
                self.place(
                    &mut buckets,
                    &arranged,
                    Section::Cloud,
                    key,
                    place.name.clone().into(),
                    Some(place.path.clone()),
                    row,
                    cx,
                );
            }
        }
        let counts = crate::state::labels::counts();
        for &colour in crate::state::labels::MENU_ORDER
            .iter()
            .filter(|&&colour| counts[usize::from(colour)] > 0)
        {
            // A colour that comes into use opens from nothing with a fade (x1 §9).
            let timing = motion::timing_for(motion::STANDARD, motion::reduced(cx));
            let height = Density::default().sidebar_row_height();
            let row = self.label_row(colour, counts[usize::from(colour)], &colors, cx);
            buckets.add(
                Section::Labels,
                div()
                    .overflow_hidden()
                    .child(row)
                    .with_animation(
                        ("sidebar-label-in", usize::from(colour)),
                        timing.animation(),
                        move |frame, delta| frame.h(height * delta).opacity(delta),
                    )
                    .into_any_element(),
            );
        }
        self.extras_rows(&mut buckets, &arranged, here.as_deref(), &lay, &colors, cx);
        // Nearby (Y5 H3).
        for row in self.nearby_rows(&colors, cx) {
            buckets.add(Section::Nearby, row);
        }
        list = self.assemble(list, buckets, &arranged, here.as_deref(), &lay, &colors, cx);
        list = list
            .on_drag_move::<DragSection>(cx.listener(
                |this, event: &gpui::DragMoveEvent<DragSection>, _, cx| {
                    this.point_reflow(reflow::Kind::Section, event.event.position.y.into(), cx);
                },
            ))
            .on_drop(cx.listener(|this, drag: &DragSection, _, cx| {
                let slot = this.reflow.take().map(|reflow| reflow.slot);
                if let Some(slot) = slot {
                    this.reorder_to_slot(drag.0, slot, cx);
                }
            }));

        let edit_reveal = self.edit_motion.and_then(|motion| motion.at(now));
        if edit_reveal.is_some() {
            window.request_animation_frame();
        } else {
            self.edit_motion = None;
        }
        let edit_header = (self.editing || edit_reveal.is_some()).then(|| {
            customize::reveal_box(self.edit_header(&colors, cx), EDIT_HEADER, edit_reveal)
        });

        let root = div()
            .id("sidebar")
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, _| {
                // What the last menu was about is gone before the row under the press says.
                if event.button == MouseButton::Right {
                    this.hit_key = None;
                    this.hit_path = None;
                }
            }))
            .key_context(SIDEBAR)
            .track_focus(&self.focus)
            .on_mouse_up(
                MouseButton::Left,
                // After the row's click has run, so the view it opens is the one asked about.
                cx.listener(|_, _, window, cx| {
                    cx.defer_in(window, |this, window, cx| this.return_focus(window, cx));
                }),
            )
            .on_action(cx.listener(Self::open_menu))
            .on_action(cx.listener(Self::context_open))
            .on_action(cx.listener(Self::context_unpin))
            .on_action(cx.listener(Self::context_restore_pins))
            .on_action(cx.listener(Self::context_customize))
            // Esc leaves edit mode from anywhere in the sidebar.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.editing && event.keystroke.key == "escape" {
                    this.set_editing(false, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(Self::context_pin_up))
            .on_action(cx.listener(Self::context_pin_down))
            .on_action(cx.listener(Self::context_search))
            .on_action(cx.listener(Self::context_unlock_volume))
            .on_action(cx.listener(Self::context_open_as_veracrypt))
            .on_action(cx.listener(Self::context_use_realtime_device))
            .on_action(cx.listener(Self::context_open_as_veracrypt_system))
            .on_action(cx.listener(Self::context_lock_volume))
            .on_action(cx.listener(Self::context_enable_writing))
            .on_action(cx.listener(Self::context_turn_writing_off))
            .on_action(cx.listener(Self::context_properties))
            .on_action(cx.listener(Self::context_allow))
            .on_action(cx.listener(Self::context_copy_device_path))
            .on_action(cx.listener(Self::context_eject))
            .on_action(cx.listener(Self::context_close_tray))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.begin_hold(event.position, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, _| {
                this.move_hold(event.position);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.hold = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.hold = None),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_menu_for(Hit::Heading, event.position, window, cx);
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .children(edit_header)
            .child(list)
            .children(self.menu.entity());
        self.section_actions(root, cx)
    }
}

/// An icon read from the shell as an image GPUI can draw (it paints BGRA).
fn render_image(rgba: image::RgbaImage) -> Option<Arc<RenderImage>> {
    let (width, height) = rgba.dimensions();
    let mut pixels = rgba.into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0.iter_mut() {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use SourceGroup::{DiskImages, Disks, ThisComputer};

    fn unsupported(format: &'static str) -> Availability {
        Availability::Unsupported {
            format: format.into(),
        }
    }

    #[test]
    fn a_readable_data_volume_is_listed() {
        assert_eq!(placement(None, &Availability::Browsable), Placement::Listed);
    }

    /// This machine's two disks (X8 spec §0): each shows its one volume as a row and the rest
    /// behind "other partitions".
    #[test]
    fn this_machines_two_disks_each_list_their_one_volume() {
        let read = Availability::Browsable;
        let empty = Availability::Unsupported {
            format: "Empty".into(),
        };
        let listed = |disk: &[(Option<SystemKind>, &Availability)]| {
            let rows: Vec<bool> = disk
                .iter()
                .map(|&(system, availability)| placement(system, availability) == Placement::Listed)
                .collect();
            rows
        };
        let disk0 = [
            (Some(SystemKind::Efi), &read),
            (Some(SystemKind::MicrosoftReserved), &empty),
            (None, &read), // C:
            (Some(SystemKind::Recovery), &read),
        ];
        let disk1 = [
            (Some(SystemKind::MicrosoftReserved), &empty),
            (None, &read), // X:
        ];
        assert_eq!(listed(&disk0), [false, false, true, false]);
        assert_eq!(listed(&disk1), [false, true]);
    }

    #[test]
    fn a_system_partition_is_behind_other_even_when_readable() {
        let Placement::Other(reason) =
            placement(Some(SystemKind::AppleBoot), &Availability::Browsable)
        else {
            panic!("expected Other");
        };
        assert!(reason.starts_with("Apple boot or recovery partition."));
    }

    #[test]
    fn a_format_with_no_reader_gives_its_reason() {
        assert_eq!(
            placement(None, &unsupported("MFS")),
            Placement::Other("MFS. Disk Atlas cannot read MFS yet.".into())
        );
        assert_eq!(
            placement(None, &unsupported("Unknown")),
            Placement::Other("Disk Atlas does not recognise what is stored here.".into())
        );
    }

    #[test]
    fn the_snapshot_row_counts_them() {
        assert_eq!(snapshot_title(1), "1 snapshot");
        assert_eq!(snapshot_title(12), "12 snapshots");
    }

    #[test]
    fn the_role_follows_a_name_that_does_not_say_it() {
        assert_eq!(
            role_note("Macintosh HD", Some(VolumeRole::System)),
            Some("System")
        );
        assert_eq!(
            role_note("Macintosh HD - Data", Some(VolumeRole::Data)),
            None
        );
        assert_eq!(role_note("RECOVERY", Some(VolumeRole::Recovery)), None);
        assert_eq!(role_note("Backups", None), None);
    }

    #[test]
    fn a_failed_mount_keeps_its_own_words() {
        let failed = Availability::Failed("This volume could not be read (bad header).".into());
        assert_eq!(
            placement(None, &failed),
            Placement::Other("This volume could not be read (bad header).".into())
        );
    }

    #[test]
    fn titles_and_notices_follow_the_count() {
        assert_eq!(other_title(1), "1 other partition");
        assert_eq!(other_title(3), "3 other partitions");
        assert_eq!(
            unallocated_title(1_048_576_000_000),
            "Unallocated, 976.6 GB"
        );
        assert_eq!(
            permission_notice(2),
            "2 disks need permission before Disk Atlas can read them."
        );
        assert_eq!(
            permission_notice(1),
            "1 disk needs permission before Disk Atlas can read it."
        );
    }

    #[test]
    fn bar_segments_scale_and_clamp() {
        let segments = bar_segments(
            &[(0, 250, false), (250, 500, true), (900, 500, false)],
            1000,
        );
        assert_eq!(
            segments,
            vec![
                Segment {
                    left: 0.0,
                    width: 0.25,
                    current: false
                },
                Segment {
                    left: 0.25,
                    width: 0.5,
                    current: true
                },
                Segment {
                    left: 0.9,
                    width: 0.1,
                    current: false
                },
            ]
        );
        // Empty and out-of-range pieces are dropped; an unknown size gives no bar.
        assert!(bar_segments(&[(0, 0, false), (2000, 10, false)], 1000).is_empty());
        assert!(bar_segments(&[(0, 10, false)], 0).is_empty());
    }

    #[test]
    fn empty_input_gives_no_groups() {
        assert!(group_indices(&[]).is_empty());
    }

    #[test]
    fn groups_follow_the_fixed_order_and_keep_item_order() {
        let groups = [ThisComputer, Disks, ThisComputer, DiskImages, Disks];
        assert_eq!(
            group_indices(&groups),
            vec![
                (Disks, vec![1, 4]),
                (DiskImages, vec![3]),
                (ThisComputer, vec![0, 2]),
            ]
        );
    }

    #[test]
    fn groups_without_sources_are_left_out() {
        assert_eq!(
            group_indices(&[ThisComputer, ThisComputer]),
            vec![(ThisComputer, vec![0, 1])]
        );
    }
}

/// The glyph of a disk, from the facts there are: an image, removable media (its size and name
/// tell a stick from a card, a disc or a phone), else an internal disk. S3 adds bus types.
fn disk_icon(group: SourceGroup, removable: bool, label: &str, size: u64) -> crate::theme::Icon {
    use crate::theme::Icon;
    if group == SourceGroup::DiskImages {
        return Icon::DiskImage;
    }
    let name = label.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["dvd", "cd-rom", "cdrom", "bd-", "blu-ray", "optical"]) {
        Icon::Optical
    } else if has(&["iphone", "ipad", "android", "pixel", "galaxy"]) {
        Icon::Phone
    } else if has(&["camera", "eos ", "nikon", "gopro"]) {
        Icon::Camera
    } else if has(&[
        "sd card",
        "sdxc",
        "sdhc",
        "card reader",
        "microsd",
        "multi-card",
    ]) {
        Icon::SdCard
    } else if !removable {
        Icon::DiskInternal
    } else if size > 0 && size <= 512 * 1024 * 1024 * 1024 {
        Icon::UsbStick
    } else {
        Icon::DiskExternal
    }
}

/// The glyph of a disk: a phone or camera by what the device says it is, else [`disk_icon`].
pub(crate) fn disk_glyph(disk: &crate::state::sources::Disk) -> crate::theme::Icon {
    use crate::state::sources::PortableKind;
    use crate::theme::Icon;
    match disk.portable.as_ref().map(|portable| portable.kind) {
        Some(PortableKind::Phone) => Icon::Phone,
        Some(PortableKind::Camera) => Icon::Camera,
        Some(PortableKind::Other) => Icon::DiskExternal,
        None => disk_icon(disk.group, disk.removable, &disk.label, disk.size),
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;
    use crate::theme::Icon;

    #[test]
    fn disks_get_their_glyph_from_the_facts() {
        let gib = 1024u64 * 1024 * 1024;
        assert_eq!(
            disk_icon(SourceGroup::DiskImages, false, "a.dmg", 0),
            Icon::DiskImage
        );
        assert_eq!(
            disk_icon(SourceGroup::Disks, false, "Samsung SSD", 500 * gib),
            Icon::DiskInternal
        );
        assert_eq!(
            disk_icon(SourceGroup::Disks, true, "Lexar USB", 64 * gib),
            Icon::UsbStick
        );
        assert_eq!(
            disk_icon(SourceGroup::Disks, true, "WD Elements", 4096 * gib),
            Icon::DiskExternal
        );
        assert_eq!(
            disk_icon(SourceGroup::Disks, true, "Generic SD Card Reader", 0),
            Icon::SdCard
        );
        assert_eq!(
            disk_icon(SourceGroup::Disks, true, "HL-DT-ST DVD-RAM", 0),
            Icon::Optical
        );
        assert_eq!(
            disk_icon(SourceGroup::Disks, true, "Apple iPhone", 0),
            Icon::Phone
        );
        // An unreadable size on removable media is not guessed to be a stick.
        assert_eq!(
            disk_icon(SourceGroup::Disks, true, "Mystery", 0),
            Icon::DiskExternal
        );
    }
}

// ---- width (X2 L3, item 13) ----

/// The narrowest the sidebar is dragged to.
pub const MIN_WIDTH: f32 = 180.;
/// The widest.
pub const MAX_WIDTH: f32 = 420.;
/// The width at the start and after a double click on the handle.
pub const DEFAULT_WIDTH: f32 = 240.;
/// How wide the drag handle's hit area is.
const HANDLE: f32 = 8.;
/// The handle's visible line: its width and its gap to the sheet's edge.
const LINE_WIDTH: f32 = 3.;
const LINE_INSET: f32 = 1.;

/// The saved width: `sidebar.width`, clamped; the default when absent or not a number.
pub fn saved_width(text: Option<&str>) -> f32 {
    text.and_then(|text| text.trim().parse::<f32>().ok())
        .filter(|width| width.is_finite())
        .map_or(DEFAULT_WIDTH, |width| width.clamp(MIN_WIDTH, MAX_WIDTH))
}

/// What a drag of the handle carries.
pub struct ResizeSidebar;

/// The drag shows nothing of its own: the sidebar itself follows the pointer.
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The drag handle on the sidebar's right edge. It sits inside the edge and takes no layout.
pub fn resize_handle(colors: &Colors, layout: gpui::Entity<WindowLayout>) -> Stateful<Div> {
    let line = colors.line;
    div()
        .id("sidebar-resize")
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(gpui::px(HANDLE))
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        // The handle takes the press: a press on it must not reach the sidebar's hold clock,
        // which opened the customizer after 800 ms (y1 item 13).
        .occlude()
        .group("sidebar-resize")
        // The visible line stays on the straight part of the edge, clear of the sheet's rounded
        // corners (y1 item 24); the hit area keeps the full height.
        .child(
            div()
                .absolute()
                .top(radius::sheet())
                .bottom(radius::sheet())
                .right(gpui::px(LINE_INSET))
                .w(gpui::px(LINE_WIDTH))
                .rounded_full()
                .group_hover("sidebar-resize", move |style| style.bg(line.opacity(0.6))),
        )
        .on_drag(ResizeSidebar, |_, _, _, cx| cx.new(|_| NoGhost))
        .on_click(move |event, _, cx| {
            if event.click_count() == 2 {
                layout.update(cx, |layout, cx| {
                    layout.follow_sidebar(DEFAULT_WIDTH, cx);
                    layout.finish_drags(cx);
                });
            }
        })
}

#[cfg(test)]
mod width_tests {
    use super::*;

    #[test]
    fn saved_widths_are_clamped_and_hostile_text_falls_back() {
        assert_eq!(saved_width(None), DEFAULT_WIDTH);
        assert_eq!(saved_width(Some("300")), 300.);
        assert_eq!(saved_width(Some("5")), MIN_WIDTH);
        assert_eq!(saved_width(Some("99999")), MAX_WIDTH);
        assert_eq!(saved_width(Some("NaN")), DEFAULT_WIDTH);
        assert_eq!(saved_width(Some("inf")), DEFAULT_WIDTH);
        assert_eq!(saved_width(Some("wide")), DEFAULT_WIDTH);
    }
}
