# X3 lanes: the work plan for `design/x3-polish-speed-formats.md`

Four sessions in parallel, each in its own worktree, run like the X2 lanes. Written by the Opus lead on 2026-11-19. No Fable needed unless a stop-and-ask case below comes up.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **L** chrome and list | `.worktrees/x3-l` / `x3-l-chrome` | **Sonnet** | spec §2 |
| **S** system and search | `.worktrees/x3-s` / `x3-s-system` | **Opus** | spec §3, and the `unsafe` review for every lane |
| **P** preview, installer, brand | `.worktrees/x3-p` / `x3-p-preview` | **Sonnet** | spec §4 |
| **F** formats | `.worktrees/x3-f` / `x3-f-formats` | **Sonnet** | spec §5 |

Only lane S uses Opus. Lanes L, P and F never use Opus, as lead or as subagent.

## Rules for every session

1. **Start**: read this file's "Rules", your lane table, your progress file `.claude/docs/x3-progress/lane-<l|s|p|f>.md` (create it in your first session) and only the spec sections your unit names (always spec §0). Run `git branch --show-current` (it must be your lane branch), then `git fetch . && git rebase dev` when your tree is clean. Do the "Asks" other lanes left for you first.
2. **One unit per session.** Never start the next unit.
3. **Context budget.** Opus: stop before 70k tokens. Sonnet: stop before 100k. If a unit will pass it, stop at the next commit and hand off the rest. Keep context small: `graphify query` or Grep before reading, read ranges not files, never dump command output.
4. **Who does the work.**
   - Lane S (Opus lead): Opus does root-cause debugging and reviews every `unsafe` line by line. Anything the spec specifies well enough goes to `opus-engineer` (runs on Sonnet) or `sonnet-builder`, one at a time, with a brief giving the spec section, the files it owns, the checks to run, and "stop after 2 failed attempts and report". Opus reviews the diff.
   - Lanes L and P (Sonnet lead): build inline. Use `sonnet-builder` only for a self-contained piece whose brief is much shorter than the work. `unsafe` goes to `opus-engineer` and is left as an ask for lane S's review.
   - Lane F (Sonnet lead): `opus-engineer` builds each reader from the spec and the format's public documentation; the lead reviews the diff against CLAUDE.md rule 2 (every disk value checked, no panics, bounded loops) and integrates. `unsafe` (F1) is an ask for lane S.
   - Every lane: `haiku-runner` for mechanical work (GPL headers, literal sweeps, fmt/clippy runs and reports).
   - Never pass `model: opus` to a subagent. One subagent at a time.
5. **Checks per task**: `cargo check -p <crate>`, the focused tests, and one dark screenshot of the running app when there is something to see (`tools/screenshot/shot.ps1 -ProcId <pid> -Print`, run with `powershell.exe`; never target by title). **Per checkpoint** (marked ◆): `cargo fmt --all`, clippy `-D warnings`, `cargo test --workspace`, and light and dark screenshots of the changed screens. Then rebase on `dev` and run `git -C X:/Documents/Coding/Projects/Desktop-Apps/Cargo/disk-atlas merge --ff-only <branch>`. If the fast-forward fails, rebase again; never force. If the main checkout holds uncommitted work, do not touch it: record "dev fast-forward pending" in your progress file.
6. **Tests: lean** (spec §0.3). Two or three per task with real logic; hostile-input tests and a fuzz target for every reader; none for rendering. Do not run the whole workspace test suite outside checkpoints. Do not fuzz on Windows.
7. **Design**: X1 §0.2 to §0.4 and §9, X2 §0.2. A task with UI is not done until it is animated, checked in dark and light at the checkpoint, uses only theme values, and **the screenshot shows the reported bug gone** (spec anti-goals).
8. **Commit** after each task (no push, no co-author trailer). Append one line to the spec's "Changes during build" only when later work must know.
9. **End of every session, always, in this order:**
   1. Update the progress file: done, left, asks for other lanes, anything surprising, and which of Julian's items (spec numbering) the unit addresses for his end-of-run check.
   2. Commit.
   3. Send a phone notification (load it with ToolSearch `select:PushNotification`): "Disk Atlas lane <X>: unit <id> done, ready to resume". If the tool is not available, say so in the hand-off.
   4. Print the hand-off block:
      ```
      NEXT: /clear, then paste:
      <the lane's start prompt below, with the next unit id>
      MODEL: <opus | sonnet>   EFFORT: <medium | high>
      ```
10. **Stop and ask Julian** (notification, then wait) when GPUI 0.2.2 cannot do what the spec assumes, a fix would need patching GPUI, a dependency fails the licence or freshness check with no alternative, a test image only Julian can provide is needed (F5), or the spec contradicts the code in a way that changes a public interface.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree.

```
Lane L of .claude/docs/x3-lanes.md. Do unit L<n> only. Read the Rules there, then .claude/docs/x3-progress/lane-l.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane S of .claude/docs/x3-lanes.md. Do unit S<n> only. Read the Rules there, then .claude/docs/x3-progress/lane-s.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane P of .claude/docs/x3-lanes.md. Do unit P<n> only. Read the Rules there, then .claude/docs/x3-progress/lane-p.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane F of .claude/docs/x3-lanes.md. Do unit F<n> only. Read the Rules there, then .claude/docs/x3-progress/lane-f.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane L (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| L1 ◆ | Top bar heights and drag (bar and path field), path field growth, compact Themes, Space hotkey, no Home in This computer, launch location. | 2.1 | Sonnet / medium | Fast-forward `dev` when it passes: S2 works on the same caption |
| L2 ◆ | Program icons, folder-look switch, ellipsis and column widths (*R*), space map menus and right-click. | 2.2 | Sonnet / medium | Shell icon `unsafe`: opus-engineer, ask S |
| L3 ◆ | Customizer drag with live reflow; hidden extra sidebar items. | 2.3 | Sonnet / **high** | Label smart folders need S3's index; until then they run the current search |
| L4 ◆ | Storage bar everywhere, collapsed, with the kind split; L motion pass. | 2.4 | Sonnet / medium | After S3 is on `dev`, or used/free only plus an ask |

## Lane S (Opus)

| Unit | Work | Spec | Model / effort | Who builds |
|---|---|---|---|---|
| S1 | The freeze of other apps, the quit timeout; `X:\da_shot`. | 3.1 | Opus / **high** | Opus debugs; sonnet-builder for the window-probe script and a plain fix |
| S2 ◆ | Alt-Tab, taskbar and Seelen thumbnails, PowerToys; the plain-words explanation; one iPhone. | 3.2 | Opus / medium | opus-engineer for HWND work; Opus reviews `unsafe` |
| S3 ◆ | Search engine: launch indexing, cache, catch-up, watcher, scoped walk, `kind_totals`, memory and timing numbers. | 3.3 | Opus / **high** | opus-engineer; Opus reviews concurrency and the cache format |
| S4 ◆ | Index service (USN), pipe protocol, installer entry points; suggestions from real values (*R*). | 3.4 | Opus / **high** | opus-engineer: service and `unsafe`; Opus reviews |

At the start of every S session, before the unit: review any `unsafe` other lanes left as asks in `lane-s.md` (L2's shell icons, F1's volume calls, P4's shortcuts if COM), record "accepted" or the fixes, and commit them on the asking lane's branch only if that lane's progress file says it is parked; otherwise write the fixes as an ask back.

## Lane P (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| P1 | Text and binary fallback, `.log`; zoom and pan; video play/pause overlay. | 4.1 | Sonnet / medium | |
| P2 ◆ | Office readers: `.doc`, `.xls`, `.ppt`, RTF, ODF, iWork. | 4.2 | Sonnet / **high** | opus-engineer builds the binary parsers |
| P3 | Logo, icon, banner. | 4.3 | Sonnet / medium | |
| P4 ◆ | Installer and uninstaller with every dependency. | 4.4 | Sonnet / **high** | After S4 (service entry points) and P3; if S4 is not on `dev`, build without the service checkbox and leave an ask |

## Lane F (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| F1 ◆ | NTFS volumes through Windows, letterless volumes, BitLocker "Unlock…" hand-off. | 5.1 | Sonnet / medium | opus-engineer: volume calls; ask S to review |
| F2 ◆ | VHD, VHDX, VMDK, VDI. | 5.2 | Sonnet / **high** | opus-engineer |
| F3 | XFS. | 5.3 | Sonnet / **high** | opus-engineer |
| F4 ◆ | Btrfs. | 5.4 | Sonnet / **high** | opus-engineer |
| F5 ◆ | LUKS and BitLocker unlock. | 5.5 | Sonnet / **high** | Ask Julian for test images first; ask S to review the key handling |

## Cross-lane waits

- L1 first among UI work on the caption; S2 rebases on it.
- L4 after S3. Label smart folders (L3) use S3 when it lands.
- P4 after S4 and P3.
- Every `unsafe` from L, P and F waits for lane S's review before its fast-forward.
- A lane that is blocked takes its next unblocked unit and records the swap in its progress file.

## When all four are done

One Sonnet session on `dev` (medium): full batched checks, both themes on every screen, the spec's 31 items walked one by one against the running app, `x3-progress/hand-check.md` written for Julian (what needs his hardware or setup: iPhone, the index service install, the installer on a clean user, BitLocker and LUKS images, CPM and Seelen running for an hour), the roadmap updated, and the X3 worktrees removed after Julian says so.
