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

//! What each context menu holds (`r10-everyday.md` 6.2), as a pure function of what was
//! right-clicked.
//!
//! [`build`] asks nothing but its two arguments, so every menu is tested without a window. The
//! owner of the clicked element fills a [`MenuTarget`] and a [`MenuState`] from the state it
//! already holds, and draws what comes back with `components::menu::Menu`.
//!
//! An item whose feature this build does not have is left out, never greyed ([`BUILT`]). An item
//! that applies but not right now is greyed and carries its reason as its tooltip.
//!
//! The spec's `SourceFacts`, `RowFacts` and `MenuState` also list fields for features that are
//! not built (sizes, trash, paste of files, the last copy destination, view mode, columns,
//! package, alias). They are added with the feature, in the same change that turns its [`BUILT`]
//! field on, so no field here is written and never read.

use gpui::Action;

use crate::components::menu::MenuItem;
use crate::keymap::{context, file_list, host_ops, quick_look, search_field, workspace};
use crate::state::file_clipboard;
use crate::state::order::{SortColumn, SortSpec};
use crate::state::portable;
use crate::state::sources::{RealtimeOffer, SourceId, WriteOffer};
use crate::theme::Icon;

/// Which features this build has. The milestone that builds a feature turns its field on in the
/// same change; an item whose feature is off is left out.
#[derive(Debug, Clone, Copy)]
// Read by `build` once each feature lands; the fields are the spec's list.
#[allow(
    dead_code,
    reason = "each field is read by the milestone that turns it on"
)]
pub struct Built {
    /// Properties (R18).
    pub properties: bool,
    /// Copy, move, rename, new folder, Recycle Bin on the host's own filesystem (R8).
    pub host_operations: bool,
    /// The space map (R7).
    pub space_map: bool,
    /// The disk view's Layout mode (R15.2).
    pub layout_mode: bool,
    /// Pins in the sidebar (M8 section 8.4).
    pub pins: bool,
    /// "Open a copy in its app": its copy path needs M5 (decision 37).
    pub open_copy: bool,
    /// Trash rows (R17a).
    pub trash_rows: bool,
    /// "Show original" for aliases and links (R17a).
    pub show_original: bool,
    /// View, "Show hidden items" and "Show housekeeping files" in the folder menu (R16); the
    /// list honours both settings. "Folders first" is not read yet.
    pub visibility_toggles: bool,
    /// "Copy to this computer" for rows of a disk Disk Atlas reads (M5 task 7).
    pub copy_to_computer: bool,
}

/// What this build has: only what works today.
pub const BUILT: Built = Built {
    properties: true,
    host_operations: true,
    space_map: true,
    layout_mode: true,
    pins: false,
    open_copy: false,
    trash_rows: true,
    show_original: true,
    visibility_toggles: true,
    copy_to_computer: true,
};

/// The place a menu was opened in. Filled by the caller from `Sources`.
#[derive(Debug, Clone, Copy)]
pub struct SourceFacts {
    /// `SourceKind::Host`: the only place file operations exist.
    pub host: bool,
    /// One storage of a phone or camera: New folder, Delete and Paste go to the device.
    pub portable: bool,
    /// The storage takes new files and folders.
    pub portable_write: bool,
    /// The storage lets objects be deleted.
    pub portable_delete: bool,
    /// HFS, HFS+ or HFSX: offers "Mac path with colons".
    pub hfs_family: bool,
    /// A folder of this computer where sizes are not measured by themselves: offers
    /// "Calculate size".
    pub sizes_off: bool,
    /// A volume of a disk or image that writing is on for: Rename is offered, and New folder,
    /// Paste and Delete go to the volume as they do on a phone or camera.
    pub writing: bool,
}

/// One selected row.
#[derive(Debug, Clone)]
pub struct RowFacts {
    /// True for a folder (or a link to one).
    pub folder: bool,
    /// A disk image or sparse bundle on the host: "Open in Disk Atlas" comes first.
    pub disk_image: bool,
    /// A package shown as one item: Quick Look and "Show package contents" in place of "Open".
    pub package: bool,
    /// A symbolic link or a classic alias: "Show original" (R17.5).
    pub original: bool,
    /// A picture the system can use as a desktop background.
    pub picture: bool,
    /// The Finder label colour, 0 for none.
    pub label: u8,
    /// An archive file on the host: the name of the folder "Extract to" makes.
    pub archive: Option<String>,
}

/// What a disk heading or a failed whole-disk row offers.
#[derive(Debug, Clone)]
pub struct DiskFacts {
    /// A disk image: its path is a file, and Explorer can show it.
    pub image: bool,
    /// The disk has something to show (a first volume, or the whole-disk source).
    pub can_show: bool,
    /// Reading it needs administrator rights, and the app can ask for them.
    pub can_ask_permission: bool,
    /// A removable, optical or USB disk: it can be ejected.
    pub can_eject: bool,
    /// An optical drive with no disc: its tray can be closed.
    pub can_close_tray: bool,
    /// What writing offers on this row: only a blank disc in a burner has one (it has no volume
    /// row, so its disk row carries Enable writing).
    pub write: Option<WriteOffer>,
}

/// What a volume row offers.
#[derive(Debug, Clone)]
pub struct VolumeFacts {
    /// The volume lies in a disk image.
    #[allow(
        dead_code,
        reason = "\"Show in folder\" for an image reads it once the path field can go to a host folder"
    )]
    pub image: bool,
    /// The volume can be browsed (so it can be searched).
    pub browsable: bool,
    /// What the menu offers for writing to it; `None` for a place that is not a volume of a disk
    /// or image.
    pub write: Option<WriteOffer>,
    /// The volume is encrypted: locked ("Unlock…") or unlocked here ("Lock", Y4 C6).
    pub lock: Option<LockOffer>,
    /// The volume keeps files on a realtime device (XFS, Y5 L3): what can be that device.
    pub realtime: Option<RealtimeOffer>,
}

/// "Realtime device": the volume's realtime files are read from the volume `device`.
#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = realtime, no_json)]
pub struct UseRealtimeDevice {
    /// The volume that is the device.
    pub device: SourceId,
}

/// Stands behind the greyed "Realtime device" row, which is never run.
#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = realtime, no_json)]
struct NoRealtimeDevice;

/// What the menu offers for an encrypted volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockOffer {
    /// The volume is locked: ask for its password.
    Unlock,
    /// The volume was unlocked here: lock it again.
    Lock,
    /// The volume holds data no format recognises: it may be a VeraCrypt volume, which has no signature.
    OpenAsVeraCrypt,
    /// As [`Self::OpenAsVeraCrypt`] on a partition of a disk with a map: a system-encrypted drive is possible too.
    OpenAsVeraCryptOrSystem,
}

/// What was right-clicked. [`build`] is a pure function of this and a [`MenuState`].
#[derive(Debug, Clone)]
pub enum MenuTarget {
    /// One or more rows of the file list. `rows` holds the selected rows in display order, at
    /// most `MAX_ROW_FACTS` of them: enough to tell one from several and to look at the first.
    Rows {
        source: SourceFacts,
        rows: Vec<RowFacts>,
        in_search: bool,
        /// The archive name the one-click Compress makes, without its ending.
        compress_name: String,
    },
    /// Empty space in the list.
    Folder {
        source: SourceFacts,
        in_search: bool,
    },
    /// The column header.
    ColumnHeader {
        in_search: bool,
        resource_fork: bool,
    },
    /// A disk heading, or a disk that could not be opened.
    SidebarDisk(DiskFacts),
    /// A volume row (of a disk or of an image).
    SidebarVolume(VolumeFacts),
    /// A place on this computer.
    SidebarPlace,
    /// A pinned folder: where it stands among the pins, so Move up and Move down are offered only
    /// where they can act.
    SidebarPin { first: bool, last: bool },
    /// A cloud or app place.
    SidebarCloud,
    /// The heading of the pinned section.
    SidebarPins,
    /// Any other heading of the sidebar.
    SidebarHeading,
    /// A breadcrumb segment. The current folder's segment has nowhere to go.
    Crumb { current: bool },
    /// The search field.
    TextField { has_selection: bool },
}

/// The most rows a [`MenuTarget::Rows`] carries.
pub const MAX_ROW_FACTS: usize = 64;

/// The state a menu reads besides its target.
#[derive(Debug, Clone, Copy)]
pub struct MenuState {
    /// What this build has; read by an item once its feature lands.
    #[allow(
        dead_code,
        reason = "read by the first menu item that waits on a feature"
    )]
    pub built: Built,
    /// The clipboard holds text.
    pub can_paste: bool,
    /// The list's current sort.
    pub sort: SortSpec,
    /// The remembered items of a copy or cut can be pasted into the folder shown.
    pub can_paste_files: bool,
    /// The `show_hidden` setting, for the View menu.
    pub show_hidden: bool,
    /// The `show_system_items` setting, for the View menu.
    pub show_system: bool,
    /// The user's hidden sidebar items are shown, dimmed (View menu).
    pub show_sidebar_hidden: bool,
    /// The layout shown in the main area, for the View menu's checkmark.
    pub mode: Option<crate::state::view::ViewMode>,
    /// The `show_system_volumes` setting, for the View menu.
    pub show_system_volumes: bool,
    /// The window shows search results or the Recycle Bin, which have no Columns view.
    pub columns_unavailable: bool,
}

/// The menu of `target`. Groups are separated by one separator; an empty group leaves none. An
/// empty result means nothing to show: the owner opens no menu.
pub fn build(target: &MenuTarget, state: &MenuState) -> Vec<MenuItem> {
    let groups = match target {
        MenuTarget::Rows {
            source,
            rows,
            in_search,
            compress_name,
        } => rows_menu(source, rows, *in_search, compress_name, state),
        MenuTarget::Folder { source, in_search } => folder_menu(source, *in_search, state),
        MenuTarget::ColumnHeader {
            in_search,
            resource_fork,
        } => vec![sort_items(state, *in_search, *resource_fork, *in_search)],
        MenuTarget::SidebarDisk(facts) => disk_menu(facts, state),
        MenuTarget::SidebarVolume(facts) => volume_menu(facts, state),
        MenuTarget::SidebarPlace => vec![
            vec![MenuItem::action("Open", context::Open).icon(Icon::Open)],
            customize_sidebar_group(),
            properties_group(state, context::Properties),
        ],
        MenuTarget::SidebarPin { first, last } => vec![
            vec![MenuItem::action("Open", context::Open).icon(Icon::Open)],
            {
                let gate = |item: MenuItem, blocked: bool| {
                    if blocked {
                        item.disabled("Already there")
                    } else {
                        item
                    }
                };
                vec![
                    gate(
                        MenuItem::action("Move up", context::MovePinUp).icon(Icon::ChevronUp),
                        *first,
                    ),
                    gate(
                        MenuItem::action("Move down", context::MovePinDown).icon(Icon::ChevronDown),
                        *last,
                    ),
                    MenuItem::action("Unpin from sidebar", context::Unpin).icon(Icon::Unpin),
                    MenuItem::action("Restore default pins", context::RestorePins)
                        .icon(Icon::Refresh),
                ]
            },
            customize_sidebar_group(),
        ],
        MenuTarget::SidebarPins => vec![
            vec![
                MenuItem::action("Restore default pins", context::RestorePins).icon(Icon::Refresh),
            ],
            vec![
                MenuItem::action("Customize sidebar\u{2026}", context::CustomizeSidebar)
                    .icon(Icon::Settings),
            ],
        ],
        MenuTarget::SidebarHeading => vec![vec![
            MenuItem::action("Customize sidebar\u{2026}", context::CustomizeSidebar)
                .icon(Icon::Settings),
        ]],
        MenuTarget::SidebarCloud => {
            vec![
                vec![MenuItem::action("Open", context::Open).icon(Icon::Open)],
                customize_sidebar_group(),
            ]
        }
        MenuTarget::Crumb { current } => vec![
            if *current {
                Vec::new()
            } else {
                vec![MenuItem::action("Open", context::Open).icon(Icon::Open)]
            },
            vec![MenuItem::action("Copy as path", context::CopyFolderPath).icon(Icon::CopyPath)],
            properties_group(state, context::Properties),
        ],
        MenuTarget::TextField { has_selection } => text_menu(*has_selection, state),
    };
    join(groups)
}

/// "Customize sidebar...", the one item every sidebar menu carries (X4 L3).
fn customize_sidebar_group() -> Vec<MenuItem> {
    vec![
        MenuItem::action("Customize sidebar\u{2026}", context::CustomizeSidebar)
            .icon(Icon::Settings),
    ]
}

/// The last group of a menu: Properties, with the action its owner handles. Empty when this build
/// has no Properties window.
fn properties_group(state: &MenuState, action: impl gpui::Action) -> Vec<MenuItem> {
    if state.built.properties {
        vec![MenuItem::action("Properties", action).icon(Icon::Properties)]
    } else {
        Vec::new()
    }
}

/// The groups with one separator between neighbours, none at the ends, none for an empty group.
fn join(groups: Vec<Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut out = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !out.is_empty() {
            out.push(MenuItem::Separator);
        }
        out.extend(group);
    }
    out
}

fn rows_menu(
    source: &SourceFacts,
    rows: &[RowFacts],
    in_search: bool,
    compress_name: &str,
    state: &MenuState,
) -> Vec<Vec<MenuItem>> {
    if rows.is_empty() {
        return Vec::new();
    }
    let single = rows.len() == 1;
    let first = rows.first();
    // A search hit on the host is a file of this computer (its path is the index's), so the items
    // for host files apply; the few that need the folder shown stay off in search.
    let on_host = source.host;

    // The icon row: the everyday actions of the host's own files.
    let mut actions = Vec::new();
    if on_host && state.built.host_operations {
        actions.push(MenuItem::icon_button(Icon::Cut, "Cut", host_ops::CutItems));
        actions.push(MenuItem::icon_button(
            Icon::Copy,
            "Copy",
            host_ops::CopyItems,
        ));
        if single {
            actions.push(MenuItem::icon_button(
                Icon::Rename,
                "Rename",
                host_ops::Rename,
            ));
        }
        actions.push(MenuItem::icon_button(Icon::Share, "Share", context::Share));
        actions.push(MenuItem::icon_button(
            Icon::Delete,
            "Delete",
            host_ops::MoveToTrash,
        ));
    } else if state.built.host_operations {
        // Elsewhere, and on a search hit, there is Copy. A disk shows Cut greyed and says why;
        // a phone or camera has none.
        let cut = MenuItem::icon_button(Icon::Cut, "Cut", host_ops::CutItems);
        if source.host {
            actions.push(cut);
        } else if !source.portable {
            actions.push(cut.disabled(file_clipboard::READ_ONLY));
        }
        actions.push(MenuItem::icon_button(
            Icon::Copy,
            "Copy",
            host_ops::CopyItems,
        ));
    }

    // A storage of a phone or camera: only Delete, which always asks (there is no undo there). A
    // volume writing is on for also renames.
    let mut device = Vec::new();
    if source.writing && single && !in_search {
        device.push(MenuItem::action("Rename", host_ops::Rename).icon(Icon::Rename));
    }
    if source.portable && !in_search {
        let delete = MenuItem::action("Delete", host_ops::MoveToTrash).icon(Icon::Delete);
        device.push(if source.portable_delete {
            delete
        } else {
            delete.disabled(portable::READ_ONLY_DELETE)
        });
    }

    let mut open = Vec::new();
    if single && let Some(row) = first {
        if on_host && row.disk_image {
            open.push(
                MenuItem::action("Open in Disk Atlas", context::OpenInDiskAtlas).icon(Icon::Open),
            );
        }
        if row.package {
            open.push(MenuItem::action("Quick Look", quick_look::Toggle).icon(Icon::QuickLook));
            if !in_search {
                open.push(
                    MenuItem::action("Show package contents", file_list::ShowPackageContents)
                        .icon(Icon::FolderOpen),
                );
            }
        } else if row.folder {
            open.push(MenuItem::action("Open", file_list::Open).icon(Icon::Open));
        } else if on_host {
            open.push(MenuItem::action("Open", file_list::OpenInApp).icon(Icon::Open));
            open.push(MenuItem::action("Open with", context::OpenWith).icon(Icon::OpenWith));
        }
        if !row.folder && !row.package {
            open.push(MenuItem::action("Quick Look", quick_look::Toggle).icon(Icon::QuickLook));
        }
        if row.original && !in_search && state.built.show_original {
            open.push(
                MenuItem::action("Show original", file_list::ShowOriginal).icon(Icon::FolderOpen),
            );
        }
        if in_search {
            open.push(
                MenuItem::action("Show in its folder", file_list::ShowInFolder)
                    .icon(Icon::FolderOpen),
            );
        }
    }

    // Copy as path is top level; the shortcut column shows the key the keymap binds, if any.
    let mut copy = vec![
        MenuItem::action(
            if single {
                "Copy as path"
            } else {
                "Copy as paths"
            },
            context::CopyPath,
        )
        .icon(Icon::CopyPath),
    ];
    // Out of a disk Disk Atlas reads, onto this computer. A search hit on a disk is a row of the
    // volume, so it copies too; on the host the operation is R8's.
    if !source.host && state.built.copy_to_computer {
        copy.push(
            MenuItem::action("Copy to this computer", workspace::CopyToComputer).icon(Icon::CopyTo),
        );
    }

    let mut place = Vec::new();
    if single && !in_search && source.host && first.is_some_and(|row| row.folder) {
        place.push(MenuItem::action("Pin to sidebar", context::PinFolder).icon(Icon::Pin));
    }
    // Where sizes are off (the setting, or a network drive), a folder is measured when asked.
    if source.sizes_off && !in_search && rows.iter().any(|row| row.folder && !row.original) {
        place.push(MenuItem::action("Calculate size", workspace::CalculateSize).icon(Icon::Drive));
    }
    // The map and the disk view show the folder shown: a search hit is not in it.
    if single && !in_search {
        if state.built.space_map {
            place.push(
                MenuItem::action("Show on the space map", workspace::ShowSpaceMap).icon(Icon::Sort),
            );
        }
        // Only where Disk Atlas reads the disk itself: a host file's pieces are not known.
        if state.built.layout_mode && !source.host && first.is_some_and(|row| !row.folder) {
            place.push(
                MenuItem::action("Show where it is on the disk", workspace::ShowOnDisk)
                    .icon(Icon::Drive),
            );
        }
    }
    // Hop sends host files to a paired device; the folder or file itself, as it is on disk.
    if on_host && !in_search && state.built.host_operations {
        place.push(
            MenuItem::action("Send with Hop\u{2026}", context::SendWithHop).icon(Icon::Share),
        );
    }
    if single && on_host && first.is_some_and(|row| row.picture) {
        place.push(
            MenuItem::action("Set as desktop background", context::SetWallpaper)
                .icon(Icon::Wallpaper),
        );
    }

    // Disk Atlas's own labels, ZIP and rotation: host files only (spec 3.10, 3.3).
    if on_host && !in_search && state.built.host_operations {
        place.push(label_submenu(rows));
        // Archives first: the extract items, with the folder the second one makes.
        let archives: Vec<&str> = rows
            .iter()
            .filter_map(|row| row.archive.as_deref())
            .collect();
        if archives.len() == rows.len() {
            place.push(MenuItem::action("Extract here", context::ExtractHere).icon(Icon::CopyTo));
            let to_folder = match archives.as_slice() {
                [only] => format!("Extract to \u{201c}{only}/\u{201d}"),
                _ => "Extract each to its own folder".to_owned(),
            };
            place.push(MenuItem::action(to_folder, context::ExtractToFolder).icon(Icon::CopyTo));
            place.push(
                MenuItem::action("Extract to\u{2026}", context::ExtractTo).icon(Icon::CopyTo),
            );
        }
        place.push(
            MenuItem::action(
                format!("Compress to \u{201c}{compress_name}.zip\u{201d}"),
                context::Compress,
            )
            .icon(Icon::Compress),
        );
        place.push(
            MenuItem::action("Compress\u{2026}", context::CompressDialog).icon(Icon::Compress),
        );
        if single && first.is_some_and(|row| row.picture) {
            place.push(MenuItem::action("Rotate left", context::RotateLeft).icon(Icon::RotateLeft));
            place.push(
                MenuItem::action("Rotate right", context::RotateRight).icon(Icon::RotateRight),
            );
        }
    }

    // Names and the Mac forms: rarely needed, so one level down.
    let mut more = vec![MenuItem::action(
        if single { "Copy name" } else { "Copy names" },
        context::CopyName,
    )];
    let host_only = "Only for files on this computer";
    let gate = |item: MenuItem, ok: bool, why: &'static str| {
        if ok { item } else { item.disabled(why) }
    };
    let host_ok = on_host && state.built.host_operations;
    more.push(gate(
        MenuItem::action(
            if single {
                "Copy path in quotes"
            } else {
                "Copy paths in quotes"
            },
            context::CopyPathQuoted,
        ),
        on_host,
        host_only,
    ));
    more.push(gate(
        MenuItem::action("Duplicate", context::Duplicate),
        host_ok,
        host_only,
    ));
    more.push(gate(
        MenuItem::action("Open in terminal", context::OpenTerminal),
        on_host,
        host_only,
    ));
    more.push(gate(
        MenuItem::action("Checksum\u{2026}", context::ChecksumItem),
        single && first.is_some_and(|row| !row.folder),
        "Pick one file",
    ));
    more.push(gate(
        MenuItem::action("Hide or show", context::ToggleHidden),
        host_ok,
        host_only,
    ));
    more.push(gate(
        MenuItem::action("Select all of this kind", context::SelectSameKind),
        single && !in_search,
        "Pick one item",
    ));
    if source.hfs_family {
        more.push(MenuItem::action(
            if single {
                "Copy Mac path"
            } else {
                "Copy Mac paths"
            },
            context::CopyMacPath,
        ));
    }
    // A search hit's node is a number in the index, not one of the volume's.
    if !source.host && !in_search {
        more.push(MenuItem::action(
            if single {
                "Copy node id"
            } else {
                "Copy node ids"
            },
            context::CopyNodeId,
        ));
    }
    // The file list's menus use the workspace action: it reads the selection itself, which search
    // hits and several rows need.
    vec![
        actions,
        device,
        open,
        copy,
        place,
        vec![MenuItem::submenu("More", more).icon(Icon::More)],
        properties_group(state, workspace::Properties),
    ]
}

/// The Label entry: the seven colours in the Finder's order, then Clear. (A row of dots needs a
/// menu row that draws colour; a submenu with named rows reads the same and works by keyboard.)
fn label_submenu(rows: &[RowFacts]) -> MenuItem {
    use crate::state::labels::{MENU_ORDER, name as label_name};
    // The label every selected row has, if they agree.
    let shared = rows
        .first()
        .map(|row| row.label)
        .filter(|&label| rows.iter().all(|row| row.label == label));
    let mut items: Vec<MenuItem> = MENU_ORDER
        .iter()
        .map(|&colour| {
            let name = label_name(colour);
            match colour {
                6 => MenuItem::action(name, context::LabelRed),
                7 => MenuItem::action(name, context::LabelOrange),
                5 => MenuItem::action(name, context::LabelYellow),
                2 => MenuItem::action(name, context::LabelGreen),
                4 => MenuItem::action(name, context::LabelBlue),
                3 => MenuItem::action(name, context::LabelPurple),
                _ => MenuItem::action(name, context::LabelGray),
            }
            .dot(crate::theme::colors::label_colour(colour).unwrap_or_default())
            .checked(shared == Some(colour))
        })
        .collect();
    items.push(MenuItem::Separator);
    items.push(MenuItem::action("Clear label", context::ClearLabel).icon(Icon::CloseSmall));
    MenuItem::submenu("Label", items).icon(Icon::Label)
}

fn folder_menu(source: &SourceFacts, in_search: bool, state: &MenuState) -> Vec<Vec<MenuItem>> {
    let sort = MenuItem::submenu("Sort by", sort_items(state, in_search, false, in_search))
        .icon(Icon::Sort);
    let mut folder = Vec::new();
    // A search result list is not a folder: there is nothing to read again or to copy a path of.
    if !in_search {
        folder.push(MenuItem::action("Refresh", workspace::Refresh).icon(Icon::Refresh));
        folder.push(MenuItem::action("Copy as path", context::CopyFolderPath).icon(Icon::CopyPath));
        if source.host {
            folder.push(
                MenuItem::action("Pin to sidebar", context::PinCurrentFolder).icon(Icon::Pin),
            );
        }
    }
    let mut host = Vec::new();
    if source.host && !in_search && state.built.host_operations {
        host.push(MenuItem::action("New folder", host_ops::NewFolder).icon(Icon::NewFolder));
        if state.can_paste_files {
            host.push(MenuItem::action("Paste", host_ops::PasteItems).icon(Icon::Paste));
        }
    }
    if source.portable && !in_search {
        let new_folder = MenuItem::action("New folder", host_ops::NewFolder).icon(Icon::NewFolder);
        host.push(if source.portable_write {
            new_folder
        } else {
            new_folder.disabled(portable::READ_ONLY_WRITE)
        });
        if state.can_paste_files {
            let paste = MenuItem::action("Paste", host_ops::PasteItems).icon(Icon::Paste);
            host.push(if source.portable_write {
                paste
            } else {
                paste.disabled(portable::READ_ONLY_WRITE)
            });
        }
    }
    // A disk, image or archive takes nothing: Paste stays, and says why.
    if !source.host && !source.portable && !in_search && state.can_paste_files {
        host.push(
            MenuItem::action("Paste", host_ops::PasteItems)
                .icon(Icon::Paste)
                .disabled(file_clipboard::READ_ONLY),
        );
    }
    let mut first = Vec::new();
    let view = view_items(state);
    if !view.is_empty() {
        first.push(MenuItem::submenu("View", view).icon(Icon::Sidebar));
    }
    first.push(sort);
    vec![
        first,
        host,
        folder,
        properties_group(state, workspace::Properties),
    ]
}

/// The View entries: layouts and the two visibility toggles. Shared by the folder menu and the
/// command bar.
pub fn view_items(state: &MenuState) -> Vec<MenuItem> {
    let mut view = Vec::new();
    if state.built.space_map {
        use crate::state::view::ViewMode;
        let on = |m| state.mode == Some(m);
        view.push(MenuItem::action("List", workspace::ShowList).checked(on(ViewMode::List)));
        view.push(MenuItem::action("Icons", workspace::ShowIcons).checked(on(ViewMode::Icons)));
        let columns =
            MenuItem::action("Columns", workspace::ShowColumns).checked(on(ViewMode::Columns));
        view.push(if state.columns_unavailable {
            columns.disabled("Search results and the Recycle Bin show Details")
        } else {
            columns
        });
        view.push(
            MenuItem::action("Space map", workspace::ShowSpaceMap).checked(on(ViewMode::SpaceMap)),
        );
    }
    if state.built.visibility_toggles {
        if !view.is_empty() {
            view.push(MenuItem::Separator);
        }
        view.push(
            MenuItem::action("Show hidden items", workspace::ToggleHidden)
                .checked(state.show_hidden),
        );
        view.push(
            MenuItem::action("Show housekeeping files", workspace::ToggleSystemItems)
                .checked(state.show_system),
        );
    }
    if !view.is_empty() {
        view.push(MenuItem::Separator);
    }
    view.push(
        MenuItem::action("Show hidden sidebar items", workspace::ToggleHiddenSidebar)
            .checked(state.show_sidebar_hidden),
    );
    view.push(
        MenuItem::action("Show system volumes", workspace::ToggleSystemVolumes)
            .checked(state.show_system_volumes),
    );
    view
}

/// The columns to sort by and the direction, with the current ones checked. `relevance` adds the
/// two columns only search results have.
pub fn sort_items(
    state: &MenuState,
    relevance: bool,
    resource_fork: bool,
    folder_column: bool,
) -> Vec<MenuItem> {
    let SortSpec {
        column,
        descending,
        folders_first,
    } = state.sort;
    fn by(label: &'static str, on: bool, action: impl gpui::Action) -> MenuItem {
        MenuItem::action(label, action).checked(on)
    }
    let mut out = Vec::new();
    if relevance {
        out.push(by(
            "Relevance",
            column == SortColumn::Relevance,
            context::SortByRelevance,
        ));
    }
    out.push(by("Name", column == SortColumn::Name, context::SortByName));
    if folder_column {
        out.push(by(
            "Folder",
            column == SortColumn::Folder,
            context::SortByFolder,
        ));
    }
    out.push(by(
        "Modified",
        column == SortColumn::Modified,
        context::SortByModified,
    ));
    out.push(by("Size", column == SortColumn::Size, context::SortBySize));
    if resource_fork {
        out.push(by(
            "Resource fork",
            column == SortColumn::ResourceFork,
            context::SortByResourceFork,
        ));
    }
    out.push(by("Kind", column == SortColumn::Kind, context::SortByKind));
    out.push(MenuItem::Separator);
    out.push(MenuItem::action("Ascending", context::SortAscending).checked(!descending));
    out.push(MenuItem::action("Descending", context::SortDescending).checked(descending));
    out.push(MenuItem::Separator);
    out.push(MenuItem::action("Folders first", context::SortFoldersFirst).checked(folders_first));
    out
}

fn disk_menu(facts: &DiskFacts, state: &MenuState) -> Vec<Vec<MenuItem>> {
    let mut group = Vec::new();
    if facts.can_show {
        group.push(MenuItem::action("Show this disk", context::Open).icon(Icon::Open));
    }
    if facts.can_ask_permission {
        group.push(
            MenuItem::action("Allow reading disks", context::AllowReadingDisks).icon(Icon::Warning),
        );
    }
    if facts.can_eject {
        group.push(MenuItem::action("Eject", context::EjectDisk).icon(Icon::Eject));
    }
    if facts.can_close_tray {
        group.push(MenuItem::action("Close tray", context::CloseTray).icon(Icon::Drive));
    }
    group.push(
        MenuItem::action(
            if facts.image {
                "Copy as path"
            } else {
                "Copy device path"
            },
            context::CopyDevicePath,
        )
        .icon(Icon::CopyPath),
    );
    let mut write = Vec::new();
    match &facts.write {
        Some(WriteOffer::Enable) => write.push(
            MenuItem::action("Enable writing\u{2026}", context::EnableWriting).icon(Icon::Warning),
        ),
        Some(WriteOffer::Blocked(why)) => write.push(
            MenuItem::action("Enable writing\u{2026}", context::EnableWriting)
                .icon(Icon::Warning)
                .disabled(why.clone()),
        ),
        Some(WriteOffer::TurnOff) => write
            .push(MenuItem::action("Turn writing off", context::TurnWritingOff).icon(Icon::Check)),
        None => {}
    }
    vec![
        group,
        write,
        customize_sidebar_group(),
        properties_group(state, context::Properties),
    ]
}

fn realtime_item(offer: &RealtimeOffer) -> MenuItem {
    const LABEL: &str = "Realtime device";
    if offer.devices.is_empty() {
        return MenuItem::action(LABEL, NoRealtimeDevice)
            .disabled("Open or connect the realtime device first");
    }
    let devices = offer.devices.iter().map(|(device, name)| {
        let item = MenuItem::action(name.clone(), UseRealtimeDevice { device: *device });
        if offer.current == Some(*device) {
            item.icon(Icon::Check)
        } else {
            item
        }
    });
    MenuItem::submenu(LABEL, devices.collect())
}

fn volume_menu(facts: &VolumeFacts, state: &MenuState) -> Vec<Vec<MenuItem>> {
    let mut group = vec![MenuItem::action("Open", context::Open).icon(Icon::Open)];
    if facts.browsable {
        group
            .push(MenuItem::action("Search this volume", context::SearchVolume).icon(Icon::Search));
    }
    // No lock glyph exists yet (lane U draws one: `lane-u.md`), so these two carry none.
    match facts.lock {
        Some(LockOffer::Unlock) => {
            group.push(MenuItem::action("Unlock\u{2026}", context::UnlockVolume))
        }
        Some(LockOffer::Lock) => group.push(MenuItem::action("Lock", context::LockVolume)),
        Some(LockOffer::OpenAsVeraCrypt) => group.push(MenuItem::action(
            "Open as VeraCrypt volume\u{2026}",
            context::OpenAsVeraCrypt,
        )),
        Some(LockOffer::OpenAsVeraCryptOrSystem) => {
            group.push(MenuItem::action(
                "Open as VeraCrypt volume\u{2026}",
                context::OpenAsVeraCrypt,
            ));
            group.push(MenuItem::action(
                "Open as VeraCrypt system volume\u{2026}",
                context::OpenAsVeraCryptSystem,
            ));
        }
        None => {}
    }
    if let Some(offer) = &facts.realtime {
        group.push(realtime_item(offer));
    }
    let mut write = Vec::new();
    match &facts.write {
        Some(WriteOffer::Enable) => write.push(
            MenuItem::action("Enable writing\u{2026}", context::EnableWriting).icon(Icon::Warning),
        ),
        Some(WriteOffer::Blocked(why)) => write.push(
            MenuItem::action("Enable writing\u{2026}", context::EnableWriting)
                .icon(Icon::Warning)
                .disabled(why.clone()),
        ),
        Some(WriteOffer::TurnOff) => write
            .push(MenuItem::action("Turn writing off", context::TurnWritingOff).icon(Icon::Check)),
        None => {}
    }
    vec![
        group,
        write,
        customize_sidebar_group(),
        properties_group(state, context::Properties),
    ]
}

fn text_menu(has_selection: bool, state: &MenuState) -> Vec<Vec<MenuItem>> {
    let needs_selection = |item: MenuItem| {
        if has_selection {
            item
        } else {
            item.disabled("Nothing selected")
        }
    };
    let paste = MenuItem::action("Paste", search_field::Paste);
    let paste = if state.can_paste {
        paste
    } else {
        paste.disabled("Nothing to paste")
    };
    vec![
        vec![
            needs_selection(MenuItem::action("Cut", search_field::Cut)),
            needs_selection(MenuItem::action("Copy", search_field::Copy)),
            paste,
        ],
        vec![MenuItem::action("Select all", search_field::SelectAll)],
    ]
}

#[cfg(test)]
mod tests {
    use crate::components::menu::Enabled;

    use super::*;

    const STATE: MenuState = MenuState {
        built: BUILT,
        can_paste: true,
        sort: SortSpec {
            column: SortColumn::Name,
            descending: false,
            folders_first: false,
        },
        can_paste_files: false,
        show_hidden: false,
        show_system: false,
        show_sidebar_hidden: false,
        mode: None,
        show_system_volumes: false,
        columns_unavailable: false,
    };

    fn source(host: bool, hfs: bool) -> SourceFacts {
        SourceFacts {
            host,
            portable: false,
            portable_write: false,
            portable_delete: false,
            hfs_family: hfs,
            writing: false,
            sizes_off: false,
        }
    }

    fn file(_name: &str) -> RowFacts {
        RowFacts {
            folder: false,
            disk_image: false,
            package: false,
            original: false,
            picture: false,
            label: 0,
            archive: None,
        }
    }

    fn folder(_name: &str) -> RowFacts {
        RowFacts {
            folder: true,
            ..file("")
        }
    }

    /// One line per item: the label, `*` when checked, `(off: reason)` when greyed, `>` and the
    /// nested lines for a submenu, `-` for a separator.
    fn lines(items: &[MenuItem]) -> Vec<String> {
        let mut out = Vec::new();
        for item in items {
            match item {
                MenuItem::Separator => out.push("-".into()),
                MenuItem::IconButton { tip, .. } => out.push(format!("[{tip}]")),
                MenuItem::Action {
                    label,
                    checked,
                    enabled,
                    ..
                } => {
                    let mut line = label.to_string();
                    if *checked == Some(true) {
                        line.push('*');
                    }
                    if let Enabled::No { reason } = enabled {
                        line.push_str(&format!(" (off: {reason})"));
                    }
                    out.push(line);
                }
                MenuItem::Submenu { label, items, .. } => {
                    out.push(format!("{label} >"));
                    out.extend(lines(items).into_iter().map(|line| format!("  {line}")));
                }
            }
        }
        out
    }

    fn menu(target: &MenuTarget) -> Vec<String> {
        lines(&build(target, &STATE))
    }

    fn rows(source: SourceFacts, rows: Vec<RowFacts>, in_search: bool) -> MenuTarget {
        MenuTarget::Rows {
            source,
            rows,
            in_search,
            compress_name: "Name".to_owned(),
        }
    }

    #[test]
    fn calculate_size_is_offered_for_folders_only_where_sizes_are_off() {
        let off = SourceFacts {
            sizes_off: true,
            ..source(true, false)
        };
        let offered = |source, row, in_search| {
            menu(&rows(source, vec![row], in_search)).contains(&"Calculate size".to_owned())
        };
        assert!(offered(off, folder("a"), false));
        assert!(!offered(off, file("a.txt"), false));
        assert!(!offered(off, folder("a"), true));
        assert!(!offered(source(true, false), folder("a"), false));
    }

    #[test]
    fn a_file_on_a_read_only_disk_offers_quick_look_and_copy_as() {
        let got = menu(&rows(source(false, false), vec![file("a.txt")], false));
        assert_eq!(
            got,
            [
                "[Cut]",
                "[Copy]",
                "-",
                "Quick Look",
                "-",
                "Copy as path",
                "Copy to this computer",
                "-",
                "Show on the space map",
                "Show where it is on the disk",
                "-",
                "More >",
                "  Copy name",
                "  Copy path in quotes (off: Only for files on this computer)",
                "  Duplicate (off: Only for files on this computer)",
                "  Open in terminal (off: Only for files on this computer)",
                "  Checksum…",
                "  Hide or show (off: Only for files on this computer)",
                "  Select all of this kind",
                "  Copy node id",
                "-",
                "Properties"
            ]
        );
    }

    #[test]
    fn rows_of_a_disk_copy_to_this_computer_and_rows_of_the_host_do_not() {
        let copy = "Copy to this computer".to_owned();
        // One row, several rows, a folder: all of a disk.
        for rows_of in [
            vec![file("a")],
            vec![file("a"), folder("b")],
            vec![folder("b")],
        ] {
            assert!(menu(&rows(source(false, false), rows_of, false)).contains(&copy));
        }
        // A search hit on a disk is a row of the volume.
        assert!(menu(&rows(source(false, false), vec![file("a")], true)).contains(&copy));
        // The host's own files are R8's to copy.
        assert!(!menu(&rows(source(true, false), vec![file("a")], false)).contains(&copy));
        assert!(!menu(&rows(source(true, false), vec![file("a")], true)).contains(&copy));
        // And it goes when the build does not have it.
        let state = MenuState {
            built: Built {
                copy_to_computer: false,
                ..BUILT
            },
            ..STATE
        };
        let off = lines(&build(
            &rows(source(false, false), vec![file("a")], false),
            &state,
        ));
        assert!(!off.contains(&copy));
    }

    #[test]
    fn cut_on_a_read_only_disk_is_greyed_with_the_reason_and_paste_too() {
        let off = |item: &MenuItem| match item {
            MenuItem::Action {
                label,
                enabled: Enabled::No { reason },
                ..
            } => Some((label.to_string(), reason.to_string())),
            MenuItem::IconButton {
                tip,
                enabled: Enabled::No { reason },
                ..
            } => Some((tip.to_string(), reason.to_string())),
            _ => None,
        };
        let read_only = |name: &str| (name.to_owned(), file_clipboard::READ_ONLY.to_owned());
        let row_items = build(&rows(source(false, false), vec![file("a")], false), &STATE);
        assert!(
            row_items
                .iter()
                .filter_map(off)
                .any(|got| got == read_only("Cut"))
        );
        let state = MenuState {
            can_paste_files: true,
            ..STATE
        };
        let folder_items = build(
            &MenuTarget::Folder {
                source: source(false, false),
                in_search: false,
            },
            &state,
        );
        assert!(
            folder_items
                .iter()
                .filter_map(off)
                .any(|got| got == read_only("Paste"))
        );
    }

    #[test]
    fn a_folder_on_a_read_only_disk_opens_and_has_no_quick_look() {
        let got = menu(&rows(source(false, false), vec![folder("Docs")], false));
        assert_eq!(got[..4], ["[Cut]", "[Copy]", "-", "Open"]);
        assert!(!got.contains(&"Quick Look".to_owned()));
        assert!(!got.iter().any(|l| l.contains("Explorer")));
    }

    #[test]
    fn the_hfs_family_offers_the_mac_path() {
        let got = menu(&rows(source(false, true), vec![file("a")], false));
        assert!(got.contains(&"  Copy Mac path".to_owned()));
        let host = menu(&rows(source(true, false), vec![file("a")], false));
        assert!(!host.iter().any(|l| l.contains("Mac path")));
    }

    #[test]
    fn a_host_file_has_the_action_row_opens_with_and_never_names_a_file_manager() {
        let got = menu(&rows(source(true, false), vec![file("a.txt")], false));
        assert_eq!(
            got,
            [
                "[Cut]",
                "[Copy]",
                "[Rename]",
                "[Share]",
                "[Delete]",
                "-",
                "Open",
                "Open with",
                "Quick Look",
                "-",
                "Copy as path",
                "-",
                "Show on the space map",
                "Send with Hop…",
                "Label >",
                "  Red",
                "  Orange",
                "  Yellow",
                "  Green",
                "  Blue",
                "  Purple",
                "  Gray",
                "  -",
                "  Clear label",
                "Compress to “Name.zip”",
                "Compress…",
                "-",
                "More >",
                "  Copy name",
                "  Copy path in quotes",
                "  Duplicate",
                "  Open in terminal",
                "  Checksum…",
                "  Hide or show",
                "  Select all of this kind",
                "-",
                "Properties"
            ]
        );
        // Several rows have no Rename; a picture can become the background.
        let several = menu(&rows(
            source(true, false),
            vec![file("a"), file("b")],
            false,
        ));
        assert!(!several.contains(&"[Rename]".to_owned()));
        let picture = RowFacts {
            picture: true,
            ..file("a.png")
        };
        let got = menu(&rows(source(true, false), vec![picture], false));
        assert!(got.contains(&"Set as desktop background".to_owned()));
        assert!(!got.iter().any(|l| l.contains("Explorer")));
    }

    #[test]
    fn a_package_offers_quick_look_and_its_contents_not_open() {
        let package = RowFacts {
            package: true,
            ..folder("Thing.app")
        };
        let got = menu(&rows(source(true, false), vec![package], false));
        assert_eq!(&got[6..8], ["Quick Look", "Show package contents"]);
        assert!(!got.contains(&"Open".to_string()));
    }

    #[test]
    fn a_disk_image_on_the_host_opens_in_disk_atlas_first() {
        let image = RowFacts {
            disk_image: true,
            ..file("a.dmg")
        };
        let got = menu(&rows(source(true, false), vec![image.clone()], false));
        assert_eq!(got[6], "Open in Disk Atlas");
        // Not on a disk Disk Atlas reads, where the image is not a file of this computer.
        let disk = menu(&rows(source(false, true), vec![image], false));
        assert!(!disk.contains(&"Open in Disk Atlas".to_owned()));
    }

    #[test]
    fn several_rows_have_no_open_and_plural_copy_labels() {
        let got = menu(&rows(
            source(true, true),
            vec![file("a"), folder("b")],
            false,
        ));
        assert_eq!(
            got,
            [
                "[Cut]",
                "[Copy]",
                "[Share]",
                "[Delete]",
                "-",
                "Copy as paths",
                "-",
                "Send with Hop…",
                "Label >",
                "  Red",
                "  Orange",
                "  Yellow",
                "  Green",
                "  Blue",
                "  Purple",
                "  Gray",
                "  -",
                "  Clear label",
                "Compress to “Name.zip”",
                "Compress…",
                "-",
                "More >",
                "  Copy names",
                "  Copy paths in quotes",
                "  Duplicate",
                "  Open in terminal",
                "  Checksum… (off: Pick one file)",
                "  Hide or show",
                "  Select all of this kind (off: Pick one item)",
                "  Copy Mac paths",
                "-",
                "Properties"
            ]
        );
    }

    #[test]
    fn a_search_hit_on_the_host_has_the_host_items_and_shows_itself_in_its_folder() {
        let got = menu(&rows(source(true, false), vec![file("a.txt")], true));
        assert_eq!(
            got,
            [
                "[Cut]",
                "[Copy]",
                "[Rename]",
                "[Share]",
                "[Delete]",
                "-",
                "Open",
                "Open with",
                "Quick Look",
                "Show in its folder",
                "-",
                "Copy as path",
                "-",
                "More >",
                "  Copy name",
                "  Copy path in quotes",
                "  Duplicate",
                "  Open in terminal",
                "  Checksum…",
                "  Hide or show",
                "  Select all of this kind (off: Pick one item)",
                "-",
                "Properties"
            ]
        );
        let disk = menu(&rows(source(false, false), vec![file("a")], true));
        assert!(!disk.iter().any(|l| l.contains("Node id")));
    }

    #[test]
    fn nothing_is_offered_for_a_feature_that_is_not_built() {
        let all: Vec<String> = [
            rows(source(true, true), vec![file("a")], false),
            MenuTarget::Folder {
                source: source(true, true),
                in_search: false,
            },
            MenuTarget::SidebarPlace,
        ]
        .iter()
        .flat_map(menu)
        .collect();
        for word in ["Paste", "Recycle", "Show original", "Open a copy"] {
            assert!(
                !all.iter().any(|line| line.contains(word)),
                "{word} must be left out"
            );
        }
    }

    #[test]
    fn empty_space_in_a_folder_sorts_refreshes_and_copies_its_path() {
        let got = menu(&MenuTarget::Folder {
            source: source(true, false),
            in_search: false,
        });
        assert_eq!(
            got,
            [
                "View >",
                "  List",
                "  Icons",
                "  Columns",
                "  Space map",
                "  -",
                "  Show hidden items",
                "  Show housekeeping files",
                "  -",
                "  Show hidden sidebar items",
                "  Show system volumes",
                "Sort by >",
                "  Name*",
                "  Modified",
                "  Size",
                "  Kind",
                "  -",
                "  Ascending*",
                "  Descending",
                "  -",
                "  Folders first",
                "-",
                "New folder",
                "-",
                "Refresh",
                "Copy as path",
                "Pin to sidebar",
                "-",
                "Properties"
            ]
        );
        let disk = menu(&MenuTarget::Folder {
            source: source(false, true),
            in_search: false,
        });
        assert!(!disk.iter().any(|l| l.contains("Explorer")));
    }

    #[test]
    fn the_view_menu_checks_the_switches_that_are_on() {
        let mut state = STATE;
        state.show_hidden = true;
        let got = lines(&build(
            &MenuTarget::Folder {
                source: source(false, true),
                in_search: false,
            },
            &state,
        ));
        assert_eq!(
            &got[..8],
            [
                "View >",
                "  List",
                "  Icons",
                "  Columns",
                "  Space map",
                "  -",
                "  Show hidden items*",
                "  Show housekeeping files"
            ]
        );
    }

    #[test]
    fn empty_space_in_results_only_sorts() {
        let got = menu(&MenuTarget::Folder {
            source: source(true, false),
            in_search: true,
        });
        assert_eq!(got[0], "View >");
        assert_eq!(got[11], "Sort by >");
        assert_eq!(got[12], "  Relevance");
        assert!(!got.contains(&"Refresh".to_owned()));
        assert!(got.contains(&"  Folder".to_owned()));
    }

    #[test]
    fn the_current_sort_is_checked() {
        let mut state = STATE;
        state.sort = SortSpec {
            column: SortColumn::Size,
            descending: true,
            ..SortSpec::default()
        };
        let got = lines(&build(
            &MenuTarget::ColumnHeader {
                in_search: false,
                resource_fork: true,
            },
            &state,
        ));
        assert_eq!(
            got,
            [
                "Name",
                "Modified",
                "Size*",
                "Resource fork",
                "Kind",
                "-",
                "Ascending",
                "Descending*",
                "-",
                "Folders first"
            ]
        );
    }

    #[test]
    fn disks_volumes_and_places() {
        let disk = menu(&MenuTarget::SidebarDisk(DiskFacts {
            image: false,
            can_show: true,
            can_ask_permission: true,
            can_eject: false,
            can_close_tray: false,
            write: None,
        }));
        assert_eq!(
            disk,
            [
                "Show this disk",
                "Allow reading disks",
                "Copy device path",
                "-",
                "Customize sidebar\u{2026}",
                "-",
                "Properties"
            ]
        );
        let image = menu(&MenuTarget::SidebarDisk(DiskFacts {
            image: true,
            can_show: true,
            can_ask_permission: false,
            can_eject: false,
            can_close_tray: false,
            write: None,
        }));
        assert_eq!(
            image,
            [
                "Show this disk",
                "Copy as path",
                "-",
                "Customize sidebar\u{2026}",
                "-",
                "Properties"
            ]
        );
        let volume = menu(&MenuTarget::SidebarVolume(VolumeFacts {
            image: false,
            browsable: true,
            write: None,
            lock: None,
            realtime: None,
        }));
        assert_eq!(
            volume,
            [
                "Open",
                "Search this volume",
                "-",
                "Customize sidebar\u{2026}",
                "-",
                "Properties"
            ]
        );
        let unreadable = menu(&MenuTarget::SidebarVolume(VolumeFacts {
            image: true,
            browsable: false,
            write: None,
            lock: None,
            realtime: None,
        }));
        assert_eq!(
            unreadable,
            ["Open", "-", "Customize sidebar\u{2026}", "-", "Properties"]
        );
        assert_eq!(
            menu(&MenuTarget::SidebarPlace),
            ["Open", "-", "Customize sidebar\u{2026}", "-", "Properties"]
        );
    }

    #[test]
    fn a_volume_with_a_realtime_section_lists_what_can_be_the_device() {
        let volume = |devices: Vec<(SourceId, gpui::SharedString)>| {
            menu(&MenuTarget::SidebarVolume(VolumeFacts {
                image: true,
                browsable: true,
                write: None,
                lock: None,
                realtime: Some(RealtimeOffer {
                    devices,
                    current: None,
                }),
            }))
        };
        let holds = |lines: &[String], text: &str| lines.iter().any(|line| line.contains(text));
        let none = volume(Vec::new());
        assert!(
            holds(&none, "Realtime device (off: Open or connect"),
            "{none:?}"
        );
        let one = volume(vec![(SourceId::for_test(7), "rt.img (64 MB)".into())]);
        assert!(holds(&one, "rt.img (64 MB)"), "{one:?}");
        assert!(!holds(&one, "(off:"), "{one:?}");
    }

    #[test]
    fn a_crumb_offers_open_unless_it_is_the_current_folder() {
        assert_eq!(
            menu(&MenuTarget::Crumb { current: false }),
            ["Open", "-", "Copy as path", "-", "Properties"]
        );
        assert_eq!(
            menu(&MenuTarget::Crumb { current: true }),
            ["Copy as path", "-", "Properties"]
        );
    }

    #[test]
    fn every_menu_ends_with_properties_but_the_column_header_and_the_text_field() {
        let disk = |image, can_show, can_ask_permission| {
            MenuTarget::SidebarDisk(DiskFacts {
                image,
                can_show,
                can_ask_permission,
                can_eject: false,
                can_close_tray: false,
                write: None,
            })
        };
        let volume = |image, browsable| {
            MenuTarget::SidebarVolume(VolumeFacts {
                image,
                browsable,
                write: None,
                lock: None,
                realtime: None,
            })
        };
        let targets = [
            rows(source(false, false), vec![file("a")], false),
            rows(source(false, true), vec![folder("a"), file("b")], false),
            rows(source(true, false), vec![file("a")], true),
            MenuTarget::Folder {
                source: source(true, false),
                in_search: false,
            },
            MenuTarget::Folder {
                source: source(false, true),
                in_search: true,
            },
            disk(false, true, true),
            disk(true, false, false),
            volume(false, true),
            // An "other partition": a volume the app cannot browse.
            volume(false, false),
            MenuTarget::SidebarPlace,
            MenuTarget::Crumb { current: false },
            MenuTarget::Crumb { current: true },
        ];
        for target in &targets {
            let got = menu(target);
            assert_eq!(
                got.last().map(String::as_str),
                Some("Properties"),
                "{target:?}"
            );
            assert_eq!(got[got.len() - 2], "-", "{target:?}");
        }
        for target in [
            MenuTarget::ColumnHeader {
                in_search: false,
                resource_fork: false,
            },
            MenuTarget::TextField {
                has_selection: true,
            },
        ] {
            assert!(!menu(&target).iter().any(|line| line == "Properties"));
        }
    }

    #[test]
    fn no_rows_means_no_menu_and_a_build_without_properties_leaves_it_out() {
        assert!(menu(&rows(source(true, false), Vec::new(), false)).is_empty());
        let mut state = STATE;
        state.built.properties = false;
        let got = lines(&build(&MenuTarget::Crumb { current: true }, &state));
        assert_eq!(got, ["Copy as path"]);
    }

    #[test]
    fn a_text_field_greys_what_does_not_apply_and_says_why() {
        let mut state = STATE;
        state.can_paste = false;
        let got = lines(&build(
            &MenuTarget::TextField {
                has_selection: false,
            },
            &state,
        ));
        assert_eq!(
            got,
            [
                "Cut (off: Nothing selected)",
                "Copy (off: Nothing selected)",
                "Paste (off: Nothing to paste)",
                "-",
                "Select all"
            ]
        );
        let got = menu(&MenuTarget::TextField {
            has_selection: true,
        });
        assert_eq!(got[..3], ["Cut", "Copy", "Paste"]);
    }

    #[test]
    fn no_empty_menu_has_a_separator_and_none_starts_or_ends_with_one() {
        let targets = [
            MenuTarget::SidebarPlace,
            MenuTarget::Crumb { current: true },
            MenuTarget::SidebarDisk(DiskFacts {
                image: false,
                can_show: false,
                can_ask_permission: false,
                can_eject: false,
                can_close_tray: false,
                write: None,
            }),
            rows(source(false, false), Vec::new(), false),
        ];
        for target in &targets {
            let got = menu(target);
            assert_ne!(got.first().map(String::as_str), Some("-"));
            assert_ne!(got.last().map(String::as_str), Some("-"));
        }
    }

    #[test]
    fn an_encrypted_volume_menu_offers_unlock_or_lock() {
        let volume = |lock| {
            menu(&MenuTarget::SidebarVolume(VolumeFacts {
                image: true,
                browsable: true,
                write: None,
                lock,
                realtime: None,
            }))
        };
        assert!(volume(Some(LockOffer::Unlock)).contains(&"Unlock\u{2026}".to_owned()));
        assert!(volume(Some(LockOffer::Lock)).contains(&"Lock".to_owned()));
        let plain = volume(None);
        assert!(
            !plain.contains(&"Lock".to_owned()) && !plain.contains(&"Unlock\u{2026}".to_owned())
        );
    }

    #[test]
    fn a_volume_menu_offers_writing_and_says_why_not() {
        let volume = |write| {
            menu(&MenuTarget::SidebarVolume(VolumeFacts {
                image: true,
                browsable: true,
                write,
                lock: None,
                realtime: None,
            }))
        };
        assert!(volume(Some(WriteOffer::Enable)).contains(&"Enable writing\u{2026}".to_owned()));
        assert!(volume(Some(WriteOffer::TurnOff)).contains(&"Turn writing off".to_owned()));
        let blocked = volume(Some(WriteOffer::Blocked(
            "Allow access to disks first".into(),
        )));
        assert!(
            blocked
                .contains(&"Enable writing\u{2026} (off: Allow access to disks first)".to_owned())
        );
        assert!(!volume(None).iter().any(|line| line.contains("writing")));
    }

    #[test]
    fn rows_of_a_volume_under_write_offer_rename_and_delete() {
        let writing = SourceFacts {
            portable: true,
            portable_write: true,
            portable_delete: true,
            writing: true,
            ..source(false, true)
        };
        let one = menu(&rows(writing, vec![file("a")], false));
        assert!(one.contains(&"Rename".to_owned()));
        assert!(one.contains(&"Delete".to_owned()));
        let several = menu(&rows(writing, vec![file("a"), file("b")], false));
        assert!(!several.contains(&"Rename".to_owned()));
        assert!(several.contains(&"Delete".to_owned()));
        // A phone has no Rename.
        let phone = SourceFacts {
            writing: false,
            ..writing
        };
        assert!(!menu(&rows(phone, vec![file("a")], false)).contains(&"Rename".to_owned()));
    }

    #[test]
    fn a_phone_menu_offers_only_its_three_actions_and_greys_what_the_storage_refuses() {
        let phone = |write, delete| SourceFacts {
            portable: true,
            portable_write: write,
            portable_delete: delete,
            ..source(false, false)
        };
        let state = MenuState {
            can_paste_files: true,
            ..STATE
        };
        let folder_lines = |facts| {
            lines(&build(
                &MenuTarget::Folder {
                    source: facts,
                    in_search: false,
                },
                &state,
            ))
        };
        let writable = folder_lines(phone(true, true));
        assert!(writable.contains(&"New folder".to_owned()));
        assert!(writable.contains(&"Paste".to_owned()));
        let read_only = folder_lines(phone(false, false));
        assert!(read_only.contains(&format!("New folder (off: {})", portable::READ_ONLY_WRITE)));
        assert!(read_only.contains(&format!("Paste (off: {})", portable::READ_ONLY_WRITE)));
        // Deleting only: the rows menu has Delete on, the folder menu still greys New folder.
        let rows = menu(&rows(phone(false, true), vec![file("a")], false));
        assert!(rows.contains(&"Delete".to_owned()));
        assert!(!rows.iter().any(|line| line.starts_with("[Cut]")));
    }
}
