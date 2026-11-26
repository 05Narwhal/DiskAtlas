# X8: fixes after X7

Julian's findings on 2026-11-26, testing the X7 dev build (`cargo run`, v26.0.1-alpha). Written by the Opus lead on 2026-11-26. Plan and lanes: `../x8-lanes.md`. X8 goes in before the v26.1.0-beta bump: X7's `bump.ps1` and release checklist (`x7-progress/lane-r.md`) wait until Julian has checked X8 too.

Items marked *R* are bugs: cause first, one line under "Changes during build" before the fix (X6 rules).

## §0 What Julian saw

1. Double-click should open items.
2. Files and folders should drag between Disk Atlas windows, and from a window to the desktop, Explorer and other apps.
3. *R* The disk section of the sidebar is "a bit broken": it does not show the right disks, or does not let him open the right partitions (screenshot below).
4. *R* Indexing shows "Indexing 0" for a long time after launch before it starts counting.
5. *R* **The crash.** The app logged three `ERROR : RefCell already borrowed` (09:56:21, 09:57:01, 09:57:23) and then stopped responding. Seelen UI, CPM (Julian's own Tauri app) and the terminal that ran it stopped responding with it. Log:

```
09:54:59 INFO disk_atlas::logging: Disk Atlas starting version="26.0.1-alpha"
09:54:59 INFO disk_atlas::platform::resident::imp: resident: running
09:56:21 ERROR : RefCell already borrowed
09:57:01 ERROR : RefCell already borrowed
09:57:23 ERROR : RefCell already borrowed
10:00:04 INFO disk_atlas::state::index_store: search index dropped to stay within its memory budget victim=SourceId(10)
```

The sidebar as Julian saw it: `Lexar SSD NM790 4TB · C:` (3.7 TB, bar) with `> 1 other partition` under it, then `Lexar SSD NM790 4TB · X:` (3.7 TB, bar) with the row `Server & Data  NTFS` under it. The C: disk has no volume row of its own, and the X: disk does.

**What the disks really are** (Get-Disk / Get-Partition, read-only, 2026-11-26). Two identical models, told apart by serial number only:

| Disk | Serial ends | Partitions (GPT) |
|---|---|---|
| 0 | `…5000_0579` | 1 EFI System 100 MiB · 2 MSR 16 MiB · 3 **C:** NTFS 3.05 TB (no label) · 4 Recovery 931 MB · about **1 TB not in any partition** Windows lists (unallocated, or a partition type Windows hides: check the GPT itself) |
| 1 | `…5000_0589` | 1 MSR 16 MiB · 2 **X:** NTFS "Server & Data" 4.10 TB |

## §1 The crash and the system-wide hang (item 5, *R*)

**Leads, not a cause yet:**

- GPUI on Windows keeps its window state in a `RefCell` and borrows it inside its window procedure. A **nested message loop entered from inside a GPUI event handler** re-enters that procedure while the borrow is held. Our modal calls are: the shell context menu, `SHOpenWithDialog`, `IFileOperation` with its progress dialog, any `MessageBox`, and `SHDoDragDrop` (`platform/shell.rs` `drag_out`, written but **never called**). A `SendMessage` into one of our own windows from inside a handler does the same. Find the line that logs this text in the pinned `gpui-*` source (`try_borrow`/`try_borrow_mut` with `.log_err()` or `?`) to see which procedure is re-entered.
- The other programs probably froze because our UI thread hung: Seelen UI calls our windows synchronously (thumbnails, the window list, its hooks), and a busy or deadlocked owner of a window stalls the caller. A mouse capture held by a modal loop that never ends does the same to input. CPM and the terminal may have hung through Seelen.
- The resident keyboard hook (`platform/resident.rs` `hook_proc`) runs on its own thread, takes no lock and does not allocate, and Windows skips a hook that passes `LowLevelHooksTimeout`. It is the last suspect, but rule it out with evidence, not by reading the code.
- The 10:00:04 index drop is the memory budget doing its job. It is unrelated unless the trace says otherwise.

**Steps.** (1) Check the app's own log file for lines the terminal did not show (`logging.rs` says where it writes), and find in GPUI's source which call logs the text. (2) List every modal or re-entrant call the app makes from a GPUI handler, and map Julian's actions around 09:56 to them; if the log cannot tell, ask Julian what he clicked (notify, record the question, go on). (3) Reproduce the `RefCell` error only, with a kill timer running (a background `Stop-Process` on the pid after 60 s). **Never reproduce the freeze itself while Seelen UI is running**, without Julian's go ahead. (4) Fix at the cause: every modal call moves out of GPUI's dispatch, onto a dedicated STA thread with its own owner window (the pattern of `platform/com_thread.rs`), or to a point the GPUI source shows runs after the borrow ends. The result comes back to the UI as a message. (5) If the hang turns out to need more than the re-entrancy fix, measure it first (UI-thread stall trace, `DISK_ATLAS_FRAME_TRACE=1`), then fix it.

**Checks:** one test for each modal call path that can be unit-tested (that it is posted off the dispatch, not called inline); every new `unsafe` has `// SAFETY:` and is reviewed by lane A's lead; by hand, the step that caused it, run 10 times without an error line.

**Stop and ask** if the only fix needs GPUI patched.

## §2 Double-click to open (item 1)

The list already opens on a second press: `views/explorer.rs` `press_row`, `click_count >= 2`. Julian still finds double-click missing, so find **where it fails** first. Candidates: the icon grid, the gallery, search results, the All-disks results, the drag start or rename-on-slow-click eating the second press, and a selection collapse on the first release.

Behaviour, the same in every view that shows items: a double-click on a folder opens it in place, and on a file it does what Enter does (default app, or Quick Look's open for a file the host cannot open). Shift and Ctrl with a double-click keep their selection meaning. Sidebar rows keep single-click navigation. The file picker keeps "double-click a file picks it".

**Checks:** a unit test on the shared helper, if one comes out of the fix; by hand, a double-click in list, icons and search results, with a dark screenshot only if something visible changed.

## §3 Drag out: across windows and to the desktop (item 2)

**What exists:** in-window drags with a ghost, folder targets and drop styles (`state/dnd.rs`, `components/drag_ghost.rs`); drops from outside arrive as `gpui::ExternalPaths` (`state/dnd.rs:160–175`); `platform/shell.rs` `drag_out` builds a shell data object and runs `SHDoDragDrop`, but nothing calls it.

**Design:**

- Inside the window nothing changes: GPUI's drag, ghost and targets stay as they are.
- **When the pointer leaves the window during an item drag**, the drag hands over to the OS drag: end the GPUI drag (clear the pressed and drag state) and start `drag_out` with the dragged paths. Another Disk Atlas window then receives the drop as `ExternalPaths` through the existing drop handler; the desktop, Explorer and other apps receive a normal shell drag.
- **`drag_out` never runs inside GPUI's dispatch** (§1): it runs on the STA thread from §1, or at the point the GPUI source shows is safe. Prove the threading with a small probe first. `DoDragDrop` polls the mouse button and takes capture on the thread that calls it, so a drag started from a thread that did not get the press must still see the button and end on release. If neither placement works without patching GPUI, **stop and ask**.
- Copy or move follows the shell: same volume moves, another volume copies, and Ctrl, Shift and Alt change it. The outcome comes back (`DragOutcome`): on `Moved`, the source folder refreshes. Undo does not cover drops outside the app; record that as a decision line.
- **Host paths only in X8.** Items on a volume the host cannot read (disk images, HFS+, APFS) have no host path. Their drag ends at the window edge with a toast saying so and pointing at Copy to…, unless the session finds an existing copy-out path that can give the shell files cheaply (then a decision line, no new design).
- Windows only. On macOS and Linux the drag stays inside the window; record it.

**Checks:** a test on the hand-over decision (pointer outside, item drag, host paths, so OS drag starts once); by hand: to the desktop (move and Ctrl copy), to Explorer, to a second Disk Atlas window, Escape during the drag, and one drag of 1,000 files. No `RefCell` line in the log after any of them.

## §4 The disk section (item 3, *R*)

**Cause first:** compare what the sidebar shows for both disks with the table in §0, row by row, and write down every mismatch. Candidates from the screenshot: disk 0 has no C: volume row while disk 1 has its X: row; "1 other partition" where disk 0 has three non-volume partitions (EFI, MSR, Recovery) and about 1 TB more; the disk headers named by drive letter, where two identical models need telling apart; partitions behind "other partitions" that cannot be opened (EFI is FAT32 and Recovery is NTFS, both readable by the engine, through the device helper where elevation is needed). Code: `state/sources.rs` (disk and volume mapping, `forget_wpd_twins`), `components/sidebar.rs` (the disk, volume and "other partitions" rows), and the `Open other partitions` setting (`state/settings.rs`).

**Target, within the existing sidebar design** (no new row kinds):

- Every physical disk appears once, with each of its partitions either as a volume row or behind "N other partitions", with the reason.
- The two disks are consistent: both show their main volume the same way.
- Every partition with a filesystem the engine reads can be opened. One it cannot read gives its reason.
- Space that belongs to no partition shows in "other partitions" as "Unallocated, 1.0 TB", not as a row that opens.
- If what "correct" means stays unclear after the comparison, ask Julian with the mismatch list in hand.

**Checks:** a unit test on the mapping with this machine's two disks as a fixture; a dark screenshot of the sidebar after the fix.

## §5 Indexing starts late (item 4, *R*)

**Cause first:** time each step from launch to the first indexed count shown: resident start, the index service or in-process indexer start, loading the saved index (`state/index_store.rs`), the folder-size walk running at the same time, any deliberate start delay, and when the status counter first updates. Use traced timings (rule 5), not guesses.

**Target:** check `performance.md` for an index-start budget. Without one: the count moves within 2 s of launch, or a saved index shows its count at once and the refresh counts on top of it. "Indexing 0" never stays for more than a second while work is going on. If the cause is a deliberate delay (for example, waiting for the window to settle), keep it under a second, or show the real state ("Loading saved index", "Waiting for X:") instead of 0.

**Checks:** the traced timing before and after, in the lane's progress file; the existing index tests.

## Changes during build

(Cause lines and decisions go here, one line each, with the unit.)
- **B1 (item 1), cause:** every item view (list, icon grid, results) routes presses to `press_row`, which sent a double-click to `Listing::activate`; `activate` returns early for any file that is not an archive ("left to Quick Look"), so a double-click on a file did nothing and only folders opened. Fix: `Explorer::open_row` (host file: open in its own app; other file or package: Quick Look through `file_list::Open`, as Enter; folder or archive: `activate`). No unit test: the path needs a GPUI window.
- A1 cause (the error lines): the app's log file (`%LOCALAPPDATA%\DiskAtlas\logs\disk-atlas.log`) puts all three at `gpui-0.2.2/src/window.rs:1073`, the `on_resize` callback's `handle.update(..).log_err()`, which uses `AsyncApp::update_window` → `try_borrow_mut`. Each comes 1–3 s after a media preview opened: entering full screen. `platform/fullscreen.rs` `shorten` called `SetWindowPos` on the GPUI window **inside `cx.update`**; the synchronous WM_SIZE re-entered GPUI's window procedure while the app was borrowed. No modal loop was involved. The same pattern was in `picker_parent::attach` (inside `main.update` in the run callback, WM_MOVE → `window.rs:1081`). Fix: both work out the move inside the update and call `SetWindowPos` after it ends, from a task (the `platform/hide.rs` pattern). `open_with` already runs on its own thread; `SHDoDragDrop` is still never called.
- A1 (the hang, still open): the log shows the app kept working after the errors (listings until 10:03:10, background index refreshes until 10:04:46, then nothing), so the error lines did not hang it themselves; their only effect was that GPUI missed the 1 px resize. The cause of the freeze is not established. Question for Julian recorded in `x8-progress/lane-a.md`.
- A1 (the hang, session 2): **the app log is in UTC**; local time is UTC+1, so the run was 10:54:59–11:04:46 local and the times in §0 are UTC. Windows' own logs (System, Application) show nothing for the freeze: no Application Hang (1002) for any program, no display driver reset, no crash, no restart after the 10:01:33 boot (the LiveKernelEvent, Explorer and port-exhaustion entries at 10:01–10:06 local belong to that boot, an hour before the app started). One lead outside the app: at 11:01:18.49 local Disk Atlas's iPhone listing timed out ("did not answer in time", again 11:01:39) in the same millisecond as 27 Incredibuild REST login failures, two unrelated programs giving up together, which points at a machine-wide or network-stack stall three minutes before the log ends, not at the app. Disk Atlas opens no TCP sockets of its own except usbmuxd (one connection per 5 s poll). Nothing in the evidence ties the freeze to Disk Atlas; it stays open until Julian answers what froze first.
- **A2 (item 2), placement:** `SHDoDragDrop` runs on the UI thread from a foreground task (`cx.spawn_in`), not on a separate STA thread. In the GPUI source, foreground tasks run from `WM_GPUI_TASK_DISPATCHED_ON_MAIN_THREAD` (`platform.rs` `run_foreground_task`) with nothing borrowed, so the drag loop's nested messages reach GPUI safely. The UI thread got the press, so the loop sees the button. Shape: the explorer list's `on_drag_move` (for `DragPaths` and `DragEntries`) sees the pointer outside `window.viewport_size()` → `dnd::Departure` decides once → `cx.stop_active_drag` + `shell::DragOut::new` in the handler → `DragOut::run` in the task → `Moved` re-lists the folder. No GPUI patch needed.
- **A2, cause of the first failure:** the drag ended as "dropped nowhere" about 80 ms after the pointer reached the target, with the button still down. `platform/hover_guard.rs` posts a `WM_MOUSEMOVE` with no buttons at (-20000, -20000) once the window is not hovered and nothing is being dragged, and ending GPUI's drag made that true. The OLE loop reads mouse messages from the thread's queue, so it took the posted move as a release far away. Fix: `shell::dragging_out()` is true from the hand-over until the drag ends (`DragOut` sets it, its `Drop` clears it), and the guard treats it as dragging.
- **A2, decisions:** undo does not cover drops outside the app (the target does the move or copy, Explorer included). Rows with no host path (disk, image, archive, phone) end at the window edge with the toast `dnd::NO_HOST_DRAG` pointing at Copy to…; no shell copy-out in X8. Off Windows the drag stays inside the window (`leave_window` returns at once).
- **A2, open (next session, A2b):** the data object for 1,000 files took **4.28 s on the UI thread** (`SHParseDisplayName` on each full path, about 4 ms each; 1 file takes 6–10 ms). That breaks rule 4. Next: measure parse vs. array vs. `BindToHandler`, then parse names relative to one parent `IShellFolder` and/or build the PIDLs on the background executor before the drag starts (PIDLs are plain `CoTaskMem` blocks, so they can cross threads).
- **B2 (item 3), cause** (elevated read-only dump of both disks, 2026-11-26): the disks are read correctly (disk 0: EFI, MSR, C: NTFS, Recovery; disk 1: MSR, X: NTFS). The sidebar mapping drops and misnames them: (1) C: has no label, so the `bare` rule (X6 Z12) leaves it out of its disk's rows, while the labelled X: keeps its row; (2) with "Show system volumes" off, EFI, MSR and Recovery are removed altogether instead of going behind "other partitions"; the one "other partition" seen is the exception that lets the browsed partition through (inferred: nothing else on disk 0 can make that row); (3) nothing computes the 1.0 TB that no partition covers; (4) an unlabelled system partition takes the reader's stand-in name ("FAT volume", "NTFS volume") over its own.
- B2 decisions: every partition has a row or sits behind "other partitions" (supersedes the `bare` rule of X6 Z12 and, for disk rows only, the hiding of X4 W8); "Show system volumes" now covers only the volumes without a letter under This computer; an unlabelled volume with a drive letter is called by the letter ("C:"); unallocated space is what the disk strip draws as unallocated (gaps of 0.1 percent of the disk or more; smaller ones are alignment), one line per disk with the total in the app's units (the spec's "1.0 TB" reads "976.6 GB"), not counted in "N other partitions" (the row reads "Unallocated space" when there is nothing else); headers stay told apart by drive letter; "Open other partitions" was read by nothing and now sets the row's default; a system partition named "Basic data partition" in the map (disk 0's EFI) is called by its kind.
- **A2b, the stall, measured (1,000 files, debug):** full-path `SHParseDisplayName` 3.1–3.3 s, `SHCreateShellItemArrayFromIDLists` on them 99–174 ms, `BindToHandler` 0.2 ms; parsing each name with its folder's `IShellFolder::ParseDisplayName` (folder bound once) 77–105 ms. Fix: `DragOut::prepare` checks the paths and makes the item IDs (relative parse + `ILCombine`) on a `com_thread` worker, from the background executor; the UI thread only runs `SHCreateDataObject` rooted at the desktop (copies the IDs; a null root gives no CF_HDROP, the empty desktop ID does) and the drag loop. By hand: item IDs 157–217 ms off the UI thread, data object **18–21 ms on it** (was 4.28 s); 1,000 files moved to another app, folder re-listed empty. New `unsafe`: `unsafe impl Send for ItemIds` (owned `CoTaskMem` blocks), accepted by the lane A lead.
- **A2b, cause of a crash (open, stop-and-ask):** a drop **into another Disk Atlas window of the same process** kills the app (access violation in `windows.storage.dll` `DragQueryFileAorW`; same with the pre-A2b data object). cdb stack: `gpui-0.2.2/src/platform/windows/window.rs` `DragEnter` → `clipboard::with_file_names(*hdrop)`, where `hdrop = idata.u.hGlobal.0 as *mut HDROP`: GPUI **dereferences the HGLOBAL as a pointer**. Cross-process, OLE marshals the medium into a movable block whose handle points at the data pointer, so the accident works (every drop from Explorer goes this way); in-process the shell's own fixed block comes back unmarshalled and its first 8 bytes are read as a pointer. Fix options: (a) patch GPUI (`with_file_names(HDROP(idata.u.hGlobal.0), ..)`), a stop-and-ask case; (b) without patching, wrap the shell data object in our own `IDataObject` whose CF_HDROP comes back as a `GMEM_MOVEABLE` block, which GPUI's deref then reads the way it reads cross-process drops; (c) refuse drags out over our own windows (loses the second-window drop). Asked Julian.
- **B3 (item 4), cause** (trace, debug build, 2026-11-26): window at +1.1 s, C: build starts at +1.17 s, its saved index (7.79M entries) is loaded at +4.75 s, and `run_job` then holds it back until the whole catch-up ends: `refresh_checked`'s `survey` compares every saved folder's time and never calls `progress`. The count read 0 for the rest of a 240 s run (the log's finished catch-ups took 93 to 180 s), nothing on C: was searchable, and X: waited in the queue behind it. Resident start (+10 ms), the absent index service and the listing hold play no part.
- B3 decisions: a local drive that will be watched takes its saved index as soon as it has loaded (searchable, storage bar filled), and the compare with the disk runs behind it as a live refresh (`Plan::CatchUp`), started once the watcher is up so nothing falls between; until it ends, search can show items deleted since the last save; the queue no longer waits for it, so two drives can catch up at once; the footer reads "loading saved index… N items" then "updating index… N items" (N is the saved count), the search field "Loading saved index…"; disks and images, and host folders that are not watched, keep the old order; no "Waiting for X:" line, as the queue now moves on after a load of a few seconds.
- B3 result (same machine, debug build): the saved count is on screen by +2.2 s ("loading saved index… 7,790,164 items"); C: (7.8M entries) is searchable at +4.1 to 4.4 s and X: (5.3M) at +7.0 s, against not at all within 240 s before. The compare then took 48 to 56 s for X: and 125 to 140 s for C: with both running, plus about 20 s each to build the dictionaries before the swap; peak working set 2.3 GB while both pairs of indexes were held (not measured before; one at a time should hold less). The caught-up index is saved after the swap, not before it. The 2 s target for the count is met by the header count; the load itself (about 3 s for C:) is not shortened.
