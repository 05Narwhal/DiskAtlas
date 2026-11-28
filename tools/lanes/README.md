# tools/lanes: running a plan's lanes on their own

Plan-agnostic tooling for parallel lane sessions in ordo panes, from Y3 on (written 2026-11-28; replaces the per-plan `tools/y1`, `tools/y2` scripts). Everything plan-specific is one file, `tools/<plan>/plan.psd1` (see `tools/y3/plan.psd1`).

## Who does what

| Piece | Where | Does |
|---|---|---|
| Lane sessions | panes `<plan>-<lane>` | Build units. Set `ordo status` (`WORKING <unit>`, `HANDOFF <next>`, `LANE-DONE`, `PAUSED <unit>`). Ask Julian through `ask.ps1`. |
| **Supervisor** `supervise.ps1` | pane `<plan>-super`, no model | Every 15 s: status, foregrounds, pane bottoms. **Fixes by itself**: hand-offs, `LANE-DONE`, the final unit, dead sessions (resume relaunch, at most 2 an hour per unit), API errors (`continue` after 30 s, 2 min, 5 min), usage limits (waits for the reset time, then `continue`), full context (`/compact`, then a resume relaunch), idle without hand-off (one nudge after 8 min), low memory (no launch under `MinFreeGB`), the manager's own death (relaunch). **Raises events** for the rest. State in `state.json`: restarts never skip or repeat anything. |
| **Manager** (Haiku) | pane `<plan>-manager`, `manager.md` | Waits on Claude Code's **Monitor** over `watch.ps1` (no polling, no ending turns "to wait"). Relays Julian's events (push + AskUserQuestion, answer delivered by `answer.ps1`), fixes failure events with a short playbook, restarts the supervisor if its heartbeat stops. |
| Julian | phone (Remote Control) or the panes | Answers questions, runs what only he can run (elevated scripts), gives commands to the manager. |

The supervisor and the manager watch each other: a dead manager pane is relaunched by the supervisor, a stopped supervisor heartbeat (`SUPERVISOR-DOWN`) makes the manager relaunch it.

## Files

`lanes.psm1` (shared functions), `launch.ps1` (one session: lane unit, `-Resume`, final unit `Z`, manager `M`, supervisor `S!`), `start-all.ps1` (opens every pane), `supervise.ps1`, `watch.ps1` (the Monitor stream), `ask.ps1` (lanes ask), `answer.ps1` (the manager answers, resolves, shows, lists), `patterns.psd1` (what a pane bottom means: tune it when a state is missed), `manager.md`, `reset-ordo.ps1`.

Run data (per plan, `Data` in the plan): `supervisor.log`, `events.jsonl`, `answers.jsonl` (an event is open until it has a line here), `delivered.txt`, `state.json`, `heartbeat.txt`.

## Event kinds

| Kind | From | Handled by |
|---|---|---|
| `question`, `decide`, `review`, `run` | a lane's `ask.ps1`, or a raw `ordo status "ASK …"` | Julian (the manager relays, never answers) |
| `permission` | a permission prompt seen in a lane pane | Julian (answer = the option number, typed into the pane) |
| `failure`, `stalled`, `stopped` | the supervisor | the manager (two tries), then Julian |
| `info` | the supervisor (usage limit, low memory, ordo down) | a push when marked `[push]`; closes itself |

## Writing a plan (Y4 and later)

1. Copy `tools/y3/plan.psd1` to `tools/<plan>/plan.psd1`; change `Name`, `Title`, `Data`, `PlanDoc`, `Progress`, `LaneOrder`, `Lanes`, `Final`, `Effort`, `Prompts` (keep the `{placeholders}`), `OpusUnits`.
2. Copy the two wrappers `tools/y3/launch-lane.ps1` and `start-all.ps1` (they only name the plan file).
3. In the plan document, paste the **lane rules** below into its "Rules for every session".
4. Start: `ordo new --name <plan>-manager --cwd <repo>`, then in that pane `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\<plan>\start-all.ps1 -Fresh`. Resume some lanes: `-Units N3,A4`.
5. Before starting, a dry run shows what the supervisor would do right now: `pwsh -File tools\lanes\supervise.ps1 -Plan tools\<plan>\plan.psd1 -DryRun -Once` (from inside an ordo pane, so pane reads work).

## Lane rules to paste into a plan

- **Status**: first thing, `ordo status "WORKING <unit>"`; the very last action, `ordo status "HANDOFF <next unit>"` or `"LANE-DONE"`. Nothing after it. Never `/clear` or start sessions yourself.
- **Julian, mid-work**: anything only Julian can answer, look at or run goes through `& "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question|decide|review|run -Text "<one self-contained line>" [-Options "A|B|C"] [-Blocking]`. Not blocked: go on with other work. Blocked: `-Blocking`, then end your turn. The answer arrives as a message `[Julian via manager, re <id>] …`; after a blocking one set `ordo status "WORKING <unit>"` again. Never `PushNotification` yourself and never wait in a loop.
- **Messages you may get**: `[supervisor] …` (you ended a turn without a hand-off, or an error was retried: do what it says), `[manager] …` (a fix or a broadcast), `[Julian via manager] …` (Julian's word). A prompt that starts with "The previous session of unit X ended without a hand-off" is a resume: git status and the progress file first.
- **Long steps**: run long builds and tests in the background or with a timeout; the supervisor treats a step with no visible change for 45 min as stalled.
