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

//! The freeze recorder (Y6 I1). A thread of its own wakes every [`EVERY`] and keeps a short
//! ring of samples: what the app used, what it was doing and what the computer had left. When it
//! wakes far too late (the computer or the process stood still), it writes the last minutes to
//! `freeze-<time>.txt` beside the log. Nothing is written otherwise, nothing runs on the UI
//! thread, and a sample is a handful of system calls.
//!
//! The clock does not run while the computer sleeps, so waking from sleep is not a freeze.

mod figures;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use disk_atlas_lib::jobs::{self, Job, KINDS};

use figures::Figures;

/// The time between two samples.
const EVERY: Duration = Duration::from_secs(1);
/// Samples kept: ten minutes at [`EVERY`].
const KEPT: usize = 600;
/// A wake this long after the previous sample is a stall.
const LATE_MS: u64 = 4_000;
/// The least time between two writes, so a computer that stays slow is not written to all the
/// time.
const WRITE_GAP_MS: u64 = 10_000;
/// Stalls closer together than this go into one record.
const SAME_EPISODE_MS: u64 = 60_000;
/// Records kept; the oldest are deleted.
const RECORDS_KEPT: usize = 50;

/// One look at the app and the computer. The counted figures are what happened since the
/// previous sample.
#[derive(Debug, Clone, Copy)]
struct Sample {
    at: SystemTime,
    gap_ms: u64,
    ui_ms: u64,
    /// Of one core.
    cpu_percent: u64,
    /// Of all cores.
    system_percent: u64,
    now: Figures,
    read: u64,
    written: u64,
    jobs: [u32; KINDS],
}

/// What [`Recorder::step`] asks for.
#[derive(Debug, PartialEq, Eq)]
struct Due {
    /// The record's file name.
    name: String,
    /// The longest gap still to be told in the log.
    late_ms: u64,
}

/// The ring and what has been written of it.
#[derive(Debug, Default)]
struct Recorder {
    ring: VecDeque<Sample>,
    /// The previous sample's clock and figures.
    before: Option<(u64, Figures)>,
    /// The record of the stall going on, and the clock of its last late wake.
    episode: Option<(String, u64)>,
    /// The longest gap not yet written.
    owed: u64,
    written_at: Option<u64>,
}

impl Recorder {
    /// Takes one sample. `clock_ms` counts only time the computer was awake. Returns the record
    /// to write, if one is due.
    fn step(
        &mut self,
        clock_ms: u64,
        at: SystemTime,
        ui_ms: u64,
        now: Figures,
        jobs: [u32; KINDS],
    ) -> Option<Due> {
        let (gap_ms, then) = match self.before {
            Some((clock, then)) => (clock_ms.saturating_sub(clock), then),
            None => (0, now),
        };
        self.before = Some((clock_ms, now));
        // CPU time is in 100 ns steps, 10,000 of them in a millisecond.
        let cpu_percent = (now.cpu.saturating_sub(then.cpu))
            .checked_div(gap_ms.saturating_mul(100))
            .unwrap_or(0);
        let total = now.system_total.saturating_sub(then.system_total);
        let idle = now.system_idle.saturating_sub(then.system_idle);
        let system_percent = total
            .saturating_sub(idle)
            .saturating_mul(100)
            .checked_div(total)
            .unwrap_or(0);
        if self.ring.len() >= KEPT {
            self.ring.pop_front();
        }
        self.ring.push_back(Sample {
            at,
            gap_ms,
            ui_ms,
            cpu_percent,
            system_percent,
            now,
            read: now.read.saturating_sub(then.read),
            written: now.written.saturating_sub(then.written),
            jobs,
        });
        if gap_ms >= LATE_MS {
            self.owed = self.owed.max(gap_ms);
            match &mut self.episode {
                Some((_, last)) if clock_ms.saturating_sub(*last) < SAME_EPISODE_MS => {
                    *last = clock_ms;
                }
                _ => self.episode = Some((record_name(at), clock_ms)),
            }
        }
        let due = self.owed > 0
            && self
                .written_at
                .is_none_or(|then| clock_ms.saturating_sub(then) >= WRITE_GAP_MS);
        if !due {
            return None;
        }
        let name = self.episode.as_ref()?.0.clone();
        self.written_at = Some(clock_ms);
        Some(Due {
            name,
            late_ms: std::mem::take(&mut self.owed),
        })
    }

    /// The ring as the text of a record. `own_cpu` is the recorder thread's CPU time so far, in
    /// 100 ns steps, over `taken` samples.
    fn render(&self, own_cpu: u64, taken: u64) -> String {
        let mut out = String::with_capacity(160 * (self.ring.len() + 10));
        let mb = |bytes: u64| bytes / (1024 * 1024);
        // Writing to a `String` cannot fail.
        let _ = writeln!(
            out,
            "Disk Atlas {} freeze record, process {}\n\
             A row marked LATE came {} s or more after the row before it; time asleep does not count.\n\
             The recorder's own CPU time: {} ms over {taken} samples, one a second.\n\
             Times are UTC. gap_ms: since the row before. ui_ms: since the UI thread last answered.\n\
             cpu%: the app, of one core. sys%: the computer, of all cores. read_KB, write_KB: the\n\
             app's files, pipes and network in the gap. free, commit, limit: the computer's memory.\n",
            env!("CARGO_PKG_VERSION"),
            std::process::id(),
            LATE_MS / 1_000,
            own_cpu / 10_000,
        );
        let _ = writeln!(
            out,
            "{:<12} {:>7} {:>6} {:>5} {:>4} {:>10} {:>7} {:>9} {:>9} {:>7} {:>9} {:>8}  jobs",
            "time",
            "gap_ms",
            "ui_ms",
            "cpu%",
            "sys%",
            "private_MB",
            "ws_MB",
            "read_KB",
            "write_KB",
            "free_MB",
            "commit_MB",
            "limit_MB",
        );
        for sample in &self.ring {
            let _ = write!(
                out,
                "{:<12} {:>7} {:>6} {:>5} {:>4} {:>10} {:>7} {:>9} {:>9} {:>7} {:>9} {:>8}  ",
                DateTime::<Utc>::from(sample.at).format("%H:%M:%S%.3f"),
                sample.gap_ms,
                sample.ui_ms,
                sample.cpu_percent,
                sample.system_percent,
                mb(sample.now.private),
                mb(sample.now.working_set),
                sample.read / 1024,
                sample.written / 1024,
                mb(sample.now.free),
                mb(sample.now.commit),
                mb(sample.now.commit_limit),
            );
            let mut first = true;
            for (job, count) in Job::ALL.into_iter().zip(sample.jobs) {
                if count == 0 {
                    continue;
                }
                let _ = write!(out, "{}{}", if first { "" } else { ", " }, job.name());
                if count > 1 {
                    let _ = write!(out, " x{count}");
                }
                first = false;
            }
            if sample.gap_ms >= LATE_MS {
                out.push_str("  LATE");
            }
            out.push('\n');
        }
        out
    }
}

/// The time first, so names sort by it; then the process, because the picker or a second
/// instance stalls in the same second and writes to the same folder.
fn record_name(at: SystemTime) -> String {
    format!(
        "freeze-{}-{}.txt",
        DateTime::<Utc>::from(at).format("%Y%m%d-%H%M%S"),
        std::process::id()
    )
}

/// Writes a record through a temporary file, then deletes all but the newest [`RECORDS_KEPT`].
fn save(dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let target = dir.join(name);
    let temp = target.with_extension("tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, &target)?;
    let mut records: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_record(path))
        .collect();
    // The name holds the time, so the order of names is the order of records.
    records.sort_unstable();
    let extra = records.len().saturating_sub(RECORDS_KEPT);
    for old in records.into_iter().take(extra) {
        std::fs::remove_file(old).ok();
    }
    Ok(target)
}

fn is_record(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("freeze-") && name.ends_with(".txt"))
}

/// Starts the recorder's thread. Call once, at startup.
pub fn start() {
    let Some(dir) = crate::logging::log_dir() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("freeze-recorder".into())
        .spawn(move || run(&dir));
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the freeze recorder");
    }
}

fn run(dir: &Path) {
    let clock = figures::Clock::start();
    let mut recorder = Recorder::default();
    let mut taken = 0_u64;
    loop {
        let due = recorder.step(
            clock.awake_ms(),
            SystemTime::now(),
            crate::watchdog::beat_age_ms(),
            figures::read(),
            jobs::counts(),
        );
        taken = taken.saturating_add(1);
        if let Some(Due { name, late_ms }) = due {
            let text = recorder.render(figures::thread_cpu(), taken);
            match save(dir, &name, &text) {
                Ok(path) => tracing::warn!(
                    late_ms,
                    path = %path.display(),
                    "freeze recorder: the timer woke late, the last minutes are saved"
                ),
                Err(error) => {
                    tracing::warn!(%error, late_ms, "freeze recorder: the record was not saved");
                }
            }
        }
        std::thread::sleep(EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_JOBS: [u32; KINDS] = [0; KINDS];

    fn figures(cpu: u64, written: u64) -> Figures {
        Figures {
            cpu,
            written,
            private: 300 << 20,
            free: 2_000 << 20,
            ..Figures::default()
        }
    }

    fn step(recorder: &mut Recorder, clock_ms: u64) -> Option<Due> {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(clock_ms);
        recorder.step(clock_ms, at, 0, figures(0, 0), NO_JOBS)
    }

    #[test]
    fn a_stall_is_written_once_and_a_slow_spell_not_all_the_time() {
        let mut recorder = Recorder::default();
        assert_eq!(step(&mut recorder, 0), None);
        assert_eq!(step(&mut recorder, 1_000), None);
        assert_eq!(step(&mut recorder, 4_900), None, "3.9 s is not a stall");
        let first = step(&mut recorder, 13_000).expect("an 8 s gap");
        assert_eq!(first.late_ms, 8_100);
        assert_eq!(step(&mut recorder, 14_000), None);
        // A second stall 5 s after the write waits, then joins the same record.
        assert_eq!(step(&mut recorder, 18_000), None);
        assert_eq!(step(&mut recorder, 19_000), None);
        for clock in [20_000, 21_000, 22_000] {
            assert_eq!(step(&mut recorder, clock), None);
        }
        let second = step(&mut recorder, 23_000).expect("the owed write");
        assert_eq!((second.name, second.late_ms), (first.name.clone(), 4_000));
        // Long after, a stall is a new record.
        for clock in (24_000..200_000).step_by(1_000) {
            assert_eq!(step(&mut recorder, clock), None);
        }
        let third = step(&mut recorder, 210_000).expect("a new stall");
        assert_ne!(third.name, first.name);
    }

    #[test]
    fn the_ring_is_bounded_and_the_record_is_readable() {
        let mut recorder = Recorder::default();
        for second in 0..(KEPT as u64 + 50) {
            let at = SystemTime::UNIX_EPOCH + Duration::from_secs(second);
            // Half a core, 4 KiB written a second.
            let now = figures(second * 5_000_000, second * 4_096);
            let mut jobs = NO_JOBS;
            jobs[Job::IndexRefresh as usize] = 1;
            jobs[Job::Transfer as usize] = 2;
            recorder.step(second * 1_000, at, 12, now, jobs);
        }
        assert_eq!(recorder.ring.len(), KEPT);
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(700);
        recorder.step(700_000, at, 9_000, figures(0, 0), NO_JOBS);
        let text = recorder.render(1_230_000, 651);
        assert!(text.contains("123 ms over 651 samples"), "{text}");
        let row = text.lines().rev().nth(1).expect("a row");
        let words: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(&words[1..5], ["1000", "12", "50", "0"], "{row}");
        assert_eq!(&words[5..9], ["300", "0", "0", "4"], "{row}");
        assert!(row.ends_with("index-refresh, transfer x2"), "{row}");
        assert!(text.trim_end().ends_with("LATE"), "{text}");
    }

    #[test]
    fn only_the_newest_records_are_kept() {
        let dir = std::env::temp_dir().join(format!("disk-atlas-y6-i1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("disk-atlas.log"), "kept").unwrap();
        for i in 0..(RECORDS_KEPT + 3) {
            save(&dir, &format!("freeze-20261224-0000{i:02}.txt"), "record").unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), RECORDS_KEPT + 1);
        assert_eq!(names[0], "disk-atlas.log");
        assert_eq!(names[1], "freeze-20261224-000003.txt");
        std::fs::remove_dir_all(dir).ok();
    }

    /// The recorder's own cost: `cargo test -p disk-atlas --release cost_of_a_sample -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a timing, printed"]
    #[allow(clippy::print_stdout)]
    fn cost_of_a_sample() {
        const TIMES: u32 = 100_000;
        let clock = figures::Clock::start();
        let mut recorder = Recorder::default();
        let cpu = figures::thread_cpu();
        let started = std::time::Instant::now();
        for _ in 0..TIMES {
            recorder.step(
                clock.awake_ms(),
                SystemTime::now(),
                0,
                figures::read(),
                jobs::counts(),
            );
        }
        let each = started.elapsed() / TIMES;
        let cpu_each = (figures::thread_cpu() - cpu) / u64::from(TIMES) * 100;
        let start = std::time::Instant::now();
        let text = recorder.render(0, 0);
        println!(
            "a sample: {each:?} wall, {cpu_each} ns CPU; a record of {} bytes: {:?}; ring {} bytes",
            text.len(),
            start.elapsed(),
            KEPT * size_of::<Sample>(),
        );
    }
}
