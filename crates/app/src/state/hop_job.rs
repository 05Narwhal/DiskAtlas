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

//! What a Hop transfer is to the copy queue (Y5 H3): the work a queue job carries, how it ended,
//! the words for the footer, and the history of finished transfers. The engine is `atlas-hop`;
//! `state/transfers.rs` runs the work and `state/hop.rs` owns the service. Plain data, no window.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};

use atlas_hop::recv::ReceiveOutcome;
use atlas_hop::send::SendOutcome;
use atlas_hop::service::Service;
use atlas_hop::session::{CancelToken, HopError, Progress as HopProgress};
use atlas_hop::tls::Fingerprint;

use crate::format;
use crate::state::transfers::{JobId, Notice, NoticeKind};

/// Finished transfers kept in the history.
pub const HISTORY_MAX: usize = 200;
/// The longest text of one history field kept.
const FIELD_MAX: usize = 200;

/// Which way the bytes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Send,
    Receive,
}

/// How a Hop transfer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    Done,
    /// The user (here or there) stopped it.
    Cancelled,
    /// The other user said no.
    Declined,
    /// The connection went; what arrived is kept and a later send resumes.
    Interrupted,
    /// The other device does not know this one.
    NotPaired,
    /// The other device is busy with another transfer.
    Busy,
    Failed,
}

impl EndKind {
    fn word(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Declined => "declined",
            Self::Interrupted => "interrupted",
            Self::NotPaired => "not paired",
            Self::Busy => "busy",
            Self::Failed => "failed",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [
            Self::Done,
            Self::Cancelled,
            Self::Declined,
            Self::Interrupted,
            Self::NotPaired,
            Self::Busy,
            Self::Failed,
        ]
        .into_iter()
        .find(|kind| kind.word() == word)
    }

    /// The history's words: "Sent", "Stopped", "Lost connection".
    pub fn label(self, direction: Direction) -> &'static str {
        match (self, direction) {
            (Self::Done, Direction::Send) => "Sent",
            (Self::Done, Direction::Receive) => "Received",
            (Self::Cancelled, _) => "Stopped",
            (Self::Declined, _) => "Declined",
            (Self::Interrupted, _) => "Interrupted",
            (Self::NotPaired, _) => "Not paired",
            (Self::Busy, _) => "Busy",
            (Self::Failed, _) => "Failed",
        }
    }
}

/// A Hop job for the queue. Cloneable like the other work: the pieces are shared.
#[derive(Clone)]
pub enum HopWork {
    Send(SendWork),
    Receive(ReceiveWork),
}

/// Files and folders on their way to a trusted device.
#[derive(Clone)]
pub struct SendWork {
    pub service: Arc<Service>,
    pub to: Fingerprint,
    /// Where the device answers, best first.
    pub addrs: Vec<SocketAddr>,
    pub roots: Vec<PathBuf>,
    /// The device's name, for the words.
    pub device: String,
    pub log: Arc<HopLog>,
}

/// The end of a receive, as the service reports it.
pub type EndReceiver = Receiver<Result<ReceiveOutcome, HopError>>;

/// A transfer the service accepted: the queue only watches it.
#[derive(Clone)]
pub struct ReceiveWork {
    pub device: String,
    pub fingerprint: Fingerprint,
    pub folder: PathBuf,
    pub progress: Arc<HopProgress>,
    pub cancel: CancelToken,
    /// The end, from the service's `receive_ended`. Taken by the job thread.
    pub ended: Arc<Mutex<Option<EndReceiver>>>,
    pub log: Arc<HopLog>,
}

impl HopWork {
    pub fn device(&self) -> &str {
        match self {
            Self::Send(send) => &send.device,
            Self::Receive(receive) => &receive.device,
        }
    }

    /// How many items the user asked for (a send); a receive does not know until it starts.
    pub fn asked(&self) -> u64 {
        match self {
            Self::Send(send) => send.roots.len() as u64,
            Self::Receive(_) => 0,
        }
    }

    /// The folder a send's first item is in, for "Documents \u{2192} Julian's PC".
    pub fn source_label(&self) -> String {
        match self {
            Self::Send(send) => send
                .roots
                .first()
                .and_then(|root| root.parent())
                .map_or_else(String::new, label_of),
            Self::Receive(receive) => receive.device.clone(),
        }
    }
}

fn label_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// How a Hop job ended, with what the words need.
#[derive(Debug, Clone)]
pub struct HopEnd {
    pub direction: Direction,
    pub device: String,
    pub fingerprint: Fingerprint,
    pub kind: EndKind,
    pub files: u64,
    pub bytes: u64,
    /// Bytes that an earlier try had already moved.
    pub resumed: u64,
    /// Items stored under another name than they had.
    pub renamed: usize,
    /// The engine's words when it failed.
    pub detail: String,
    /// Where received files went.
    pub folder: Option<PathBuf>,
}

impl HopEnd {
    pub fn from_send(
        work: &SendWork,
        result: Result<SendOutcome, HopError>,
        progress: (u64, u64),
    ) -> Self {
        let mut end = Self::empty(Direction::Send, &work.device, work.to, None);
        match result {
            Ok(done) => {
                end.files = done.files;
                end.bytes = done.bytes;
                end.resumed = done.resumed_bytes;
            }
            Err(error) => {
                end.files = progress.0;
                end.bytes = progress.1;
                end.fail(&error);
            }
        }
        end
    }

    pub fn from_receive(
        work: &ReceiveWork,
        result: Result<ReceiveOutcome, HopError>,
        progress: (u64, u64),
    ) -> Self {
        let mut end = Self::empty(
            Direction::Receive,
            &work.device,
            work.fingerprint,
            Some(work.folder.clone()),
        );
        match result {
            Ok(done) => {
                end.files = done.files;
                end.bytes = done.bytes;
                end.resumed = done.resumed_bytes;
                end.renamed = done.renamed;
            }
            Err(error) => {
                end.files = progress.0;
                end.bytes = progress.1;
                end.fail(&error);
            }
        }
        end
    }

    fn empty(
        direction: Direction,
        device: &str,
        fingerprint: Fingerprint,
        folder: Option<PathBuf>,
    ) -> Self {
        Self {
            direction,
            device: device.to_owned(),
            fingerprint,
            kind: EndKind::Done,
            files: 0,
            bytes: 0,
            resumed: 0,
            renamed: 0,
            detail: String::new(),
            folder,
        }
    }

    fn fail(&mut self, error: &HopError) {
        self.kind = match error {
            HopError::Cancelled | HopError::PeerCancelled => EndKind::Cancelled,
            HopError::Declined => EndKind::Declined,
            HopError::NotPaired => EndKind::NotPaired,
            HopError::Busy => EndKind::Busy,
            HopError::Connection(_) => EndKind::Interrupted,
            _ => EndKind::Failed,
        };
        self.detail = error.to_string();
    }

    /// "3 files" / "1 file".
    fn files_text(&self) -> String {
        if self.files == 1 {
            "1 file".to_owned()
        } else {
            format!("{} files", format::grouped(self.files))
        }
    }

    /// The footer's account.
    pub fn notice(&self, job: JobId) -> Notice {
        let name = &self.device;
        let sending = self.direction == Direction::Send;
        let (kind, text) = match self.kind {
            EndKind::Done => {
                let mut text = if sending {
                    format!(
                        "Sent {} ({}) to {name}.",
                        self.files_text(),
                        format::size(self.bytes)
                    )
                } else {
                    format!(
                        "Received {} ({}) from {name}.",
                        self.files_text(),
                        format::size(self.bytes)
                    )
                };
                if self.resumed > 0 {
                    text.push_str(&format!(
                        " Picked up where it stopped ({} was already there).",
                        format::size(self.resumed)
                    ));
                }
                if self.renamed > 0 {
                    text.push_str(&format!(
                        " {} renamed to fit this disk.",
                        format::grouped(self.renamed as u64)
                    ));
                }
                (NoticeKind::Done, text)
            }
            EndKind::Cancelled => (
                NoticeKind::Stopped,
                if sending {
                    "Send stopped.".to_owned()
                } else {
                    "Receive stopped. What had arrived was removed.".to_owned()
                },
            ),
            EndKind::Declined => (NoticeKind::Stopped, format!("{name} declined.")),
            EndKind::Interrupted => (
                NoticeKind::Failed,
                if sending {
                    format!(
                        "Lost the connection to {name}. Send again to pick up where it stopped."
                    )
                } else {
                    format!(
                        "Lost the connection to {name}. It picks up where it stopped when they send again."
                    )
                },
            ),
            EndKind::NotPaired => (
                NoticeKind::Failed,
                format!(
                    "{name} does not know this device any more. Pair again: open Nearby on both devices and choose Pair a new device."
                ),
            ),
            EndKind::Busy => (
                NoticeKind::Failed,
                format!("{name} is busy with another transfer. Try again in a moment."),
            ),
            EndKind::Failed => (
                NoticeKind::Failed,
                format!(
                    "Could not {} {name}: {}.",
                    if sending { "send to" } else { "receive from" },
                    self.detail.trim_end_matches('.')
                ),
            ),
        };
        Notice {
            job,
            kind,
            text,
            reveal: (self.kind == EndKind::Done && !sending)
                .then(|| self.folder.clone())
                .flatten(),
            details: None,
        }
    }
}

// ---- the history ---------------------------------------------------------------------------

/// One finished transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// Unix milliseconds.
    pub at_ms: i64,
    pub direction: Direction,
    pub device: String,
    pub files: u64,
    pub bytes: u64,
    pub result: EndKind,
}

impl HistoryEntry {
    pub fn of(end: &HopEnd, at_ms: i64) -> Self {
        Self {
            at_ms,
            direction: end.direction,
            device: clean(&end.device),
            files: end.files,
            bytes: end.bytes,
            result: end.kind,
        }
    }

    fn line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            self.at_ms,
            if self.direction == Direction::Send {
                "send"
            } else {
                "receive"
            },
            self.device,
            self.files,
            self.bytes,
            self.result.word()
        )
    }

    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.split('\t');
        let at_ms = parts.next()?.parse().ok()?;
        let direction = match parts.next()? {
            "send" => Direction::Send,
            "receive" => Direction::Receive,
            _ => return None,
        };
        let device = clean(parts.next()?);
        let files = parts.next()?.parse().ok()?;
        let bytes = parts.next()?.parse().ok()?;
        let result = EndKind::from_word(parts.next()?)?;
        Some(Self {
            at_ms,
            direction,
            device,
            files,
            bytes,
            result,
        })
    }
}

/// A field the file can hold: no tabs or line breaks, bounded.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(FIELD_MAX)
        .collect()
}

/// The history, and which devices said "not paired" lately. Shared between the service's
/// threads, the queue's job threads and the UI.
pub struct HopLog {
    entries: Mutex<Vec<HistoryEntry>>,
    not_paired: Mutex<HashSet<Fingerprint>>,
    path: Option<PathBuf>,
}

impl HopLog {
    /// Reads the history file at `path` (a missing or damaged line is skipped, never an error).
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut entries: Vec<HistoryEntry> = path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| text.lines().filter_map(HistoryEntry::parse).collect())
            .unwrap_or_default();
        let extra = entries.len().saturating_sub(HISTORY_MAX);
        entries.drain(..extra);
        Self {
            entries: Mutex::new(entries),
            not_paired: Mutex::new(HashSet::new()),
            path,
        }
    }

    /// Adds a finished transfer, newest last, and saves the file.
    pub fn record(&self, end: &HopEnd) {
        let at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0));
        if end.kind == EndKind::NotPaired {
            self.lock_flags().insert(end.fingerprint);
        } else if end.kind == EndKind::Done {
            self.lock_flags().remove(&end.fingerprint);
        }
        let text = {
            let mut entries = self.lock_entries();
            entries.push(HistoryEntry::of(end, at_ms));
            let extra = entries.len().saturating_sub(HISTORY_MAX);
            entries.drain(..extra);
            entries.iter().map(HistoryEntry::line).collect::<String>()
        };
        if let Some(path) = &self.path {
            let temp = path.with_extension("tmp");
            if std::fs::write(&temp, text).is_ok() && std::fs::rename(&temp, path).is_err() {
                // A failed save only costs the history of this session's last transfer.
                let _ = std::fs::remove_file(&temp);
            }
        }
    }

    /// Newest first.
    pub fn entries(&self) -> Vec<HistoryEntry> {
        let mut out = self.lock_entries().clone();
        out.reverse();
        out
    }

    /// Forgets the history (and the file).
    pub fn clear(&self) {
        self.lock_entries().clear();
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
    }

    pub fn is_not_paired(&self, fingerprint: &Fingerprint) -> bool {
        self.lock_flags().contains(fingerprint)
    }

    pub fn clear_not_paired(&self, fingerprint: &Fingerprint) {
        self.lock_flags().remove(fingerprint);
    }

    fn lock_entries(&self) -> std::sync::MutexGuard<'_, Vec<HistoryEntry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_flags(&self) -> std::sync::MutexGuard<'_, HashSet<Fingerprint>> {
        self.not_paired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(kind: EndKind, direction: Direction) -> HopEnd {
        HopEnd {
            kind,
            files: 3,
            bytes: 3_000_000,
            ..HopEnd::empty(direction, "Laptop\tof\nJulian", [7; 32], None)
        }
    }

    #[test]
    fn a_history_line_survives_a_round_trip_and_hostile_text_cannot_split_it() {
        let entry = HistoryEntry::of(&end(EndKind::Done, Direction::Send), 1_700_000_000_000);
        assert_eq!(entry.device, "LaptopofJulian");
        assert_eq!(HistoryEntry::parse(entry.line().trim_end()), Some(entry));
        for bad in [
            "",
            "x\tsend\ta\t1\t1\tdone",
            "1\tsideways\ta\t1\t1\tdone",
            "1\tsend\ta\t-1\t1\tdone",
            "1\tsend\ta\t1\t1\tmaybe",
        ] {
            assert_eq!(HistoryEntry::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_log_keeps_the_newest_and_remembers_who_said_not_paired() {
        let log = HopLog::load(None);
        for _ in 0..HISTORY_MAX + 5 {
            log.record(&end(EndKind::Done, Direction::Receive));
        }
        assert_eq!(log.entries().len(), HISTORY_MAX);
        log.record(&end(EndKind::NotPaired, Direction::Send));
        assert!(log.is_not_paired(&[7; 32]));
        log.record(&end(EndKind::Done, Direction::Send));
        assert!(!log.is_not_paired(&[7; 32]));
    }

    #[test]
    fn the_words_say_what_happened_and_what_to_do() {
        let say = |kind, direction| end(kind, direction).notice(JobId(1));
        let sent = say(EndKind::Done, Direction::Send).text;
        assert!(sent.starts_with("Sent 3 files ("), "{sent}");
        assert!(sent.ends_with("to Laptop\tof\nJulian."), "{sent}");
        let lost = say(EndKind::Interrupted, Direction::Send);
        assert_eq!(lost.kind, NoticeKind::Failed);
        assert!(lost.text.contains("Send again"));
        assert_eq!(
            say(EndKind::Declined, Direction::Send).kind,
            NoticeKind::Stopped
        );
        assert!(
            say(EndKind::NotPaired, Direction::Send)
                .text
                .contains("Pair a new device")
        );
    }
}
