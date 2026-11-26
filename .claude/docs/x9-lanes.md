# X9 plan: three lanes in parallel for `design/x9-transfers-write-polish.md`

Julian, 2026-11-26: his 22 findings from copying off his HFS+ disk, plus HFS and HFS+ writing, built by **three sessions in parallel**, each lane in its own worktree. Rules as X6, X7 and X8. Written by the Opus lead on 2026-11-26. No Fable: Julian chose that the Opus lead writes the write design (lane C, C1).

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **A** transfers and media | `.worktrees/x9-a` / `x9-a-transfers` | **Sonnet** | spec §2: items 9, 1, 18, 13, 14, 15, 6 |
| **B** list, field, picker | `.worktrees/x9-b` / `x9-b-list` | **Sonnet** | spec §3: items 3, 4, 5, 21, 8, 7, 11, 12, 20, 19, 10, 16, 2, 22 |
| **C** HFS and HFS+ writing | `.worktrees/x9-c` / `x9-c-write`, plus the atlas crates' `x9-write` worktrees | **Opus** | spec §4: item 17, and the `unsafe` review for all lanes |

Only lane C's lead runs on Opus. Every subagent is Sonnet or Haiku (`opus-engineer` runs on Sonnet).

## Setup

**Once, before any lane (done by the Opus lead on 2026-11-26):** X9 D1 (the drag-out of disk rows) and these two files committed on `dev`, so every worktree has them.

**Each lane's first session:** from the main checkout on `dev`, `git worktree add .worktrees/x9-<a|b|c> -b <branch> dev`, then work in the worktree. The committed `Cargo.toml` uses absolute paths for the atlas crates. Julian's uncommitted `Cargo.toml` (crates.io `26.0.2-a`), `Cargo.lock`, `README.md`, `.claude/CLAUDE.md` and the `assets/` images stay in the main checkout and are never staged.

**Lane C only (C1, once):** the atlas crates are separate git repos under `X:/Documents/Coding/Projects/Libraries/Rust/`, and lanes A and B build against their working trees. So lane C never edits them there. For **every** atlas crate (they point at each other with `../atlas-fs-core` and the like, so all of them must move together): `git -C <crate> worktree add X:/Documents/Coding/Projects/Libraries/Rust/x9/<crate> -b x9-write main`. In lane C's app worktree, point every `atlas-*` path in `Cargo.toml` at `.../Libraries/Rust/x9/<crate>`. **That `Cargo.toml` change is never committed** (lane C stages files by name). At the end of each C unit: commit in each changed crate's `x9-write`, then `git -C <crate> merge --ff-only x9-write` on its `main` (fast-forward only, so A and B pick it up at their next build), then the app side as usual. Every C commit keeps the other atlas crates building (the write interface is additive, with defaults).

## Rules for every session

The X6 rules (`x6-lanes.md` "Rules for every session", X6 changes 1 and 2), the X7 rules (`x7-lanes.md` "Rules" 1 and 2) and X8's list (`x8-lanes.md` "Rules for every session") hold, with `x8` read as `x9`. In short:

- Start by reading this file, your progress file `.claude/docs/x9-progress/lane-<a|b|c>.md` (create it in your first session), spec §0, §1 and only the sections your unit names.
- One unit per session. **Opus stops before 70k tokens, Sonnet before about 100k.** A small unit may take the next one in the same session if under 60k.
- **Offload:** the lead plans, reviews and integrates. Large self-contained building goes to one subagent at a time with a budgeted brief (scope, files, "stop after 2 failed attempts and report"): `opus-engineer` for allocator, B-tree, journal, fork writer, the clipboard's COM threading; `sonnet-builder` for GPUI components and plumbing; `haiku-runner` for check runs, headers and lookups. Never pass `model: opus`.
- **Lean:** a few tests per unit, aimed at the bug or the hostile case (spec "Checks"). No workspace test run in a lane. Focused `cargo test -p <crate> <filter>` and `cargo clippy -p <crate> --all-targets -- -D warnings` before each commit. Full checks once, in unit F.
- *R* items: cause first, with one line in the spec's "Changes during build" before any fix.
- One dark screenshot per visible change: `tools/screenshot/shot.ps1 -ProcId <pid>`, run with `powershell.exe`, never by title.
- Julian is often at the PC. Wait for idle input before moving the cursor. Back up `%APPDATA%\DiskAtlas\settings` before a run that changes it and restore it after. Leave no Disk Atlas running when a session ends. Julian's HFS+ disk is read-only for every lane, and lane C writes only to images until Julian says otherwise for a run.
- Commit on the lane branch after each unit: no push, no co-author trailer. Then rebase on `dev` and `git merge --ff-only` into the main checkout's `dev`. If a file Julian has left uncommitted blocks that, record "dev fast-forward pending" in the progress file.
- `unsafe` from lanes A and B: written with `// SAFETY:`, listed as an ask in the lane's progress file, not fast-forwarded to `dev` until lane C's lead records "accepted".
- **Stop and ask Julian** (phone notification, then wait, going on with the next unblocked unit) when: a fix needs GPUI patched; the drop at the end of a drag cannot avoid a UI-thread wait (§2.1); HEIC needs a C library (§2.5); the accent candidates are ready (§3.7, Julian picks); no outside HFS checker can be set up (§4); a real disk contradicts the format notes.
- End of session: progress file, commit, fast-forward, a phone notification "Disk Atlas X9 lane <A|B|C>: unit <id> done, ready to resume", then:

```
NEXT: /clear, then paste:
<the lane's start prompt below, with the next unit id>
MODEL: <opus | sonnet>   EFFORT: <medium | high>
```

## Start prompts

Paste after `/clear` in a terminal: in the main checkout for the lane's first session (it creates the worktree), in the lane's worktree after that.

```
Lane A of .claude/docs/x9-lanes.md. Do unit A<n> only. Read the Rules there, then .claude/docs/x9-progress/lane-a.md if it exists, then spec §0, §1 and the sections the unit names. End with the hand-off block.
```
```
Lane B of .claude/docs/x9-lanes.md. Do unit B<n> only. Read the Rules there, then .claude/docs/x9-progress/lane-b.md if it exists, then spec §0, §1 and the sections the unit names. End with the hand-off block.
```
```
Lane C of .claude/docs/x9-lanes.md. Do unit C<n> only. Read the Rules there, then .claude/docs/x9-progress/lane-c.md if it exists, then spec §0, §1 and the sections the unit names. Review the unsafe asks in lane-a.md and lane-b.md first. End with the hand-off block.
```

## Lane A (Sonnet)

| Unit | Work | Spec | Effort | Notes |
|---|---|---|---|---|
| A1 | The hang on large transfers (*R*); the drop never waits on the stage. | §2.1 | **high** | Trace first; first suspect is D1's wait at release |
| A2 | The transfer window, stacked queue, per-device queue rule. | §2.2 | **high** | `sonnet-builder` may build the window from the spec; lead reviews with a screenshot |
| A3 | Ctrl+C / X / V across windows and with Explorer, from any source. | §2.3 | **high** | After A2. The STA data object: `opus-engineer` builds, C reviews the `unsafe`. Paste into HFS waits for C6 |
| A4 | Video aspect, photo rotation, thumbnails that stall (*R* ×3). | §2.4 | medium | Ask Julian which videos look wrong if not obvious |
| A5 | HEIC in Quick Look, thumbnails, Properties (*R*). | §2.5 | medium | ffmpeg first; libheif is a stop-and-ask |

## Lane B (Sonnet)

| Unit | Work | Spec | Effort | Notes |
|---|---|---|---|---|
| B1 | The rename field: click outside, spaces, word jumps, underline look (*R* ×2). | §3.1 | medium | The shared word helper serves every text field |
| B7a | Accent: three candidates, six screenshots, send to Julian. | §3.7 | medium | Fits in B1's session if under 60k; do not wait for the answer |
| B2 | Breadcrumb empty space, column widths on volume pages (*R* ×2). | §3.2 | medium | |
| B3 | Ctrl+A then click, no auto-select on return, scroll memory (*R*). | §3.3 | medium | |
| B4 | Marquee selection. | §3.4 | **high** | Uses the name-column rule that B5 also uses: define it here once |
| B5 | Name-column drop targets, spring-loaded folders, the setting. | §3.5 | **high** | Rebase on lane A first if A1 has landed (both touch `state/dnd.rs`) |
| B6 | The file picker: merge `lumen-select`, New folder, search results, filter, clean-up. | §3.6 | medium | Expect the `main.rs` / `single_instance.rs` conflict noted in `x4-progress/lane-s.md` |
| B7b | Apply Julian's chosen accent everywhere. | §3.7 | medium | When his answer is in |

## Lane C (Opus lead)

| Unit | Work | Spec | Effort | Notes |
|---|---|---|---|---|
| C1 | **The write design** → `design/x9-hfs-write.md`, from §4 and the crates' code. Set up the `x9-write` crate worktrees. Find an outside checker (WSL `hfsprogs`/`hfsutils`, a Mac or VM). | §4 | **high** | No code beyond the setup. Read `filesystems.md` HFS/HFS+ notes and only the crate modules the design builds on |
| C2 | `atlas-fs-core` write interface; the engine's bounded block-device write side; classic HFS allocator, B-tree insert/delete, fork writer. | C1 design | **high** | `opus-engineer` builds, lead reviews. Fuzz target for the writer |
| C3 | Classic HFS operations (create folder, copy in, rename, move, delete, overwrite) and our structural checker; the outside checker on written images. | C1 design | **high** | `opus-engineer` builds |
| C4 | HFS+ / HFSX: allocator, B-tree and fork writer on the HFS+ structures (attributes tree where touched), names (decomposition, case rules). | C1 design | **high** | `opus-engineer` builds |
| C5 | HFS+ journal transactions, refusal of dirty volumes, the operations; checker runs. | C1 design | **high** | `opus-engineer` builds |
| C6 | The app: "Enable writing…" and its confirmation, writable reopen through the device helper, New folder / rename / delete / drop / paste into HFS and HFS+ through lane A's queue. | §4 point 9 | **high** | After A2 and A3. `sonnet-builder` may build the UI |

At the start of every C session, review the `unsafe` asks in `lane-a.md` and `lane-b.md`, and record "accepted" or the fixes.

## Cross-lane waits

- **`views/explorer.rs`:** B1, B3, B4, B5 and A3 all touch it. Fast-forward small and often. The lane that edits press or drag handling (B4, B5) rebases on `dev` first. A3 adds its actions with as little change to the press code as it can.
- **`state/dnd.rs` / `drag_stage.rs`:** A1 changes the drop's release path, B5 the targets. A1 goes first. B5 rebases on it.
- **Text fields:** B1's word helper is the only one. A2's window and B6's picker use it.
- **Writes:** A3's paste and B6's New folder go through the same operation calls that C6 makes writable. Until C6, a read-only volume greys them out (§2.3).
- A blocked lane takes its next unblocked unit and records the swap.

## Unit F: when all three lanes are done

One Sonnet session (medium) on `dev` in the main checkout, done by the lane that finishes last. `cargo fmt --all --check`, clippy `-D warnings` on the workspace, `cargo test --workspace` once (and `cargo test` in each changed atlas crate), then dark and light screenshots of each changed screen. It writes `x9-progress/hand-check.md` for Julian: items 1 to 22 to check by eye, including a write test on a **copy** of an HFS+ image and only then, if he wants, his real disk. **It also tells Julian that his main checkout's `Cargo.toml` points at crates.io `26.0.2-a`, which has no write support: either new crate versions are published (his ask) or the path entries come back.** It updates the roadmap's X9 entry and removes the X9 worktrees (app and crates) and branches once Julian says so.
