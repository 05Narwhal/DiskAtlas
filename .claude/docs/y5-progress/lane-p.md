# Lane P progress (Y6 lane I: index, freeze, memory; branch `y6-i-index`)

## IX1: the freeze recorder (done, 2026-12-24, two sessions)

Row I1 of `.claude/docs/y6/lane-i.md`. Both "Done when" points hold: a forced stall leaves a readable record, and the recorder's own cost is measured.

**Built.**
- `crates/app/src/recorder.rs` and `recorder/figures.rs`: a `freeze-recorder` thread samples once a second into a 10-minute ring (app CPU, private memory, working set, read and written bytes, system CPU, free RAM, commit, UI beat age, running jobs). A gap of 4 s or more on the awake-time clock (sleep does not count) writes `freeze-<UTC time>-<pid>.txt` to the log folder, at most one write per 10 s, stalls within 60 s in one record, 50 records kept. Started in `main.rs` next to `watchdog::start`.
- `disk_atlas_lib::jobs` (new): atomic counters for index build, refresh, save, service mirror, size read, size table, size save, transfer, thumbnail, storage scan; guards at those places. `watchdog::beat_age_ms` added.
- App `windows-sys` features `Win32_System_ProcessStatus` and `Win32_System_SystemInformation` (no new dependency).
- Advisor (the commit-time call for `unsafe`): the `unsafe` code is sound, and its four fixes are in.

**Forced stall** (2026-12-24, debug build with `test-driver`, scratch profile, cloaked window, `X:\disk-atlas-testing\y5-p\forced-stall.ps1`: it suspends the app's process for 9 s). No record before the stall, one after it (5,838 bytes, 40 rows, one a second). The `LATE` row: gap 9,914 ms, UI beat age 9,027 ms, private 162 MB, free 8,138 MB, commit 104,646 of 119,318 MB, jobs `index-build, size-read x4`. Reads reach 1,221 KB in a sample and writes 4 KB (9 KB over the whole record), so both IO columns carry real figures. The log has one `freeze recorder: the timer woke late` line with the record's path.

**Cost.** `cost_of_a_sample` (ignored test, 100,000 samples, debug build, other lanes building): 75 us CPU and 496 us wall per sample, one sample a second; a record of a full ring is 65 KB and takes 3.7 ms to format; the ring is 106 KB of memory. The record header's own-CPU line is not the measurement (`GetThreadTimes` is too coarse; it reads 0 ms).

**Tests** (after rebasing on `dev` at `62f3810a`): `cargo test -p disk-atlas -p disk-atlas-lib -- recorder jobs:: watchdog` 9 passed, 1 ignored (the timing); clippy `--all-targets --all-features -D warnings` for both crates, clippy `-p disk-atlas-lib --lib` with no features, and `cargo fmt --all --check` pass. The two `figures` tests also pass on Linux (WSL, `rustc --test` on `figures.rs` alone).

**Known limit.** macOS records have the timer and the jobs only, no CPU, disk or memory figures. The row names no platform, the freeze is on a Windows PC, and nothing here can compile or run the macOS calls.

**For IX2.** A fresh scratch profile starts indexing the real drives at once (jobs `index-build`, about 2 to 3 cores in a debug build), which gives a reproduction without touching the real settings. The record's `write_KB` is per sample and includes files, pipes and network, so tracing writes per file still needs a second tool.

**Open.**
- unverified: a record from a real stall, not a suspended process (whether the thread gets to run and write during a PC-wide freeze) -> Z
- unverified: the recorder inside the running app on Linux (only the `figures` tests ran there) -> Z
- unverified: the recorder compiles and runs on macOS -> Z

NEXT: IX2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## IX2: find the cause (2026-12-24)

Row I2 of `.claude/docs/y6/lane-i.md`. No product code changed. **The cause of the writes is proven. The cause of the PC-wide freeze is not.**

**How.** The reproduction was Julian's own running release build (of 14 December; the save and refresh cadence code is unchanged since), with its two real indexes while lane builds ran, measured read-only. No second instance: commit was already 102 of 116 GB. Scripts in `X:\disk-atlas-testing\y5-p\`.

### Writes: cause proven

The app rewrites three whole files every 5 minutes (`measure-writes.ps1`, process write counter against the files replaced):

| File | Size | Written by |
|---|---|---|
| C: index (`.idx` + `.dict`), 8.7M entries | 609 MB | `save_now`, `index_store.rs` |
| X: index, 5.8M entries | 338 MB | the same |
| one folder-size table (`sizes\*.dsz`) | 33 MB | `saved_sizes.rs` `save_at` |

- 11:10 to 11:32: 3,770 MiB, 10.0 GiB/h; the write bursts match these files' sizes, about 1 MiB over. A second run, 11:34 to 11:40: 966 of 966 MiB in files.
- Since that process started (37 h): 330 GiB written, 1 GiB read. Julian's 81.7 GB in 14 h fits inside this cadence.
- Any successful refresh marks an index unsaved, so a drive with any change is rewritten whole every 5 minutes.
- **The folder-size table is a second writer the plan did not name.** Busy drive: every 5 minutes (about 400 MB/h at 33 MB, above IX4's whole budget). Changes that only trickle: as often as every 60 s (`MIN_GAP`). The largest table on disk is 121 MB.
- Also measured: CPU 25 to 29 % of one core; private memory swings from 1.5 GB to 2.9 to 3.3 GB at each refresh (old and new index side by side); peak commit since start 4.0 GB.

### Freeze: not shown to be the index

About 19 December (log and event log, local time):
- The C: drive's refreshes (not X:) had one 253 s gap around 21:53 to 21:56, and the last logged one ended at 21:58:12. X: went on every 70 s until the log ends at 22:06:42. `wmux.exe` crashed at 22:08:18 (0xc0000409). Saves go to C:.
- A gap like that is ordinary: the log has gaps over 150 s on 21, 23 and 24 December too (up to 888 s). Refresh starts are not logged, so a slow refresh and a quiet one look alike.
- Ruled out for that evening: a crash reboot (no 41 or 6008), a Windows low-memory warning (no Resource-Exhaustion event in December), disk or StorPort errors before 22:40 (the event 51 burst at 22:47 to 22:55 is after the log ends, on detaching test VHDs).
- **Argus history not read:** its source is not on this PC (only the installed binaries), so the format is not documented here.
- The index alone has not been shown to freeze the PC: it has been writing at this rate for days.

**A stronger candidate, found on the way:** `System` (PID 4) holds 4.69M of the machine's 5.07M handles, and kernel pool is 10 GB nonpaged + 17.5 GB paged (tags: `File`, `IoNm`, `FMfn`, and `WCri`/`WCsc`/`WCfc`/`WCss` of `wcifs.sys`, about 4.9M file objects each). Booted 21 December, so it says nothing about 19 December by itself. Disk Atlas has not been shown to cause it: creating, reading, listing and stat-ing 20,000 files on C: and X: left no new `System` handle (`handle-leak-probe.ps1`), and the count stayed flat (within 400) from 11:13 to 11:32 while the app refreshed and saved. At 11:32 the machine ran critically low on memory (Claude Code stopped two idle background shells), with 3.3 GB RAM free and 97.6 of 120 GB committed; Disk Atlas held 1.7 to 3 GB of that.

### For IX3 to IX5

- A refresh is not "3 changed folders": it lists about 105 to 180 folders on C: (4,200 to 7,000 an hour), and 2 to 180 on X: (up to 10,000 an hour).
- IX4 must cover the folder-size table too, or "under 100 MB an hour" cannot hold. `lane-i.md` says so now.
- IX6 repeats this with `measure-writes.ps1 -ProcessId <pid> -DataDir <that profile's DiskAtlas folder> -Minutes 35`.

**Open.**
- BLOCKING: may IX3 start without a proven freeze cause? (question `e1224111155cf5`) -> IX3
- DEFERRED: the folder-size table's whole rewrites -> IX4
- DEFERRED: which files `System` holds open, and which driver opened them -> IX3. Admin job `e1224113401bf0` had not run at hand-off (11:48). At the start of IX3 read `X:\disk-atlas-testing\y5-p\system-handles-report.txt` (the part from `--- handle64 -s -p 4`) and add the finding here. The first run listed no handles (`handle64` output not captured).
- ACCEPTED: the 19 December Argus history is unread -> its format is not documented on this PC
- ACCEPTED: no controlled reproduction on a second instance -> the running app is the same load on real drives, and a second one risked the PC's memory

**Question `e1224111155cf5` answered (Julian, 2026-12-24): "Go ahead with IX3".** IX3 may start; the BLOCKING line above is resolved. No other time for the freeze was given.

NEXT: IX3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

