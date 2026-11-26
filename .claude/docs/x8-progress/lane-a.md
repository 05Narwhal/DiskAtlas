# X8 lane A progress

Worktree `.worktrees/x8-a`, branch `x8-a-crash-drag`. Opus.

## Build note

The committed `Cargo.toml` points at atlas crates `0.1` by path; the local crates are now `26.0.2-a`, so it no longer builds. Julian's uncommitted `Cargo.toml` and `Cargo.lock` (published `26.0.2-a` versions) are copied into the worktree for building only. **Never stage them**: `git checkout -- Cargo.toml Cargo.lock` before each commit, copy them back after.

## Unsafe from lane B

None asked yet.

## A1: the crash and the hang (session 1, 2026-11-26), in progress

Done:
- Cause of the `RefCell already borrowed` lines found and fixed (spec "Changes during build", A1 lines): `SetWindowPos` inside an update in `platform/fullscreen.rs` (entering full screen) and `platform/picker_parent.rs` (`--parent`). Both now plan inside the update and move after it, from a task.
- Test `a_full_window_is_planned_short_not_resized_inside_the_look`. Focused tests, `cargo clippy -p disk-atlas --all-targets -D warnings` and fmt are clean.
- Unsafe review: two new `unsafe` blocks (`fullscreen::shorten`, `picker_parent::Move::apply`), both with `// SAFETY:` notes, accepted by the lane A lead. The handle is checked with `IsWindow` first.

Still to do in A1 (next session):
1. By hand: enter and leave full screen in a media preview 10 times, with a kill timer, and check the log for no `RefCell` line. Back up settings first. Screenshot one dark full-screen frame.
2. The hang: not explained by the error lines (the app kept working for 7 minutes after them). **Question for Julian** (sent by notification): what did you do just before everything froze (about 10:04–10:05; the log ends at 10:04:46), and did Disk Atlas freeze first or the whole desktop at once? Was a video playing in full screen, a context menu or a dialog open, or a drag in progress? Leads to check with evidence: the full-screen backdrop watch (`fullscreen::watch`, a `SetWindowPos` every 50 ms against our window), a hung UI thread stalling Seelen's synchronous calls, the resident hook. Never reproduce the freeze with Seelen UI running.
