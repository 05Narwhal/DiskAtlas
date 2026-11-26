# X8 lane A progress

Worktree `.worktrees/x8-a`, branch `x8-a-crash-drag`. Opus.

## Build note

The committed `Cargo.toml` points at atlas crates `0.1` by path; the local crates are now `26.0.2-a`, so it no longer builds. Julian's uncommitted `Cargo.toml` and `Cargo.lock` (published `26.0.2-a` versions) are copied into the worktree for building only. **Never stage them**: `git checkout -- Cargo.toml Cargo.lock` before each commit, copy them back after.

## Unsafe from lane B

None asked yet.

## A2: drag out (session 3, 2026-11-26), working; 1,000-item stall open (A2b)

- Unsafe from lane B: none asked (B1 added none). A2 adds **no new `unsafe`** (the probe's `GetAsyncKeyState` was removed); `DragOut` reuses the existing `win::drag_out`.
- Built: `state/dnd.rs` `Departure`/`HandOver`/`outside`/`NO_HOST_DRAG` (+ test `an_item_drag_hands_over_once_when_it_leaves_the_window`); `platform/shell.rs` `DragOut` (replaces the never-called `drag_out(&Window, ..)`) and `dragging_out()`; `platform/hover_guard.rs` holds off during an OS drag; `views/explorer.rs` `leave_window`, `dragged_out`, two `on_drag_move` on the list. Cause and decisions: spec "Changes during build", A2 lines.
- By hand (debug build, kill timer 300 s, settings backed up and restored, scratch files only): the drop target was a topmost WinForms window in its own process (Explorer's window stayed behind a maximised Opera even when set topmost; Julian's windows were not touched). **Move** of 1 file: `Moved`, source re-listed. **Ctrl**: `Copied`, source kept. **Escape** before release: `Cancelled`, nothing dropped. **1,000 files**: all moved, folder re-listed empty, but 4.28 s on the UI thread building the data object (spec, A2 open). **No `RefCell` line** in any run. Screenshot after the move: `shots/x8/a2-after-move-dark.png` (no ghost or stuck row).
- **Not yet checked by hand:** drop on the desktop, on Explorer, on a second Disk Atlas window; the toast for rows with no host path (open a .zip in the app, drag a row out). Do these in A2b.
- **A2b, next:** (1) fix the 1,000-item stall (spec, A2 open line), measured before and after; (2) the unchecked drops above; (3) commit, fast-forward.
- Probe helpers for A2b, in this session's scratchpad (may be gone): `a2probe.ps1` (idle wait, `ByPid`/`ByTitle`, `Drag` with a held key or Escape), `droptarget.ps1` (the WinForms target, logs enter/leave/drop), `a2launch.ps1`. Pressing at screen (367, 393) hits the first file row when the app is placed at 0,100 1100×800.

## A1: the crash and the hang (sessions 1–2, 2026-11-26), done (hang: question open)

Done:
- Cause of the `RefCell already borrowed` lines found and fixed (spec "Changes during build", A1 lines): `SetWindowPos` inside an update in `platform/fullscreen.rs` (entering full screen) and `platform/picker_parent.rs` (`--parent`). Both now plan inside the update and move after it, from a task.
- Test `a_full_window_is_planned_short_not_resized_inside_the_look`. Focused tests, `cargo clippy -p disk-atlas --all-targets -D warnings` and fmt are clean.
- Unsafe review: two new `unsafe` blocks (`fullscreen::shorten`, `picker_parent::Move::apply`), both with `// SAFETY:` notes, accepted by the lane A lead. The handle is checked with `IsWindow` first.

### Session 2 (2026-11-26)

- **Times:** the app log is UTC; the crash run was 10:54:59–11:04:46 local (UTC+1). The question to Julian below should read "about 11:04–11:05 local".
- **Windows' logs, read-only:** nothing for the freeze (no Application Hang, no display driver reset, no crash, no restart after the 10:01:33 boot). The 10:01–10:06 local LiveKernelEvent, Explorer crash and TCP port exhaustion entries belong to that boot, before the app ran. At 11:01:18.49 local the app's iPhone listing timed out in the same millisecond as 27 Incredibuild REST failures: a machine-wide stall, not one in the app. Spec "Changes during build" has the line.
- **Unsafe from lane B:** none asked (B1 added none).
- **By hand, done:** a generated 20 s test clip (scratchpad, not Julian's files), Quick Look, F11 in and out 10 times, twice (once with no file selected, once with the clip playing), kill timer 150 s, settings backed up and restored, through `shot.ps1 -ProcId`. **0 `RefCell` lines** in either run. The full-screen capture is 1920×1079: one pixel short, so the resize now happens after the update. Screenshot: `shots/x8/a1-fullscreen-dark.png` (untracked, like the other shots).
- **A1 closed for the error lines. The hang stays open as a question for Julian, not as a code task:** nothing in the evidence ties it to Disk Atlas. Corrected question sent by notification: what froze first at about 11:04–11:05 local, and was it the whole desktop or Disk Atlas alone? If his answer points at the app, it becomes A1b, before A2.
- Seen: lane B's own debug build was running at 12:15 (from `.worktrees/x8-b`); left alone.

Session 1's list, as it stood (item 1 done above; item 2 answered above):
1. By hand: enter and leave full screen in a media preview 10 times, with a kill timer, and check the log for no `RefCell` line. Back up settings first. Screenshot one dark full-screen frame.
2. The hang: not explained by the error lines (the app kept working for 7 minutes after them). **Question for Julian** (sent by notification): what did you do just before everything froze (about 10:04–10:05; the log ends at 10:04:46), and did Disk Atlas freeze first or the whole desktop at once? Was a video playing in full screen, a context menu or a dialog open, or a drag in progress? Leads to check with evidence: the full-screen backdrop watch (`fullscreen::watch`, a `SetWindowPos` every 50 ms against our window), a hung UI thread stalling Seelen's synchronous calls, the resident hook. Never reproduce the freeze with Seelen UI running.
