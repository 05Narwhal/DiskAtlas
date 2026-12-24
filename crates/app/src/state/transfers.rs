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

//! Jobs: the queue, the progress and the results (`m5-quicklook-copy.md` 6,
//! `x9-transfers-write-polish.md` 2.2).
//!
//! [`Transfers`] holds a queue of jobs. Jobs that read or write the same device run one after
//! another, others at the same time ([`startable`]). There are five kinds of work ([`Work`]):
//! copying rows of a disk out, extracting an archive (a copy-out of its top level), compressing
//! host files into a new archive, copying host files onto a phone, and copying, moving or
//! duplicating host files. A copying job owns the `Arc<dyn FileSystem>` it reads, so it outlives
//! navigation. Each runs on the background executor; the events go through a channel, and the
//! entity empties the channels on a 50 ms timer and notifies at most once per drain, never from
//! a callback itself. Every message belongs to the job whose channel it came from, so a result
//! for a job that is gone cannot land on another one. A job is paused by holding its thread
//! inside the callback it already calls.
//!
//! The words (the footer's progress line, the rows, the notices, the details) and the arithmetic
//! behind them are plain functions above the entity, tested without a window.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use disk_atlas_lib::archive::{CreateOptions, CreateResult, ProgressFn, WriteFormat, create};
use disk_atlas_lib::error::Error as EngineError;
use disk_atlas_lib::extract::{CopyEvent, CopyOptions, CopySummary, Item, copy_out};
use disk_atlas_lib::fs::ntfs::security::below::{Below, BelowReport};
use disk_atlas_lib::fs::{DirBatch, DirProgress, FileSystem, NodeId, NodeKind};
use gpui::{AnyWindowHandle, App, Context, EventEmitter, PathPromptOptions, Task};

use super::archives::{ExtractMode, ExtractPlan, extract_plan};
use super::drag_stage::Owed;
use super::hfs_writer::ReadHold;
use super::history::History;
use super::hop_job::{HopEnd, HopWork, ReceiveWork, SendWork};
use super::listing::Listing;
use super::portable::{CopiedIn, CopyingIn, PortableWriter};
use super::sources::SourceId;
use super::transfer_queue::{Speed, device_key, speed_text, startable, time_left_text};
use crate::format;
use crate::ops::host_job::{self, HostOp};
use crate::ops::{HostPath, Resolve, Step};

/// How often the entity empties the event channel while a job runs.
pub const DRAIN_INTERVAL: Duration = Duration::from_millis(50);

/// The label of the folder prompt's confirm button.
const PROMPT_LABEL: &str = "Copy here";

/// What a failed job tells the user to do next.
const CHOOSE_ANOTHER: &str = "Choose another folder.";

// ---- words and numbers ---------------------------------------------------------------------

/// "1 item", "4 items": `format::items` for a count that is not a `usize`.
fn items_text(count: u64) -> String {
    format!(
        "{} {}",
        format::grouped(count),
        if count == 1 { "item" } else { "items" }
    )
}

/// `one` for 1, `many` for everything else, after the grouped count: "1 link", "2 links".
fn counted(count: u64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        format::grouped(count),
        if count == 1 { one } else { many }
    )
}

/// What a job does, for its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Rows of a disk, or files of this computer, copied to a folder.
    Copy,
    /// Files of this computer moved to a folder.
    Move,
    /// An archive's contents copied out of it.
    Extract,
    /// Host files made into a new archive.
    Compress,
    /// Host files copied onto a phone or camera.
    CopyIn,
    /// A folder's permissions passed on to what is inside it (NTFS).
    Permissions,
    /// Files sent to another device with Hop.
    Send,
    /// Files another device sent with Hop.
    Receive,
}

impl Kind {
    /// "Copied 12 items to Downloads".
    fn done(self) -> &'static str {
        match self {
            Self::Copy | Self::CopyIn => "Copied",
            Self::Move => "Moved",
            Self::Extract => "Extracted",
            Self::Compress => "Created",
            Self::Permissions => "Changed permissions in",
            Self::Send => "Sent",
            Self::Receive => "Received",
        }
    }

    /// The start of the notice of a job the user stopped.
    fn stopped(self) -> &'static str {
        match self {
            Self::Copy | Self::CopyIn => "Copy stopped",
            Self::Move => "Move stopped",
            Self::Extract => "Extract stopped",
            Self::Compress => "Compress stopped",
            Self::Permissions => "Permission change stopped",
            Self::Send => "Send stopped",
            Self::Receive => "Receive stopped",
        }
    }

    /// "Copying".
    fn doing(self) -> &'static str {
        match self {
            Self::Copy | Self::CopyIn => "Copying",
            Self::Move => "Moving",
            Self::Extract => "Extracting",
            Self::Compress => "Compressing",
            Self::Permissions => "Changing permissions in",
            Self::Send => "Sending",
            Self::Receive => "Receiving",
        }
    }

    /// What is said before there is anything to count.
    fn starting(self) -> &'static str {
        match self {
            Self::Copy | Self::CopyIn => "Starting the copy\u{2026}",
            Self::Move => "Starting the move\u{2026}",
            Self::Extract => "Starting the extract\u{2026}",
            Self::Compress => "Starting to compress\u{2026}",
            Self::Permissions => "Reading the folder\u{2026}",
            Self::Send => "Connecting\u{2026}",
            Self::Receive => "Starting to receive\u{2026}",
        }
    }
}

/// What is said when a permission change below a folder ends.
pub fn permissions_notice(job: JobId, dest: &Path, report: &BelowReport) -> Notice {
    let changed = items_text(report.changed);
    let place = destination_label(dest);
    let (mut kind, mut text) = if report.cancelled {
        (
            NoticeKind::Stopped,
            format!(
                "{}. {changed} in {place} have the new permissions, the rest keep the old ones.",
                Kind::Permissions.stopped()
            ),
        )
    } else {
        (
            NoticeKind::Done,
            format!("Changed the permissions of {changed} in {place}."),
        )
    };
    if report.skipped > 0 && !report.cancelled {
        text.push_str(&format!(
            " {} could not be changed and kept what they had.",
            items_text(report.skipped)
        ));
        kind = NoticeKind::Problems;
    }
    Notice {
        job,
        kind,
        text,
        details: None,
        reveal: None,
    }
}

/// The footer's progress line while a job runs: "Copying 1,204 items \u{b7} 3.1 GB", plus
/// "\u{b7} 2 more waiting" when jobs are queued behind it. Before the first file starts there is
/// nothing to count, so it says that the job is starting. A compress knows its total once the
/// archive writer has walked the files: "Compressing 1.2 GB of 3.1 GB".
pub fn progress_text(
    kind: Kind,
    items: u64,
    bytes: u64,
    total: Option<u64>,
    waiting: usize,
) -> String {
    let mut line = if items == 0 && bytes == 0 {
        kind.starting().to_owned()
    } else if kind == Kind::Permissions {
        format!("Changing permissions \u{b7} {}", items_text(items))
    } else if kind == Kind::Compress {
        match total {
            Some(total) => format!(
                "Compressing {} of {}",
                format::size(bytes),
                format::size(total)
            ),
            None => format!("Compressing {}", format::size(bytes)),
        }
    } else {
        format!(
            "{} {} \u{b7} {}",
            kind.doing(),
            items_text(items),
            format::size(bytes)
        )
    };
    push_waiting(&mut line, waiting);
    line
}

/// "\u{b7} 2 more waiting", when there are.
fn push_waiting(line: &mut String, waiting: usize) {
    if waiting > 0 {
        line.push_str(&format!(
            " \u{b7} {} more waiting",
            format::grouped(waiting as u64)
        ));
    }
}

/// The footer's line while more than one job runs: "3 transfers running \u{b7} 1.2 GB".
pub fn several_text(running: usize, bytes: u64, waiting: usize) -> String {
    let mut line = format!("{} transfers running", format::grouped(running as u64));
    if bytes > 0 {
        line.push_str(&format!(" \u{b7} {}", format::size(bytes)));
    }
    push_waiting(&mut line, waiting);
    line
}

/// A row's title: "Copying 1,204 items to minecraftWorlds". A count of 0 is not known.
pub fn title_text(kind: Kind, items: u64, dest: &Path) -> String {
    let place = destination_label(dest);
    if items == 0 {
        format!("{} to {place}", kind.doing())
    } else {
        format!("{} {} to {place}", kind.doing(), items_text(items))
    }
}

/// "1.2 GB of 3.1 GB", or what is written when there is no total.
fn bytes_part(progress: Progress) -> Option<String> {
    match progress.total_bytes {
        Some(total) if total > 0 => Some(format!(
            "{} of {}",
            format::size(progress.bytes),
            format::size(total)
        )),
        _ => (progress.bytes > 0).then(|| format::size(progress.bytes)),
    }
}

/// A running row's line: "1.2 GB of 3.1 GB \u{b7} 214 of 1,204 items \u{b7} 45 MB/s \u{b7}
/// About 2 min left", with the unknown parts left out.
pub fn running_status(
    kind: Kind,
    progress: Progress,
    per_second: Option<f64>,
    left: Option<Duration>,
) -> String {
    let items = match progress.total_items {
        Some(total) if total > 0 => Some(format!(
            "{} of {}",
            format::grouped(progress.items),
            items_text(total)
        )),
        _ => (progress.items > 0).then(|| items_text(progress.items)),
    };
    let parts: Vec<String> = [
        bytes_part(progress),
        items,
        per_second.map(speed_text),
        left.map(time_left_text),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        kind.starting().to_owned()
    } else {
        parts.join(" \u{b7} ")
    }
}

/// A paused row's line: "Paused \u{b7} 1.2 GB of 3.1 GB".
pub fn paused_status(progress: Progress) -> String {
    match bytes_part(progress) {
        Some(bytes) => format!("Paused \u{b7} {bytes}"),
        None => "Paused".to_owned(),
    }
}

/// A queued row's line: "Waiting (2)".
pub fn waiting_status(place: usize) -> String {
    format!("Waiting ({})", format::grouped(place as u64))
}

/// How much of a job of known size is written: `0.0..=1.0`. `None` when the total is not known
/// (a folder is among the items) or is zero.
pub fn fraction(bytes: u64, total: Option<u64>) -> Option<f32> {
    let total = total.filter(|&total| total > 0)?;
    Some((bytes as f64 / total as f64).clamp(0.0, 1.0) as f32)
}

/// The name of a folder for a sentence: its last part, or the whole path for a drive root.
pub fn destination_label(dest: &Path) -> String {
    dest.file_name().map_or_else(
        || dest.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The items and the byte total of a selection. The total is known only when every selected row
/// is a file whose size the listing gave: a folder's content is not counted until it is walked.
pub fn items_of<'a>(
    rows: impl IntoIterator<Item = (NodeId, &'a str, NodeKind, Option<u64>)>,
) -> (Vec<Item>, Option<u64>) {
    let mut items = Vec::new();
    let mut total = Some(0u64);
    for (node, name, kind, size) in rows {
        items.push(Item {
            node,
            name: name.to_owned(),
        });
        total = match (total, kind, size) {
            (Some(sum), NodeKind::File, Some(size)) => Some(sum.saturating_add(size)),
            _ => None,
        };
    }
    (items, total)
}

/// The things left out or not read, as the sentence fragments both the notice and the details
/// use: "4 could not be read", "2 links were not copied".
fn problem_parts(summary: &CopySummary) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = |count: u64, text: String| {
        if count > 0 {
            parts.push(text);
        }
    };
    let (failed, links, other, system) = (
        summary.failed,
        summary.skipped_links,
        summary.skipped_other,
        summary.skipped_system,
    );
    part(
        failed,
        format!("{} could not be read", format::grouped(failed)),
    );
    part(
        links,
        format!(
            "{} {} not copied",
            counted(links, "link", "links"),
            if links == 1 { "was" } else { "were" }
        ),
    );
    part(
        other,
        format!(
            "{} {} not copied",
            counted(other, "other item", "other items"),
            if other == 1 { "was" } else { "were" }
        ),
    );
    part(
        summary.without_extras,
        format!(
            "{} {} copied without some attributes or streams",
            counted(summary.without_extras, "item", "items"),
            if summary.without_extras == 1 {
                "was"
            } else {
                "were"
            }
        ),
    );
    part(
        system,
        format!(
            "{} {} left behind",
            counted(system, "housekeeping file", "housekeeping files"),
            if system == 1 { "was" } else { "were" }
        ),
    );
    parts
}

/// What the details panel says: the counts and the first failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    /// "Copied 1,198 of 1,204 items to Downloads"
    pub heading: String,
    /// One line per kind of problem: "4 could not be read".
    pub lines: Vec<String>,
    /// The volume path and the error text of the first failures.
    pub failures: Vec<(String, String)>,
    /// Failures past the ones listed.
    pub more: u64,
}

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// Everything was copied.
    Done,
    /// Some things were not copied; the notice has details.
    Problems,
    /// The user stopped the job.
    Stopped,
    /// The job could not run or could not go on (the destination, the host disk).
    Failed,
}

/// The footer's account of the last job, shown in place of the item count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The job it is about.
    pub job: JobId,
    /// How it ended.
    pub kind: NoticeKind,
    /// The sentence.
    pub text: String,
    /// The first path created in the destination, for "Show".
    pub reveal: Option<PathBuf>,
    /// The panel behind "Details", for a job with problems.
    pub details: Option<Details>,
}

/// The notice for a finished job. Housekeeping files left behind on purpose, and attributes or
/// streams that could not go with a copied item, are mentioned but do not make the copy a problem;
/// failures, links and other skipped entries do.
pub fn notice_for(kind: Kind, job: JobId, dest: &Path, summary: &CopySummary) -> Notice {
    let copied = summary.files.saturating_add(summary.folders);
    let reveal = summary.created.first().cloned();
    if summary.cancelled {
        return Notice {
            job,
            kind: NoticeKind::Stopped,
            text: format!(
                "{}. {} {} {}.",
                kind.stopped(),
                items_text(copied),
                if copied == 1 { "was" } else { "were" },
                kind.done().to_lowercase()
            ),
            reveal,
            details: None,
        };
    }
    let place = destination_label(dest);
    let parts = problem_parts(summary);
    let problems = summary
        .failed
        .saturating_add(summary.skipped_links)
        .saturating_add(summary.skipped_other)
        > 0;
    if !problems {
        let mut text = format!("{} {} to {place}.", kind.done(), items_text(copied));
        // What was left behind on purpose or could not go with an item that did arrive is a note.
        if summary.skipped_system > 0 || summary.without_extras > 0 {
            text.push(' ');
            text.push_str(&capitalised(&parts.join(", ")));
            text.push('.');
        }
        return Notice {
            job,
            kind: NoticeKind::Done,
            text,
            reveal,
            details: None,
        };
    }
    let total = copied
        .saturating_add(summary.failed)
        .saturating_add(summary.skipped_links)
        .saturating_add(summary.skipped_other)
        .saturating_add(summary.skipped_system);
    let heading = format!(
        "{} {} of {} to {place}",
        kind.done(),
        format::grouped(copied),
        items_text(total)
    );
    let listed = summary.first_failures.len() as u64;
    Notice {
        job,
        kind: NoticeKind::Problems,
        text: format!(
            "{} {} of {}. {}.",
            kind.done(),
            format::grouped(copied),
            items_text(total),
            capitalised(&parts.join(", "))
        ),
        reveal,
        details: Some(Details {
            heading,
            lines: parts.iter().map(|part| capitalised(part)).collect(),
            failures: summary
                .first_failures
                .iter()
                .map(|(path, text)| (path.clone(), crate::state::efs_keys::reword_failure(text)))
                .collect(),
            more: summary.failed.saturating_sub(listed),
        }),
    }
}

/// The notice for a job `copy_out` refused (the destination is not a writable folder, the host
/// disk is full): the engine's words, then what to do.
pub fn failure_notice(kind: Kind, job: JobId, dest: &Path, error: &str) -> Notice {
    let error = error.trim_end_matches('.');
    let text = match kind {
        Kind::Copy => format!(
            "Could not copy to {}: {error}. {CHOOSE_ANOTHER}",
            destination_label(dest)
        ),
        Kind::Extract => format!(
            "Could not extract to {}: {error}. {CHOOSE_ANOTHER}",
            destination_label(dest)
        ),
        Kind::Compress => format!("Could not compress: {error}."),
        Kind::CopyIn => format!("Could not copy to {}: {error}.", destination_label(dest)),
        Kind::Permissions => format!("Could not change the permissions: {error}."),
        Kind::Move => format!("Could not move to {}: {error}.", destination_label(dest)),
        Kind::Send => format!("Could not send to {}: {error}.", destination_label(dest)),
        Kind::Receive => format!("Could not receive: {error}."),
    };
    Notice {
        job,
        kind: NoticeKind::Failed,
        text,
        reveal: None,
        details: None,
    }
}

/// The notice for a copy, move or duplicate between files of this computer. A copy counts the
/// files and folders it wrote, a move the items it took.
pub fn host_notice(kind: Kind, job: JobId, dest: &Path, done: &host_job::Done) -> Notice {
    let count = if kind == Kind::Move {
        done.moved.len() as u64
    } else {
        done.entries
    };
    let place = destination_label(dest);
    let (ended, text) = if done.cancelled {
        let text = format!(
            "{}. {} {} {}.",
            kind.stopped(),
            items_text(count),
            if count == 1 { "was" } else { "were" },
            kind.done().to_lowercase()
        );
        (NoticeKind::Stopped, text)
    } else if let Some(error) = &done.error {
        let verb = if kind == Kind::Move { "move" } else { "copy" };
        let text = format!(
            "Could not {verb} to {place}: {}.",
            error.trim_end_matches('.')
        );
        (NoticeKind::Failed, text)
    } else {
        let text = format!("{} {} to {place}.", kind.done(), items_text(count));
        (NoticeKind::Done, text)
    };
    Notice {
        job,
        kind: ended,
        text,
        reveal: done.made.first().cloned(),
        details: None,
    }
}

/// The notice for an archive that was made.
pub fn created_notice(job: JobId, made: &CreateResult) -> Notice {
    let name = destination_label(&made.path);
    Notice {
        job,
        kind: NoticeKind::Done,
        text: if made.volumes > 1 {
            format!("Created {name} and {} more volumes.", made.volumes - 1)
        } else {
            format!("Created {name}.")
        },
        reveal: Some(made.path.clone()),
        details: None,
    }
}

/// The notice for a compress the user stopped. Nothing was left behind.
pub fn compress_stopped_notice(job: JobId) -> Notice {
    Notice {
        job,
        kind: NoticeKind::Stopped,
        text: format!("{}.", Kind::Compress.stopped()),
        reveal: None,
        details: None,
    }
}

/// `text` with its first letter in upper case.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Whether the copy button and key can act now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// The source is the computer's own filesystem: there is nothing to copy out of (R8 copies
    /// there). No button, no menu item.
    NotHere,
    /// Nothing is selected. The button is greyed and says why.
    Nothing,
    /// Something is selected.
    Ready,
}

/// What the details pane and the key offer, from the source and the selection.
pub fn offer(on_host: bool, selected: usize) -> Offer {
    if on_host {
        Offer::NotHere
    } else if selected == 0 {
        Offer::Nothing
    } else {
        Offer::Ready
    }
}

/// The tooltip of the greyed copy button.
pub const NOTHING_SELECTED: &str = "Select the files or folders to copy first.";

/// The options a job runs with. `hidden` stays at the engine's default (everything the user can
/// see is copied, hidden items included) and so do the host's naming rules.
fn options_for(forks: bool, copy_system_items: bool) -> CopyOptions {
    CopyOptions {
        forks,
        copy_system_items,
        // A copy the user started to a place the user chose may read EFS files with the keys
        // they offered; nothing else (previews, thumbnails, drags) may.
        decrypt: true,
        ..CopyOptions::default()
    }
}

// ---- the selection -------------------------------------------------------------------------

/// What the user selected, read from memory on the UI thread: everything a job needs to run on
/// its own.
#[derive(Clone)]
pub struct Selection {
    /// The source the rows were selected in: a drop back onto it is not a copy across volumes.
    pub source: SourceId,
    /// The filesystem the rows belong to.
    pub fs: Arc<dyn FileSystem>,
    /// The selected rows, in display order. In search results too: on a disk a hit's node is the
    /// volume's own.
    pub items: Vec<Item>,
    /// The total bytes when only files are selected.
    pub total_bytes: Option<u64>,
    /// The volume has resource forks (the fork question applies).
    pub resource_forks: bool,
    /// The disk or archive read, for the queue rule and the row's route.
    pub from: Place,
    /// What the drag stage and the virtual files (Explorer's paste and drop) copy with: the
    /// engine's defaults until [`Selection::with_options_of`] sets the session's choices.
    pub options: CopyOptions,
    /// Where a drop on the Recycle Bin row sends these rows: the volume's own bin (H3), through
    /// its writer, from the folder shown. `None` when the volume is not open for writing or has no
    /// bin (a phone, an archive).
    pub bin: Option<BinRoute>,
}

/// How rows of a writable volume reach that volume's own bin.
#[derive(Clone)]
pub struct BinRoute {
    pub writer: PortableWriter,
    /// The folder the rows are in (the engine refuses rows already inside the bin).
    pub dir: NodeId,
    /// The folder names from the volume's top folder down to `dir` (put-back records).
    pub path: Vec<String>,
}

impl Selection {
    /// The selection of `listing`, or `None` when the source is the computer's own filesystem or
    /// nothing is selected. Only reads memory.
    pub fn from_listing(listing: &Listing, cx: &App) -> Option<Self> {
        let location = listing.location()?;
        let source = location.source();
        if listing.source_facts(cx)?.host {
            return None;
        }
        let rows = listing
            .selected_positions(usize::MAX)
            .into_iter()
            .filter_map(|position| listing.row(position));
        let (items, total_bytes) = items_of(rows.map(|row| {
            (
                row.entry.node,
                row.entry.name,
                row.entry.kind,
                row.entry.size,
            )
        }));
        if items.is_empty() {
            return None;
        }
        let fs = Arc::clone(location.fs());
        let info = fs.info();
        let from = Place {
            device: listing.sources().read(cx).device_of(source),
            label: info.name.to_string(),
        };
        let bin = listing
            .sources()
            .read(cx)
            .writer_of(source)
            .filter(|writer| writer.can_trash())
            .map(|writer| BinRoute {
                writer: writer.clone(),
                dir: location.node(),
                path: location.path_names(),
            });
        Some(Self {
            source,
            fs,
            items,
            total_bytes,
            resource_forks: info.resource_forks,
            from,
            options: CopyOptions::default(),
            bin,
        })
    }

    /// The same selection with the options a job of `transfers` would run with: the fork choice
    /// made this session (when the volume has forks) and "Also copy housekeeping files". The
    /// drag and the clipboard hand the rows to other programs with the same rules as the
    /// Transfers queue.
    #[must_use]
    pub fn with_options_of(mut self, transfers: &Transfers) -> Self {
        self.options = options_for(
            self.resource_forks && transfers.forks_on(),
            transfers.system_items_on(),
        );
        self
    }
}

// ---- jobs ----------------------------------------------------------------------------------

/// Drain ticks a job runs before the Transfers window is asked for: 0.5 s, so a short copy
/// never flashes it.
const SHOW_AFTER_TICKS: u32 = 10;

/// Drain ticks a row of a job that ended cleanly (or was stopped) stays: 2 s.
const LINGER_TICKS: u32 = 40;

/// Drain ticks before such a row leaves at which it says so, for the window to fade it: 200 ms.
const LEAVING_TICKS: u32 = 4;

/// How often a paused job looks whether it may go on.
const PAUSE_POLL: Duration = Duration::from_millis(50);

/// How often a Hop job reads its transfer's counters.
const HOP_POLL: Duration = Duration::from_millis(100);

/// Which job something belongs to. Never reused in a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JobId(pub u64);

/// What the footer and the rows count while a job runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    /// Files started.
    pub items: u64,
    /// Files there are to copy, when the job counted them.
    pub total_items: Option<u64>,
    /// Bytes written so far.
    pub bytes: u64,
    /// The job's byte total, when it is known.
    pub total_bytes: Option<u64>,
}

/// The volume, image or archive a copy onto a volume reads its rows from.
#[derive(Clone)]
pub struct FromVolume {
    /// The filesystem the rows belong to.
    pub fs: Arc<dyn FileSystem>,
    /// Its device, held while the job runs, and its name for the row's route.
    pub place: Place,
}

/// What a job does.
#[derive(Clone)]
pub enum Work {
    /// Copy these rows of a disk to the destination folder.
    Copy {
        fs: Arc<dyn FileSystem>,
        items: Vec<Item>,
    },
    /// Copy these rows into a stage folder for another program that pastes them (x9 A3). No
    /// window is told and no footer line is left: the other program shows the result.
    Stage {
        fs: Arc<dyn FileSystem>,
        items: Vec<Item>,
        owed: Arc<Owed>,
    },
    /// Copy the top level of an archive to the destination folder, or into a new folder there
    /// named from `stem` (`mode` and the top level decide, see [`extract_plan`]).
    Extract {
        fs: Arc<dyn FileSystem>,
        mode: ExtractMode,
        stem: String,
    },
    /// Make `sources` (host files, all in one folder) into the archive at the destination path.
    Compress {
        format: WriteFormat,
        sources: Vec<PathBuf>,
        level: u8,
        password: Option<String>,
        /// Volume size in bytes; `None` makes one file.
        split: Option<u64>,
    },
    /// Copy host files and folders into the folder `dir` of a phone or camera storage. The job's
    /// destination is only the storage's name, for the words.
    CopyIn {
        writer: PortableWriter,
        /// The source the folder is shown in, so its listing can be read again.
        source: SourceId,
        dir: NodeId,
        sources: Vec<PathBuf>,
        /// Host items to put on the volume under another name (path, new name): what the user
        /// chose when asked about names the volume cannot hold.
        renames: Vec<(PathBuf, String)>,
        /// Rows of a volume (node and name) copied into `dir` instead of host files. Without
        /// `from` they are of the same volume, and a file shares its blocks where the volume can
        /// (APFS clones).
        within: Vec<(NodeId, String)>,
        /// The other open volume the rows in `within` are read from.
        from: Option<FromVolume>,
    },
    /// Give the folder `node` of an NTFS volume the permissions `descriptor` and pass them on to
    /// what is inside. The job's destination is only the folder's name, for the words.
    Permissions {
        writer: PortableWriter,
        node: NodeId,
        descriptor: Vec<u8>,
        mode: Below,
    },
    /// Copy, move or duplicate host items; the destination is the folder they go into (for a
    /// duplicate, the folder they are in).
    Host {
        items: Vec<HostPath>,
        op: HostOp,
        conflict: Resolve,
    },
    /// A Hop transfer with another device, either way (`hop_job.rs`).
    Hop(HopWork),
}

impl Work {
    /// What kind of job it is, for its words.
    pub fn kind(&self) -> Kind {
        match self {
            Self::Copy { .. } | Self::Stage { .. } => Kind::Copy,
            Self::Extract { .. } => Kind::Extract,
            Self::Compress { .. } => Kind::Compress,
            Self::CopyIn { .. } => Kind::CopyIn,
            Self::Permissions { .. } => Kind::Permissions,
            Self::Host {
                op: HostOp::Move, ..
            } => Kind::Move,
            Self::Host { .. } => Kind::Copy,
            Self::Hop(HopWork::Send(_)) => Kind::Send,
            Self::Hop(HopWork::Receive(_)) => Kind::Receive,
        }
    }

    /// How many items the user asked for; 0 when that is not known (an archive).
    fn asked(&self) -> u64 {
        let count = match self {
            Self::Copy { items, .. } | Self::Stage { items, .. } => items.len(),
            Self::Extract { .. } | Self::Permissions { .. } => 0,
            Self::Compress { sources, .. } => sources.len(),
            Self::CopyIn {
                sources, within, ..
            } => sources.len() + within.len(),
            Self::Host { items, .. } => items.len(),
            Self::Hop(hop) => return hop.asked(),
        };
        count as u64
    }

    /// The first file of this computer the job reads.
    fn first_host_source(&self) -> Option<&Path> {
        match self {
            Self::Copy { .. }
            | Self::Stage { .. }
            | Self::Extract { .. }
            | Self::Permissions { .. }
            | Self::Hop(_) => None,
            Self::Compress { sources, .. } | Self::CopyIn { sources, .. } => {
                sources.first().map(PathBuf::as_path)
            }
            Self::Host { items, .. } => items.first().map(HostPath::path),
        }
    }
}

/// The end of a job that the paths cannot name: the disk or archive it reads, or the phone it
/// writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Its device, for the queue rule ([`Sources::device_of`](super::sources::Sources)).
    pub device: String,
    /// Its name, for the row's route.
    pub label: String,
}

/// A job to queue: the work, where it goes, and who asked.
pub struct Spec {
    pub work: Work,
    /// The destination folder; for a compress, the path of the archive to make.
    pub dest: PathBuf,
    /// The byte total when it is known before the job starts.
    pub total_bytes: Option<u64>,
    /// The volume has resource forks (the fork question applies); copies only.
    pub resource_forks: bool,
    /// The window to tell when the job is over (its toast); `None` for none.
    pub origin: Option<AnyWindowHandle>,
    /// The disk, archive or phone end; `None` for a job between files of this computer.
    pub place: Option<Place>,
}

/// The devices `work` reads or writes. Reads only the text of the paths.
fn devices_of(work: &Work, dest: &Path, place: Option<&Place>) -> Vec<String> {
    // A Hop transfer waits for no disk: a receive is already running when it is queued.
    if matches!(work, Work::Hop(_)) {
        return Vec::new();
    }
    let mut devices: Vec<String> = place
        .map(|place| place.device.clone())
        .into_iter()
        .collect();
    devices.extend(work.first_host_source().map(device_key));
    if let Work::CopyIn {
        from: Some(from), ..
    } = work
    {
        devices.push(from.place.device.clone());
    }
    // A copy onto a phone has no destination path: `place` is its destination. Nor has a
    // permission change, which stays on its volume.
    if !matches!(work, Work::CopyIn { .. } | Work::Permissions { .. }) {
        devices.push(device_key(dest));
    }
    devices
}

/// "Photos \u{2192} Downloads".
fn route_of(work: &Work, dest: &Path, place: Option<&Place>) -> String {
    let host = || {
        work.first_host_source()
            .and_then(Path::parent)
            .map_or_else(String::new, destination_label)
    };
    let (from, to) = match (work, place) {
        (Work::Hop(hop @ HopWork::Send(_)), _) => (hop.source_label(), hop.device().to_owned()),
        (Work::Hop(hop @ HopWork::Receive(_)), _) => {
            (hop.device().to_owned(), destination_label(dest))
        }
        (
            Work::CopyIn {
                from: Some(from), ..
            },
            _,
        ) => (from.place.label.clone(), destination_label(dest)),
        (Work::CopyIn { .. }, _) => (host(), destination_label(dest)),
        (Work::Permissions { .. }, Some(place)) => {
            return format!("{} \u{b7} {}", place.label, destination_label(dest));
        }
        // The stage folder's name says nothing: the files are for whoever pasted, and the copy
        // is the preparation they wait for.
        (Work::Stage { .. }, Some(place)) => (place.label.clone(), "Preparing copy".to_owned()),
        (_, Some(place)) => (place.label.clone(), destination_label(dest)),
        (_, None) => (host(), destination_label(dest)),
    };
    format!("{from} \u{2192} {to}")
}

/// What the window that asked is told when an extract, a compress or a copy onto a device ends
/// well.
fn finished_of(kind: Kind, job: &Job, notice: &Notice, created: Vec<PathBuf>) -> Finished {
    let reveal = notice.reveal.clone();
    let name = destination_label(reveal.as_deref().unwrap_or(&job.dest));
    let folder = match kind {
        // The archive is made at `dest`: its folder is what changed.
        Kind::Compress => job
            .dest
            .parent()
            .map_or_else(|| job.dest.clone(), Path::to_path_buf),
        _ => job.dest.clone(),
    };
    let device = match &job.work {
        Work::CopyIn { source, dir, .. } => Some((*source, *dir)),
        _ => None,
    };
    let text = if kind == Kind::CopyIn {
        notice.text.trim_end_matches('.').to_owned()
    } else {
        format!("{} {name}", kind.done())
    };
    let label = if kind == Kind::Compress {
        "Compress"
    } else {
        "Extract"
    };
    let steps = if created.is_empty() {
        Vec::new()
    } else {
        vec![Step::Copied { created, label }]
    };
    Finished {
        steps,
        text: Some(text),
        reveal,
        folders: vec![folder],
        device,
        origin: job.origin,
        host: None,
    }
}

/// The toast of a job between files of this computer: the action, and the links a copy left out.
fn finished_text(action: Option<&str>, left_out: u64) -> Option<String> {
    let note = match left_out {
        0 => return action.map(str::to_owned),
        1 => "1 link not copied".to_owned(),
        n => format!("{} links not copied", crate::format::grouped(n)),
    };
    Some(match action {
        Some(action) => format!("{action}. {note}"),
        None => note,
    })
}

/// What the windows are told when a job between files of this computer ends, however it ends.
fn host_finished(job: &Job, items: &[HostPath], op: HostOp, done: &host_job::Done) -> Finished {
    let mut steps = Vec::new();
    // One step for the whole paste or drop, with the names the items really got.
    if !done.moved.is_empty() {
        steps.push(Step::Moved {
            pairs: done.moved.clone(),
        });
    }
    if !done.copied.is_empty() {
        steps.push(Step::Copied {
            created: done.copied.clone(),
            label: if op == HostOp::Duplicate {
                "Duplicate"
            } else {
                "Copy"
            },
        });
    }
    // The files a Replace binned: undo brings them back after it takes the new ones away.
    let steps = steps
        .into_iter()
        .map(|step| step.with_replaced(&done.replaced))
        .collect::<Vec<_>>();
    let mut folders = vec![job.dest.clone()];
    // A move changes where the items were too; a duplicate is made beside each item.
    if op != HostOp::Copy {
        for parent in items.iter().filter_map(|item| item.path().parent()) {
            if !folders.iter().any(|folder| folder == parent) {
                folders.push(parent.to_path_buf());
            }
        }
    }
    let select = done
        .made
        .first()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let spent = if op == HostOp::Move {
        items.iter().map(|item| item.path().to_path_buf()).collect()
    } else {
        Vec::new()
    };
    let undoable = !steps.is_empty();
    Finished {
        text: finished_text(steps.last().map(Step::label), done.links_left_out),
        steps,
        reveal: None,
        folders,
        device: None,
        origin: job.origin,
        host: Some(HostEnd {
            select,
            dest: job.dest.clone(),
            spent,
            undoable,
        }),
    }
}

/// One job, waiting or running.
struct Job {
    id: JobId,
    work: Work,
    dest: PathBuf,
    options: CopyOptions,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    progress: Progress,
    origin: Option<AnyWindowHandle>,
    /// The folder an extract made for itself, once it has.
    made: Option<PathBuf>,
    /// What it reads and writes, for the queue rule.
    devices: Vec<String>,
    /// "source \u{2192} destination".
    route: String,
}

impl Job {
    /// The row of the transfer window, with what its state adds.
    fn row(&self, state: RowState, status: String, fraction: Option<f32>) -> Row {
        let kind = self.work.kind();
        let count = self
            .progress
            .total_items
            .filter(|&files| files > 0)
            .unwrap_or_else(|| self.work.asked());
        Row {
            id: self.id,
            kind,
            state,
            title: match &self.work {
                Work::Stage { .. } => {
                    format!("{} {} for pasting", kind.doing(), items_text(count))
                }
                Work::Permissions { .. } => {
                    format!("{} {}", kind.doing(), destination_label(&self.dest))
                }
                Work::Hop(HopWork::Send(send)) => {
                    let what = if count == 0 {
                        String::new()
                    } else {
                        format!(" {}", items_text(count))
                    };
                    format!("{}{what} to {}", kind.doing(), send.device)
                }
                Work::Hop(HopWork::Receive(receive)) => {
                    let what = if count == 0 {
                        String::new()
                    } else {
                        format!(" {}", items_text(count))
                    };
                    format!("{}{what} from {}", kind.doing(), receive.device)
                }
                _ => title_text(kind, count, &self.dest),
            },
            route: self.route.clone(),
            status,
            fraction,
            details: None,
            leaving: false,
        }
    }
}

/// Raised when permissions on a volume changed, so a window that shows them reads them again.
#[derive(Default)]
pub struct PermissionsChanged(u64);

impl gpui::Global for PermissionsChanged {}

impl PermissionsChanged {
    /// Tells whoever observes the global.
    pub fn announce(cx: &mut gpui::App) {
        let this = cx.default_global::<Self>();
        this.0 = this.0.wrapping_add(1);
    }
}

/// How a job that ran ended.
enum Outcome {
    /// A copy or an extract ended (or was cancelled): its summary.
    Copied(CopySummary),
    /// An archive was made.
    Created(CreateResult),
    /// A compress was cancelled; nothing was left behind.
    CompressStopped,
    /// A job between files of this computer ended, however it ended.
    Host(host_job::Done),
    /// A permission change below a folder ended or was stopped.
    Permissions(BelowReport),
    /// A Hop transfer ended, whichever way.
    Hop(HopEnd),
}

/// What the job thread sends back.
enum Msg {
    /// A file started.
    Item,
    /// How many items are done so far.
    Items(u64),
    /// Cumulative bytes written (or read, for a compress).
    Bytes(u64),
    /// The byte total, once it is known.
    Total(u64),
    /// How many files there are to copy.
    Files(u64),
    /// An extract made this folder for its files.
    Made(PathBuf),
    /// The job is over: its outcome, or the words for why it could not run.
    Done(Result<Outcome, String>),
}

/// A job being run and the channel its events arrive on.
impl Job {
    /// It reads or writes one of `devices` (`device_key`s). Every path counts, not only the ones
    /// the queue rule orders jobs by: a second source folder may sit on another disk.
    fn uses(&self, devices: &[String]) -> bool {
        let on = |path: &Path| devices.contains(&device_key(path));
        if self.devices.iter().any(|device| devices.contains(device)) {
            return true;
        }
        match &self.work {
            Work::Compress { sources, .. } | Work::CopyIn { sources, .. } => {
                sources.iter().any(|path| on(path))
            }
            Work::Host { items, .. } => items.iter().any(|item| on(item.path())),
            Work::Hop(HopWork::Send(send)) => send.roots.iter().any(|path| on(path)),
            Work::Hop(HopWork::Receive(receive)) => on(&receive.folder),
            _ => false,
        }
    }
}

struct Running {
    job: Job,
    rx: Receiver<Msg>,
    /// The work itself on the background executor. Held so that it lives as long as the job.
    task: Option<Task<()>>,
    /// Drain ticks since it started.
    ticks: u32,
    speed: Speed,
}

/// A row of a job that is over.
struct Ended {
    row: Row,
    /// Drain ticks until it leaves; `None` stays until dismissed.
    ticks_left: Option<u32>,
}

/// Holds the calling job thread while it is paused. False once the job is cancelled.
fn gate(cancel: &AtomicBool, pause: &AtomicBool) -> bool {
    while pause.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(PAUSE_POLL);
    }
    !cancel.load(Ordering::Relaxed)
}

/// A job ready to run on a background thread. Owns everything it needs.
pub struct Launch {
    work: Work,
    dest: PathBuf,
    options: CopyOptions,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    tx: Sender<Msg>,
    /// The disks and images open when the job started: a move never touches one.
    open: Vec<PathBuf>,
}

/// Most top-level entries of an archive an extract reads before it gives up.
const MAX_TOP_LEVEL: usize = 100_000;

/// The top level of `fs`: the items to copy and whether each is a folder.
fn list_top_level(fs: &dyn FileSystem) -> Result<(Vec<Item>, Vec<bool>), String> {
    let mut stream = fs.read_dir(fs.root()).map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    let mut folders = Vec::new();
    loop {
        let mut batch = DirBatch::new();
        let progress = stream
            .next_batch(&mut batch, 256)
            .map_err(|error| error.to_string())?;
        for entry in batch.iter() {
            items.push(Item {
                node: entry.node,
                name: entry.name.to_owned(),
            });
            folders.push(entry.is_browsable());
        }
        if items.len() > MAX_TOP_LEVEL {
            return Err("the archive has too many entries at its top level".to_owned());
        }
        if progress == DirProgress::Done {
            return Ok((items, folders));
        }
    }
}

/// Makes the folder `stem` (or `stem (2)`, ...) in `dest`.
fn make_folder(dest: &Path, stem: &str) -> Result<PathBuf, String> {
    for _ in 0..1000 {
        let path = dest.join(crate::ops::unique_name(dest, stem));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            // Someone else took the name between the check and the make: look again.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("no free folder name".to_owned())
}

impl Launch {
    /// Runs the work, sending events to the entity. Blocking: run it on the background executor.
    pub fn run(self) {
        // What the job reads rows of is not deleted from while it runs.
        let _reading: Option<ReadHold> = match &self.work {
            Work::Copy { fs, .. } | Work::Stage { fs, .. } => Some(ReadHold::new(fs)),
            Work::CopyIn {
                from: Some(from), ..
            } => Some(ReadHold::new(&from.fs)),
            Work::CopyIn { writer, within, .. } if !within.is_empty() => {
                writer.volume_fs().map(ReadHold::new)
            }
            _ => None,
        };
        let result = match &self.work {
            Work::Copy { fs, items } => self.copy(fs.as_ref(), items, &self.dest),
            Work::Stage { fs, items, owed } => {
                let result = self.copy(fs.as_ref(), items, &self.dest);
                owed.0.finish_copy(match &result {
                    Ok(Outcome::Copied(summary)) => Ok(summary),
                    Err(error) => Err(error),
                    // `copy` has no other outcome.
                    Ok(_) => return,
                });
                result
            }
            Work::Extract { fs, mode, stem } => self.extract(fs.as_ref(), *mode, stem),
            Work::Compress {
                format,
                sources,
                level,
                password,
                split,
            } => self.compress(*format, sources, *level, password.clone(), *split),
            Work::CopyIn {
                writer,
                dir,
                sources,
                renames,
                within,
                from,
                ..
            } => self.copy_in(writer, *dir, sources, renames, within, from.as_ref()),
            Work::Host {
                items,
                op,
                conflict,
            } => Ok(Outcome::Host(self.host(items, *op, conflict))),
            Work::Permissions {
                writer,
                node,
                descriptor,
                mode,
            } => self.permissions(writer, *node, descriptor, *mode),
            Work::Hop(HopWork::Send(send)) => Ok(Outcome::Hop(self.hop_send(send))),
            Work::Hop(HopWork::Receive(receive)) => Ok(Outcome::Hop(self.hop_receive(receive))),
        };
        self.tx.send(Msg::Done(result)).ok();
    }

    /// Tells the queue what a Hop transfer has moved so far; only what changed.
    fn hop_report(&self, progress: &atlas_hop::session::Progress, last: &mut [u64; 4]) {
        let now = [
            progress.total_bytes.load(Ordering::Relaxed),
            progress.total_files.load(Ordering::Relaxed),
            progress.done_bytes.load(Ordering::Relaxed),
            progress.done_files.load(Ordering::Relaxed),
        ];
        if now[0] != last[0] && now[0] > 0 {
            self.tx.send(Msg::Total(now[0])).ok();
        }
        if now[1] != last[1] && now[1] > 0 {
            self.tx.send(Msg::Files(now[1])).ok();
        }
        if now[2] != last[2] {
            self.tx.send(Msg::Bytes(now[2])).ok();
        }
        if now[3] != last[3] {
            self.tx.send(Msg::Items(now[3])).ok();
        }
        *last = now;
    }

    /// Sends to a trusted device. The addresses are tried in order while nothing has moved.
    fn hop_send(&self, work: &SendWork) -> HopEnd {
        let mut last = [0u64; 4];
        let mut result = Err(atlas_hop::session::HopError::Connection(
            "no address to reach the device".to_owned(),
        ));
        let mut moved = (0, 0);
        for addr in &work.addrs {
            if self.cancel.load(Ordering::Relaxed) {
                result = Err(atlas_hop::session::HopError::Cancelled);
                break;
            }
            let transfer = match work.service.send(&work.to, *addr, &work.roots) {
                Ok(transfer) => transfer,
                Err(error) => {
                    result = Err(error);
                    break;
                }
            };
            let progress = Arc::clone(transfer.progress());
            while !transfer.is_finished() {
                if self.cancel.load(Ordering::Relaxed) {
                    transfer.cancel();
                }
                self.hop_report(&progress, &mut last);
                std::thread::sleep(HOP_POLL);
            }
            self.hop_report(&progress, &mut last);
            moved = (
                progress.done_files.load(Ordering::Relaxed),
                progress.done_bytes.load(Ordering::Relaxed),
            );
            result = transfer.wait();
            let unreachable =
                moved.1 == 0 && matches!(&result, Err(atlas_hop::session::HopError::Connection(_)));
            if !unreachable {
                break;
            }
        }
        let end = HopEnd::from_send(work, result, moved);
        work.log.record(&end);
        end
    }

    /// Watches a transfer the service accepted until the service says how it ended.
    fn hop_receive(&self, work: &ReceiveWork) -> HopEnd {
        let ended = work
            .ended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let mut last = [0u64; 4];
        let result = match ended {
            None => Err(atlas_hop::session::HopError::Busy),
            Some(ended) => loop {
                if self.cancel.load(Ordering::Relaxed) {
                    work.cancel.cancel();
                }
                self.hop_report(&work.progress, &mut last);
                match ended.recv_timeout(HOP_POLL) {
                    Ok(result) => break result,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break Err(atlas_hop::session::HopError::Connection(
                            "Hop stopped".to_owned(),
                        ));
                    }
                }
            },
        };
        self.hop_report(&work.progress, &mut last);
        let moved = (
            work.progress.done_files.load(Ordering::Relaxed),
            work.progress.done_bytes.load(Ordering::Relaxed),
        );
        let end = HopEnd::from_receive(work, result, moved);
        work.log.record(&end);
        end
    }

    fn permissions(
        &self,
        writer: &PortableWriter,
        node: NodeId,
        descriptor: &[u8],
        mode: Below,
    ) -> Result<Outcome, String> {
        writer
            .set_security_below(node, descriptor, mode, &mut |report| {
                if !gate(&self.cancel, &self.pause) {
                    return ControlFlow::Break(());
                }
                let done = report
                    .changed
                    .saturating_add(report.unchanged)
                    .saturating_add(report.skipped);
                self.tx.send(Msg::Items(done)).ok();
                ControlFlow::Continue(())
            })
            .map(Outcome::Permissions)
            .map_err(|error| error.to_string())
    }

    fn host(&self, items: &[HostPath], op: HostOp, conflict: &Resolve) -> host_job::Done {
        // The windows ask before queueing; a disk may have been opened while the job waited.
        if op == HostOp::Move
            && let Some(item) = crate::ops::open_conflict(items, &self.open)
        {
            return host_job::Done {
                error: Some(format!(
                    "\u{201c}{}\u{201d} is open in Disk Atlas. Close it first.",
                    destination_label(item.path())
                )),
                ..host_job::Done::default()
            };
        }
        if let Some(namesake) =
            crate::ops::replace_conflict(items, &self.dest, conflict.default, &self.open)
        {
            return host_job::Done {
                error: Some(format!(
                    "\u{201c}{}\u{201d} is open in Disk Atlas and would be replaced. Close it first.",
                    destination_label(&namesake)
                )),
                ..host_job::Done::default()
            };
        }
        let dir = HostPath::external(self.dest.clone());
        let mut resolve = conflict.clone();
        resolve.open = std::sync::Arc::new(self.open.clone());
        host_job::run(items, &dir, op, resolve, &mut |event| {
            if !gate(&self.cancel, &self.pause) {
                return false;
            }
            match event {
                host_job::Event::Total { files, bytes } => {
                    self.tx.send(Msg::Files(files)).ok();
                    self.tx.send(Msg::Total(bytes)).ok();
                }
                host_job::Event::File => {
                    self.tx.send(Msg::Item).ok();
                }
                host_job::Event::Bytes(bytes) => {
                    self.tx.send(Msg::Bytes(bytes)).ok();
                }
                host_job::Event::Check => {}
            }
            true
        })
    }

    fn copy(&self, fs: &dyn FileSystem, items: &[Item], dest: &Path) -> Result<Outcome, String> {
        // A pause holds the engine inside the event; it looks at `cancel` itself afterwards.
        let mut on_event = |event: CopyEvent<'_>| match event {
            CopyEvent::Started { .. } => {
                gate(&self.cancel, &self.pause);
                self.tx.send(Msg::Item).ok();
            }
            CopyEvent::Bytes { total_bytes } => {
                self.tx.send(Msg::Bytes(total_bytes)).ok();
                gate(&self.cancel, &self.pause);
            }
            // Failures and skips are in the summary, with their text.
            _ => {}
        };
        copy_out(fs, items, dest, &self.options, &self.cancel, &mut on_event)
            .map(Outcome::Copied)
            .map_err(|error| error.to_string())
    }

    /// Copies host files onto a device. Cancelling keeps what was finished and says so.
    fn copy_in(
        &self,
        writer: &PortableWriter,
        dir: NodeId,
        sources: &[PathBuf],
        renames: &[(PathBuf, String)],
        within: &[(NodeId, String)],
        from: Option<&FromVolume>,
    ) -> Result<Outcome, String> {
        let done_files = std::cell::Cell::new(0u64);
        let total_sent = std::cell::Cell::new(0u64);
        let progress = |p: CopyingIn| {
            if total_sent.replace(p.total_bytes) != p.total_bytes {
                self.tx.send(Msg::Total(p.total_bytes)).ok();
            }
            if p.files_done > done_files.get() {
                done_files.set(p.files_done);
                self.tx.send(Msg::Item).ok();
            }
            self.tx.send(Msg::Bytes(p.bytes_done)).ok();
            gate(&self.cancel, &self.pause)
        };
        let copied = if let Some(from) = from {
            writer.copy_between(&from.fs, dir, within, &progress)
        } else if within.is_empty() && !renames.is_empty() {
            let renames: std::collections::HashMap<PathBuf, String> =
                renames.iter().cloned().collect();
            writer.copy_in_renamed(dir, sources, &renames, &progress)
        } else if within.is_empty() {
            writer.copy_in(dir, sources, &progress)
        } else {
            writer.copy_within(dir, within, &progress)
        };
        match copied {
            Ok(report) => Ok(Outcome::Copied(summary_of(report))),
            Err(EngineError::Cancelled) => {
                let mut summary = CopySummary::default();
                summary.files = done_files.get();
                summary.cancelled = true;
                Ok(Outcome::Copied(summary))
            }
            Err(error) => Err(crate::state::sources::write_error_text(&error)),
        }
    }

    fn extract(
        &self,
        fs: &dyn FileSystem,
        mode: ExtractMode,
        stem: &str,
    ) -> Result<Outcome, String> {
        let (items, folders) = list_top_level(fs)?;
        let target = match extract_plan(mode, &folders) {
            ExtractPlan::Direct => self.dest.clone(),
            ExtractPlan::Wrapped => {
                let made = make_folder(&self.dest, stem)?;
                self.tx.send(Msg::Made(made.clone())).ok();
                made
            }
        };
        self.copy(fs, &items, &target)
    }

    fn compress(
        &self,
        format: WriteFormat,
        sources: &[PathBuf],
        level: u8,
        password: Option<String>,
        split: Option<u64>,
    ) -> Result<Outcome, String> {
        let tx = self.tx.clone();
        let (cancel, pause) = (Arc::clone(&self.cancel), Arc::clone(&self.pause));
        let sent_total = AtomicU64::new(0);
        let progress: ProgressFn = Arc::new(move |done, total| {
            tx.send(Msg::Bytes(done)).ok();
            if let Some(total) = total
                && sent_total.swap(total, Ordering::Relaxed) != total
            {
                tx.send(Msg::Total(total)).ok();
            }
            gate(&cancel, &pause)
        });
        let mut options = CreateOptions::default();
        options.level = level;
        options.password = password;
        options.split = split;
        options.progress = Some(progress);
        match create(format, sources, &self.dest, &options) {
            Ok(made) => Ok(Outcome::Created(made)),
            Err(EngineError::Cancelled) => Ok(Outcome::CompressStopped),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// What a copy to a device did, in the words of a copy-out summary.
fn summary_of(report: CopiedIn) -> CopySummary {
    let mut summary = CopySummary::default();
    summary.files = report.files;
    summary.folders = report.folders;
    summary.bytes = report.bytes;
    summary.skipped_links = report.skipped_links;
    summary.skipped_other = report.skipped_names;
    summary.without_extras = report.without_extras;
    summary
}

/// What one drain of the channels changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Drained {
    /// A counter moved or a job ended: the views repaint, once.
    pub changed: bool,
    /// A running job ended.
    pub finished: bool,
}

/// What one tick of the timer changed.
#[derive(Debug, Clone, Copy, Default)]
struct Ticked {
    drained: Drained,
    /// Jobs that have now run long enough to be shown.
    show: usize,
}

/// The fork question, asked once per session before the first copy from a volume that has
/// forks.
#[derive(Clone)]
pub struct Pending {
    /// The copy that waits for the answer.
    pub selection: Selection,
    /// The checkbox: write AppleDouble sidecars for the forks.
    pub keep_forks: bool,
}

/// What a job between files of this computer leaves for the window that asked to do.
#[derive(Debug, Clone)]
pub struct HostEnd {
    /// The name to select in `dest` once it is read again.
    pub select: Option<String>,
    /// The folder written into.
    pub dest: PathBuf,
    /// The items a move was asked to take: a cut clipboard holding one of them is used up.
    pub spent: Vec<PathBuf>,
    /// Something was done that Undo takes back.
    pub undoable: bool,
}

/// A job that ended and that the windows act on: an extract or compress that ended well enough
/// to say so, a copy onto a device, or any job between files of this computer.
#[derive(Clone)]
pub struct Finished {
    /// What can be undone. [`Transfers`] records it once, before it tells the windows.
    pub steps: Vec<Step>,
    /// The toast of the window that asked: "Extracted photos", "Move". `None`: nothing was done.
    pub text: Option<String>,
    /// What "Show" selects: the folder an extract made, or the first thing it wrote, or the
    /// archive.
    pub reveal: Option<PathBuf>,
    /// The folders the job changed, so a window showing one can read it again.
    pub folders: Vec<PathBuf>,
    /// For a copy to a device: its source and folder, which `folders` cannot name.
    pub device: Option<(SourceId, NodeId)>,
    /// The window that asked.
    pub origin: Option<AnyWindowHandle>,
    /// Set for a copy, move or duplicate between files of this computer.
    pub host: Option<HostEnd>,
}

/// What [`Transfers`] tells the windows.
#[allow(clippy::large_enum_variant)] // One event per job's end, moved once.
pub enum TransfersEvent {
    /// A job ended (see [`Finished`]).
    Finished(Finished),
    /// The Transfers window should be shown: a job has run for half a second, or the user asked.
    Show,
    /// A job was queued.
    Joined,
    /// A job has run for half a second: the Transfers window opens by itself only when the
    /// "Show copies and moves" setting says window; with the bottom bar it stays shut.
    Busy,
}

impl EventEmitter<TransfersEvent> for Transfers {}

/// The state of one row of the Transfers window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Running,
    Paused,
    /// Its place among the waiting jobs, from 1.
    Waiting(usize),
    Done,
    Stopped,
    /// Ended with things left out; stays until dismissed.
    Problems,
    /// Could not go on; stays until dismissed.
    Failed,
}

/// One row of the Transfers window.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: JobId,
    pub kind: Kind,
    pub state: RowState,
    /// "Copying 1,204 items to minecraftWorlds".
    pub title: String,
    /// "source \u{2192} destination".
    pub route: String,
    /// Bytes, items, speed and time left; "Waiting (2)"; or how it ended.
    pub status: String,
    /// The bar, `0.0..=1.0`; `None` when the total is not known.
    pub fraction: Option<f32>,
    pub details: Option<Details>,
    /// The job ended and its row is about to be removed.
    pub leaving: bool,
}

/// The queue of jobs and the session's copy choices.
pub struct Transfers {
    /// A permission change ended since the last tick.
    permissions_changed: bool,
    waiting: VecDeque<Job>,
    running: Vec<Running>,
    ended: Vec<Ended>,
    next_id: u64,
    notice: Option<Notice>,
    pending: Option<Pending>,
    /// The fork choice, once made. `None` until asked.
    keep_forks: Option<bool>,
    /// "Also copy housekeeping files". Session only.
    copy_system_items: bool,
    /// The folder prompt is open.
    choosing: bool,
    details_open: bool,
    /// The drain timer. Replaced, never dropped from inside itself.
    ticker: Option<Task<()>>,
    ticking: bool,
    /// When the timer last ran, by the executor's clock, for the speeds.
    last_tick: Option<Instant>,
    /// Jobs that ended, until `drain` has told the windows.
    finished: Vec<Finished>,
    /// The disk and image files open in the app.
    open: Vec<PathBuf>,
}

impl Default for Transfers {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Transfers {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

impl Transfers {
    /// An empty queue.
    pub fn new() -> Self {
        Self {
            permissions_changed: false,
            waiting: VecDeque::new(),
            running: Vec::new(),
            ended: Vec::new(),
            next_id: 1,
            notice: None,
            pending: None,
            keep_forks: None,
            copy_system_items: false,
            choosing: false,
            details_open: false,
            ticker: None,
            ticking: false,
            last_tick: None,
            finished: Vec::new(),
            open: Vec::new(),
        }
    }

    /// Tells the queue which disks and images are open (rule 1: a host operation never targets
    /// one).
    pub fn set_open_paths(&mut self, open: Vec<PathBuf>) {
        self.open = open;
    }

    // ---- what the views read ---------------------------------------------------------------

    /// A job is running or waiting.
    pub fn busy(&self) -> bool {
        !self.running.is_empty() || !self.waiting.is_empty()
    }

    /// A job running or waiting reads or writes one of `devices` (`device_key`s): the user lets
    /// it finish or cancels it before that disk is ejected.
    pub fn uses(&self, devices: &[String]) -> bool {
        self.running
            .iter()
            .map(|running| &running.job)
            .chain(&self.waiting)
            .any(|job| job.uses(devices))
    }

    /// How many jobs run now.
    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    /// The footer's progress line and bar while jobs run.
    pub fn running_view(&self) -> Option<(String, Option<f32>)> {
        match self.running.as_slice() {
            [] => None,
            [one] => {
                let progress = one.job.progress;
                Some((
                    progress_text(
                        one.job.work.kind(),
                        progress.items,
                        progress.bytes,
                        progress.total_bytes,
                        self.waiting.len(),
                    ),
                    fraction(progress.bytes, progress.total_bytes),
                ))
            }
            several => {
                let bytes = several.iter().fold(0u64, |sum, running| {
                    sum.saturating_add(running.job.progress.bytes)
                });
                Some((several_text(several.len(), bytes, self.waiting.len()), None))
            }
        }
    }

    /// The rows of the Transfers window, in the order the jobs were added: running, waiting and
    /// those that ended and have not left yet.
    pub fn rows(&self) -> Vec<Row> {
        let running = self.running.iter().map(|running| {
            let job = &running.job;
            let progress = job.progress;
            let bar = fraction(progress.bytes, progress.total_bytes);
            if job.pause.load(Ordering::Relaxed) {
                job.row(RowState::Paused, paused_status(progress), bar)
            } else {
                let status = running_status(
                    job.work.kind(),
                    progress,
                    running.speed.per_second(),
                    running
                        .speed
                        .time_left(progress.bytes, progress.total_bytes),
                );
                job.row(RowState::Running, status, bar)
            }
        });
        let waiting = self
            .waiting
            .iter()
            .zip(1..)
            .map(|(job, place)| job.row(RowState::Waiting(place), waiting_status(place), None));
        let ended = self.ended.iter().map(|ended| ended.row.clone());
        let mut rows: Vec<Row> = running.chain(waiting).chain(ended).collect();
        rows.sort_by_key(|row| row.id.0);
        rows
    }

    /// The account of the last job, until the next navigation or job.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// The fork question, while it waits for an answer.
    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    /// The details panel is open.
    pub fn details_open(&self) -> bool {
        self.details_open
    }

    /// The session's fork choice (off until it is made).
    pub fn forks_on(&self) -> bool {
        self.keep_forks.unwrap_or(false)
    }

    /// "Also copy housekeeping files".
    pub fn system_items_on(&self) -> bool {
        self.copy_system_items
    }

    // ---- state changes that need no window -------------------------------------------------

    /// Adds a copy to the queue and returns its id.
    pub fn push(&mut self, selection: Selection, dest: PathBuf) -> JobId {
        self.push_spec(Spec {
            work: Work::Copy {
                fs: selection.fs,
                items: selection.items,
            },
            dest,
            total_bytes: selection.total_bytes,
            resource_forks: selection.resource_forks,
            origin: None,
            place: Some(selection.from),
        })
    }

    /// Adds a job to the queue and returns its id. A new job clears the last notice.
    pub fn push_spec(&mut self, spec: Spec) -> JobId {
        let id = JobId(self.next_id);
        self.next_id += 1;
        self.notice = None;
        self.details_open = false;
        let forks = spec.resource_forks && self.forks_on();
        let devices = devices_of(&spec.work, &spec.dest, spec.place.as_ref());
        let route = route_of(&spec.work, &spec.dest, spec.place.as_ref());
        self.waiting.push_back(Job {
            id,
            work: spec.work,
            dest: spec.dest,
            options: options_for(forks, self.copy_system_items),
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            progress: Progress {
                total_bytes: spec.total_bytes,
                ..Progress::default()
            },
            origin: spec.origin,
            made: None,
            devices,
            route,
        });
        id
    }

    /// Moves the first waiting job that may start to running, and hands back what to run: a job
    /// waits while one before it uses a device it needs. Call until `None`.
    pub fn take_next(&mut self) -> Option<Launch> {
        let at = {
            let running: Vec<&[String]> = self
                .running
                .iter()
                .map(|running| running.job.devices.as_slice())
                .collect();
            let waiting: Vec<&[String]> = self
                .waiting
                .iter()
                .map(|job| job.devices.as_slice())
                .collect();
            startable(&running, &waiting).first().copied()?
        };
        let job = self.waiting.remove(at)?;
        // The account of a job that went well goes; a problem stays until it is seen.
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| matches!(notice.kind, NoticeKind::Done | NoticeKind::Stopped))
        {
            self.notice = None;
            self.details_open = false;
        }
        let (tx, rx) = mpsc::channel();
        let launch = Launch {
            work: job.work.clone(),
            dest: job.dest.clone(),
            options: job.options,
            cancel: Arc::clone(&job.cancel),
            pause: Arc::clone(&job.pause),
            tx,
            open: self.open.clone(),
        };
        self.running.push(Running {
            job,
            rx,
            task: None,
            ticks: 0,
            speed: Speed::default(),
        });
        Some(launch)
    }

    /// Reads everything the job threads have sent. A job whose thread sent the end becomes a
    /// notice and a row, and the next one may start.
    pub fn drain_messages(&mut self) -> Drained {
        let mut drained = Drained::default();
        let mut at = 0;
        while let Some(running) = self.running.get_mut(at) {
            let mut end: Option<Result<Outcome, String>> = None;
            loop {
                match running.rx.try_recv() {
                    Ok(Msg::Item) => {
                        running.job.progress.items = running.job.progress.items.saturating_add(1);
                        drained.changed = true;
                    }
                    Ok(Msg::Items(items)) => {
                        running.job.progress.items = items;
                        drained.changed = true;
                    }
                    Ok(Msg::Bytes(bytes)) => {
                        running.job.progress.bytes = bytes;
                        drained.changed = true;
                    }
                    Ok(Msg::Total(total)) => {
                        running.job.progress.total_bytes = Some(total);
                        drained.changed = true;
                    }
                    Ok(Msg::Files(files)) => {
                        running.job.progress.total_items = Some(files);
                        drained.changed = true;
                    }
                    Ok(Msg::Made(folder)) => running.job.made = Some(folder),
                    Ok(Msg::Done(result)) => {
                        end = Some(result);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    // The thread died without a word (a panic): the job is over.
                    Err(TryRecvError::Disconnected) => {
                        end = Some(Err("the job stopped unexpectedly".to_owned()));
                        break;
                    }
                }
            }
            match end {
                Some(result) => {
                    let Running { job, .. } = self.running.remove(at);
                    self.end(job, result);
                    drained = Drained {
                        changed: true,
                        finished: true,
                    };
                }
                None => at += 1,
            }
        }
        drained
    }

    /// Turns a job that ended into its notice, its row and what the windows are told.
    fn end(&mut self, job: Job, result: Result<Outcome, String>) {
        let kind = job.work.kind();
        self.permissions_changed |= kind == Kind::Permissions;
        let mut created = Vec::new();
        // A clean job between files of this computer needs no footer line: its toast says it.
        let mut quiet = false;
        let notice = match (&job.work, result) {
            (Work::Host { items, op, .. }, result) => {
                let done = match result {
                    Ok(Outcome::Host(done)) => done,
                    other => host_job::Done {
                        error: other.err(),
                        ..host_job::Done::default()
                    },
                };
                let notice = host_notice(kind, job.id, &job.dest, &done);
                quiet = notice.kind == NoticeKind::Done;
                self.finished.push(host_finished(&job, items, *op, &done));
                notice
            }
            (_, Ok(Outcome::Copied(summary))) => {
                let mut notice = notice_for(kind, job.id, &job.dest, &summary);
                if let Some(made) = &job.made {
                    notice.reveal = Some(made.clone());
                }
                // A copy within one volume shares the blocks of its files (design section 10).
                if matches!(&job.work, Work::CopyIn { within, from: None, .. } if !within.is_empty())
                    && notice.kind == NoticeKind::Done
                {
                    notice.text = format!("{} Instant (shared until changed).", notice.text);
                }
                // Only paths on this computer: a copy onto a device made none.
                if kind == Kind::Extract {
                    created = match &job.made {
                        Some(made) => vec![made.clone()],
                        None => summary.created.clone(),
                    };
                }
                notice
            }
            (_, Ok(Outcome::Created(made))) => {
                created = vec![made.path.clone()];
                created_notice(job.id, &made)
            }
            (_, Ok(Outcome::CompressStopped)) => compress_stopped_notice(job.id),
            (_, Ok(Outcome::Hop(end))) => end.notice(job.id),
            (_, Ok(Outcome::Permissions(report))) => permissions_notice(job.id, &job.dest, &report),
            // Only a host job has a host outcome, and it is handled above.
            (_, Ok(Outcome::Host(done))) => host_notice(kind, job.id, &job.dest, &done),
            (_, Err(error)) => failure_notice(kind, job.id, &job.dest, &error),
        };
        if matches!(kind, Kind::Extract | Kind::Compress | Kind::CopyIn)
            && matches!(notice.kind, NoticeKind::Done | NoticeKind::Problems)
        {
            self.finished
                .push(finished_of(kind, &job, &notice, created));
        }
        let (mut notice, staged) = (notice, matches!(job.work, Work::Stage { .. }));
        if staged {
            // The other program shows what came of it; "Show" would open the app's cache.
            quiet = true;
            notice.reveal = None;
            if notice.kind == NoticeKind::Done {
                notice.text = "Ready to paste.".to_owned();
            }
        }
        let (state, ticks_left) = match notice.kind {
            NoticeKind::Done => (RowState::Done, Some(LINGER_TICKS)),
            NoticeKind::Stopped => (RowState::Stopped, Some(LINGER_TICKS)),
            NoticeKind::Problems => (RowState::Problems, None),
            NoticeKind::Failed => (RowState::Failed, None),
        };
        let bar = if state == RowState::Done {
            Some(1.0)
        } else {
            fraction(job.progress.bytes, job.progress.total_bytes)
        };
        let mut row = job.row(state, notice.text.clone(), bar);
        // An ended copy is no longer "Copying": the words of what was done.
        if matches!(state, RowState::Done | RowState::Problems) && kind != Kind::Compress {
            row.title = row.title.replacen(kind.doing(), kind.done(), 1);
        }
        row.details = notice.details.clone();
        self.ended.push(Ended { row, ticks_left });
        if !quiet {
            self.notice = Some(notice);
            self.details_open = false;
        }
    }

    /// One tick of the timer, `elapsed` after the one before: ages the rows that are leaving,
    /// reads the channels, measures the speeds and counts how long each job has run.
    fn tick(&mut self, elapsed: Duration) -> Ticked {
        let rows = self.ended.len();
        let mut leaving = false;
        self.ended.retain_mut(|ended| match &mut ended.ticks_left {
            Some(left) => {
                *left = left.saturating_sub(1);
                if *left == LEAVING_TICKS {
                    ended.row.leaving = true;
                    leaving = true;
                }
                *left > 0
            }
            None => true,
        });
        let mut ticked = Ticked {
            drained: self.drain_messages(),
            show: 0,
        };
        ticked.drained.changed |= leaving || rows != self.ended.len();
        for running in &mut self.running {
            running.ticks = running.ticks.saturating_add(1);
            if running.ticks == SHOW_AFTER_TICKS {
                ticked.show += 1;
            }
            // Not before the first byte: a long count of files would read as a slow copy.
            if !running.job.pause.load(Ordering::Relaxed) && running.job.progress.bytes > 0 {
                let before = running.speed.per_second();
                running.speed.sample(running.job.progress.bytes, elapsed);
                ticked.drained.changed |= before != running.speed.per_second();
            }
        }
        ticked
    }

    /// The timer is wanted: a job runs or waits, or a row is about to leave.
    fn needs_ticks(&self) -> bool {
        self.busy() || self.ended.iter().any(|ended| ended.ticks_left.is_some())
    }

    /// Pauses or resumes the running job `id`. True when there is one.
    fn set_paused(&mut self, id: JobId, paused: bool) -> bool {
        let Some(running) = self.running.iter().find(|running| running.job.id == id) else {
            return false;
        };
        running.job.pause.store(paused, Ordering::Relaxed);
        true
    }

    /// Stops the job `id`: a running one ends as "stopped"; a waiting one leaves the queue and
    /// keeps a "stopped" row for a moment.
    fn cancel_now(&mut self, id: JobId) {
        if let Some(running) = self.running.iter().find(|running| running.job.id == id) {
            running.job.cancel.store(true, Ordering::Relaxed);
            running.job.pause.store(false, Ordering::Relaxed);
        } else if let Some(job) = self
            .waiting
            .iter()
            .position(|job| job.id == id)
            .and_then(|at| self.waiting.remove(at))
        {
            let status = format!("{}.", job.work.kind().stopped());
            self.ended.push(Ended {
                row: job.row(RowState::Stopped, status, None),
                ticks_left: Some(LINGER_TICKS),
            });
        }
    }

    /// Removes the row of the ended job `id`, and its footer notice.
    fn dismiss_row_now(&mut self, id: JobId) {
        self.ended.retain(|ended| ended.row.id != id);
        if self.notice.as_ref().is_some_and(|notice| notice.job == id) {
            self.dismiss_notice_now();
        }
    }

    /// Stops every running job. Each ends with a "stopped" notice.
    pub fn cancel_running(&mut self) {
        for running in &self.running {
            running.job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Stops the running jobs and forgets the waiting ones (the app is quitting).
    pub fn cancel_all(&mut self) {
        for job in self.waiting.drain(..) {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.cancel_running();
    }

    /// Shows a line about a device action (ejecting a disk) in the footer's notice place.
    pub fn post_device_notice(&mut self, text: String, failed: bool, cx: &mut Context<Self>) {
        self.details_open = false;
        self.notice = Some(Notice {
            job: JobId(u64::MAX),
            kind: if failed {
                NoticeKind::Failed
            } else {
                NoticeKind::Done
            },
            text,
            reveal: None,
            details: None,
        });
        cx.notify();
    }

    /// Hides the notice. True when there was one.
    pub fn dismiss_notice_now(&mut self) -> bool {
        self.details_open = false;
        self.notice.take().is_some()
    }

    // ---- entry points that need the app ----------------------------------------------------

    /// Holds the running job `id` at its next step.
    pub fn pause(&mut self, id: JobId, cx: &mut Context<Self>) {
        if self.set_paused(id, true) {
            cx.notify();
        }
    }

    /// Lets the paused job `id` go on.
    pub fn resume(&mut self, id: JobId, cx: &mut Context<Self>) {
        if self.set_paused(id, false) {
            cx.notify();
        }
    }

    /// Stops the job `id`, running or waiting.
    pub fn cancel_job(&mut self, id: JobId, cx: &mut Context<Self>) {
        self.cancel_now(id);
        // A job that left the queue no longer holds its devices against those behind it.
        self.start_next(cx);
        cx.notify();
    }

    /// Dismisses the row of the ended job `id`, and its footer notice.
    pub fn dismiss_row(&mut self, id: JobId, cx: &mut Context<Self>) {
        self.dismiss_row_now(id);
        cx.notify();
    }

    /// Asks for the Transfers window.
    pub fn show_window(&mut self, cx: &mut Context<Self>) {
        cx.emit(TransfersEvent::Show);
    }

    /// "Copy to this computer": asks the fork question first when it applies, then for the
    /// folder, then queues the job.
    pub fn request(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if self.choosing {
            return;
        }
        if selection.resource_forks && self.keep_forks.is_none() {
            self.pending = Some(Pending {
                selection,
                keep_forks: false,
            });
            cx.notify();
            return;
        }
        self.choose_folder(selection, cx);
    }

    /// The checkbox of the fork strip.
    pub fn set_pending_forks(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(pending) = &mut self.pending
            && pending.keep_forks != on
        {
            pending.keep_forks = on;
            cx.notify();
        }
    }

    /// The fork strip's "Copy": remembers the answer for the session and asks for the folder.
    pub fn confirm_pending(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending.take() {
            self.keep_forks = Some(pending.keep_forks);
            cx.notify();
            self.choose_folder(pending.selection, cx);
        }
    }

    /// The fork strip's "Cancel".
    pub fn cancel_pending(&mut self, cx: &mut Context<Self>) {
        if self.pending.take().is_some() {
            cx.notify();
        }
    }

    /// The copy menu's fork switch.
    pub fn toggle_forks(&mut self, cx: &mut Context<Self>) {
        self.keep_forks = Some(!self.forks_on());
        cx.notify();
    }

    /// The copy menu's "Also copy housekeeping files".
    pub fn toggle_system_items(&mut self, cx: &mut Context<Self>) {
        self.copy_system_items = !self.copy_system_items;
        cx.notify();
    }

    /// Shows the details of a notice with problems, or hides them.
    pub fn set_details_open(&mut self, open: bool, cx: &mut Context<Self>) {
        let open = open
            && self
                .notice
                .as_ref()
                .is_some_and(|notice| notice.details.is_some());
        if self.details_open != open {
            self.details_open = open;
            cx.notify();
        }
    }

    /// The notice's close button, and a navigation.
    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        if self.dismiss_notice_now() {
            cx.notify();
        }
    }

    /// The footer's "Cancel", offered only while exactly one job runs.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        // A second job may have started since the button was drawn: then it names neither.
        if let [one] = self.running.as_slice() {
            let id = one.job.id;
            self.cancel_now(id);
            cx.notify();
        }
    }

    /// Shows the platform's folder prompt, then queues the job. The prompt takes no starting
    /// folder in this GPUI, so the user starts where the system puts them.
    fn choose_folder(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.pick_folder(PROMPT_LABEL, cx, move |this, dest, cx| {
            this.enqueue(selection, dest, cx);
        });
    }

    /// Shows the folder prompt with `label` on its button and calls `then` with the folder the
    /// user chose (never when they cancel). One prompt at a time.
    pub fn pick_folder(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(label.into()),
        });
        cx.spawn(async move |this, cx| {
            let answer = chosen.await;
            this.update(cx, |this, cx| {
                this.choosing = false;
                match answer {
                    Ok(Ok(Some(paths))) => {
                        if let Some(dest) = paths.into_iter().next() {
                            then(this, dest, cx);
                        }
                    }
                    Ok(Ok(None)) | Err(_) => {}
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "the folder prompt failed");
                        this.notice = Some(Notice {
                            job: JobId(0),
                            kind: NoticeKind::Failed,
                            text: "The folder chooser could not open. Try again.".to_owned(),
                            reveal: None,
                            details: None,
                        });
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Queues a copy into `dest` and starts it when its devices are free.
    pub fn enqueue(&mut self, selection: Selection, dest: PathBuf, cx: &mut Context<Self>) {
        self.push(selection, dest);
        self.joined(cx);
    }

    /// Queues the copy into a stage folder that another program's paste is waiting for.
    pub fn enqueue_stage(&mut self, selection: Selection, owed: Owed, cx: &mut Context<Self>) {
        self.push_stage(selection, owed);
        self.joined(cx);
    }

    /// Adds such a copy to the queue and returns its id.
    pub fn push_stage(&mut self, selection: Selection, owed: Owed) -> JobId {
        let dest = owed.0.dir().to_path_buf();
        self.push_spec(Spec {
            work: Work::Stage {
                fs: selection.fs,
                items: selection.items,
                owed: Arc::new(owed),
            },
            dest,
            total_bytes: selection.total_bytes,
            resource_forks: false,
            origin: None,
            place: Some(selection.from),
        })
    }

    /// Queues any job and starts it when its devices are free.
    pub fn enqueue_spec(&mut self, spec: Spec, cx: &mut Context<Self>) {
        self.push_spec(spec);
        self.joined(cx);
    }

    fn joined(&mut self, cx: &mut Context<Self>) {
        cx.emit(TransfersEvent::Joined);
        self.start_next(cx);
        cx.notify();
    }

    /// Starts every waiting job that may start on the background executor, and the drain timer
    /// if it is wanted and not ticking.
    fn start_next(&mut self, cx: &mut Context<Self>) {
        while let Some(launch) = self.take_next() {
            let task = cx.background_executor().spawn(async move {
                let _job = disk_atlas_lib::jobs::running(disk_atlas_lib::jobs::Job::Transfer);
                launch.run()
            });
            if let Some(running) = self.running.last_mut() {
                running.task = Some(task);
            }
        }
        if !self.ticking && self.needs_ticks() {
            self.ticking = true;
            self.last_tick = Some(cx.background_executor().now());
            self.ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(DRAIN_INTERVAL).await;
                    let again = this.update(cx, |this, cx| this.drain(cx)).unwrap_or(false);
                    if !again {
                        break;
                    }
                }
            }));
        }
    }

    /// One tick: empties the channels, notifies once if anything changed, and starts what may
    /// start after a job that ended. False when there is nothing left to wait for.
    fn drain(&mut self, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let elapsed = self
            .last_tick
            .replace(now)
            .map_or(DRAIN_INTERVAL, |then| now.saturating_duration_since(then));
        let ticked = self.tick(elapsed);
        for done in std::mem::take(&mut self.finished) {
            // Once, here, however many windows hear of it: what the job did can be undone.
            for step in &done.steps {
                History::record(cx, step.clone());
            }
            cx.emit(TransfersEvent::Finished(done));
        }
        if std::mem::take(&mut self.permissions_changed) {
            PermissionsChanged::announce(cx);
        }
        for _ in 0..ticked.show {
            cx.emit(TransfersEvent::Busy);
        }
        if ticked.drained.finished {
            self.start_next(cx);
        }
        if ticked.drained.changed {
            cx.notify();
        }
        let again = self.needs_ticks();
        if !again {
            self.ticking = false;
        }
        again
    }
}

#[cfg(test)]
mod tests {
    use disk_atlas_lib::fs::native::NativeFs;
    use gpui::AppContext as _;

    use super::*;

    // ---- the words -----------------------------------------------------------------------

    #[test]
    fn the_finished_toast_names_the_links_left_out() {
        let text = |action, left_out| finished_text(action, left_out);
        assert_eq!(text(Some("Copy"), 0).as_deref(), Some("Copy"));
        assert_eq!(text(None, 0), None);
        assert_eq!(
            text(Some("Duplicate"), 1).as_deref(),
            Some("Duplicate. 1 link not copied")
        );
        assert_eq!(text(None, 1_204).as_deref(), Some("1,204 links not copied"));
    }

    #[test]
    fn the_progress_line_counts_items_and_bytes() {
        assert_eq!(
            progress_text(Kind::Copy, 0, 0, None, 0),
            "Starting the copy\u{2026}"
        );
        assert_eq!(
            progress_text(Kind::Copy, 1_204, 3_328_599_654, None, 0),
            "Copying 1,204 items \u{b7} 3.1 GB"
        );
        assert_eq!(
            progress_text(Kind::Copy, 1, 512, None, 0),
            "Copying 1 item \u{b7} 512 bytes"
        );
    }

    #[test]
    fn queued_jobs_are_counted_in_the_progress_line() {
        assert_eq!(
            progress_text(Kind::Copy, 3, 2_048, None, 2),
            "Copying 3 items \u{b7} 2 KB \u{b7} 2 more waiting"
        );
        assert!(progress_text(Kind::Copy, 0, 0, None, 1).ends_with("1 more waiting"));
    }

    #[test]
    fn the_bar_needs_a_known_total() {
        assert_eq!(fraction(50, Some(200)), Some(0.25));
        assert_eq!(fraction(0, Some(200)), Some(0.0));
        // Bytes of resource forks can pass the total of the data forks: the bar stops at full.
        assert_eq!(fraction(300, Some(200)), Some(1.0));
        assert_eq!(fraction(10, None), None);
        assert_eq!(fraction(10, Some(0)), None);
    }

    #[test]
    fn a_destination_is_named_by_its_last_part() {
        assert_eq!(
            destination_label(Path::new("/home/me/Downloads")),
            "Downloads"
        );
        assert_eq!(destination_label(Path::new("/")), "/");
    }

    #[test]
    fn files_have_a_total_and_a_folder_takes_it_away() {
        let file = |n: u64, size| (NodeId(n), "f", NodeKind::File, size);
        let (items, total) = items_of([file(1, Some(10)), file(2, Some(5))]);
        assert_eq!(items.len(), 2);
        assert_eq!(total, Some(15));
        let (_, total) = items_of([
            file(1, Some(10)),
            (NodeId(3), "d", NodeKind::Directory, None),
        ]);
        assert_eq!(total, None);
        // A file whose size the listing does not know: no total either.
        let (_, total) = items_of([file(1, None)]);
        assert_eq!(total, None);
        // Once unknown, it stays unknown.
        let (_, total) = items_of([
            (NodeId(3), "d", NodeKind::Directory, None),
            file(1, Some(10)),
        ]);
        assert_eq!(total, None);
        let (items, total) = items_of(std::iter::empty());
        assert!(items.is_empty());
        assert_eq!(total, Some(0));
    }

    fn summary(files: u64, folders: u64) -> CopySummary {
        // `CopySummary` is `#[non_exhaustive]`: another crate cannot build it with `..`.
        let mut summary = CopySummary::default();
        summary.files = files;
        summary.folders = folders;
        summary.created = vec![PathBuf::from("/dest/First")];
        summary
    }

    #[test]
    fn a_clean_copy_says_how_many_and_where() {
        let notice = notice_for(
            Kind::Copy,
            JobId(1),
            Path::new("/home/me/Downloads"),
            &summary(1_000, 204),
        );
        assert_eq!(notice.kind, NoticeKind::Done);
        assert_eq!(notice.text, "Copied 1,204 items to Downloads.");
        assert_eq!(notice.reveal, Some(PathBuf::from("/dest/First")));
        assert!(notice.details.is_none());
        let one = notice_for(Kind::Copy, JobId(1), Path::new("/d/Here"), &summary(1, 0));
        assert_eq!(one.text, "Copied 1 item to Here.");
    }

    #[test]
    fn problems_are_counted_and_carry_details() {
        let mut result = summary(1_100, 98);
        result.failed = 4;
        result.skipped_links = 2;
        result.first_failures = vec![
            ("Docs/a".to_owned(), "read error".to_owned()),
            ("Docs/b".to_owned(), "read error".to_owned()),
        ];
        let notice = notice_for(
            Kind::Copy,
            JobId(2),
            Path::new("/home/me/Downloads"),
            &result,
        );
        assert_eq!(notice.kind, NoticeKind::Problems);
        assert_eq!(
            notice.text,
            "Copied 1,198 of 1,204 items. 4 could not be read, 2 links were not copied."
        );
        let details = notice.details.expect("a notice with problems has details");
        assert_eq!(details.heading, "Copied 1,198 of 1,204 items to Downloads");
        assert_eq!(
            details.lines,
            ["4 could not be read", "2 links were not copied"]
        );
        assert_eq!(details.failures.len(), 2);
        // Four failed, two listed: two more.
        assert_eq!(details.more, 2);
    }

    #[test]
    fn single_problems_use_the_singular() {
        let mut result = summary(9, 0);
        result.skipped_links = 1;
        result.skipped_other = 1;
        result.failed = 1;
        let notice = notice_for(Kind::Copy, JobId(1), Path::new("/d/X"), &result);
        assert_eq!(
            notice.text,
            "Copied 9 of 12 items. 1 could not be read, 1 link was not copied, 1 other item was not copied."
        );
    }

    #[test]
    fn housekeeping_files_left_behind_are_said_but_are_not_a_problem() {
        let mut result = summary(10, 2);
        result.skipped_system = 3;
        let notice = notice_for(Kind::Copy, JobId(1), Path::new("/d/Out"), &result);
        assert_eq!(notice.kind, NoticeKind::Done);
        assert_eq!(
            notice.text,
            "Copied 12 items to Out. 3 housekeeping files were left behind."
        );
        assert!(notice.details.is_none());
        // Next to a real problem they are counted in the total and in the details.
        result.failed = 1;
        let notice = notice_for(Kind::Copy, JobId(1), Path::new("/d/Out"), &result);
        assert_eq!(notice.kind, NoticeKind::Problems);
        assert!(
            notice
                .text
                .starts_with("Copied 12 of 16 items. 1 could not be read, 3 housekeeping")
        );
    }

    #[test]
    fn attributes_that_did_not_go_are_a_note_on_a_finished_row() {
        let mut result = summary(3, 0);
        result.without_extras = 2;
        let notice = notice_for(Kind::CopyIn, JobId(4), Path::new("/d/Disk"), &result);
        assert_eq!(notice.kind, NoticeKind::Done);
        assert_eq!(
            notice.text,
            "Copied 3 items to Disk. 2 items were copied without some attributes or streams."
        );
        assert!(notice.details.is_none());
    }

    #[test]
    fn a_stopped_copy_says_what_was_copied() {
        let mut result = summary(300, 12);
        result.cancelled = true;
        let notice = notice_for(Kind::Copy, JobId(3), Path::new("/d/Out"), &result);
        assert_eq!(notice.kind, NoticeKind::Stopped);
        assert_eq!(notice.text, "Copy stopped. 312 items were copied.");
        result.files = 1;
        result.folders = 0;
        assert_eq!(
            notice_for(Kind::Copy, JobId(3), Path::new("/d/Out"), &result).text,
            "Copy stopped. 1 item was copied."
        );
    }

    #[test]
    fn a_refused_job_says_what_to_do_next() {
        let notice = failure_notice(
            Kind::Copy,
            JobId(4),
            Path::new("/d/Full"),
            "the disk is full.",
        );
        assert_eq!(notice.kind, NoticeKind::Failed);
        assert_eq!(
            notice.text,
            "Could not copy to Full: the disk is full. Choose another folder."
        );
        assert!(notice.reveal.is_none());
    }

    #[test]
    fn the_offer_follows_the_source_and_the_selection() {
        assert_eq!(offer(true, 3), Offer::NotHere);
        assert_eq!(offer(true, 0), Offer::NotHere);
        assert_eq!(offer(false, 0), Offer::Nothing);
        assert_eq!(offer(false, 1), Offer::Ready);
    }

    // ---- the queue -----------------------------------------------------------------------

    /// A fresh folder under the system temp folder, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "disk-atlas-transfers-test-{label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("creates the folder");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A source folder with `a.txt` and `b.txt` and a selection of both.
    fn source(label: &str) -> (TempDir, Selection) {
        let dir = TempDir::new(label);
        std::fs::write(dir.0.join("a.txt"), b"alpha").unwrap();
        std::fs::write(dir.0.join("b.txt"), b"bravo!").unwrap();
        let fs = NativeFs::new(dir.0.clone(), "Source").expect("folder opens");
        let items = ["a.txt", "b.txt"]
            .into_iter()
            .map(|name| Item {
                node: fs.lookup(fs.root(), name).unwrap().expect("exists"),
                name: name.to_owned(),
            })
            .collect();
        let selection = Selection {
            source: crate::state::sources::SourceId::for_test(1),
            fs: Arc::new(fs),
            items,
            total_bytes: Some(11),
            resource_forks: false,
            from: Place {
                device: device_key(&dir.0),
                label: "Source".to_owned(),
            },
            options: CopyOptions::default(),
            bin: None,
        };
        (dir, selection)
    }

    /// Runs a launched job to its end on this thread and drains what it sent.
    fn run_to_end(transfers: &mut Transfers, launch: Launch) -> Drained {
        launch.run();
        transfers.drain_messages()
    }

    /// A copy from one disk to another holds both: the one read waits its turn like the one
    /// written.
    #[test]
    fn a_copy_between_volumes_holds_both_devices() {
        let place = |device: &str| Place {
            device: device.to_owned(),
            label: device.to_owned(),
        };
        let (_dir, selection) = source("between");
        let writer =
            PortableWriter::hfs(
                disk_atlas_lib::fs::writable::mount_apfs_writable(
                    atlas_apfs::testing::fixture_target(),
                )
                .unwrap()
                .volume(0)
                .unwrap(),
            )
            .unwrap();
        let work = Work::CopyIn {
            writer,
            source: selection.source,
            dir: selection.fs.root(),
            sources: Vec::new(),
            renames: Vec::new(),
            within: Vec::new(),
            from: Some(FromVolume {
                fs: Arc::clone(&selection.fs),
                place: place("disk-read"),
            }),
        };
        let devices = devices_of(&work, Path::new("Target"), Some(&place("disk-written")));
        assert_eq!(devices, ["disk-written", "disk-read"]);
    }

    #[test]
    fn jobs_run_one_at_a_time_in_the_order_they_were_queued() {
        let (_source, selection) = source("order");
        let (dest_a, dest_b) = (TempDir::new("order-a"), TempDir::new("order-b"));
        let mut transfers = Transfers::new();
        let first = transfers.push(selection.clone(), dest_a.0.clone());
        let second = transfers.push(selection, dest_b.0.clone());
        assert_ne!(first, second);
        assert!(transfers.busy());

        let launch = transfers.take_next().expect("the first job starts");
        // One at a time: nothing else starts while it runs.
        assert!(transfers.take_next().is_none());
        let view = transfers.running_view().expect("a job runs");
        assert!(view.0.ends_with("1 more waiting"), "{}", view.0);

        let drained = run_to_end(&mut transfers, launch);
        assert!(drained.finished && drained.changed);
        let notice = transfers.notice().expect("the first job left a notice");
        assert_eq!(notice.job, first);
        assert_eq!(notice.kind, NoticeKind::Done);
        assert!(dest_a.0.join("a.txt").exists() && dest_a.0.join("b.txt").exists());
        assert!(
            !dest_b.0.join("a.txt").exists(),
            "the second has not started"
        );

        // The second starts, and its start clears the first one's notice.
        let launch = transfers.take_next().expect("the second job starts");
        assert!(transfers.notice().is_none());
        run_to_end(&mut transfers, launch);
        assert_eq!(transfers.notice().map(|notice| notice.job), Some(second));
        assert!(dest_b.0.join("a.txt").exists());
        assert!(!transfers.busy());
        assert!(transfers.take_next().is_none());
    }

    #[test]
    fn an_extract_wraps_its_files_and_ends_with_its_own_words() {
        let (_source, selection) = source("extract");
        let dest = TempDir::new("extract-dest");
        let mut transfers = Transfers::new();
        transfers.push_spec(Spec {
            work: Work::Extract {
                fs: selection.fs,
                mode: ExtractMode::Smart,
                stem: "photos".to_owned(),
            },
            dest: dest.0.clone(),
            total_bytes: None,
            resource_forks: false,
            origin: None,
            place: Some(selection.from),
        });
        let launch = transfers.take_next().expect("starts");
        let view = transfers.running_view().expect("a job runs");
        assert_eq!(view.0, "Starting the extract\u{2026}");
        run_to_end(&mut transfers, launch);
        // Two files at the top: they went into a new folder named for the archive.
        assert_eq!(
            std::fs::read(dest.0.join("photos").join("a.txt")).unwrap(),
            b"alpha"
        );
        let notice = transfers.notice().expect("a notice");
        assert_eq!(notice.kind, NoticeKind::Done);
        assert_eq!(
            notice.text,
            format!("Extracted 2 items to {}.", destination_label(&dest.0))
        );
        assert_eq!(notice.reveal, Some(dest.0.join("photos")));
        let done = transfers.finished.pop().expect("the window is told");
        assert_eq!(done.text.as_deref(), Some("Extracted photos"));
        assert_eq!(done.folders, std::slice::from_ref(&dest.0));
        // The other kinds' words.
        assert_eq!(compress_stopped_notice(JobId(2)).text, "Compress stopped.");
        let failed = failure_notice(Kind::Compress, JobId(2), Path::new("/d/a.zip"), "no room.");
        assert_eq!(failed.text, "Could not compress: no room.");
        let line = progress_text(Kind::Compress, 0, 1_000, Some(4_000), 0);
        assert!(
            line.starts_with("Compressing ") && line.contains(" of "),
            "{line}"
        );
    }

    #[test]
    fn cancelling_marks_the_job_stopped() {
        let (_source, selection) = source("cancel");
        let dest = TempDir::new("cancel-dest");
        let mut transfers = Transfers::new();
        transfers.push(selection, dest.0.clone());
        let launch = transfers.take_next().expect("starts");
        transfers.cancel_running();
        run_to_end(&mut transfers, launch);
        let notice = transfers.notice().expect("a notice");
        assert_eq!(notice.kind, NoticeKind::Stopped);
        assert!(notice.text.starts_with("Copy stopped."), "{}", notice.text);
        assert!(!transfers.busy());
    }

    #[test]
    fn a_destination_that_is_not_a_folder_fails_the_job_with_what_to_do() {
        let (_source, selection) = source("fail");
        let dir = TempDir::new("fail-dest");
        let missing = dir.0.join("not-there");
        let mut transfers = Transfers::new();
        transfers.push(selection, missing);
        let launch = transfers.take_next().expect("starts");
        run_to_end(&mut transfers, launch);
        let notice = transfers.notice().expect("a notice");
        assert_eq!(notice.kind, NoticeKind::Failed);
        assert!(
            notice.text.ends_with("Choose another folder."),
            "{}",
            notice.text
        );
    }

    #[test]
    fn one_drain_takes_a_whole_batch_and_reports_one_change() {
        let (_source, selection) = source("batch");
        let dest = TempDir::new("batch-dest");
        let mut transfers = Transfers::new();
        transfers.push(selection, dest.0.clone());
        let launch = transfers.take_next().expect("starts");
        // Two events are in the channel before the entity looks.
        launch.tx.send(Msg::Item).unwrap();
        launch.tx.send(Msg::Item).unwrap();
        launch.tx.send(Msg::Bytes(6)).unwrap();
        let drained = transfers.drain_messages();
        assert_eq!(
            drained,
            Drained {
                changed: true,
                finished: false
            }
        );
        let progress = transfers
            .running
            .first()
            .expect("still running")
            .job
            .progress;
        assert_eq!((progress.items, progress.bytes), (2, 6));
        // Nothing new: nothing to repaint.
        assert_eq!(transfers.drain_messages(), Drained::default());
        // A thread that died without its end message still ends the job.
        drop(launch);
        let drained = transfers.drain_messages();
        assert!(drained.finished);
        assert_eq!(
            transfers.notice().map(|notice| notice.kind),
            Some(NoticeKind::Failed)
        );
    }

    #[test]
    fn options_follow_the_session_choices_and_the_volume() {
        let (_source, mut selection) = source("options");
        let dest = TempDir::new("options-dest");
        let mut transfers = Transfers::new();
        transfers.keep_forks = Some(true);
        transfers.copy_system_items = true;
        // A volume with no forks never asks for sidecars, whatever the switch says.
        transfers.push(selection.clone(), dest.0.clone());
        assert!(!transfers.waiting[0].options.forks);
        assert!(transfers.waiting[0].options.hidden);
        selection.resource_forks = true;
        transfers.push(selection, dest.0.clone());
        assert!(transfers.waiting[1].options.forks);
        assert!(transfers.waiting[0].options.copy_system_items);
    }

    #[test]
    fn dismissing_clears_the_notice_and_the_panel() {
        let mut transfers = Transfers::new();
        assert!(!transfers.dismiss_notice_now());
        transfers.notice = Some(failure_notice(Kind::Copy, JobId(1), Path::new("/x"), "no"));
        transfers.details_open = true;
        assert!(transfers.dismiss_notice_now());
        assert!(transfers.notice().is_none());
        assert!(!transfers.details_open());
    }

    // ---- several jobs, pause, rows ------------------------------------------------------------

    /// A copy from a disk of its own named `device`.
    fn copy_spec(selection: &Selection, device: &str, dest: &Path) -> Spec {
        Spec {
            work: Work::Copy {
                fs: Arc::clone(&selection.fs),
                items: selection.items.clone(),
            },
            dest: dest.to_path_buf(),
            total_bytes: selection.total_bytes,
            resource_forks: false,
            origin: None,
            place: Some(Place {
                device: device.to_owned(),
                label: device.to_owned(),
            }),
        }
    }

    #[cfg(windows)]
    #[test]
    fn jobs_on_one_device_wait_while_jobs_on_others_start() {
        let (_source, selection) = source("devices");
        let mut transfers = Transfers::new();
        // Nothing is run, so nothing is written to these drives.
        let one = transfers.push_spec(copy_spec(&selection, "usb", Path::new(r"Q:\a")));
        let two = transfers.push_spec(copy_spec(&selection, "usb", Path::new(r"R:\b")));
        let three = transfers.push_spec(copy_spec(&selection, "cd", Path::new(r"S:\c")));
        let four = transfers.push_spec(copy_spec(&selection, "sd", Path::new(r"R:\d")));
        let _first = transfers.take_next().expect("the first starts");
        let _other = transfers.take_next().expect("another device starts too");
        assert!(transfers.take_next().is_none());
        let states: Vec<_> = transfers.rows().iter().map(|r| (r.id, r.state)).collect();
        assert_eq!(
            states,
            [
                (one, RowState::Running),
                (two, RowState::Waiting(1)),
                (three, RowState::Running),
                // Behind the second on R:, so it may not overtake it.
                (four, RowState::Waiting(2)),
            ]
        );
        let (words, bar) = transfers.running_view().expect("jobs run");
        assert_eq!(words, "2 transfers running \u{b7} 2 more waiting");
        assert_eq!(bar, None);
        // A waiting job that is cancelled leaves a "stopped" row and frees the one behind it.
        transfers.cancel_now(two);
        let _unblocked = transfers.take_next().expect("the fourth starts");
        let row = transfers.rows().into_iter().find(|row| row.id == two);
        let row = row.expect("a row for the cancelled job");
        assert_eq!(
            (row.state, row.status.as_str()),
            (RowState::Stopped, "Copy stopped.")
        );
        assert!(transfers.notice().is_none());
    }

    #[test]
    fn a_pause_holds_the_job_and_a_cancel_releases_it() {
        let (_source, selection) = source("pause");
        let dest = TempDir::new("pause-dest");
        let mut transfers = Transfers::new();
        let id = transfers.push(selection, dest.0.clone());
        let launch = transfers.take_next().expect("starts");
        assert!(transfers.set_paused(id, true));
        let thread = std::thread::spawn(move || launch.run());
        std::thread::sleep(Duration::from_millis(200));
        assert!(!thread.is_finished(), "a paused job goes nowhere");
        assert!(!dest.0.join("a.txt").exists());
        let row = &transfers.rows()[0];
        assert_eq!(row.state, RowState::Paused);
        assert!(row.status.starts_with("Paused"), "{}", row.status);
        transfers.cancel_now(id);
        thread.join().expect("the thread ends");
        transfers.drain_messages();
        assert_eq!(transfers.rows()[0].state, RowState::Stopped);
        assert!(!transfers.busy());
    }

    #[test]
    fn a_done_row_leaves_after_two_seconds_and_a_failed_one_stays() {
        let (_source, selection) = source("linger");
        let dest = TempDir::new("linger-dest");
        let mut transfers = Transfers::new();
        let done = transfers.push(selection.clone(), dest.0.clone());
        let failed = transfers.push(selection, dest.0.join("not-there"));
        while let Some(launch) = transfers.take_next() {
            run_to_end(&mut transfers, launch);
        }
        assert_eq!(
            transfers.rows().iter().map(|r| r.state).collect::<Vec<_>>(),
            [RowState::Done, RowState::Failed]
        );
        for _ in 1..LINGER_TICKS {
            transfers.tick(DRAIN_INTERVAL);
        }
        assert_eq!(transfers.rows().len(), 2);
        assert!(transfers.tick(DRAIN_INTERVAL).drained.changed);
        assert_eq!(transfers.rows().len(), 1);
        assert_eq!(transfers.rows()[0].id, failed);
        assert_ne!(done, failed);
        assert!(!transfers.needs_ticks(), "a row that stays needs no timer");
        // Dismissing the row takes the footer's account of it too.
        assert_eq!(transfers.notice().map(|n| n.job), Some(failed));
        transfers.dismiss_row_now(failed);
        assert!(transfers.rows().is_empty() && transfers.notice().is_none());
    }

    #[test]
    fn a_job_is_shown_once_after_half_a_second() {
        let (_source, selection) = source("show");
        let dest = TempDir::new("show-dest");
        let mut transfers = Transfers::new();
        transfers.push(selection, dest.0.clone());
        let _launch = transfers.take_next().expect("starts");
        let shown: Vec<usize> = (0..30)
            .map(|_| transfers.tick(DRAIN_INTERVAL).show)
            .collect();
        assert_eq!(shown.iter().sum::<usize>(), 1);
        assert_eq!(shown.iter().position(|&n| n == 1), Some(9));
    }

    /// A job between files of this computer.
    fn host_spec(items: &[&Path], dest: &Path, op: HostOp) -> Spec {
        Spec {
            work: Work::Host {
                items: items
                    .iter()
                    .map(|path| HostPath::for_test(path.to_path_buf()))
                    .collect(),
                op,
                conflict: Resolve::from(crate::ops::Conflict::KeepBoth),
            },
            dest: dest.to_path_buf(),
            total_bytes: None,
            resource_forks: false,
            origin: None,
            place: None,
        }
    }

    #[test]
    fn a_host_copy_counts_its_tree_and_leaves_one_undo_step_and_no_footer_line() {
        let from = TempDir::new("host-from");
        let dest = TempDir::new("host-dest");
        let tree = from.0.join("tree");
        std::fs::create_dir_all(tree.join("inner")).unwrap();
        std::fs::write(tree.join("a.txt"), b"alpha").unwrap();
        std::fs::write(tree.join("inner/b.txt"), b"bravo!").unwrap();
        let mut transfers = Transfers::new();
        transfers.push_spec(host_spec(&[&tree], &dest.0, HostOp::Copy));
        let launch = transfers.take_next().expect("starts");
        assert_eq!(
            transfers.rows()[0].title,
            format!("Copying 1 item to {}", destination_label(&dest.0))
        );
        run_to_end(&mut transfers, launch);
        assert_eq!(
            std::fs::read(dest.0.join("tree/inner/b.txt")).unwrap(),
            b"bravo!"
        );
        let row = &transfers.rows()[0];
        assert_eq!((row.state, row.fraction), (RowState::Done, Some(1.0)));
        assert!(row.title.starts_with("Copied 2 items"), "{}", row.title);
        assert!(transfers.notice().is_none());
        let done = transfers.finished.pop().expect("the window is told");
        assert_eq!(done.text.as_deref(), Some("Copy"));
        assert_eq!(
            done.steps,
            [Step::Copied {
                created: vec![dest.0.join("tree")],
                label: "Copy"
            }]
        );
        assert_eq!(done.host.and_then(|h| h.select).as_deref(), Some("tree"));
    }

    #[test]
    fn a_queued_move_of_a_disk_opened_meanwhile_is_refused() {
        let from = TempDir::new("open-from");
        let dest = TempDir::new("open-dest");
        let image = from.0.join("disk.img");
        std::fs::write(&image, b"x").unwrap();
        let mut transfers = Transfers::new();
        transfers.push_spec(host_spec(&[&image], &dest.0, HostOp::Move));
        transfers.set_open_paths(vec![image.clone()]);
        let launch = transfers.take_next().expect("starts");
        run_to_end(&mut transfers, launch);
        assert!(image.exists() && !dest.0.join("disk.img").exists());
        let notice = transfers.notice().expect("a notice");
        assert_eq!(notice.kind, NoticeKind::Failed);
        assert!(
            notice.text.contains("is open in Disk Atlas"),
            "{}",
            notice.text
        );
        let done = transfers.finished.pop().expect("the window is still told");
        assert!(done.steps.is_empty() && done.text.is_none());
    }

    #[test]
    fn a_row_says_only_what_it_knows() {
        let progress = Progress {
            items: 214,
            total_items: Some(1_204),
            bytes: 1_288_490_189,
            total_bytes: Some(3_328_599_654),
        };
        assert_eq!(
            running_status(
                Kind::Copy,
                progress,
                Some(47_185_920.0),
                Some(Duration::from_secs(90))
            ),
            "1.2 GB of 3.1 GB \u{b7} 214 of 1,204 items \u{b7} 45.0 MB/s \u{b7} About 2 min left"
        );
        let unknown = Progress {
            items: 1,
            bytes: 512,
            ..Progress::default()
        };
        assert_eq!(
            running_status(Kind::Copy, unknown, None, None),
            "512 bytes \u{b7} 1 item"
        );
        assert_eq!(
            running_status(Kind::Move, Progress::default(), None, None),
            "Starting the move\u{2026}"
        );
        assert_eq!(paused_status(progress), "Paused \u{b7} 1.2 GB of 3.1 GB");
        assert_eq!(waiting_status(2), "Waiting (2)");
        assert_eq!(
            title_text(Kind::Extract, 0, Path::new("/d/Out")),
            "Extracting to Out"
        );
    }

    // ---- with the app -----------------------------------------------------------------------

    #[gpui::test]
    fn a_queued_job_copies_on_the_background_executor(cx: &mut gpui::TestAppContext) {
        let (_source, selection) = source("app");
        let dest = TempDir::new("app-dest");
        let transfers = cx.update(|cx| cx.new(|_| Transfers::new()));
        let dest_path = dest.0.clone();
        transfers.update(cx, |transfers, cx| {
            transfers.enqueue(selection, dest_path, cx);
            assert!(transfers.busy());
        });
        for _ in 0..40 {
            cx.executor().advance_clock(DRAIN_INTERVAL * 2);
            cx.run_until_parked();
            if !transfers.read_with(cx, |transfers, _| transfers.busy()) {
                break;
            }
        }
        let notice = transfers.read_with(cx, |transfers, _| transfers.notice().cloned());
        assert_eq!(notice.map(|notice| notice.kind), Some(NoticeKind::Done));
        assert_eq!(std::fs::read(dest.0.join("b.txt")).unwrap(), b"bravo!");
    }
}
