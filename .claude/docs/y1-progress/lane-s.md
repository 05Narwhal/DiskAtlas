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
