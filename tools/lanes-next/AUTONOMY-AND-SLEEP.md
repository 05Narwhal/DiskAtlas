# Autonomous runs: who decides, sleep mode, the token economizer (2026-12-15)

For a run Julian starts and leaves. Everything here is switched by **run options** (`<Data>\options.json`), which the manager changes when he tells it to, with no restart:
`pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\plan.psd1 -Do options` (list) and `-Do set-option -Key <k> -Value <v>`.

## 1. Who decides

| Option | Default | Meaning |
|---|---|---|
| `autonomy` | `auto` | `auto`: the manager settles technical events (gates, merges, "move to unit", effort, tooling, single-use permissions) with the advisor and logs each in `<Data>\decisions.md`. `ask`: every event goes to Julian (the old way). |
| `away` | `on` | `on`: events for Julian are pushed once (PushNotification), marked relayed (`answer.ps1 -Relayed`), and the manager goes on. He answers in the chat by event id. `off`: `AskUserQuestion`, and the manager waits. |

Always Julian's, enforced in code (`answer.ps1 -DecidedBy` refuses): events a lane tagged `-Category creative | scope | bug | irreversible` (`ask.ps1`), `run` and `review` events (deferred to the hand-check list instead), standing permissions ("don't ask again"), and everything while `autonomy` is `ask`. Judgement rows (untagged events) are in `manager.md`, "Who decides". Julian reads the decisions with `answer.ps1 -Plan <plan> -Decisions` or by asking the manager "what did you decide?".

## 2. Sleep mode (off unless `y5.ps1 -Sleep` started the run)

When every account is at its limit (`pick-profile.ps1 -FullUntil`, after every limit that is full has reset), nothing works (every live lane shows its limit or sits idle for 3 min, no admin job), nobody touched keyboard or mouse for `sleepIdleMin`, and all of it holds for `sleepConfirmMin`: the supervisor registers a Windows Scheduled Task with "wake the computer" at the reset + `wakeMarginMin`, and puts the PC to sleep (S3, never hibernate). On waking it moves its quiet-clocks, waits 3 min for Astera (the guardian does too), and queues `tools/y5/fix-audio.ps1` (the plan's `AfterWake`). Lanes at the limit banner get one `continue` if it is still up 8 min after an account has room.

Every start of `y5.ps1` without `-Sleep` writes `sleep=off`; `y5.ps1 -Stop` does too and removes the wake task. Telling the manager "sleep mode on/off" changes it (it first runs `sleep-pc.ps1 -Check`). While the PC sleeps, neither the phone nor the manager is reachable.

### Set-up (once)
1. `pwsh -File tools\y5\y5.ps1 -SleepSetup`: allows wake timers on AC (this PC had them disabled: `powercfg ... RTCWAKE` was 0).
2. Settings > Accounts > Sign-in options > "If you've been away, when should Windows require you to sign in again?" = **Never**. Not needed for the processes (they survive a locked screen), but a locked desktop stops the UI lanes (screenshots, input). Removing your password is not needed.
3. Pause Windows Update for the trip (an automatic restart ends the run).
4. `pwsh -File tools\y5\y5.ps1 -SleepCheck`: everything says OK.
5. **`pwsh -File tools\y5\y5.ps1 -SleepTest`** with your hands off the PC: it sleeps ~2 min and reports "TEST PASSED" when the timer woke it. If not: BIOS "Resume by RTC alarm / Wake on RTC" on, then again. `-Sleep` refuses to start when the check fails.
6. Then: `pwsh -File tools\y5\y5.ps1 -Resume -Sleep` (or no flag for a run that never sleeps).

### Rehearsing the whole chain (no real limits needed)
Start the rehearsal with sleep on, wait until a toy lane sits at its question (do not answer it), then pretend every account is full. Set `autonomy ask` first: otherwise the manager may settle the toy question itself, the lane goes on, and nothing sits idle for sleep to arm on.
```
pwsh -File tools\y5\y5.ps1 -Rehearse -Sleep
pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\rehearsal.psd1 -Do set-option -Key autonomy -Value ask
pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\rehearsal.psd1 -Do set-option -Key away -Value off     # so the question stays a visible dialog
pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\rehearsal.psd1 -Do set-option -Key sleepIdleMin -Value 2
pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\rehearsal.psd1 -Do set-option -Key sleepConfirmMin -Value 1
pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\rehearsal.psd1 -Do simulate-full -Minutes 8      # hands off the PC afterwards
```
Expected in `X:\disk-atlas-testing\y5-rehearsal\supervisor.log`: `sleep armed`, `SLEEP: ...`, the PC sleeps, wakes at 8 min + 3, `supervisor resumed after N min ... clocks reset`, `SLEEP over: ... wake source: Timer`; the lanes go on. **After the wake, from your phone:** send the manager a message (does Remote Control reconnect after a sleep? if not, the manager is unreachable until you are back at the PC, though it keeps working), and note whether audio works. A manager sitting at a limit banner after the wake is not covered by the rehearsal: the supervisor's nudge-then-recreate path (about 20-30 min) is its net. (The audio job, `after the wake: tools/y5/fix-audio.ps1: QUEUED ...`, appears only with the real plan: the rehearsal plan has no `AfterWake`.) (`ctl.ps1 -Do simulate-off` cancels.)

## 3. Account switching

Roll rescue and the dead-lane relaunch are described in the README ("Running on Astera"). Fixed on 2026-12-15: `pick-profile.ps1 -FullUntil` takes the later of the session and weekly reset when both are full (it used the session reset only, which would have woken the PC hours early). What the live run showed at 17:14: the rescuer had only just been started, so four lanes (h, u, s, q) had already ended; y5-a was rescued ("Copy to ... and continue" worked), and u, s and q were relaunched 40 s later by the supervisor's dead-lane net. Both mechanisms work; the rescuer was simply late that once. Left over from that run: `y5.ps1 -Stop` did not end the rescuer (fixed), and the run had been stopped at 18:49 (supervisor and guardian were not running).

## 4. TokenEconomizer (`C:\tools\claude_skills\TokenEconomizer`, a Claude Code plugin)

Shared by every Astera account folder (their `plugins` are links to `~/.claude/plugins`), so every lane and the manager load it. Per repository (all worktrees share it): facts without model calls (`microskills=envfacts`), earlier sessions imported (`history_import`), unused tools pruned from lane sessions (`toolprune=auto`, with the manager's tools protected: Monitor, PushNotification, AskUserQuestion, ToolSearch, Skill, Agent, TaskStop, ScheduleWakeup), the loop guard (`loopguard=nudge`: a Haiku judge is asked only about a turn that loops). `y5.ps1` applies the settings at every start; `y5.ps1 -Tokens` shows what it learned; `~/.tokeneconomizer/bin/te --host claude toolprune restore` (in the repo) gives pruned tools back. Plugins load when a session starts: lanes started after the install have it.
