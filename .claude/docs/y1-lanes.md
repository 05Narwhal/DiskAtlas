# Y1 plan: six lanes in parallel for `design/y1-stability-tabs-polish.md`

Julian, 2026-11-27: 25 findings after testing X9, built by **six Sonnet sessions in parallel with the Opus advisor**, each lane in its own worktree. Written by the Opus lead on 2026-11-27. This file replaces the X6–X9 rule chain: it holds every rule a Y1 session needs.

| Lane | Worktree / branch | Owns (spec) | Units |
|---|---|---|---|
| **S** stability | `.worktrees/y1-s` / `y1-s-stability` | §2: items 8, 9, 15, 3 | S1 S2 S3 S4 |
| **T** transfers | `.worktrees/y1-t` / `y1-t-transfers` | §3: items 2, 11, data loss | T1 T2 T3 |
| **W** window | `.worktrees/y1-w` / `y1-w-window` | §4: items 14, 7, 12 | W1 W2 W3 |
| **F** fields | `.worktrees/y1-f` / `y1-f-fields` | §5: items 20, 4, 18, 19, 1, 22, 13, 24 | F1 F2 F3 |
| **V** volumes and shell | `.worktrees/y1-v` / `y1-v-volumes` | §6: items 5, 6, 21, 17 | V1 V2 V3 |
| **U** settings and look | `.worktrees/y1-u` / `y1-u-settings` | §7: items 23, 16, 25 | U1 U2 U3 |

Start S first (it fixes the freezes the others would hit). Start the other five right after; none waits for S's code.

## Model and advisor

- Every lane session: **Sonnet 5.5, `/advisor opus`** (set it once; it's saved). Effort as each unit says.
- **Call the advisor at these moments, and not otherwise** (each call re-reads the whole transcript at Opus rates):
  1. After the trace or the reading, before choosing an approach (every *R* item and every **high** unit).
  2. After the same failure twice.
  3. Before the commit, with a 5-line summary of the diff, for `unsafe`, engine code (`crates/lib`, atlas crates), the registry, or a change in a shared file.
  
  Not for lookups, routine edits, screenshots, or check runs. About 3 calls per unit.
- `unsafe` (only T1 expects any): `// SAFETY:` on each block, the advisor's review at moment 3, "unsafe reviewed by advisor" plus the blocks' locations in the progress file. This replaces the main-session approval for Y1.
- Subagents: none by default. Only for a large self-contained build whose brief is much shorter than the work, one at a time, Sonnet or Haiku, never `model: opus`. Subagents inherit the advisor, so every brief says **"Do not consult the advisor."**

## Rules for every session

- **Read only:** this file, your progress file `.claude/docs/y1-progress/lane-<s|t|w|f|v|u>.md` (create it in your first session), spec §0, §1 and your lane's section. The spec is approved: **don't run brainstorming, writing-plans or other process skills**, and don't use `Explore` or `caveman-explore`: `graphify query` first, then Grep and focused reads.
- **One unit per session, stop before about 80k tokens.** The advisor re-reads the transcript, so a fresh session is cheaper than a long one. A unit that ends under 50k may take the next one.
- *R* items: cause first, one line under the spec's "Changes during build" before the fix.
- Lean tests and checks as spec §1 3–4. No workspace test run in a lane. No `graphify update` in a lane (unit Z runs it).
- **Builds:** set `CARGO_BUILD_JOBS=4` in every shell that runs cargo (6 lanes × 4 = the PC's 24 threads). Each worktree keeps its own `target/`.
- **Running the app:** never on Julian's real profile. In PowerShell: `$env:DISK_ATLAS_INSTANCE='y1-<lane>'; $env:APPDATA='X:\disk-atlas-testing\profiles\<lane>\roaming'; $env:LOCALAPPDATA='X:\disk-atlas-testing\profiles\<lane>\local'` before `cargo run -p disk-atlas`. Test data: `X:\disk-atlas-testing` and `C:\disk-atlas-testing` (`README.md` there lists what's in them). Julian's HFS+ disk is read-only for every lane.
- **Screenshots** by pid only (`powershell.exe -File tools/screenshot/shot.ps1 -ProcId <pid>`), no lock needed. **Input** (mouse moves, clicks, keys sent to the app) needs the UI lock: create `X:\disk-atlas-testing\ui.lock` with your lane and the time, wait if it exists and is younger than 10 min, delete it when done. Wait for Julian's mouse to be idle first. Never target a window by title.
- Leave no Disk Atlas you started running when a session ends. Lane V restores the registry export it made.
- **Stop and ask Julian** (phone notification, then go on with the next unblocked unit): GPUI needs a patch; tear-off can't work in GPUI at all; a system-freeze cause outside our code (driver, Windows); a design point the advisor says is wrong.
- **Commit** on the lane branch after each unit: no push, no co-author trailer, stage files by name (Julian's uncommitted `Cargo.toml`, `Cargo.lock`, `README.md`, `.claude/CLAUDE.md`, `assets/` are never staged). Then `git rebase dev`, and from the main checkout `git merge --ff-only <branch>`. If that's blocked, write "dev fast-forward pending" in the progress file.
- **ordo status** (the sessions run in ordo panes, and `tools/y1/manager.ps1` (a script, no model) relaunches them): first thing in a session, run `ordo status "WORKING <unit>"`. When you stop to wait on Julian: `ordo status "ASK <one line>"`, and when he has answered, back to `WORKING`. Never run `/clear` or start another session yourself: the manager does both.
- End of session: progress file (what's done, what's left, the advisor's calls in one line each), commit, fast-forward, a phone notification "Disk Atlas Y1 lane <X>: unit <id> done", then the block below. **The very last action** is `ordo status "HANDOFF <next unit>"`, or `ordo status "LANE-DONE"` after the lane's last unit (and after unit Z). On `HANDOFF` the manager ends the session and starts the next with the right model and effort. On `LANE-DONE` the manager sends `/clear` to the pane and leaves it empty and cleared, so Julian sees at a glance that the lane is finished; nothing is relaunched there. Do not start any further work after the last `ordo status`.

```
NEXT: <next unit id> (the manager relaunches; by hand: tools\y1\launch-lane.ps1 -Lane <X> -Unit <id>)
MODEL: sonnet   ADVISOR: opus   EFFORT: <medium | high>
```

## Shared files (one owner each; others rebase on `dev` before touching them)

| File or piece | Owner | Others |
|---|---|---|
| The modal component | T (T2, first) | everyone calls it. Until it lands, keep native prompts |
| The text field | F (F1, first) | W (tab rename, none planned), U (hex field), V: use it after F1 |
| `views/settings.rs` layout | U (U1, first) | W3 (Keyboard page) and V3 (General rows) add rows after U1 lands |
| `keymap.rs`, `state/keybinds.rs` | W (W3) | F and V add actions as single lines, rebase first |
| `components/titlebar.rs`, top row | W (W1) | U3 polishes it after W1 |
| `views/explorer.rs` input | F | V2 and T touch only their own call sites; fast-forward small and often |
| `state/dnd.rs`, `drag_stage.rs`, `com_thread.rs` | T (T1) | S1 may change them for the freeze: S1 first, T rebases |

## Start prompts

Sessions start through `tools/y1/launch-lane.ps1 -Lane <X> -Unit <id>`, which sets the model (Sonnet), the effort from the Units table, the session name `[Y1 - <S|T|W|F|V|U>] Disk Atlas (with --remote-control)`, `CARGO_BUILD_JOBS=4`, the folder (the lane's worktree once it exists, else the main checkout), and the prompt. `tools/y1/start-all.ps1`, run once in the ordo pane `y1-manager`, opens the six panes `y1-s` … `y1-u` and then runs the manager script (`tools/y1/manager.ps1`). A lane's first session creates its worktree with `git worktree add .worktrees/y1-<lane> -b <branch> dev`. The prompt it sends:

```
Lane <S|T|W|F|V|U> of .claude/docs/y1-lanes.md. Do unit <id> only. Read the Rules there, then .claude/docs/y1-progress/lane-<lane>.md if it exists, then spec §0, §1 and your lane's section. The spec is approved: no process skills. Use the advisor only at the moments the Rules name. End with the hand-off block and the ordo status the Rules name.
```

## Units

| Unit | Work | Effort |
|---|---|---|
| **S1** | Item 8: the `small` drag hang, the system freezes, a watchdog log line per freeze path | high |
| S2 | Item 9: memory: measure, prove the holder, fix, bound every cache | high |
| S3 | Item 15: thumbnails without Quick Look | medium |
| S4 | Item 3: the speed sweep and its table | medium |
| **T1** | Item 2: direct paste inside the app, virtual files to Explorer, "Preparing copy" fallback | high |
| T2 | Item 11: the modal, all prompts replaced | medium |
| T3 | Links on a move across drives, Replace and open images | medium |
| **W1** | Item 14: the tab model, the strip, window buttons and drag area moved up, path bar to the search box | high |
| W2 | Item 14: reorder, tear-off, merge, all tab motion | high |
| W3 | Items 7 and 12: Ctrl/Cmd+W and the tab keys, the three presets, Settings → Keyboard | medium |
| **F1** | Items 20, 4, 18: the shared text field and the rename look | high |
| F2 | Item 19: slow-click rename | medium |
| F3 | Items 1, 22, 13, 24 | medium |
| **V1** | Item 5: one volume identity, one index, names in This PC | high |
| V2 | Item 6: search results as a full view | medium |
| V3 | Items 21 and 17: default folder handler with Win+E, `atlas` on PATH, Open terminal here | medium |
| **U1** | Items 23, 16, 25: the settings audit and new layout, Storage and cache | medium |
| U2 | The accent picker | medium |
| U3 | The polish pass (after W1 is on `dev`) | high |

## Unit Z: when all six lanes are done

One Sonnet session (medium) on `dev` in the main checkout, by the lane that finishes last: `cargo fmt --all --check`, workspace clippy `-D warnings`, `cargo test --workspace` once, `graphify update .`, dark and light screenshots of each changed screen, then `y1-progress/hand-check.md` for Julian: items 1–25 to check by eye. It updates the roadmap's Y1 entry and removes the Y1 worktrees once Julian says so.
