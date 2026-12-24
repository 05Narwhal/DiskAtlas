# Y6 plan: reliable

From `y6-spec.md` (approved by Julian, 2026-12-23). A lane reads this file, its own file in `.claude/docs/y6/`, and its progress file. Nothing else unless its unit names it.

| Lane | File | Branch | Units | Starts after |
|---|---|---|---|---|
| **I** Index, freeze, memory | `y6/lane-i.md` | `y6-i-index` | I1 to I8 | at once, alone |
| **B** Bugs and small additions | `y6/lane-b.md` | `y6-b-bugs` | B1 to B8 | I6 |
| **K** Proof, power cuts, speed | `y6/lane-k.md` | `y6-k-proof` | K1 to K10 | I6 |
| **X** Transfers | `y6/lane-x.md` | `y6-x-transfers` | X1 to X6 | I8, K7 |
| **E** Eject, background, tray | `y6/lane-e.md` | `y6-e-eject` | E1 to E6 | I6, B3 |
| **T** Qwen tester (local) | `y6/lane-k.md`, last section | none | T1, T2 | K6 |
| **S** Split the giant files | `y6/lane-s.md` | `y6-s-split` | S1 to S3 | I8, B8, K10, X6, E6 |
| **Z** Gate | below | dev | Z | all |

Stage 1 is lane I to unit I6 and the early release. After that three lanes run. The manager raises the cap to at most 5 Claude lanes (`ctl.ps1 -Do set-option`, `maxLanes`; the Qwen lane counts as one more) only when the waiting lane shares no file with a running one and the weekly budget is on pace. It lowers it again when that stops being true.

## Running inside Y5's run (from 2026-12-24)

Julian, 2026-12-24: Y6 starts now, and what is left of Y5 is finished inside it. **Status: started 2026-12-24, 08:33** (lanes P, O, K and Y; N got N6b, RL1 and N7; L6 left lane L). The lanes below were added to the running Y5 supervisor with `ctl.ps1 -Do add-lane`. `tools/y6/plan.psd1` is not started: a second supervisor would share the panes, accounts and admin runner. Where this section and the rest of this file differ, this section counts.

**New names.** Y5 already used the ids I1, B1, E1, S1 to S5, T1 and T2, and most lane letters. The lane files keep their own numbers; the run uses these:

| Lane file | Lane letter | Units in the run | Branch |
|---|---|---|---|
| `y6/lane-i.md` I1 to I8 | P | IX1 to IX8 | `y6-i-index` |
| `y6/lane-b.md` B1 to B8 | O | BG1 to BG8 | `y6-b-bugs` |
| `y6/lane-k.md` K1 to K10 | K | K1 to K10 | `y6-k-proof` |
| `y6/lane-e.md` E1 to E6 | Y | EJ1 to EJ6 | `y6-e-eject` |
| `y6/lane-x.md` X1 to X6 | X | X1 to X6 | `y6-x-transfers` |
| `y6/lane-s.md` S1 to S3 | the lane that is free | SP1 to SP3 | `y6-s-split` |

**Order.** At most 6 Claude lanes, on both accounts. `add-lane` ignores the cap and has no "starts after", so only units that can start now are added; the manager adds the rest with `add-unit` when their condition is met.

| When | Units |
|---|---|
| Now, beside L and N | IX1 to IX6; BG1, BG2, BG4, BG6, BG5, BG3 in this order; K1, K10; EJ1 |
| N has finished N6b (the index-split fix, split off N6) | RL1 (below), then N takes L6 as **N7**, since it is the same work as N6 for other formats. L keeps L11 and L13 |
| K2 to K5, one format group at a time | when no lane of Y5 still edits that group's crates: HFS, NTFS and APFS after RL1; ext, XFS, Btrfs and F2FS after L13 and N7 |
| K7 | after K1, with the other lanes paused for the measurement |
| EJ2 to EJ6 | after EJ1; EJ4 to EJ6 also after IX6 |
| IX7, IX8, BG7, BG8 | after IX6, BG3 |
| X1 to X6 | after IX8 and K7 |
| SP1 to SP3 | last, alone |
| Z | when every lane is done: Y5's unit Z and this file's, as one gate |

**RL1: release the data-loss fixes** (Julian, 2026-12-24: right after Y5; the earlier moment, after N6, is the lead's proposal). On its own branch from `dev`: the `$MFT` list fix and N6's index-split fix (`atlas-ntfs`), the stale extent fix (`atlas-f2fs`), the names ending in a dot or space (host operations). It checks each fix with its own regression test, runs Y5's Z steps 2 and 4 for what ships, checks whether the published `atlas-ntfs` has the bugs, and prepares APFS writing and the library docs as experimental. Then it asks Julian (`irreversible`). Nothing goes out before the answer. The test data cleanup stays in Z.

**N7: one of the first units of Y6's new setup** (Julian, 2026-12-24: moved out of Y5; it does not start in this run, and this replaces "then N takes L6 as N7" below). It is row **L6** of `y5-lanes.md` (effort high); K2 to K5 for ext, XFS, Btrfs and F2FS wait for it. None of it was built as of 2026-12-24 (checked on the four crates' `main`). With the Open blocks of `y5-progress/lane-l.md` and `lane-a.md`:
- `capabilities()`, `volume_uuid()`, `link_count()` (lift the inherent method of XFS, Btrfs and F2FS) and `health()` on the `FileSystem` trait, read and write mounts, for ext, Btrfs, XFS and F2FS, a test per verdict.
- Btrfs (`write/commit.rs`) and F2FS (`write/engine.rs`) refuse a volume that is not clean with `Unsupported`; the rule on `Error::ReadOnly` says `ReadOnly`. The log-root test in Btrfs's `write/extras_tests.rs` already accepts either.
- XFS `health()` takes "can be written" from the writer's own decision: `Replayed` covers our log (writable) and Linux's (refused).
- The app already shows the Properties rows "Writing" and "Names" from `health()` and `link_count()` (built in lane A, not screenshotted). Screenshot them, dark and light, once a crate returns a verdict.

**Which rules apply.** Y5's rules in `y5-lanes.md`, because the running supervisor checks them:
- Hand-off by hand as in Y5, progress in `.claude/docs/y5-progress/lane-<letter>.md`, open items as `missing:` or `unverified: <what> -> <owner>`. `finish-unit.ps1`, `advise.ps1` and the labels BLOCKING, DEFERRED, ACCEPTED and INVALID do not exist yet.
- The built-in advisor (`/advisor opus`) at the moments named under "Rules for every session".
- Worktree `.worktrees/y5-<letter>`, test data and admin scripts in `X:\disk-atlas-testing\y5-<letter>\` and `tools/y5/`: the admin runner accepts no `y6` folder.
- From this file: one unit per session, the shared files table, the crates rule and "no unit makes a benchmark worse".

**The preparation steps** P2 to P7 and P10 change tooling that is in use, so they wait for the next pause of the run. P1 (commit the tooling), P8 and P9 can be done before that.

## Carried over from Y5

Checked against the lanes' last Open blocks on 2026-12-24, 07:40. Lanes L and N were still working; Z adds what they leave.

| What Y5 left | Goes to |
|---|---|
| Hop: a resume within 15 s of a killed sender is told Busy. Hop: small files at about half of robocopy's speed (1,100 against 2,170 files/s, target 80 %) | B8 |
| Names the host walk leaves out (not UTF-8, reserved) are skipped by a copy without offering a rename. Two tests that fail only in the full parallel run (`watchdog::tests::a_scope_names_the_work...`, `state::sizes::tests::live::a_file_created_outside...`). The opened folder shown as a row above Local Disk. The footer's cut-off refusal, the tooltip over the context menu and the phone glyph in Transfers, if N6 left them | B7 |
| The test pipe cannot paste, open a row menu, type a password, enter an archive, drive a second window or open the storage page. This is why much of Y5 stayed `unverified` | K10 |
| 82 different `unverified` items owned by Z | K10 sorts them; those a script can check go to the tester, the rest to `hand-check.md` |
| `tar.xz` writing has no benchmark | K7 |
| "Cannot be written" and its reason shown in the disk strip before a write; whether Preview stays on a narrow toolbar | Y7 |

**Known limits, no unit:** per-folder encryption of ext4 and F2FS (fscrypt; Julian, 2026-12-23), ZFS files (after T2), LZMS and solid `.esd` in WIM (only if Julian wants it), EROFS metadata compression and 48-bit layout (no public layout), Btrfs multi-device writing and snapshot changes, XFS realtime writing, writing mirrored or parity Storage Spaces, sets inside LUKS on other images than raw, EFS recovery agents with DESX and 3DES (Julian, 2026-12-24).

**Engine API left by A3** (`atlas-fs-core/docs/api-review.md`): `ProblemCode`, a common view of permissions, a transaction type, vectored reads. Not scheduled. Decide after K9, when the writers have settled.

## Before Y6 starts

Done by a lead session after Y5's unit Z, one at a time. `tools/lanes-next` is in use until then, so none of this happens earlier.

| Step | Done when |
|---|---|
| P1 Protect the tooling | Every changed file in `tools/lanes-next`, `tools/astera` and `tools/y5` is reviewed and committed. `test-wmux.ps1` passes and is run before every plan. |
| P2 Remove old run systems | The ordo and Astera code paths, scripts and manager files are gone. `test-wmux.ps1` still passes. Nothing outside the tooling calls them (searched). |
| P3 Opus advisor lane | `advise.ps1` takes a question, a diff and note files. It starts one fresh Opus session in the advisor tab, writes the answer to `<Data>\advice\<id>.md`, returns it to the lane and closes the session. Questions queue. The lane's built-in advisor is off. |
| P4 Lean lane profile | Lane sessions start without ECC, Superpowers, Firecrawl and other plugins they never use. The start size is measured before and after. Julian's normal sessions are unchanged. |
| P5 Weekly budget | The supervisor compares the weekly usage of both accounts with the time left. Ahead of pace, it starts no new lane; far ahead, it pauses the last lane in `LaneOrder` at its next hand-off. |
| P6 One finish command | `finish-unit.ps1` rebases, runs the unit's gates, checks the progress entry and Open block, merges to `dev`, deletes the unit's test data and only then sets the hand-off status. It names whatever is missing. The supervisor's gate (`lanes.psm1`, about line 1700) accepts only `missing:` and `unverified:` lines today; it learns the four labels below in the same step. |
| P7 Qwen 4 | `llama.json`, `llama-start.ps1` and `profiles.json` use `X:\Documents\LLM's\Qwen4-35B-A3B-GGUF\UD-Q5_K_M`. Memory use, speed and one real tool call are measured with no game running. If it does not fit, Qwen 3.6 stays and Julian is told. |
| P8 Instruction files | `CLAUDE.md`, `.claude/CLAUDE.md`, `orchestration.md` and the rule files hold only current rules, without contradictions. History moves to the roadmap. Julian sees the difference before it is committed. |
| P9 Commit check | A `commit-msg` hook in `tools/hooks` refuses Claude co-author and session lines, here and in every `atlas-*` repo. |
| P10 Rehearsal | Two toy lanes go through a question, advice, a hand-off, an account switch and an admin job. |

## Rules for every session

- **One unit per session.** If the unit does not fit, stop at a working point, commit, and hand off the same unit with what is left.
- **Look first:** `graphify query`, then Grep, then focused reads.
- **Advisor** (`advise.ps1`): the approach of a unit marked **A**, the same failure twice, and before committing `unsafe` code, a writer, the service or anything that decides what gets deleted. Not for anything else.
- **No subagents and no process skills.** The plan is approved.
- **No Claude line in any commit.** Commit freely on your branch. Never push or publish.
- **Tests:** a few per unit, aimed at hostile input, the bug's own repro and the "Done when" line. Every fixed bug gets a regression test.
- **UI is accepted only by a screenshot** of the running window, dark and light, on a scratch profile: set `APPDATA` and `LOCALAPPDATA` to a folder under `X:\disk-atlas-testing\profiles\`, plus `DISK_ATLAS_INSTANCE` for the pipe. `DISK_ATLAS_INSTANCE` alone only renames the instance, and the app then writes Julian's real settings, found by process id. Never take focus from Julian.
- **Speed and memory claims** name their measurement. No unit makes a K7 benchmark worse.
- **Never write a real disk.** Elevated disk scripts dot-source `tools\y5\vhd-only.ps1` and call `Assert-TestDisk`. Elevated work goes through `ask.ps1 -Kind admin`.
- **Test data** goes only to `X:\disk-atlas-testing\y6-<lane>\`. Say so before using more than 20 GB. Delete it at hand-off.
- **Crates:** engine work happens in the crate's own repo, in a worktree on branch `y6-<lane>`, merged into its `main` before hand-off. README and capability rows change in the same commit.
- **Questions:** `ask.ps1` with a category, short options, `-Recommend` and `-Because`. Never end a turn waiting for an answer that does not block you.
- **Hand-off:** `finish-unit.ps1`. The progress entry says what was done, which files changed, the test results, decisions, and the Open block. Each open item is **BLOCKING** (Z may not pass), **DEFERRED** (names the unit that takes it), **ACCEPTED** (known limit, with the reason) or **INVALID** (not a real problem, with the reason). One line each: `BLOCKING: <what> -> <unit>`, `ACCEPTED: <what> -> <reason>`; or `none`. Then:

```
NEXT: <next unit id>
MODEL: sonnet   ADVISOR: opus   EFFORT: <medium | high>
```

## Shared files

| File | Owner | Others |
|---|---|---|
| `state/index_*.rs`, `search/`, `sizes/` | I | nobody |
| `state/transfers.rs`, `state/transfer_queue.rs`, `views/transfers_window.rs`, `ops/` | X | I8 adds its finish notice before X starts |
| `crates/index-service`, `platform/resident.rs`, the installer's service step | E | I7 only through the app's own index code |
| `components/sidebar.rs` | E (eject buttons) | nobody |
| `views/explorer.rs`, `state/sources.rs`, `state/sources/writing.rs` | S at the end | others keep changes small and rebase often |
| Settings window | B | others add single rows |
| `atlas-fs-core` | K | nobody |
| Writers in `atlas-*` crates | K | nobody |

## Unit Z: the gate

1. Every lane is on `dev`, and every Open item is closed or DEFERRED to a named later phase. No BLOCKING item is left.
2. `cargo fmt --all --check`, workspace clippy with `-D warnings`, `cargo test --workspace`, every changed crate's own checks, K6's full run and K7's benchmarks.
3. The advisor reviews the whole difference of each lane.
4. `hand-check.md`: only what a script cannot check, as a short list for Julian.
5. Changelog, capability page and roadmap are updated.
6. List worktrees and test data with sizes. Delete them only after Julian's yes.
7. Read the freeze recorder's records since the early release. If there are fewer than 7 days, or any PC-wide stall whose cause is Disk Atlas, say so to Julian before the release question.
8. Ask Julian about pushing, the release and publishing crates. Nothing goes out before the answer.

T1 is planned after Z.
