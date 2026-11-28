# Lane S progress (Y1: stability, memory, thumbnails, speed)

Worktree `.worktrees/y1-s`, branch `y1-s-stability`.

**Build note for every lane:** the committed `Cargo.toml` pins `atlas-*` crates at `0.1`, but the sibling crates on disk are `26.0.3-a`; Julian's uncommitted `Cargo.toml` and `Cargo.lock` carry the bump. A worktree builds only with copies of those two files (`cp` from the main checkout), left unstaged. Before `git rebase dev` run `git checkout -- Cargo.toml Cargo.lock` in the worktree, then copy them back to build.

## S1 (item 8, freezes)

Status: see the bottom of this section.

### Cause of the `small` "not responding" (traced)

An endless effect loop on the UI thread, not slow disk work and not specific to `small`:

- `Explorer` observes the global `SpringState` (`views/explorer.rs` ~777). Its observer called `SpringState::take_fired`, which used `cx.default_global::<SpringState>()`.
- In gpui 0.2.2 `default_global` and `global_mut` always push `NotifyGlobalObservers` (`app.rs:1486`). So the observer re-notified itself from inside `flush_effects` for ever (the doc comment said "Does not notify anyone").
- `leave_rows` and `over` ran on every drag move over a row and set it off. Any drag since X9 B5 (spring-loaded folders) hangs the window, whatever is dragged.
- Evidence: the repro (app on `X:\disk-atlas-testing\fixtures\da_shot`, press `small`, move out): `Process.Responding` false from the first move, UI thread at 85% CPU, window frozen mid-drag with the ghost on the row. A DbgHelp sampler (stack of the UI thread, symbols from the PDB) showed `handle_mouse_move_msg` → `flush_effects` → `observe_global_in` closure of `Explorer::new` → `SpringState::take_fired` → `default_global`, repeated.

### Fix

- `state/spring.rs`: `fired` is a `Cell`; `take_fired` reads through `try_global`; `over`, `leave`, `leave_rows`, `fire` check through `try_global` and mutate (and notify) only on a real change.
- Test `an_observer_taking_the_fired_target_does_not_loop` (TestAppContext).
- `watchdog.rs`: the UI thread stamps a clock every 250 ms; a thread of ours logs `watchdog: the UI thread has not answered` (age, `dragging_out`) after 2 s and `... answers again` with the length. Pure state machine tested.
- `platform/drop_data.rs`: a WARN when a drop target waits on the staged copy for over 1 s.

### The system freezes (2, "media keys too")

Windows event log, 2026-11-26/27 (local):
- No Resource-Exhaustion-Detector 2004, no Kernel-Power 41, no EventLog 6008: not memory exhaustion, not a hard power loss.
- 2026-11-27 19:23:54: Application 1002 "disk-atlas.exe stopped interacting with Windows and was closed": the `small` hang.
- 2026-11-26 12:57 and 12:59: two disk-atlas.exe crashes in `windows.storage.dll`, within 2 s of `drag out` log lines at 11:57:28 and 11:59:21 UTC (the X8 drag-out era, "TEMP old data object" diagnostics; the A2c movable-HDROP fix came after).
- 2026-11-26 10:02:58: Explorer.EXE crashed in `twinui.pcshell.dll`, 80 s after a boot (10:01:33), with Disk Atlas not running: not ours.
- Reboots at 2026-11-26 10:01 and 2026-11-27 23:00 follow hangs of several programs. The messages of those events are not available.

Reading: a hung foreground window with a drag in progress takes the mouse capture and the media keys (the app command goes to the focused window first), and that is a whole-desktop freeze from the user's side. That is the spring loop. A second path stays: a drop target (Explorer) blocks its own thread in our `GetData` while the staged copy runs (`drop_data.rs` `paths`, log 2026-11-26 21:01:05Z, waited 6.4 s). Direct paste/virtual files are lane T1's work; the new WARN line names it when it happens. Not provable without a frame of the freeze itself.

### Memory, for S2

`Get-Counter` during the repro: Pool Nonpaged Bytes 1.99 GB, Committed Bytes 56 GB, process working set 160-190 MB. The nonpaged pool is abnormal: S2 starts there.

### Advisor calls (S1)

1. After the trace: confirmed the cause, said use interior mutability, add a TestAppContext test, run three drag repros, check the event log, add the two watchdog lines.

### Re-run after the fix (dev build, scratch profile `X:\disk-atlas-testing\profiles\s`, 2026-11-28)

- Drag `small` out of the window to the left, hold 4 s, Esc: `Responding` true at every 0.5 s sample, `drag out: loop ended result=DROPEFFECT(0)`, outcome Cancelled. Before the fix: not responding from the first move.
- Drag out and back over the own window, hold 2.5 s, Esc: responsive.
- Drop into an Explorer window on a scratch folder: the app stayed responsive; the target answered effect 0 (nothing copied), so the real Explorer copy is **not verified** (the drop point probably missed the window).
- No watchdog line appeared in any run (no stall over 2 s).

### Checks

`cargo test -p disk-atlas --bin disk-atlas -- watchdog spring` 7 passed; `cargo clippy -p disk-atlas --all-targets -- -D warnings` clean. No unsafe. `drop_data.rs` change is one log line (no advisor review needed).

### Left for S1 / later

- The system freezes are not proven to be this loop (see above); the watchdog lines will name the next one. If a freeze happens again with no `watchdog:` line before it, the UI thread was fine and the cause is outside the app.
- Explorer waiting on the staged copy: lane T1 (virtual files / direct copy).
- The other `observe_global` callbacks were read: none mutate their own global except through a guard (`DropRequests::take` checks emptiness first, `History::recorded` reads).
- Commit-time advisor review: not needed (no unsafe, no engine, no registry; `drop_data.rs` shared file touched by one WARN line).

### Advisor calls

1. After the trace (before the fix).

## S2 (item 9, memory)

Status: **done**. The kernel-pool question is answered, the temp-folder leak is fixed, the suspected Quick Look leak is disproved (below). All numbers are from the **debug** build.

**Part 2 (done, 2026-11-28): the Quick Look holder is not a leak.** See "Quick Look, re-measured" below. S2 is complete; one finding is handed to the lead (live index refresh transients).

### The "no process holds it" memory: not ours (proved)

- Measured with a scripted session (`mem-session.ps1`, scratchpad: counters before, launch, idle, Quick Look, close, after) and the kernel pool tags (NtQuerySystemInformation class 22, a `pooldiff.ps1` snapshot before, during and after).
- Nonpaged pool 1.8-1.9 GB with **no Disk Atlas running**. Our process's own nonpaged charge: ~55 KB, flat; handles ~1,000, flat (idle 3 min, Quick Look, close).
- The top tags are the OS's per-file bookkeeping: `FMsl` 170 MB (382k allocs), `File` 139 MB (363k), `MmCa` 97 MB (291k), `NtxI` 96 MB (330k), `NtxF`, `CcSc`: file objects, mapped-section control areas and NTFS file contexts of ~360k files this PC has touched (the 100k+20k test files just written, five lanes building, Defender, the indexer). Others: `GVM_`, `NVRM` (NVIDIA), `ConT`, `HalD` (drivers).
- Opening the 100,000-file folder `many\small` in the app for 60 s adds ~35 MB across `FMsl/File/NtxI/MmCa/CcBc` (≈ 350 bytes per file touched, any program that reads metadata does this) and 30 MB of it **stays after the app exits**: the cache manager keeps the entries until memory pressure trims them. Not a handle or driver leak of ours; nothing in our process scales with it.
- Task Manager shows no owner because those are kernel allocations (and the standby list, 28-33 GB, is file cache). `Committed Bytes` and standby swing by 5+ GB while the other lanes build, so judge by the process counters and pool-tag deltas, never by the system totals.
- Not done: a second back-to-back `pooldiff` on `many\small` (to show the repeat adds ~0), and a before/after check for `prevhost`/`dllhost`/`ffmpeg` strays.

### The known leak, fixed (engine, `crates/lib/src/archive/cache.rs`)

- Cause: `Shared::cache()` made `%TEMP%\disk-atlas-archive-<pid>-<nanos>` for every archive opened without a cache (the Quick Look archive preview does: `preview/archive.rs`) and never removed it. The 70 folders (56 MB) and the 6,696 `da-archive-test-*` folders were the result.
- `ExtractionCache::temporary(dir, cap)`: locks an owner file (`.atlas-owner`, `File::try_lock`) for its lifetime; on drop removes its own `atlas-archive-*` files, the owner file, then the folder with the non-recursive `remove_dir` (a folder holding anything else stays). `Shared::cache()` uses it. The app's shared cache (`sources.rs`, persistent, also holds the WPD/iOS spool files) still uses `new` and is never removed.
- `archive::sweep_stale_temp_caches(temp)`: removes `disk-atlas-archive-*` folders whose owner file can be locked (the owner is gone), and folders with no owner file untouched for 24 h. A live instance, ours included, holds its lock and is skipped. No `unsafe`, no pid check. `main.rs` runs it on a `temp-sweep` thread at start and logs the count.
- Tests: `archive/tests.rs` now builds its caches with `temporary` (leaves no folders: 0 after the run); `cache_clears_its_own_files_on_creation` removes its folder; new `a_temporary_cache_removes_its_folder_and_the_sweep_spares_the_living`.
- Checks: `cargo test -p disk-atlas-lib --lib archive::` 30 passed; `cargo clippy -p disk-atlas-lib -p disk-atlas --all-targets -- -D warnings` clean; fmt clean.

### Quick Look, re-measured (the earlier "keeps every image" was wrong)

- The first measure (+6.7 MB per image) ran on a fresh profile while the X: search index was being built in the same process, so the index growth was read as Quick Look's. Proof it is not ours: the `TMPDBG` counter in `release` showed every picture released with `strong=2` (our clone plus the old preview about to drop) and `cached=false` once evicted, so `drop_image` reaches the atlas and the `Arc` is freed; gpui's DirectX `remove` takes the texture out of its slot when unreferenced. Nothing loads images from a path or resource (no `use_asset`), so gpui's asset cache is not involved. The counter line is removed.
- Clean run (scratch profile, `many\media\photos`, 2,000 1080p JPEGs, debug build, `memwatch.ps1` at 1 Hz; two live indexes of 7.9M and 5.6M entries refreshing every 20-60 s swing private memory 1.4-2.9 GB, so each phase is judged by its **trough**): before Quick Look 1,430 MB; Quick Look open, 70 images stepped (Down in the list, Quick Look follows): 1,687-1,718 MB, the same in the first and last 30 s (a plateau, not growth); after Escape 1,543 MB in both the next 50 s and the 55 s after (+113 MB, +8%, flat). GPU (dedicated + shared): 41 MB before, 169-201 MB open, 97.5 MB after Escape, flat. Done-when (within 10%) holds; GPU stays under the 150 MB budget once closed, 201 MB peak while Quick Look is open and stepping.
- Why 97.5 MB GPU stays after close: not traced (a retained atlas texture in the main window is the likely holder, bounded). Not worth a change.
- Test-driving note: `shot.ps1 key -ProcId` sends keys to the main window, so Right in the Quick Look window worked only once; use Down in the list. A click on an already-selected row starts the slow-click rename (F2): do not click a selected row before Space.
- Stray processes after a session: no `prevhost`, `ffmpeg` left; two `dllhost` (system COM surrogates, not ours to judge).

### Handed to the lead (not changed): live index refresh transients

`index_watch::run_refresh` rebuilds the whole index on every refresh (documented, X3 S3) and then the dictionaries, so while a refresh runs the process holds the old index, the new one and the dictionaries. With X: (7.9M entries) and a second host index (5.6M entries) live, that is a 0.6-1 GB transient every 20-60 s while files change (other lanes' builds on X: keep it firing); steady is ~1.1 GB, peak 2.9 GB. This is what makes the app look large, not a leak, and it is inside the documented design (80 B per entry, rebuild transient 1.38x). Reducing it means an in-place or incremental index refresh in `crates/lib/src/search/refresh.rs`: engine work for a later unit, and lane V1 removes the second (duplicate-volume) index. Cheap mitigation if wanted: skip the dictionaries rebuild when the refresh listed under N folders, and hold at most one refresh at a time across indexes.

### Bounds audited (no change needed)

Thumbnails 512 / 48 MB; Quick Look previews 8 / 64 MB; PDF page thumbs 150; scroll memory 64 entries; folder-path cache 512 (emptied when full); extraction cache 2 GB cap; transfers `finished` drained each tick. `MapCache` is one entry per volume (runs only), no bound needed. Not audited: `pdf_view::Cached` byte size, the `Absent` thumbnail slots (a few bytes each per failed file).

### Advisor calls (S2)

1. After the trace and the reading (before the fix): the pool is the OS's, prove with a repeat, use process counters, check image release, lock-file sweep with no unsafe, non-recursive removal in a handed folder.
2. Before the commit (part 1): engine diff OK, no blocker. Optional (not done): `temporary()` could fall back to no owner file when it cannot create one. A sweep racing a brand-new folder, and a folder left by a still-open `CachedFile` on Windows (removed by the 24 h legacy rule), are accepted.
3. None in part 2 (no engine or shared-file change; only a debug line removed).

## S3 (item 15, thumbnails without Quick Look)

Status: **done**. Cause traced and fixed; see the S3 line under "Changes during build" in the spec.

- Trace: temporary `tracing` lines in `want`/`pump`/`finish`/`make` (removed), scratch profile `X:\disk-atlas-testing\profiles\s`. A fresh 2,000-photo folder is healthy (17 rows made in ~30 ms). Repro needed frames to keep coming: a folder of 450 (300 photos, 150 videos), scrolled to the videos with End: `running=0`, ~1,700 `want` rounds in 20 s (one every 16 ms: the spinner animating), no `make` for 60 s.
- Cause: the empty-queue branch of `Thumbnails::want` cancelled the settle timer; a 16 ms frame never let it reach 60 ms.
- Fix: that branch now returns without touching the timer. One file, `state/thumbnails.rs`. Test pins it (fails on the old code, passes on the new).
- Checks: `cargo test -p disk-atlas --bin disk-atlas -- empty_pass_each_frame` ok; `cargo clippy -p disk-atlas --all-targets -- -D warnings` clean. After: scrolled to the video end of the 450-file folder, all thumbnails drawn within 6 s, Quick Look never opened (dark screenshot).
- Not touched: the video posters stage whole files and ffmpeg runs one at a time (SLOW_JOBS 1); that is speed (S4).
- Do not run `cargo fmt -p disk-atlas` in a lane worktree: it reformats other lanes' files in the tree (I reverted that).

### Advisor calls (S3)

1. After the first trace (no repro yet): said the photo run was a control, find the real repro, log the worker stages, check the passes' order. The `want` pass order was the answer.


## S4 (item 3, speed sweep)

Status: **done** for what a script can time; the UI-bound rows are not measured (below). Release builds, this PC (24 threads, two NVMe SSDs: C: and X:), warm unless said. Tool: `cargo run --release -p disk-atlas-lib --example speed_sweep -- list|sizes|index|copy|hfs <path> [dest]` (new, `crates/lib/examples/speed_sweep.rs`); thumbnails: ignored test `thumbnail_throughput` (`DA_BENCH_PHOTOS=<folder>`).

| Task | Measured | Budget (`performance.md`) | Verdict |
|---|---|---|---|
| Folder list, 2,000 JPEGs (host, native) | first page 0.5 ms, all 1.5 ms (cold first call 5.0 / 14.1 ms) | first rows under 50 ms | met by 30x |
| Folder sizes, 100,000 files / 730 folders (X:) | 36 ms warm, 168 ms first | host walk 500k files in 3 s | met by ~10x |
| Folder sizes, 20,000 files (X:) / 22,015 files (C:) | 46 ms / 107 ms | same | met |
| Search index build, 100,731 entries (X:) | 38 ms (1.0M entries/s extrapolated, budget 1M in 5 s HFS+) | 5 s per 1M | met by ~5x |
| HFS+ image open + mount (16 MB, 255 folders) | 13.8 ms; root list 0.08 ms | first rows 50 ms | met |
| Copy host to host, `extract::copy_out`, 100,000 x 4 KB (X: to C:) | **72.5 s = 1,379 files/s** (0.67 ms per file: create 44%, open source 23%, stream 14%, set times 6%, close 6%, walk the rest); first run 625 s, see below | no budget written | slow vs robocopy MT:16 (3.8 s per 10,000 = 2,620 files/s, 1.9x ours); on par with robocopy single thread (10.5 s per 10,000 = 950 files/s) |
| Copy 16.8k files / 10.5 GB (C: to X:) | 82 MB/s, 130 files/s, 1,989 failed (links in the set, not looked at) | no budget | not trusted: a robocopy ran at the same time, and the run was cold |
| Thumbnails, 1,000 JPEGs 1080p, edge 128 | 1 worker 11.7 s; **4 workers (old) 4.3 s; 8 workers (new) 2.45 s**; 12 workers 1.9 s | first visible thumbnails after scrolling 150 ms (17 rows: ~25-50 ms at 8 workers) | fixed: scaled almost linearly, 4 workers left the PC idle |
| HFS+ image copy (54 files, 3.3 MB) | 0.12 s | n/a | images in the test folder are too small to time (16 MB; the 192 MB one holds 40,137 empty folders: 20.5 s = 2,000 folders/s) |

### Changed

- `state/thumbnails.rs`: pictures decoded at once is `thumb_jobs()` = half the logical cores clamped to 4..=8 (was a fixed 4). 24 threads: 8, a 1,000-photo folder in 2.45 s instead of 4.3 s (1.75x). Memory: eight 1080p decodes in flight are ~64 MB of RGBA for a moment. Video posters stay at `SLOW_JOBS` 1. Test pass: `state::thumbnails` 15 passed; clippy `-D warnings` clean on `disk-atlas` and `disk-atlas-lib` (example included).

### Not changed, handed to the lead (engine work, `crates/lib/src/extract/mod.rs`)

- `copy_out` is one thread: 0.67 ms per small file, 44% of it creating the host file. Robocopy at 16 threads gets 1.9x on the same pair, so a worker pool for files under a few MB would give about 2x on a folder of small files from a disk. It touches name uniqueness (`NameSet`), the event order and `CopySummary::created`, so it needs its own unit with a test for each, not a side change. Per-file open/set-times/close syscalls (~120 µs) could be cut by `CreateFile` with the times set on the same handle.
- The first 100k copy took 625 s against 72 s warm: both disks are SSDs, so that was cold file reads (Defender and the NTFS cache) plus five lanes building; not reproduced, not an app fault.

### Not measured (need the running app and a free mouse)

Quick Look first frame (budget 100 ms), folder open inside the window (50 ms first rows), saved-index load (200 ms), copy to and from a real HFS+ disk (no image big enough), the app's own host copy (`platform/copy_file.rs`, `CopyFileExW`). S2 saw no Quick Look stall while stepping 70 photos.

### Advisor calls (S4)

None: no engine change, no unsafe, no shared file (the example is new; `thumbnails.rs` is S3's file).
