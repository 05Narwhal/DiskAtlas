# tools/lanes: running a plan's lanes on their own

Plan-agnostic tooling for parallel lane sessions in ordo panes, from Y3 on (written 2026-11-28; replaces the per-plan `tools/y1`, `tools/y2` scripts). Everything plan-specific is one file, `tools/<plan>/plan.psd1` (see `tools/y3/plan.psd1`).

## Who does what

| Piece | Where | Does |
|---|---|---|
| Lane sessions | panes `<plan>-<lane>` | Build units. Set `ordo status` (`WORKING <unit>`, `HANDOFF <next>`, `LANE-DONE`, `PAUSED <unit>`). Ask Julian through `ask.ps1`. |
| **Supervisor** `supervise.ps1` | pane `<plan>-super`, no model | Every 15 s: status, foregrounds, pane bottoms. **Fixes by itself**: hand-offs, `LANE-DONE`, the final unit, dead sessions (resume relaunch, at most 2 an hour per unit), API errors (`continue` after 30 s, 2 min, 5 min), usage limits (waits for the reset time, then `continue`), full context (`/compact`, then a resume relaunch), idle without hand-off (one nudge after 8 min), low memory (no launch under `MinFreeGB`), the manager's own death (relaunch). **Checks every hand-off** before acting on it (below). **Raises events** for the rest. State in `state.json`: restarts never skip or repeat anything. |
| **Manager** (the plan's `Manager.Model`: Sonnet low from Y4) | pane `<plan>-manager`, `manager.md` | Waits on Claude Code's **Monitor** over `watch.ps1` (no polling, no ending turns "to wait"). Relays Julian's events (AskUserQuestion only, which notifies his phone once; the lane's recommendation first, marked "(Recommended)"; answer delivered by `answer.ps1`), queues admin jobs (`admin-run.ps1`), fixes failure events with a short playbook, restarts the supervisor through `super.ps1` when `watch.ps1` reports it gone or hung, files lanes' direct messages as events, answers "what is left" from `answer.ps1 -Left`. |
| **Admin lane** `admin.ps1` + `admin-view.ps1` | runner: elevated and hidden (ordo panes cannot be elevated); view: pane `<plan>-admin`, no model | Runs the jobs the manager queues, one at a time with a timeout: scripts in the plan's `Admin.Allow` at once, anything else only after Julian answered its event "Run". Started by `start-all.ps1` with one UAC prompt; the pane shows it (state, queue, the running job's live output, its log) and tiles with the rest. |
| Julian | phone (Remote Control) or the panes | Answers questions, runs what only he can run (elevated scripts), gives commands to the manager. |

The supervisor and the manager watch each other: a dead manager pane is relaunched by the supervisor, a gone or hung supervisor (`SUPERVISOR-DOWN`: no process and no heartbeat for 2 min, or no heartbeat for 10 min) makes the manager run `super.ps1`. One supervisor per plan: a second one exits at start (a mutex and `supervisor.pid`).

## Stuck states and the manager's control (from 2026-12-13)

Y4 found lanes stuck on "usage limit" long after the reset, a LANE-DONE nobody acted on, and a supervisor that had died without a line in its log. What changed in `supervise.ps1`:
- **It cannot die silently**: each lane's turn is in a `try/catch` (`ERROR in lane ...` in the log; an event after 20 failing polls), a fatal error is logged with its line and stack (`FATAL`), and a normal exit logs `supervisor exiting`. `state.json` has a `.good` copy it falls back to. `watch.ps1` and `super.ps1` check that the pid is a PowerShell process (Windows reuses pids: a dead supervisor looked alive).
- **Waits are re-checked against the pane every poll**: a "usage limit" wait ends when the session runs again or the limit text is gone (then it types `continue` if idle); a reset time that already passed is tried at once and then backed off 5, 10 … 30 min instead of waiting a day.
- **Idle** (no running turn, no background shell, no open question, not cleared): nudge after 6 min quiet, a sharper nudge, then a `stopped` event with the fix commands, again every 4th nudge. An `ASK` status whose question was answered no longer hides an idle lane. A pane that stays `running`/`background` while its status says HANDOFF or LANE-DONE raises `stalled` after 10 min instead of waiting silently.
- **`/clear` is verified** (resent once if the pane did not change) and a failed `/exit` before a launch is retried with an interrupt, throttled to one try per 3 min.
- **`ctl.ps1`**: `-Status` shows what the supervisor thinks of every lane and why it waits; `-Do <command>` queues a command in `commands.jsonl` that the supervisor applies and logs (`commands.done.jsonl` has the result). See the header of `ctl.ps1` and manager.md "Controlling the supervisor".

## The admin lane (from 2026-12-01)

Elevated work (chkdsk on the queue, attaching VHDs, BitLocker test volumes) no longer waits for Julian to type it. A lane asks `ask.ps1 -Kind admin -Text "<why>" -Script tools/y3/check-ntfs.ps1 [-ScriptArgs ...]` (or `-Command "<command>"`); the manager runs `admin-run.ps1 -Event <id>`, which drops a job file into `<Data>\admin\jobs`; the runner `admin.ps1` takes it, shows its output live in its window, and writes `<Data>\admin\results\<job>.json` and `.log`; `watch.ps1` turns the result into an `ADMIN <job> ...` line, and the manager passes it to the lane.

- **From Y4**: `Allow` entries may be wildcards (`tools/y4/*.ps1`, `X:/disk-atlas-testing/y4-*/*.ps1`), and `Admin.Roots` names folders outside the repo whose `.ps1` files may be jobs (lanes' test folders). `ask.ps1` refuses elevated work sent as `run` (and "run … elevated" sent as a question or review) and points the lane at `-Kind admin`; the manager turns any that slip through into admin jobs. `answer.ps1` passes only the option Julian picked (checked against the event's options) and his own words (`-Notes`), refuses narration ("Julian: …") and a second answer to a closed event, and echoes `Q: … A: …`.
- **What runs without asking**: the plan's `Admin = @{ Allow = @(<repo-relative scripts under tools\>); TimeoutMin = N }`. A script argument that looks like a parameter (`-Force`) stays a parameter, every other one is a quoted literal. Anything else (another script, a free command) runs only when Julian answered its event "Run"; the runner itself checks `answers.jsonl` before running, so a job file alone is not enough. One job per event (a re-emitted event is not run twice).
- **Starting it**: `start-all.ps1` starts it elevated and hidden (UAC prompt, so Julian at the PC; `-NoAdmin` skips it) and opens the pane `<plan>-admin`, which runs `admin-view.ps1`: **S** starts the runner (UAC again), **V** starts it in a visible window, **X** stops it after its current job (a stop file). One runner per plan. Jobs come only from the folder, never from typed input. If it is down while jobs wait, `watch.ps1` raises `ADMIN-DOWN` once an hour and the manager pushes Julian; the jobs wait and run when it starts.
- **Isolation**: the runner shares no lock and no file with the unelevated tooling (a mutex or file made at high integrity could lock them out). It writes only `<Data>\admin\` (`admin.log`, `heartbeat.txt`, `admin.pid`, `results\`).
- **What this is and is not**: a guard against a model's mistake (a wrong command, a wrong disk), not a security boundary against code running as Julian, which could write the same files.

## The ordo main window (from 2026-12-01)

ordo sizes its main window from `ORDO_CENTER_W`/`ORDO_CENTER_H` (screen fractions read once, from the environment Windows Terminal started with) or, for a restored session, from the rect it saved, which can be a minimized window's 160x28. So the plan sets it instead: `Ordo = @{ CenterW = 660; CenterH = 300 }` (visible px), and `start-all.ps1` calls `Set-OrdoCenter` (lanes.psm1) at its start and again once every pane is open; ordo follows a moved main window and re-tiles the panes around it. ordo places the panes itself (`ordo spawn` takes no position), so with many panes its tiling can still stack one behind another: drag it, or close and reopen ordo's layout from its main window.

## The supervisor's screen (from 2026-12-01)

The supervisor pane shows a terminal UI (`tui.ps1`, redrawn every second on the alternate screen): a header (uptime, next poll, free RAM, what waits on Julian and on the manager), the log scrolling at the top, and at the bottom the plan's progress bar, one bar per lane and one for the final unit (solid = units with a progress entry, dim = the unit in progress; ✓/●/· unit chips when the pane is wide enough; the lane's state: working and for how long, usage-limit countdown, held for Julian, hand-off, done), and the admin lane's state. A unit counts as done once its progress entry exists (`Get-DoneUnits`, both checkouts). `-Plain`, `-DryRun`, `-Once` or a redirected output give the old plain lines; `supervise.ps1 -Plan ... -Render [-Width 120 -Height 34]` draws one frame from the files (no ordo needed). Three failed frames in a row fall back to plain lines; the supervisor goes on either way.

## The hand-off check (from 2026-11-29)

Y2 lost work two ways: units handed off with spec'd work left in their notes ("not done", "not driven", a contrast under target), and the manager relayed "done" without looking. Now the supervisor checks each `HANDOFF` and `LANE-DONE` before it acts (`Test-HandOff` in `supervise.ps1`, `Test-UnitGate` in `lanes.psm1`):

1. The session's turn has ended (not running, no prompt, no background task).
2. `LANE-DONE` only: no question of Julian's from that pane is still open (its `/clear` would lose the answer). At a `HANDOFF` the open questions go into the next unit's prompt instead.
3. The lane branch is on `DevBranch` (for the last final unit: every lane branch). If not, the lane is told once; after 15 min Julian gets Wait / Proceed anyway.
4. The unit's progress entry (`## ` heading naming the unit) has an **Open block**: `**Open.** none`, or items `- missing|unverified: <what> -> <owner>`. `missing` may go only to a later unit or to `Julian <event id>`; `unverified` also to `Z` and the plan's `GateOwners` (`hand-check`, `chkdsk`). "none" while the note says not done, not driven, pending, under a target, a guess and the like is caught too. A missing entry or block: the lane is told. A bad item: Julian gets a gate event with Fix now / Move to <unit> / Accept as is, and the hand-off waits.
5. Passed: each owned item goes into `open-items.jsonl`, and `launch.ps1` puts it into its owner's prompt ("Carried to you…"); the first final unit also gets every `GateOwners` item.

Other fixes from Y2: a unit that hands off to itself (`HANDOFF U3` from U3, a part 2) is relaunched (launch.ps1 sets `WORKING <unit>` itself, so a later HANDOFF is the new session's); a lane that works again after `LANE-DONE` is reopened and checked again; the heartbeat is written during the 90 s `/exit` wait; an answer carries its question (`[Julian via manager, re <id>: "<question>"] <answer>`).

**The final check.** At the last final unit's `LANE-DONE`, after the checks above in strict form (Open items only to `GateOwners` or Julian), the supervisor writes `final-check.md` in the run data (every lane branch, every carried item with its trail, open events) and raises one `review` event for Julian with the counts. The plan is done when he answers it "Done".

## Files

`lanes.psm1` (shared functions, the gate), `launch.ps1` (one session: lane unit, `-Resume`, final unit `Z`, manager `M`, supervisor `S!`), `start-all.ps1` (opens every pane), `supervise.ps1`, `super.ps1` (the manager's "make sure the supervisor runs"), `watch.ps1` (the Monitor stream), `ask.ps1` (lanes ask; the manager files for a lane with `-Pane`), `answer.ps1` (the manager answers, resolves, shows, lists open events, `-Left`), `admin.ps1` (the elevated runner), `admin-view.ps1` (its ordo pane), `admin-run.ps1` (the manager queues an admin job; `-Status`), `tui.ps1` (the supervisor's screen), `patterns.psd1` (what a pane bottom means: tune it when a state is missed), `manager.md`, `reset-ordo.ps1`.

Run data (per plan, `Data` in the plan): `supervisor.log`, `events.jsonl`, `answers.jsonl` (an event is open until it has a line here), `delivered.txt`, `state.json`, `heartbeat.txt`, `supervisor.pid`, `open-items.jsonl` (the gate's ledger: items carried, units passed), `final-check.md`.

## Event kinds

| Kind | From | Handled by |
|---|---|---|
| `question`, `decide`, `review`, `run` | a lane's `ask.ps1`, or a raw `ordo status "ASK …"` | Julian (the manager relays, never answers) |
| `admin` | a lane's `ask.ps1 -Kind admin`, or `admin-run.ps1` for a command not allowlisted | the manager queues it; Julian answers "Run" / "Refuse" when it is not allowlisted |
| `permission` | a permission prompt seen in a lane pane | Julian (answer = the option number, typed into the pane) |
| `decide` with a `gate` field | the supervisor's hand-off check | Julian (Fix now / Move / Accept, or Wait / Proceed anyway); a lifting answer is not typed into the lane |
| `failure`, `stalled`, `stopped` | the supervisor | the manager (two tries), then Julian |
| `info` | the supervisor (usage limit, low memory, ordo down) | a push when marked `[push]`; closes itself |

## Writing a plan (Y4 and later)

1. Copy `tools/y3/plan.psd1` to `tools/<plan>/plan.psd1`; change `Name`, `Title`, `Data`, `PlanDoc`, `Progress`, `LaneOrder`, `Lanes`, `Final`, `Effort`, `Prompts` (keep the `{placeholders}`), `OpusUnits`, `Admin.Allow` (the plan's elevated scripts), and `GateOwners` / `DevBranch` / `Ordo` if they differ.
   The plan document's final unit (Z) must resolve the carried items and end with an Open block whose items go only to `GateOwners` or Julian (y3-lanes.md "The final check").
2. Copy the two wrappers `tools/y3/launch-lane.ps1` and `start-all.ps1` (they only name the plan file).
3. In the plan document, paste the **lane rules** below into its "Rules for every session".
4. Start: `ordo new --name <plan>-manager --cwd <repo>`, then in that pane `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\<plan>\start-all.ps1 -Fresh`. Resume some lanes: `-Units N3,A4`. **Continue after a usage limit, crash or ordo reset: `start-all.ps1 -Resume`** (each lane restarts at its first unit without a progress entry, with the resume prompt; `-Fresh` and `-Resume` exclude each other).
5. Before starting, a dry run shows what the supervisor would do right now: `pwsh -File tools\lanes\supervise.ps1 -Plan tools\<plan>\plan.psd1 -DryRun -Once` (from inside an ordo pane, so pane reads work).

## Lane rules to paste into a plan

- **Status**: first thing, `ordo status "WORKING <unit>"`; the very last action, `ordo status "HANDOFF <next unit>"` or `"LANE-DONE"`. Nothing after it. Never `/clear` or start sessions yourself.
- **Julian, mid-work**: anything only Julian can answer, look at or run goes through `& "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question|decide|review|run -Text "<one self-contained line>" [-Options "A|B|C"] -Recommend "<your answer>" -Because "<why, a few words>" [-Blocking]`. **Every question and decide carries your recommendation** (settle it with the advisor first): Julian sees it marked "(Recommended)" and answers once. Not blocked: go on with other work. Blocked: `-Blocking`, then end your turn. The answer arrives as a message `[Julian via manager, re <id>] …`; after a blocking one set `ordo status "WORKING <unit>"` again. **Never `PushNotification` yourself**, not even at the end of a unit (the manager's question is his only notification), and never wait in a loop.
- **Elevated work** (chkdsk on the queue, VHDs, BitLocker volumes): `& "$env:DISK_ATLAS_LANES\ask.ps1" -Kind admin -Text "<why>" -Script tools/<plan>/<script>.ps1 [-ScriptArgs "-Force"]` (or `-Command "<command>"`, which always needs Julian). The manager queues it for the admin runner; the result arrives as `[manager] admin job … finished: exit <n>, log <path>`. Go on with other work meanwhile.
- **Messages you may get**: `[supervisor] …` (you ended a turn without a hand-off, or an error was retried: do what it says), `[manager] …` (a fix or a broadcast), `[Julian via manager] …` (Julian's word). A prompt that starts with "The previous session of unit X ended without a hand-off" is a resume: git status and the progress file first.
- **Long steps**: run long builds and tests in the background or with a timeout; the supervisor treats a step with no visible change for 45 min as stalled.
- **The Open block**: your unit's progress entry (a `## ` heading naming the unit) ends with `**Open.** none` or with items `- missing: <what> -> <later unit | Julian <id>>` and `- unverified: <what> -> <later unit | Z | hand-check | ...>`. `missing` work never goes to Z or the hand-check list. The supervisor checks it, and that your branch is on dev, before it acts on your status; a fail holds the hand-off and you get told or Julian decides. Items carried to you arrive in your prompt: finish each, or list it again.
- **Never message the manager or another pane yourself**; `ask.ps1` only. A question open at your `LANE-DONE` holds it until Julian answers.
- **More work after `LANE-DONE`**: `ordo status "WORKING <unit>"` first, a new progress entry with its Open block, `LANE-DONE` again at the end.
