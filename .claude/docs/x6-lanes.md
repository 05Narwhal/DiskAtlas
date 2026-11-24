# X6 lanes: the work plan for `design/x6-fixes-after-x5.md`

Three sessions in parallel, each in its own worktree, run like the X5 lanes. Written by the Opus lead on 2026-11-24. No Fable needed unless a stop-and-ask case below comes up.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **S** system | `.worktrees/x6-s` / `x6-s-system` | **Opus** | spec §2 (items 1, 8), and the `unsafe` review for every lane |
| **P** Quick Look | `.worktrees/x6-p` / `x6-p-quicklook` | **Sonnet** | spec §3 (items 3, 4, 5, 9, 10) |
| **L** chrome and list | `.worktrees/x6-l` / `x6-l-chrome` | **Sonnet** | spec §4 (items 2, 6, 7, 11, 12) |

Only lane S runs on Opus. Every subagent is Sonnet or Haiku.

**Setup (first session of each lane, once):** from the main checkout on `dev`, `git worktree add .worktrees/x6-<s|p|l> -b <branch> dev`.

## Rules for every session

The X5 rules (`x5-lanes.md` "Rules for every session" and X5 changes 1 to 4) hold, with `x5` read as `x6`: start by reading this file, your progress file `.claude/docs/x6-progress/lane-<s|p|l>.md` (create it in your first session) and only the spec sections your unit names plus spec §0; one unit per session; **Opus stops before 70k tokens, Sonnet before 100k**; one dark screenshot per visible change, `tools/screenshot/shot.ps1 -ProcId <pid>` with `powershell.exe`, never by title; commit after each task (no push, no co-author trailer); at checkpoints (◆) rebase on `dev` and `merge --ff-only` into the main checkout, or record "dev fast-forward pending" if it holds uncommitted work; never pass `model: opus`; one subagent at a time with a budgeted brief ("stop after 2 failed attempts and report"); never leave a Disk Atlas instance running when a session ends. Lean testing as X5 change 1. *R* items: cause first, one line in the spec's "Changes during build" before any fix. End of session: progress file, commit, phone notification "Disk Atlas lane <X>: unit <id> done, ready to resume", then the NEXT block:

```
NEXT: /clear, then paste:
<the lane's start prompt below, with the next unit id>
MODEL: <opus | sonnet>   EFFORT: <medium | high>
```

X6 changes:

1. **Reproduce on this machine.** It is Julian's PC: Seelen UI, G-SYNC and the NVIDIA overlay are here (spec §0.2). Real-keyboard steps go to the progress file for Julian.
2. **Stop and ask Julian** (notification, then wait) when: the only Win+E fix brings back the taskbar Explorer button redirect; a fix would need patching GPUI; GPUI 0.2.2 cannot do what the spec assumes (presentation control for Z8, the non-client hover for Z2); a dependency fails rule 7 with no alternative.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree (the main checkout for a lane's very first session, which creates the worktree).

```
Lane S of .claude/docs/x6-lanes.md. Do unit S<n> only. Read the Rules there, then .claude/docs/x6-progress/lane-s.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane P of .claude/docs/x6-lanes.md. Do unit P<n> only. Read the Rules there, then .claude/docs/x6-progress/lane-p.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane L of .claude/docs/x6-lanes.md. Do unit L<n> only. Read the Rules there, then .claude/docs/x6-progress/lane-l.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane S

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| S1 ◆ | Win+E and Win+Shift+E with Seelen UI (*R*). | 2.1 | Opus / **high** | Read Seelen's source first; `unsafe` reviewed in-session |
| S2 ◆ | Fullscreen flicker, NVIDIA overlay icons, choppy video and 3D (*R*). | 2.2 | Opus / **high** | Measure before fixing |

At the start of every S session: review any `unsafe` other lanes left as asks in `lane-s.md`; record "accepted" or the fixes.

## Lane P

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| P1 ◆ | `tools/dev-setup.ps1` for ffmpeg (*R*), volume curve (*R*), header middle ellipsis. | 3.1 | Sonnet / medium | Run the script, then play the first four "Movies to watch" folders |
| P2 ◆ | Format controls in the fullscreen top bar, side-ripple skip animation. | 3.2 | Sonnet / **high** | After P1 (same files) |

## Lane L

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| L1 ◆ | Stuck hover on caption buttons and gear (*R*), iPhone without "Photos". | 4.1 | Sonnet / **high** | GPUI source first for the non-client path |
| L2 ◆ | Thumbnail spinners and status count, indexing glow. | 4.2 | Sonnet / medium | |
| L3 ◆ | Sidebar rows under a disk that open to "does not exist": fix or hide (item 12). | 4.3 | Sonnet / medium | Cause first; added 2026-11-25 |

## Cross-lane waits

- S2 owns the window/presentation side and the player's frame pacing; P2 owns the fullscreen top bar layout in `views/preview.rs`. A needed edit in the other's area is small and noted in that lane's progress file.
- L1's hover fix touches the title bar; S1 does not. Every `unsafe` from P and L waits for lane S's review before its fast-forward.
- P2 after P1, L2 after L1, L3 after L2.
- A blocked lane takes its next unblocked unit and records the swap.

## When all three are done

One Sonnet session on `dev` (medium), spec §5: full checks once, both themes on every changed screen, the 12 items walked in the running app, `x6-progress/hand-check.md` for Julian, the roadmap updated, and the X6 worktrees removed after Julian says so.
