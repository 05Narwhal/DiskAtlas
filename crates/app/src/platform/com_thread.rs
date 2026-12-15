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

//! Runs Windows shell and Recycle Bin calls on a short-lived thread.
//!
//! Those calls initialise a single-threaded COM apartment on whichever thread makes them, and
//! that apartment's hidden window never answers when the thread is a pool thread that does not
//! pump messages, so any other program that sends it a message hangs. A thread that exits
//! uninitialises COM and destroys the window.

/// Runs `f` on a short-lived thread on Windows and returns its value; elsewhere calls it directly.
pub fn run<T: Send, F: FnOnce() -> T + Send>(f: F) -> T {
    #[cfg(windows)]
    {
        // `f` moves into the spawned closure; keep it reachable for the fallback if spawning fails.
        let slot = std::sync::Mutex::new(Some(f));
        let take = || slot.lock().ok().and_then(|mut guard| guard.take());
        let result = std::thread::scope(|scope| {
            let spawned = std::thread::Builder::new()
                .name("com-worker".into())
                .spawn_scoped(scope, || take().map(|f| f()));
            match spawned {
                Ok(handle) => match handle.join() {
                    Ok(value) => value,
                    Err(payload) => std::panic::resume_unwind(payload),
                },
                Err(error) => {
                    tracing::warn!("could not start a COM worker thread: {error}");
                    None
                }
            }
        });
        match result {
            Some(value) => value,
            None => match take() {
                Some(f) => f(),
                None => unreachable!("the closure runs exactly once"),
            },
        }
    }
    #[cfg(not(windows))]
    f()
}

/// How long a Recycle Bin or Trash call may make no progress at all before it is called stalled.
pub const STALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(90);

/// The call did not answer: it made no progress for [`STALL_LIMIT`], or earlier calls that did
/// not answer still hold every slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stalled {
    /// This call stopped making progress and was abandoned (it may still finish by itself).
    NoAnswer,
    /// Two earlier calls are still stuck; nothing was started.
    Busy,
}

impl Stalled {
    /// What to tell the person.
    pub fn text(self) -> &'static str {
        match self {
            Self::NoAnswer => {
                "Windows has not answered for a while, so Disk Atlas stopped waiting. The \
                 operation may still finish; look in the folder before trying again."
            }
            Self::Busy => {
                "Windows is still busy with an earlier request that did not answer. Try again \
                 in a moment."
            }
        }
    }
}

impl std::fmt::Display for Stalled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

/// What a watched call reports as it goes: call [`Progress::tick`] after each unit of work (an
/// item or a chunk of items done). The watcher also counts the CPU the call's thread spends, so
/// a call that cannot tick (one shell call that works for a long time) is still seen working.
#[derive(Clone, Default)]
pub struct Progress(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl Progress {
    /// One more unit of work is done.
    pub fn tick(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(any(windows, test))]
    fn ticks(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Decides from samples whether a call has stopped making progress. A call that is waiting on a
/// dead share or a hung shell extension spends no cycles and finishes no unit; a delete that is
/// working does at least one of the two every few seconds, however long it takes in all.
#[cfg(any(windows, test))]
struct StallWatch {
    last_ticks: u64,
    last_cycles: u64,
    last_move: std::time::Instant,
    stall: std::time::Duration,
}

/// Cycles a thread must spend between two looks to count as working (about a millisecond).
#[cfg(any(windows, test))]
const WORKING_CYCLES: u64 = 3_000_000;

#[cfg(any(windows, test))]
impl StallWatch {
    fn new(now: std::time::Instant, stall: std::time::Duration) -> Self {
        Self {
            last_ticks: 0,
            last_cycles: 0,
            last_move: now,
            stall,
        }
    }

    /// Looks at the call at `now`; `true` when it has made no progress for the stall limit.
    fn stalled(&mut self, now: std::time::Instant, ticks: u64, cycles: u64) -> bool {
        if ticks != self.last_ticks || cycles.saturating_sub(self.last_cycles) >= WORKING_CYCLES {
            self.last_ticks = ticks;
            self.last_cycles = cycles;
            self.last_move = now;
            return false;
        }
        now.saturating_duration_since(self.last_move) >= self.stall
    }
}

/// [`run`] for a call that can legitimately take long but must not hang the caller for ever
/// (a delete to the Recycle Bin, a restore, emptying it).
///
/// There is no plain timeout: the call is watched for *progress* ([`Progress`] and the CPU of its
/// thread) and given up on only when it makes none for `stall`. Then the thread is abandoned (it
/// cannot be cancelled) and the caller gets [`Stalled::NoAnswer`]; after two abandoned calls that
/// have not returned, new ones get [`Stalled::Busy`] at once. Off Windows the call runs directly.
pub fn run_watched<T, F>(stall: std::time::Duration, f: F) -> Result<T, Stalled>
where
    T: Send + 'static,
    F: FnOnce(&Progress) -> T + Send + 'static,
{
    #[cfg(windows)]
    {
        watched::run(stall, f)
    }
    #[cfg(not(windows))]
    {
        let _ = stall;
        Ok(f(&Progress::default()))
    }
}

#[cfg(windows)]
mod watched {
    use std::os::windows::io::AsRawHandle;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::{Duration, Instant};

    use super::{Progress, StallWatch, Stalled};

    /// Abandoned calls that have not returned.
    static STUCK: AtomicUsize = AtomicUsize::new(0);
    const MAX_STUCK: usize = 2;
    const LOOK_EVERY: Duration = Duration::from_millis(500);

    /// CPU cycles the thread behind `handle` has used, 0 when they cannot be read.
    #[allow(unsafe_code)]
    fn cycles_of(handle: std::os::windows::io::RawHandle) -> u64 {
        let mut cycles = 0_u64;
        // SAFETY: `handle` is the live thread handle of a `JoinHandle` this function still
        // holds; `cycles` is a valid out pointer for the call.
        let ok = unsafe {
            windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime(
                handle.cast(),
                &raw mut cycles,
            )
        };
        if ok == 0 { 0 } else { cycles }
    }

    pub fn run<T, F>(stall: Duration, f: F) -> Result<T, Stalled>
    where
        T: Send + 'static,
        F: FnOnce(&Progress) -> T + Send + 'static,
    {
        if STUCK.load(Ordering::Relaxed) >= MAX_STUCK {
            return Err(Stalled::Busy);
        }
        let progress = Progress::default();
        let theirs = progress.clone();
        let abandoned = Arc::new(AtomicBool::new(false));
        let their_flag = Arc::clone(&abandoned);
        let (send, receive) = channel();
        let spawned = std::thread::Builder::new()
            .name("com-worker".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&theirs)));
                if their_flag.swap(true, Ordering::AcqRel) {
                    // The caller gave up on this call while it ran; it is not stuck any more.
                    STUCK.fetch_sub(1, Ordering::Relaxed);
                    tracing::info!("a Recycle Bin call that had stalled returned");
                }
                let _ = send.send(result);
            });
        let handle = match spawned {
            Ok(handle) => handle,
            Err(error) => {
                tracing::warn!("could not start a COM worker thread: {error}");
                return Err(Stalled::Busy);
            }
        };
        let raw = handle.as_raw_handle();
        let mut watch = StallWatch::new(Instant::now(), stall);
        loop {
            match receive.recv_timeout(LOOK_EVERY) {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(payload)) => std::panic::resume_unwind(payload),
                Err(RecvTimeoutError::Disconnected) => return Err(Stalled::NoAnswer),
                Err(RecvTimeoutError::Timeout) => {
                    if watch.stalled(Instant::now(), progress.ticks(), cycles_of(raw)) {
                        // `swap` returns false when the thread has not finished: then it is
                        // abandoned and counted; true means it finished in this instant.
                        if abandoned.swap(true, Ordering::AcqRel) {
                            return match receive.recv() {
                                Ok(Ok(value)) => Ok(value),
                                Ok(Err(payload)) => std::panic::resume_unwind(payload),
                                Err(_) => Err(Stalled::NoAnswer),
                            };
                        }
                        STUCK.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(
                            "a Recycle Bin call made no progress for {} s; abandoned",
                            stall.as_secs()
                        );
                        return Err(Stalled::NoAnswer);
                    }
                }
            }
        }
    }
}

/// Puts the current thread in the multithreaded COM apartment for the guard's life.
///
/// For a long-lived thread that does not pump messages but calls a library that would otherwise
/// make it single-threaded (cpal's WASAPI host does): such a library then sees
/// `RPC_E_CHANGED_MODE`, which it accepts, and the thread gets no apartment window that other
/// programs could block on. Create it first thing on the thread, before the library runs.
pub struct Mta {
    #[cfg(windows)]
    initialised: bool,
    /// COM state belongs to one thread: keeps the guard from being sent to another.
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Mta {
    /// Enters the multithreaded apartment; a thread already in another mode is left as it is.
    pub fn enter() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::{S_FALSE, S_OK};
            use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
            // SAFETY: plain call with no pointers; the pairing `CoUninitialize` is in `Drop`, on
            // the same thread (the guard is not `Send`), and runs only after S_OK or S_FALSE.
            #[allow(unsafe_code)]
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr != S_OK && hr != S_FALSE {
                tracing::warn!("could not enter the multithreaded COM apartment: {hr:?}");
            }
            Self {
                initialised: hr == S_OK || hr == S_FALSE,
                _not_send: std::marker::PhantomData,
            }
        }
        #[cfg(not(windows))]
        Self {
            _not_send: std::marker::PhantomData,
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
impl Drop for Mta {
    fn drop(&mut self) {
        if self.initialised {
            // SAFETY: balances the successful `CoInitializeEx` in `enter`, on the same thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Progress, StallWatch, run, run_watched};
    use std::time::{Duration, Instant};

    #[test]
    fn a_call_with_no_ticks_and_no_cycles_stalls_but_either_keeps_it_alive() {
        let t0 = Instant::now();
        let mut watch = StallWatch::new(t0, Duration::from_secs(90));
        assert!(!watch.stalled(t0 + Duration::from_secs(60), 0, 0));
        // A tick at 80 s restarts the clock.
        assert!(!watch.stalled(t0 + Duration::from_secs(80), 1, 0));
        assert!(!watch.stalled(t0 + Duration::from_secs(150), 1, 100));
        // Cycles spent at 160 s restart it again.
        assert!(!watch.stalled(t0 + Duration::from_secs(160), 1, 50_000_000));
        assert!(!watch.stalled(t0 + Duration::from_secs(240), 1, 50_000_100));
        assert!(watch.stalled(t0 + Duration::from_secs(251), 1, 50_000_100));
    }

    #[test]
    fn a_call_that_ticks_is_never_cut_off_and_one_that_idles_is() {
        // Works for 3 s in 100 ms steps against a 1 s stall limit: ticking keeps it alive.
        let done = run_watched(Duration::from_secs(1), |progress: &Progress| {
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(100));
                progress.tick();
            }
            7
        });
        assert_eq!(done, Ok(7));
        // Sleeps without ticking or computing: stalled on Windows, where it is bounded.
        let idle = run_watched(Duration::from_secs(1), |_: &Progress| {
            std::thread::sleep(Duration::from_secs(4));
            8
        });
        if cfg!(windows) {
            assert_eq!(idle, Err(super::Stalled::NoAnswer));
        } else {
            assert_eq!(idle, Ok(8));
        }
    }

    /// What cpal does on the audio thread (a single-threaded `CoInitializeEx`) must be refused
    /// once the thread is in the multithreaded apartment, so no apartment window is made.
    #[cfg(windows)]
    #[test]
    #[allow(unsafe_code)]
    fn after_mta_a_library_cannot_make_the_thread_single_threaded() {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        std::thread::spawn(|| {
            let _mta = super::Mta::enter();
            // SAFETY: plain call with no pointers; it fails, so there is nothing to balance.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            assert_eq!(hr, RPC_E_CHANGED_MODE);
        })
        .join()
        .expect("the test thread panicked");
    }

    #[test]
    fn returns_the_value_and_allows_borrows() {
        let bytes = [1u8, 2, 3];
        let slice: &[u8] = &bytes;
        assert_eq!(run(|| slice.len()), 3);
    }

    #[test]
    fn a_panic_comes_back_through_run() {
        let caught = std::panic::catch_unwind(|| run(|| -> u8 { panic!("com boom") }));
        let payload = caught.expect_err("the panic must propagate");
        let message = payload.downcast_ref::<&str>().copied().unwrap_or("");
        assert_eq!(message, "com boom");
    }

    /// Manual check with `tools/window-probe/probe.ps1`: a thread lists the Recycle Bin, recycles
    /// one temp file it wrote, and then idles like a pool thread for 60 s. Set `DA_PROBE_DIRECT=1` to call `trash`
    /// on the idle thread itself (the stuck `OleMainThreadWndClass` window appears); without it
    /// the call goes through `run` and no window of ours is left.
    #[allow(clippy::print_stderr)] // A manual check: it tells the person running it what to probe.
    #[cfg(windows)]
    #[test]
    #[ignore = "manual: run with the window probe"]
    fn idle_thread_after_trash_list() {
        let direct = std::env::var_os("DA_PROBE_DIRECT").is_some();
        eprintln!("pid {} direct {direct}", std::process::id());
        let doomed = std::env::temp_dir().join(format!("da-com-probe-{}.txt", std::process::id()));
        std::fs::write(&doomed, b"probe").expect("temp file");
        std::thread::spawn(move || {
            let work = || {
                let listed = trash::os_limited::list().map(|items| items.len());
                (listed, trash::delete(&doomed))
            };
            let done = if direct { work() } else { run(work) };
            eprintln!("listed and deleted {done:?}; idling");
            std::thread::sleep(std::time::Duration::from_secs(60));
        })
        .join()
        .expect("probe thread");
    }
}
