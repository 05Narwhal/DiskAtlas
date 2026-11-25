# X7 lanes: the work plan for `design/x7-fixes-and-release.md`

Three sessions in parallel, each in its own worktree, run like the X6 lanes. Written by the Opus lead on 2026-11-25.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **S** full screen and video | `.worktrees/x7-s` / `x7-s-video` | **Opus** | spec §2 (items 3, 4), and the `unsafe` review for every lane |
| **P** Quick Look | `.worktrees/x7-p` / `x7-p-quicklook` | **Sonnet** | spec §1 (items 1, 2) |
| **R** release | `.worktrees/x7-r` / `x7-r-release` | **Sonnet** | spec §3 |

Only lane S runs on Opus. Every subagent is Sonnet or Haiku.

**Setup (first session of each lane, once):** from the main checkout on `dev`, `git worktree add .worktrees/x7-<s|p|r> -b <branch> dev`.

## Rules for every session

The X6 rules (`x6-lanes.md` "Rules for every session" and X6 changes 1 and 2) hold, with `x6` read as `x7` and progress files in `.claude/docs/x7-progress/lane-<s|p|r>.md`. In short: one unit per session; Opus stops before 70k tokens, Sonnet before 100k; one dark screenshot per visible change with `tools/screenshot/shot.ps1 -ProcId <pid>` (`powershell.exe`, never by title); commit after each task, no push, no co-author trailer; at checkpoints (◆) rebase on `dev` and `merge --ff-only` into the main checkout (or record "dev fast-forward pending"); never `model: opus`; one subagent at a time with a budgeted brief; no Disk Atlas left running; cause first for bugs; end with the progress file, a commit, a phone notification and the NEXT block (format in `x6-lanes.md`).

X7 changes:

1. **Julian is often at the PC.** Wait for idle input before moving the cursor; back up `%APPDATA%\DiskAtlas\settings` before a test that changes it (memory: UI driving on Julian's PC).
2. **Stop and ask Julian** when: item 4's fix needs GPUI patched; the backdrop of item 3 brings back the full-screen app state or the overlay; a release step needs a secret, a signing certificate, a GitHub repository or a push.
3. Lane R touches no app code. If the release finds an app bug, it goes in `lane-r.md` for the lead.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree (the main checkout for a lane's very first session, which creates the worktree).

```
Lane S of .claude/docs/x7-lanes.md. Do unit S<n> only. Read the Rules there, then .claude/docs/x7-progress/lane-s.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane P of .claude/docs/x7-lanes.md. Do unit P<n> only. Read the Rules there, then .claude/docs/x7-progress/lane-p.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane R of .claude/docs/x7-lanes.md. Do unit R<n> only. Read the Rules there, then .claude/docs/x7-progress/lane-r.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane S

- **S1** item 3, the black backdrop (spec §2, item 3). ◆
- **S2** item 4, cause: steps 1 to 3 of spec §2 item 4, the cause line. May need Julian's eyes (step 2): notify and record the question.
- **S3** item 4, the fix (or the stop-and-ask), the probe on Julian's file, his eye steps. ◆

## Lane P

- **P1** item 1, the skip chevrons. ◆
- **P2** item 2, Details text inside the panel (Quick Look and Properties). ◆

## Lane R

- **R1** audit (spec §3 opening list) and the release workflow for all three platforms (§3.1), CI (§3.2), Linux packaging tried in WSL. ◆
- **R2** docs (§3.3), the export check (§3.4), `bump.ps1` dry-run (§3.5), Julian's checklist (§3.6). ◆

## Cross-lane waits

None. P and S both touch `views/media_view.rs` (P the skip graphic, S the tick and frame path): whoever merges second rebases and keeps both.

## When all three are done

One final session (Sonnet, the main checkout): merge any pending fast-forwards, `cargo fmt --all --check`, clippy `-D warnings`, `cargo test --workspace`, a release build, dark and light screenshots, then `x7-progress/hand-check.md` for Julian: items 1 to 4 to check by eye, then "confirm, and the bump to v26.1.0-beta and the release checklist follow". Remove the X7 worktrees and branches when he says so.
