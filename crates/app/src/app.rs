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

//! The root view: creates the state entities and the views, and lays them out.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Global, IntoElement, MouseButton,
    MouseDownEvent, NavigationDirection, PathPromptOptions, PromptLevel, Render, Subscription,
    Window, WindowHandle, div, prelude::*,
};

mod tab_carry;
mod tabs;
#[cfg(feature = "test-driver")]
mod test_driver;
pub(crate) use tabs::TabSnapshot;

use crate::components::{
    details::Details,
    disk_strip::DiskStrip,
    picker_bar::PickerBar,
    search_field::{SearchField, SearchFieldEvent},
    sidebar::{Sidebar, SidebarDrop},
    statusbar::StatusBar,
    storage_bar::StorageBar,
    tab_strip::{TabDrop, TabItem, TabRequest, TabStrip},
    titlebar::TitleBar,
    toolbar::FilterRow,
};
use crate::keymap::workspace::{
    CalculateSize, CopyToComputer, EditPath, EjectDisk, FocusNext, FocusPrev, GoBack, GoForward,
    GoUp, LeaveSearch, NewWindow, OpenImage, OpenImageFolder, OpenLogConsole, OpenSettings,
    Properties, Refresh, Search as FocusSearch, ShowColumns, ShowIcons, ShowList, ShowOnDisk,
    ShowSpaceMap, ToggleDetails, ToggleFullscreen, ToggleHidden, ToggleHiddenSidebar,
    ToggleSystemItems, ToggleSystemVolumes,
};
use crate::keymap::{context, file_list, pick, quick_look};
use crate::state::settings::{SettingValue, Settings};
use crate::state::window_layout::WindowLayout;
use crate::state::{
    goto,
    index_store::IndexStore,
    listing::{Listing, Motion},
    navigation::{Location, Navigation},
    properties::{Ask, PropertiesEnv, PropertiesWindows, ask_for_selection},
    quick_look::{QuickLook, Tab},
    search::{Search, SearchEvent},
    sizes::{HostTrees, Sizes},
    sources::{SourceKind, Sources, SourcesEvent},
    space_map::SpaceMap,
    strip::Strip,
    transfers::{Selection as CopySelection, Transfers},
    view::{ViewMode, ViewState},
};
use crate::theme::{
    Theme, fonts,
    motion::{self, Disclosure},
    scale::{elevation, radius, text},
};
use crate::views::disk_view::DiskView;
use crate::views::explorer::Explorer;
use crate::views::preview::QuickLookWindow;
use crate::views::space_map::SpaceMapView;

/// What every main window of the process shares: the open disks, devices and chunk cache, and the
/// one copy queue. Made at app start ([`init_shared`]) so a resident process with no window keeps
/// its indexes; a workspace made without it (a test) makes it. The rest (navigation, listing,
/// selection, views) is per window.
#[derive(Clone)]
struct Shared {
    sources: Entity<Sources>,
    /// The search indexes: two windows searching one place share one index.
    index_store: Entity<IndexStore>,
    /// The host's folder sizes: one tree per drive for the life of the process, so a window
    /// opened later finds the numbers and the drive is not walked again.
    host_trees: Entity<HostTrees>,
    transfers: Entity<Transfers>,
}

impl Global for Shared {}

impl Shared {
    fn get_or_create(cx: &mut App) -> Self {
        if let Some(shared) = cx.try_global::<Self>() {
            return shared.clone();
        }
        let sources = cx.new(Sources::new);
        let transfers = cx.new(|cx: &mut Context<Transfers>| {
            // A queued move looks again at what is open when it starts.
            cx.observe(&sources, |transfers, sources, cx| {
                let disks = sources.read(cx).disks();
                transfers.set_open_paths(disks.iter().map(|disk| disk.path.clone()).collect());
            })
            .detach();
            Transfers::new()
        });
        sources.update(cx, |sources, _| sources.watch_transfers(&transfers));
        crate::views::transfers_window::watch(&transfers, cx);
        crate::state::file_clipboard::init(&sources, &transfers, cx);
        // Hop (Y5 H3). A test workspace without settings has none.
        if cx.has_global::<crate::state::settings::Settings>() {
            crate::state::hop::Hop::init(transfers.clone(), cx);
        }
        let shared = Self {
            index_store: cx.new(|cx| IndexStore::new(sources.clone(), cx)),
            host_trees: cx.new(|cx| HostTrees::new(sources.clone(), cx)),
            sources,
            transfers,
        };
        cx.set_global(shared.clone());
        // The storage model scans nothing until the Storage page asks.
        let storage = cx.new(|cx| {
            crate::state::storage_scan::StorageScan::new(
                shared.sources.clone(),
                shared.host_trees.clone(),
                shared.index_store.clone(),
                cx,
            )
        });
        cx.set_global(crate::state::storage_scan::SharedStorage(storage));
        shared
    }
}

/// Makes what every window shares, once, at app start, after the settings are loaded.
pub fn init_shared(cx: &mut App) {
    Shared::get_or_create(cx);
}

/// What the window is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The explorer.
    Normal,
    /// The file picker (`disk-atlas --pick`): the command bar gives way to the picker bar, and
    /// the window's answer is the process's.
    Picker,
}

/// What closing a window runs: asks about a copy still running, else closes it. True lets the
/// system close the window.
type CloseGuard = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

/// The window's root view.
pub struct Workspace {
    mode: Mode,
    /// The picker's bottom bar; only in [`Mode::Picker`].
    picker_bar: Option<Entity<PickerBar>>,
    sources: Entity<Sources>,
    navigation: Entity<Navigation>,
    listing: Entity<Listing>,
    search: Entity<Search>,
    sizes: Entity<Sizes>,
    search_field: Entity<SearchField>,
    titlebar: Entity<TitleBar>,
    /// The window's tabs; the views hold the active one's state (`tabs.rs`).
    tabs: crate::state::tabs::Tabs<tabs::TabSnapshot>,
    tab_strip: Entity<TabStrip>,
    /// The tab being dragged between windows, while one is.
    carry: Option<tab_carry::Carry>,
    /// What the window's close button runs; closing the last tab runs it too.
    close_guard: CloseGuard,
    /// The tabs ejects have parked at Home: the disk, the tab and what it showed.
    parked: Vec<(
        std::path::PathBuf,
        crate::state::tabs::TabId,
        tabs::TabSnapshot,
    )>,
    /// `atlas search <text> --in <folder>`: the search starts once the folder is shown.
    command_search: Option<(std::path::PathBuf, String)>,
    sidebar: Entity<Sidebar>,
    storage_bar: Entity<StorageBar>,
    explorer: Entity<Explorer>,
    view_state: Entity<ViewState>,
    map_view: Entity<SpaceMapView>,
    disk_view: Entity<DiskView>,
    recycle_view: Entity<crate::views::recycle_bin::RecycleBinView>,
    statusbar: Entity<StatusBar>,
    /// The transfer queue every window shares: copies, moves, extracts and compresses.
    transfers: Entity<Transfers>,
    details: Entity<Details>,
    details_visible: bool,
    /// This window's layout (Y2 L1): widths, the preview's state, the hidden-item switches and the
    /// disk bar's expansion. Changes are saved as defaults for windows opened later.
    layout: Entity<WindowLayout>,
    /// The details pane opening or closing (`r1-redesign.md` 2.2); `None` at rest.
    details_motion: Option<Disclosure>,
    quick_look: Entity<QuickLook>,
    /// The shared pictures of files; an eject lets go of the disk's.
    thumbnails: Entity<crate::state::thumbnails::Thumbnails>,
    /// The preview column of the Columns view is on, so Quick Look makes the peek for it.
    columns_peek: bool,
    /// Quick Look's own window, open while `quick_look` is.
    quick_look_window: QuickLookWindow,
    /// This window, to close Quick Look through it when its window goes by itself.
    main: Option<WindowHandle<Workspace>>,
    /// The command palette while it is open, with what held the focus before it.
    palette: Option<OpenPalette>,
    _subscriptions: Vec<Subscription>,
}

/// An open command palette (Y5 Q3).
struct OpenPalette {
    view: Entity<crate::components::palette::Palette>,
    /// The element that had the focus; the chosen command runs there, as if typed there.
    before: Option<FocusHandle>,
    _subscription: Subscription,
}

impl Workspace {
    /// Creates the state entities and the views.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Shared {
            sources,
            index_store,
            host_trees,
            transfers,
        } = Shared::get_or_create(cx);
        let navigation = cx.new(|_| Navigation::new());
        sources.update(cx, |sources, _| sources.track_navigation(&navigation));
        let layout = cx.new(|cx| WindowLayout::current(cx));
        let listing = cx.new(|cx| Listing::new(navigation.clone(), sources.clone(), cx));
        listing.update(cx, |listing, cx| listing.follow_layout(layout.clone(), cx));
        // A new window starts with the sort the last window chose (Y2 L1).
        let start_sort = layout.read(cx).start_sort();
        listing.update(cx, |listing, cx| listing.set_sort(start_sort, cx));
        // Search and Sizes are per window for now: they hold this window's query and listing (P7
        // splits the index store out).
        let search = cx.new(|cx| {
            Search::new(
                index_store.clone(),
                sources.clone(),
                navigation.clone(),
                listing.clone(),
                cx,
            )
        });
        search.update(cx, |search, cx| search.follow_layout(layout.clone(), cx));
        let sizes = cx.new(|cx| {
            Sizes::new(
                sources.clone(),
                search.clone(),
                listing.clone(),
                host_trees.clone(),
                cx,
            )
        });
        // The Properties windows read these; every menu and key that opens one finds them here.
        PropertiesWindows::install(
            PropertiesEnv::new(
                sources.clone(),
                sizes.clone(),
                search.clone(),
                navigation.clone(),
                transfers.clone(),
            ),
            cx,
        );

        let search_field =
            cx.new(|cx| SearchField::new(search.clone(), listing.clone(), navigation.clone(), cx));
        let view_state = cx.new(|cx| ViewState::new(sources.clone(), navigation.clone(), cx));
        let start_mode = layout.read(cx).start_mode();
        if start_mode != ViewMode::List {
            view_state.update(cx, |view, cx| view.set_mode(start_mode, cx));
        }
        let tab_strip = cx.new(|_| TabStrip::new());
        tab_strip.update(cx, |strip, cx| {
            strip.set_items(
                vec![TabItem {
                    id: crate::state::tabs::TabId(0),
                    title: "New tab".into(),
                    active: true,
                    icon: None,
                    drop: None,
                }],
                cx,
            );
        });
        let titlebar = cx.new(|cx| {
            TitleBar::new(
                navigation.clone(),
                sources.clone(),
                search_field.clone(),
                tab_strip.clone(),
                view_state.clone(),
                window,
                cx,
            )
        });
        let sidebar = cx.new(|cx| {
            Sidebar::new(
                sources.clone(),
                navigation.clone(),
                view_state.clone(),
                search.clone(),
                window,
                cx,
            )
        });
        let space_map = cx.new(|cx| {
            SpaceMap::new(
                sources.clone(),
                navigation.clone(),
                search.clone(),
                sizes.clone(),
                listing.clone(),
                view_state.clone(),
                cx,
            )
        });
        let map_view = cx.new(|cx| SpaceMapView::new(space_map.clone(), view_state.clone(), cx));
        let disk_view =
            cx.new(|cx| DiskView::new(sources.clone(), view_state.clone(), map_view.clone(), cx));
        let recycle_view = cx.new(|cx| {
            crate::views::recycle_bin::RecycleBinView::new(view_state.clone(), sources.clone(), cx)
        });
        let strip =
            cx.new(|cx| Strip::new(sources.clone(), navigation.clone(), listing.clone(), cx));
        let disk_strip =
            cx.new(|cx| DiskStrip::new(strip, sources.clone(), navigation.clone(), cx));
        let storage_bar = cx.new(|cx| {
            StorageBar::new(
                sources.clone(),
                navigation.clone(),
                sizes.clone(),
                search.clone(),
                listing.clone(),
                view_state.clone(),
                disk_strip,
                layout.clone(),
                cx,
            )
        });
        let filter_row = cx.new(|cx| FilterRow::new(search.clone(), window, cx));
        let thumbnails = cx.new(|_| crate::state::thumbnails::Thumbnails::new());
        let explorer = cx.new(|cx| {
            Explorer::new(
                listing.clone(),
                view_state.clone(),
                thumbnails.clone(),
                search.clone(),
                filter_row.clone(),
                transfers.clone(),
                layout.clone(),
                window,
                cx,
            )
        });
        let list = explorer.focus_handle(cx);
        sidebar.update(cx, |sidebar, _| sidebar.set_list_focus(list));
        let statusbar = cx.new(|cx| {
            StatusBar::new(
                listing.clone(),
                view_state.clone(),
                search.clone(),
                transfers.clone(),
                thumbnails.clone(),
                window,
                cx,
            )
        });
        let quick_look = cx.new(|cx| QuickLook::new(listing.clone(), cx));
        let details =
            cx.new(|cx| Details::new(listing.clone(), quick_look.clone(), transfers.clone(), cx));
        let sources_of_listing = listing.read(cx).sources().clone();
        let close_guard =
            confirm_quit_while_copying(transfers.clone(), sources_of_listing, window, cx);
        // The details pane opens as the saved default says, and its preview well follows the
        // selection.
        let details_visible = layout.read(cx).details_open();
        quick_look.update(cx, |quick_look, cx| {
            quick_look.set_peek(details_visible, None, cx)
        });
        explorer.update(cx, |explorer, _| {
            explorer.details_shown = details_visible;
            explorer.set_preview(details.clone());
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&layout, |_, _, cx| cx.notify()));
        // A closed window takes its folder out of the shell's window list.
        #[cfg(windows)]
        {
            let owner = cx.entity_id().as_u64();
            subscriptions.push(cx.on_release(move |_, _| {
                crate::platform::shell_window::show(owner, None);
            }));
        }

        // A password question for something the window has left goes (Y5 D1). At the time this
        // runs, a click that goes to a locked volume and asks has done both.
        subscriptions.push(cx.observe(&navigation, |this, navigation, cx| {
            if let Some(here) = navigation.read(cx).current().cloned() {
                let window = this.main.map(|main| main.window_id());
                let from = navigation.entity_id();
                this.sources.update(cx, |sources, cx| {
                    sources.window_moved(window, from, &here, cx);
                });
            }
        }));
        subscriptions.push(cx.on_release(|this, cx| {
            if let Some(window) = this.main.map(|main| main.window_id()) {
                this.sources
                    .update(cx, |sources, cx| sources.window_closed(window, cx));
            }
        }));

        // The last folder shown on the host is what "Last location" opens at (X3 Z13).
        subscriptions.push(cx.observe(&navigation, |this, navigation, cx| {
            // A file dialog opened by another program is not where the user last was.
            if crate::picker::active().is_some() {
                return;
            }
            this.save_session_tabs(cx);
            let here = navigation.read(cx).current().cloned();
            let path = here.and_then(|here| this.sources.read(cx).host_path_of(&here));
            // The shell's window list names the folder this window shows (Show in folder, Y5 S4).
            #[cfg(windows)]
            crate::platform::shell_window::show(cx.entity_id().as_u64(), path.clone());
            this.run_command_search(path.as_deref(), cx);
        }));

        let pictures = thumbnails.clone();
        let ejected_pictures = thumbnails.clone();
        subscriptions.push(cx.subscribe(
            &sources,
            move |this, sources, event: &SourcesEvent, cx| {
                // Every tab's history follows a disk that went or was mounted again.
                if matches!(
                    event,
                    SourcesEvent::Replaced { .. }
                        | SourcesEvent::Removed(_)
                        | SourcesEvent::WritingChanged
                ) {
                    this.refresh_tabs(cx);
                }
                match event {
                    // Open the first source that can be browsed as soon as there is one, so the
                    // app never starts on a disk it cannot read.
                    SourcesEvent::Changed => this.show_first_source(cx),
                    // A disk read through the helper replaced the one that needed permission: if
                    // that one is showing, show the replacement.
                    SourcesEvent::Replaced { old, new } => {
                        let showing = this
                            .navigation
                            .read(cx)
                            .current()
                            .is_some_and(|here| old.contains(&here.source()));
                        let to = new.and_then(|id| sources.read(cx).source(id).map(Location::root));
                        if let (true, Some(to)) = (showing, to) {
                            // The same source under a new filesystem (an unlocked volume) keeps
                            // its place; another one is gone to.
                            this.navigation.update(cx, |navigation, cx| {
                                if old.contains(&to.source()) {
                                    navigation.replace_root(&to, cx);
                                } else {
                                    navigation.navigate(to, cx);
                                }
                            });
                        }
                    }
                    // Unplugged: each window's listing shows "Disconnected" by itself.
                    SourcesEvent::Removed(_) => {}
                    // The search index of the volume is the index store's business.
                    SourcesEvent::VolumeWritten(_) => {}
                    SourcesEvent::Reread(id) => {
                        pictures.update(cx, |pictures, cx| pictures.forget(*id, cx));
                    }
                    // Each explorer follows this itself (its toolbar).
                    SourcesEvent::WritingChanged => {}
                    // Followed below, where there is a window to close.
                    SourcesEvent::Eject(_) => {}
                    // A line about ejecting: the footer shows it (every window says the same).
                    SourcesEvent::Notice { text, failed } => {
                        let (text, failed) = (text.clone(), *failed);
                        this.transfers.update(cx, |transfers, cx| {
                            transfers.post_device_notice(text, failed, cx);
                        });
                    }
                    // An image the user opened: show it.
                    SourcesEvent::Selected(id) => {
                        // The sources are shared: only the window the user is in follows.
                        if this.is_background_window(cx) {
                            return;
                        }
                        let to = sources.read(cx).source(*id).map(Location::root);
                        if let Some(to) = to {
                            this.navigation
                                .update(cx, |navigation, cx| navigation.navigate(to, cx));
                        }
                        // An encrypted image asks for its password as it opens.
                        sources.update(cx, |sources, cx| sources.ask_unlock(*id, cx));
                    }
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &sources,
            window,
            |this, _, event: &SourcesEvent, window, cx| {
                if let SourcesEvent::Eject(step) = event {
                    this.eject_step(step, window, cx);
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &tab_strip,
            window,
            |this, _, request: &TabRequest, window, cx| this.tab_request(*request, window, cx),
        ));
        // A drag dropped on a tab header or a volume's sidebar row goes into that folder, run
        // by this window's explorer.
        subscriptions.push(cx.subscribe_in(
            &tab_strip,
            window,
            |this, _, drop: &TabDrop, window, cx| {
                let Some(at) = this.drop_folder_of(drop.id, cx) else {
                    return;
                };
                let payload = drop.payload.clone();
                this.explorer.update(cx, |explorer, cx| {
                    explorer.drop_onto(payload, &at, window, cx);
                });
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &sidebar,
            window,
            |this, _, drop: &SidebarDrop, window, cx| {
                let payload = drop.payload.clone();
                this.explorer.update(cx, |explorer, cx| {
                    explorer.drop_onto(payload, &drop.at, window, cx);
                });
            },
        ));
        // The strip names each tab by the folder it shows.
        subscriptions.push(cx.observe(&navigation, |this, _, cx| this.sync_tabs(cx)));

        // A right press on a space map region opens the explorer's item menu for that item.
        subscriptions.push(cx.subscribe_in(
            &map_view,
            window,
            |this, _, request: &crate::views::space_map::ContextRequest, window, cx| {
                this.explorer.update(cx, |explorer, cx| {
                    explorer.menu_for_name(&request.name, request.at, window, cx);
                });
            },
        ));
        // The explorer owns the menus; in the map mode its changes must reach this view's draw.
        subscriptions.push(cx.observe(&explorer, |this, _, cx| {
            if this.view_state.read(cx).mode() == ViewMode::SpaceMap {
                cx.notify();
            }
            // The preview column needs the peek the Details pane asks Quick Look for.
            let columns = this.explorer.read(cx).columns_drawn(cx);
            if columns != this.columns_peek {
                this.columns_peek = columns;
                // The preview column is the Details pane: it follows the Preview button.
                let want = this.details_visible;
                this.quick_look
                    .update(cx, |quick_look, cx| quick_look.set_peek(want, None, cx));
                cx.notify();
            }
        }));

        subscriptions.push(cx.subscribe_in(
            &search_field,
            window,
            |this, _, event: &SearchFieldEvent, window, cx| match event {
                SearchFieldEvent::Edited(text) => {
                    let text = text.clone();
                    this.search.update(cx, |search, cx| {
                        if !search.is_active() {
                            search.activate(cx);
                        }
                        search.set_text(text, cx);
                    });
                }
                SearchFieldEvent::Escape => {
                    let searching = this.search.read(cx).is_active();
                    if searching || !this.search_field.read(cx).is_empty() {
                        this.leave_search(cx);
                    } else {
                        window.focus(&this.explorer.focus_handle(cx));
                    }
                }
                SearchFieldEvent::ToList => {
                    window.focus(&this.explorer.focus_handle(cx));
                    this.listing.update(cx, |listing, cx| {
                        if !listing.is_empty() {
                            listing.move_cursor(Motion::First, false, cx);
                        }
                    });
                }
            },
        ));
        // A navigation ends the search from underneath the field: it must not keep stale text.
        subscriptions.push(cx.subscribe(&search, |this, search, _: &SearchEvent, cx| {
            // A tab showing results takes no drop. Nothing to save: every settings write brings
            // an index event back here.
            this.draw_tabs(cx);
            if !search.read(cx).is_active() && !this.search_field.read(cx).is_empty() {
                this.search_field
                    .update(cx, |field, cx| field.set_text("", cx));
            }
        }));

        // Quick Look is a window of its own: it opens and closes with the shared state...
        subscriptions.push(cx.observe(&quick_look, |this, quick_look, cx| {
            this.quick_look_window.sync(&quick_look, cx);
        }));
        // ... and when it goes some other way (its close button, Escape, Ctrl+W, Alt+F4) the
        // state is closed too. The callback may run inside an update of this view, so the work
        // waits for the end of it.
        let workspace = cx.weak_entity();
        subscriptions.push(cx.on_window_closed(move |cx| {
            let workspace = workspace.clone();
            cx.defer(move |cx| {
                let main = workspace
                    .update(cx, |workspace, cx| {
                        workspace
                            .quick_look_window
                            .vanished(cx)
                            .then_some(workspace.main)
                            .flatten()
                    })
                    .ok()
                    .flatten();
                if let Some(main) = main {
                    main.update(cx, |workspace, window, cx| {
                        workspace.close_quick_look(window, cx);
                        crate::platform::raise(window);
                    })
                    .ok();
                }
            });
        }));

        // The window in use was closed: the one that takes its place saves where it is, whether
        // or not the system activates it.
        let this = cx.weak_entity();
        subscriptions.push(App::on_window_closed(cx, move |cx| {
            // Deferred: a window this view closes itself (Quick Look) is reported from inside
            // its update.
            let this = this.clone();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| this.save_session_tabs(cx)).ok();
            });
        }));
        // Coming back to the window: a volume that changed meanwhile is read again, and the
        // system's reduced-motion setting is asked for again.
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                // This is now the main window Properties and the aux windows answer to.
                crate::views::aux_window::activate_main(cx, window.window_handle());
                // "Last location" follows the window in use.
                this.save_session_tabs(cx);
                PropertiesWindows::install(
                    PropertiesEnv::new(
                        this.sources.clone(),
                        this.sizes.clone(),
                        this.search.clone(),
                        this.navigation.clone(),
                        this.transfers.clone(),
                    ),
                    cx,
                );
                this.sizes.update(cx, |sizes, cx| sizes.recheck(cx));
                motion::refresh_system(cx);
                // Another program may have copied files meanwhile: Paste is drawn again.
                this.explorer.update(cx, |_, cx| cx.notify());
            }
        }));

        subscriptions.push(cx.observe_window_appearance(window, |_, window, cx| {
            crate::theme::apply_setting(window.appearance().into(), cx);
        }));
        // The `theme` setting changes the palette at once.
        subscriptions.push(cx.observe_global_in::<Settings>(window, |_, window, cx| {
            crate::theme::apply_setting(window.appearance().into(), cx);
        }));
        // The theme was installed at startup from the app-level appearance; align it with the
        // window's own.
        crate::theme::apply_setting(window.appearance().into(), cx);

        window.focus(&explorer.focus_handle(cx));

        let mode = if crate::picker::active().is_some() {
            Mode::Picker
        } else {
            Mode::Normal
        };
        // The picker's bar takes the focus itself when it starts in a name field.
        let picker_bar = (mode == Mode::Picker).then(|| {
            cx.new(|cx| PickerBar::new(listing.clone(), explorer.downgrade(), window, cx))
        });

        // Debug builds: DISK_ATLAS_OPEN_IMAGE=<path>[;<path>...] opens disk images at start, so a
        // screenshot run needs no file dialog, and DISK_ATLAS_OPEN_RECYCLE=1 shows the Recycle
        // Bin. Neither enables writing.
        if cfg!(debug_assertions)
            && mode == Mode::Normal
            && let Some(paths) = std::env::var_os("DISK_ATLAS_OPEN_IMAGE")
        {
            for path in std::env::split_paths(&paths) {
                sources.update(cx, |sources, cx| {
                    sources.open_image(path, cx);
                });
            }
        }
        if cfg!(debug_assertions)
            && mode == Mode::Normal
            && std::env::var_os("DISK_ATLAS_OPEN_RECYCLE").is_some()
        {
            view_state.update(cx, |view, cx| view.show_recycle(cx));
        }

        Self {
            mode,
            picker_bar,
            sources,
            navigation,
            listing,
            search,
            sizes,
            search_field,
            titlebar,
            tabs: tabs::first(),
            tab_strip,
            carry: None,
            close_guard,
            parked: Vec::new(),
            command_search: None,
            sidebar,
            storage_bar,
            explorer,
            view_state,
            map_view,
            disk_view,
            recycle_view,
            statusbar,
            transfers,
            details,
            details_visible,
            layout,
            details_motion: None,
            quick_look,
            thumbnails: ejected_pictures,
            columns_peek: false,
            quick_look_window: QuickLookWindow::default(),
            main: window.window_handle().downcast::<Workspace>(),
            palette: None,
            _subscriptions: subscriptions,
        }
    }

    fn go_back(&mut self, _: &GoBack, _: &mut Window, cx: &mut Context<Self>) {
        self.navigation
            .update(cx, |navigation, cx| navigation.go_back(cx));
    }

    fn go_forward(&mut self, _: &GoForward, _: &mut Window, cx: &mut Context<Self>) {
        self.navigation
            .update(cx, |navigation, cx| navigation.go_forward(cx));
    }

    fn go_up(&mut self, _: &GoUp, _: &mut Window, cx: &mut Context<Self>) {
        self.navigation
            .update(cx, |navigation, cx| navigation.go_up(cx));
    }

    /// F5: reads the current folder again.
    /// Ctrl+L and Alt+D: the path becomes a field.
    fn edit_path(&mut self, _: &EditPath, window: &mut Window, cx: &mut Context<Self>) {
        self.titlebar
            .update(cx, |titlebar, cx| titlebar.edit_path(window, cx));
    }

    /// Ctrl+Shift+P: opens the command palette, or closes it when it is open.
    fn toggle_palette(
        &mut self,
        _: &crate::keymap::workspace::CommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        // A name being typed keeps the keys.
        if self.explorer.read(cx).is_renaming() || self.mode == Mode::Picker {
            return;
        }
        let before = window.focused(cx);
        let view = cx.new(crate::components::palette::Palette::new);
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &crate::components::palette::PaletteEvent, window, cx| {
                use crate::components::palette::PaletteEvent;
                let before = this.close_palette(window, cx);
                if let PaletteEvent::Run(id) = event
                    && let Some(command) = crate::state::keybinds::command(id)
                {
                    // Back where the person was, so a list command reaches the list's handlers.
                    // `dispatch_action` reads the focus now and runs on the next turn.
                    if before {
                        window.dispatch_action(command.action(), cx);
                    } else {
                        window.focus(&this.explorer.focus_handle(cx));
                        window.dispatch_action(command.action(), cx);
                    }
                }
            },
        );
        window.focus(&view.focus_handle(cx));
        self.palette = Some(OpenPalette {
            view,
            before,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the palette and gives the focus back. True when the focus went back to where it was.
    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.palette.take() else {
            return false;
        };
        cx.notify();
        match open.before {
            Some(handle) => {
                window.focus(&handle);
                true
            }
            None => false,
        }
    }

    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        self.listing.update(cx, |listing, cx| listing.refresh(cx));
        self.sizes.update(cx, |sizes, cx| sizes.recheck(cx));
    }

    /// Ctrl+Shift+. and the View menu: flips `show_hidden`.
    fn toggle_hidden(&mut self, _: &ToggleHidden, _: &mut Window, cx: &mut Context<Self>) {
        self.layout.update(cx, |layout, cx| {
            let write = layout.flip_hidden();
            layout.save(write, cx);
        });
    }

    /// Ctrl+1: the folder as a list.
    fn show_list(&mut self, _: &ShowList, window: &mut Window, cx: &mut Context<Self>) {
        self.view_state
            .update(cx, |view, cx| view.set_mode(ViewMode::List, cx));
        self.remember_mode(ViewMode::List, cx);
        window.focus(&self.explorer.focus_handle(cx));
    }

    /// Ctrl+2: the folder as icons. The explorer draws both, so it keeps the focus.
    fn show_icons(&mut self, _: &ShowIcons, window: &mut Window, cx: &mut Context<Self>) {
        self.view_state
            .update(cx, |view, cx| view.set_mode(ViewMode::Icons, cx));
        self.remember_mode(ViewMode::Icons, cx);
        window.focus(&self.explorer.focus_handle(cx));
    }

    /// Ctrl+Shift+4: the folder as columns. The explorer draws them, so it keeps the focus.
    fn show_columns(&mut self, _: &ShowColumns, window: &mut Window, cx: &mut Context<Self>) {
        self.view_state
            .update(cx, |view, cx| view.set_mode(ViewMode::Columns, cx));
        self.remember_mode(ViewMode::Columns, cx);
        window.focus(&self.explorer.focus_handle(cx));
    }

    /// Saves the mode chosen here as the default for windows opened later.
    fn remember_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.layout.update(cx, |layout, cx| {
            if let Some(write) = layout.set_mode(mode) {
                layout.save(write, cx);
            }
        });
    }

    /// Ctrl+3: the folder as the space map.
    /// "Calculate size" on the selected folders, where sizes are not measured by themselves.
    fn calculate_size(&mut self, _: &CalculateSize, _: &mut Window, cx: &mut Context<Self>) {
        self.sizes.update(cx, |sizes, cx| sizes.calculate(cx));
    }

    fn show_space_map(&mut self, _: &ShowSpaceMap, window: &mut Window, cx: &mut Context<Self>) {
        self.view_state
            .update(cx, |view, cx| view.set_mode(ViewMode::SpaceMap, cx));
        window.focus(&self.map_view.focus_handle(cx));
    }

    /// "Show where it is on the disk": the disk view of the disk the folder is on, in Layout mode.
    fn show_on_disk(&mut self, _: &ShowOnDisk, _: &mut Window, cx: &mut Context<Self>) {
        let disk = self
            .navigation
            .read(cx)
            .current()
            .and_then(|location| self.sources.read(cx).source(location.source()))
            .and_then(|source| match source.kind {
                SourceKind::Volume { disk, .. } => Some(disk),
                _ => None,
            });
        if let Some(disk) = disk {
            self.view_state
                .update(cx, |view, cx| view.show_disk_layout(disk, cx));
        }
    }

    /// Ctrl+, : opens the Settings window, or brings the open one forward.
    fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        crate::views::settings::open(cx);
    }

    /// Ctrl+Shift+L : opens the log console, or brings the open one forward.
    fn open_log_console(&mut self, _: &OpenLogConsole, _: &mut Window, cx: &mut Context<Self>) {
        crate::views::log_console::open(cx);
    }

    /// F11 and the top bar's full screen button.
    fn toggle_fullscreen(
        &mut self,
        _: &ToggleFullscreen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::platform::fullscreen::toggle(window, cx);
    }

    /// Alt+Enter, Ctrl+I and the file list's "Properties": the selected row, the selected rows
    /// together, or the folder shown when nothing is selected.
    fn open_properties(&mut self, _: &Properties, _: &mut Window, cx: &mut Context<Self>) {
        let ask = ask_for_selection(
            self.listing.read(cx),
            self.search.read(cx),
            self.sources.read(cx),
            cx,
        );
        match ask {
            Some(Ask::Open(target, request)) => {
                PropertiesWindows::open_here(target, request, cx);
            }
            // A hit on this computer: its names are walked off the UI thread first.
            Some(Ask::Walk(walk)) => {
                cx.spawn(async move |_, cx| {
                    let (walk, found) = cx
                        .background_executor()
                        .spawn(async move {
                            let found = walk.resolve();
                            (walk, found)
                        })
                        .await;
                    match found {
                        Ok(Some(node)) => {
                            cx.update(|cx| {
                                PropertiesWindows::open_here(
                                    walk.target(node),
                                    walk.request.clone(),
                                    cx,
                                );
                            })
                            .ok();
                        }
                        Ok(None) => tracing::info!("Properties: the search hit is gone"),
                        Err(error) => tracing::warn!(%error, "Properties: the hit was not found"),
                    }
                })
                .detach();
            }
            None => {}
        }
    }

    /// Ctrl+Shift+C and the menus: copies the selected rows of a disk to a folder of this
    /// computer. Nothing happens for the computer's own filesystem or an empty selection.
    fn copy_to_computer(&mut self, _: &CopyToComputer, _: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = CopySelection::from_listing(self.listing.read(cx), cx) else {
            return;
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.request(selection, cx));
    }

    /// The View menu: flips `show_system_items`.
    fn toggle_system_items(
        &mut self,
        _: &ToggleSystemItems,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.update(cx, |layout, cx| {
            let write = layout.flip_system();
            layout.save(write, cx);
        });
    }

    /// The View menu: flips `show_system_volumes`.
    fn toggle_system_volumes(
        &mut self,
        _: &ToggleSystemVolumes,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        flip(cx, "show_system_volumes");
    }

    /// The View menu: shows the sidebar items the user hid, dimmed, or leaves them out again.
    fn toggle_hidden_sidebar(
        &mut self,
        _: &ToggleHiddenSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = Settings::get(cx).text_of("sidebar.show_hidden") == Some("on");
        let text = if on { "" } else { "on" };
        Settings::set(cx, "sidebar.show_hidden", SettingValue::Text(text.into()));
    }

    /// Asks for a disk image with the system file prompt and adds it to the sidebar. Files and
    /// folders together where the platform's prompt allows it (sparse bundles are folders);
    /// otherwise files only.
    fn open_image(&mut self, _: &OpenImage, _: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: cx.can_select_mixed_files_and_dirs(),
            multiple: false,
            prompt: Some("Open".into()),
        };
        self.prompt_for_image(options, cx);
    }

    /// Asks for one folder with the system prompt and adds it to the sidebar as a disk image. For
    /// sparse bundles on platforms whose prompt cannot pick files and folders together.
    fn open_image_folder(&mut self, _: &OpenImageFolder, _: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        };
        self.prompt_for_image(options, cx);
    }

    /// "Open in Disk Atlas" on a disk image of this computer: adds it to the sidebar and shows it.
    fn open_image_under_cursor(
        &mut self,
        _: &context::OpenInDiskAtlas,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = {
            let listing = self.listing.read(cx);
            listing
                .cursor()
                .and_then(|position| listing.host_path_of(position, cx))
        };
        if let Some(path) = path {
            self.sources
                .update(cx, |sources, cx| sources.open_image(path, cx));
        }
    }

    /// Shows the system prompt and hands the chosen path to `Sources::open_image`.
    fn prompt_for_image(&mut self, options: PathPromptOptions, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(options);
        let sources = self.sources.clone();
        cx.spawn(async move |_, cx| match chosen.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    sources
                        .update(cx, |sources, cx| sources.open_image(path, cx))
                        .ok();
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => tracing::warn!(%error, "the file prompt failed"),
            Err(_) => {}
        })
        .detach();
    }

    /// Ends the search and empties the field.
    fn leave_search(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.leave(cx));
        self.search_field
            .update(cx, |field, cx| field.set_text("", cx));
    }

    /// Ctrl+F: starts a search with the field focused and its text selected.
    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search_field
            .update(cx, |field, cx| field.focus_and_select_all(window, cx));
        self.search.update(cx, |search, cx| search.activate(cx));
    }

    /// Escape in the file list: closes Quick Look first, then leaves a search; otherwise the key
    /// is left for others.
    fn leave_search_action(
        &mut self,
        _: &LeaveSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quick_look.read(cx).is_open() {
            self.close_quick_look(window, cx);
        } else if self.search.read(cx).is_active() {
            self.leave_search(cx);
        } else if self.mode == Mode::Picker {
            // Nothing deeper wanted the key: the dialog is cancelled.
            crate::picker::cancel();
        } else {
            cx.propagate();
        }
    }

    /// Accepts what the picker has selected (Enter on a file, a double-click).
    fn accept_pick(&mut self, _: &pick::Accept, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = self.picker_bar.clone() {
            bar.update(cx, |bar, cx| bar.accept(window, cx));
        }
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, _: &mut Context<Self>) {
        window.focus_next();
    }

    fn focus_prev(&mut self, _: &FocusPrev, window: &mut Window, _: &mut Context<Self>) {
        window.focus_prev();
    }

    fn toggle_details_action(
        &mut self,
        _: &ToggleDetails,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_details(window, cx);
    }

    /// Where a new window opens (X3 Z13), given what the window that made it shows (`here`).
    pub fn show_start(&mut self, here: Option<Location>, cx: &mut Context<Self>) {
        use crate::state::settings::Settings;
        let settings = Settings::get(cx);
        let path = |key: &str| {
            settings
                .dynamic(key)
                .map(std::path::PathBuf::from)
                .filter(|path| path.is_dir())
        };
        let target = match settings.choice_of("start_at") {
            "custom" => path("start.custom"),
            "last_place" => {
                if let Some(here) = here {
                    self.show_location(here, cx);
                    return;
                }
                path("start.last")
            }
            "this_computer" => None,
            _ => None,
        };
        let home = settings.choice_of("start_at") != "this_computer";
        let folder = target.or_else(|| home.then(std::env::home_dir).flatten());
        #[cfg(feature = "test-driver")]
        let folder = crate::platform::test_pipe::start_folder_in(
            crate::platform::test_pipe::test_root(),
            folder,
        );
        match folder {
            Some(folder) => self.open_host_folder(folder, cx),
            None => self.show_first_source(cx),
        }
    }

    /// Shows the first source that can be browsed, unless a place is showing already.
    /// With "This computer" as the start, the first drive and not Home.
    pub fn show_first_source(&mut self, cx: &mut Context<Self>) {
        if self.navigation.read(cx).current().is_some() {
            return;
        }
        // A tab an eject has just parked is on its way to Home, not waiting for a place.
        let active = self.tabs.active_id();
        if self.parked.iter().any(|(_, tab, _)| *tab == active) {
            return;
        }
        let drive_first =
            crate::state::settings::Settings::get(cx).choice_of("start_at") == "this_computer";
        let home = std::env::home_dir();
        let first = self
            .sources
            .read(cx)
            .items()
            .iter()
            .find(|source| {
                source.availability.is_browsable()
                    && !matches!(source.kind, SourceKind::Archive { .. })
                    && !(drive_first
                        && home.is_some()
                        && self
                            .sources
                            .read(cx)
                            .host_root(source.id)
                            .map(std::path::Path::to_path_buf)
                            == home)
            })
            .map(Location::root);
        if let Some(first) = first {
            self.navigation
                .update(cx, |navigation, cx| navigation.navigate(first, cx));
        }
    }

    /// The place this window shows.
    pub fn current_location(&self, cx: &gpui::App) -> Option<Location> {
        self.navigation.read(cx).current().cloned()
    }

    /// Shows `location` (a place another window showed).
    pub fn show_location(&mut self, location: Location, cx: &mut Context<Self>) {
        self.navigation
            .update(cx, |navigation, cx| navigation.navigate(location, cx));
    }

    /// Ctrl+N: a new main window on this window's folder. The picker keeps its one window.
    fn new_window(&mut self, _: &NewWindow, _: &mut Window, cx: &mut Context<Self>) {
        if crate::picker::active().is_none() {
            // After this update ends: the new window reads this one's folder.
            cx.defer(|cx| {
                crate::open_main_window(cx, None);
            });
        }
    }

    /// The Eject command: asks, then ejects the disk being browsed.
    fn eject_disk(&mut self, _: &EjectDisk, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.eject_current(window, cx));
    }

    /// Shows the host folder `path` (from `disk-atlas <path>` or a second launch).
    pub fn open_host_folder(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        goto::go_to_host(&self.sources, &self.navigation, path, cx);
    }

    /// `--select`: shows `path` in its folder with the row selected, going there first when the
    /// window shows another folder.
    pub fn show_host_path(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.explorer
            .update(cx, |explorer, cx| explorer.show_result(path, cx));
    }

    /// Shows or hides the details pane. Its preview well loads only while it is visible.
    pub fn toggle_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.details_visible = !self.details_visible;
        let visible = self.details_visible;
        self.layout.update(cx, |layout, cx| {
            let write = layout.set_details_open(visible);
            layout.save(write, cx);
        });
        self.explorer
            .update(cx, |explorer, _| explorer.details_shown = visible);
        self.details_motion = Some(Disclosure::new(
            visible,
            Instant::now(),
            motion::reduced(cx),
        ));
        let want = visible;
        self.quick_look.update(cx, |quick_look, cx| {
            quick_look.set_peek(want, Some(window), cx);
        });
        cx.notify();
    }

    /// Space in the list.
    fn toggle_quick_look(
        &mut self,
        _: &quick_look::Toggle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.quick_look
            .update(cx, |quick_look, cx| quick_look.toggle(window, cx));
    }

    /// Enter on a file: the list leaves it to the window.
    fn open_quick_look(
        &mut self,
        _: &file_list::Open,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // In the picker Enter on a file picks it; Space still previews.
        if self.mode == Mode::Picker {
            return self.accept_pick(&pick::Accept, window, cx);
        }
        self.quick_look
            .update(cx, |quick_look, cx| quick_look.open(cx));
    }

    /// Closes Quick Look (its window follows) and gives the keyboard back to the list.
    fn close_quick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_look
            .update(cx, |quick_look, cx| quick_look.close(window, cx));
        window.focus(&self.explorer.focus_handle(cx));
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab: the next and previous tab of Quick Look while the panel is
    /// open, else of the window.
    fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let open = self.quick_look.update(cx, |quick_look, cx| {
            if quick_look.is_open() {
                let tab = quick_look.tab().cycle(forward);
                quick_look.set_tab(tab, cx);
                true
            } else {
                false
            }
        });
        if !open {
            self.step_tab(if forward { 1 } else { -1 }, cx);
        }
    }

    /// Ctrl+G: shows the Bytes tab, where "Go to byte" will live (M5 task 5b builds the prompt).
    fn go_to_byte(&mut self, _: &quick_look::GoToByte, _: &mut Window, cx: &mut Context<Self>) {
        self.quick_look.update(cx, |quick_look, cx| {
            if quick_look.is_open() {
                quick_look.set_tab(Tab::Bytes, cx);
            }
        });
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = crate::watchdog::scope("workspace.render");
        crate::frame_trace::begin(cx);
        crate::platform::hover_guard::clear_on_leave(window, cx);
        let theme = Theme::get(cx);
        let (colors, appearance) = (theme.colors, theme.appearance);

        // The details pane grows from 0 to its width with its content clipped, not reflowed;
        // closing, it stays drawn until it has shrunk away.
        let details_frame = self
            .details_motion
            .and_then(|disclosure| disclosure.at(Instant::now()));
        if details_frame.is_none() {
            self.details_motion = None;
        } else {
            window.request_animation_frame();
            crate::frame_trace::note(cx, "details-pane");
        }

        // The folder as a list, as the space map, or inside the disk view.
        let map_mode = {
            let view = self.view_state.read(cx);
            !view.recycle() && view.disk().is_none() && view.mode() == ViewMode::SpaceMap
        };
        // The space map keeps the command bar the list has.
        let map_bar = map_mode.then(|| {
            self.explorer
                .update(cx, |explorer, cx| explorer.bar_slot(window, cx))
        });
        // The menus the bar and a right press open belong to the explorer, which is not drawn.
        let map_menu = map_mode
            .then(|| self.explorer.read(cx).menu_layer())
            .flatten();
        let main_area: AnyElement = {
            let view = self.view_state.read(cx);
            if view.recycle() {
                self.recycle_view.clone().into_any_element()
            } else if view.disk().is_some() {
                self.disk_view.clone().into_any_element()
            } else if view.mode() == ViewMode::SpaceMap {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children(map_bar)
                    .child(div().flex_1().min_h_0().child(self.map_view.clone()))
                    .children(map_menu)
                    .into_any_element()
            } else {
                self.explorer.clone().into_any_element()
            }
        };
        let mut content = div().flex().flex_row().size_full().child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(main_area))
                .child(self.statusbar.clone()),
        );
        // In the Columns view the preview is a column of the view itself.
        let in_columns = self.explorer.read(cx).columns_drawn(cx);
        if (self.details_visible || details_frame.is_some()) && !in_columns {
            let (extent, opacity) =
                details_frame.map_or((1.0, 1.0), |frame| (frame.extent, frame.opacity));
            let pane = self
                .layout
                .read(cx)
                .details_width(window.viewport_size().width);
            // The pane at the side, not the preview column of the Columns view.
            self.details
                .update(cx, |details, cx| details.set_column(None, cx));
            content = content.child(
                div()
                    .flex_none()
                    .relative()
                    .w(pane * extent)
                    .h_full()
                    .overflow_hidden()
                    .opacity(opacity)
                    .child(crate::components::pane_resize::handle(
                        &colors,
                        self.layout.clone(),
                    ))
                    .child(
                        div()
                            .w(pane)
                            .h_full()
                            .border_l_1()
                            .border_color(colors.line)
                            .child(self.details.clone()),
                    ),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::go_forward))
            .on_action(cx.listener(Self::go_up))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::toggle_hidden))
            .on_action(cx.listener(Self::toggle_system_items))
            .on_action(cx.listener(Self::toggle_hidden_sidebar))
            .on_action(cx.listener(Self::toggle_system_volumes))
            .on_action(cx.listener(Self::copy_to_computer))
            .on_action(cx.listener(Self::new_window))
            .on_action(cx.listener(Self::eject_disk))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_log_console))
            .on_action(cx.listener(Self::toggle_palette))
            .on_action(cx.listener(Self::toggle_fullscreen))
            .on_action(cx.listener(Self::open_properties))
            .on_action(cx.listener(Self::show_list))
            .on_action(cx.listener(Self::show_icons))
            .on_action(cx.listener(Self::show_space_map))
            .on_action(cx.listener(Self::calculate_size))
            .on_action(cx.listener(Self::show_columns))
            .on_action(cx.listener(Self::show_on_disk))
            .on_action(cx.listener(Self::toggle_details_action))
            .on_action(cx.listener(Self::open_image))
            .on_action(cx.listener(Self::edit_path))
            .on_action(cx.listener(Self::open_image_folder))
            .on_action(cx.listener(Self::open_image_under_cursor))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_prev))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::leave_search_action))
            .on_action(cx.listener(Self::toggle_quick_look))
            .on_action(cx.listener(Self::open_quick_look))
            .on_action(cx.listener(Self::accept_pick))
            .on_action(cx.listener(Self::go_to_byte))
            .on_action(cx.listener(Self::new_tab_key))
            .on_action(cx.listener(Self::close_tab_key))
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::NextTab, _, cx| {
                    this.step_tab(1, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::PreviousTab, _, cx| {
                    this.step_tab(-1, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab1, _, cx| {
                    this.go_to_tab(Some(0), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab2, _, cx| {
                    this.go_to_tab(Some(1), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab3, _, cx| {
                    this.go_to_tab(Some(2), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab4, _, cx| {
                    this.go_to_tab(Some(3), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab5, _, cx| {
                    this.go_to_tab(Some(4), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab6, _, cx| {
                    this.go_to_tab(Some(5), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab7, _, cx| {
                    this.go_to_tab(Some(6), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToTab8, _, cx| {
                    this.go_to_tab(Some(7), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::keymap::workspace::GoToLastTab, _, cx| {
                    this.go_to_tab(None, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &quick_look::NextTab, _, cx| this.cycle_tab(true, cx)))
            .on_action(cx.listener(|this, _: &quick_look::PreviousTab, _, cx| {
                this.cycle_tab(false, cx);
            }))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.go_back(&GoBack, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.go_forward(&GoForward, window, cx);
                }),
            )
            .bg(colors.chrome)
            .map(crate::theme::track_input)
            .on_drag_move({
                let layout = self.layout.clone();
                move |event: &gpui::DragMoveEvent<crate::components::sidebar::ResizeSidebar>,
                      _,
                      cx| {
                    let x = f32::from(event.event.position.x);
                    layout.update(cx, |layout, cx| layout.follow_sidebar(x, cx));
                }
            })
            .on_drag_move({
                let layout = self.layout.clone();
                move |event: &gpui::DragMoveEvent<crate::components::pane_resize::ResizePane>,
                      window,
                      cx| {
                    let window_width = f32::from(window.viewport_size().width);
                    let width = window_width - f32::from(event.event.position.x);
                    layout.update(cx, |layout, cx| {
                        layout.follow_details(width, window_width, cx)
                    });
                }
            })
            .on_drag_move({
                let layout = self.layout.clone();
                move |event: &gpui::DragMoveEvent<crate::components::file_row::ResizeColumn>,
                      _,
                      cx| {
                    let x = f32::from(event.event.position.x);
                    layout.update(cx, |layout, cx| layout.follow_column_to(x, cx));
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let layout = self.layout.clone();
                move |_, _, cx| layout.update(cx, |layout, cx| layout.finish_drags(cx))
            })
            .text_color(colors.ink)
            .font(fonts::ui_font())
            .text_size(text::BODY.size)
            .child(self.titlebar.clone())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_none()
                            .relative()
                            .w(self.layout.read(cx).sidebar_width())
                            .h_full()
                            .child(self.sidebar.clone())
                            .child(crate::components::sidebar::resize_handle(
                                &colors,
                                self.layout.clone(),
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .bg(colors.sheet)
                            .shadow(elevation::sheet(appearance, &colors))
                            .rounded_tl(radius::sheet())
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            // The strip spans the list and the details pane; it takes no space
                            // for a host folder.
                            .child(self.storage_bar.clone())
                            .child(div().flex_1().min_h_0().child(content))
                            .children(self.picker_bar.clone()),
                    ),
            )
            .children(self.palette.as_ref().map(|open| open.view.clone()))
            .child(crate::frame_trace::end_marker())
    }
}

/// What closing a window asks, or `None` when it closes at once: the title, the detail and the
/// label of the button that keeps the app open. Only the last main window's close ends a copy
/// or drops unapplied changes (one queue and one set of sources serve every window), so a close
/// of any other window never asks.
fn quit_question(
    last_window: bool,
    copying: bool,
    changes: usize,
    images: usize,
) -> Option<(&'static str, String, &'static str)> {
    if !last_window || (!copying && changes == 0) {
        return None;
    }
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let unapplied = format!(
        "{changes} change{} to {images} image{} {} not applied yet and would be lost. \
         The image{} stay{} as {} on disk.",
        plural(changes),
        plural(images),
        if changes == 1 { "is" } else { "are" },
        plural(images),
        if images == 1 { "s" } else { "" },
        if images == 1 { "it is" } else { "they are" },
    );
    Some(match (copying, changes > 0) {
        (true, true) => (
            "A copy is still running and changes are not applied. Quit anyway?",
            format!(
                "The file being copied is left out. Files already copied stay where they are. \
                 {unapplied}"
            ),
            "Keep working",
        ),
        (true, false) => (
            "A copy is still running. Quit anyway?",
            "The file being copied is left out. Files already copied stay where they are."
                .to_owned(),
            "Keep copying",
        ),
        _ => (
            "Changes are not applied yet. Quit anyway?",
            unapplied,
            "Keep working",
        ),
    })
}

/// Closing the last window with a copy running, or with changes to a SquashFS or cramfs image
/// not applied yet, asks once ("A copy is still running. Quit anyway?"; see [`quit_question`]).
/// A second close while the question is open is ignored. "Quit anyway" cancels the copy, so the
/// job removes the file being written, drops the unapplied changes (the images stay as they are
/// on disk) and quits.
fn confirm_quit_while_copying(
    transfers: Entity<Transfers>,
    sources: Entity<crate::state::sources::Sources>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> CloseGuard {
    let asking = Rc::new(Cell::new(false));
    let guard: CloseGuard = Rc::new(move |window, cx| {
        let last = crate::views::aux_window::main_count(cx) <= 1;
        let (changes, images) = sources.read(cx).pending_total();
        let Some((title, detail, keep)) =
            quit_question(last, transfers.read(cx).busy(), changes, images)
        else {
            return crate::views::aux_window::close_from_system(window, cx);
        };
        if asking.replace(true) {
            return false;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(&detail),
            &["Quit anyway", keep],
            cx,
        );
        let asking = Rc::clone(&asking);
        let transfers = transfers.clone();
        window
            .spawn(cx, async move |cx| {
                let quit = answer.await == Ok(0);
                asking.set(false);
                cx.update(|_, cx| {
                    if quit {
                        transfers.update(cx, |transfers, _| transfers.cancel_all());
                        cx.quit();
                    }
                })
                .ok();
            })
            .detach();
        false
    });
    let run = Rc::clone(&guard);
    window.on_window_should_close(cx, move |window, cx| run(window, cx));
    guard
}

/// Turns the switch `key` of the settings over; the settings entity repaints what follows it.
fn flip(cx: &mut gpui::App, key: &'static str) {
    let on = Settings::get(cx).bool_of(key);
    Settings::set(cx, key, SettingValue::Bool(!on));
}

/// Two main windows of one process, which share the settings.
#[cfg(test)]
mod two_windows {
    use std::cell::Cell;
    use std::path::Path;
    use std::rc::Rc;

    use gpui::{TestAppContext, WindowHandle};

    use super::*;
    use crate::keymap;
    use crate::state::sources::EjectStep;
    use crate::theme;
    use crate::views::aux_window;

    /// Far more settings writes than opening two folders takes. Past it, the windows are answering
    /// each other: without the panic the test would hang, as the app did.
    const WRITES: u32 = 60;

    fn window(cx: &mut TestAppContext, folder: &Path) -> WindowHandle<Workspace> {
        let main = cx.add_window(Workspace::new);
        cx.update(|cx| aux_window::register_main(cx, main.into()));
        cx.run_until_parked();
        let folder = folder.to_path_buf();
        main.update(cx, |workspace, _, cx| {
            workspace.open_host_folder(folder, cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
        main
    }

    fn saved(cx: &mut TestAppContext, key: &str) -> String {
        cx.update(|cx| {
            Settings::get(cx)
                .dynamic(key)
                .unwrap_or_default()
                .to_owned()
        })
    }

    #[gpui::test]
    fn two_windows_on_two_folders_settle_and_the_one_in_use_is_saved(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let base = std::env::temp_dir().join(format!("disk-atlas-two-{}", std::process::id()));
        let (left, right) = (base.join("left"), base.join("right"));
        std::fs::create_dir_all(&left).expect("a scratch folder");
        std::fs::create_dir_all(&right).expect("a scratch folder");
        let writes = Rc::new(Cell::new(0));
        let counter = Rc::clone(&writes);
        cx.update(|cx| {
            cx.set_global(Settings::defaults());
            theme::init(cx).ok();
            keymap::init(cx);
            cx.observe_global::<Settings>(move |_| {
                counter.set(counter.get() + 1);
                assert!(
                    counter.get() < WRITES,
                    "the windows keep writing the settings"
                );
            })
            .detach();
        });

        let first = window(cx, &left);
        assert!(saved(cx, "start.last").ends_with("left"));
        window(cx, &right);
        assert!(saved(cx, "start.last").ends_with("right"));
        assert!(saved(cx, "start.tabs").ends_with("right"));

        // What the window behind does on its own leaves the saved place alone.
        let third = base.join("third");
        std::fs::create_dir_all(&third).expect("a scratch folder");
        first
            .update(cx, |workspace, _, cx| {
                workspace.open_host_folder(third.clone(), cx);
            })
            .expect("the window is open");
        cx.run_until_parked();
        for key in ["start.last", "start.tabs"] {
            assert!(saved(cx, key).ends_with("right"), "{}", saved(cx, key));
        }

        // Back to the first window: what is saved follows it.
        first
            .update(cx, |_, window, _| window.activate_window())
            .expect("the window is open");
        cx.run_until_parked();
        assert!(
            saved(cx, "start.last").ends_with("third"),
            "{}",
            saved(cx, "start.last")
        );
        assert!(saved(cx, "start.tabs").ends_with("third"));
        // That window is closed: the one that takes its place is saved.
        first
            .update(cx, |_, window, _| window.remove_window())
            .expect("the window is open");
        cx.run_until_parked();
        assert!(
            saved(cx, "start.tabs").ends_with("right"),
            "{}",
            saved(cx, "start.tabs")
        );
        std::fs::remove_dir_all(&base).ok();
    }

    /// The folder of this computer each tab shows, left to right.
    fn folders(
        cx: &mut TestAppContext,
        main: WindowHandle<Workspace>,
    ) -> Vec<Option<std::path::PathBuf>> {
        let ids = main
            .update(cx, |workspace, _, _| {
                workspace
                    .tabs
                    .tabs()
                    .iter()
                    .map(|tab| tab.id())
                    .collect::<Vec<_>>()
            })
            .expect("the window is open");
        ids.into_iter()
            .map(|id| {
                main.update(cx, |workspace, _, cx| workspace.activate_tab(id, cx))
                    .expect("the window is open");
                cx.run_until_parked();
                main.update(cx, |workspace, _, cx| {
                    let here = workspace.navigation.read(cx).current().cloned()?;
                    workspace.sources.read(cx).host_path_of(&here)
                })
                .expect("the window is open")
            })
            .collect()
    }

    /// One step, then what the list's change does in the same turn, before Home has loaded.
    fn step(cx: &mut TestAppContext, main: WindowHandle<Workspace>, step: EjectStep) {
        main.update(cx, |workspace, window, cx| {
            workspace.eject_step(&step, window, cx);
            workspace.show_first_source(cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
    }

    /// Opens `folder` in the shown tab and waits until it is there. The places are probed and the
    /// path looked up on real threads, which a busy test run can hold back past
    /// `run_until_parked`; a place that was not ready yet drops the request, so it is asked again.
    fn open_and_wait(
        cx: &mut TestAppContext,
        main: WindowHandle<Workspace>,
        folder: &std::path::Path,
    ) {
        for attempt in 0..3000 {
            if attempt % 100 == 0 {
                main.update(cx, |workspace, _, cx| {
                    workspace.open_host_folder(folder.to_path_buf(), cx);
                })
                .expect("the window is open");
            }
            cx.run_until_parked();
            let here = main
                .update(cx, |workspace, _, cx| {
                    let here = workspace.navigation.read(cx).current().cloned()?;
                    workspace.sources.read(cx).host_path_of(&here)
                })
                .expect("the window is open");
            if here.as_deref() == Some(folder) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let shows = main
            .update(cx, |workspace, _, cx| {
                let here = workspace.navigation.read(cx).current().cloned();
                here.map(|here| {
                    (
                        here.source(),
                        workspace.sources.read(cx).host_path_of(&here),
                    )
                })
            })
            .expect("the window is open");
        panic!("{} never opened; the tab shows {shows:?}", folder.display());
    }

    /// Y6 EJ3: a disk open in several tabs. They leave it while it is ejected, come back when
    /// it stays, and close when it goes; the window in use is never closed.
    #[gpui::test]
    fn tabs_on_an_ejecting_disk_leave_it_and_close_only_when_it_goes(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let base = std::env::temp_dir().join(format!("disk-atlas-eject-{}", std::process::id()));
        let (disk, other) = (base.join("disk"), base.join("other"));
        let inner = disk.join("inner");
        std::fs::create_dir_all(&inner).expect("a scratch folder");
        std::fs::create_dir_all(&other).expect("a scratch folder");
        cx.update(|cx| {
            cx.set_global(Settings::defaults());
            theme::init(cx).ok();
            keymap::init(cx);
        });
        let main = window(cx, &other);
        let id = main
            .update(cx, |workspace, _, cx| {
                workspace.sources.update(cx, |sources, cx| {
                    sources.add_host_for_test(disk.clone(), cx)
                })
            })
            .expect("the window is open")
            .expect("a source for the disk");
        for folder in [&disk, &inner] {
            main.update(cx, |workspace, _, cx| workspace.new_tab(cx))
                .expect("the window is open");
            open_and_wait(cx, main, folder);
        }
        let before = [Some(other.clone()), Some(disk.clone()), Some(inner.clone())];
        assert_eq!(folders(cx, main), before);

        let gone = |ejected| EjectStep::Ended {
            disk: "d1".into(),
            ejected,
        };
        let started = EjectStep::Started {
            disk: "d1".into(),
            park: vec![id],
            closed: Vec::new(),
        };
        step(cx, main, started.clone());
        main.update(cx, |workspace, _, cx| {
            let here = workspace
                .navigation
                .read(cx)
                .current()
                .map(Location::source);
            assert_ne!(here, Some(id), "the shown tab left the disk");
            assert_eq!(workspace.parked.len(), 2);
        })
        .expect("the window is open");

        step(cx, main, gone(false));
        assert_eq!(folders(cx, main), before, "no tab was lost");

        // A second disk, ejected while the first is on its way: each keeps its own tabs.
        let second = base.join("second");
        std::fs::create_dir_all(&second).expect("a scratch folder");
        let second_id = main
            .update(cx, |workspace, _, cx| {
                workspace.new_tab(cx);
                workspace.sources.update(cx, |sources, cx| {
                    sources.add_host_for_test(second.clone(), cx)
                })
            })
            .expect("the window is open")
            .expect("a source for the second disk");
        open_and_wait(cx, main, &second);
        step(cx, main, started.clone());
        step(
            cx,
            main,
            EjectStep::Started {
                disk: "d2".into(),
                park: vec![second_id],
                closed: Vec::new(),
            },
        );
        step(cx, main, gone(true));
        step(
            cx,
            main,
            EjectStep::Ended {
                disk: "d2".into(),
                ejected: false,
            },
        );
        assert_eq!(
            folders(cx, main),
            [Some(other.clone()), Some(second.clone())]
        );

        // Every tab on the disk: the window in use keeps one, at Home.
        main.update(cx, |workspace, _, cx| {
            workspace.open_host_folder(disk.clone(), cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
        // The other tab goes first, so that the one on the disk is all there is.
        main.update(cx, |workspace, window, cx| {
            let first = workspace.tabs.nth(0);
            workspace.close_tab(first, window, cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
        step(cx, main, started);
        step(cx, main, gone(true));
        let left = folders(cx, main);
        assert_eq!(left.len(), 1, "{left:?}");
        assert_ne!(left[0], Some(disk.clone()));
        std::fs::remove_dir_all(&base).ok();
    }

    #[gpui::test]
    fn a_tab_comes_back_with_its_search(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let base = std::env::temp_dir().join(format!("disk-atlas-tabs-{}", std::process::id()));
        std::fs::create_dir_all(base.join("inner")).expect("a scratch folder");
        cx.update(|cx| {
            cx.set_global(Settings::defaults());
            theme::init(cx).ok();
            keymap::init(cx);
        });
        let window = window(cx, &base);
        window
            .update(cx, |workspace, _, cx| {
                workspace
                    .sources
                    .update(cx, |sources, _| sources.no_scans = true);
            })
            .expect("the window is open");
        let first = window
            .update(cx, |workspace, _, cx| {
                let first = workspace.tabs.active_id();
                workspace.new_tab(cx);
                workspace.open_host_folder(base.join("inner"), cx);
                first
            })
            .expect("the window is open");
        cx.run_until_parked();
        // No parking from here on: that would run the background index of the whole drive the
        // temporary folder is on. The events and the deferred start are done with each update.
        let second = window
            .update(cx, |workspace, _, cx| {
                workspace.start_search("note".to_owned(), cx);
                workspace.tabs.active_id()
            })
            .expect("the window is open");
        for id in [first, second] {
            window
                .update(cx, |workspace, _, cx| workspace.activate_tab(id, cx))
                .expect("the window is open");
        }
        window
            .update(cx, |workspace, _, cx| {
                let search = workspace.search.read(cx);
                assert!(search.is_active());
                assert_eq!(search.text().as_ref(), "note");
            })
            .expect("the window is open");
        std::fs::remove_dir_all(&base).ok();
    }
}

/// Quick Look in a window of its own, driven through a real workspace.
#[cfg(test)]
mod quick_look_window {
    use gpui::{
        AnyWindowHandle, FocusHandle, Modifiers, TestAppContext, VisualTestContext, WindowHandle,
    };

    use super::*;
    use crate::keymap::{self, workspace as window_actions};
    use crate::theme;
    use crate::views::aux_window;

    /// The workspace as `main.rs` makes it: theme, keys, the window-closed rule.
    fn open_workspace(cx: &mut TestAppContext) -> WindowHandle<Workspace> {
        cx.update(|cx| {
            cx.set_global(Settings::defaults());
            // Fonts may not load in a test; the palette is installed first.
            theme::init(cx).ok();
            keymap::init(cx);
            cx.on_window_closed(|cx| {
                aux_window::window_closed(cx);
            })
            .detach();
        });
        let main = cx.add_window(Workspace::new);
        cx.update(|cx| aux_window::register_main(cx, main.into()));
        cx.run_until_parked();
        main
    }

    /// Opens Quick Look in `main` (Space in the list) and returns its window.
    fn open_window_in(cx: &mut TestAppContext, main: WindowHandle<Workspace>) -> AnyWindowHandle {
        cx.dispatch_action(main.into(), quick_look::Toggle);
        cx.run_until_parked();
        cx.windows()
            .into_iter()
            .find(|window| *window != AnyWindowHandle::from(main))
            .expect("Quick Look opened a window of its own")
    }

    /// The workspace with Quick Look open, and Quick Look's window.
    fn open_quick_look(cx: &mut TestAppContext) -> (WindowHandle<Workspace>, AnyWindowHandle) {
        let main = open_workspace(cx);
        let panel = open_window_in(cx, main);
        (main, panel)
    }

    fn is_open(cx: &mut TestAppContext, main: WindowHandle<Workspace>) -> bool {
        cx.update(|cx| {
            main.read(cx)
                .expect("the main window is open")
                .quick_look
                .read(cx)
                .is_open()
        })
    }

    fn windows_open(cx: &mut TestAppContext) -> usize {
        cx.windows().len()
    }

    fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) {
        let mut window = VisualTestContext::from_window(window, cx);
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    /// True when the focus of `window` is the handle `held`.
    fn focus_is(cx: &mut TestAppContext, window: AnyWindowHandle, held: &FocusHandle) -> bool {
        focused(cx, window).as_ref() == Some(held)
    }

    fn focused(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<FocusHandle> {
        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| window.focused(cx))
                .expect("the window is open")
        })
    }

    #[gpui::test]
    fn space_in_the_list_opens_quick_look_in_a_window_of_its_own(cx: &mut TestAppContext) {
        let (main, _) = open_quick_look(cx);
        assert!(is_open(cx, main));
        assert_eq!(windows_open(cx), 2);
        // Space again, in the list: it closes, and the window with it.
        cx.dispatch_action(main.into(), quick_look::Toggle);
        cx.run_until_parked();
        assert!(!is_open(cx, main));
        assert_eq!(windows_open(cx), 1);
    }

    #[gpui::test]
    fn there_is_one_quick_look_window_at_a_time(cx: &mut TestAppContext) {
        let (main, _) = open_quick_look(cx);
        // Enter on a file asks again while it is open.
        cx.dispatch_action(main.into(), file_list::Open);
        cx.run_until_parked();
        assert_eq!(windows_open(cx), 2);
        assert!(is_open(cx, main));
    }

    #[gpui::test]
    fn space_and_escape_close_after_clicking_any_tab(cx: &mut TestAppContext) {
        let main = open_workspace(cx);
        for keys in ["space", "escape"] {
            for tab in ["quick-look-tab-0", "quick-look-tab-1", "quick-look-tab-2"] {
                let panel = open_window_in(cx, main);
                let before = focused(cx, panel).expect("the panel holds focus when it opens");
                click(cx, panel, tab);
                assert!(is_open(cx, main), "{tab}: a click does not close");
                // The click selected the tab without taking keyboard focus.
                assert!(
                    focus_is(cx, panel, &before),
                    "{tab}: a click must not move keyboard focus"
                );
                cx.simulate_keystrokes(panel, keys);
                cx.run_until_parked();
                assert!(!is_open(cx, main), "{keys} after {tab}");
                assert_eq!(windows_open(cx), 1, "{keys} after {tab}: the window closed");
            }
        }
    }

    #[gpui::test]
    fn the_tab_button_picks_the_tab(cx: &mut TestAppContext) {
        let (main, panel) = open_quick_look(cx);
        click(cx, panel, "quick-look-tab-1");
        let tab = cx.update(|cx| main.read(cx).unwrap().quick_look.read(cx).tab());
        assert_eq!(tab, Tab::Bytes);
    }

    #[gpui::test]
    fn space_and_escape_close_from_a_focused_button(cx: &mut TestAppContext) {
        let main = open_workspace(cx);
        for keys in ["space", "escape"] {
            let panel = open_window_in(cx, main);
            let before = focused(cx, panel).expect("the panel holds focus when it opens");
            // Tab moves focus onto the first tab button.
            cx.simulate_keystrokes(panel, "tab");
            assert!(
                !focus_is(cx, panel, &before),
                "tab moved focus onto a button"
            );
            cx.simulate_keystrokes(panel, keys);
            cx.run_until_parked();
            assert!(!is_open(cx, main), "{keys} on a focused tab");
            assert_eq!(windows_open(cx), 1);
        }
    }

    #[gpui::test]
    fn ctrl_w_closes_quick_look_and_its_window(cx: &mut TestAppContext) {
        let (main, panel) = open_quick_look(cx);
        // "secondary" is Ctrl here and Cmd on macOS, as the keymap says.
        cx.simulate_keystrokes(panel, "secondary-w");
        cx.run_until_parked();
        assert!(!is_open(cx, main));
        assert_eq!(windows_open(cx), 1);
    }

    #[gpui::test]
    fn a_window_closed_by_the_system_closes_quick_look(cx: &mut TestAppContext) {
        let (main, panel) = open_quick_look(cx);
        // Alt+F4 and the caption's close button remove the window without any action.
        cx.update(|cx| {
            panel
                .update(cx, |_, window, _| window.remove_window())
                .expect("the window is open");
        });
        cx.run_until_parked();
        assert!(!is_open(cx, main), "the state follows the window");
        // The keyboard is back on the file list of the main window.
        let list = cx.update(|cx| main.read(cx).unwrap().explorer.focus_handle(cx));
        assert!(focus_is(cx, main.into(), &list));
        // And Quick Look opens again, in a new window.
        cx.dispatch_action(main.into(), quick_look::Toggle);
        cx.run_until_parked();
        assert!(is_open(cx, main));
        assert_eq!(windows_open(cx), 2);
    }

    #[gpui::test]
    fn escape_in_the_main_list_closes_quick_look_first(cx: &mut TestAppContext) {
        let (main, _) = open_quick_look(cx);
        cx.dispatch_action(main.into(), window_actions::LeaveSearch);
        cx.run_until_parked();
        assert!(!is_open(cx, main));
        assert_eq!(windows_open(cx), 1);
    }

    #[gpui::test]
    fn closing_the_main_window_closes_quick_look_with_it(cx: &mut TestAppContext) {
        let (main, _) = open_quick_look(cx);
        cx.update(|cx| {
            main.update(cx, |_, window, _| window.remove_window())
                .expect("the main window is open");
        });
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "windows are still open");
    }

    #[gpui::test]
    fn the_arrow_keys_work_in_the_quick_look_window(cx: &mut TestAppContext) {
        let (main, panel) = open_quick_look(cx);
        // The listing is empty here; the keys reach the panel and nothing breaks.
        cx.simulate_keystrokes(panel, "down up home end left right pageup pagedown");
        cx.simulate_keystrokes(panel, "ctrl-tab ctrl-shift-tab");
        assert!(is_open(cx, main));
        assert_eq!(windows_open(cx), 2);
    }
}

#[cfg(test)]
mod quit_question_tests {
    use super::quit_question;

    #[test]
    fn only_the_last_window_asks_and_only_with_something_to_lose() {
        // Another main window stays open: nothing is lost, the close is just a close.
        assert!(quit_question(false, true, 3, 1).is_none());
        assert!(quit_question(false, false, 3, 1).is_none());
        // Nothing running and nothing pending.
        assert!(quit_question(true, false, 0, 0).is_none());
        // Pending changes alone.
        let (title, detail, keep) = quit_question(true, false, 2, 1).unwrap();
        assert!(title.starts_with("Changes are not applied"));
        assert!(
            detail.contains("2 changes to 1 image are not applied"),
            "{detail}"
        );
        assert!(
            detail.contains("The image stays as it is on disk"),
            "{detail}"
        );
        assert_eq!(keep, "Keep working");
        let (_, detail, _) = quit_question(true, false, 1, 2).unwrap();
        assert!(
            detail.contains("1 change to 2 images is not applied"),
            "{detail}"
        );
        assert!(
            detail.contains("The images stay as they are on disk"),
            "{detail}"
        );
        // A copy alone keeps its old words; both name both.
        let (title, _, keep) = quit_question(true, true, 0, 0).unwrap();
        assert_eq!(title, "A copy is still running. Quit anyway?");
        assert_eq!(keep, "Keep copying");
        let (title, detail, _) = quit_question(true, true, 1, 1).unwrap();
        assert!(title.contains("copy") && title.contains("changes"));
        assert!(
            detail.contains("1 change to 1 image is not applied"),
            "{detail}"
        );
    }
}
