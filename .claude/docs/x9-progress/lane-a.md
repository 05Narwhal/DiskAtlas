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

## A1c-verify (session 4, 2026-11-26): still NOT verified, blocked by the input harness; A2 not started

- Ran `own-a1c.ps1` once with the PC idle (GetLastInputInfo 32 min). W1 and W2 opened and were placed, the drop point was W1, but the click on `big.zip` and the Enter never reached the app (screenshot: no selection, no archive opened), 0 files dropped, 0 `RefCell`. That is not a pass: no drag ever started.
- **Cause found, harness side:** `SetCursorPos` returns false with last error 0, and `GetCursorPos` reads (320,413) whatever is passed (tried 100,100 / 960,540 / 367,309 / 1500,500 / 10,900; from pwsh and from `powershell.exe`, DPI-aware or not; `GetClipCursor` is the whole screen; the input desktop opens; one console session). So injected mouse input is dead on this PC right now, which also explains the four failed runs in session 3. Likely another process holds or blocks input (lanes B and C were running their own terminals and runs at the same time); not found.
- **To do:** by hand (Julian: two windows, W1 on an empty folder, W2 on the folder with `big.zip`, open it, Ctrl+A, drag onto W1; expect a 1–4 s wait at the release, 3,000 files, no `RefCell` in the log) or in a session where `SetCursorPos` works (test with the 5-line `clip.ps1` idea: set a position, read it back). Until then A1c stays unverified and its unit test is the only evidence.
- Not fast-forwarded to `dev` (unsafe asks A1 and A1c not accepted).

## A2 notes for the next session (read, nothing built)

- Spec §2.2. Existing engine: `crates/app/src/state/transfers.rs` (1,836 lines). `Transfers` runs **one** `Running` job at a time (`take_next`, `start_next`, `drain_messages`, `drain`; 50 ms `DRAIN_INTERVAL`), holds **one** `notice`, one `pending` (fork question) and one `details_open`. `Job` has `cancel: Arc<AtomicBool>`, `progress: Progress {items, bytes, total_bytes}`, `Work` (Copy / Extract / Compress / CopyIn), `dest`, `origin`. `Msg` = Item / Bytes / Total / Made / Done. There is **no pause** in the engine yet: Pause/Resume needs a pause flag the copy loops check (look at `disk-atlas-lib` `CopyOptions` and the copy loop), or a gate between files.
- The failures panel to reuse for "Details" is in `components/copy_ui.rs` (417 lines). Footer line: `running_view` (used by the statusbar).
- Suggested split: (1) plain functions first, with tests: `queue rule` (jobs touching the same device run in order, different devices in parallel; device key = volume of source and of destination), time-left (after 2 s of samples, smoothed speed); (2) change `Transfers` from one running job to a `Vec<Running>` chosen by the queue rule, per-job notice/details; (3) the "Transfers" GPUI window (460 px wide rows, up to 5 then scroll, opens after a job has run 0.5 s, comes to front when a job joins, closes 2 s after the last clean end, hiding when closed with jobs running and the footer line brings it back); (4) host copies through `IFileOperation` with its own dialog off and `IFileOperationProgressSink` feeding the row (check how host-to-host copy runs today first; it may already go through `Transfers`). `sonnet-builder` may build (3) from the spec; read `window` code in `app.rs` / `picker.rs` / `portal.rs` for how a second GPUI window is opened, and GPUI's source for the pinned version first (rule 6).

## A1c-verify (session 5, 2026-11-26): PASSES

- `SetCursorPos` read back correctly this time, so ran `own-a1c.ps1` (`a1c.exe`, with `powershell.exe`; pwsh cannot compile its helper). Instrumented run: at the release the cursor (1500,500) was over W1, same pid as the app; **3,000 files** in the folder, **0 `RefCell`** lines; `file list asked for after the drop waited=18 µs`; settings restored byte for byte.
- The run before it did **not** pass: 0 files in W1, and some target asked for the list at the release (`waited=6.4 s`), which by the code means the window under the cursor was not ours then. The cursor was not recorded in that run, so what it dropped on is unknown (probably the mouse moved mid-drag). The staged copy stayed whole (3,000 files in the cache).
- A1c's `unsafe` is still **not accepted**.

## A2 (session 5, 2026-11-26): built; clicks and motion not checked

- **Engine** (`opus-engineer`, Sonnet): `state/transfer_queue.rs` (queue rule, speed, time left; lead), `state/transfers.rs` (several running jobs, pause, `rows()`, `Show`/`Joined`), `ops/host_job.rs`, `platform/copy_file.rs`. Host copy, move and duplicate were plain `std::fs` calls (not `IFileOperation`); they now go through `Transfers`.
- **Window** (`sonnet-builder`): `views/transfers_window.rs`; `copy_ui::details_body` is shared with the footer panel. Screenshot `shots/x9/a2-transfers-dark.png` (a temporary demo filled the rows; removed).
- **Tests:** `transfer` filter 35 pass, `app::` 10 pass, clippy `-D warnings` and fmt clean. Earlier in the session, before the window: `ops` 48, `explorer` 19, `dnd` 4, `copy_file` 3, `state::sources` 40, `drag_stage` 3, `statusbar` 12. No workspace run.
- **Unsafe ask (A2), for lane C:** `platform/copy_file.rs` `mod win` (`CopyFileExW` and its progress routine; `// SAFETY:` on the context deref and the call; panics caught and re-raised after the call). **Not yet accepted.** No fast-forward to `dev` until A1c and A2 are accepted.
- **Not checked (unit F, by eye and hand):** Pause/Resume/Cancel/Dismiss by click, close and reopen from the footer, motion and reduced motion, Tab order, light theme, more than 5 rows, the toast, cut clipboard, selection and refresh after a paste or drop (no tests cover that explorer wiring), the §2.1 target of no 50 ms stall during a 10,000-file copy (not traced).
- **Limits:** the window takes keyboard focus when it opens and comes forward when a job joins (an inline rename survives, typing moves); the list is not virtualized; it can grow past the screen's bottom edge; a long failure list scrolls with no scrollbar; drag-out stage, undo/redo and delete are not in the queue; the conflict answer is taken before queueing; each running or paused job holds a background thread; a stopped cross-volume move leaves its partial copy at the destination.
- **Found in older code, kept, worth fixing:** (1) **data loss:** a cross-volume move of a folder with links does not copy them, the size check ignores them, then `remove_dir_all` deletes them (`ops::move_across`); (2) copying a file into its own folder with Replace puts the source in the Recycle Bin, then fails (`settle_target`); (3) `guard_open` checks only sources, so Replace can bin a target that is an open image.

## Next

A3 (copy and paste everywhere, spec §2.3). Lane C: accept A1c and A2 `unsafe`.

A3 start: rebase on `dev` first. It has 6 commits this branch does not (B6, B7, C3a) touching `views/explorer.rs`, `state/listing.rs`, `state/settings.rs`, `theme/mod.rs`, `main.rs`; not rebased in session 5, since the fast-forward is blocked anyway. Check there whether lane C recorded A1c and A2 as accepted.

## A3 (session 6, 2026-11-27): built; by-hand checks of copy and paste pass; clicks in menus not checked

- **Rebased on `dev`** (e5596f4, C3b) with no conflict. Lane C has not recorded A1, A1c or A2 as accepted in what I read, so no fast-forward.
- **Built:** `platform/clipboard.rs` (one STA clipboard thread with a message pump; `set_files` for real paths, `set_late` for a store whose CF_HDROP is rendered when another program asks; `read_files`; sequence stamps), `state/file_clipboard.rs` (what is held, the paste plan, the late render that makes a stage folder and asks the app for a Transfers row), wiring in keys, command bar, context menus and `views/explorer.rs`. Same-window copy and cut keep working; a cut from a volume is greyed (read-only); paste into a read-only volume is greyed (until C6).
- **Fixed on the way:** copying an item into its own folder always keeps both, never sends the source to the Recycle Bin (A2's data-loss found item 2).
- **Checks (debug build, scratch `LOCALAPPDATA`/`APPDATA`, clipboard text saved and restored):**
  - Copy of rows from a zip: the clipboard holds a file list that is rendered late. Another program reading it got 3 real files (452 bytes each, as in the source) from a stage folder; log `another program asked for the files` once.
  - Copy of rows of a host folder: the clipboard holds the real paths, no stage folder (correct).
  - Files copied by another program (`SetFileDropList`) and pasted with Ctrl+V into a Disk Atlas folder: 3 files arrive, the source stays. With the cut effect (`Preferred DropEffect` = move): 3 arrive, the source folder is empty.
  - Tests: `clipboard` 4 pass; `cargo test -p disk-atlas`: 1,240 pass, 1 flaky (`state::index_watch::tests::a_catch_up_gives_an_index_only_when_the_folder_changed`: failed once, passed in the next two runs; not touched by this unit). Clippy `-D warnings` and fmt clean.
- **Found, not solved:** with Windows Clipboard History on (it is, `EnableClipboardHistory=1`) and PowerToys Mouse Without Borders running, a copy from a zip had its late render requested **within 4 s of the Ctrl+C, before my script read anything**: a stage folder appeared and the log line fired. So the late render is lazy only when no clipboard listener reads CF_HDROP; here something does (history or the MWB clipboard share; not told apart, since that needs one of them switched off). It costs a stage copy per Copy from a volume or archive, but the data is right and the old stage folders are swept by the next drag's sweep. If a big copy from an HFS+ disk should not stage on every Ctrl+C, the way out is a size limit on rendering for a listener, which cannot be told from a real paste. Julian to decide in unit F.
- **Unsafe ask (A3), for lane C:** `platform/clipboard.rs` (46 `unsafe` sites, each with `// SAFETY:`): OLE clipboard on its own STA thread (`OleInitialize`, `OleSetClipboard`, `OleGetClipboard`-free read through `OpenClipboard`/`GetClipboardData`), the `LateFiles` `IDataObject` (`#[implement]`, not agile, so COM calls land on the clipboard thread; `RefCell` borrows never held across the render or the pump), `GlobalLock` reads of foreign blocks bounded by `GlobalSize`, a message pump while a late request waits (re-entrancy guarded by `MAX_WAITING`). Review it as in the A1 and A2 asks. **Not accepted.**
- **Not checked (unit F, by eye and hand):** the context-menu and command-bar clicks for Cut, Copy, Paste, the Transfers row for a paste from a volume, undo of a paste, paste from Explorer into an opened zip or a volume (greyed by design), a 100 GB late render.

## A4 (session 7, 2026-11-27): built; clicks and real videos not checked

Lane C accepted A1, A1c, A2 and A3 `unsafe` (lane-c.md C2a to C4b). A4 adds none.

- **Item 14, cause:** JPEG and TIFF went to GPUI as encoded bytes (`ImageProvider`) and GPUI paints the stored pixels; thumbnails (`picture`) never read the tag; the embedded EXIF thumbnail is stored unturned. Only RAW previews applied orientation. **Fix:** `exif::orientation` (JPEG APP1 or TIFF IFD0, 1 for none or out of range); `ImageProvider` decodes and turns a JPEG/TIFF whose tag is above 1 (`pictures::still`); thumbnails and RAW thumbnails go through `turn`; `exif::parse` swaps width and height for 5 to 8 so Properties shows the shape as drawn. Thumbnail cache names carry a version byte (2) so old unturned thumbnails are not reused. Test `orientation_is_read_and_swaps_the_size`.
- **Item 13, cause (read from code, no real video yet):** `VideoInfo` took ffprobe's coded `width`/`height`. The player scales to that size (`scale={w}:{h}`) while ffmpeg autorotates, so a phone video (rotation side data) is squashed, and an anamorphic one (SAR not 1) was never stretched. **Fix:** `probe::display_size` (SAR and quarter turn, from `sample_aspect_ratio`, `side_data_list[].rotation` or `tags.rotate`) is now what `VideoInfo.width/height` hold; the player and poster filters end in `setsar=1`; the poster scale uses `dar`/`sar`. Checked: ffmpeg turns a 720x576 SAR 16:15 clip into 768x576 with that filter. Tests in `probe.rs`.
- **Item 15, cause (INFERRED, not traced):** the queue and settle logic hold up on reading (no lost notify, the observe is wired). What can starve it: `THUMB_JOBS` is 4 and a video poster stages a whole file (up to 128 MB) off a disk, then runs ffprobe and ffmpeg (15 s timeout each), with no cancel; a folder of videos holds all four slots while its pictures wait with a spinner. **Fix:** at most `SLOW_JOBS` (1) video posters run at once; `pump` takes the first wanted job that is allowed. **Julian to confirm** on a folder of videos and photos on the HFS+ disk; if it still stalls, trace `Thumbnails::pump`/`finish` with timings.
- Checks: `cargo test -p disk-atlas -- exif probe thumb media:: preview` 214 pass; clippy `-D warnings` and fmt clean. No screenshot yet (rotated photo, anamorphic video): needs sample files; ask Julian which videos look wrong.
- `d7342fb` (A3) had staged Julian's `Cargo.toml` and `Cargo.lock`; a follow-up commit puts `dev`'s versions back before the fast-forward.

## Next

A5 (HEIC, spec 2.5). Then unit F by the last lane.

## A5 (session 8, 2026-11-27): built and checked on Julian's phone photos; no `unsafe`

- **Cause (item 6):** HEIC was in no in-app decoder list. Thumbnails: `eligible`/`decoder_of` skipped it, so only `shell_eligible` (Windows **host** files, through a HEIF codec this PC may lack; the log shows none ever came) could make one, and a file inside a disk had no path for the shell. Quick Look: `pictures::kind_of` had no HEIF kind, and GPUI/`image` cannot decode it. Properties: `exif::is_picture` refused the container.
- **Fix:** ffmpeg 9.1 sidecar, as the spec orders (no libheif). `Ffmpeg::still` (a tile grid, as iPhones write, goes through `-filter_complex [0:g:0]`, a single image falls back to `-map 0:v:0 -vf`; the longest side is capped; rotation is applied by ffmpeg) and `ffmpeg::still_of(source, ...)`, which stages the bytes (so HFS+ files work), runs it and removes the copy. `Decoder::Heif` in thumbnails (ahead of the shell), `Kind::Heif` in Quick Look, and `preview/heif.rs` (ISO box reader: brand, main image size with `irot`, Exif block) so Properties shows size and the Exif fields. HEIC, HEIF and AVIF; only where ffmpeg is installed.
- **Checks:** 41 tests pass (`heif`: brand, size/turn/Exif of a built file, damaged and hostile boxes never panic; thumbnail eligibility); clippy `-D warnings` and fmt clean. Real files (Julian's Desktop phone photos, 3 HEIC): ~0.27 s per decode; portrait upright; Properties parse gives 3024 x 4032 and 36 Exif entries (Apple, iPhone 12 mini, ...). Screenshots (dark): `shots/x9/a5-heic-list-dark.png` (thumbnails), `a5-heic-quicklook-dark.png` (Quick Look, "3,024 x 4,032 pixels"), run from a scratch profile.
- **Not checked:** a HEIC read from the HFS+ disk (the staging path is the one used for any disk file, but not run on it); the Details tab and Properties window by eye; AVIF and a non-grid HEIC (the fallback path has no sample); light theme; a 64 MB HEIC.
- A process `disk-atlas.exe` (pid 69252, from the shared `target`) was left running by someone since last night and locked the exe, so I built in a throwaway target dir (removed).

## Next

Unit F by whichever lane finishes last (lane B and C status in their files). Lane A has no unit left.
