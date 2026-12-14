# Y5 rehearsal: the plan document the rehearsal sessions read

This is a tooling rehearsal. Do only what your unit's section says. Do not touch Disk Atlas code or docs, do not commit, do not push.

## Rules

- **Status.** Your launch prompt gives the path of the lane scripts and how to call `status.ps1` and `ask.ps1`. First thing: `status.ps1 'WORKING <unit>'` (already set for you at launch). Your very last action, nothing after it: `status.ps1 'HANDOFF <next unit>'` or `status.ps1 'LANE-DONE'`.
- **Julian.** Anything for Julian goes through `ask.ps1` (never write to him yourself, never `PushNotification`). A blocking question: use `-Blocking`, then end your turn; the answer arrives as a message `[Julian via manager, re <id>] ...`; then set `WORKING <unit>` again.
- **Progress file.** Your unit's entry in `tools/y5/rehearsal-progress/lane-<lower>.md` (in your worktree) is a `## <unit>` heading, one line of text, and a last line `**Open.** none`.
- **Never** `/clear`, start sessions or message other panes.

## Unit tasks

### T1 (lane T, first unit)
1. Create your worktree if it does not exist: from the repo root, `git worktree add .worktrees/y5r-t -b y5r-t dev` (it already existing is fine). Work in `.worktrees/y5r-t` from now on; do not commit anything.
2. Write the progress entry in `.worktrees/y5r-t/tools/y5/rehearsal-progress/lane-t.md`: `## T1`, one line (for example "T1 rehearsal: worktree made"), then `**Open.** none`. Create the folder if needed.
3. Ask Julian one question: `ask.ps1 -Kind question -Text "Rehearsal: did this question reach your phone?" -Options "Yes|No" -Recommend Yes -Because "rehearsal" -Blocking`, end your turn, and wait for the answer.
4. When the answer arrives, set `WORKING T1`, then your last action: `status.ps1 'HANDOFF T2'`.

### T2 (lane T, second unit)
1. Ask for one admin job: `ask.ps1 -Kind admin -Text "Rehearsal admin job" -Script tools/y5/rehearsal-admin.ps1`. Go on; the result arrives as a message `[manager] admin job ... finished: exit <n>`. Wait for it (end your turn if you have nothing else to do).
2. Add a `## T2` entry to your progress file (one line with the exit code, then `**Open.** none`).
3. Your last action: `status.ps1 'LANE-DONE'`.

### U1 (lane U, only unit)
1. Create your worktree if it does not exist: `git worktree add .worktrees/y5r-u -b y5r-u dev`. Work in it; do not commit.
2. Write `## U1`, one line, and `**Open.** none` into `.worktrees/y5r-u/tools/y5/rehearsal-progress/lane-u.md`.
3. Your last action: `status.ps1 'LANE-DONE'`.
