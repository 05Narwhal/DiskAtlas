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

//! Burning a disc (`y4-writers.md` section 10, Y4 F8). Enable writing on a disc in a burner
//! mounts the same [`PendingFs`] as a SquashFS image: every change is recorded and shown at
//! once, and **nothing reaches the drive until Burn** and the confirmation. Burn is the pending
//! bar's action (B5's mechanism). It opens the drive for writing, reads it and replays the list
//! onto the disc's UDF volume (`fs::disc::prepare`), streams the plan, verifies, and mounts the
//! disc again from fresh bytes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use disk_atlas_lib::fs::disc::{self, BurnSettings, Progress};
use disk_atlas_lib::fs::pending::PendingFs;
use disk_atlas_lib::fs::rebuild::{ChangedSource, RebuildFormat};
use disk_atlas_lib::io::device;

use super::writing::{WriteTarget, reopen_read_only};
use super::{
    Arc, Availability, Content, Context, Disk, FileSystem, SharedString, SourceGroup, SourceId,
    SourceKind, Sources, SourcesEvent,
};

/// Where a burn is, for the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Reading the drive and planning.
    Preparing,
    /// Writing.
    Burning,
    /// Reading every file back from the disc.
    Verifying,
}

/// What the bar shows of a burn that is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurnView {
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
    /// The person pressed Cancel and the burn is stopping.
    pub cancelling: bool,
    /// Milliseconds since this phase began (for the speed and the time left).
    pub elapsed_ms: u64,
}

/// The choices the bar offers before Burn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscOptions {
    /// Close the disc for good afterwards.
    pub finish_disc: bool,
    /// Read every file back and compare it.
    pub verify: bool,
    /// Eject the disc when the burn is done.
    pub eject: bool,
    /// How many recorded files changed on the host since they were recorded (a burn that found
    /// them stopped before it wrote anything and told the person which).
    pub changed: usize,
    /// Leave those files out of the burn.
    pub skip_changed: bool,
}

/// One of the choices before Burn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscOption {
    FinishDisc,
    Verify,
    Eject,
    /// Leave out the files that changed since they were recorded.
    SkipChanged,
}

/// The numbers a running burn shares with the UI (written on the background thread).
#[derive(Default)]
pub(super) struct Shared {
    phase: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
    /// When the current phase began.
    phase_began: std::sync::Mutex<Option<std::time::Instant>>,
}

impl Shared {
    fn start(&self) {
        self.phase.store(0, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.cancel.store(false, Ordering::Relaxed);
        if let Ok(mut began) = self.phase_began.lock() {
            *began = Some(std::time::Instant::now());
        }
    }

    fn step(&self, phase: Phase, progress: Progress) {
        let code = match phase {
            Phase::Preparing => 0,
            Phase::Burning => 1,
            Phase::Verifying => 2,
        };
        if self.phase.load(Ordering::Relaxed) != code
            && let Ok(mut began) = self.phase_began.lock()
        {
            *began = Some(std::time::Instant::now());
        }
        self.phase.store(code, Ordering::Relaxed);
        self.done.store(progress.done, Ordering::Relaxed);
        self.total.store(progress.total, Ordering::Relaxed);
    }

    fn view(&self) -> BurnView {
        BurnView {
            phase: match self.phase.load(Ordering::Relaxed) {
                0 => Phase::Preparing,
                1 => Phase::Burning,
                _ => Phase::Verifying,
            },
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            cancelling: self.cancel.load(Ordering::Relaxed),
            elapsed_ms: self
                .phase_began
                .lock()
                .ok()
                .and_then(|began| began.map(|at| at.elapsed().as_millis() as u64))
                .unwrap_or(0),
        }
    }
}

/// What the app keeps for a disc under write.
pub(super) struct DiscState {
    /// The disc's read mount: what Turn writing off goes back to, and the source of a copy
    /// within the disc.
    base: Arc<dyn FileSystem>,
    shared: Arc<Shared>,
    /// "Finish disc": close the disc for good. Off unless the person turned it on.
    pub(super) finish_disc: bool,
    /// Read every file back after the burn. On unless the person turned it off.
    pub(super) verify: bool,
    /// Eject the disc when the burn is done (off unless the person turned it on).
    pub(super) eject: bool,
    /// Files a burn found changed on the host, which the person has been told about: Burn again
    /// takes them as they are now, or they are left out (`skip_changed`).
    changed: Vec<ChangedSource>,
    skip_changed: bool,
    /// A burn failed after it started: the disc may differ from the tree the list was made
    /// against, so another Burn waits until writing is turned off and on again.
    stale: bool,
    /// For a blank disc, which has no volume: the whole-disk row as it was before Enable writing
    /// made it a UDF volume (Turn writing off puts it back; `base` is only the empty volume).
    whole: Option<WholeRow>,
}

/// A whole-disk row before it stood for a blank disc's new volume.
pub(super) struct WholeRow {
    fs: Arc<dyn FileSystem>,
    availability: Availability,
    format: Option<SharedString>,
}

/// The discs under write.
pub(super) type Discs = HashMap<SourceId, DiscState>;

/// The question before Burn: what is written, and what a write-once disc does with it.
pub(super) fn burn_question(
    label: &str,
    count: usize,
    finish_disc: bool,
    verify: bool,
) -> (String, String) {
    let finish = if finish_disc {
        "The disc is closed for good afterwards: nothing can be added to it."
    } else {
        "The disc is left open where its media allows, so more can be added later."
    };
    let check = if verify {
        "Every file is read back and compared afterwards."
    } else {
        "The files are not read back afterwards (Verify is off)."
    };
    (
        format!(
            "Burn {count} change{} to \u{201c}{label}\u{201d}?",
            if count == 1 { "" } else { "s" }
        ),
        format!(
            "This writes to the disc. Space used on a write-once disc is used for good, and a \
             burn that is cancelled keeps what was written. {finish} {check}"
        ),
    )
}

/// The disc the burn of `id` goes to, as a mount target: the whole volume of the optical disk
/// (a blank disc's row has no volume: it is the whole disk from the start).
fn target_of(sources: &Sources, id: SourceId) -> Option<WriteTarget> {
    let source = sources.source(id)?;
    let (disk, start, len) = match source.kind {
        SourceKind::Volume { disk, start, len } => (disk, start, len),
        SourceKind::WholeDisk { disk } => (disk, 0, sources.disk(disk).map_or(0, |d| d.size)),
        _ => return None,
    };
    let disk: &Disk = sources.disk(disk)?;
    Some(WriteTarget {
        path: disk.path.clone(),
        group: SourceGroup::Disks,
        start,
        len,
        label: source.label.clone(),
        format: "UDF",
        system: None,
        encryption: None,
        set: None,
        journal: None,
    })
}

impl Sources {
    /// The optical drive `id` is a volume of.
    pub(super) fn disc_of(&self, id: SourceId) -> Option<&Disk> {
        let (SourceKind::Volume { disk, .. } | SourceKind::WholeDisk { disk }) =
            self.source(id)?.kind
        else {
            return None;
        };
        self.disk(disk).filter(|disk| disk.optical)
    }

    /// Enable writing on a disc: the pending view over the disc's read mount. Reads and
    /// writes nothing on the drive.
    pub(super) fn enable_disc(&mut self, id: SourceId, cx: &mut Context<Self>) {
        let Some(source) = self.source(id) else {
            return;
        };
        if matches!(source.kind, SourceKind::WholeDisk { .. }) {
            self.enable_blank_disc(id, cx);
            return;
        }
        let base = Arc::clone(&source.fs);
        let view = Arc::new(PendingFs::new(Arc::clone(&base), RebuildFormat::Udf));
        let fs: Arc<dyn FileSystem> = view.clone();
        self.finish_enable(id, fs, Content::Udf, Vec::new(), cx);
        if let Some(writing) = self.writing.get_mut(&id) {
            // A bin folder would be burned with the rest, and on a write-once disc for good.
            writing.writer.set_binless();
            writing.rebuild = Some(view);
        }
        self.discs.insert(
            id,
            DiscState {
                base,
                shared: Arc::default(),
                finish_disc: false,
                verify: true,
                eject: false,
                changed: Vec::new(),
                skip_changed: false,
                stale: false,
                whole: None,
            },
        );
    }

    /// Enable writing on the whole-disk row of a burner: the drive is opened (the one write
    /// handle before Burn, to read the disc's state) and a blank write-once disc gets the empty
    /// volume it would be given. A disc that is not blank is refused with the reason: the row
    /// shows nothing to add to, and Disk Atlas never erases or formats.
    fn enable_blank_disc(&mut self, id: SourceId, cx: &mut Context<Self>) {
        let Some(target) = target_of(self, id) else {
            return;
        };
        self.write_busy.insert(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let path = target.path.clone();
            let opened = cx
                .background_executor()
                .spawn(async move {
                    let drive = disc::open_drive(&path)?;
                    disc::open_blank(&drive, "Disk Atlas disc")
                })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                match opened {
                    Ok(blank) => this.finish_enable_blank(id, blank.base, cx),
                    Err(error) => {
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: {error}"
                            ),
                            failed: true,
                        });
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The blank disc's row becomes the empty UDF volume while writing is on.
    fn finish_enable_blank(
        &mut self,
        id: SourceId,
        base: Arc<dyn FileSystem>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.source(id) else {
            return;
        };
        let was = WholeRow {
            fs: Arc::clone(&source.fs),
            availability: source.availability.clone(),
            format: source.format.clone(),
        };
        let view = Arc::new(PendingFs::new(Arc::clone(&base), RebuildFormat::Udf));
        let fs: Arc<dyn FileSystem> = view.clone();
        self.finish_enable(id, fs, Content::Udf, Vec::new(), cx);
        let Some(writing) = self.writing.get_mut(&id) else {
            return;
        };
        writing.writer.set_binless();
        writing.rebuild = Some(view);
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            source.availability = Availability::Browsable;
            source.format = Some(SharedString::from("UDF"));
        }
        self.discs.insert(
            id,
            DiscState {
                base,
                shared: Arc::default(),
                finish_disc: false,
                verify: true,
                eject: false,
                changed: Vec::new(),
                skip_changed: false,
                stale: false,
                whole: Some(was),
            },
        );
        cx.notify();
    }

    /// Turn writing off on a disc: the read mount comes back. Refused while changes wait.
    pub(super) fn disable_disc(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.write_busy.contains(&id) {
            return;
        }
        let pending = self
            .writing
            .get(&id)
            .and_then(|w| w.rebuild.as_ref())
            .map_or(0, |view| view.pending());
        if pending > 0 {
            cx.emit(SourcesEvent::Notice {
                text: format!(
                    "\u{201c}{}\u{201d} has {pending} change{} not burned yet: burn or discard \
                     {} first.",
                    self.write_label(id).unwrap_or_default(),
                    if pending == 1 { "" } else { "s" },
                    if pending == 1 { "it" } else { "them" },
                ),
                failed: true,
            });
            return;
        }
        let Some(state) = self.discs.remove(&id) else {
            return;
        };
        if let Some(was) = state.whole {
            // A blank disc's row goes back to what it was: nothing to read.
            if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
                source.availability = was.availability;
                source.format = was.format;
            }
            self.finish_disable(id, Some(was.fs), cx);
            return;
        }
        self.finish_disable(id, Some(state.base), cx);
    }

    /// What the bar shows of a running burn on `id`.
    pub fn burn_view(&self, id: SourceId) -> Option<BurnView> {
        let state = self.discs.get(&id)?;
        self.write_busy.contains(&id).then(|| state.shared.view())
    }

    /// Whether a burn is running on the optical drive at `path`.
    pub(super) fn disc_is_burning(&self, path: &std::path::Path) -> bool {
        self.write_busy.iter().any(|id| {
            self.discs.contains_key(id) && self.disc_of(*id).is_some_and(|disk| disk.path == path)
        })
    }

    /// Whether `id` is a disc under write (its bar says Burn, not Apply).
    pub fn is_disc(&self, id: SourceId) -> bool {
        self.discs.contains_key(&id)
    }

    /// The choices before Burn for `id`, when it is a disc under write.
    pub fn disc_options(&self, id: SourceId) -> Option<DiscOptions> {
        self.discs.get(&id).map(|state| DiscOptions {
            finish_disc: state.finish_disc,
            verify: state.verify,
            eject: state.eject,
            changed: state.changed.len(),
            skip_changed: state.skip_changed,
        })
    }

    /// The list of changed files is over (the list was discarded or burned): forget it.
    pub(super) fn forget_changed_sources(&mut self, id: SourceId) {
        if let Some(state) = self.discs.get_mut(&id) {
            state.changed.clear();
            state.skip_changed = false;
        }
    }

    /// Turns one of the Burn choices on or off. Refused while a burn runs.
    pub fn set_disc_option(
        &mut self,
        id: SourceId,
        option: DiscOption,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        if self.write_busy.contains(&id) {
            return;
        }
        if let Some(state) = self.discs.get_mut(&id) {
            match option {
                DiscOption::FinishDisc => state.finish_disc = on,
                DiscOption::Verify => state.verify = on,
                DiscOption::Eject => state.eject = on,
                DiscOption::SkipChanged => state.skip_changed = on,
            }
            cx.emit(SourcesEvent::WritingChanged);
            cx.notify();
        }
    }

    /// The question before Burn for `id`.
    pub fn burn_question(&self, id: SourceId) -> Option<(String, String)> {
        let count = self.writing.get(&id)?.rebuild.as_ref()?.pending();
        let state = self.discs.get(&id)?;
        Some(burn_question(
            &self.write_label(id)?,
            count,
            state.finish_disc,
            state.verify,
        ))
    }

    /// The person pressed Cancel during a burn: it stops between chunks, and a write-once disc
    /// keeps what was written before.
    pub fn cancel_burn(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if let Some(state) = self.discs.get(&id) {
            state.shared.cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    /// Burns the recorded changes (after the question), verifies, and shows the disc as it is
    /// now with writing still on and nothing pending. On a failure the list is kept.
    pub(super) fn burn_changes(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.write_busy.contains(&id) {
            return;
        }
        let (Some(view), Some(state), Some(target)) = (
            self.writing.get(&id).and_then(|w| w.rebuild.clone()),
            self.discs.get(&id),
            target_of(self, id),
        ) else {
            return;
        };
        if view.pending() == 0 {
            return;
        }
        if state.stale {
            cx.emit(SourcesEvent::Notice {
                text: "The disc may have changed since your changes were made (a burn stopped \
                     part way). Turn writing off and on again to see it as it is, then make \
                     the changes again."
                    .into(),
                failed: true,
            });
            return;
        }
        let (base, shared) = (Arc::clone(&state.base), Arc::clone(&state.shared));
        let (finish_disc, verify, eject) = (state.finish_disc, state.verify, state.eject);
        let told: Vec<usize> = state.changed.iter().map(|c| c.index).collect();
        let skip_changed = state.skip_changed;
        let disc_path = target.path.clone();
        let blank_row = state.whole.is_some();
        let cache = Arc::clone(&self.cache);
        let changes = view.changes();
        let count = changes.len();
        shared.start();
        view.set_applying(true);
        self.write_busy.insert(id);
        cx.emit(SourcesEvent::WritingChanged);
        cx.notify();
        // The bar's numbers come from the background thread: look at them a few times a second.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let Ok(running) = this.update(cx, |this, cx| {
                    let running = this.write_busy.contains(&id);
                    if running {
                        cx.notify();
                    }
                    running
                }) else {
                    break;
                };
                if !running {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let old = Arc::clone(&view);
            let job = BurnWork {
                target,
                changes,
                base,
                shared,
                finish_disc,
                verify,
                eject,
                told,
                skip_changed,
                cache,
            };
            let done = cx
                .background_executor()
                .spawn(async move { burn_blocking(job, &old) })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                view.set_applying(false);
                if let Some(changed) = &done.changed {
                    // Nothing was written: the person is told which files changed, and the
                    // bar offers to leave them out; Burn again takes them as they are now.
                    let notice = changed_text(&label, changed);
                    if let Some(state) = this.discs.get_mut(&id) {
                        state.changed.clone_from(changed);
                    }
                    cx.emit(SourcesEvent::Notice {
                        text: notice,
                        failed: true,
                    });
                    cx.emit(SourcesEvent::WritingChanged);
                    cx.notify();
                    return;
                }
                let (mut text, failed) = outcome_text(&done, &label, done.burned.unwrap_or(count));
                if !done.left_out.is_empty() {
                    text.push_str(&format!(" Left out: {}.", left_out_words(&done.left_out)));
                }
                // A blank disc had no volume row: it has one now (or may have, after a burn that
                // stopped). The row that stood for the empty volume goes and the drive is read
                // again, so the disc is listed as any other disc with a UDF volume on it, and
                // adding more is Enable writing on that row.
                if (blank_row && (done.wrote || done.stale)) || done.ejected {
                    this.discs.remove(&id);
                    this.remove_disk(&disc_path, cx);
                    this.rescan_disk(disc_path, true, cx);
                    cx.emit(SourcesEvent::WritingChanged);
                    let more = if done.ejected {
                        "The disc was ejected: put it back to add more."
                    } else {
                        "To add more, turn on writing for the disc\u{2019}s volume."
                    };
                    cx.emit(SourcesEvent::Notice {
                        text: format!("{text} {more}"),
                        failed,
                    });
                    cx.notify();
                    return;
                }
                // The disc is what it is now whenever something was written: show it as it is.
                if let Some(Ok((fs, len))) = done.reopened {
                    let base = Arc::clone(&fs);
                    let new = Arc::new(PendingFs::new(fs, RebuildFormat::Udf));
                    this.replace_view(id, new, len, cx);
                    // `replace_view` makes a new writer: it has no bin either.
                    if let Some(writing) = this.writing.get(&id) {
                        writing.writer.set_binless();
                    }
                    if let Some(state) = this.discs.get_mut(&id) {
                        state.base = base;
                    }
                    cx.emit(SourcesEvent::VolumeWritten(id));
                }
                if done.wrote {
                    this.forget_changed_sources(id);
                }
                // A burn that failed after it started may have changed the disc under a list
                // made against the old tree: another Burn is refused until writing is turned
                // off and on again.
                if done.stale
                    && let Some(state) = this.discs.get_mut(&id)
                {
                    state.stale = true;
                }
                cx.emit(SourcesEvent::Notice { text, failed });
                if !super::writing::experimental_on(cx) {
                    this.drop_pending_when_experimental_goes(id, cx);
                    this.disable_writing(id, cx);
                }
                cx.emit(SourcesEvent::WritingChanged);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// What the background thread of a burn needs.
struct BurnWork {
    target: WriteTarget,
    changes: disk_atlas_lib::fs::rebuild::ChangeList,
    base: Arc<dyn FileSystem>,
    shared: Arc<Shared>,
    finish_disc: bool,
    verify: bool,
    eject: bool,
    /// Indices of changed files the person was told about already.
    told: Vec<usize>,
    skip_changed: bool,
    cache: Arc<disk_atlas_lib::io::cache::ChunkCache>,
}

/// How the read-back went.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verified {
    /// Verify was off.
    Skipped,
    /// Every file equals its source.
    Same,
    /// These files differ from their sources.
    Different(Vec<String>),
    /// The read-back was cancelled or could not run: what the burn wrote is unchecked.
    Unchecked(String),
}

/// The disc read again after a burn, with the length of its new extent, or why not.
type Reopened = Result<(Arc<dyn FileSystem>, u64), String>;

/// What a burn did, for the notice and for showing the disc again.
struct Done {
    /// Nothing was written: why (the drive, the disc or the list refused before the first write).
    refused: Option<String>,
    /// The write ran and failed or was cancelled: why.
    failed: Option<String>,
    /// The write finished.
    wrote: bool,
    /// The write started and did not finish: the disc may differ from the list's tree.
    stale: bool,
    verified: Verified,
    /// The disc read again, with the length of its new extent.
    reopened: Option<Reopened>,
    /// The drive ejected the disc when it was done.
    ejected: bool,
    /// The burn did not start: these recorded files changed on the host since they were
    /// recorded and the person has not been told yet.
    changed: Option<Vec<ChangedSource>>,
    /// How many changes the burn carried (fewer than the list when files were left out).
    burned: Option<usize>,
    /// Files left out of the burn (Skip changed), by their place on the disc.
    left_out: Vec<String>,
    /// The disc is rewritable: changed in place, a stop leaves the changes made before it.
    rewritable: bool,
}

/// Opens the drive, plans, writes, verifies and mounts the disc again. Blocking. **Once the
/// write has finished the list is discarded and the disc is read again whatever the read-back
/// does**, so a cancelled or failed verify never leaves a burn that already happened armed.
fn burn_blocking(work: BurnWork, view: &PendingFs) -> Done {
    let mut done = Done {
        refused: None,
        failed: None,
        wrote: false,
        stale: false,
        verified: Verified::Skipped,
        reopened: None,
        ejected: false,
        changed: None,
        burned: None,
        left_out: Vec::new(),
        rewritable: false,
    };
    let started = std::time::Instant::now();
    let BurnWork {
        target,
        changes,
        base,
        shared,
        finish_disc,
        verify,
        eject,
        told,
        skip_changed,
        cache,
    } = work;
    // Files that changed on the host since they were recorded are listed before anything is
    // read from the drive: the person leaves them out, burns them as they are now, or cancels.
    let changes = {
        let now = changes.changed_sources();
        if skip_changed && !now.is_empty() {
            let skip: Vec<usize> = now.iter().map(|c| c.index).collect();
            done.left_out = now.iter().map(|c| c.path.clone()).collect();
            changes.without(&skip)
        } else if now.iter().any(|c| !told.contains(&c.index)) {
            done.changed = Some(now);
            return done;
        } else {
            changes
        }
    };
    done.burned = Some(changes.len());
    if changes.is_empty() {
        // Everything was left out: a burn of nothing would use up a write-once disc for good.
        done.refused = Some("Every change was left out, so there is nothing to burn.".into());
        return done;
    }
    // The host's own mount of the disc is moved aside for the burn (an emulated drive has none).
    // A program that is using the disc stops the burn before anything is written, and the notice
    // names it; any other failure is logged and the burn goes on.
    let _hold = if disc::emulated_source(&target.path).is_some() {
        None
    } else {
        match device::hold_disc(&target.path) {
            Ok(hold) => Some(hold),
            Err(error @ disk_atlas_lib::error::Error::InUse { .. }) => {
                done.refused = Some(error.to_string());
                return done;
            }
            Err(error) => {
                tracing::warn!(%error, "the host's mount of the disc stayed");
                None
            }
        }
    };
    let drive = match disc::open_drive(&target.path) {
        Ok(drive) => drive,
        Err(error) => {
            done.refused = Some(error.to_string());
            return done;
        }
    };
    let settings = BurnSettings {
        label: "Disk Atlas disc".into(),
        finish_disc,
    };
    let job = match disc::prepare(&drive, &changes, &settings, Some(base)) {
        Ok(job) => job,
        Err(error) => {
            done.refused = Some(error.to_string());
            return done;
        }
    };
    done.rewritable = job.kind() == disc::DiscKind::Rewritable;
    let burning = Arc::clone(&shared);
    match job.run(&drive, finish_disc, &shared.cancel, &move |p| {
        burning.step(Phase::Burning, p);
    }) {
        Ok(()) => done.wrote = true,
        Err(error) => {
            done.failed = Some(error.to_string());
            done.stale = true;
        }
    }
    if done.wrote {
        done.verified = if verify {
            let verifying = Arc::clone(&shared);
            match job.verify(&drive, &shared.cancel, &move |p| {
                verifying.step(Phase::Verifying, p);
            }) {
                Ok(bad) if bad.is_empty() => Verified::Same,
                Ok(bad) => Verified::Different(bad),
                Err(error) => Verified::Unchecked(error.to_string()),
            }
        } else {
            Verified::Skipped
        };
        // The disc is what it is now: the old list must not be burned again.
        view.discard();
    }
    if done.wrote || done.stale {
        // The new extent: an appended session's VAT lies past the old end.
        let len = drive
            .capacity()
            .map(|c| (u64::from(c.last_lba) + 1).saturating_mul(2048))
            .unwrap_or(target.len);
        let at = WriteTarget {
            len,
            ..target.clone()
        };
        done.reopened =
            Some(reopen_read_only(&at, Content::Udf, None, &cache, false).map(|fs| (fs, len)));
    }
    // Eject last: the disc was read again above, and a disc that is out cannot be.
    if eject && done.wrote && done.failed.is_none() {
        done.ejected = drive.eject().is_ok();
    }
    tracing::info!(
        ms = started.elapsed().as_millis() as u64,
        wrote = done.wrote,
        "disc burn ended"
    );
    done
}

/// "notes.txt" or "a.txt, b.txt and 2 more", for the notice of a burn that left files out.
fn left_out_words(paths: &[String]) -> String {
    let shown: Vec<&str> = paths.iter().take(3).map(String::as_str).collect();
    match paths.len().saturating_sub(shown.len()) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// The notice when a burn stopped before it began because recorded files changed.
fn changed_text(label: &str, changed: &[ChangedSource]) -> String {
    let names: Vec<&str> = changed.iter().take(3).map(|c| c.path.as_str()).collect();
    let more = changed.len().saturating_sub(names.len());
    let list = if more > 0 {
        format!("{} and {more} more", names.join(", "))
    } else {
        names.join(", ")
    };
    let (have, it, is) = if changed.len() == 1 {
        ("A file has", "it", "it is")
    } else {
        ("Files have", "them", "they are")
    };
    format!(
        "{have} changed since you added {it}: {list}. Nothing was written to \u{201c}{label}\u{201d}. \
         Burn again to use {it} as {is} now, or turn on Skip changed."
    )
}

/// The notice after a burn, and whether it is a failure.
fn outcome_text(done: &Done, label: &str, count: usize) -> (String, bool) {
    let changes = format!("{count} change{}", if count == 1 { "" } else { "s" });
    let reopened = match &done.reopened {
        Some(Err(text)) => {
            format!(" The disc could not be read again ({text}): close it and open it again.")
        }
        _ => String::new(),
    };
    if let Some(why) = &done.refused {
        return (
            format!(
                "Could not burn \u{201c}{label}\u{201d}: {why} Nothing was written; the changes \
                 are kept."
            ),
            true,
        );
    }
    if let Some(why) = &done.failed {
        let why = why.trim_end_matches('.');
        let kept = if done.rewritable {
            "The changes made before it stopped are on the disc"
        } else {
            "A write-once disc keeps what was written before it stopped"
        };
        return (
            format!(
                "The burn to \u{201c}{label}\u{201d} stopped: {why}. {kept}, so turn writing \
                 off and on again to see the disc as it is.{reopened}"
            ),
            true,
        );
    }
    match &done.verified {
        Verified::Same => (
            format!(
                "Burned {changes} to \u{201c}{label}\u{201d} and checked every file.{reopened}"
            ),
            done.reopened.as_ref().is_some_and(Result::is_err),
        ),
        Verified::Skipped => (
            format!("Burned {changes} to \u{201c}{label}\u{201d}. Verify was off.{reopened}"),
            done.reopened.as_ref().is_some_and(Result::is_err),
        ),
        Verified::Different(bad) => (
            format!(
                "Burned to \u{201c}{label}\u{201d}, but {} file{} did not read back the same: \
                 {}.{reopened}",
                bad.len(),
                if bad.len() == 1 { "" } else { "s" },
                bad.join(", ")
            ),
            true,
        ),
        Verified::Unchecked(why) => (
            format!(
                "Burned {changes} to \u{201c}{label}\u{201d}; the read-back stopped ({why}), so \
                 the files were not checked.{reopened}"
            ),
            true,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_burn_question_says_write_once_space_is_gone_and_the_disc_stays_open_by_default() {
        let (title, detail) = burn_question("Photos", 3, false, true);
        assert_eq!(title, "Burn 3 changes to \u{201c}Photos\u{201d}?");
        assert!(detail.contains("used for good"));
        assert!(detail.contains("cancelled keeps what was written"));
        assert!(detail.contains("left open"));
        assert!(detail.contains("read back"));
        let (title, detail) = burn_question("Photos", 1, true, false);
        assert!(title.starts_with("Burn 1 change to"));
        assert!(detail.contains("closed for good"));
        assert!(detail.contains("Verify is off") && !detail.contains("compared"));
    }

    fn done(wrote: bool) -> Done {
        Done {
            refused: None,
            failed: None,
            wrote,
            stale: false,
            verified: Verified::Same,
            reopened: None,
            ejected: false,
            changed: None,
            burned: None,
            left_out: Vec::new(),
            rewritable: false,
        }
    }

    /// A burn that already happened is never reported as one that did not, and a verify that
    /// stopped says the files are unchecked (the list is discarded in `burn_blocking` either way).
    #[test]
    fn the_notice_after_a_burn_says_what_happened_and_what_is_kept() {
        let (text, failed) = outcome_text(&done(true), "Backup", 2);
        assert!(text.starts_with("Burned 2 changes") && text.contains("checked every file"));
        assert!(!failed);
        let cancelled = Done {
            verified: Verified::Unchecked("The burn was cancelled.".into()),
            ..done(true)
        };
        let (text, failed) = outcome_text(&cancelled, "Backup", 1);
        assert!(text.starts_with("Burned 1 change to"), "{text}");
        assert!(text.contains("not checked") && failed);
        assert!(!text.contains("changes are kept"), "{text}");
        let differ = Done {
            verified: Verified::Different(vec!["a/b".into()]),
            ..done(true)
        };
        assert!(outcome_text(&differ, "Backup", 1).0.contains("a/b"));
        let refused = Done {
            refused: Some("This drive cannot write discs.".into()),
            ..done(false)
        };
        let (text, failed) = outcome_text(&refused, "Backup", 1);
        assert!(text.contains("Nothing was written; the changes are kept") && failed);
        let stopped = Done {
            failed: Some("The burn was cancelled.".into()),
            stale: true,
            ..done(false)
        };
        let (text, _) = outcome_text(&stopped, "Backup", 1);
        assert!(
            text.contains("keeps what was written") && !text.contains("are kept"),
            "{text}"
        );
        let in_place = Done {
            rewritable: true,
            ..stopped
        };
        let (text, _) = outcome_text(&in_place, "Backup", 1);
        assert!(!text.contains(".."), "{text}");
        assert!(
            text.contains("made before it stopped are on the disc"),
            "{text}"
        );
        let unreadable = Done {
            reopened: Some(Err("no".into())),
            ..done(true)
        };
        assert!(
            outcome_text(&unreadable, "Backup", 1)
                .0
                .contains("open it again")
        );
    }

    #[test]
    fn the_files_left_out_are_named_three_at_a_time() {
        assert_eq!(left_out_words(&["a.txt".into()]), "a.txt");
        let five: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
        assert_eq!(left_out_words(&five), "a, b, c and 2 more");
    }

    #[test]
    fn the_shared_numbers_round_trip_through_the_phases() {
        let shared = Shared::default();
        shared.start();
        assert_eq!(shared.view().phase, Phase::Preparing);
        shared.step(Phase::Burning, Progress { done: 5, total: 9 });
        let view = shared.view();
        assert_eq!((view.phase, view.done, view.total), (Phase::Burning, 5, 9));
        shared.step(Phase::Verifying, Progress { done: 1, total: 2 });
        assert_eq!(shared.view().phase, Phase::Verifying);
        shared.cancel.store(true, Ordering::Relaxed);
        assert!(shared.view().cancelling);
        shared.start();
        assert!(!shared.view().cancelling);
    }
}
