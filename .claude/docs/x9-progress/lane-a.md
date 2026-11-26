# X9 lane A progress

Worktree `.worktrees/x9-a`, branch `x9-a-transfers`. Sonnet.

## Build note

The committed `Cargo.toml` asks for atlas crates `0.1`, the local crates are `26.0.2-a`, so it does not build. Julian's uncommitted `Cargo.toml` and `Cargo.lock` are copied into the worktree for building only. **Never stage them** (stage files by name). Build with `CARGO_TARGET_DIR=X:/Documents/Coding/Projects/Desktop-Apps/Cargo/disk-atlas/target` to reuse the compiled dependencies (a cold build in a worktree took 7 minutes).

## Unsafe asks (for lane C's lead)

- A1: `platform/drop_data.rs` `pump` (`PeekMessageW`, `TranslateMessage`, `DispatchMessageW`, `PostQuitMessage`) and `moveable_block` (the old `set_hdrop` allocation, moved). Each block has `// SAFETY:`. **Not yet accepted.** Do not fast-forward to `dev` until lane C records "accepted".
- A1c: `platform/drop_data.rs` `cursor_over_own_window` (`GetCursorPos`, `WindowFromPoint`, `GetAncestor`, `GetWindowThreadProcessId`, `GetCurrentProcessId`), read-only queries with out-pointers to locals; `// SAFETY:` on both blocks. **Not yet accepted.**

## A1 (session 1, 2026-11-26): built, hand check not done (A1b)

- **Cause** (read from the code, no trace yet; spec "Changes during build", A1 line): `StagedSource::released` looped `Staging::wait` **inside `QueryContinueDrag`**, i.e. in the OLE drag loop on the UI thread, until the whole stage copy had ended. A big drag out of a disk, image or archive therefore froze the window for the copy's length. The other leads (watcher, `Transfers` events, shell copy, index) were not measured: they concern Copy to… and paste, not the drag.
- **Fix:** `QueryContinueDrag` at the release returns `DRAGDROP_S_DROP` at once (unless the copy already failed: then cancel with the reason). The wait moved to the target's own call: `MovableHdrop::GetData(CF_HDROP)`, after the release, waits for the stage (`Handover::paths`, 15 ms steps, **pumping this thread's messages** each step so the window keeps painting and a quit still works) and returns the real list; before the release it still returns the predicted list (GPUI reads it on enter). New `Handover` (shared state of source and data object), `staged_hdrop`, `moveable_block`; `shell::win::drag_out_staged` uses them. The notice (items left out, read errors) is now `Handover::take_notice`.
- **Tests** (`cargo test -p disk-atlas --bin disk-atlas drag`, 11 pass; clippy `-D warnings` and fmt clean): `a_staged_drop_is_not_held_at_the_release_and_the_request_waits_for_the_files` (release returns in under 50 ms with the copy running; the request for the files waits for it and gets the real list; the left-out notice arrives).
- **NOT verified, so the spec target is not claimed:** no frame trace before or after, no real target. Open risks to check by hand:
  1. **Explorer as the target, 2,000+ files from an opened .zip** (rows from an archive are staged): our window must keep painting while Explorer waits (`DISK_ATLAS_FRAME_TRACE=1`, no frame interval over 50 ms), and Explorer must not ghost.
  2. **Re-entrancy:** the nested pump runs GPUI's messages from inside a COM call that arrives during `SHDoDragDrop`. Run it 10 times and grep the log for `RefCell already borrowed` (the app log is UTC).
  3. **Our own second window as the target** (same process): GPUI reads CF_HDROP inside its `Drop` handler; with the pump that could dispatch a paint while GPUI has the app borrowed. If a `RefCell` line appears here, skip the pump when the request is not an RPC call (`CoGetCallContext`), or fall back to the old wait for in-process targets.
  4. A target that reads the list a second time after the drag ended gets the finished list at once; a notice it would cause is lost (only one is read at the end of the drag).
- Seen but not touched: nothing else.

## Next

A1b: the three checks above, the trace before (the old build is `dev` at a89b260) and after, then A2.

## A1b (session 2, 2026-11-26): checks 1 and 2 pass; check 3 FAILS (own window as target); A2 not started

Harness (scratchpad, may be gone): `a1b.ps1` (zip of 3,000 × 256 KB files = 750 MB, opened in the app, Ctrl+A = 31 rows, dragged to an Explorer window; holds the button until the log says `staged data object`, because `prepare` takes 1–10 s and the button was otherwise already up), `own.ps1` (check 3), `probe.ps1` (a2probe + `DragHold`). Measure: a poller thread sends `WM_NULL` to our window every 40 ms (`SendMessageTimeout`) and records the answer time. **The frame trace is no measure here**: GPUI draws only on change, so its `interval_ms` is just idle time (max 26 s in both builds). Debug builds, `DISK_ATLAS_INSTANCE=x9a`, settings restored (byte-identical), no Disk Atlas left running.

- **Before** (`dev` at a89b260, D1's wait at the release): the window did not answer for **3,833 ms** after the release (one sample; Explorer then took the 3,000 files, `Copied`).
- **After** (A1): worst answer **7 ms**, 0 samples over 50 ms; all 3,000 files arrived; `file list asked for after the drop waited=3.49 s` (the wait is in Explorer's call now, the pump keeps our window alive). 9 more runs: worst 5–31 ms, 0 over 50 ms, 3,000 files each time.
- **Check 2 (re-entrancy), 10 runs:** 0 `RefCell already borrowed` lines (log total stays 8, all old).
- **Check 1, Explorer:** completes and does not hang our window. Not measured: whether Explorer's own window ghosts while it waits for our `GetData` (it waited 3.5 s; Julian to look at it in unit F by eye).
- **Check 3, our own second window as the target: BROKEN BY A1.** Same process, drop into window 1: the loop ended 1.25 s after the data object, the stage was still running (`staged ok` at 3.77 s), the folder got **1,009 of 3,000 files** and stayed so, no `file list asked for after the drop` line. Cause: GPUI reads CF_HDROP on drag **enter** and keeps that list for `Drop`, so it never calls `GetData` again; before A1 the release held the drop until the stage ended, so the predicted files existed. No crash, no `RefCell`, but a silent partial copy: worse than a pause.
- **Fix to build next (A1c, small, before A2):** at the release, if the window under the cursor belongs to **this process** (`GetCursorPos`, `WindowFromPoint`, `GetAncestor(GA_ROOT)`, `GetWindowThreadProcessId` == `GetCurrentProcessId`), keep the old wait in `StagedSource::released` for that drop only (a UI-thread wait, but only for a drop onto our own window; Explorer and every other target keep the no-wait path). Adds one more `unsafe` call set, each with `// SAFETY:`, to the ask above. Better later: an in-process drop should not stage at all (a copy straight from the source through the transfer queue, A2/A3); then the wait goes away entirely. Test: a plain function `must_wait_at_release(target_is_ours, copy_running)`.
- Seen, not touched: for a 31-row selection of 3,000 zip entries the drag does not start for 1–10 s after the press (`prepare`: it plans the whole selection before `SHDoDragDrop`; debug build, C: indexing in the background). A user who lets go earlier gets no drag. Worth a look in unit F with a release build.

## A1c (session 3, 2026-11-26): built and unit-tested; the own-window run is NOT verified; A2 not started

- **Built:** `StagedSource::released` now holds the release (a plain wait on the stage, no pump) only when `must_wait_at_release(cursor_over_own_window(), copy_running)`: the window under the cursor belongs to this process and the copy still runs. Explorer and every other target keep the no-wait path. New `unsafe`: `cursor_over_own_window` (see the asks above).
- **Checks run:** test `only_a_running_copy_and_our_own_window_hold_the_release` and the A1 test `a_staged_drop_is_not_held_at_the_release_and_the_request_waits_for_the_files` pass; clippy `-D warnings` and fmt clean.
- **NOT verified:** `own.ps1` (expect 3,000 files, 0 `RefCell`) could not be run. Four attempts (Bash and PowerShell tools, sandbox on and off, idle wait 4 s and 15 s): the injected click on `big.zip` in window 2 never reached the app (screenshots show no hover or selection, 0 files dropped, 0 `RefCell`), so no drag started. A probe showed `SetCursorPos(367,309)` reading back as (320,413): the cursor is not where the harness puts it, probably because Julian was using the PC. Scripts in the scratchpad of the earlier session (`own-a1c.ps1` uses `a1c.exe`, built from this commit's code). **To do by hand or in an idle session:** two windows, W1 on an empty folder, W2 on a folder with the 3,000-file `big.zip`, open it, Ctrl+A, drag onto W1: expect the window to wait about 1 to 4 s at the release and 3,000 files in the folder, no `RefCell` in the log.
- Not fast-forwarded to `dev` (unsafe asks A1 and A1c not accepted yet).

## Next

Verify A1c by hand or with `own-a1c.ps1` when the PC is idle (record the file count and RefCell count here), then A2.
