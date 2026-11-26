# X9 lane A progress

Worktree `.worktrees/x9-a`, branch `x9-a-transfers`. Sonnet.

## Build note

The committed `Cargo.toml` asks for atlas crates `0.1`, the local crates are `26.0.2-a`, so it does not build. Julian's uncommitted `Cargo.toml` and `Cargo.lock` are copied into the worktree for building only. **Never stage them** (stage files by name). Build with `CARGO_TARGET_DIR=X:/Documents/Coding/Projects/Desktop-Apps/Cargo/disk-atlas/target` to reuse the compiled dependencies (a cold build in a worktree took 7 minutes).

## Unsafe asks (for lane C's lead)

- A1: `platform/drop_data.rs` `pump` (`PeekMessageW`, `TranslateMessage`, `DispatchMessageW`, `PostQuitMessage`) and `moveable_block` (the old `set_hdrop` allocation, moved). Each block has `// SAFETY:`. **Not yet accepted.** Do not fast-forward to `dev` until lane C records "accepted".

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
