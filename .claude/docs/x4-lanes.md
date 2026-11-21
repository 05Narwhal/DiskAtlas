# X4 lanes: the work plan for `design/x4-resident-media-ntfs.md`

Four sessions in parallel, each in its own worktree, run like the X3 lanes. Written by the Opus lead on 2026-11-21. No Fable needed unless a stop-and-ask case below comes up.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **L** chrome, list, sidebar, undo | `.worktrees/x4-l` / `x4-l-chrome` | **Sonnet** | spec §2 |
| **S** resident process and search | `.worktrees/x4-s` / `x4-s-system` | **Opus** | spec §3, and the `unsafe` review for every lane |
| **P** Quick Look | `.worktrees/x4-p` / `x4-p-quicklook` | **Sonnet** | spec §4 |
| **F** tests and NTFS | `.worktrees/x4-f` / `x4-f-ntfs` | **Sonnet** | spec §5 |

Only lane S uses Opus. Lanes L, P and F never use Opus, as lead or as subagent.

**Setup (first session of each lane, once):** from the main checkout on `dev`, `git worktree add .worktrees/x4-<l|s|p|f> -b <branch> dev`. The X3 worktrees are merged; remove them first if Julian has said so (`git worktree remove .worktrees/x3-<x>`).

## Rules for every session

The X3 rules (`x3-lanes.md` "Rules for every session", 1 to 10) hold word for word, with `x3` read as `x4`: start by reading this file, your progress file `.claude/docs/x4-progress/lane-<l|s|p|f>.md` (create it in your first session) and only the spec sections your unit names plus spec §0; one unit per session; **Opus stops before 70k tokens, Sonnet before 100k**; lean tests, no workspace test run outside checkpoints (◆), no fuzzing on Windows; one dark screenshot per task with something to see, light and dark at checkpoints, `tools/screenshot/shot.ps1 -ProcId <pid>` with `powershell.exe`, never by title; commit after each task (no push, no co-author trailer); at checkpoints rebase on `dev` and `merge --ff-only` into the main checkout, or record "dev fast-forward pending" if it holds uncommitted work; never pass `model: opus`; one subagent at a time with a budgeted brief ("stop after 2 failed attempts and report").

X4 additions:

1. **Regression items first find the cause** (spec §0.2) and write it in "Changes during build" before any fix.
2. **Lane S is the resident process.** Other lanes run the app the same way: after S1 lands, a debug run is `cargo run -p disk-atlas` (opens a window); quit it from Settings › General "Quit Disk Atlas" or kill the pid. Never leave a background instance running when a session ends.
3. **End of every session, in this order:** update the progress file (done, left, asks for other lanes, surprises, which of Julian's items the unit addresses); commit; phone notification (ToolSearch `select:PushNotification`): "Disk Atlas lane <X>: unit <id> done, ready to resume"; then print:
   ```
   NEXT: /clear, then paste:
   <the lane's start prompt below, with the next unit id>
   MODEL: <opus | sonnet>   EFFORT: <medium | high>
   ```
4. **Stop and ask Julian** (notification, then wait) when GPUI 0.2.2 cannot do what the spec assumes (S1 zero-window run, P2 fullscreen), a fix would need patching GPUI, a dependency fails the licence or freshness check with no alternative, or the spec contradicts the code in a way that changes a public interface.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree (the main checkout for a lane's very first session, which creates the worktree).

```
Lane L of .claude/docs/x4-lanes.md. Do unit L<n> only. Read the Rules there, then .claude/docs/x4-progress/lane-l.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane S of .claude/docs/x4-lanes.md. Do unit S<n> only. Read the Rules there, then .claude/docs/x4-progress/lane-s.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane P of .claude/docs/x4-lanes.md. Do unit P<n> only. Read the Rules there, then .claude/docs/x4-progress/lane-p.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane F of .claude/docs/x4-lanes.md. Do unit F<n> only. Read the Rules there, then .claude/docs/x4-progress/lane-f.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane L (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| L1 ◆ | Ellipsis (*R*), column drag limit, settings row layout, resizable preview pane. | 2.1 | Sonnet / **high** | Cause of *R* first |
| L2 ◆ | Path bar truncation, edit zone and hover; space map View menu (*R*); hide system volumes; indexing sweep on the storage bar. | 2.2 | Sonnet / medium | System-volume detection `unsafe`: ask S |
| L3 ◆ | Customizer from right-click and 0.8 s hold; every item listed. | 2.3 | Sonnet / medium | |
| L4 ◆ | Undo and redo for file operations and the sidebar. | 2.4 | Sonnet / **high** | After L3 (sidebar ops) |

## Lane S (Opus)

| Unit | Work | Spec | Model / effort | Who builds |
|---|---|---|---|---|
| S1 ◆ | Always running (`--background`, Run value, zero windows, single instance), Win+E by hook only with the registry migration, Quit in Settings. | 3.1 | Opus / **high** | Opus reads GPUI and designs the lifecycle; opus-engineer builds the hook merge and migration; Opus reviews `unsafe` |
| S2 ◆ | Index speed and cache: measure, then fix; progress per volume. | 3.2 | Opus / **high** | opus-engineer; Opus reviews concurrency and the cache |
| S3 ◆ | Three scopes; suggestions from the scope's real values (*R*). | 3.3 | Opus / medium | sonnet-builder for the scope UI |

At the start of every S session, before the unit: review any `unsafe` other lanes left as asks in `lane-s.md` (L2's volume detection, P2's fullscreen if Win32), record "accepted" or the fixes.

## Lane P (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| P1 ◆ | MKV and every container, volume slider, controls threshold, video zoom, loading animation. | 4.1 | Sonnet / **high** | MKV cause first |
| P2 ◆ | Fullscreen Quick Look with the glass top bar; subtitles. | 4.2 | Sonnet / **high** | After P1 |
| P3 ◆ | PDF zoom, page sidebar, "Page" fit. | 4.3 | Sonnet / medium | |
| P4 ◆ | 3D textures: MTL, PLY colours/UVs, glTF/GLB. | 4.4 | Sonnet / **high** | opus-engineer builds the parsers |

## Lane F (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| F1 ◆ | Real images from Kali and qemu-img opened in the app; fixes. | 5.1 | Sonnet / medium | Ask Julian for the elevated BitLocker script at the start |
| F2 ◆ | NTFS core reader. | 5.2 | Sonnet / **high** | opus-engineer; lead reviews against rule 2 |
| F3 ◆ | NTFS compression, streams, links; wiring; BitLocker end to end. | 5.3 | Sonnet / **high** | opus-engineer |

## Cross-lane waits

- S1 first among work touching launch, settings' General page and the installer; L and P rebase on it when it lands.
- L2's indexing sweep reads S2's per-volume progress; build against the current indexing state until then and leave an ask.
- L4 after L3. S3 owns the search scope control; L does not touch the search bar.
- F3's BitLocker check needs F1's image.
- Every `unsafe` from L, P and F waits for lane S's review before its fast-forward.
- A blocked lane takes its next unblocked unit and records the swap.

## When all four are done

One Sonnet session on `dev` (medium): full batched checks, both themes on every changed screen, the spec's 31 items walked one by one against the running app, `x4-progress/hand-check.md` written for Julian (what needs his hardware: the sign-in start, CPM and Seelen next to the resident process for an hour, the installer upgrade from X3, the BitLocker image), the roadmap updated, and the X4 worktrees removed after Julian says so.
