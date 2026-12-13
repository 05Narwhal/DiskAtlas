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
use disk_atlas_lib::fs::rebuild::RebuildFormat;

use super::writing::{WriteTarget, reopen_read_only};
use super::{
    Arc, Content, Context, Disk, FileSystem, SourceGroup, SourceId, SourceKind, Sources,
    SourcesEvent,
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
}

/// The numbers a running burn shares with the UI (written on the background thread).
#[derive(Default)]
pub(super) struct Shared {
    phase: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
}

impl Shared {
    fn start(&self) {
        self.phase.store(0, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.cancel.store(false, Ordering::Relaxed);
    }

    fn step(&self, phase: Phase, progress: Progress) {
        self.phase.store(
            match phase {
                Phase::Preparing => 0,
                Phase::Burning => 1,
                Phase::Verifying => 2,
            },
            Ordering::Relaxed,
        );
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
}

/// The discs under write.
pub(super) type Discs = HashMap<SourceId, DiscState>;

/// The question before Burn: what is written, and what a write-once disc does with it.
pub(super) fn burn_question(label: &str, count: usize, finish_disc: bool) -> (String, String) {
    let finish = if finish_disc {
        "The disc is closed for good afterwards: nothing can be added to it."
    } else {
        "The disc is left open where its media allows, so more can be added later."
    };
    (
        format!(
            "Burn {count} change{} to \u{201c}{label}\u{201d}?",
            if count == 1 { "" } else { "s" }
        ),
        format!(
            "This writes to the disc. Space used on a write-once disc is used for good, and a \
             burn that is cancelled keeps what was written. {finish} Every file is read back \
             and compared afterwards."
        ),
    )
}

/// The disc the burn of `id` goes to, as a mount target: the whole volume of the optical disk.
fn target_of(sources: &Sources, id: SourceId) -> Option<WriteTarget> {
    let source = sources.source(id)?;
    let SourceKind::Volume { disk, start, len } = source.kind else {
        return None;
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
        bitlocker: false,
    })
}

impl Sources {
    /// The optical drive `id` is a volume of.
    pub(super) fn disc_of(&self, id: SourceId) -> Option<&Disk> {
        let SourceKind::Volume { disk, .. } = self.source(id)?.kind else {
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
        let base = Arc::clone(&source.fs);
        let view = Arc::new(PendingFs::new(Arc::clone(&base), RebuildFormat::Udf));
        let fs: Arc<dyn FileSystem> = view.clone();
        self.finish_enable(id, fs, Content::Udf, Vec::new(), cx);
        if let Some(writing) = self.writing.get_mut(&id) {
            writing.rebuild = Some(view);
        }
        self.discs.insert(
            id,
            DiscState {
                base,
                shared: Arc::default(),
                finish_disc: false,
                verify: true,
            },
        );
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
        self.finish_disable(id, state.base, cx);
    }

    /// What the bar shows of a running burn on `id`.
    pub fn burn_view(&self, id: SourceId) -> Option<BurnView> {
        let state = self.discs.get(&id)?;
        self.write_busy.contains(&id).then(|| state.shared.view())
    }

    /// Whether `id` is a disc under write (its bar says Burn, not Apply).
    pub fn is_disc(&self, id: SourceId) -> bool {
        self.discs.contains_key(&id)
    }

    /// The question before Burn for `id`.
    pub fn burn_question(&self, id: SourceId) -> Option<(String, String)> {
        let count = self.writing.get(&id)?.rebuild.as_ref()?.pending();
        let state = self.discs.get(&id)?;
        Some(burn_question(
            &self.write_label(id)?,
            count,
            state.finish_disc,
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
        let (base, shared) = (Arc::clone(&state.base), Arc::clone(&state.shared));
        let (finish_disc, verify) = (state.finish_disc, state.verify);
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
            let worker = Arc::clone(&shared);
            let done = cx
                .background_executor()
                .spawn(async move {
                    let started = std::time::Instant::now();
                    let different = (|| -> Result<Vec<String>, disc::BurnError> {
                        let drive = disc::open_drive(&target.path)?;
                        let settings = BurnSettings {
                            label: "Disk Atlas disc".into(),
                            finish_disc,
                        };
                        let job = disc::prepare(&drive, &changes, &settings, Some(base))?;
                        let burning = Arc::clone(&worker);
                        job.run(&drive, finish_disc, &worker.cancel, &move |p| {
                            burning.step(Phase::Burning, p);
                        })?;
                        if verify {
                            let verifying = Arc::clone(&worker);
                            job.verify(&drive, &worker.cancel, &move |p| {
                                verifying.step(Phase::Verifying, p);
                            })
                        } else {
                            Ok(Vec::new())
                        }
                    })()
                    .map_err(|error| (false, error.to_string()))?;
                    tracing::info!(
                        changes = count,
                        ms = started.elapsed().as_millis() as u64,
                        "disc burned"
                    );
                    // The disc is what it is now: the old list must not be burned again.
                    old.discard();
                    let reopened = reopen_read_only(&target, Content::Udf, None, &cache, false)
                        .map_err(|text| (true, text))?;
                    Ok::<_, (bool, String)>((different, reopened, target.len))
                })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                view.set_applying(false);
                let (text, failed) = match done {
                    Ok((different, fs, len)) => {
                        let base = Arc::clone(&fs);
                        let new = Arc::new(PendingFs::new(fs, RebuildFormat::Udf));
                        this.replace_view(id, new, len, cx);
                        if let Some(state) = this.discs.get_mut(&id) {
                            state.base = base;
                        }
                        cx.emit(SourcesEvent::VolumeWritten(id));
                        if different.is_empty() {
                            (
                                format!(
                                    "Burned {count} change{} to \u{201c}{label}\u{201d}.",
                                    if count == 1 { "" } else { "s" }
                                ),
                                false,
                            )
                        } else {
                            (
                                format!(
                                    "Burned to \u{201c}{label}\u{201d}, but {} file{} did not \
                                     read back the same: {}.",
                                    different.len(),
                                    if different.len() == 1 { "" } else { "s" },
                                    different.join(", ")
                                ),
                                true,
                            )
                        }
                    }
                    Err((true, text)) => (
                        format!(
                            "The disc was burned, but could not be read again: {text}. Close \
                             the disc and open it again."
                        ),
                        true,
                    ),
                    Err((false, text)) => (
                        format!(
                            "Could not burn \u{201c}{label}\u{201d}: {text}. The changes are \
                             kept; a write-once disc keeps what was written before it stopped."
                        ),
                        true,
                    ),
                };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_burn_question_says_write_once_space_is_gone_and_the_disc_stays_open_by_default() {
        let (title, detail) = burn_question("Photos", 3, false);
        assert_eq!(title, "Burn 3 changes to \u{201c}Photos\u{201d}?");
        assert!(detail.contains("used for good"));
        assert!(detail.contains("cancelled keeps what was written"));
        assert!(detail.contains("left open"));
        assert!(detail.contains("read back"));
        let (title, detail) = burn_question("Photos", 1, true);
        assert!(title.starts_with("Burn 1 change to"));
        assert!(detail.contains("closed for good"));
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
