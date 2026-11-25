# X7 plan: one session for `design/x7-fixes-and-release.md`

Julian, 2026-11-25: no parallel lanes this time. **One session works through the units below in order, on `dev` in the main checkout** (no worktrees). Written by the Opus lead on 2026-11-25. The spec's "lane P / S / R" labels only group the sections; one session owns all of them.

The session does as many units as fit in its context budget, then hands off; the next session continues at the next unit with the same start prompt.

## Rules

The X6 rules (`x6-lanes.md` "Rules for every session" and X6 changes 1 and 2) hold, except the worktree, lane and fast-forward parts. In short: progress file `.claude/docs/x7-progress/progress.md` (create it in the first session); Opus stops before 70k tokens, Sonnet before 100k; one dark screenshot per visible change with `tools/screenshot/shot.ps1 -ProcId <pid>` (`powershell.exe`, never by title); commit on `dev` after each unit, no push, no co-author trailer, never stage Julian's own uncommitted files (`Cargo.toml`, `Cargo.lock`, `.claude/CLAUDE.md`, unless the unit itself changes them and he has committed his part); never `model: opus` for a subagent; one subagent at a time with a budgeted brief; no Disk Atlas left running; cause first for bugs, one line under the spec's "Changes during build" before the fix; the main session reviews every `unsafe` block.

1. **Julian is often at the PC.** Wait for idle input before moving the cursor; back up `%APPDATA%\DiskAtlas\settings` before a test that changes it (memory: UI driving on Julian's PC).
2. **Stop and ask Julian** (phone notification, then wait) when: item 4's fix needs GPUI patched; the backdrop of item 3 brings back the full-screen app state or the overlay; a release step needs a secret, a signing certificate, a GitHub repository or a push.
3. End of session: progress file, commit, phone notification "Disk Atlas X7: units done up to U<n>, ready to resume", then:

```
NEXT: /clear, then paste:
<the start prompt below>
MODEL: <opus | sonnet>   EFFORT: <medium | high>
```

Model for the next session: Opus while U2 or U3 are open (unsafe Win32, the tearing cause); Sonnet from U4 on.

## Start prompt

Paste after `/clear`, in a terminal in the main checkout on `dev`:

```
X7 of .claude/docs/x7-lanes.md. Read the Rules there, then .claude/docs/x7-progress/progress.md if it exists, and continue at the first unit not done. Read only the spec sections each unit names. End with the hand-off block.
```

## Units, in order

- **U1** spec §1, items 1 and 2: the skip chevrons without a circle; Details text inside the panel (Quick Look and Properties). Screenshots of both.
- **U2** spec §2 item 3: the black backdrop under full-screen Quick Look, with its checks.
- **U3** spec §2 item 4: cause (steps 1 to 3), the cause line, then the fix or the stop-and-ask; the probe on Julian's file. If step 2 needs Julian's eyes, notify, record the question, and go on with U4 while waiting.
- **U4** spec §3.1 and §3.2: audit, the release workflow for all three platforms, CI on all three, Linux packaging tried in WSL.
- **U5** spec §3.3 to §3.6: docs, the export check, `bump.ps1` dry run, Julian's release checklist.
- **U6** final checks: `cargo fmt --all --check`, clippy `-D warnings`, `cargo test --workspace`, a release build, dark and light screenshots, then `x7-progress/hand-check.md` for Julian: items 1 to 4 to check by eye, then "confirm, and the bump to v26.1.0-beta and the release checklist follow".
