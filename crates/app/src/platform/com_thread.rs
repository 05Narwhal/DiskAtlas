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

#[cfg(test)]
mod tests {
    use super::run;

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
}
