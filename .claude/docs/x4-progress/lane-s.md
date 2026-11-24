# X4 lane S progress

Branch `x4-s-system`, worktree `.worktrees/x4-s`, created from `dev` at 593ebdd on 2026-11-21.

## Asks from other lanes (unsafe reviews)

None yet.

## S1 design (Opus, 2026-11-21)

### GPUI finding (rule 6)

`gpui-0.2.2/src/platform/windows/platform.rs`: `close_one_window` removes the HWND from `raw_window_handles` and, when the list is empty, `handle_gpui_events` calls `PostQuitMessage(0)`. So on Windows GPUI **ends the run loop when the last window closes**, whatever our `on_window_closed` does. Starting with zero windows is fine (the loop runs on the platform's own message window; nothing quits until a close empties the list). `WindowOptions { show: false, kind: WindowKind::PopUp, focus: false }` creates a never-shown `WS_EX_TOOLWINDOW` window (no taskbar, no Alt+Tab) that still sits in `raw_window_handles`. The vsync thread `RedrawWindow`s every window, but a hidden window gets no `WM_PAINT`, so it never draws after its first frame.

**Decision (no GPUI patch):** the resident process opens one hidden **keeper window** (1×1, `show: false`, `PopUp`, `focus: false`, an empty root view) as soon as it is resident, before any close can happen, and keeps it for the process's life. It is never registered as a main or auxiliary window. This is the only way to stay alive in 0.2.2 without patching; it is invisible to the user, so W2's "opens no window" holds as observed behaviour. Linux keeps today's behaviour (quit on last close; not resident); macOS keeps its own (already stays running).

### Lifecycle

- `disk-atlas --background`: claim the single instance with a new no-op request (wire `~`, `Request::Wake`; the primary ignores it). Forwarded → exit 0 at once. Primary → run GPUI with **no main window**, keeper window opened, resident hook thread started.
- `disk-atlas --agent …` (X2/X3 Run value or a hand-made shortcut): treated exactly as `--background`.
- Plain launch / path / `--new-window`: as today; a Primary opens one window and is resident from then on (if the setting is on).
- `Request::Show` and `Request::Open` with **no main window** open one (Open on that path). `Request::NewWindow` as today.
- Requests reach GPUI **at once**: replace the 250 ms `REQUEST_POLL` loop with an async channel awaited by a foreground task (the hook thread and the pipe threads send into it). No new dependency if `futures`/`smol` is already reachable through gpui; otherwise add `async-channel`.
- Closing the last main window: resident → close every auxiliary window (as now) and keep running; not resident (setting off, or Linux) → quit as now. The picker (`--pick`) is never resident.
- `Shared` (sources, index store, transfers in `app.rs`) is created at app start, not by the first workspace, so the background process holds the indexes across windows. Proactive indexing at start is S2.
- Quit: `cx.quit()` from Settings (below), from the installer (below), or the system's end of session.

### The resident hook (folds in the shortcut agent)

New module `platform/resident.rs` (Windows; stubs elsewhere), replacing `global_shortcut::run_agent`'s process. One dedicated thread with a message-only window, class **`DiskAtlasResident`**:
- Chords: Win+E (when the Win+E setting is on) and the global shortcut (when set). Win chords go through one `WH_KEYBOARD_LL` hook, installed only while at least one Win chord is active; other chords through `RegisterHotKey` on the thread's window. Chords are stored in atomics (packed u32: vk + modifier bits, 0 = off), so the hook callback takes **no lock**, allocates nothing, only matches, swallows, sends the dummy key and `PostMessageW`s the window (W3). The window procedure then sends the request into the GPUI channel (never blocking: unbounded or `try_send`).
- Win+E → `Request::NewWindow { path: None }` (like Explorer: a new window each press). Global shortcut → `Request::Show` (bring forward, or open one if none).
- Changing chords: the GPUI side stores the new atomics and posts `WM_APP+n` to the window; the thread installs or removes the hook and (un)registers the hotkey there.
- Quit message: the window accepts `WM_APP+q` (`RESIDENT_QUIT`) and sends `Request::Quit` into the channel (GPUI calls `cx.quit()`). The installer uses it.
- At start: `global_shortcut::stop_agent()` closes an X3 agent (class `DiskAtlasAgent`) so the old process does not double-handle the chord.
- No `SendMessage` to other windows, no broadcast.

### Win+E (W4) and migration

- `Toggle::WinE` stops writing the registry. "Win+E opens Disk Atlas" becomes a setting (`integration.win_e`, default off) that only arms the hook chord. The `{52205fd8-…}\shell\opennewwindow` redirect is never written again.
- One-time migration at resident start (background thread): if the WinE record file exists or the redirect value is ours, run the existing `os::disable(Toggle::WinE)` (restores exactly from the record), and set `integration.win_e = true` to keep the user's choice. Idempotent.
- Old Run value `DiskAtlasAgent` (`--agent --chord …`): remove it through `set_agent(None)` (its record restores what was there), and, if "Start with Windows" is on, write the new value. The chord itself already lives in the settings file (`GLOBAL_SHORTCUT`); the resident hook arms it from there.
- Settings' global shortcut row no longer spawns or stops an agent or writes a Run value: it sets the setting and updates the resident's chords.

### Start with Windows (W2)

- Run value: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, name **`DiskAtlas`**, data `"<exe>" --background`. "Ours" = a REG_SZ whose text contains ` --background` (the installer's exe path and a dev build's differ). No undo record: the value name is ours.
- Settings › General: toggle "Start with Windows and keep running in the background" (setting `general.resident`, default on). On: write the Run value, resident. Off: delete the Run value if ours, and the last window's close quits. Help text says Win+E and the global shortcut work only while Disk Atlas runs.
- Settings › General: a "Quit Disk Atlas" button. Confirmation (same pattern as `confirm_reset_all`): "Quit Disk Atlas? Indexing stops, and Win+E and the global shortcut do nothing until you start Disk Atlas again." Confirm → `cx.quit()`.

### Installer (`crates/installer`)

- Install: write the `DiskAtlas` Run value for the installing user (the installed exe, `--background`); remove the legacy `DiskAtlasAgent` value if it holds `--agent`. Uninstall: remove both if ours.
- Before overwriting or deleting the exe: post `RESIDENT_QUIT` to the `DiskAtlasResident` window (and `WM_CLOSE` to an X3 `DiskAtlasAgent` window), then wait up to 5 s for the windows to go, then proceed (the existing "still running" error stays as the fallback).
- After install (when the box to launch is ticked or always for the resident): start `"<exe>" --background` so Win+E works without signing out. Do not open a window unless the installer already does.

## S1 status

- [x] Design (above)
- [x] Build, app side (opus-engineer, 40de047): `lifecycle.rs` (keeper, settings sync, migration), `platform/resident.rs` (hotkey thread, `WINDOW_CLASS = "DiskAtlasResident"`, `RESIDENT_QUIT = 0x8003`), `Request::Wake`/`Quit`, async channel (new dep `async-channel 2.5`, already in the lock via gpui), Settings Quit + resident toggle, agent process retired. Smoke-tested: `--background` stays alive windowless; a second launch opens a window in it; closing it leaves the process.
- [x] Lead fix: the startup sync no longer writes the Run value (only the Settings toggle does), so a dev build never replaces the installer's entry.
- [x] Build, installer side (lead, inline, adad4c1): `win::running::quit_and_wait` posts `RESIDENT_QUIT` / `WM_CLOSE` to `DiskAtlasResident` / `DiskAtlasAgent`, waits up to 5 s on the processes; `set_run_value` / `clear_run_values` (HKCU, only values that are ours); install writes the value unless the app's settings say `general.resident = false`; the UI and `--silent` start `--background` after an install unless elevated. Over-the-shoulder admin credentials put the value in the admin's HKCU (accepted).
- [x] Opus review of `unsafe`: all of `resident.rs` and `global_shortcut.rs` 189/197 **accepted**, one fix: `SetWindowsHookExW` now gets `GetModuleHandleW(null)` (null is only documented for thread hooks). Installer `win::running` (new) reviewed by the lead. Noted: any same-session process can post `RESIDENT_QUIT` (quits our own app only; accepted).
- [x] Exercised (scratch APPDATA): `--background` alive with 0 visible windows; injected Ctrl+Alt+Shift+F9 (RegisterHotKey path) opened a window and it was foreground. The `WH_KEYBOARD_LL` path (Win+E, Win chords) skips injected keys, so only a real keyboard can test it: **hand-check for Julian**.
- Builder deviations (accepted for now; check at review): Win+E is a General setting row (the integration toggle is gone); `--background` with `general.resident` off quits at once; the hotkey thread runs in every primary non-picker process; a `RegisterHotKey` failure shows under the shortcut row after ~300 ms. A Win+E redirect pointing at a differently named exe is not migrated.
- [x] Probe: 11 windows incl. `DiskAtlasResident` and the keeper, all answered in 0 ms, 0 HUNG, 20 s watch clean. CPM and Seelen next to it for an hour while indexing: hand-check (needs S2's indexing anyway).
- [x] Installer quit for real: ignored test `a_running_disk_atlas_quits_on_request` ended a running `--background` in 0.29 s.
- [x] Debug-only `DISK_ATLAS_INSTANCE=<tag>` suffixes the single-instance pipe name: lane P's running app took my launch otherwise.
- [x] Checkpoint ◆ done (2026-11-22): fmt, clippy, workspace tests ✓; dark and light shots of Settings › General ✓ (`shots/s1-general-light.png`; the Quit button is below the fold, not captured, the shot tool cannot scroll); rebased on `dev` (already up to date) and `dev` fast-forwarded to 110c02c. S1 complete.

## S2 status (session 1, 2026-11-22)

The first session's opus-engineer stopped on the usage limit with its work uncommitted and unreported; this session reviewed it, fixed two clippy lints and a misplaced doc comment, measured and committed. Numbers: `performance.md` "Resident index (X4 S2)". Decisions: design file "Changes during build", S2 line.

- [x] Measure: `X:\` load, catch-up warm and cold, `refresh_dirty`; in the app, new window after the last closed (106 ms, no index build), second window (100 ms), memory (675 MB private while C: scans).
- [x] Catch-up instead of rebuild: `search::refresh_checked` (parallel survey on `fs::native::scan_workers()` = cores − 1, background mode; unchanged → saved index kept, not re-saved, saved dictionaries reused). `X:\` catch-up 17.3 s → 4.5 s warm.
- [x] Bounded pool: host scans and the survey use `scan_workers()` (was `clamp(2, 16)` of all cores).
- [x] Incremental saves: already debounced (`index_watch::save_due`); added a save of changed live indexes on quit (`IndexStore::save_dirty_on_quit`).
- [x] Per-volume progress for W17: `IndexStore::progress(source) -> Option<f32>` (0.0–0.99, never goes back; total from the last saved file's header, `persist::saved_entries`; `None` for a never-indexed volume).
- [x] Trace: `state/index_trace.rs`, `DISK_ATLAS_TRACE_INDEX=1` prints build reasons, cache loads, catch-up times and request→first-frame times to stderr.
- [x] `unsafe` reviewed and **accepted**: `search/refresh.rs::windows_modified` (`GetFileAttributesExW`, NUL-terminated wide string living for the call, struct matches the info level, paths of 240+ bytes go to `std`). It does not follow reparse points, which matches how `gather` stores a folder's time; a mismatch could only cause an extra listing.

### Left for S2b (next session, same unit)

1. **Host folder sizes per process, not per window.** `Sizes` is created per window (`app.rs` ~173) and each window makes its own `HostSizes` tree and quiet walk of the drive (`sizes.rs` ~948). Move the trees (and their watchers) to process state next to `IndexStore`, kept while resident. Concurrency and lifecycle: opus-engineer with a budgeted brief, lead reviews.
2. **First window of a `--background` process: 1.48 s release** (688 ms debug) while C: cold-scans; later windows ~100 ms. Find the cause (GPU device or font init on the first real window? contention with the scan?) and fix, or open the renderer in the keeper window.
3. **C: cold build did not finish in about 4 minutes** in the app (scratch profile, release). Measure it with `host_bench_drive` on `C:\` with and without the service, and compare with `X:\`'s 52 s for 6M.
4. `refresh_dirty` still rebuilds the whole index (2 s CPU at 5.4M): out of scope unless the numbers above make it the bottleneck.
5. Then the ◆ checkpoint: fmt, clippy, workspace tests, shots, rebase, ff `dev`.

Testing note: never start the app with `Start-Process -WindowStyle Hidden`. The process then gets SW_HIDE and its windows never show. Start `--background` normally; it opens no visible window by itself.

## S2 status (session 2, S2b, 2026-11-22)

Start-of-session `unsafe` review: no asks from L, P or F (L2 and L3 have no `unsafe`; P2 fullscreen needed none; F2 has none).

- [x] **1. Host folder sizes per process** (opus-engineer, 91225bc; lead reviewed). `HostTrees` entity in `Shared` (app.rs) owns the trees, watchers, batch thread and saves; each window's `Sizes` registers a `Signal` with the trees' `Fanout` (weak refs, pruned on push; lock order fanout → signal, never reversed) and subscribes to `HostTreesEvent::{Ready, Gone, Measured}`; a window opened later gets every existing tree at construction, no new walk. Listed folders are per window (`HashMap<EntityId, PathBuf>`); `latest` is per (tree, window) and `refocus` keeps the other windows' folders, so one window never cancels another's work. `cx.on_release` drops a window's entries. 35 sizes tests pass (2 new), clippy clean. Known and accepted: a watcher hit makes every window on that source `reload_in_place` (wasteful, harmless); on Linux `watcher.focus` follows the last `measure` only. Two windows end to end not exercised by a test: **check at the checkpoint** (open two windows on C:, sizes show in both, one walk in the trace).
- [x] **2. First window of `--background`**: re-measured after item 1 (release, scratch profile, C: cold scan running): 200, 935, 176, 123, 170 ms; S2a's 1,476 ms is gone. Trace points added in `main.rs::open_main_window` (only with `DISK_ATLAS_TRACE_INDEX`). The remaining ~60 to 80 ms over later windows is the first platform window plus the first paint (font and glyph work); the 935 ms sample had a 700 ms stall between the request and `open_window` that three reruns did not show again. Median misses 150 ms by about 1.2x (not a 2x stop-and-ask). Optional next step: warm the text system at resident start (shape the UI font's common sizes once).
- [x] (done in S2c, below) **3. C: cold build**: not run this session (token limit). Run `DA_BENCH_DRIVE='C:\'` `host_bench_drive` (release) and compare with `X:\`'s 52 s for 6M. "With the service" needs the elevated USN rows (Julian).
- [ ] **4.** `refresh_dirty` rebuild: out of scope unless 3 shows it is the bottleneck.
- [ ] **5. ◆ Checkpoint**: fmt, clippy, workspace tests, dark and light shots (two windows with folder sizes), rebase on `dev`, ff `dev`.

### Left for S2c (next session, same unit)

Items 3 and 5 above, and the two-window check from item 1. Then S2 is complete; next unit S3.

## S2 status (session 3, S2c, 2026-11-22)

Start-of-session `unsafe` review: no asks from L (L3 done), P (P3 done) or F (F3 done); all three report no `unsafe`.

- [x] **3. C: cold build** (numbers in `performance.md`, "C: without the service"): 349 s for 7.53M entries (46 s per million, `X:\` 8.8), catch-up 91 to 111 s, refresh with nothing changed 118 s, `refresh_dirty` 2.9 to 3.7 s. **Cause found:** about 1,000 s kernel CPU against 50 s user; per entry C: costs 4 to 5x X: at every thread count (`C:\Windows` 60 µs per entry on one thread vs `X:\Documents` 13 µs; 23 threads 4 to 5 s vs 1 thread 25 to 30 s), so it is the system volume's filter stack, not our pool or code. No host-walk budget exists, so not a stop-and-ask. The fix is the USN service (X3 S4), not the walk. **Needs Julian, elevated:** the USN rows for C:, then the app's C: build with the service on. Added `DISK_ATLAS_SCAN_WORKERS=<n>` (lib `scan_workers`, 1 to 64) as a measurement aid.
- [x] **4.** `refresh_dirty`: 3 s at 7.5M is not the bottleneck next to the 100 s catch-up on C:; left as is (`refresh_every` already spaces it 75 s apart at 7.5M).
- [x] **Two-window check:** debug, scratch profile, two windows on `C:\Users\Julian` (second by `--new-window`): the trace shows **one** "host sizes tree created" line, and the second window (built from the existing tree) shows folder sizes. Trace line added in `sizes.rs::create_host`. Shots: `shots/s2c-two-windows-dark.png`, `shots/s2c-two-windows-light.png`. Ctrl+W through `shot.ps1 key` did not close a window (not looked into; may be the tool's focus).
- [x] **5. ◆ Checkpoint**: fmt, clippy clean; workspace tests 1,368 lib + 11 other pass, app 1,138 pass and **1 fails: `media::ffmpeg::tests::an_embedded_subtitle_track_is_extracted`** (`(cues[0].start - 0.5).abs() < 0.01` at `ffmpeg.rs:417`). It comes from `dev` (lane P, P2) after the rebase; S touches nothing in `media/`, so it did not block the fast-forward. Rebased on `dev` (one docs conflict in the design file, both sides kept) and `dev` fast-forwarded.

S2 complete. Next unit: S3.

## S3 status (session 1, 2026-11-24)

Start-of-session `unsafe` review: no asks; `git diff dev...` of L, P and F adds no `unsafe`.

- [x] **Cause of item 9 (*R*)** written in the design file: one process-wide picture dictionary (`meta_dicts`) was appended for every scope, and `with_meta(cache)` also baked the whole cache's cameras and lenses into every volume's saved dictionaries.
- [x] **W6** (opus-engineer, lead reviewed): `Dictionaries::pictures_of(index, cache, source)` builds camera and lens values per index from its own image entries (same key as `refine`); `IndexStore` keeps them per source and recomputes in the background after a build, a live refresh, a refine that added records, and the cache load. `dictionaries(&[SourceId])` takes the scope; the global append and `with_meta` are gone, and `without_pictures()` strips old saved copies. Same value on several volumes = one chip with summed count. Neighbouring fix: `HostMeta::file` stops at `view_root()` (a Home view of C: built wrong paths, so its metadata reads failed).
- [x] **W5, partly**: `Filters.scope: SearchScope { Folder, Disk, AllDisks }`, Where menu "This folder / This disk / All disks", `where:all`, the scope is kept across searches. All disks indexes every disk in scope (`want_scope`) and suggests from their union. **The list shows only the current disk's hits; other disks show as a line ("Also on other disks: D: 1204, Backup 33", "Still indexing E:").** A merged list needs `Listing`/`RowSource`/`Reach::Hit`/open/Properties to take hits from several indexes and sources: a listing redesign, so **stop-and-ask: Julian / Fable** (proposal: a parts-based `RowSource` with per-part id offsets, k-way merge of the parts' orders, a source on `Reach::Hit`).
- Tests: 2 in `search_tags` (other volume's camera offered only for All disks, summed; no dictionaries → typed forms only), 1 lib (`pictures_of` keeps only the index's image records). `search` 66 + lib `search` 150 pass, clippy clean.
- Open for the lead to decide at S3b: a kept "This folder" scope makes Ctrl+F with no text list the folder at once (`is_active` counts Folder); `pictures_of` holds the meta-cache mutex during its pass; All disks may push indexes over the 1.5 GiB budget.
- [ ] **Not done:** screenshots of the running build (suggestions on a picture-free disk, the Where menu, the All disks line), dark and light; the ◆ checkpoint.

### Left for S3b
1. Julian's answer on the All disks merged list (build it, or accept the line).
2. Run the build: check item 9 in the field on a disk with no pictures and on one with, every scope; shots dark and light.
3. Decide the Ctrl+F / This folder point above.
4. ◆ checkpoint: fmt, clippy, workspace tests, rebase, ff `dev`.

S3 addresses items 14 (partly) and 9.

## S3 status (session 2, S3b, 2026-11-24)

Start-of-session `unsafe` review: no asks; `git diff dev...` of L, P and F adds no `unsafe`.

- [x] **Julian (2026-11-24): accept the "Also on other disks" line for X4.** The merged All-disks list is later work for a designed unit (parts-based `RowSource`, see S3 session 1). The line is not clickable: the status is one string painted inside the field, and per-disk targets would need the field's painting reworked. Proposed for the same later unit.
- [x] **Ctrl+F / This folder decided:** the scope is not a filter. `Filters::is_active` no longer counts `SearchScope::Folder`, so a kept "This folder" with no text shows the folder as usual, not a recursive listing.
- [x] **Field run** (debug, scratch profile, `DISK_ATLAS_INSTANCE=s3b`): while C: indexes, typing "ca" offers only "Name contains" (W6 unready case); the Where menu lists the three scopes; All disks shows "Still indexing X:, Volume (NTFS)". Shots dark: `shots/s3b-unready-dark.png`, `s3b-where-dark.png`, `s3b-alldisks-dark.png`.
- [ ] **Not checked in the field (hand-check):** camera/lens offered on a picture disk and not on a picture-free one. The meta cache is not saved between runs, so it needs a picture search first (e.g. a `camera:` chip on a photo folder of X:, then the same text on the ext4 conformance image, This disk and All disks). Opening `target/conformance/ext4.img` from a path argument only selected it in its folder; double-clicking it in the shot tool did not open it either (not looked into). Light shots not taken. The unit tests cover the rule (2 in `search_tags`, 1 lib).
- [x] **◆ Checkpoint:** fmt, clippy clean; lib 1,392 and the other crates pass; app 1,140 pass, 1 fails: the same `media::ffmpeg::tests::an_embedded_subtitle_track_is_extracted` as S2c (lane P's ask stands). Rebased on `dev` and `dev` fast-forwarded.

S3 complete: item 9 done; item 14 done as accepted (line, not a merged list). Lane S has no units left in X4.

## Julian's items

S1 addresses items 26 (lifecycle), 28 and 31. S3 addresses item 9 and item 14 (as accepted by Julian: the other disks as a line). S2 addresses item 26 (indexing) and gives L2 the progress for item 11.

## Asks for other lanes

- Lane P: `media::ffmpeg::tests::an_embedded_subtitle_track_is_extracted` fails on `dev` (first cue start not 0.5 s within 0.01, for `ass` false or true; seen 2026-11-22 in the S2c checkpoint, with this machine's ffmpeg on PATH). Please find the cause (ffmpeg version, a `-ss`/start offset?).

- Lane L (L2, W17): `IndexStore::progress(source)` is in on `x4-s-system` (0.0–0.99 or `None` = no total known, show the text without a percentage). It reaches `dev` at S2's checkpoint.

- All lanes: when running a debug build next to another lane's, set `DISK_ATLAS_INSTANCE=<lane>` or your launch opens in their app (single instance is per user). Since S1, closing the last window leaves the process running: quit it from Settings › General or kill the pid.

## Surprises

- The settings parser does not strip a UTF-8 BOM, so a settings file saved by Notepad/PowerShell 5 loses its first line. Small fix for whoever next touches `state/settings.rs` (not done: out of S1).

## Notes for other branches

- `lumen-select` (eac4d7c, on the main checkout, not on `dev`) also edits `main.rs` and `single_instance.rs` (`--select <file>`). Expect a conflict when it meets this lane; S1's request channel and `Request` enum are the side to keep, with `--select` re-added on top.
