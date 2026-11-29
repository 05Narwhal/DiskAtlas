# tools/lanes: running a plan's lanes on their own

Plan-agnostic tooling for parallel lane sessions in ordo panes, from Y3 on (written 2026-11-28; replaces the per-plan `tools/y1`, `tools/y2` scripts). Everything plan-specific is one file, `tools/<plan>/plan.psd1` (see `tools/y3/plan.psd1`).

## Who does what

| Piece | Where | Does |
|---|---|---|
| Lane sessions | panes `<plan>-<lane>` | Build units. Set `ordo status` (`WORKING <unit>`, `HANDOFF <next>`, `LANE-DONE`, `PAUSED <unit>`). Ask Julian through `ask.ps1`. |
| **Supervisor** `supervise.ps1` | pane `<plan>-super`, no model | Every 15 s: status, foregrounds, pane bottoms. **Fixes by itself**: hand-offs, `LANE-DONE`, the final unit, dead sessions (resume relaunch, at most 2 an hour per unit), API errors (`continue` after 30 s, 2 min, 5 min), usage limits (waits for the reset time, then `continue`), full context (`/compact`, then a resume relaunch), idle without hand-off (one nudge after 8 min), low memory (no launch under `MinFreeGB`), the manager's own death (relaunch). **Checks every hand-off** before acting on it (below). **Raises events** for the rest. State in `state.json`: restarts never skip or repeat anything. |
| **Manager** (Haiku) | pane `<plan>-manager`, `manager.md` | Waits on Claude Code's **Monitor** over `watch.ps1` (no polling, no ending turns "to wait"). Relays Julian's events (push + AskUserQuestion, answer delivered by `answer.ps1`), fixes failure events with a short playbook, restarts the supervisor through `super.ps1` when `watch.ps1` reports it gone or hung, files lanes' direct messages as events, answers "what is left" from `answer.ps1 -Left`. |
| Julian | phone (Remote Control) or the panes | Answers questions, runs what only he can run (elevated scripts), gives commands to the manager. |

The supervisor and the manager watch each other: a dead manager pane is relaunched by the supervisor, a gone or hung supervisor (`SUPERVISOR-DOWN`: no process and no heartbeat for 2 min, or no heartbeat for 10 min) makes the manager run `super.ps1`. One supervisor per plan: a second one exits at start (a mutex and `supervisor.pid`).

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

`lanes.psm1` (shared functions, the gate), `launch.ps1` (one session: lane unit, `-Resume`, final unit `Z`, manager `M`, supervisor `S!`), `start-all.ps1` (opens every pane), `supervise.ps1`, `super.ps1` (the manager's "make sure the supervisor runs"), `watch.ps1` (the Monitor stream), `ask.ps1` (lanes ask; the manager files for a lane with `-Pane`), `answer.ps1` (the manager answers, resolves, shows, lists open events, `-Left`), `patterns.psd1` (what a pane bottom means: tune it when a state is missed), `manager.md`, `reset-ordo.ps1`.

Run data (per plan, `Data` in the plan): `supervisor.log`, `events.jsonl`, `answers.jsonl` (an event is open until it has a line here), `delivered.txt`, `state.json`, `heartbeat.txt`, `supervisor.pid`, `open-items.jsonl` (the gate's ledger: items carried, units passed), `final-check.md`.

## Event kinds

| Kind | From | Handled by |
|---|---|---|
| `question`, `decide`, `review`, `run` | a lane's `ask.ps1`, or a raw `ordo status "ASK …"` | Julian (the manager relays, never answers) |
| `permission` | a permission prompt seen in a lane pane | Julian (answer = the option number, typed into the pane) |
| `decide` with a `gate` field | the supervisor's hand-off check | Julian (Fix now / Move / Accept, or Wait / Proceed anyway); a lifting answer is not typed into the lane |
| `failure`, `stalled`, `stopped` | the supervisor | the manager (two tries), then Julian |
| `info` | the supervisor (usage limit, low memory, ordo down) | a push when marked `[push]`; closes itself |

## Writing a plan (Y4 and later)

1. Copy `tools/y3/plan.psd1` to `tools/<plan>/plan.psd1`; change `Name`, `Title`, `Data`, `PlanDoc`, `Progress`, `LaneOrder`, `Lanes`, `Final`, `Effort`, `Prompts` (keep the `{placeholders}`), `OpusUnits`, and `GateOwners` / `DevBranch` if they differ.
   The plan document's final unit (Z) must resolve the carried items and end with an Open block whose items go only to `GateOwners` or Julian (y3-lanes.md "The final check").
2. Copy the two wrappers `tools/y3/launch-lane.ps1` and `start-all.ps1` (they only name the plan file).
3. In the plan document, paste the **lane rules** below into its "Rules for every session".
4. Start: `ordo new --name <plan>-manager --cwd <repo>`, then in that pane `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\<plan>\start-all.ps1 -Fresh`. Resume some lanes: `-Units N3,A4`.
5. Before starting, a dry run shows what the supervisor would do right now: `pwsh -File tools\lanes\supervise.ps1 -Plan tools\<plan>\plan.psd1 -DryRun -Once` (from inside an ordo pane, so pane reads work).

## Lane rules to paste into a plan

- **Status**: first thing, `ordo status "WORKING <unit>"`; the very last action, `ordo status "HANDOFF <next unit>"` or `"LANE-DONE"`. Nothing after it. Never `/clear` or start sessions yourself.
- **Julian, mid-work**: anything only Julian can answer, look at or run goes through `& "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question|decide|review|run -Text "<one self-contained line>" [-Options "A|B|C"] [-Blocking]`. Not blocked: go on with other work. Blocked: `-Blocking`, then end your turn. The answer arrives as a message `[Julian via manager, re <id>] …`; after a blocking one set `ordo status "WORKING <unit>"` again. Never `PushNotification` yourself and never wait in a loop.
- **Messages you may get**: `[supervisor] …` (you ended a turn without a hand-off, or an error was retried: do what it says), `[manager] …` (a fix or a broadcast), `[Julian via manager] …` (Julian's word). A prompt that starts with "The previous session of unit X ended without a hand-off" is a resume: git status and the progress file first.
- **Long steps**: run long builds and tests in the background or with a timeout; the supervisor treats a step with no visible change for 45 min as stalled.
- **The Open block**: your unit's progress entry (a `## ` heading naming the unit) ends with `**Open.** none` or with items `- missing: <what> -> <later unit | Julian <id>>` and `- unverified: <what> -> <later unit | Z | hand-check | ...>`. `missing` work never goes to Z or the hand-check list. The supervisor checks it, and that your branch is on dev, before it acts on your status; a fail holds the hand-off and you get told or Julian decides. Items carried to you arrive in your prompt: finish each, or list it again.
- **Never message the manager or another pane yourself**; `ask.ps1` only. A question open at your `LANE-DONE` holds it until Julian answers.
- **More work after `LANE-DONE`**: `ordo status "WORKING <unit>"` first, a new progress entry with its Open block, `LANE-DONE` again at the end.
