# Lane S progress (system and reliability)

## S1: reliability audit (2026-12-15)

### What was found

1. **A panic in any task on the shared executor aborts the process on Windows.** GPUI 0.2.2's
   Windows dispatcher runs every background task as a `WorkItemHandler` on the OS thread pool
   (`ThreadPool::RunWithPriorityAsync`); the handler is an `extern "system"` callback, and a panic
   that unwinds out of one aborts since Rust 1.81 (rustc here is 1.98). Reasoned from the
   dispatcher source and the language rule, not reproduced (a reproduction would kill the test
   process). Before S1 only the previews (`preview/mod.rs`, `office`, `preview_handler`) caught
   panics; the thumbnails, the listing and the sizes did not.
2. **Thumbnails could starve for the rest of the session.** `Thumbnails::pump` allows
   `thumb_jobs()` running jobs and frees a slot only in `finish()`. A job is `make()` →
   `shell_icon()` → `com_thread::run`, which joins a scoped thread with no deadline. `thumb_jobs()`
   hung shell calls (a shell extension that never returns, a thumbnail on a dead share) stopped
   every thumbnail until restart.
3. **A folder on a dead share held a shared-executor worker for as long as the OS call hung.** On
   Windows the pool grows; on Linux it is fixed at `available_parallelism()` workers, so a few
   hung NFS or optical listings could stop all background work.
4. **The UI-thread watchdog saw only stops of 2 s or more and named nothing.**

### What S1 changed

- `platform/guarded.rs` (new): `Pool` / `Class` / `run` / `catch`. A call that can hang runs on its
  own short-lived named thread (`guard-shell`, `guard-network`), the caller waits at most a limit,
  a hung thread is abandoned and keeps its slot until it returns, a pool whose slots are all
  abandoned answers `Busy` at once (never grows without bound), healthy callers queue for a slot,
  a panic is caught and logged. Slots: shell 8, network 4. Limits: shell 8 s, decode 30 s, network
  15 s.
- `platform/shell.rs`: `icon`, `extension_icon`, `thumbnail` and `decode_image` (path source) run in
  the shell pool.
- `state/thumbnails.rs`: `make()` runs under `guarded::catch`, so a decoder panic is a missing
  picture, not an abort.
- `state/listing.rs`, `state/sources.rs`: a folder of a network or optical host source
  (`Sources::is_hang_prone`: UNC paths, mapped drives, optical) is read through the network pool;
  on timeout the listing says "This folder is not responding…" and the shared executor is free.
- `watchdog.rs`: a debug build beats every 25 ms and calls 100 ms a stall (release unchanged:
  250 ms / 2 s); `watchdog::scope(name)` names the work the UI thread is in (the stall log line
  carries `in_scope`, and a debug build logs any scope of 100 ms or more); scopes are on the nine
  big `render`s. `frame_trace.rs`: a debug build logs every frame whose UI work is 100 ms or more
  (`slow frame on the UI thread`).

### Threads, pools and executors

| Where | Thread / pool | Lives | Can block on | Guard |
|---|---|---|---|---|
| GPUI background executor (all `background_executor().spawn`, `cx.background_spawn`, 221 sites in 52 files) | Windows: OS `ThreadPool`, grows; Linux/macOS: fixed pool of `available_parallelism()` | process | whatever a task calls | panics: `guarded::catch` at thumbnails; network listing: moved to the network pool |
| GPUI foreground / UI thread | main | process | nothing allowed (rule 4) | `watchdog` beat + scopes + frame trace |
| `ui-watchdog` | std thread | process | sleeps | the watcher itself |
| `guard-shell` ×8, `guard-network` ×4 (new) | short-lived std threads | one call | shell, imaging codecs, network paths | abandoned on timeout, slot kept until return |
| `com-worker` (`com_thread::run`) | short-lived scoped thread per Windows shell/Recycle Bin call; joined with no deadline | one call | shell known folders, Quick Access, Recycle Bin (`trash`), file picker, wallpaper | **not bounded yet** (see Open) |
| `shell-open-with`, `shell-share-items` | std threads | one call | shell verbs | none |
| `resident` | std thread | process | message loop (tray, hotkeys) | none |
| `single-instance`, `single-instance-read` | std threads | process / one client | named pipe | the read waits `READ_TIMEOUT` |
| `clipboard` | std thread | process | clipboard owner (any other program) | only the quit wait has a timeout |
| `virtual-files`, `drag-live`, `drag-stage` | std threads | per drag | OLE drop targets | waits on the staged copy are bounded (`drag_stage::wait`, `virtual_files`) |
| `wpd-list`, `wpd-device` | std threads | per device scan / per open device | WPD / MTP calls | own thread per device; `wpd.rs` has 5 timeout sites |
| `ios-device` | std thread | per iPhone | libimobiledevice | timeouts in `ios.rs` |
| `media-audio`, ffmpeg child | std thread, child process | per player | audio device, ffmpeg | child process; timeouts |
| `html-preview`, `preview-handler` | std threads | per preview | webview / COM preview handlers | `catch_unwind` in `preview_handler` |
| `temp-sweep` | std thread | startup | the temp folder | none |
| `device-helper-reaper`, `device-helper-reader` (lib `ipc/client`) | std threads | per helper | the elevated helper process | helper is a separate process |
| `index-service-watchdog`; `index-service` crate: `index-<drive>`, `index-accept`, `index-client`, `index-hello-timeout` | std threads in the service process | service | NTFS journal, pipe | separate process |
| `helper-accept`, `helper-client`, `helper-hello-timeout` (crate `helper`) | std threads in the helper process | helper | pipe | separate process |
| `scan-<n>` (lib `fs/native.rs`) | std scan workers | per scan | host `read_dir` (UNC, optical, MTP-backed paths) | **not bounded yet** (see Open) |
| `disk-atlas-batches`, `disk-atlas-sizes`, `disk-atlas-watch` (sizes) | std threads | per size job / watcher | host reads | none |
| lib `search` (`index`, `meta`, `order`: rayon's global pool; `query`, `refresh`: scoped threads), `io/cache`, `extract`, `fs/disc` (scoped threads) | rayon global pool / `thread::scope` | per query or job | index in memory, block reads (a disc or device read can hang) | none |

**Open.**
- missing: `com_thread::run` callers other than the four thumbnail shell calls (known folders, Quick Access, Recycle Bin, picker, wallpaper) are still joined with no deadline -> S (a follow-up unit S1b via `ctl.ps1 -Do add-unit`)
- missing: `scan-<n>` workers of `NativeFs::scan`, sizes and Properties on a network path, the storage scan and the WPD/iOS listings are not behind a guarded pool -> S (S1b)
- missing: the other background spawn sites (listing steps, sizes, sources) have no `guarded::catch`; only the thumbnails do -> S (S1b)
- missing: a timed-out or busy thumbnail becomes `Slot::Absent` for the session; it should be retried -> S (S3, "random failures")
- unverified: that a panic in a task on the Windows thread pool aborts the process (reasoned from GPUI's dispatcher and the `extern "system"` rule, not reproduced) -> S (S1b, if a safe reproduction exists)
- unverified: the debug stall detector and the 100 ms scope warnings in a running window (unit-tested only, no live log or screenshot) -> Julian (final bug pass with a debug build against a dead share)
- unverified: an unplugged phone mid-listing keeps the UI and other folders live (needs a real device) -> Julian (hand-check after all lanes merge)
- unverified: thumbnails per second before and after (no benchmark taken; no speed claim made) -> S (S3 measures thumbnails)

## S2: Quick Look 3D in a helper process (2026-12-15)

### What was built

- **The renderer is its own process.** `disk-atlas --model-helper [--software]`
  (`viewport/helper.rs`, entered from `main.rs` before any GPUI start) is the only code that
  touches the graphics card for a model. The app side is `viewport/client.rs`: a `Session` starts
  the helper on first use, uploads the model (`viewport/wire.rs`: length-prefixed little-endian
  messages over stdin/stdout, every count checked against the bytes left, 9 unit tests among them
  hostile ones), asks for frames and gets the pixels back through a mapped file
  (`viewport/shm.rs`, `memmap2`, in `%TEMP%\disk-atlas-3d`, stale files of earlier runs swept after
  a day). Every wait on the helper has a deadline enforced by a watchdog thread that kills the
  process (hello 20 s, model upload 60 s, frame 10 s on top of the helper's own 4 s GPU wait). The
  helper is in the app's kill-on-close job object (`media::job::adopt`): after the app was force-killed
  many times in these checks no `--model-helper` process was left running (listed by parent id).
- **Crash, hang or device loss never reaches the app.** A helper that dies, hangs or reports
  `Lost`/`Timeout` is replaced once by one on the software adapter (WARP); a second failure
  stops the session and the viewer shows "Preview stopped / The 3D view hit a problem with the
  graphics driver. Disk Atlas is fine. / Try again" (Try again restarts on the software adapter).
  Thumbnails share one helper that ends after 30 s idle and retries a stopped session after 60 s.
- **The GPU work is bounded.** `viewport/lod.rs` (`meshopt` 0.7, MIT OR Apache-2.0, released
  2026-10-17): a triangle budget per use (detailed level 400k, coarse 50k, thumbnail 60k), the
  coarse level drawn while the camera moves and for a wireframe past 120k triangles, the detailed
  one 180 ms after it rests; wireframe is a line list with an edge cap; two detailed frames over
  60 ms on the card make the coarse level the only one (`degraded`); device-lost detection and the
  4 s frame deadline sit in `viewport/mod.rs` (`Failure::{Lost, Timeout, Other}`).
- "Try again" is reachable by keyboard (Tab to it, the focus ring shows, Enter presses it; same
  `QUICK_LOOK_BUTTON` / `Press` pattern as the other Quick Look buttons).
- New dependencies (rule 7): `meshopt` 0.7 (MIT OR Apache-2.0, released 2026-10-17, builds the C++
  meshoptimizer with `cc`) and `memmap2` 0.9 (MIT OR Apache-2.0, 0.9.12, already in the lock file
  through GPUI's font stack); `shm.rs` is the one file with `unsafe` (SAFETY comment there).
- A debug build reads `DISK_ATLAS_MODEL_HELPER_FAULT` (`panic`, `abort`, `lost`, `hang`) in the
  helper to cause that fault on its first frame.

### Carried from S1, finished here

- `com_thread::run` callers that are reads (Quick Access, known folders, the drag's item IDs, the
  wallpaper) now run through the shell pool with a limit (`SHELL_LIMIT` 8 s, 30 s for 4,096 item
  IDs); an answer that does not come is an empty list, `None`, or a `TimedOut` error.
- A thumbnail whose shell call timed out or found the pool busy is `Slot::Retry` and asked again
  after 20 s (`guarded::take_gave_up`, a thread-local mark set by any pool call that gave up);
  one that returned nothing stays `Absent`. The per-extension icon cache (`TYPE_ICONS`) no longer
  remembers an answer the shell never gave (`guarded::gave_up`), so the retry can succeed.
- The panic catch on the listing, sizes, properties and sources spawns (commit `7cf9744`, earlier
  in this unit).

### Checked

- Dark and light, by pid, `PrintWindow`, scratch profile `y5-s`
  (`X:\disk-atlas-testing\y5-s\*.png`): the 15,000-triangle sphere shaded and in wireframe; the
  2,000,810-triangle sphere shaded and in wireframe (loads in about 12 s in a debug build, no
  crash, the app stays live, working set peaks at 625 MB in the app process); "Preview stopped"
  in both themes with `abort` and `panic` injected (the app and its main window stay alive);
  killing the running helper by hand: the next frame starts a new one and draws; `hang` injected:
  both helpers (the first and the software one) killed by their 10 s deadlines, "Preview stopped"
  after about 25 s, the app live throughout.
- The S1 stall detector in a live window: `watchdog: slow on the UI thread name="sidebar.render"
  took_ms=640` and `the UI thread has not answered ... in_scope=...` lines in `disk-atlas.log` of
  the scratch profile.
- Real drags (`shot.ps1 drag`, idle mouse) with `gpu_ms` logged per frame (debug log line `3D frame`),
  light theme: the 15,000-triangle model rotates (22 frames, 1.5 to 16 ms on the card, all
  level 0: it is under the 50k coarse budget); the 2,000,810-triangle model rotates with the coarse
  level while the camera moves and the detailed one once it rests (levels 1 and 0 alternate; the
  moving frames 1 to 9 ms on the card, one settle frame 36 ms), and in wireframe. Card: this
  machine's adapter, debug build, a 808 x 391 viewport.
- Gates: `cargo fmt --all --check`, `cargo clippy -p disk-atlas --all-targets -D warnings`,
  `cargo test -p disk-atlas` for `viewport` (9), `guarded` (8), `thumb` (26), `shell` (19). The `guarded` timing tests (150 ms limits) and `live_shell_calls` failed once each
  in a run with other lanes building and passed on every rerun, alone and together: load, not a
  change in behaviour.

### Not measured

No benchmark of frames per second or thumbnails per second was taken: no speed claim is made. The
model sizes above are a debug build read from screenshots.

**Open.**
- missing: `com_thread::run` for Recycle Bin / `trash` deletes (`ops/mod.rs`, `ops/merge.rs`, `ops/undo.rs`, `state/recycle.rs`) and the file picker is still joined with no deadline (a delete can legitimately take long and its result is not optional; it needs a progress-aware design, not a timeout) -> S (unit S2b)
- missing: on Linux a helper that truncates the frame file would make the app's read of the mapping raise SIGBUS (Windows refuses to truncate a mapped file; the helper's code never truncates) -> S (unit S2b)
- missing: `scan-<n>` workers of `NativeFs::scan`, sizes and Properties on a network path, the storage scan and the WPD/iOS listings are not behind a guarded pool -> S (unit S2b, added to the plan after S2)
- unverified: a real driver reset or TDR on Julian's GPU (the `hang`, `abort` and `panic` faults were injected and all end in "Preview stopped" with the hung helper killed; a real device-lost reply was not seen) -> Julian (final bug pass)
- unverified: that a panic in a task on the Windows thread pool aborts the process (reasoned, not reproduced; a reproduction kills the test process) -> S, only if a safe harness appears
- unverified: an unplugged phone mid-listing keeps the UI and other folders live (needs a real device) -> Julian (hand-check after all lanes merge)
- unverified: the 15k and 2M wireframes on Julian's real GPU after a driver reset (only WARP and the machine's adapter without a reset were run) -> Julian (final bug pass)
- unverified: thumbnails per second before and after (no benchmark) -> S (S3 measures thumbnails)
- note for U: `sidebar.render` took 640 ms on the first frame of a debug build (stall log above); the sidebar is U's file.

## S2b: reliability leftovers (2026-12-15)

### What was built

- **Scan workers.** `NativeFs::with_scan_stall(limit)` (lib `fs/native.rs`): the scan runs its
  workers as detached threads that own what they use, and the calling thread gives up with a
  `TimedOut` error when no folder's batch arrives for the limit (`REMOTE_SCAN_STALL`, 60 s). The
  hung workers are told to stop, abandoned and counted (`STUCK_SCAN_WORKERS`, cap 16: past it a
  guarded scan refuses to start); each settles the count when its host call returns. A local
  disk's scan is unchanged (no limit, scoped threads). Used for `Remote` host roots
  (`sources.rs` `probe_with`) and for the scoped search of a hang-prone source (`build_scoped`).
- **Network and device pools.** New `guarded::Class::Device` (6 slots; `DEVICE_LIMIT` 20 s for a
  listing step, `DEVICE_POLL_LIMIT` 60 s for the WPD and iOS polls). `Sources::hang_class` says
  which pool a source's reads use (network share or optical drive: Network; phone or camera:
  Device); the folder listing uses it. The storage scan's preflight (`volume_space` +
  `is_network_drive`) and the folder-sizes tree creation (`is_network_drive` + serial) run on the
  network pool: a drive that does not answer gets no numbers. Properties sections of a hang-prone
  source are read on the network pool and, when it gives up, every section still loading shows
  "This place is not answering" (`Sheet::fail_loading`).
- **Recycle Bin / Trash bound without a timeout.** `com_thread::run_watched(stall, f)`: the call
  runs on a `com-worker` thread and is watched for *progress*: a unit ticked by the call
  (`Progress::tick`, one per chunk of 64 items) or CPU cycles spent by its thread
  (`QueryThreadCycleTime`, per thread, so other work in the app does not hide a hang). Only 90 s
  (`STALL_LIMIT`) with neither makes it `Stalled::NoAnswer`; the thread is abandoned, two
  abandoned calls make later ones `Stalled::Busy` at once. Used by `ops::trash`, `trash_one` (the
  replace paths of copy and move), undo's restore and pick, and the Recycle Bin window's
  list, restore, purge and empty. Off Windows it calls the closure directly. New feature
  `Win32_System_WindowsProgramming` on the existing `windows-sys` dependency (no new crate).
- **Linux SIGBUS.** `viewport/shm.rs`: the app side no longer maps the frame file; it copies the
  frame out with positional reads (`Frames::copy_out`), so a helper that truncates the file gives
  an `UnexpectedEof` error (the session replaces the helper), never a signal. Only the helper
  maps the file (to write). One `unsafe` remains, with its SAFETY comment updated.

### Checked

- Tests: `a_guarded_scan_gives_the_same_entries_and_a_hung_folder_times_out_and_settles`
  (a folder whose listing sleeps 1.5 s: the scan returns `TimedOut` after the 250 ms limit, the
  stuck count is at least 1, then settles to 0); `com_thread` (`StallWatch` decisions with
  fake samples; a ticking call survives a 1 s limit for 3 s, an idle one is cut off on Windows);
  `shm` (the truncated frame file is an error, not a signal; the Linux SIGBUS itself was not run:
  this machine is Windows, the test asserts the read path that cannot fault).
- `cargo fmt --all`, `cargo clippy -p disk-atlas --all-targets -D warnings` clean; `cargo clippy -p disk-atlas-lib` has one error in
  `fs/capabilities.rs:264` (collapsible `if`) that is not mine and is in code this unit did not touch.

### Not measured

No benchmark: no speed claim. The local scan path is unchanged, so nothing is claimed about it.
No hung SMB share or unplugged phone was available to drive the live window; the pools are
covered by the unit tests above and the S1 pool tests only.

**Open.**
- missing: the file picker (`picker.rs`) waits for the person to choose and has no bound by design; a hung shell inside the picker dialog is not covered -> nobody (by design)
- missing: off Windows, `run_watched` has no bound (the `trash` crate there does plain file operations and was never a hang source in the S1 audit) -> S (only if a Linux hang is reported)
- missing: `HostSizes` workers (lib `sizes/host.rs`) already live on the lib's own threads, so a hung share holds only that tree's workers; they have no stall limit of their own -> S (S1b-style follow-up if a dead share shows it)
- unverified: a real dead SMB share and an unplugged phone mid-listing with these pools in a live window (needs the devices) -> Julian (final bug pass with a debug build)
- unverified: the Linux SIGBUS case itself (no Linux run in this session; the code no longer maps the file on the app side) -> Julian or a Linux lane run
- unverified: the Recycle Bin watcher against a real hung shell extension (only the decision logic and a sleeping closure were tested) -> Julian
- note: `cargo clippy -p disk-atlas-lib --all-targets` fails on `fs/capabilities.rs:264` (collapsible if), from another lane's file -> manager

```
NEXT: S3
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## S3: thumbnails (2026-12-16)

Two sessions: the first wrote the fixes and the screenshots and ended without a hand-off; the second
kept them, fixed one regression in them, measured, ran the gates and wrote this.

### Cause of the "random" failures

A 5,329-file mixed folder (`X:\disk-atlas-testing\y5-s\mixed`) reproduced it: whole file types came
up without an icon, different ones each run.

- `SHGetFileInfoW` answers 0 for most callers when the eight thumbnail workers ask for the first
  icons of different types together. `shell::extension_icon` now takes a process-wide turn (it
  waits at most 2 s, so a call stuck in the shell does not hold the others).
- The empty answer was then cached per type as "no icon" for the rest of the session. Only an icon
  is cached now, and an empty shell icon is asked for again (`Slot::Retry`, 20 s).
- Two jobs making the same picture shared one temporary file in the disk cache; each has its own.

### Programs and archives

- A type whose icon has only small pictures (`.jar`) came out as a speck in the corner of a 256 px
  canvas: the smaller system image lists are tried until the picture fills its canvas.
- A PDF, Office file or video the shell has no picture of shows its type's icon (not saved as the
  file's thumbnail). If the shell gave up (timeout or busy pool) it is asked again instead.
- `.exe`, `.lnk`, `.msi`, `.dll`, `.jar` and `.zip` show their icons. `.7z`, `.rar`, `.tar` and `.gz`
  show the plain page on this machine: their registry entries name WinRAR, but the shell itself
  answers `shell32.dll,0` (`AssocQueryString`) and draws the same page
  (`IShellItemImageFactory`), so the app matches Windows. Not changed.

### Measured

`mixed_folder_icons` (ignored test in `state/thumbnails.rs`): 5,329 files, 64 px, 8 workers, debug
build (dependencies at opt-level 3), empty thumbnail cache, warm OS file cache, 3 runs each.

| | files without an icon | files per second |
|---|---|---|
| before | 2,165 / 1,381 / 1,574 | 1,065 / 967 / 1,047 |
| after | 0 / 0 / 0 | 973 / 1,069 / 1,083 |

Throughput is the same within run-to-run noise: no speed claim. This also answers S2's item about
thumbnails per second.

### Checked

- Dark and light, scratch profile `y5-s` (`X:\disk-atlas-testing\y5-s\s3-dark.png`,
  `s3-light.png`): the icons of the types above in the grid.
- `cargo fmt --all --check`, `cargo clippy -p disk-atlas --all-targets -D warnings`,
  `cargo test -p disk-atlas` for `thumb` (26), `shell` (21), `guarded` (8).

### Carried into `dev` with this unit

The last S2b commit (remote size trees give up on a read that makes no progress, `run_watched` on
Linux too) had not reached `dev`; this unit's fast-forward took it. Checked here: `cargo clippy -p
disk-atlas-lib --all-targets -D warnings` clean, `cargo test -p disk-atlas-lib --lib sizes` (106),
`cargo test -p disk-atlas com_thread` (6). This settles S2b's items about `HostSizes` workers and
the `capabilities.rs` lint. Two live timing tests in `state::sizes` miss their 5 s limit (about 6 s)
when the module runs together and pass alone (2.8 s); they do the same with the three files as they
were before that commit.

**Open.**
- unverified: a PDF or video thumbnail whose shell call times out is asked for again (reasoned from the code; no hung thumbnail handler to drive it) -> hand-check
- unverified: what Explorer's own window shows for .7z, .rar, .tar and .gz on this machine (only the shell calls were compared) -> hand-check
- unverified: a full `cargo test` pass with the two live `state::sizes` timing tests, which miss their 5 s limit when run alongside the rest of the module -> Z

```
NEXT: S4
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## S4: Disk Atlas everywhere (2026-12-16)

Two sessions: the first wrote the code and the commit and ended without a hand-off; the second
kept it, measured the claims it had not checked, fixed what that found, and wrote this.

### Audit of what other programs call (Windows)

| What a program calls | Before S4 | Now |
|---|---|---|
| `ii .`, `start .`, "Open folder" (`Directory\shell\open`, `Drive\shell\open`, `Folder\shell\open`) | handled by Y2's folder handler | unchanged |
| the `explore` verb (`Directory\shell\explore`, `Drive\shell\explore`): some programs use it for "open folder" and got Explorer | Explorer | handled: both verbs are written with the other values, recorded and undone with them |
| a drive root passed as `"X:\"` (the closing quote swallows the backslash, the argument arrives as `X:"`) | opened nothing sensible | `unquote_root` in `single_instance.rs` |
| `explorer.exe /select,<file>` | Explorer, by name: no registry entry routes it | **not changed**: a program that starts `explorer.exe` itself gets Explorer (the Settings row now says so) |
| `SHOpenFolderAndSelectItems` ("Show in folder" of browsers and editors) | folder opens here, nothing selected, the caller waits 20 s | folder opens here; the file is selected whenever the folder is already shown here (the app keeps a window listed in `IShellWindows`, below) |
| Linux `org.freedesktop.FileManager1` | Y2's `file_manager.rs` | unchanged, audited (`ShowFolders`, `ShowItems`, `ShowItemProperties`) |
| macOS default viewer | not checked (no Mac) | not checked |

An older install that had the folder handler on gains the `explore` verbs at the next start
(`refresh_folder_handler`; never in a tagged debug instance).

### AutoPlay (`platform/autoplay.rs`, Settings > Disks and writing)

Row "When a phone or drive is connected", Windows only: **Nothing** (default, Windows' own "take no
action": no window at all), **Open Disk Atlas** (registered as an AutoPlay handler for the storage
events and for portable devices; it starts `--autoplay <drive>` and opens that drive, or just the
app for a phone, whose sidebar entry is there), **Leave it to Windows** (every earlier choice put
back). Everything is under HKCU, recorded before it is written (the undo record of `integration`),
and a value somebody changed since is left alone. At the app's start and for a phone or camera it has
not seen, the choice is applied without overwriting what an earlier run did not write (release
builds only). The uninstaller runs `disk-atlas.exe --undo-integrations`, which hands the folder
handler and AutoPlay back.

- A debug or tagged instance (`DISK_ATLAS_INSTANCE`) never writes AutoPlay (`allowed()`); `keep`
  also needs a release build. The scratch-profile shots below therefore changed no registry value.
- **Round trip on the real HKCU** (ignored test `live_choice_on_the_real_registry`, undo record in a
  scratch `APPDATA`): `reg export` of `Explorer\AutoplayHandlers` before, after *Nothing* (20
  `MSTakeNoAction` selections), after *Open Disk Atlas* (30 `DiskAtlasOpenArrival` entries, the
  `DiskAtlas.AutoPlay` ProgID) and after *Leave it to Windows*: before and after are identical (0
  differing lines), the ProgID key is gone, the record is removed. Files in
  `X:\disk-atlas-testing\y5-s\ap\`.
- Fixed here: the row's help text was cut off mid-sentence (a long description next to the wide
  three-way control); it is now two lines.

### Show in folder: what was measured, and what was finished

`platform/shell_window.rs` (unsafe COM, one short-lived STA thread) lists a hidden window for the
launched folder in the shell's `IShellWindows` and answers `SelectItem`.
`X:\disk-atlas-testing\y5-s\s4\e2e-*.ps1` call `SHOpenFolderAndSelectItems` with this build as the
folder handler (the handler value is restored in `finally`):

| Case | Result |
|---|---|
| the window is listed before the call (in-process live test, and a launch 1.5 s before the call from another process) | answered in 78 to 173 ms, the file is selected (`late-first.png`) |
| the call itself starts the launch (the normal case), through `wscript` or the exe directly | `E_ABORT` after 20 s, nothing selected: the shell does not look at a window that appears after its call began |
| `RegisterPending` + `OnCreated` instead of `Register` | same |

So the commit message of the first session ("Show in folder selects the file") was only true for the
first row; the second case behaves as before S4 (the folder opens, the caller waits 20 s). The module
doc says so now. No fix tried beyond the above (budget).

#### Finished in a later session (2026-12-18): the window stays listed

`shell_window` is now a hub, not a launch-time watcher. One thread (`shell-windows`, an STA with a
message pump, started in `main` for the primary process outside the file picker) keeps a hidden
window in the shell's `IShellWindows` list for the folder each main window shows: `Workspace`
tells it on every navigation (`shell_window::show(owner, folder)`, cheap, never blocks, nothing
sent for an unchanged folder) and on close; the thread revokes the old window and lists the new one.
A `SelectItem` from another program (a burst of items counts once) becomes a `Request::Select`,
so the running window goes to the folder and selects the item. A folder on a network share is not
listed (parsing it could block the one thread); the app takes its windows out of the list at quit.
It lists windows only when this program is the folder handler (`integration::lists_folder_windows`,
read on the hub thread: handler value is this exe and the folder toggle is on); a tagged debug
instance never does, except with `DISK_ATLAS_SHELL_WINDOWS` set in a debug build (the checks).
The old launch-time `watch` is gone: it could not work (the shell never looks at a window that
appears after its call began).

Measured with `X:\disk-atlas-testing\y5-s\s4\e2e-hub.ps1` (this build as the folder handler on the
scratch profile, handler value restored in `finally`, `SHOpenFolderAndSelectItems` from another
process; the window already shows the folder): `alpha.txt` selected, answered in 75 ms and 159 ms
(two runs); a second call for `zulu.txt` answered in 16 ms and 46 ms, one process throughout, the
file selected (`hub-first.png`, `hub-running.png`, dark; the selection look is the list's own).
In-process `live_shell_window_is_told_what_to_select` (ignored test) passes.
Still the same: a call for a folder the app is **not** showing yet makes the shell run the folder
handler and wait 20 s (`E_ABORT`, nothing selected), as before S4; the folder opens here, and calls
after that select.
Settings help (Folders row) now says an `explorer.exe /select,<path>` command stays in File Explorer.
Gates: `cargo fmt --all --check`, clippy `-D warnings` for `disk-atlas` and the installer, `cargo test -p disk-atlas` for `shell_window`, `integration` (12) and `settings` (46). New feature on the existing `windows` dependency: `Win32_System_Threading` (no new crate).

### Checked

- Dark and light, scratch profile `y5-s`: `X:\disk-atlas-testing\y5-s\s4\row-dark.png`,
  `row-light.png` (the row, found through the settings search).
- `cargo fmt --all --check`; `cargo clippy -p disk-atlas -p disk-atlas-installer --all-targets -D
  warnings`; `cargo test -p disk-atlas` for `autoplay` (4), `integration` (12), `shell_window` (1),
  `settings` (46); `cargo test -p disk-atlas-installer uninstall` (1).

**Open.**
- missing: a folder that only a background tab shows is not in the shell's list (one folder per window, the active tab's); a call for it opens it here as before, with the shell's 20 s wait -> Z
- unverified: an `explorer.exe /select,<path>` command from a program starts Explorer by name and no registry entry or window list reaches it; the Folders row's Settings help says so (not fixable) -> hand-check
- unverified: AutoPlay with a real phone or USB stick (registry round trip checked; no device plugged in) -> hand-check
- unverified: the uninstaller's `--undo-integrations` end to end (unit test of the call order only; an uninstall of a real install was not run) -> Z
- unverified: the macOS default viewer (what the Settings row claims for macOS: this program as the file viewer other programs reveal items in) -> hand-check
- unverified: the sidebar shows the opened folder's name as a row ("target folder", with the disk's size) above Local Disk when the app starts on a folder of X: (seen in `select-first.png`; not S4's code) -> U1

```
NEXT: S5
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## S5: the OS-driver fallback (2026-12-18, PAUSED: reading done, no code written)

A1 is on `dev` (`docs/capabilities.md`, `crates/lib/src/fs/capabilities.rs`: `by_id`, `for_content`, `Capabilities::level/can_write`). Branch rebased on `dev`. Findings and the plan:

- The machinery exists: `state/sources.rs` `through_windows` / `read_through` / `Through` already read an NTFS (and an unlockable BitLocker) partition through the Windows volume; `volume_for_extent(host, disk, start, len)` finds the host volume (`VolumeEntry.fs_name` says "ReFS" etc.). `Availability::Unsupported` is what a no-reader format (ReFS) gets today.
- Plan: (1) lib `fs/capabilities.rs`: `is_finished(caps)` = Browse and ReadData read cells at least `GeneratedImages`, and if `can_write()` every Create/Rename/Remove/Overwrite write cell at least `GeneratedImages`; `content_is_finished(Content)` through `for_content` (no description = not finished); a test. (2) `through_windows`: a volume whose content is not finished (Unsupported, or engine-mounted but unfinished) and that the host mounted and has not locked goes through `read_through`, unless the existing Settings row `experimental.enabled` is on (it then keeps the engine; read once when the scan starts, e.g. a flag passed to `prepare`, applies to disks opened afterwards); show the host's `fs_name` as the format (small match to `&'static str`). Finished formats stay on the engine; NTFS stays through Windows as W1 decided (a recorded decision: say so in the Open block, not changed). (3) `Sources::read_by(id)` from the `through` vec; Properties volume row "Read by Windows" / "Read by Disk Atlas" (`state/properties.rs`, `VolumeRead`). (4) Tests: `is_finished` on ReFS-less cases, `read_through` for an unfinished format on a temp dir (existing test at `sources.rs` ~5000 is the model). (5) Screenshots dark and light of the Properties row on scratch profile `y5-s`.
- Linux and macOS: `io::device::volumes()` is Windows only; a mountinfo-based lookup is not started.

Carried items, to list again in the final Open block: background-tab folder not in the shell's list -> Z; sidebar shows the opened folder's name as a row above Local Disk (seen in `select-first.png`) -> U1.

Next session: do (1) to (5), run the gates (fmt, clippy -D warnings for `disk-atlas-lib` and `disk-atlas`, focused tests), then the hand-off.

```
NEXT: S5 (resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## S5: the OS-driver fallback (2026-12-18, done)

Built from the plan above. `fs/capabilities.rs`: `is_finished(caps)` (Browse and ReadData read at least `GeneratedImages`; a crate with a writer also needs Create/Rename/Remove/Overwrite at that level, "not applicable" is no gap) and `content_is_finished(Content)` (no description = not finished); tests. `state/sources.rs`: `through_windows` now also sends a volume the host mounted and names (`fs_name` not empty, not BitLocker-locked, no Disk Atlas unlock row) whose content is not finished through `read_through`; a finished format stays on the engine; the probe's "Unknown" takes the host's name (ReFS, FAT32, exFAT, UDF) via `swapped_format`. The Experimental features setting (`experimental.enabled`, off) keeps the engine for unfinished formats: `settings.rs` feeds an atomic (`set_engine_for_unfinished`) at load, set and reset, read once per disk scan, so it applies to disks opened afterwards. `Sources::read_by(id)` (Windows for the `through` vec, none for host drives, Disk Atlas otherwise) feeds a Properties volume row "Read by" = "Windows" / "Disk Atlas" (after Format). NTFS stays through Windows as W1 decided (recorded decision, unchanged).

Gates: fmt; clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas` all targets clean; `capabilities` tests (7) and the app's sources, properties and settings tests (163) pass. New tests: capabilities finished checks, `swapped_format`/`host_format_name`, the Reader words. The `through_windows` branch itself is not unit-tested: `VolumeEntry` is `#[non_exhaustive]`, so a test cannot build one outside the lib crate.

**Open.**
- unverified: the Properties "Read by" row on screen, dark and light, and a real ReFS or other host-only volume read through Windows (no screenshot taken; no ReFS volume here) -> hand-check
- missing: Linux and macOS have no host-mount lookup (`io::device::volumes()` is Windows only); the fallback does nothing there -> Z
- unverified: which formats the matrix calls finished decides what leaves the engine on a Windows-mounted disk (e.g. FAT/exFAT on a USB stick go through Windows if their write cells are below `GeneratedImages`); A1/Y4 owners should check the list on a real stick -> hand-check
- missing: a folder that only a background tab shows is not in the shell's list (one folder per window, the active tab's); a call for it opens it here as before, with the shell's 20 s wait -> Z
- unverified: the sidebar shows the opened folder's name as a row ("target folder", with the disk's size) above Local Disk when the app starts on a folder of X: (seen in `select-first.png`; not S's code) -> U1
- carried, unchanged from S4: explorer.exe /select limit, AutoPlay with a real device, uninstaller `--undo-integrations`, macOS default viewer (see the S4 entry)

```
NEXT: LANE-DONE
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```
