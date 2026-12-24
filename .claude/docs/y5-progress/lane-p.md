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
- ACCEPTED: the freeze cause is not proven -> Julian approved IX3 anyway (question `e1224111155cf5`, 2026-12-24: "Go ahead with IX3"); the IX1 recorder is there for the next stall
- DEFERRED: the folder-size table's whole rewrites -> IX4
- DEFERRED: which files `System` holds open, and which driver opened them -> IX3. Admin job `e1224113401bf0` had not run at hand-off (11:48). At the start of IX3 read `X:\disk-atlas-testing\y5-p\system-handles-report.txt` (the part from `--- handle64 -s -p 4`) and add the finding here. The first run listed no handles (`handle64` output not captured).
- ACCEPTED: the 19 December Argus history is unread -> its format is not documented on this PC
- ACCEPTED: no controlled reproduction on a second instance -> the running app is the same load on real drives, and a second one risked the PC's memory

IX3 may start. Julian gave no other time for the freeze.

NEXT: IX3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## IX3: the saved index updated in place, engine side (2026-12-24)

Row I3 of `.claude/docs/y6/lane-i.md`. Engine only: no file under `crates/app` changed, so the app still writes whole files until IX4. The first start of a build with this change rebuilds each saved index once (format 2 to 3).

**Built.**
- `search/persist.rs`, format 3: an 88-byte header (new: a random `generation` per base), the sections as before, then the change log. `save`, `load`, `load_by_id` and `saved_entries` keep their signatures. New: `save_journaled`, `load_journaled`, `load_by_id_journaled`.
- `search/journal.rs` (new): records of delete, change and insert over stable handles (no node ids logged), each with a sequence number and an FNV-1a check chained from the base's generation. `Journal::push(old, new)` diffs two indexes into one record, `append_to(file)` writes what is pending (and drops a torn tail first), `wants_merge()` is true past max(4 MiB, a quarter of the base).
- The first incomplete, out-of-sequence or wrong-check record ends the log. A record whose check holds and whose operations do not is `Corrupt`; the flag, parent and `verify` rules run again on the result.
- `push` refuses (`Unsupported`) an `old` other than the exact index it describes, another volume, and indexes with real node ids (HFS and other volume indexes): those take a full save.

**Done-when.** Cut at every byte after the base: each cut loads the state of the last whole record (`a_write_cut_anywhere_loads_the_last_whole_record`). Zeros appended and a damaged byte too. Crafted records with right checks, a base out of pre-order, 200,000 nested inserted folders and 3,000 random bodies: errors, no panic.

**Fuzz.** `search_index_load` had not compiled since `08b32f97` (`order_hits` gained an argument); fixed. With a new seed that carries a log it ran about 2.5 million executions (coverage 2,243) with no crash, until the harness stopped it for low memory after about 340 of 420 s. A replay of the corpus shows `journal::replay` and `Edits::emit` reached. Under `cfg(fuzzing)` any record check passes. It ran from a WSL copy with the `X:/` crate paths rewritten (`X:\disk-atlas-testing\y5-p\fuzz-wsl.sh`; its seeds were deleted, so write them again with `write_fuzz_seeds` first).

**Left on disk.** The WSL fuzz folder and the seeds are deleted. The worktree's `target` (14 GB) stays for IX4 (a first build here takes over 12 minutes).

**Measured** (release, `change_log_timings`, 2,000,000 entries, 116 MiB base, other lanes running):

| | |
|---|---|
| record for about 100 / 1,000 / 10,000 files touched | 3 KB / 30 KB / 298 KB |
| `append_to` | under 6 ms |
| `push` (one thread, walks the whole index) | 0.33 to 0.48 s |
| load without a log / with three records | 0.34 s / 0.54 s |

**Gates** (run before the rebase; the engine commit is now `9b62d570`, and the search tests passed again, 161, on `dev` at `a52d0718`): `cargo test -p disk-atlas-lib --lib search::` 161 passed, 11 ignored; clippy `-p disk-atlas-lib` with `--all-targets --all-features -D warnings` and `--lib` with no features clean; `cargo fmt --all --check` passes. The app, with no file of its own changed: `cargo test -p disk-atlas state::search::` 27 passed.

**For IX4.**
- `push` needs the old index, so call it when a refresh installs the new one (both are in hand); holding the old one until the next save would keep a second index in memory. `append_to` at the save cadence. On any error, do a full save.
- One journal per file, saves in turn: `save_now`'s tasks are detached.
- `.dict` is rewritten on every save today (`save_dicts`); write it only with a new base. It holds value strings and counts, no entry numbers, so a log does not break it; its counts lag until the next base.
- Carry the `Journal` with the index from `load_by_id_journaled` on: `with_identity` keeps the arrays, so the journal still matches. Host identities have a fixed `change`, so `push` accepts a refreshed index.
- A merge rewrites the whole base (609 MB for C:), which alone passes 100 MB in the hour it runs. When to merge needs a rule; `wants_merge` is only the size test.
- `save_to_cache` does not sync before its rename.
- The folder-size table (`state/saved_sizes.rs`) is still rewritten whole.
- Lane Y (EJ2) is changing `state/index_service.rs` and hooks in `index_store.rs` on `y6-e-eject`: rebase on its commit once on `dev`, keep edits there small (manager, 2026-12-24).

**For IX5.** `push` costs about 0.4 s at 2M entries, so likely 1.5 to 2 s at C:'s 8.7M (extrapolated, not measured), on every refresh that IX4 logs. IX5 knows which folders changed: feed the log from that and drop the walk. Loading with a log rebuilds the arrays entry by entry (+0.2 s at 2M).

**`System`'s handles** (admin job `20261224-115037-c8d`, `X:\disk-atlas-testing\y5-p\system-handles-report.txt`, 11:51): 4,837,417 handles, 4,825,162 of them `File`. `handle64 -p 4` lists no named file handle, so neither the files nor the driver is identified. Filters loaded include `wcifs` (C: and X:). Correction to IX2: the count was not flat over the whole morning; it was 4,693,387 at 11:19:56 and 4,837,417 at 11:51, and what added the 144,000 is unknown.

**Open.**
- missing: the app saves, loads and quits through the change log -> IX4
- missing: the folder-size table is not rewritten whole -> IX4
- unverified: two running copies of the app appending to one file (no lock; the tail check refuses the usual cases) -> IX4
- unverified: push and load-with-log times at the real sizes (8.7M and 5.8M) -> IX6
- unverified: the cause of the PC-wide freeze (Julian approved IX3 anyway, question e1224111155cf5) -> IX6
- unverified: which files System holds open, which driver opened them and what makes the count grow -> IX6
- unverified: the 19 December Argus history (its format is not documented on this PC) -> Z
- unverified: a controlled reproduction on a second instance -> IX6
- unverified: the other fuzz targets still compile (one had not, and nothing here builds them on Windows) -> Z

NEXT: IX4
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## IX4: the app saves, loads and quits through the change log (done, 2026-12-24)

Row I4 of `.claude/docs/y6/lane-i.md`. Lane P's last unit: Julian is closing Y5, and IX5 and IX6 run in Y6's new setup (manager, 2026-12-24). Commits `965e83ba`, `7384fb68`, `b8d6de23`, rebased on `dev` at `b6a5b353`.

**Built.**
- `state/index_save.rs` (new): one `SavedIndex` per source. `load` reads base and log, `push` records what a refresh changed, `save` appends, `flush` appends at quit and never writes a base. A new base is written for a new index, or once the log passes max(4 MiB, a quarter of the base), at most once an hour. `index/writer.lock` lets one running copy write.
- `search.rs`, `index_store.rs`: start, refresh, `save_now` and quit go through it. A base is synced before its rename. `.dict` is written only with a base.
- `sizes.rs`, `saved_sizes.rs`: a folder-size table is written at most 16 MiB an hour per drive, judged by the file's age, under the low-priority guard.
- Engine: `Journal::describes`.

**Measured** (dev build at `opt-level = 3` with `test-driver`, scratch profile, the real drives read, `rustc` running in 95 % of the samples; `X:\disk-atlas-testing\y5-p\measure-ix4.ps1`, results in `writes-ix4\`):

| | |
|---|---|
| written in 60 min (process write counter; files account for 99.9 %) | **37 MB** (IX2: about 10 GiB an hour) |
| of it: one folder-size table (33 MB, once) / X: log (12 appends) / C: log (12) | 31.5 / 4.5 / 0.5 MB |
| restart after a hard kill: C: (594 MB, base and log) / X: (341 MB) loaded | 1.4 to 2.2 s / 0.85 to 1.3 s, no full scan |
| after that restart: the compare of the whole drive, C: / X: | 561 s (413 folders) / 37 to 81 s, then appends |
| quit with changes pending | appended within 10 ms, gone in 0.2 s |
| CPU / private memory in the hour | 42 % of one core / 1.5 to 3.4 GB |

No base was written after the first ones, and the log holds no dropped-log, failed-save or panic line.

**Decisions** (also in `lane-i.md`).
- The folder-size table is still written whole, only less often. Its numbers fill the columns until the walk after the start has corrected them. A change log for it was not built.
- A log that cannot be used also waits for the hourly base, so a fault cannot turn into constant whole writes.
- A second running copy reads the saved indexes and writes none.

**What the 37 MB does not cover.** The scratch profile had one size table. Julian's has four (115, 32, 31, 28 MB): up to 64 MiB an hour on average, and the hour that writes the 115 MB one passes 100 MB alone (about one hour in seven on a busy drive). An hour with a new base writes about 600 MB (C:) or 340 MB (X:). A base is due when a log reaches 148 MB (C:) or 85 MB (X:); at the measured 0.5 to 4.5 MB an hour that is many hours to days.

**Gates** (on `dev` at `b6a5b353`): app tests `state::index_ state::search:: state::saved_sizes state::sizes` 85 passed; `cargo test -p disk-atlas-lib --lib search::` 161 passed, 11 ignored; clippy `-p disk-atlas -p disk-atlas-lib --all-targets --all-features -D warnings` and `-p disk-atlas-lib --lib` with no features clean; `cargo fmt --all --check` passes. Once, with the PC saturated, 9 `state::sizes::tests::live` tests timed out together; the same set passed before and after, and the 12 live tests pass alone in 2 s.

**Seen on the way.**
- With the resident process running, closing the window does not end the app (that is the resident mode). A script quits an instance by posting `RESIDENT_QUIT` to the `DiskAtlasResident` window **of its own process id**: Julian's running app has a window of the same class.
- A second launch right after a hard kill hands over to the dying process and exits.
- Three other lanes' `rustc` took about 18 GB and left 4 GB of commit free for a while; Claude Code stopped two idle waiters of mine for memory.

**Left on disk.** The worktree's `target` (32 GB), the scratch profile, the test build and the screenshots are deleted. Scripts, traces and summaries stay in `X:\disk-atlas-testing\y5-p\`.

**Open.**
- missing: the folder-size table is not rewritten whole (still whole, paced; see above) -> IX6
- unverified: under 100 MB an hour with the real profile's four size tables, and in an hour that writes a new base -> IX6
- unverified: a quiet PC writes close to nothing (this PC was never quiet) -> IX6
- unverified: a new base merged from a long log in the running app (only the unit test ran it) -> IX6
- unverified: the save at Windows shutdown or sign-out -> IX6
- unverified: C: has no live refresh of its old entries for the 9 minutes its compare runs after a start; not measured before this change -> IX5
- unverified: `push` walks the whole index on every refresh; its share of the CPU is not measured (load times are now, above) -> IX5
- unverified: the change on Linux and macOS -> Z

NEXT: none (lane P is done; IX5 and IX6 are in Y6's new setup)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
