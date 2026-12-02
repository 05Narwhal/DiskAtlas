# Y3 plan: four lanes for the NTFS and APFS writers

**From unit A0 (Opus, 2026-11-28); reviewed by Julian 2026-11-29 (end of this file).** Designs: `design/y3-ntfs-write.md` (lanes F, N, S) and `design/y3-apfs-write.md` (lanes A, F). Julian's answers are in each design's §0. Y3 starts **after Y2's unit Z** (it builds on Y2's Experimental gate H1, `trash_dir` H3, the conflict flow D3 and `WindowLayout` L1). Four **Sonnet sessions in parallel with the Opus advisor**, each lane in its own worktree, kept running by `tools/lanes` (a supervisor script and a Haiku manager, from Y3 on).

| Lane | Worktree / branch | Owns | Units |
|---|---|---|---|
| **F** foundation and platforms | `.worktrees/y3-f` / `y3-f-found` | NTFS §2 (shared interface), §8, §9, §10.2; APFS §8; `tools/y3/` | F0 F1 F2 F3 F4 |
| **N** NTFS writer | `.worktrees/y3-n` / `y3-n-ntfs` | NTFS §3 to §6, §10.1, §10.3 | N0 N1 N2 N3 N4 N5 N6 N7 |
| **S** NTFS security, bin, app | `.worktrees/y3-s` / `y3-s-secure` | NTFS §7, §11 (with §11.1, the global Recycle Bin) | S1 S2 S3 S4 S5 |
| **A** APFS writer | `.worktrees/y3-a` / `y3-a-apfs` | APFS §2 to §7, §9, §10 | A1 A2 A3 A4 A5 A6 A7 |

All four start together. The dependencies below are rebases, not waits, except where a unit says "after".

## Model and advisor

As Y2 (`y2-lanes.md` "Model and advisor"), unchanged: **Sonnet 5.5 with `/advisor opus`**, called only at the three moments (after the reading before choosing an approach, after the same failure twice, before the commit of engine, `unsafe` or shared-file changes), about 3 calls per unit. Subagents: none by default; one at a time, never Opus, "Do not consult the advisor" in every brief.

Most Y3 units are engine units where a subtle mistake corrupts a disk, so the commit-time advisor call (moment 3) is **required for every unit in lanes N and A** and for F1, F4, S2 and S4, with the diff summary and the crash-cut and checker results. Julian may choose an Opus lead session for N2 and A3 (the index writer and the copy-on-write commit, the two hardest units); the table marks them.

## Rules for every session

As Y2's "Rules for every session", with these changes. Where Y2's rules use `ordo status "ASK …"` for questions, or name the Y2 manager scripts, the rules below replace them.

- **Read only:** this file, your progress file `.claude/docs/y3-progress/lane-<f|n|s|a>.md`, your design's §0, §1 and the sections your unit names. NTFS lanes read `y3-ntfs-write.md`; lane A reads `y3-apfs-write.md` and the NTFS design's §2 only. The designs are approved: no process skills, no `Explore` / `caveman-explore`; `graphify query` first, then Grep and focused reads.
- **Never write a real disk.** Every write test runs on images in the scratchpad or `X:\disk-atlas-testing\y3-*`. Julian's own disks are read-only for every lane, including as measurement sources (read them, never enable writing).
- **Clean room (spec §1 rule 8).** Learn behaviour from documentation (Microsoft's, Apple's *APFS Reference*, the Flatcap NTFS docs, tool manual pages) and from **measuring tools' output** (`chkdsk`, `ntfsfix`, `ntfs-3g` tools, `apfsck`, `mkntfs`, `mkapfs`). Never read or copy ntfs-3g, Linux ntfs3, apfsprogs or Apple source code. A measurement goes under the design's "Changes during build" with how it was measured (as X9 C2a did for the HFS order).
- **WSL** (kali-linux): root is allowed (`wsl -d kali-linux -u root`) for installs and loop devices only (F0, F3). Keep Linux builds in a target dir under the WSL home.
- **chkdsk.** Images for Windows' check go into `X:\disk-atlas-testing\y3-queue\` as fixed VHDs with `<name>.expect.json` (NTFS §10.2). The admin lane runs `tools\y3\check-ntfs.ps1` elevated at checkpoints (from 2026-12-01; tools/lanes/README.md "The admin lane"). A unit whose images have no clean report yet is **"done pending chkdsk"** in its progress file and the lane goes on; a failed report reopens the unit first thing in the lane's next session. Ask for a run (`ask.ps1 -Kind admin -Text "chkdsk queue: <n> images from lane <X>" -Script tools/y3/check-ntfs.ps1`, not blocking; it runs without Julian, the result comes back as a message) when a lane has three or more pending.
- **Crash cuts and checkers are the tests that matter.** Lean policy still holds (valid, malformed, hostile per building block), plus: every operation kind gets its crash-cut test and a pass of our checker and the outside checker (NTFS: WSL tools + queue; APFS: `apfsck`).
- **Builds**, **running the app**, **screenshots**, **UI lock** and **commits**: exactly as Y2 (`y2-lanes.md`), with `y3` in every name (`DISK_ATLAS_INSTANCE='y3-<lane>'`, profiles under `X:\disk-atlas-testing\profiles\y3-<lane>`, session names `[Y3 - <F|N|S|A>] Disk Atlas`).
- **Running on its own** (`tools/lanes/README.md`, `orchestration.md` "Autonomous lanes"). A supervisor script and a Haiku manager keep the lanes going; you only keep to these rules:
  - **Status**: first thing, `ordo status "WORKING <unit>"`; the very last action, `ordo status "HANDOFF <next unit>"` or `"LANE-DONE"` (after the lane's last unit and after Z). Nothing after it. Never `/clear` or start sessions yourself.
  - **Julian, mid-work**: anything only Julian can answer, look at or run (a design choice, a screenshot to judge) goes through `& "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question|decide|review|run -Text "<one self-contained line>" [-Options "A|B|C"] -Recommend "<your answer>" -Because "<why>" [-Blocking]`. Every question and decide carries your recommendation (settle it with the advisor first; Julian sees it marked "(Recommended)" and answers once). Elevated scripts (the chkdsk queue, VHDs) go as `-Kind admin -Script tools/y3/<script>.ps1 [-ScriptArgs ...]` to the admin lane instead. Not blocked: go on with the next unblocked work. Blocked: `-Blocking`, then end your turn. The answer arrives as a message `[Julian via manager, re <id>] …`; after a blocking one set `ordo status "WORKING <unit>"` again. Never send a phone notification yourself, not even at the end of a unit (from 2026-12-01: the manager's question is Julian's only notification); never wait in a loop.
  - **Messages you may get**: `[supervisor] …` (you ended a turn without a hand-off, or an error was retried: do what it says), `[manager] …` (a fix or a broadcast), `[Julian via manager] …` (Julian's word). A prompt that ends with "The previous session of unit X ended without a hand-off" is a resume: git status and your progress file first, then finish only what is missing.
  - **Long steps**: run long builds and tests in the background or with a timeout; a step with no visible change for 45 min is reported as stalled.
  - **The Open block (the hand-off check).** Your unit's progress entry (a `## ` heading that names the unit) ends with an Open block, at the start of a line:
    ```
    **Open.** none
    ```
    or one item per line, each with its kind and its owner:
    ```
    **Open.**
    - missing: <spec'd but not built, or a target missed> -> <a later unit of the plan that builds it | Julian e1129...>
    - unverified: <built but not driven or not checked> -> <a later unit | Z | hand-check | chkdsk | Julian e1129...>
    ```
    `missing` work never goes to `Z` or `hand-check`: if no later unit builds it, finish it, or ask Julian (`ask.ps1 -Kind decide`) and give his event id as the owner. `Julian <id>` only after he accepted it. Before your hand-off status the supervisor checks the entry: no entry or no Open block, an item with no valid owner, or "none" while the note says something is not done, not driven, pending, under a target or a guess, holds the hand-off and asks Julian (Fix now / Move / Accept). Fix now comes to you as a message: fix it in the same session, rewrite the Open block, commit, fast-forward, and set the status again. Items with an owner are put into that unit's prompt ("Carried to you…"): finish each one, or list it again in your own Open block.
  - **The branch before the status.** Your branch must be on `dev` (rebased and fast-forwarded) before `HANDOFF` or `LANE-DONE`, or the supervisor holds the hand-off and tells you. If the fast-forward is blocked, say why as a `missing` item.
  - **Never message the manager or another pane yourself**: everything for Julian goes through `ask.ps1`. A question you ask in your last unit holds your `LANE-DONE` until Julian answers (so the answer reaches you); an open question at a `HANDOFF` goes into the next unit's prompt, and its answer comes to that session.
  - **More work after `LANE-DONE`** (Julian or the manager asks): set `ordo status "WORKING <unit or what it is>"` first, write a new `## ` progress entry with its Open block for it, and set `LANE-DONE` again at the end. The supervisor judges the lane again.
- **Stop and ask Julian** (`ask.ps1 -Kind decide`, then the next unblocked work): a measurement contradicts the design; chkdsk or `apfsck` rejects something the design says is valid and the advisor agrees the design is wrong; a real disk contradicts APFS §7.3; a GPUI patch; anything that would write a real disk.

```
NEXT: <next unit id> (the manager relaunches; by hand: tools\y3\launch-lane.ps1 -Lane <X> -Unit <id>)
MODEL: sonnet   ADVISOR: opus   EFFORT: <medium | high>
```

## Shared files (one owner each; others rebase on `dev` before touching them)

| File or piece | Owner | Others |
|---|---|---|
| `atlas-fs-core` `fs.rs`, `error.rs`, `alloc` | F (F1) | N and A use it once F1 is on `dev`; a change they need is a one-line request in F's progress file, or a small commit after rebasing, with the advisor's moment 3 |
| `atlas-ntfs` `write/*`, `lib.rs` | N | S adds `pub mod security;` and its hooks in one rebased commit |
| `atlas-ntfs` `security.rs` and the create path's security hook | S | N3 calls a `SecurityFor` hook that copies the parent's security id until S2 replaces it |
| `atlas-bitlocker` | F (F4) | nobody else |
| `atlas-apfs` | A | nobody else |
| `disk-atlas-lib` `fs/writable.rs` | F | N3 and A3 add their `Content` arm (one each, rebased) |
| `io/device/write_guard.rs`, the helper, the platform targets | F | nobody else |
| `trash_dir` (Y2 H3) | S (NTFS variant) | A uses the HFS+ rule for APFS (one arm) |
| `state/sources/writing.rs`, the confirmation texts | S | A7 adds the APFS lines after S3 is on `dev` |
| Properties views | S | nobody else |
| The Recycle Bin view, `state/recycle.rs`, `fs/bin.rs` listing and restore, `atlas-dsstore` (new, S4) | S | A's APFS `trash_dir` arm is one line in `fs/bin.rs`, rebased |
| Transfer queue copy path | S (S3: streams, attributes, links) | A7 adds the clone call site after S3 |
| `tools/y3/` | F | others add test images to the queue only |

Order inside lanes: **F** does F0, then F1 (first to `dev`: N3, S2 and A3 rebase on it), then F2, F3, F4. **N**: N0, N1, N2 need nothing from F; N3 after F1 is on `dev`. **S**: S1 needs nothing; S2 after N3 is on `dev`; S3 after S2; S4 after S3 (APFS rows appear once A's bin arm is on `dev`; S4 does not wait for it); S5 after N7. **N7** and **S5** were added 2026-12-01 (Julian, e12011038397bf), both before Z. **A**: A1, A2 need nothing; A3 after F1 is on `dev`.

## Start prompts

The lanes run on `tools/lanes` with `tools/y3/plan.psd1` (lanes, units, efforts, prompts: the one Y3-specific file). Start, after the Y3 setup below: `ordo new --name y3-manager --cwd X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas`, then in that pane `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y3\start-all.ps1 -Fresh`. It opens `y3-f`, `y3-n`, `y3-s`, `y3-a` at each lane's first unit, the supervisor pane `y3-super`, and turns `y3-manager` into the Haiku manager. Resume some lanes: `tools\y3\start-all.ps1 -Units N3,A4`. One unit by hand: `tools\y3\launch-lane.ps1 -Lane N -Unit N3 [-Resume]`. A lane's first session creates its worktree with `git worktree add .worktrees/y3-<lane> -b <branch> dev`. The prompt is `Prompts.Unit` in `plan.psd1`.

**Y3 setup (before the lanes, after Y2's Z):** create `.claude/docs/y3-progress/`, point `.claude/CLAUDE.md` at this file, and check the supervisor from inside an ordo pane with `pwsh -File tools\lanes\supervise.ps1 -Plan tools\y3\plan.psd1 -DryRun -Once`. Then Julian runs `tools\y3\check-ntfs.ps1 -Make` elevated once (F0 writes the script, so F0 asks for it through `ask.ps1 -Kind run`).

## Units

| Unit | Work | Design | Effort |
|---|---|---|---|
| **F0** | WSL setup as root (ntfs-3g 2026.9, apfsprogs); `tools\y3\check-ntfs.ps1` (queue, `-Make` base VHDs, read-only attach decision) | NTFS §10.2 | medium |
| F1 | Shared interface, errors, `alloc::Bitmap`, `remove_name` | NTFS §2 | high |
| F2 | Fixed VHDs and UDIF raw DMGs as writable images; the guard for NTFS, BitLocker and APFS partitions | NTFS §8, APFS §8 | high |
| F3 | macOS `authopen` + DiskArbitration target ("not driven"); Linux udisks2 + direct target, loop-device run | NTFS §8 | high |
| F4 | BitLocker reading proven on Windows-made VHDs; `BitLockerTarget` and its refusals | NTFS §9 | high |
| **N0** | Measurements; `$Volume`, `$LogFile`, `hiberfil.sys` readers; the refusals | NTFS §3, §4.1 | high |
| N1 | Clusters, runs encoder, record encoder, MFT allocation and growth, attribute lists | NTFS §5.1–5.3, 5.5 | high |
| N2 | The index B+ tree writer, four collations (**Opus lead suggested**) | NTFS §5.4 | high |
| N3 | Writable mount, reset and dirty bit, commit order, Win32 names, the six operations, `check` | NTFS §4, §5.6, §6.6 (names), §10.1 | high |
| N4 | ADS, hard links, symlinks and junctions, object ids, 8.3 names | NTFS §6.1–6.3, 6.6, 6.8 | high |
| N5 | LZNT1 compressor, compressed and sparse writes, `set_attributes` | NTFS §6.4, 6.5 | high |
| N6 | `$UsnJrnl`, quota flag, `ntfs_write` fuzz target | NTFS §6.7, 6.9, §10.3 | medium |
| N7 | Windows accepts what the engine writes: find and fix what makes its NTFS driver log event 55 on engine-written volumes; success is no event 55 and a passing file stage, not chkdsk's exit code (start from "For lane N's new unit" in `y3-progress/lane-s.md`) | NTFS §4, §12, "Changes during build" (S4, 2026-12-01) | high |
| **S1** | `$Secure` reader, descriptor model, `FileSystem::security`, the Permissions tab read-only | NTFS §7.1, 7.4 | high |
| S2 | `$Secure` writing, inheritance on create, `set_security`, the editor, re-inherit below (after N3) | NTFS §7.2–7.4 | high |
| S3 | The NTFS bin, Enable writing for NTFS, the confirmation, the copy-path carry (after S2) | NTFS §7.5, §11 | high |
| S4 | The global Recycle Bin: every open disk's bin merged with the host's, the Drive column, Empty with one confirmation, Finder's put-back on Mac deletes, `atlas-dsstore` (after S3) | NTFS §11.1 | high |
| S5 | What S2 and S3 left: `$Secure` written to a volume, `set_security`, inheritance on create, re-inherit, the permissions editor; the NTFS bin write, Enable writing for NTFS, the copy-path carry (after N7) | NTFS §7.2–7.5, §11, §12 | high |
| **A1** | Measurements; the space manager writer and internal pool | APFS §4.3, §5.1, §5.4 | high |
| A2 | B-tree writer, object map with snapshot retention | APFS §5.2, 5.3 | high |
| A3 | Transactions, copy-on-write, checkpoints, commit, writable mount and refusals, `check` (**Opus lead suggested**) | APFS §3, §4, §9.1 | high |
| A4 | The six operations, names and hashing, extent references | APFS §5.4, §6.1, 6.2, §7.1 | high |
| A5 | Hard links, symlinks, xattrs, sparse, the xattr carry | APFS §6.3–6.6 | high |
| A6 | Clones and the clone path; snapshots kept and its measurement | APFS §7.2, 7.3 | high |
| A7 | Engine and app wiring, `apfs_write` fuzz target, `mac-check.sh` | APFS §9.3, §10 | medium |

## Unit Z: when all four lanes are done

One Sonnet session (high) on `dev` in the main checkout: `cargo fmt --all --check`, workspace clippy `-D warnings`, `cargo test --workspace` once, `graphify update .`, **a last chkdsk queue for Julian with one image per NTFS feature and the `apfsck` run of every APFS harness**, dark and light screenshots of each changed screen (the Permissions tab, the confirmations), the docs site (as Y2's Z: NTFS and APFS write behind Experimental, **preview** deploy, link to Julian), then the carried items (see below), then `y3-progress/hand-check.md` for Julian: one line per NTFS feature of §0 on a VHD in Windows, BitLocker on a Windows-made VHD, macOS NTFS and the Mac APFS run as "not driven" lines, and APFS "stays Experimental until a Mac run". It updates the roadmap's Y3 entry and removes the Y3 worktrees once Julian says so. Progress file `y3-progress/lane-z.md`; hand-off at 80k as Y2's Z.

**Leftover from N4, built by Z (Julian, 2026-12-01).** N4's re-run (e1130064908225) never happened, so Z builds it, **before** the checks and the chkdsk queue above. This is required work, not a carried item to ask about or move to the hand-check list.

- In `atlas-ntfs` (NTFS design §6; start from the N3 and N4 Open blocks in `y3-progress/lane-n.md`): `link`, `remove_name`, `create_link` (symlink, junction), `write_xattr`, `remove_xattr` on `NtfsWrite`; the `$R` / `$O` upkeep on `remove` and `rename`; the hard-link-aware `remove` / `rename` of §6.2; the `write_support` lines for streams and links; dropping N3's refusal of files with a reparse point, an object id or more than one non-DOS name; the `$UsnJrnl` events for these operations.
- The hard-link count of a Win32 + DOS name pair (e1130124104927): Windows writes 2, the writer 1. `new_item`, `do_rename`, `links::add_link` / `remove_name`, `link_count` and the checker move together.
- Then in the app: NTFS streams and links in the copy path, with the AFP stream mapping (NTFS §11, APFS §6.4).
- As an engine unit of lane N: advisor moment 3 before each commit, a crash-cut test per operation, our checker, the WSL tools and chkdsk images with these features. NTFS lane reading rules apply (`y3-ntfs-write.md`).
- If it does not fit one session, hand the rest to Z2, which finishes this before the remaining Z steps.

**The final check (every plan from Y3 on).** Z's prompt lists every item the hand-off checks carried to Z, `hand-check` or `chkdsk` (from `X:\disk-atlas-testing\y3-run\open-items.jsonl`). Z resolves each: an `unverified` one is driven now or becomes a line of `hand-check.md`; a `missing` one that reached Z is finished now if it is small, else Z asks Julian (`ask.ps1 -Kind decide`) and does not hide it in the hand-check list. Z (or Z2) ends with an Open block whose items may go only to `hand-check`, `chkdsk` or `Julian <id>`. At the last final unit's `LANE-DONE` the supervisor checks that every lane branch is on `dev` and that Open block, writes `X:\disk-atlas-testing\y3-runinal-check.md` (branches, every carried item with its trail, open events), and sends Julian one review event with the counts. Y3 is done when Julian answers it "Done".

## Julian's review of the draft (2026-11-29)

- **AFP stream mapping: kept** (NTFS §11, APFS §6.4): Finder info and resource forks travel as `AFP_AfpInfo` / `AFP_Resource` streams.
- **Four lanes as drafted**, with S4 (the global Recycle Bin, NTFS §11.1) added to lane S.
- **Opus leads for N2 and A3:** not chosen yet; `OpusUnits` in `tools/y3/plan.psd1` stays empty (Sonnet + advisor) until Julian says otherwise.
