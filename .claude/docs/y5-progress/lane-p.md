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
