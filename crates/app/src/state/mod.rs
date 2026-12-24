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

//! Application state held in GPUI entities.

pub mod archives;
pub mod byte_tools;
pub mod byte_view;
pub mod bytes;
pub mod checksum;
pub mod cleanup;
pub mod column_strip;
pub mod columns;
pub mod compress;
pub mod device_access;
pub mod device_sizes;
pub mod dnd;
pub mod drag_flight;
pub mod drag_stage;
pub mod efs_keys;
pub mod extras;
pub mod facts;
pub mod file_clipboard;
pub mod goto;
pub mod hfs_writer;
pub mod history;
pub mod hop;
pub mod hop_job;
pub mod icon_grid;
pub mod index_save;
pub mod index_service;
pub mod index_store;
pub mod index_trace;
pub mod index_watch;
pub mod keybinds;
pub mod label_pass;
pub mod label_sync;
pub mod labels;
pub mod listing;
pub mod loader;
pub mod marquee;
pub mod menus;
pub mod meta;
pub mod name_match;
pub mod navigation;
pub mod order;
pub mod palette;
pub mod path_input;
pub mod permissions;
pub mod permissions_edit;
pub mod picture_meta;
pub mod pins;
pub mod portable;
pub mod properties;
pub mod quick_look;
pub mod recycle;
pub mod rename;
pub mod row_priority;
pub mod saved_sizes;
pub mod scoped_search;
pub mod scroll_memory;
pub mod search;
pub mod search_tags;
pub mod selection;
pub mod settings;
pub mod sidebar_layout;
pub mod size_fade;
pub mod sizes;
pub mod slow_click;
pub mod sources;
pub mod space_cleanup;
pub mod space_map;
pub mod spring;
pub mod storage;
pub mod storage_scan;
pub mod strip;
pub mod tab_drag;
pub mod tab_scroll;
pub mod tabs;
pub mod temp_file;
pub mod thumb_cache;
pub mod thumbnails;
pub mod transfer_queue;
pub mod transfers;
pub mod unlock;
pub mod view;
pub mod visibility;
pub mod window_layout;
