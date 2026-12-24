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

//! What the system says about this process and the computer's memory and processors. Windows
//! and Linux; elsewhere every figure is zero and only the timer and the running work are
//! recorded.

/// One reading. A figure the system does not give is zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Figures {
    /// CPU time of this process so far, in 100 ns steps.
    pub cpu: u64,
    /// Memory only this process holds, in RAM or paged out.
    pub private: u64,
    pub working_set: u64,
    /// Bytes this process has read and written so far.
    pub read: u64,
    pub written: u64,
    /// The processors' idle and total time so far, in the system's own unit.
    pub system_idle: u64,
    pub system_total: u64,
    /// RAM that can be had now.
    pub free: u64,
    pub commit: u64,
    pub commit_limit: u64,
}

pub use os::{Clock, read, thread_cpu};

#[cfg(windows)]
#[allow(unsafe_code)]
mod os {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, GetProcessIoCounters, GetProcessTimes, GetSystemTimes,
        GetThreadTimes, IO_COUNTERS,
    };
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

    use super::Figures;

    /// Time the computer has been awake. `Instant` also counts time asleep, which would look
    /// like a freeze.
    #[derive(Debug)]
    pub struct Clock;

    impl Clock {
        pub fn start() -> Self {
            Self
        }

        #[allow(clippy::unused_self)]
        pub fn awake_ms(&self) -> u64 {
            let mut ticks = 0_u64;
            // SAFETY: the call writes one u64 through a pointer to a live local.
            unsafe { QueryUnbiasedInterruptTime(&raw mut ticks) };
            ticks / 10_000
        }
    }

    const ZERO: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };

    fn ticks(time: FILETIME) -> u64 {
        u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
    }

    pub fn read() -> Figures {
        let mut figures = Figures::default();
        // SAFETY: GetCurrentProcess returns a pseudo handle that is always valid for the
        // calling process.
        let process = unsafe { GetCurrentProcess() };

        let (mut made, mut ended, mut kernel, mut user) = (ZERO, ZERO, ZERO, ZERO);
        // SAFETY: four pointers to live FILETIMEs, which the call fills.
        let ok = unsafe {
            GetProcessTimes(
                process,
                &raw mut made,
                &raw mut ended,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if ok != 0 {
            figures.cpu = ticks(kernel).saturating_add(ticks(user));
        }

        // SAFETY: a plain C struct of integers, for which all zeros is a valid value.
        let mut memory: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        // SAFETY: the pointer is to a struct of `size` bytes; the EX struct begins with the
        // plain one and the size says which is meant.
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                process,
                (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                size,
            )
        };
        if ok != 0 {
            figures.private = memory.PrivateUsage as u64;
            figures.working_set = memory.WorkingSetSize as u64;
        }

        // SAFETY: as above, a struct of integers.
        let mut io: IO_COUNTERS = unsafe { std::mem::zeroed() };
        // SAFETY: a pointer to a live IO_COUNTERS, which the call fills.
        if unsafe { GetProcessIoCounters(process, &raw mut io) } != 0 {
            figures.read = io.ReadTransferCount;
            figures.written = io.WriteTransferCount;
        }

        let (mut idle, mut system, mut in_user) = (ZERO, ZERO, ZERO);
        // SAFETY: three pointers to live FILETIMEs, which the call fills.
        if unsafe { GetSystemTimes(&raw mut idle, &raw mut system, &raw mut in_user) } != 0 {
            figures.system_idle = ticks(idle);
            // The kernel time holds the idle time.
            figures.system_total = ticks(system).saturating_add(ticks(in_user));
        }

        // Not `GetPerformanceInfo`: it also counts every process and thread, which costs far
        // more than the rest of a sample. The "page file" figures here are the commit limit
        // and what is left of it.
        // SAFETY: as above, a struct of integers.
        let mut all: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: a pointer to a live MEMORYSTATUSEX that says its own size.
        if unsafe { GlobalMemoryStatusEx(&raw mut all) } != 0 {
            figures.free = all.ullAvailPhys;
            figures.commit = all.ullTotalPageFile.saturating_sub(all.ullAvailPageFile);
            figures.commit_limit = all.ullTotalPageFile;
        }
        figures
    }

    /// CPU time of the calling thread so far, in 100 ns steps.
    pub fn thread_cpu() -> u64 {
        let (mut made, mut ended, mut kernel, mut user) = (ZERO, ZERO, ZERO, ZERO);
        // SAFETY: the pseudo handle of the calling thread and four pointers to live FILETIMEs.
        let ok = unsafe {
            GetThreadTimes(
                GetCurrentThread(),
                &raw mut made,
                &raw mut ended,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if ok == 0 {
            return 0;
        }
        ticks(kernel).saturating_add(ticks(user))
    }
}

#[cfg(not(windows))]
mod os {
    use std::time::Instant;

    use super::Figures;

    /// Time the computer has been awake: `Instant` stops during sleep on Linux and macOS.
    #[derive(Debug)]
    pub struct Clock(Instant);

    impl Clock {
        pub fn start() -> Self {
            Self(Instant::now())
        }

        pub fn awake_ms(&self) -> u64 {
            u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
        }
    }

    #[cfg(target_os = "linux")]
    pub fn read() -> Figures {
        let text = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
        super::from_proc(
            &text("/proc/self/stat"),
            &text("/proc/self/status"),
            &text("/proc/self/io"),
            &text("/proc/stat"),
            &text("/proc/meminfo"),
        )
    }

    #[cfg(not(target_os = "linux"))]
    pub fn read() -> Figures {
        Figures::default()
    }

    /// CPU time of the calling thread so far, in 100 ns steps.
    #[cfg(target_os = "linux")]
    pub fn thread_cpu() -> u64 {
        super::process_cpu(&std::fs::read_to_string("/proc/thread-self/stat").unwrap_or_default())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn thread_cpu() -> u64 {
        0
    }
}

/// A `key: value` line's number.
#[cfg(any(test, target_os = "linux"))]
fn field(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// CPU time from a `/proc/.../stat` line, in 100 ns steps: its user and system times, the 12th
/// and 13th fields after the name in brackets, in hundredths of a second.
#[cfg(any(test, target_os = "linux"))]
fn process_cpu(stat: &str) -> u64 {
    let after_name = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    after_name
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|ticks| ticks.parse::<u64>().ok())
        .fold(0, u64::saturating_add)
        .saturating_mul(100_000)
}

/// The figures from the texts of Linux's `/proc`.
#[cfg(any(test, target_os = "linux"))]
fn from_proc(stat: &str, status: &str, io: &str, all: &str, memory: &str) -> Figures {
    let kib = |text: &str, key: &str| field(text, key).saturating_mul(1024);
    // `cpu user nice system idle iowait irq softirq steal ...`
    let cpus: Vec<u64> = all
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("cpu "))
        .map(|line| {
            line.split_whitespace()
                .take(8)
                .filter_map(|ticks| ticks.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    let at = |i: usize| cpus.get(i).copied().unwrap_or(0);
    Figures {
        cpu: process_cpu(stat),
        private: kib(status, "RssAnon").saturating_add(kib(status, "VmSwap")),
        working_set: kib(status, "VmRSS"),
        read: field(io, "read_bytes"),
        written: field(io, "write_bytes"),
        system_idle: at(3).saturating_add(at(4)),
        system_total: cpus.iter().copied().fold(0, u64::saturating_add),
        free: kib(memory, "MemAvailable"),
        commit: kib(memory, "Committed_AS"),
        commit_limit: kib(memory, "CommitLimit"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_texts_become_figures_and_broken_ones_zeros() {
        let figures = from_proc(
            "7 (a ) name) S 1 7 7 0 -1 4194304 1 0 0 0 250 50 0 0 20 0 1",
            "VmRSS:\t  2048 kB\nRssAnon:\t 1024 kB\nVmSwap:\t 1 kB\n",
            "rchar: 9\nread_bytes: 4096\nwrite_bytes: 8192\n",
            "cpu  10 0 20 60 10 0 0 0 0 0\ncpu0 1 1 1 1\n",
            "MemAvailable: 100 kB\nCommitLimit: 300 kB\nCommitted_AS: 200 kB\n",
        );
        let wanted = Figures {
            cpu: 30_000_000,
            private: 1025 * 1024,
            working_set: 2048 * 1024,
            read: 4096,
            written: 8192,
            system_idle: 70,
            system_total: 100,
            free: 100 * 1024,
            commit: 200 * 1024,
            commit_limit: 300 * 1024,
        };
        assert_eq!(figures, wanted);
        let broken = from_proc("", "x", "read_bytes: -1", "cpu", ":");
        assert_eq!(broken, Figures::default());
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_system_gives_its_figures() {
        let before = read();
        let after = read();
        assert!(before.private > 0 && before.working_set > 0);
        assert!(before.free > 0 && before.commit > 0 && before.commit_limit > 0);
        assert!(after.cpu >= before.cpu && after.system_total >= before.system_total);
    }
}
