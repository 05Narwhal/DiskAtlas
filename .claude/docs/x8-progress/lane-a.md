# X8 lane A progress

Worktree `.worktrees/x8-a`, branch `x8-a-crash-drag`. Opus.

## Build note

The committed `Cargo.toml` points at atlas crates `0.1` by path; the local crates are now `26.0.2-a`, so it no longer builds. Julian's uncommitted `Cargo.toml` and `Cargo.lock` (published `26.0.2-a` versions) are copied into the worktree for building only. **Never stage them**: `git checkout -- Cargo.toml Cargo.lock` before each commit, copy them back after.

## Unsafe from lane B

None asked yet.

## A3 (session 6, 2026-11-26): drag image built; the unchecked drops left for A3b

- Unsafe from lane B: none asked. A3 adds `shell::win::set_drag_image` (COM helper, DIB section, copy, `InitializeFromBitmap`, `DeleteObject` on refusal), each block with `// SAFETY:`; accepted by the lane A lead.
- **Built** (spec "Changes during build", A3 lines): `drag_ghost::Look` + `drag_ghost::picture` (resvg, no new dependency), `DragPaths` carries the ghost's name and glyph, `DragOut::new(window, paths, look)` paints in `prepare`, `win::drag_out` sets the image. Tests: `the_drag_image_is_the_ghost_not_a_blank_box`, `a_hostile_name_is_escaped_and_cut_to_the_width`, `the_shell_takes_our_ghost_as_the_drag_image`, plus the A2 tests; clippy `-D warnings` and fmt clean.
- **By hand** (debug, kill timer 120 s, scratch files, settings backed up and restored; `theme = light` for the light run): 3 files over a second window, dark and light, captured mid-drag (`shots/x8/a3-drag-image-{dark,light}.png`): icon, name, badge "3", shell's "+ Copy" under it. A drop into the second window moved all 3, app alive, no `RefCell` line. Paint 4–6 ms off the UI thread, data object + image 2.0–2.5 ms on it.
- "+ Copy" over our own window: known limit, needs a GPUI patch (spec line); not asked.
- Seen in the log, **not from this session**: three `RefCell already borrowed` at `gpui-0.2.2/src/window.rs:1034/1053/1065`, 14:18:18 UTC, 0.4 s after the A2c session's `--new-window` second window opened. None in this session's five runs. If it repeats, it is an A1-type re-entrancy on opening a second window: worth one look in A3b.
- **A3b, next (Opus or Sonnet, high):** the unchecked drops, with the image on: the desktop (move and Ctrl copy), Explorer, a browser drop zone (scratch file only), Escape, the no-host-path toast (open a .zip in the app, drag a row out), and one 1,000-file drag traced (UI-thread time with the image must stay within a few ms of 18–21 ms). Then the second-window `RefCell` lines above.
- Helpers in this session's scratchpad (may be gone): `a3.ps1` (two windows, `-Escape`, `-One`, `-Probe` captures the source window first; rows start at screen y 414 with the window at 0,100 1100×800, since the storage bar), `a2probe.ps1`. A `disk-atlas` process with no readable path (pid 61648, not lane A's) was running; left alone.

## A2c (session 5, 2026-11-26): own-window drop crash fixed; drag image found blank (A3)

- Unsafe from lane B: none asked. A2c adds `platform/drop_data.rs` (COM `IDataObject` wrapper and a `GlobalAlloc` copy, module-wide `#![allow(unsafe_code)]`, every block with `// SAFETY:`); accepted by the lane A lead.
- **Crash fixed with option (b)** (Julian chose it this session; spec "Changes during build", A2c lines). Test `our_own_window_reads_the_drag_out_file_list_the_way_gpui_does` plus the A2b test pass; clippy `-D warnings` and fmt clean. By hand (debug, kill timer 120 s, scratch files, settings backed up and restored): drag from window 2 into window 1 of the same process, **alive, file moved** into the target folder.
- New deps (rule 7): `windows-core = "0.61"` and the `windows` feature `Win32_System_Memory`, both in `crates/app/Cargo.toml` (not the workspace file). MIT OR Apache-2.0, already in the lock.
- **Julian's ask (mid-session):** the dragged files must be visible outside the window and work with the OS like Explorer's (browser drop zones, desktop, other Disk Atlas windows), ideally in a custom, clean design. Capture mid-drag over window 1: **the shell's drag image is a blank white square** (`shots/x8/a2c-drag-image-blank-dark.png`). The OS side already works (a real OLE drag with CF_HDROP and shell IDs: browsers, desktop and Explorer take it); the image does not. → **A3**.
- Still not checked by hand (A3, after the image, since it changes the drag): desktop, Explorer, a browser drop zone, Ctrl copy, Escape, the no-host-path toast.
- Helpers in this session's scratchpad (may be gone): `a2probe.ps1` (now with `DragShot`, a 500×300 capture at the target before release), `twowin.ps1` (two windows, checks `WindowFromPoint` at the drop point first, `-Copy` holds Ctrl). Note: `%APPDATA%\DiskAtlas\settings` is one **file**; restore with `Copy-Item settings.bak settings`.

### A3 brief (next session)

1. **Our own drag image.** Before `SHDoDragDrop`, call `IDragSourceHelper::InitializeFromBitmap` (CLSID_DragDropHelper) on the wrapped data object with a `SHDRAGIMAGE`: a 32-bit premultiplied BGRA top-down `HBITMAP`, its size, and the pointer offset. Design: the in-app ghost (`components/drag_ghost.rs`): first item's icon and name, count badge when more than one, radius, colours and type from `theme` (dark and light follow the app's theme, no literals in the component). Draw it off the UI thread if it costs more than a few ms (render in `prepare` next to the item IDs): Direct2D + DirectWrite into a WIC bitmap is the likely route (`Win32_Graphics_Direct2D`, `Win32_Graphics_DirectWrite` features; icon pixels from `win::icon`). Read the `windows` 0.61 source for every signature. Check the drop description text ("Move to X", "Copy to X") that the shell draws under the image is kept: `DROPDESCRIPTION` is set by targets, and the image must allow it (`DSH_ALLOWDROPDESCRIPTIONTEXT` on `SetFlags`).
2. **The "+ Copy" label over our own window** (GPUI always answers COPY): look for a fix that needs no GPUI patch; if none, record it as a known limit (stop-and-ask only if Julian wants it fixed).
3. **By hand:** a mid-drag capture outside the window, dark and light, over the desktop, Explorer and a second window; then the unchecked drops above, plus one browser drop zone (any page with a file drop, scratch file only). 1,000 files: the image must not add to the 18–21 ms on the UI thread by more than a few ms (trace it).
4. Commit, rebase on `dev`, fast-forward.

## A2b (session 4, 2026-11-26): stall fixed; in-process drop crash found, open (A2c)

- Unsafe from lane B: none asked. A2b adds `unsafe impl Send for ItemIds` and the shell calls in `win::item_ids`/`data_object_for`, all with `// SAFETY:`; accepted by the lane A lead.
- **Stall fixed** (spec "Changes during build", A2b lines, with the probe numbers): `DragOut::prepare` on the background executor (paths checked + item IDs on a `com_thread` worker), `SHCreateDataObject` on the UI thread. 1,000 files by hand: 157–217 ms off the UI thread, **18–21 ms on it** (was 4.28 s); moved, source re-listed empty. Test `a_drag_of_many_files_from_two_folders_lists_them_all` (300 files in two folders → CF_HDROP lists all in order; one missing file → no IDs). Focused tests, clippy `-D warnings`, fmt clean.
- **Crash found:** dropping onto a second Disk Atlas window (same process, `--new-window`) kills the app, with the old data object too. Cause traced with cdb to GPUI's `DragEnter` dereferencing the HGLOBAL (spec, A2b crash line, options a–c). **Asked Julian** which fix (a: patch GPUI; b: our own `IDataObject` wrapper giving a movable CF_HDROP, recommended, no GPUI patch; c: no drops onto our own windows). Until fixed, a drag to a second window of the same instance crashes it.
- Incident, no harm: the first 1,000-file drag landed in **lane B's** debug window (topmost over my target at that point; it ignored the drop, GPUI answers "copy" for any drop). Checked: nothing copied into `C:\Users\Julian` (depth 2). Next time, check `WindowFromPoint` at the drop point before dragging.
- Not checked by hand (A2c): desktop, Explorer, Ctrl copy and Escape with the new data object, the no-host-path toast. Settings backed up and restored (only folder history had changed). No Disk Atlas of lane A left running.
- Helpers in this session's scratchpad (may be gone): `a2probe.ps1`, `droptarget.ps1`, `a2launch.ps1` (instance `x8a`), `twowin.ps1` (`-Debug` attaches cdb from the WinDbg package: `C:\Program Files\WindowsApps\Microsoft.WinDbg_1.2611.4001.0_x64__8wekyb3d8bbwe\amd64\cdb.exe`). Launch with `DISK_ATLAS_INSTANCE=x8a`, or the launch goes to lane B's app.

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
