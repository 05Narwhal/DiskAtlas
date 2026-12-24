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

//! The Recycle Bin (Trash on Linux): what is in it, and Restore, Delete permanently and Empty
//! (`x1-explorer-parity.md` 3.5), merged with the bin of every disk, image or partition that is
//! open (`y3-ntfs-write.md` 11.1, Y3 S4). The system lists the host bin; a volume's bin is
//! listed by the engine (`disk_atlas_lib::fs::bin_items`). On macOS the crate cannot list the
//! host's Trash (Finder owns it), so the host part is empty there and the view shows the disks'
//! bins only.
//!
//! Everything here blocks; the view runs it on the background executor.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;

use disk_atlas_lib::fs::FileSystem;
use disk_atlas_lib::fs::bin_items::{self, BinEntry, Clash};
use gpui::App;

use super::portable::PortableWriter;
use super::sources::{SourceId, SourceKind, Sources, WriteOffer};

/// Whether this platform can list the host's bin.
pub const HOST_SUPPORTED: bool = cfg!(any(windows, all(unix, not(target_os = "macos"))));

/// Whether the Recycle Bin row has anything to show: the host's bin, or the bin of a disk (any
/// platform).
pub const SUPPORTED: bool = true;

/// Where a row of the merged bin lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The host's own bin.
    Host,
    /// The bin of this volume.
    Volume(SourceId),
}

/// How big an item in the bin is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinSize {
    /// A file, in bytes.
    Bytes(u64),
    /// A folder, by the number of things directly in it.
    Entries(usize),
    /// The system would not say.
    Unknown,
}

/// One item in the bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinRow {
    /// The system's identifier for the item (for a volume's, a key built from the volume and
    /// the item); what the actions match on.
    pub id: OsString,
    /// The name it had.
    pub name: String,
    /// The folder it was deleted from. Empty when a volume's bin does not say.
    pub parent: PathBuf,
    /// Seconds since the Unix epoch, when known.
    pub deleted: Option<i64>,
    /// Its size.
    pub size: BinSize,
    /// Whose bin it is in.
    pub origin: Origin,
    /// The Drive column: "This PC", or the disk's sidebar name.
    pub drive: String,
    /// What the engine listed, for a volume's row.
    pub entry: Option<BinEntry>,
    /// Why Restore and Delete are off for this row (a disk open read-only), when they are.
    pub locked: Option<String>,
}

impl BinRow {
    /// The Original location cell.
    pub fn place_text(&self) -> String {
        if matches!(self.origin, Origin::Volume(_)) && self.parent.as_os_str().is_empty() {
            "Unknown".to_owned()
        } else {
            self.parent.to_string_lossy().into_owned()
        }
    }
}

/// The name of the Drive column for the host's items.
pub fn host_drive() -> &'static str {
    if cfg!(windows) {
        "This PC"
    } else {
        "This computer"
    }
}

/// The size column: "1.2 MB", "3 items" or an empty cell.
pub fn size_text(size: BinSize) -> String {
    match size {
        BinSize::Bytes(bytes) => crate::format::size(bytes),
        BinSize::Entries(count) => crate::format::items(count),
        BinSize::Unknown => String::new(),
    }
}

/// A file's length, or a folder's number of direct children; `None` when `path` cannot be read.
/// A link is not followed: the bin holds the link itself.
#[cfg(windows)]
fn size_on_disk(path: &std::path::Path) -> Option<BinSize> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some(if meta.is_dir() {
        BinSize::Entries(std::fs::read_dir(path).ok()?.count())
    } else {
        BinSize::Bytes(meta.len())
    })
}

/// The host's listing while it runs. Disk events arrive while a big bin is still being read;
/// the running listing is never thrown away for them, it runs once more afterwards.
#[derive(Debug, Default)]
pub struct HostListing {
    running: bool,
    again: bool,
}

impl HostListing {
    /// Asks for a listing. True when the caller has to start one now.
    pub fn request(&mut self) -> bool {
        if self.running {
            self.again = true;
            false
        } else {
            self.running = true;
            true
        }
    }

    /// The listing came in. True when it was asked for again meanwhile: start another.
    pub fn finished(&mut self) -> bool {
        self.running = std::mem::take(&mut self.again);
        self.running
    }

    /// A listing is still running.
    pub fn running(&self) -> bool {
        self.running
    }
}

/// Newest deletion first, then by name, so the order is the same every time.
pub fn sort_newest(rows: &mut [BinRow]) {
    rows.sort_by(|a, b| {
        b.deleted
            .cmp(&a.deleted)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
mod system {
    use std::collections::HashSet;
    use std::ffi::OsString;

    use super::{BinRow, BinSize, sort_newest};
    use crate::platform::com_thread::{Progress, STALL_LIMIT, run_watched};

    /// Runs a bin call watched for progress (Y5 S2b): listing, restoring or emptying a big bin
    /// can take long, so it is given up on only after [`STALL_LIMIT`] with no progress.
    fn run<T: Send + 'static>(
        work: impl FnOnce(&Progress) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        run_watched(STALL_LIMIT, work).map_err(|stalled| stalled.to_string())?
    }

    /// `purge_all` or `restore_all` in chunks, one tick per chunk.
    fn in_chunks(
        mut items: Vec<trash::TrashItem>,
        progress: &Progress,
        act: fn(Vec<trash::TrashItem>) -> Result<(), trash::Error>,
    ) -> Result<(), String> {
        while !items.is_empty() {
            let rest = items.split_off(items.len().min(64));
            act(items).map_err(|error| error.to_string())?;
            progress.tick();
            items = rest;
        }
        Ok(())
    }

    pub fn load() -> Result<Vec<BinRow>, String> {
        run(load_inner)
    }

    /// The size of one item. On Windows the item's id is its `$R` file or folder, so the
    /// filesystem answers in microseconds; asking the shell takes milliseconds an item (3,039
    /// items: 13.7 s of shell lookups on top of 2.9 s of listing; 2.7 s in all now, Y6 BG2).
    fn size_of(item: &trash::TrashItem) -> BinSize {
        #[cfg(windows)]
        if let Some(size) = super::size_on_disk(std::path::Path::new(&item.id)) {
            return size;
        }
        match trash::os_limited::metadata(item).map(|meta| meta.size) {
            Ok(trash::TrashItemSize::Bytes(bytes)) => BinSize::Bytes(bytes),
            Ok(trash::TrashItemSize::Entries(count)) => BinSize::Entries(count),
            Err(_) => BinSize::Unknown,
        }
    }

    fn load_inner(progress: &Progress) -> Result<Vec<BinRow>, String> {
        let items = trash::os_limited::list().map_err(|error| error.to_string())?;
        let mut rows: Vec<BinRow> = items
            .into_iter()
            .map(|item| {
                let size = size_of(&item);
                progress.tick();
                BinRow {
                    name: item.name.to_string_lossy().into_owned(),
                    parent: item.original_parent.clone(),
                    deleted: Some(item.time_deleted),
                    size,
                    id: item.id,
                    origin: super::Origin::Host,
                    drive: super::host_drive().to_owned(),
                    entry: None,
                    locked: None,
                }
            })
            .collect();
        sort_newest(&mut rows);
        Ok(rows)
    }

    /// The bin's items whose ids are in `ids`.
    fn items_of(ids: &[OsString]) -> Result<Vec<trash::TrashItem>, String> {
        let wanted: HashSet<&OsString> = ids.iter().collect();
        let all = trash::os_limited::list().map_err(|error| error.to_string())?;
        let found: Vec<trash::TrashItem> = all
            .into_iter()
            .filter(|item| wanted.contains(&item.id))
            .collect();
        if found.is_empty() && !ids.is_empty() {
            return Err("Those items are no longer in the bin.".to_owned());
        }
        Ok(found)
    }

    pub fn restore(ids: &[OsString]) -> Result<(), String> {
        let ids = ids.to_vec();
        run(move |progress| {
            in_chunks(items_of(&ids)?, progress, |items| {
                trash::os_limited::restore_all(items)
            })
        })
    }

    pub fn purge(ids: &[OsString]) -> Result<(), String> {
        let ids = ids.to_vec();
        run(move |progress| {
            in_chunks(items_of(&ids)?, progress, |items| {
                trash::os_limited::purge_all(items)
            })
        })
    }

    pub fn empty() -> Result<(), String> {
        run(|progress| {
            let all = trash::os_limited::list().map_err(|error| error.to_string())?;
            in_chunks(all, progress, trash::os_limited::purge_all)
        })
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod system {
    use std::ffi::OsString;

    use super::BinRow;

    const NO: &str = "Open the Trash in Finder.";

    pub fn load() -> Result<Vec<BinRow>, String> {
        Err(NO.to_owned())
    }
    pub fn restore(_: &[OsString]) -> Result<(), String> {
        Err(NO.to_owned())
    }
    pub fn purge(_: &[OsString]) -> Result<(), String> {
        Err(NO.to_owned())
    }
    pub fn empty() -> Result<(), String> {
        Err(NO.to_owned())
    }
}

/// The host's rows for the merged view: none where the system's bin cannot be listed (macOS).
pub fn load_host() -> Result<Vec<BinRow>, String> {
    if HOST_SUPPORTED {
        system::load()
    } else {
        Ok(Vec::new())
    }
}

/// Puts the items with these ids back where they were deleted from.
pub fn restore(ids: &[OsString]) -> Result<(), String> {
    system::restore(ids)
}

/// Deletes the items with these ids for good.
pub fn purge(ids: &[OsString]) -> Result<(), String> {
    system::purge(ids)
}

/// Deletes everything in the bin for good.
pub fn empty() -> Result<(), String> {
    system::empty()
}

// ---- the bins of open volumes ------------------------------------------------------------

/// One open volume whose format has a bin.
#[derive(Clone)]
pub struct VolumeBin {
    /// The sidebar source.
    pub source: SourceId,
    /// Its sidebar name: the Drive column.
    pub label: String,
    /// What to list.
    pub fs: Arc<dyn FileSystem>,
    /// The write side when writing is on for it.
    pub writer: Option<PortableWriter>,
    /// Why Restore and Delete are off, when `writer` is `None`.
    pub reason: Option<String>,
}

/// The formats whose bin the engine lists.
const BIN_FORMATS: [&str; 4] = ["HFS", "HFS+", "HFSX", "NTFS"];

/// Every open volume that has a bin, in sidebar order. Reads memory only.
pub fn volume_bins(sources: &Sources, cx: &App) -> Vec<VolumeBin> {
    sources
        .items()
        .iter()
        .filter(|source| {
            matches!(source.kind, SourceKind::Volume { .. })
                && source.snapshot.is_none()
                && source.availability.is_browsable()
                && source
                    .format
                    .as_ref()
                    .is_some_and(|format| BIN_FORMATS.contains(&format.as_str()))
        })
        .map(|source| {
            let label = source.label.to_string();
            let writer = sources.writer_of(source.id).cloned();
            let reason = match (&writer, sources.write_offer(source.id, cx)) {
                (Some(_), _) => None,
                (None, Some(WriteOffer::Enable)) => {
                    Some(format!("Enable writing on {label} to restore or delete"))
                }
                (None, Some(WriteOffer::Blocked(text))) => Some(text),
                (None, None) if !super::sources::experimental_on(cx) => Some(format!(
                    "Turn on Experimental in Settings, then enable writing on {label}"
                )),
                (None, _) => Some(format!("{label} is read-only")),
            };
            VolumeBin {
                source: source.id,
                label,
                fs: Arc::clone(&source.fs),
                writer,
                reason,
            }
        })
        .collect()
}

/// The rows of one volume's bin. Blocking.
pub fn load_volume(bin: &VolumeBin) -> Result<Vec<BinRow>, String> {
    let entries = bin_items::list_bin(bin.fs.as_ref()).map_err(|error| {
        format!(
            "{}: {}",
            bin.label,
            super::sources::write_error_text(&error)
        )
    })?;
    Ok(entries
        .into_iter()
        .map(|entry| row_of(bin, entry))
        .collect())
}

fn row_of(bin: &VolumeBin, entry: BinEntry) -> BinRow {
    let parent = entry
        .original_folder
        .as_ref()
        .map(|parts| PathBuf::from(format!("/{}", parts.join("/"))))
        .unwrap_or_default();
    BinRow {
        id: OsString::from(format!(
            "volume:{:?}:{}:{}",
            bin.source, entry.bin.0, entry.name
        )),
        name: entry.display_name().to_owned(),
        parent,
        deleted: entry.deleted.map(|time| time.unix_seconds()),
        size: entry.size.map_or(BinSize::Unknown, BinSize::Bytes),
        origin: Origin::Volume(bin.source),
        drive: bin.label.clone(),
        locked: bin.reason.clone().filter(|_| bin.writer.is_none()),
        entry: Some(entry),
    }
}

/// Puts `entries` of `bin` back. `on_clash` answers for a name that is taken; `progress` is told
/// how many entries are done. Blocking.
pub fn restore_volume(
    bin: &VolumeBin,
    entries: &[BinEntry],
    on_clash: &mut dyn FnMut(&BinEntry, &str) -> Clash,
    progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
) -> Result<usize, String> {
    let writer = bin.writer.as_ref().ok_or_else(|| locked_text(bin))?;
    writer
        .restore_from_bin(entries, on_clash, progress)
        .map(|done| done.len())
        .map_err(|error| super::sources::write_error_text(&error))
}

/// Removes `entries` of `bin` for good. Blocking.
pub fn empty_volume(
    bin: &VolumeBin,
    entries: &[BinEntry],
    progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
) -> Result<usize, String> {
    let writer = bin.writer.as_ref().ok_or_else(|| locked_text(bin))?;
    writer
        .empty_bin(entries, progress)
        .map_err(|error| super::sources::write_error_text(&error))
}

fn locked_text(bin: &VolumeBin) -> String {
    bin.reason
        .clone()
        .unwrap_or_else(|| format!("{} is read-only", bin.label))
}

/// One line of the Empty confirmation: a bin, what it holds, and whether it will be emptied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmptyLine {
    /// The Drive name.
    pub drive: String,
    /// Items in it.
    pub items: usize,
    /// Bytes of its files.
    pub bytes: u64,
    /// False for a disk open read-only: it is skipped.
    pub writable: bool,
}

/// "This PC: 41 items, 2.3 GB · Mac Disk: 6 items, 120 MB · Archive.img: read-only, skipped".
pub fn empty_summary(lines: &[EmptyLine]) -> String {
    lines
        .iter()
        .map(|line| {
            if line.writable {
                format!(
                    "{}: {}, {}",
                    line.drive,
                    crate::format::items(line.items),
                    crate::format::size(line.bytes)
                )
            } else {
                format!("{}: read-only, skipped", line.drive)
            }
        })
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// The lines of the Empty confirmation for `rows`, one per bin, host first.
pub fn empty_lines(rows: &[BinRow]) -> Vec<EmptyLine> {
    let mut lines: Vec<(Origin, EmptyLine)> = Vec::new();
    for row in rows {
        let bytes = match row.size {
            BinSize::Bytes(bytes) => bytes,
            _ => 0,
        };
        match lines.iter_mut().find(|(origin, _)| *origin == row.origin) {
            Some((_, line)) => {
                line.items = line.items.saturating_add(1);
                line.bytes = line.bytes.saturating_add(bytes);
            }
            None => lines.push((
                row.origin.clone(),
                EmptyLine {
                    drive: row.drive.clone(),
                    items: 1,
                    bytes,
                    writable: row.locked.is_none(),
                },
            )),
        }
    }
    lines.into_iter().map(|(_, line)| line).collect()
}

/// A column of the merged bin the rows can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    /// The name.
    Name,
    /// The original location.
    Place,
    /// The Drive column.
    Drive,
    /// The date deleted.
    Date,
    /// The size.
    Size,
}

/// Sorts `rows` by `column`; the name, then the id, settle a tie so that the order is the same
/// every time. A row with no date or size sorts as the smallest.
pub fn sort_by(rows: &mut [BinRow], column: SortColumn, ascending: bool) {
    let size = |row: &BinRow| match row.size {
        BinSize::Bytes(bytes) => Some(bytes),
        BinSize::Entries(count) => Some(count as u64),
        BinSize::Unknown => None,
    };
    rows.sort_by(|a, b| {
        let first = match column {
            SortColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortColumn::Place => a.place_text().cmp(&b.place_text()),
            SortColumn::Drive => a.drive.to_lowercase().cmp(&b.drive.to_lowercase()),
            SortColumn::Date => a.deleted.cmp(&b.deleted),
            SortColumn::Size => size(a).cmp(&size(b)),
        };
        let first = if ascending { first } else { first.reverse() };
        first
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_sort_by_every_column_both_ways_and_the_same_every_time() {
        let mut a = row("b", 5);
        a.drive = "Mac Disk".into();
        a.size = BinSize::Bytes(10);
        let mut b = row("A", 9);
        b.size = BinSize::Unknown;
        let mut c = row("c", 7);
        c.drive = "Archive".into();
        c.size = BinSize::Bytes(2);
        c.deleted = None;
        let rows = vec![a, b, c];
        let order = |column, ascending| {
            let mut sorted = rows.clone();
            sort_by(&mut sorted, column, ascending);
            sorted.iter().map(|r| r.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(order(SortColumn::Name, true), ["A", "b", "c"]);
        assert_eq!(order(SortColumn::Date, false), ["A", "b", "c"]);
        assert_eq!(order(SortColumn::Date, true), ["c", "b", "A"]);
        assert_eq!(order(SortColumn::Size, true), ["A", "c", "b"]);
        assert_eq!(order(SortColumn::Drive, true), ["c", "b", "A"]);
    }

    #[test]
    fn the_empty_confirmation_lists_each_bin_and_skips_read_only_disks() {
        let mut volume = row("x", 1);
        volume.origin = Origin::Volume(crate::state::sources::SourceId::for_test(1));
        volume.drive = "Archive.img".into();
        volume.locked = Some("read-only".into());
        let mut host = row("h", 2);
        host.size = BinSize::Bytes(1024);
        let lines = empty_lines(&[host.clone(), row("g", 3), volume]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].items, 2);
        assert!(lines[0].writable && !lines[1].writable);
        let text = empty_summary(&lines);
        assert!(
            text.starts_with(&format!("{}: 2 items", host_drive())),
            "{text}"
        );
        assert!(text.ends_with("Archive.img: read-only, skipped"), "{text}");
    }

    #[test]
    fn a_volume_row_with_no_recorded_folder_says_unknown() {
        let mut volume = row("x", 1);
        volume.origin = Origin::Volume(crate::state::sources::SourceId::for_test(1));
        volume.parent = PathBuf::new();
        assert_eq!(volume.place_text(), "Unknown");
        volume.parent = PathBuf::from("/Docs/Deep");
        assert_eq!(volume.place_text(), "/Docs/Deep");
    }

    #[test]
    fn a_running_host_listing_is_kept_and_runs_once_more() {
        let mut host = HostListing::default();
        assert!(host.request(), "the first one starts");
        assert!(
            !host.request() && !host.request(),
            "no second one beside it"
        );
        assert!(
            host.finished(),
            "asked again meanwhile: once more, not twice"
        );
        assert!(host.running());
        assert!(!host.finished());
        assert!(!host.running());
    }

    #[cfg(windows)]
    #[test]
    fn sizes_come_from_the_item_on_disk() {
        let dir = std::env::temp_dir().join(format!("disk-atlas-bin-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("five"), b"12345").expect("write");
        assert_eq!(size_on_disk(&dir.join("five")), Some(BinSize::Bytes(5)));
        assert_eq!(size_on_disk(&dir), Some(BinSize::Entries(1)));
        assert_eq!(size_on_disk(&dir.join("gone")), None);
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    fn row(name: &str, deleted: i64) -> BinRow {
        BinRow {
            id: OsString::from(format!("{name}-{deleted}")),
            name: name.to_owned(),
            parent: PathBuf::from("/x"),
            deleted: Some(deleted),
            size: BinSize::Unknown,
            origin: Origin::Host,
            drive: host_drive().to_owned(),
            entry: None,
            locked: None,
        }
    }

    #[test]
    fn newest_first_then_by_name_ignoring_case() {
        let mut rows = vec![row("b", 5), row("A", 9), row("a", 5), row("c", 9)];
        sort_newest(&mut rows);
        let names: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.deleted)).collect();
        assert_eq!(
            names,
            [
                ("A", Some(9)),
                ("c", Some(9)),
                ("a", Some(5)),
                ("b", Some(5))
            ]
        );
    }

    #[test]
    fn size_column_reads_files_folders_and_unknown() {
        assert_eq!(size_text(BinSize::Bytes(0)), crate::format::size(0));
        assert_eq!(size_text(BinSize::Entries(3)), crate::format::items(3));
        assert_eq!(size_text(BinSize::Unknown), "");
    }

    #[test]
    fn extreme_times_and_empty_names_sort_without_panicking() {
        let mut rows = vec![row("", i64::MIN), row("", i64::MAX), row("\u{0}", 0)];
        sort_newest(&mut rows);
        assert_eq!(rows[0].deleted, Some(i64::MAX));
        assert_eq!(rows[2].deleted, Some(i64::MIN));
    }
}
