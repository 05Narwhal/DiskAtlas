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

//! What Copy and Cut remember for every window, and what Paste does with it (x9 §2.3).
//!
//! Host items also go on the system clipboard as files, so other programs paste them. Rows of a
//! disk, an image, an archive or a phone have no path: the record keeps the source and the
//! rows, a Disk Atlas window copies straight from it, and another program gets a file list that
//! is only copied out when it asks ([`render`]).

use std::sync::Arc;

use gpui::{App, Entity, Global};

use crate::ops::HostPath;
use crate::platform::clipboard::{self, Render, Stamp};
use crate::platform::virtual_files::VirtualSource;
use crate::state::drag_stage::{self, Owed, Staging};
use crate::state::sources::{SourceId, Sources, SourcesEvent};
use crate::state::transfers::{Selection, Transfers};

/// Said for a paste into, and a cut from, a volume nothing can be written to.
pub const READ_ONLY: &str = "This disk is read-only";
/// Said for a paste of rows whose source is gone.
pub const CLOSED: &str = "The disk you copied from was closed.";
/// Said for a paste of cut items onto a phone or camera.
pub const CUT_TO_PHONE: &str = "Cut does not work onto a phone or camera. Copy the items instead.";
/// Said for a cut of rows of a phone or camera.
pub const CUT_FROM_PHONE: &str =
    "Cut does not work from a phone or camera. Copy the items instead.";
/// Said for a paste of disk rows onto a phone or camera.
pub const ROWS_TO_PHONE: &str = "Copy to this computer first, then onto the phone or camera.";
/// Said for a paste of cut items onto a disk Disk Atlas writes to.
pub const CUT_TO_VOLUME: &str = "Cut does not work onto a disk. Copy the items instead.";
/// Said for a paste of disk rows onto a disk Disk Atlas writes to.
pub const ROWS_TO_VOLUME: &str = "Copy to this computer first, then paste onto this disk.";

/// What a record holds.
pub enum Content {
    /// Files and folders of this computer.
    Host { items: Vec<HostPath>, cut: bool },
    /// Rows of a source with no host paths.
    Volume {
        selection: Selection,
        source: SourceId,
    },
    /// Rows whose source has been closed since.
    Closed,
}

/// The last Copy or Cut made in this process.
pub struct Record {
    pub content: Content,
    /// What it put on the system clipboard.
    pub stamp: Stamp,
}

/// The app-wide record.
#[derive(Default)]
pub struct FileClipboard {
    record: Option<Record>,
    /// Where a late render asks for its copy; `None` before [`init`] (tests).
    asks: Option<async_channel::Sender<StageAsk>>,
}

impl Global for FileClipboard {}

/// Once, at app start: stage copies another program asks for run in `transfers`, and a record
/// of rows is let go when its source in `sources` closes.
pub fn init(sources: &Entity<Sources>, transfers: &Entity<Transfers>, cx: &mut App) {
    let (asks, asked) = async_channel::unbounded::<StageAsk>();
    cx.default_global::<FileClipboard>().asks = Some(asks);
    let transfers = transfers.clone();
    cx.spawn(async move |cx| {
        while let Ok(ask) = asked.recv().await {
            let owed = Owed(ask.staging);
            // The app going away drops `owed`, which lets the other program go.
            if transfers
                .update(cx, |transfers, cx| {
                    transfers.enqueue_stage(ask.selection, owed, cx);
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
    cx.subscribe(sources, |_, event, cx| match event {
        SourcesEvent::Removed(gone) | SourcesEvent::Replaced { old: gone, .. } => {
            FileClipboard::sources_gone(gone, cx);
        }
        _ => {}
    })
    .detach();
    cx.on_app_quit(|_| {
        clipboard::shutdown();
        async {}
    })
    .detach();
}

/// A request, from the clipboard thread, to copy disk rows into a stage folder for another
/// program.
pub struct StageAsk {
    pub selection: Selection,
    pub staging: Arc<Staging>,
}

/// What a paste has to work with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Nothing,
    /// Our record of host items.
    Host {
        cut: bool,
    },
    /// Our record of disk rows.
    Volume,
    /// Our record, its source gone.
    Closed,
    /// Files another program put on the system clipboard.
    System,
}

/// The folder a paste would go into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Host,
    Phone {
        writable: bool,
    },
    /// A disk or image Disk Atlas has opened for writing (`writable` false once it is closed).
    Volume {
        writable: bool,
    },
    /// A disk, image or archive that cannot be written.
    ReadOnly,
    /// Search results and the like: no folder.
    Nowhere,
}

/// What a paste does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// The record's host items into the host folder.
    Host,
    /// The record's host files onto the phone.
    HostToPhone,
    /// The record's rows copied out of their source into the host folder.
    Rows,
    /// The record's rows copied straight into a folder of another open volume.
    RowsToVolume,
    /// Read the files on the system clipboard first, then decide again.
    ReadSystem,
    Refuse(&'static str),
    Nothing,
}

/// What a paste of `held` into `target` does. `phone_refusal` is the words for a phone that
/// takes no files.
pub fn plan(held: Held, target: Target, phone_refusal: &'static str) -> Plan {
    match (held, target) {
        (Held::Nothing, _) | (_, Target::Nowhere) => Plan::Nothing,
        (Held::Closed, _) => Plan::Refuse(CLOSED),
        (_, Target::ReadOnly) => Plan::Refuse(READ_ONLY),
        (_, Target::Phone { writable: false }) => Plan::Refuse(phone_refusal),
        (_, Target::Volume { writable: false }) => Plan::Refuse(READ_ONLY),
        (Held::System, _) => Plan::ReadSystem,
        (Held::Host { .. }, Target::Host) => Plan::Host,
        (Held::Host { cut: false }, Target::Phone { .. }) => Plan::HostToPhone,
        (Held::Host { cut: true }, Target::Phone { .. }) => Plan::Refuse(CUT_TO_PHONE),
        (Held::Volume, Target::Host) => Plan::Rows,
        (Held::Volume, Target::Phone { .. }) => Plan::Refuse(ROWS_TO_PHONE),
        // A disk takes host files the way a phone does (the same copy-in job).
        (Held::Host { cut: false }, Target::Volume { .. }) => Plan::HostToPhone,
        (Held::Host { cut: true }, Target::Volume { .. }) => Plan::Refuse(CUT_TO_VOLUME),
        (Held::Volume, Target::Volume { .. }) => Plan::RowsToVolume,
    }
}

impl FileClipboard {
    /// The record, while the system clipboard still holds what it put there.
    pub fn current(cx: &App) -> Option<&Record> {
        cx.try_global::<Self>()?
            .record
            .as_ref()
            .filter(|record| clipboard::is_current(&record.stamp))
    }

    /// What a paste has to work with now. Reads no clipboard data: safe on the UI thread.
    pub fn held(cx: &App) -> Held {
        match Self::current(cx).map(|record| &record.content) {
            Some(Content::Host { cut, .. }) => Held::Host { cut: *cut },
            Some(Content::Volume { .. }) => Held::Volume,
            Some(Content::Closed) => Held::Closed,
            None if clipboard::has_files() => Held::System,
            None => Held::Nothing,
        }
    }

    /// Replaces the record.
    fn set(record: Record, cx: &mut App) {
        cx.default_global::<Self>().record = Some(record);
    }

    /// Remembers files another program cut, as it left them on the system clipboard.
    pub fn adopt_cut(items: Vec<HostPath>, stamp: Stamp, cx: &mut App) {
        Self::set(
            Record {
                content: Content::Host { items, cut: true },
                stamp,
            },
            cx,
        );
    }

    /// Remembers host items and puts them on the system clipboard.
    pub fn set_host(items: Vec<HostPath>, cut: bool, cx: &mut App) {
        // Elsewhere there is no file clipboard to set: a copy still leaves the paths as text.
        #[cfg(not(windows))]
        if !cut {
            let text = items
                .iter()
                .map(|item| item.path().display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        let paths = items.iter().map(|item| item.path().to_path_buf()).collect();
        let stamp = clipboard::set_files(paths, cut);
        Self::set(
            Record {
                content: Content::Host { items, cut },
                stamp,
            },
            cx,
        );
    }

    /// Remembers rows of a source and offers them to other programs through `asks`.
    pub fn set_volume(selection: Selection, source: SourceId, cx: &mut App) {
        let asks = cx.default_global::<Self>().asks.clone();
        let text = selection
            .items
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let virtuals = VirtualSource {
            fs: Arc::clone(&selection.fs),
            items: selection.items.clone(),
            options: selection.options,
        };
        let stamp = clipboard::set_late(text, render(selection.clone(), asks), Some(virtuals));
        Self::set(
            Record {
                content: Content::Volume { selection, source },
                stamp,
            },
            cx,
        );
    }

    /// Cut items have been moved: they cannot be pasted again.
    pub fn spend(moved: &[std::path::PathBuf], cx: &mut App) {
        let Some(global) = cx.try_global::<Self>() else {
            return;
        };
        let spent = global.record.as_ref().is_some_and(|record| {
            matches!(&record.content, Content::Host { items, cut: true }
                if items.iter().any(|item| moved.iter().any(|path| path == item.path())))
        });
        if spent && let Some(record) = cx.default_global::<Self>().record.take() {
            clipboard::clear(&record.stamp);
        }
    }

    /// Sources have been closed: a record of their rows lets go of them. While it still has
    /// the clipboard, the next paste says so.
    pub fn sources_gone(gone: &[SourceId], cx: &mut App) {
        let stale = cx.try_global::<Self>().is_some_and(|global| {
            global.record.as_ref().is_some_and(|record| {
                matches!(&record.content, Content::Volume { source, .. } if gone.contains(source))
            })
        });
        if !stale {
            return;
        }
        let current = Self::current(cx).is_some();
        // An empty list in its place: other programs have nothing to paste.
        let closed = current.then(|| Record {
            content: Content::Closed,
            stamp: clipboard::set_files(Vec::new(), false),
        });
        cx.default_global::<Self>().record = closed;
    }
}

/// The late render of `selection`: makes a stage folder and asks the app for the copy, which
/// runs as a row of the Transfers window. Called on the clipboard thread.
fn render(selection: Selection, asks: Option<async_channel::Sender<StageAsk>>) -> Render {
    Box::new(move || {
        let asks = asks.as_ref()?;
        let dir = drag_stage::root().and_then(|root| {
            drag_stage::new_folder(&root)
                .map_err(|error| tracing::warn!(%error, "paste: no stage folder"))
                .ok()
        })?;
        let staging = Staging::pending(dir);
        asks.try_send(StageAsk {
            selection: selection.clone(),
            staging: Arc::clone(&staging),
        })
        .ok()?;
        Some(staging)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &str = "no";

    #[test]
    fn a_paste_goes_where_what_it_holds_can_go() {
        let into = |held, target| plan(held, target, PHONE);
        assert_eq!(into(Held::Volume, Target::Host), Plan::Rows);
        assert_eq!(
            into(Held::Volume, Target::ReadOnly),
            Plan::Refuse(READ_ONLY)
        );
        assert_eq!(into(Held::Closed, Target::Host), Plan::Refuse(CLOSED));
        assert_eq!(into(Held::System, Target::Host), Plan::ReadSystem);
        assert_eq!(
            into(Held::System, Target::ReadOnly),
            Plan::Refuse(READ_ONLY)
        );
        assert_eq!(
            into(Held::Host { cut: true }, Target::Phone { writable: true }),
            Plan::Refuse(CUT_TO_PHONE)
        );
        assert_eq!(
            into(Held::Host { cut: false }, Target::Phone { writable: false }),
            Plan::Refuse(PHONE)
        );
        let disk = Target::Volume { writable: true };
        assert_eq!(into(Held::Host { cut: false }, disk), Plan::HostToPhone);
        assert_eq!(into(Held::System, disk), Plan::ReadSystem);
        assert_eq!(
            into(Held::Host { cut: true }, disk),
            Plan::Refuse(CUT_TO_VOLUME)
        );
        assert_eq!(into(Held::Volume, disk), Plan::RowsToVolume);
        assert_eq!(
            into(
                Held::Host { cut: false },
                Target::Volume { writable: false }
            ),
            Plan::Refuse(READ_ONLY)
        );
        assert_eq!(into(Held::Nothing, Target::Host), Plan::Nothing);
        assert_eq!(into(Held::Volume, Target::Nowhere), Plan::Nothing);
    }
}
