# Y2 plan: six lanes in parallel for `design/y2-formats-tabs-drag.md`

Julian, 2026-11-28: 28 findings after Y1 plus the Y1 leftovers, built by **six Sonnet sessions in parallel with the Opus advisor**, each lane in its own worktree, run by the same manager script as Y1. Written by the Opus lead on 2026-11-28. This file holds every rule a Y2 session needs. The NTFS and APFS writers are Y3 (Julian); their designs are unit A0, an Opus planning session outside the lanes.

| Lane | Worktree / branch | Owns (spec) | Units |
|---|---|---|---|
| **H** HFS and writing | `.worktrees/y2-h` / `y2-h-hfs` | §2: items 1 (HFS), 15 (gate), 27 (foreign bin), 29 (paste into HFS, `copy_out` pool) | H2 H3 H1 H4 H5 |
| **T** tabs | `.worktrees/y2-t` / `y2-t-tabs` | §3: items 5, 6, 16, 17, 18 | T1 T2 T3 |
| **D** drag and conflicts | `.worktrees/y2-d` / `y2-d-drag` | §4: items 24, 25, 27 (host), 28 | D1 D2 D3 D4 |
| **L** list and window state | `.worktrees/y2-l` / `y2-l-list` | §5: items 7, 19, 20, 21, 22, 26 | L1 L2 L3 |
| **B** bars and rows | `.worktrees/y2-b` / `y2-b-bars` | §6: items 3, 4, 13, 23, 29 (light sidebar) | B1 B2 B3 |
| **U** settings and integration | `.worktrees/y2-u` / `y2-u-settings` | §7: items 8, 9, 10, 11, 12, 14, 15 (row), 29 (light cards, Start with Windows, hover tweens) | U1 U2 U3 |

All six start together; the dependencies below are rebases, not waits, except where a unit says "after".

## Model and advisor

- Every lane session: **Sonnet 5.5, `/advisor opus`** (saved once). Effort as each unit says. Fable is never the advisor.
- **Call the advisor at these moments, and not otherwise** (each call re-reads the whole transcript at Opus rates):
  1. After the trace or the reading, before choosing an approach (every *R* item and every **high** unit).
  2. After the same failure twice.
  3. Before the commit, with a 5-line summary of the diff, for `unsafe`, engine code (`crates/lib`, atlas crates), the registry or other system settings, or a change in a shared file.

  Not for lookups, routine edits, screenshots or check runs. About 3 calls per unit.
- `unsafe` (T3 and U3 may need some for window and system APIs): `// SAFETY:` on each block, the advisor's review at moment 3, "unsafe reviewed by advisor" plus the blocks' locations in the progress file.
- Subagents: none by default. Only for a large self-contained build whose brief is much shorter than the work, one at a time, Sonnet or Haiku, never `model: opus`. Every brief says **"Do not consult the advisor."**

## Rules for every session

- **Read only:** this file, your progress file `.claude/docs/y2-progress/lane-<h|t|d|l|b|u>.md` (create it in your first session), spec §0, §1 and your lane's section, and the spec's images your items name (`design/y2-images/<n>.png`). The spec is approved: **don't run brainstorming, writing-plans or other process skills**, and don't use `Explore` or `caveman-explore`: `graphify query` first, then Grep and focused reads.
- **One unit per session, stop before about 80k tokens.** A unit that ends under 50k may take the next one.
- *R* items: cause first, one line under the spec's "Changes during build" before the fix.
- Lean tests and checks as spec §1 3–4. No workspace test run in a lane. No `graphify update` in a lane (unit Z runs it).
- **Builds:** `CARGO_BUILD_JOBS=4` in every shell that runs cargo. Each worktree keeps its own `target/`. A first build in a new worktree may need `cargo clean -p disk-atlas-libarchive-sys` (its build script caches the path).
- **Running the app:** never on Julian's real profile. In PowerShell: `$env:DISK_ATLAS_INSTANCE='y2-<lane>'; $env:APPDATA='X:\disk-atlas-testing\profiles\<lane>\roaming'; $env:LOCALAPPDATA='X:\disk-atlas-testing\profiles\<lane>\local'` before `cargo run -p disk-atlas`. Test data: `X:\disk-atlas-testing` and `C:\disk-atlas-testing` (`README.md` there). Julian's HFS+ disk is read-only for every lane: write tests use images (`make_big_hfs` and the crates' test builders).
- **Linux (H2 checker, U3):** WSL2 with WSLg. hfsprogs for `fsck.hfs` / `fsck.hfsplus`; the Linux build in WSL uses its own target dir under the WSL home, not the Windows worktree's.
- **Screenshots** by pid only (`powershell.exe -File tools/screenshot/shot.ps1 -ProcId <pid>`), no lock needed. **Input** (mouse moves, clicks, keys sent to the app) needs the UI lock: create `X:\disk-atlas-testing\ui.lock` with your lane and the time, wait if it exists and is younger than 10 min, delete it when done. Wait for Julian's mouse to be idle first. Never target a window by title.
- **System settings (U3):** before turning the folder handler on, export what it changes (`reg export` of `HKCU\Software\Classes\{Directory,Drive,Folder}`; in WSL, `xdg-mime query default inode/directory`) and restore it at the end of the session.
- Leave no Disk Atlas you started running when a session ends.
- **Stop and ask Julian** (phone notification, then go on with the next unblocked unit): GPUI needs a patch; T3's following window can't track the pointer smoothly; a design point the advisor says is wrong; a system-freeze cause outside our code.
- **Commit** on the lane branch after each unit: no push, no co-author trailer, stage files by name (Julian's uncommitted `Cargo.toml`, `Cargo.lock`, `README.md`, `.claude/CLAUDE.md`, `assets/`, `tools/y1/*` are never staged). Then `git rebase dev`, and from the main checkout `git merge --ff-only <branch>`. If that's blocked, write "dev fast-forward pending" in the progress file.
- **ordo status** (the sessions run in ordo panes; `tools/y2/manager.ps1`, a script with no model, relaunches them): first thing in a session, `ordo status "WORKING <unit>"`. When you stop to wait on Julian: `ordo status "ASK <one line>"`, then back to `WORKING`. Never run `/clear` or start another session yourself.
- End of session: progress file (what's done, what's left, the advisor's calls in one line each), commit, fast-forward, a phone notification "Disk Atlas Y2 lane <X>: unit <id> done", then the block below. **The very last action** is `ordo status "HANDOFF <next unit>"`, or `ordo status "LANE-DONE"` after the lane's last unit (and after unit Z). Do no further work after the last `ordo status`.

```
NEXT: <next unit id> (the manager relaunches; by hand: tools\y2\launch-lane.ps1 -Lane <X> -Unit <id>)
MODEL: sonnet   ADVISOR: opus   EFFORT: <medium | high>
```

## Shared files (one owner each; others rebase on `dev` before touching them)

| File or piece | Owner | Others |
|---|---|---|
| `state/dnd.rs`, `state/drag_stage.rs` | D | T3 keeps to its own pointer tracking in `app/tabs.rs` and the strip |
| `components/modal.rs` | D (D3 extends it) | H and B call it as it is |
| `views/settings.rs` layout | U | H1 adds nothing there (U1 adds the Experimental row) |
| Saved settings and the new `WindowLayout` | L (L1, first) | U1 adds `experimental.enabled` as one line; B3 puts disk-bar expansion in `WindowLayout` after L1 lands |
| `components/titlebar.rs`, `app/tabs.rs` | T | nobody else |
| `keymap.rs`, `state/keybinds.rs` | L (L3 adds one action) | others add single lines, rebase first |
| `components/sidebar.rs` | B (row text) | D2 adds the bin row's drop target, H1 its menu line: rebase first |
| `state/sources/writing.rs`, `state/menus.rs` "Enable writing" | H | nobody else |
| The storage bar | B | L1's `WindowLayout` holds its expansion |
| `views/explorer.rs` input | L | D touches only its drop and drag call sites; fast-forward small and often |
| Hover tween helper | U (U2) | T uses it once it is on `dev`; until then T tweens its own hover |

Order inside lanes: **H** does H2 and H3 first; H1 after U1 is on `dev`; then H4, H5. **D2**'s foreign-bin drop calls H3's `trash_dir` once that is on `dev` (host bin first). **B3** after L1 is on `dev`.

## Start prompts

Sessions start through `tools/y2/launch-lane.ps1 -Lane <X> -Unit <id>`, which sets the model (Sonnet), the effort from the Units table, the session name `[Y2 - <H|T|D|L|B|U>] Disk Atlas` (with `--remote-control`), `CARGO_BUILD_JOBS=4`, the folder (the lane's worktree once it exists, else the main checkout) and the prompt. `tools/y2/start-all.ps1`, run once in the ordo pane `y2-manager`, opens the panes `y2-h` … `y2-u`, starts each lane's first unit, and then runs `tools/y2/manager.ps1`. A lane's first session creates its worktree with `git worktree add .worktrees/y2-<lane> -b <branch> dev`. The prompt it sends:

```
Lane <H|T|D|L|B|U> of .claude/docs/y2-lanes.md. Do unit <id> only. Read the Rules there, then .claude/docs/y2-progress/lane-<lane>.md if it exists, then spec §0, §1 and your lane's section. The spec is approved: no process skills. Use the advisor only at the moments the Rules name. End with the hand-off block and the ordo status the Rules name.
```

## Units

| Unit | Work | Effort |
|---|---|---|
| **H2** | Item 1: HFS and HFS+ writer safety audit, partition handling tests, WSL `fsck` | high |
| H3 | Item 27: `trash_dir`, the foreign bin on HFS+ (NTFS variant ready for Y3) | high |
| H1 | Item 15: the Experimental gate on "Enable writing" (after U1) | medium |
| H4 | Item 29: paste into a writable HFS volume, streamed | high |
| H5 | Item 29: `copy_out` worker pool, within 1.2x of robocopy /MT | high |
| **T1** | Items 5, 17, 18: hover rect, tab fills, folder icons | medium |
| T2 | Item 16: drag area, ellipsis, arrows, snapping scroll strip, motion | high |
| T3 | Item 6: tear-off past the window (a following window) | high |
| **D1** | Item 25 (*R*): spring-loaded folders open | high |
| D2 | Item 27: drop on the Recycle Bin row | medium |
| D3 | Item 24: Windows' conflict flow, both steps | high |
| D4 | Item 28: gather and spread drag animations | high |
| **L1** | Items 19, 20: `WindowLayout`, per-window state, the audit | high |
| L2 | Item 21 (*R*): Explorer's column resizing | medium |
| L3 | Items 7, 26, 22: path box click, search delete, QL full-screen key | medium |
| **B1** | Items 3, 4, 29: row text and ellipsis, light sidebar proposal | medium |
| B2 | Item 23 (*R*): the bar keyed by volume identity | medium |
| B3 | Item 13: the coloured bar, categories, suggestions, Clean up (after L1) | high |
| **U1** | Items 8, 9, 10, 11, 15 row, 29: Settings fixes, responsive rows, min width, light cards, Start with Windows | medium |
| U2 | Item 12 (*R*): accent pill and blur; hover tween helper | medium |
| U3 | Item 14: folder handler, trace plus Linux and macOS | high |

## Unit Z: when all six lanes are done

One Sonnet session (medium) on `dev` in the main checkout: `cargo fmt --all --check`, workspace clippy `-D warnings`, `cargo test --workspace` once, `graphify update .`, dark and light screenshots of each changed screen, then the docs site (spec §8: edit, **preview** deploy, the link to Julian; nothing to production), then `y2-progress/hand-check.md` for Julian: items 1–29, with "Enable writing hidden until Experimental is on" as its own line. It updates the roadmap's Y2 entry and removes the Y2 worktrees once Julian says so. Z keeps a progress file `y2-progress/lane-z.md`; if it nears 80k after the gates, it hands off with `ordo status "HANDOFF Z2"` and Z2 does the docs site and the hand-check list.

## Unit A0 (not a lane): the Y3 writer designs

An **Opus** planning session in the main checkout, started by Julian when he wants (not by the manager): spec §8 A0. It writes `design/y3-ntfs-write.md` and `design/y3-apfs-write.md` and a `y3-lanes.md` draft. Start it with `claude --model opus --effort high` (no advisor) and the prompt:

```
Unit A0 of .claude/docs/y2-lanes.md: the Y3 writer designs. Read spec .claude/docs/design/y2-formats-tabs-drag.md §0.2 (the answers marked Y3) and §8 A0, then x9-hfs-write.md §1-2 for the writable interface, then the atlas-ntfs and atlas-apfs crates by module. Write design/y3-ntfs-write.md, design/y3-apfs-write.md and a y3-lanes.md draft in Y2's lane format. Learn behaviour from GPL/APSL sources' docs and tool output only, never their code. Ask Julian about anything the answers don't settle. End with the hand-off block.
```
