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

//! Calls that can hang run here, so one hung device cannot starve the rest (Y5 S1).
//!
//! An OS call into a dead SMB share, an optical drive that is spinning up, a phone that was
//! unplugged mid-listing or a shell extension that never returns cannot be cancelled. Run on a
//! worker of the shared background executor, it holds that worker for as long as it hangs, and
//! the caller waits with it: with every thumbnail slot hung the thumbnails of the whole session
//! stop. So such calls go through a [`Pool`] of their own kind ([`Class`]):
//!
//! * the call runs on its own short-lived, named thread (which also gives the Windows shell the
//!   fresh COM apartment [`super::com_thread`] gives it), never on a worker the rest of the app
//!   shares;
//! * the caller waits at most `limit` for the answer, then gets [`Outcome::TimedOut`]; the hung
//!   thread is *abandoned*, not cancelled (nothing can cancel it), and keeps its slot until it
//!   really returns;
//! * a class has a small number of slots, so a class whose slots are all abandoned answers
//!   [`Outcome::Busy`] at once instead of making every caller wait the whole limit, and never
//!   grows without bound; the other classes are untouched;
//! * a panic in the call is caught, logged and answered as [`Outcome::Panicked`], not fatal.
//!
//! [`catch`] is the same panic guard for a call that cannot hang but must not take the process
//! down: a panic that unwinds out of a task on the OS thread pool (Windows) crosses an
//! `extern "system"` callback and aborts the whole program.

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

/// What a pool's call came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    /// The call returned this.
    Done(T),
    /// The call was still running after the limit; it is abandoned and goes on without a caller.
    TimedOut,
    /// Every slot of the class is held by an abandoned call: nothing was started.
    Busy,
    /// The call panicked; the panic is logged and was not allowed to spread.
    Panicked,
}

impl<T> Outcome<T> {
    /// The value, or `None` for anything that did not return one.
    pub fn done(self) -> Option<T> {
        match self {
            Self::Done(value) => Some(value),
            _ => None,
        }
    }
}

/// The kinds of call that hang, each with a pool of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// The Windows shell: icons, thumbnails, the imaging codecs.
    Shell,
    /// Paths on a network share or an optical drive (UNC, mapped drives, NFS, a drive that
    /// spins up and may never answer without media).
    Network,
    /// Phones and cameras (WPD/MTP, the Apple service): a device unplugged mid-call leaves the
    /// call hanging (Y5 S2b).
    Device,
}

impl Class {
    /// The pool of this class.
    pub fn pool(self) -> &'static Pool {
        static SHELL: Pool = Pool::new("shell", 8);
        static NETWORK: Pool = Pool::new("network", 4);
        static DEVICE: Pool = Pool::new("device", 6);
        match self {
            Self::Shell => &SHELL,
            Self::Network => &NETWORK,
            Self::Device => &DEVICE,
        }
    }
}

/// How long a thumbnail or icon call may take before it is given up on.
pub const SHELL_LIMIT: Duration = Duration::from_secs(8);

/// How long decoding one big picture through the imaging codecs may take.
pub const DECODE_LIMIT: Duration = Duration::from_secs(30);

/// How long a call on a network path may take before the folder shows "not responding".
pub const NETWORK_LIMIT: Duration = Duration::from_secs(15);

/// How long a listing step on a phone or camera may take before the folder shows "not
/// responding".
pub const DEVICE_LIMIT: Duration = Duration::from_secs(20);

/// How long one poll of the portable devices (listing them and opening new ones) may take.
pub const DEVICE_POLL_LIMIT: Duration = Duration::from_secs(60);

std::thread_local! {
    /// Set on the calling thread when a guarded call timed out or found its pool busy.
    static GAVE_UP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Like [`take_gave_up`] without clearing the mark: for code that must not remember an answer
/// the shell never gave (a cache of "no icon") but leaves the mark for its caller.
pub fn gave_up() -> bool {
    GAVE_UP.get()
}

/// Whether a guarded call on this thread gave up (timed out or found its pool busy) since the
/// last call to this function; clears the mark. A caller that has no value to show uses it to
/// tell "try again later" from "this can never be made".
pub fn take_gave_up() -> bool {
    GAVE_UP.replace(false)
}

/// The job's state, shared between its caller and its thread.
const RUNNING: u8 = 0;
const FINISHED: u8 = 1;
const ABANDONED: u8 = 2;

/// A small bounded set of slots for calls that may hang.
pub struct Pool {
    name: &'static str,
    cap: usize,
    /// Threads running now, abandoned ones included.
    active: Mutex<usize>,
    freed: Condvar,
    /// Threads whose caller gave up and that have not returned yet.
    stuck: AtomicUsize,
}

impl Pool {
    /// A pool of `cap` slots (at least one).
    pub const fn new(name: &'static str, cap: usize) -> Self {
        Self {
            name,
            cap: if cap == 0 { 1 } else { cap },
            active: Mutex::new(0),
            freed: Condvar::new(),
            stuck: AtomicUsize::new(0),
        }
    }

    /// Calls abandoned and still hung.
    pub fn stuck(&self) -> usize {
        self.stuck.load(Ordering::Relaxed)
    }

    /// Takes a slot, waiting until `deadline` for one; `false` when none came free in time.
    fn acquire(&self, deadline: Instant) -> bool {
        let Ok(mut active) = self.active.lock() else {
            return false;
        };
        while *active >= self.cap {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            match self.freed.wait_timeout(active, left) {
                Ok((guard, _)) => active = guard,
                Err(_) => return false,
            }
        }
        *active += 1;
        true
    }

    fn release(&self) {
        if let Ok(mut active) = self.active.lock() {
            *active = active.saturating_sub(1);
        }
        self.freed.notify_one();
    }

    /// Runs `work` on a thread of its own and waits at most `limit` for it.
    ///
    /// `work` must own what it uses (`'static`): it can outlive this call.
    pub fn run<T, F>(&'static self, limit: Duration, work: F) -> Outcome<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let outcome = self.run_inner(limit, work);
        if matches!(outcome, Outcome::TimedOut | Outcome::Busy) {
            GAVE_UP.set(true);
        }
        outcome
    }

    fn run_inner<T, F>(&'static self, limit: Duration, work: F) -> Outcome<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        // Every slot held by a hung call: do not queue behind them, say so now.
        if self.stuck() >= self.cap {
            return Outcome::Busy;
        }
        let started = Instant::now();
        if !self.acquire(started + limit) {
            return if self.stuck() >= self.cap {
                Outcome::Busy
            } else {
                Outcome::TimedOut
            };
        }
        let (send, receive) = channel();
        let state = Arc::new(AtomicU8::new(RUNNING));
        let theirs = Arc::clone(&state);
        let spawned = std::thread::Builder::new()
            .name(format!("guard-{}", self.name))
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(work));
                if theirs
                    .compare_exchange(RUNNING, FINISHED, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    // The caller gave up on this call while it ran; it is not stuck any more.
                    self.stuck.fetch_sub(1, Ordering::Relaxed);
                    tracing::info!("a guarded {} call that had timed out returned", self.name);
                }
                self.release();
                // The caller may be gone; there is nobody to tell then.
                let _ = send.send(result);
            });
        if let Err(error) = spawned {
            self.release();
            tracing::warn!("could not start a guarded {} thread: {error}", self.name);
            return Outcome::Busy;
        }
        let left = limit.saturating_sub(started.elapsed());
        match receive.recv_timeout(left) {
            Ok(Ok(value)) => Outcome::Done(value),
            Ok(Err(payload)) => {
                tracing::error!(
                    "a guarded {} call panicked: {}",
                    self.name,
                    panic_text(payload.as_ref())
                );
                Outcome::Panicked
            }
            Err(RecvTimeoutError::Timeout) => {
                if state
                    .compare_exchange(RUNNING, ABANDONED, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    self.stuck.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(
                        "a guarded {} call did not return in {} ms; abandoned ({} stuck)",
                        self.name,
                        limit.as_millis(),
                        self.stuck()
                    );
                    Outcome::TimedOut
                } else {
                    // It finished in the instant between the timeout and the flag.
                    match receive.recv() {
                        Ok(Ok(value)) => Outcome::Done(value),
                        _ => Outcome::Panicked,
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => Outcome::Panicked,
        }
    }
}

/// Runs a call of `class` with `limit` to answer.
pub fn run<T, F>(class: Class, limit: Duration, work: F) -> Outcome<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    class.pool().run(limit, work)
}

/// Runs `work` and turns a panic into a logged `None`. For tasks on the shared executor.
pub fn catch<T>(what: &str, work: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(value) => Some(value),
        Err(payload) => {
            tracing::error!("{what} panicked: {}", panic_text(payload.as_ref()));
            None
        }
    }
}

/// A future that turns a panic in its `poll` into `None`.
struct Caught<F> {
    work: Pin<Box<F>>,
    what: &'static str,
}

impl<F: Future> Future for Caught<F> {
    type Output = Option<F::Output>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        match catch_unwind(AssertUnwindSafe(|| this.work.as_mut().poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(value)) => Poll::Ready(Some(value)),
            Err(payload) => {
                tracing::error!("{} panicked: {}", this.what, panic_text(payload.as_ref()));
                Poll::Ready(None)
            }
        }
    }
}

/// `spawn` for the shared background executor that cannot take the process down.
///
/// On Windows a task runs inside an `extern "system"` callback of the OS thread pool, and a panic
/// that unwinds out of it aborts the program. `spawn_caught` logs the panic and resolves to
/// `None` instead; the caller shows its failure state.
pub trait SpawnCaught {
    /// Runs `work` on the background executor; `None` when it panicked.
    fn spawn_caught<R>(
        &self,
        what: &'static str,
        work: impl Future<Output = R> + Send + 'static,
    ) -> gpui::Task<Option<R>>
    where
        R: Send + 'static;
}

impl SpawnCaught for gpui::BackgroundExecutor {
    fn spawn_caught<R>(
        &self,
        what: &'static str,
        work: impl Future<Output = R> + Send + 'static,
    ) -> gpui::Task<Option<R>>
    where
        R: Send + 'static,
    {
        self.spawn(Caught {
            work: Box::pin(work),
            what,
        })
    }
}

/// The text of a panic payload.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    const LIMIT: Duration = Duration::from_millis(150);

    #[test]
    fn a_call_returns_its_value() {
        static POOL: Pool = Pool::new("t-value", 2);
        assert_eq!(POOL.run(LIMIT, || 7), Outcome::Done(7));
        assert_eq!(POOL.stuck(), 0);
    }

    #[test]
    fn a_panic_is_caught_and_the_pool_goes_on() {
        static POOL: Pool = Pool::new("t-panic", 1);
        assert_eq!(
            POOL.run(LIMIT, || -> u8 { panic!("boom") }),
            Outcome::Panicked
        );
        assert_eq!(POOL.run(LIMIT, || 1), Outcome::Done(1));
    }

    #[test]
    fn a_hung_call_times_out_and_frees_its_slot_when_it_returns() {
        static POOL: Pool = Pool::new("t-hang", 2);
        static RELEASE: AtomicBool = AtomicBool::new(false);
        let started = Instant::now();
        let out = POOL.run(LIMIT, || {
            while !RELEASE.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        assert_eq!(out, Outcome::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(POOL.stuck(), 1);
        // The other slot still works while one is hung.
        assert_eq!(POOL.run(LIMIT, || 3), Outcome::Done(3));
        RELEASE.store(true, Ordering::Release);
        let waited = Instant::now();
        while POOL.stuck() > 0 && waited.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(POOL.stuck(), 0);
    }

    #[test]
    fn a_pool_with_every_slot_hung_answers_busy_at_once() {
        static POOL: Pool = Pool::new("t-busy", 2);
        static RELEASE: AtomicBool = AtomicBool::new(false);
        let hang = || {
            while !RELEASE.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(POOL.run(LIMIT, hang), Outcome::TimedOut);
        assert_eq!(POOL.run(LIMIT, hang), Outcome::TimedOut);
        let asked = Instant::now();
        assert_eq!(POOL.run(Duration::from_secs(30), || 1), Outcome::Busy);
        assert!(asked.elapsed() < Duration::from_millis(100));
        RELEASE.store(true, Ordering::Release);
    }

    #[test]
    fn a_timeout_marks_the_thread_so_the_caller_can_retry_later() {
        static POOL: Pool = Pool::new("t-gave-up", 2);
        take_gave_up();
        assert_eq!(POOL.run(LIMIT, || 1), Outcome::Done(1));
        assert!(!take_gave_up(), "a call that returned is not a give-up");
        let release = Arc::new(AtomicBool::new(false));
        let hold = Arc::clone(&release);
        let hang = move || {
            while !hold.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(POOL.run(LIMIT, hang), Outcome::TimedOut);
        assert!(take_gave_up());
        assert!(!take_gave_up(), "the mark is cleared when read");
        release.store(true, Ordering::Release);
    }

    #[test]
    fn healthy_calls_queue_for_a_slot_instead_of_failing() {
        static POOL: Pool = Pool::new("t-queue", 1);
        let slow = std::thread::spawn(|| {
            POOL.run(Duration::from_secs(5), || {
                std::thread::sleep(Duration::from_millis(100));
                1
            })
        });
        std::thread::sleep(Duration::from_millis(20));
        // The only slot is busy for 100 ms; this call waits for it and gets its own answer.
        assert_eq!(POOL.run(Duration::from_secs(5), || 2), Outcome::Done(2));
        assert_eq!(slow.join().expect("thread"), Outcome::Done(1));
    }

    /// Polls a future to its end on this thread.
    fn block_on<F: Future>(work: F) -> F::Output {
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut work = Box::pin(work);
        loop {
            if let Poll::Ready(value) = work.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    #[test]
    fn a_task_that_panics_resolves_to_none_and_one_that_does_not_to_its_value() {
        let fine = Caught {
            work: Box::pin(async { 4 }),
            what: "test task",
        };
        assert_eq!(block_on(fine), Some(4));
        let bad = Caught {
            work: Box::pin(async {
                if true {
                    panic!("task boom");
                }
                1u8
            }),
            what: "test task",
        };
        assert_eq!(block_on(bad), None);
    }

    #[test]
    fn catch_logs_a_panic_and_returns_none() {
        assert_eq!(catch("test", || 5), Some(5));
        assert_eq!(catch("test", || -> u8 { panic!("x") }), None);
    }

    /// The S1 measurement: a listing of a share that never answers. Needs the network stack and
    /// an unroutable address, so it is run by hand:
    /// `cargo test -p disk-atlas --bin disk-atlas hung_share -- --ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore = "waits on a dead network address"]
    #[allow(clippy::print_stderr)] // The measurement is the output.
    fn hung_share_times_out_while_other_work_goes_on() {
        let started = Instant::now();
        let out = Class::Network.pool().run(Duration::from_secs(3), || {
            let began = Instant::now();
            let listed = std::fs::read_dir(r"\\10.255.255.1\share").map(|d| d.count());
            (began.elapsed(), listed.is_ok())
        });
        let answered = started.elapsed();
        eprintln!("network call: {out:?} after {answered:?}");
        // Another class, and thumbnails' own, are untouched while the share hangs.
        let local = Instant::now();
        let shell = Class::Shell.pool().run(Duration::from_secs(1), || 1);
        eprintln!(
            "shell call during the hang: {shell:?} in {:?}",
            local.elapsed()
        );
        assert_eq!(shell, Outcome::Done(1));
        assert!(
            answered < Duration::from_secs(5),
            "the caller waited {answered:?}"
        );
    }
}
