# X8 plan: two sessions in parallel for `design/x8-fixes-after-x7.md`

Julian, 2026-11-26: X7 extended with his five findings, built by **two sessions in parallel**, each in its own worktree. The rules are the same as X6 and X7. Written by the Opus lead on 2026-11-26. No Fable needed unless a stop-and-ask case below comes up.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **A** crash and drag | `.worktrees/x8-a` / `x8-a-crash-drag` | **Opus** | spec §1 (item 5), §3 (item 2), and the `unsafe` review for both lanes |
| **B** list, disks, index | `.worktrees/x8-b` / `x8-b-disks-index` | **Sonnet** | spec §2 (item 1), §4 (item 3), §5 (item 4) |

Only lane A runs on Opus. Every subagent is Sonnet or Haiku.

**Setup (each lane's first session, once):** from the main checkout on `dev`, run `git worktree add .worktrees/x8-<a|b> -b <branch> dev`, then work in the worktree. The committed `Cargo.toml` uses absolute paths for the atlas crates, so it builds there. Julian's uncommitted `Cargo.toml`, `Cargo.lock`, `README.md` and `.claude/CLAUDE.md` stay in the main checkout and are never staged.

## Rules for every session

The X6 rules (`x6-lanes.md` "Rules for every session", X6 changes 1 and 2) and the X7 rules (`x7-lanes.md` "Rules" 1 and 2) hold, with `x6`/`x7` read as `x8`. In short:

- Start by reading this file, your progress file `.claude/docs/x8-progress/lane-<a|b>.md` (create it in your first session), and only the spec sections your unit names, plus spec §0.
- One unit per session. **Opus stops before 70k tokens, Sonnet before about 100k.**
- **Lean:** a few tests per unit, aimed at the bug or the hostile case. Full checks once, in unit F. Focused `cargo test -p disk-atlas <filter>` and `cargo clippy -p disk-atlas --all-targets -- -D warnings` before each commit.
- *R* items: cause first, with one line in the spec's "Changes during build" before any fix.
- One dark screenshot per visible change: `tools/screenshot/shot.ps1 -ProcId <pid>`, run with `powershell.exe`, never by title.
- Julian is often at the PC. Wait for idle input before moving the cursor. Back up `%APPDATA%\DiskAtlas\settings` before a run that changes it and restore it after. Leave no Disk Atlas running when a session ends.
- Commit on the lane branch after each unit: no push, no co-author trailer. Then rebase on `dev` and `git merge --ff-only` into the main checkout's `dev`. If a file Julian has left uncommitted blocks that, record "dev fast-forward pending" in the progress file.
- Never pass `model: opus` to a subagent. One subagent at a time, with a budgeted brief ("stop after 2 failed attempts and report").
- **Stop and ask Julian** (phone notification, then wait, going on with the next unblocked unit) when: a fix needs GPUI patched; the drag hand-over (§3) cannot work outside GPUI's dispatch; reproducing the hang would need Seelen UI running; "correct" for the disk section (§4) is still unclear after the comparison.
- End of session: progress file, commit, fast-forward, a phone notification "Disk Atlas X8 lane <A|B>: unit <id> done, ready to resume", then:

```
NEXT: /clear, then paste:
<the lane's start prompt below, with the next unit id>
MODEL: <opus | sonnet>   EFFORT: <medium | high>
```

## Start prompts

Paste after `/clear` in a terminal: in the main checkout for the lane's first session (it creates the worktree), in the lane's worktree after that.

```
Lane A of .claude/docs/x8-lanes.md. Do unit A<n> only. Read the Rules there, then .claude/docs/x8-progress/lane-a.md if it exists, then spec §0 and the sections the unit names. End with the hand-off block.
```
```
Lane B of .claude/docs/x8-lanes.md. Do unit B<n> only. Read the Rules there, then .claude/docs/x8-progress/lane-b.md if it exists, then spec §0 and the sections the unit names. End with the hand-off block.
```

## Lane A

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| A1 ◆ | The `RefCell already borrowed` crash and the system-wide hang (*R*). | §1 | Opus / **high** | Kill timer on every repro run; never reproduce the freeze with Seelen UI up |
| A2 ◆ | Drag out to other windows, the desktop and other apps. | §3 | Opus / **high** | After A1 (uses its off-dispatch thread); probe the threading first; rebase on B1 first. A2b (stall) and A2c (own-window drop crash) done |
| A3 | **The drag image outside the window** (Julian, 2026-11-26): the dragged items visible under the pointer everywhere, like Explorer, in our own clean design, not the shell's blank box. Then the unchecked drops. | §3, "Changes during build" A2c lines | Opus / **high** | See the A3 brief in `x8-progress/lane-a.md`. Image done; "+ Copy" a known limit |
| A3b | The unchecked drops with the image on (desktop, Explorer, browser, Ctrl, Escape, no-host toast, 1,000 files traced); the second-window `RefCell` lines seen once. | §3 | Opus / high | List in `x8-progress/lane-a.md` under A3 |

At the start of every A session, review any `unsafe` that lane B left as an ask in `lane-b.md`, and record "accepted" or the fixes.

## Lane B

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| B1 ◆ | Double-click to open, in every item view. | §2 | Sonnet / medium | Find where it fails first; small, so B2 may follow in the same session if under 60k |
| B2 ◆ | The disk section (*R*). | §4 | Sonnet / **high** | Ground truth in spec §0; Get-Disk / Get-Partition are read-only |
| B3 ◆ | Indexing starts late (*R*). | §5 | Sonnet / **high** | Traced timings before and after |

## Cross-lane waits

- B1 and A2 both touch the press and drag start in `views/explorer.rs`. B1 goes first and fast-forwards. A2 rebases on it before editing that area.
- A1's off-dispatch thread is lane A's. If a B unit needs a modal call, it asks in `lane-b.md` and does not build its own.
- A blocked lane takes its next unblocked unit and records the swap.

## Unit F: when both lanes are done

One Sonnet session (medium) on `dev` in the main checkout, done by the lane that finishes last. It runs `cargo fmt --all --check`, clippy `-D warnings` on the workspace and `cargo test --workspace` once, then dark and light screenshots of each changed screen. It then writes `x8-progress/hand-check.md` for Julian: items 1 to 5 to check by eye, then "confirm, and the X7 bump to v26.1.0-beta and the release checklist follow". It updates the roadmap's X8 entry and removes the X8 worktrees and branches once Julian says so.
