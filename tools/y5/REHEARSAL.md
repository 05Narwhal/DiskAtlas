# Y5 rehearsal (about 15 minutes, at the PC)

What it proves, with two tiny lanes and no Disk Atlas code: lane sessions start in Astera, a question reaches Julian's phone through the manager, a hand-off passes the gate, an elevated admin job runs, the lane waves (MaxLanes 1, lane U after T1) start U in the freed slot, and a killed manager session is recreated. Plan: `tools\y5\rehearsal.psd1` (`Name y5r`, data in `X:\disk-atlas-testing\y5-rehearsal`, sessions titled `y5r-t`, `y5r-u`, `y5r-manager`). The sessions read `tools\y5\rehearsal-plan.md`.

**Before you start:** every command below uses `tools\lanes-next` (the Astera tooling; `tools\lanes` is the old ordo copy, leave it alone). Open Astera and have the phone with Remote Control ready. Use a plain PowerShell window at the repo root, not an ordo pane.

## Steps

1. **Start.** `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes-next\start-all.ps1 -Plan tools\y5\rehearsal.psd1 -Fresh`
   - A UAC prompt: accept (it starts the elevated admin runner, hidden). A normal pwsh window titled `y5r-admin` opens (its view).
   - The console says lane U waits for T1. Lane T starts as Astera session `y5r-t`, then the manager `y5r-manager` (`/remote-control` is typed into it), then the hidden supervisor starts (`X:\disk-atlas-testing\y5-rehearsal\supervisor.log` shows `supervisor started`).
   - If a one-time notice dialog (such as "Autocompact now defaults...") sits in a session, press Enter in it once.
2. **Status.** `pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\rehearsal.psd1 -Status` shows `y5r-t` working T1 and `y5r-u` as `waiting: after T1`.
3. **The question.** T1 makes its worktree, writes one progress line, asks "did this question reach your phone?". You should get Claude's question notification on the phone (from the manager session) with `Yes (Recommended)` first. Answer Yes. T1 continues and sets `HANDOFF T2`.
4. **The hand-off.** In the log: `T1 passed its hand-off check`, then `leaving the session to start T2`, and a new `y5r-t` session for T2. `ctl -Status` now shows `y5r-u` as `waiting: slot` (T1 passed, but MaxLanes is 1 and T still runs).
5. **The admin job.** T2 asks for `rehearsal-admin.ps1`; the manager queues it; the runner runs it (watch the `y5r-admin` window). Check `X:\disk-atlas-testing\y5-rehearsal\admin.txt`: your user name, a time, `elevated: True`. The manager tells T2 the result; T2 sets `LANE-DONE`.
6. **U starts in the freed slot.** Within a poll after T's `LANE-DONE` the log has `lane-started U (slot free, after T1): U1` and a session `y5r-u` appears. It writes its line and sets `LANE-DONE`. All lanes are done and nothing else starts (the plan has no final unit).
7. **Manager recreated** (do it any time the manager is alive, for example before step 3). In Astera close the `y5r-manager` session, or type `/exit` in it. Within about 3 minutes the supervisor log says `manager not alive: recreated with the resume prompt` and a new `y5r-manager` session appears, reads the event ledger and arms the watch again; open questions are asked again. (A manager that is alive but idle with an event open for 10 minutes gets a nudge naming the event ids; that is not part of this quick run.)
8. **Supervisor watchdog** (optional). End the hidden pwsh whose id is in `supervisor.pid`; the manager reports `SUPERVISOR-DOWN` within about 10 minutes and runs `super.ps1`, or run `pwsh -File tools\lanes-next\super.ps1 -Plan tools\y5\rehearsal.psd1` yourself.

## Clean up

Run from the repo root in a normal PowerShell. This deletes only the rehearsal's own worktrees, branches and data folder:

```powershell
# sessions: send /exit to each (there is no close command), or close the tabs in Astera
foreach ($n in 't','u','manager') { pwsh -NoProfile -File tools\lanes-next\pane.ps1 -Plan tools\y5\rehearsal.psd1 -Pane $n -Send '/exit' }
# the hidden supervisor, and the admin runner (it ends after its current job)
Stop-Process -Id (Get-Content X:\disk-atlas-testing\y5-rehearsal\supervisor.pid) -ErrorAction SilentlyContinue
New-Item X:\disk-atlas-testing\y5-rehearsal\admin\stop -ItemType File -Force
# the worktrees and branches the lanes made
git worktree remove --force .worktrees\y5r-t
git worktree remove --force .worktrees\y5r-u
git branch -D y5r-t y5r-u
# the data folder (log, events, status, prompts, admin.txt), once the runner has stopped
Remove-Item X:\disk-atlas-testing\y5-rehearsal -Recurse -Force
# the active-plan pointer
Remove-Item "$env:LOCALAPPDATA\disk-atlas-lanes\active-plan.txt"
```

Nothing from the rehearsal is committed to `dev`. The `y5r-*` sessions stay listed (ended) in Astera until you archive them there.
