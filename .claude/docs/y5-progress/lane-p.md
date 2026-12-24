# Lane P progress (Y6 lane I: index, freeze, memory; branch `y6-i-index`)

## Not finished: the freeze recorder, first session (2026-12-24, ended by the account's usage limit)

Unit IX1 (row I1 of `.claude/docs/y6/lane-i.md`) is **built and committed, not yet accepted**: the forced-stall run is left. The heading avoids the unit id so the supervisor does not count the unit as done.

**Done.**
- `crates/app/src/recorder.rs` and `recorder/figures.rs`: a `freeze-recorder` thread samples once a second into a 10-minute ring (app CPU, private memory, working set, read and written bytes, system CPU, free RAM, commit, UI beat age, running jobs). A gap of 4 s or more on the awake-time clock (sleep does not count) writes `freeze-<UTC time>-<pid>.txt` to the log folder, at most one write per 10 s, stalls within 60 s in one record, 50 records kept. Windows and Linux figures; elsewhere only timer and jobs. Started in `main.rs` next to `watchdog::start`.
- `disk_atlas_lib::jobs` (new): atomic counters for index build, refresh, save, service mirror, size read, size table, size save, transfer, thumbnail, storage scan; guards at those places. `watchdog::beat_age_ms` added.
- App `windows-sys` features `Win32_System_ProcessStatus` and `Win32_System_SystemInformation` (no new dependency).
- Advisor (the commit-time call for `unsafe`): the `unsafe` code is sound; its four fixes are in (the build guard moved to `start_build` so the service path counts; dictionary writes counted; pid in the record name; 50 records, not 10). Do not call the advisor again unless the stall run fails twice.

**Measured.** Cost of a sample, `cost_of_a_sample` (ignored test, 100,000 samples, **debug build**, other lanes building): 75 us CPU, 496 us wall; a record of a full ring is 65 KB and takes 3.7 ms to format; the ring is 106 KB of memory. The first version used `GetPerformanceInfo` and cost 429 us CPU; `GlobalMemoryStatusEx` replaced it. Do not quote the record header's own-CPU line as the measurement (`GetThreadTimes` is too coarse).

**Tests.** Before the four fixes: 8 recorder and watchdog tests and the `jobs` test pass (`cargo test -p disk-atlas -p disk-atlas-lib -- recorder jobs:: watchdog`). After the fixes: clippy `--all-targets --all-features -D warnings` and fmt pass for both crates; **the tests were not rerun**. The two `figures` tests also pass on Linux (WSL, `rustc --test` on `figures.rs` alone).

**Next (only this).**
1. Rerun the focused tests (command above).
2. `cargo build -p disk-atlas --features test-driver` (the exe in `target` may predate the four fixes).
3. Run `pwsh -File X:\disk-atlas-testing\y5-p\forced-stall.ps1 -Exe <worktree>\target\debug\disk-atlas.exe` in the foreground. It uses the scratch profile `X:\disk-atlas-testing\profiles\y5-p`, a cloaked window (no focus taken; notes in commit `817d69c6`) and suspends only its own process. Check free memory first: a fresh profile may index the real drives. Accept only if the record file has a LATE row of about 9 to 10 s with sensible rows before it. Then check the process is gone and delete the profile.
4. Add the result to this entry, rebase on `dev`, fast-forward `dev`, delete the worktree's `target` if nothing else needs it, hand off `NEXT: IX2`.

**Notes.** Memory is short with several lanes building: background commands were killed twice; run cargo in the foreground with `-j 2`. `Cargo.lock` shows an `md-5` line that is another lane's (`atlas-hfsplus`): leave it out of the commit.

**Open.**
- unverified: a forced stall leaves a readable record in the running app -> P (IX1, next session)
- missing: macOS records have no CPU, disk or memory figures, only the timer and the jobs -> Z
