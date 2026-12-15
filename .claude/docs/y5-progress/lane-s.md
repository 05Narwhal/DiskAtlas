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
