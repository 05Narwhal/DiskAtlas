# X5 lanes: the work plan for `design/x5-release-libraries-media.md`

Four sessions in parallel, each in its own worktree, run like the X4 lanes. Written by the Opus lead on 2026-11-24. No Fable needed unless a stop-and-ask case below comes up.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **S** system | `.worktrees/x5-s` / `x5-s-system` | **Opus** (S3 Sonnet) | spec §2, and the `unsafe` review for every lane |
| **P** Quick Look | `.worktrees/x5-p` / `x5-p-quicklook` | **Sonnet** | spec §3 |
| **L** storage bar, hover, 3D | `.worktrees/x5-l` / `x5-l-bar` | **Sonnet** | spec §4 |
| **K** libraries, then release | `.worktrees/x5-k` / `x5-k-libraries` | **Opus for K1**, Sonnet after | spec §5 |

Only S1, S2 and K1 run on Opus. Every subagent is Sonnet or Haiku.

**Setup (first session of each lane, once):** from the main checkout on `dev`, `git worktree add .worktrees/x5-<s|p|l|k> -b <branch> dev`.

## Rules for every session

The X4 rules (`x4-lanes.md` "Rules for every session" and X4 additions 1 to 4) hold, with `x4` read as `x5`: start by reading this file, your progress file `.claude/docs/x5-progress/lane-<s|p|l|k>.md` (create it in your first session) and only the spec sections your unit names plus spec §0; one unit per session; **Opus stops before 70k tokens, Sonnet before 100k**; one dark screenshot per visible change, `tools/screenshot/shot.ps1 -ProcId <pid>` with `powershell.exe`, never by title; commit after each task (no push, no co-author trailer); at checkpoints (◆) rebase on `dev` and `merge --ff-only` into the main checkout, or record "dev fast-forward pending" if it holds uncommitted work; never pass `model: opus`; one subagent at a time with a budgeted brief ("stop after 2 failed attempts and report"); never leave a Disk Atlas instance running when a session ends.

X5 changes:

1. **Testing is leaner than X4** (spec §0.2): no `cargo test --workspace` in any lane; check and clippy only the crate you touched; run only the tests you added or the module tests of code you changed. Do not rerun a passing check "to be sure".
2. **Hand mechanical work down.** Moves, headers, metadata, READMEs from a template, running a command and reporting: `haiku-runner`. Scoped feature work from a spec section: `sonnet-builder` (only when the lead is Opus; a Sonnet lead builds inline). Subagent briefs say what to report back in under 15 lines.
3. **Regression items (*R*) find the cause first** and write one line in the spec's "Changes during build" before any fix.
4. **End of every session, in this order:** update the progress file (done, left, asks for other lanes, surprises, which of Julian's items the unit addresses); commit; phone notification (ToolSearch `select:PushNotification`): "Disk Atlas lane <X>: unit <id> done, ready to resume"; then print:
   ```
   NEXT: /clear, then paste:
   <the lane's start prompt below, with the next unit id>
   MODEL: <opus | sonnet>   EFFORT: <medium | high>
   ```
5. **Stop and ask Julian** (notification, then wait) when: a Y1 crate name is taken on crates.io; a moved file carries someone else's copyright; GPUI 0.2.2 cannot do what the spec assumes (Y11 glass over video, cursor hiding); a fix would need patching GPUI; a dependency fails rule 7 with no alternative.
6. **Library repos** (lane K) live outside this repo under `X:\Documents\Coding\Projects\Libraries\Rust\atlas-<name>`, each `git init` on `main`, committed as Julian (his git config, no trailer). Never push, never `cargo publish`.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree (the main checkout for a lane's very first session, which creates the worktree).

```
Lane S of .claude/docs/x5-lanes.md. Do unit S<n> only. Read the Rules there, then .claude/docs/x5-progress/lane-s.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane P of .claude/docs/x5-lanes.md. Do unit P<n> only. Read the Rules there, then .claude/docs/x5-progress/lane-p.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane L of .claude/docs/x5-lanes.md. Do unit L<n> only. Read the Rules there, then .claude/docs/x5-progress/lane-l.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane K of .claude/docs/x5-lanes.md. Do unit K<n> only. Read the Rules there, then .claude/docs/x5-progress/lane-k.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane S

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| S1 ◆ | Win+E without Start (*R*), Win+Shift+E default on every platform, Ctrl+C on dev runs (*R*). | 2.1 | Opus / **high** | Builds inline; `unsafe` reviewed in-session |
| S2 ◆ | Indexing that never starts; C: without storage parts (*R*). | 2.2 | Opus / **high** | Publishes the progress and sizes L1 reads |
| S3 ◆ | iPhone: names, Photos entry, sizes over AFC, locked/untrusted message. | 2.3 | Sonnet / medium | Builds inline |

At the start of every S session: review any `unsafe` other lanes left as asks in `lane-s.md`; record "accepted" or the fixes.

## Lane P

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| P1 ◆ | Every MKV on X:\ (*R*), text subtitles in every container, subtitle settings. | 3.1 | Sonnet / **high** | haiku-runner runs the ffprobe survey first |
| P2 ◆ | Autoplay, cursor hide, skip badge, frame stepping, volume curve, top-bar clicks. | 3.2 | Sonnet / medium | After P1 |
| P3 ◆ | Black fill (*R*), Details glass overlay, Ctrl+zoom anchor. | 3.3 | Sonnet / medium | After P2 |

## Lane L

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| L1 ◆ | Storage bar animation (*R*), stuck hover. | 4.1 | Sonnet / **high** | Build against today's indexing state; ask S for the S2 data shape |
| L2 ◆ | GLB and other 3D thumbnails that never generate. | 4.2 | Sonnet / medium | Cause first |

## Lane K

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| K1 ◆ | Name check, `atlas-core`, `atlas-hfsplus`, re-exports, recipe. | 5.1 | **Opus / high** | Opus designs and builds core; haiku-runner does metadata and files |
| K2 ◆ | The other nine filesystems. | 5.2 | Sonnet / medium | haiku-runner moves per the recipe |
| K3 ◆ | Images, partitions, BitLocker, LUKS; `cargo publish --dry-run` on every crate. | 5.2 | Sonnet / medium | |
| K4 ◆ | Release: export script, README and notices, CI, no updater, publish order. | 5.3 | Sonnet / medium | After K3 |

## Cross-lane waits

- K moves code out of `crates/lib`; the re-exports (Y2) keep every other lane's imports working. Other lanes do not edit `crates/lib/src/{fs,image,partition,crypt,io}` or `crates/lib/Cargo.toml` during X5; a needed change there goes to lane K as an ask. L2's 3D parsers (`crates/lib/src/model`) stay in the app's engine and are not moved.
- L1 reads S2's per-volume progress and category sizes; until S2 lands, build against the current state and leave an ask.
- P2 after P1, P3 after P2 (same files). K4 after K3.
- S1 owns `lifecycle.rs`, `platform/resident.rs` and the Keyboard settings page; P1's Subtitles settings page is a new page and does not touch them.
- Every `unsafe` from P, L and K waits for lane S's review before its fast-forward.
- A blocked lane takes its next unblocked unit and records the swap.

## When all four are done

One Sonnet session on `dev` (medium), spec §6: full checks once, both themes on every changed screen, the 22 items walked in the running app, `x5-progress/hand-check.md` for Julian, the roadmap updated, and the X5 worktrees removed after Julian says so.
