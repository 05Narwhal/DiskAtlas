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

//! The arithmetic of the transfer window (`x9-transfers-write-polish.md` 2.2): which queued jobs
//! may start, how fast a job goes and how long it has left. Plain functions, no window.

use std::path::Path;
use std::time::Duration;

/// How much measured copying it takes before a time left is shown.
pub const ESTIMATE_AFTER: Duration = Duration::from_secs(2);

/// How long one speed measurement is. Shorter ones jump with every buffer.
const WINDOW: Duration = Duration::from_millis(500);

/// The weight of the newest measurement in the smoothed speed.
const NEW_WEIGHT: f64 = 0.25;

/// The name of the device `path` lies on, for the queue rule. Reads only the text of the path
/// (the UI thread calls it).
///
/// On Windows: the drive letter, the share, or the raw device (`\\.\PhysicalDrive2`). A folder
/// that is the mount point of another volume counts as its drive, and a raw disk is not matched
/// with the drive letters on it. Elsewhere every path is one device, so jobs run in order.
pub fn device_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if let Some(Component::Prefix(prefix)) = path.components().next() {
            let text = |part: &std::ffi::OsStr| part.to_string_lossy().to_lowercase();
            return match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    format!("{}:", char::from(letter).to_ascii_lowercase())
                }
                Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                    format!(r"\\{}\{}", text(server), text(share))
                }
                Prefix::DeviceNS(name) | Prefix::Verbatim(name) => format!(r"\\.\{}", text(name)),
            };
        }
    }
    let _ = path;
    "host".to_owned()
}

/// Which of the `waiting` jobs may start now, as positions in `waiting` (queue order). Each job
/// is the list of devices it reads or writes. Jobs that share a device run one after another, in
/// the order they were queued: a job that has to wait also holds its devices against the jobs
/// behind it, so none of them can overtake it.
pub fn startable(running: &[&[String]], waiting: &[&[String]]) -> Vec<usize> {
    let mut taken: Vec<&str> = running
        .iter()
        .flat_map(|devices| devices.iter().map(String::as_str))
        .collect();
    let mut out = Vec::new();
    for (at, devices) in waiting.iter().enumerate() {
        if !devices
            .iter()
            .any(|device| taken.contains(&device.as_str()))
        {
            out.push(at);
        }
        taken.extend(devices.iter().map(String::as_str));
    }
    out
}

/// The smoothed speed of one job.
#[derive(Debug, Clone, Default)]
pub struct Speed {
    /// Time measured while the job ran (not while it was paused).
    measured: Duration,
    window: Duration,
    window_from: u64,
    smoothed: Option<f64>,
}

impl Speed {
    /// Adds `elapsed` of running time at whose end `bytes` had been written in all. Do not call
    /// it while the job is paused.
    pub fn sample(&mut self, bytes: u64, elapsed: Duration) {
        self.measured = self.measured.saturating_add(elapsed);
        self.window = self.window.saturating_add(elapsed);
        if self.window < WINDOW {
            return;
        }
        let rate = bytes.saturating_sub(self.window_from) as f64 / self.window.as_secs_f64();
        self.smoothed = Some(match self.smoothed {
            Some(before) => before + (rate - before) * NEW_WEIGHT,
            None => rate,
        });
        self.window = Duration::ZERO;
        self.window_from = bytes;
    }

    /// Bytes a second, once something was measured.
    pub fn per_second(&self) -> Option<f64> {
        self.smoothed.filter(|&rate| rate >= 1.0)
    }

    /// How long the rest takes. `None` before [`ESTIMATE_AFTER`] of samples, without a total, or
    /// while nothing moves.
    pub fn time_left(&self, bytes: u64, total: Option<u64>) -> Option<Duration> {
        if self.measured < ESTIMATE_AFTER {
            return None;
        }
        let left = total?.saturating_sub(bytes);
        let seconds = left as f64 / self.per_second()?;
        // A day is past any estimate worth reading, and keeps the conversion in range.
        Some(Duration::from_secs_f64(seconds.min(86_400.0)))
    }
}

/// "About 2 min left".
pub fn time_left_text(left: Duration) -> String {
    let seconds = left.as_secs();
    if seconds < 5 {
        "A few seconds left".to_owned()
    } else if seconds < 60 {
        // In fives, so the line does not change at every tick.
        format!("About {} s left", seconds.div_ceil(5) * 5)
    } else if seconds < 3_600 {
        format!("About {} min left", seconds.div_ceil(60))
    } else {
        let minutes = seconds.div_ceil(60);
        format!("About {} h {} min left", minutes / 60, minutes % 60)
    }
}

/// "45 MB/s".
pub fn speed_text(per_second: f64) -> String {
    // `as` saturates: a negative or huge value cannot wrap.
    format!("{}/s", crate::format::size(per_second as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn start(running: &[&[&str]], waiting: &[&[&str]]) -> Vec<usize> {
        let running: Vec<Vec<String>> = running.iter().map(|job| devices(job)).collect();
        let waiting: Vec<Vec<String>> = waiting.iter().map(|job| devices(job)).collect();
        let running: Vec<&[String]> = running.iter().map(Vec::as_slice).collect();
        let waiting: Vec<&[String]> = waiting.iter().map(Vec::as_slice).collect();
        startable(&running, &waiting)
    }

    #[test]
    fn jobs_on_one_device_wait_and_jobs_on_others_run_together() {
        // Both read the same disk: only the first starts.
        assert_eq!(start(&[], &[&["hfs", "c:"], &["hfs", "d:"]]), [0]);
        // Nothing shared: both start.
        assert_eq!(start(&[], &[&["hfs", "c:"], &["usb", "d:"]]), [0, 1]);
        // A job that writes where a running one reads waits.
        assert_eq!(start(&[&["c:", "d:"]], &[&["e:", "c:"]]), [] as [usize; 0]);
        // The second waits for d:, so the third may not take e: ahead of it.
        assert_eq!(start(&[&["d:"]], &[&["d:", "e:"], &["e:"], &["f:"]]), [2]);
    }

    #[test]
    fn no_time_left_before_two_seconds_of_samples() {
        let mut speed = Speed::default();
        let tick = Duration::from_millis(100);
        for n in 1..20u64 {
            speed.sample(n * 1_000, tick);
            assert_eq!(speed.time_left(n * 1_000, Some(100_000)), None, "tick {n}");
        }
        speed.sample(20_000, tick);
        // 10,000 bytes a second, 80,000 left.
        assert_eq!(speed.per_second().map(f64::round), Some(10_000.0));
        let left = speed.time_left(20_000, Some(100_000)).expect("an estimate");
        assert_eq!(left.as_secs_f64().round(), 8.0);
        assert_eq!(speed.time_left(20_000, None), None);
        // More written than the total said (resource forks): nothing left, no wrap.
        assert_eq!(
            speed.time_left(200_000, Some(100_000)),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn the_speed_is_smoothed_and_a_stall_has_no_estimate() {
        let mut speed = Speed::default();
        let half = Duration::from_millis(500);
        speed.sample(5_000, half);
        speed.sample(5_000, half);
        // One still window only takes the speed down by its weight.
        assert_eq!(speed.per_second(), Some(7_500.0));
        let mut still = Speed::default();
        for _ in 0..10 {
            still.sample(0, half);
        }
        assert_eq!(still.time_left(0, Some(10)), None);
    }

    #[test]
    fn time_left_reads_in_steps() {
        let text = |seconds| time_left_text(Duration::from_secs(seconds));
        assert_eq!(text(2), "A few seconds left");
        assert_eq!(text(41), "About 45 s left");
        assert_eq!(text(61), "About 2 min left");
        assert_eq!(text(3_700), "About 1 h 2 min left");
    }

    #[cfg(windows)]
    #[test]
    fn a_device_is_the_drive_the_share_or_the_raw_disk() {
        let key = |path: &str| device_key(Path::new(path));
        assert_eq!(key(r"C:\Users\a"), "c:");
        assert_eq!(key(r"c:\other"), key(r"\\?\C:\x"));
        assert_ne!(key(r"C:\x"), key(r"D:\x"));
        assert_eq!(key(r"\\Server\Share\a"), r"\\server\share");
        assert_eq!(key(r"\\.\PhysicalDrive2"), r"\\.\physicaldrive2");
    }
}
