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
    use super::run;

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
