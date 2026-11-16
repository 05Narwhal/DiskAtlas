# X lanes: the work plan for `design/x1-explorer-parity.md`

Three sessions in parallel, each in its own worktree, each doing what one native session would do: build inline, check little, stop often. Written by Fable on 2026-11-16; from here only Opus, Sonnet and Haiku are needed.

| Lane | Worktree / branch | Lead model | Effort | Owns |
|---|---|---|---|---|
| **W** window and system | `.worktrees/lane-w` / `lane-w-window` | **Opus** | high for W1, W4, W5; medium otherwise | spec §2, §6, §7 |
| **E** explorer | `.worktrees/lane-e` / `lane-e-explorer` | **Sonnet** | medium (high for E7) | spec §3 |
| **Q** Quick Look and search | `.worktrees/lane-q` / `lane-q-preview` | **Sonnet** | medium (high for Q6) | spec §4 |

Only lane W uses Opus, because it holds the crash, the `unsafe` platform code and the privileged service. Lanes E and Q never use Opus, as lead or as subagent.

## Rules for every session

1. **Start**: read this file's "Rules" and your lane table, your progress file `.claude/docs/x-progress/<lane>.md` (create it in your first session), and only the spec sections your unit names. Run `git fetch . && git rebase dev` when your tree is clean. Do the "Asks" other lanes left for you first.
2. **One unit per session.** Never start the next unit. A unit is sized to fit the budget below.
3. **Context budget.** Opus: stop before 70k tokens of context. Sonnet: stop before 100k. If a unit is going to pass the budget, stop at the next commit and hand off the remainder; do not push through. Keep context small: `graphify query` or Grep before reading, read ranges not files, never dump command output.
4. **Who does the work.**
   - Lane W (Opus lead): Opus does root-cause debugging, `unsafe` and security review itself. Everything specified well enough to build from the spec goes to **`sonnet-builder`** (or `opus-engineer`, which runs on Sonnet, for the helper service and COM), one subagent at a time, with a brief of: the spec section, the files it owns, the checks to run, "stop after 2 failed attempts and report". Opus reviews the diff, not the process.
   - Lanes E and Q (Sonnet lead): build inline. Use `sonnet-builder` only for a self-contained piece whose brief is much shorter than the work.
   - Every lane: **`haiku-runner`** for mechanical work: importing icon files, adding GPL headers, registering glyphs or settings from a given list, renames, running fmt/clippy and reporting.
   - Never pass `model: opus` to a subagent. One subagent at a time.
5. **Checks per task**: `cargo check -p <crate>`, the focused tests, one dark screenshot of the running app when there is something to see. **Per checkpoint** (marked ◆): `cargo fmt --all`, clippy `-D warnings`, `cargo test --workspace`, light and dark screenshots of the changed screens, then rebase on `dev` and `git -C X:/Documents/Coding/Projects/Desktop-Apps/Cargo/disk-atlas merge --ff-only <branch>`. If the fast-forward fails, rebase again; never force.
6. **Tests**: spec §0.6. Two or three per task that has real logic, none for rendering.
7. **Design**: spec §0.2 to §0.4 and §9. A task with UI is not done until it is animated, checked in dark, and uses only tokens.
8. **Commit** after each task (no push, no co-author trailer). Append one line to "Changes during build" in the spec only when later work must know.
9. **End of every session, always, in this order:**
   1. Update the progress file: done, left, asks for other lanes, anything surprising.
   2. Commit.
   3. Send a phone notification (load it with ToolSearch `select:PushNotification`): "Disk Atlas lane <X>: unit <id> done, ready to resume". If the tool is not available, say so in the hand-off.
   4. Print the hand-off block:
      ```
      NEXT: /clear, then paste:
      <the lane's start prompt below, with the next unit id>
      MODEL: <opus | sonnet>   EFFORT: <medium | high>
      ```
10. **Stop and ask Julian** (notification, then wait) when: GPUI 0.2.2 cannot do what the spec assumes; a fix would need patching GPUI; a dependency fails the licence or freshness check with no alternative; the spec contradicts the code in a way that changes a public interface.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree.

```
Lane W of .claude/docs/x-lanes.md. Do unit W<n> only. Read the Rules there, then .claude/docs/x-progress/lane-w.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane E of .claude/docs/x-lanes.md. Do unit E<n> only. Read the Rules there, then .claude/docs/x-progress/lane-e.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane Q of .claude/docs/x-lanes.md. Do unit Q<n> only. Read the Rules there, then .claude/docs/x-progress/lane-q.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane W (Opus)

| Unit | Work | Spec | Who builds | Effort |
|---|---|---|---|---|
| W1 | First 20 minutes: `platform/shell.rs` stubs, fast-forward `dev` so E and Q compile. Then the log file sink, panic hook and ring buffer. Then the invalid-handle errors and the crash: follow the hypotheses in order. | 6.6 (signatures), 2.1, 2.2 | haiku-runner: stubs. Opus: debugging | high |
| W2 ◆ | Drag regions on every bar. Window controls cluster with Settings, pin, full screen. Log console window. | 2.3, 2.4, 2.1 | Opus: the hit-test cause. sonnet-builder: controls, then console | medium |
| W3 | Missing drive. `shell.rs` real bodies: `quick_access`, `known_folder`, `icon`, `thumbnail`. Fast-forward `dev` when these four work (E3 and Q3 wait on them). | 2.5, 6.6 | sonnet-builder: drive. opus-engineer: COM; Opus reviews every `unsafe` | medium |
| W4 | Helper crate: protocol, pipe, guards, `--install`, service entry. | 6.4, `provider-protocol.md` elevated-helper part | opus-engineer builds; Opus reviews the X5 guards one by one | high |
| W5 ◆ | App side of the helper: Allow once / Always allow, Settings state, retire the elevated restart. Linux polkit action file. | 6.4 | sonnet-builder; Opus tests the refusal paths | high |
| W6 | Single instance and `disk-atlas <path>`. Default file manager and Win+E registry toggles with exact undo. Global shortcut agent. | 2.7, X1, X2 | sonnet-builder | medium |
| W7 | `shell.rs`: `share`, `open_with`, `set_wallpaper`, `drag_out`. | 6.6 | opus-engineer; Opus reviews `unsafe` | medium |
| W8 ◆ | File picker: `--pick`, `Mode::Picker`, bottom bar, `docs/file-picker.md`. Rebase on `dev` first: this touches the workspace lane E has changed. | §7 | sonnet-builder | medium |
| W9 ◆ | Linux portal backend and switch. Leftover asks from E and Q. | §7 | sonnet-builder | medium |

## Lane E (Sonnet)

| Unit | Work | Spec | Notes |
|---|---|---|---|
| E1 | Icon set (haiku-runner imports from your list). Menu component: icon column, shortcut column, action row, motion. Keyboard-only focus ring. | 3.1, 3.2 (component), 0.4, §9 | |
| E2 ◆ | New menu structure everywhere; remove "open in Explorer". Theme labels and migration. Defaults table. Settings motion. | 3.2, 3.9 | Share, Open with, Set as background rows call the stubs; they light up after W7 |
| E3 | Command bar; move the image buttons. Editable path field. | 3.3, 3.4 | One mount line in `titlebar.rs`; rebase on `dev` first (W2 changed it) |
| E4 ◆ | Delete flow and toast. Recycle Bin row and view. | 3.5, X9 | Verify the `trash` crate's flags first |
| E5 | Pinned section with import and sync. Cloud and app places. | 3.6 | Needs W3's `quick_access` and `icon` on `dev`; if not there yet, build the registry and Linux/macOS parts and leave the Windows import as an ask |
| E6 ◆ | Drag and drop. | 3.7 | |
| E7 | Saved folder sizes: engine reader and writer, then the app side. | 3.11, X8 | Effort high. Hostile-input tests on the reader |
| E8 | Hotkey audit, binding lookup shown in menus and tooltips, Settings › Keyboard with rebinding. | 3.8 | |
| E9 ◆ | Labels. Rotate and Compress actions. A last motion pass over every E surface against §9. | 3.10, 3.3 | |

## Lane Q (Sonnet)

| Unit | Work | Spec | Notes |
|---|---|---|---|
| Q1 | Markdown rendered natively, Rendered / Source control, shared by the pane and Quick Look. | 4.1 | |
| Q2 ◆ | HTML webview pane. | 4.1, X3 | Verify `wry` against GPUI's window handle first; if a child webview cannot be placed, stop and ask |
| Q3 | EXIF and the extra details in the pane and Properties. | 4.3 | |
| Q4 ◆ | Thumbnails: embedded EXIF, SVG/ICNS/ICO, disk cache, shell provider, folder tiles. | 4.4, X11 | Shell provider needs W3 on `dev`; otherwise leave that provider as an ask |
| Q5 | Byte viewer additions. | 4.6 | Read what exists first; add only what is missing |
| Q6 | Search tags: engine predicates and the metadata cache. | 4.5 (engine) | Effort high. Read the filter section of `m4-search.md` first |
| Q7 ◆ | Search tags: chips and suggestions in the field, typed forms, the `label:` tag through lane E's `Labels`. | 4.5 (UI) | Read Lumen's three files named in the spec |
| Q8 | 3D: STL, OBJ, PLY from the existing G0/G1/Q1 designs. | 4.2 | Stop and ask if the designs are missing |
| Q9 ◆ | 3D: glTF/GLB, 3MF. A last motion pass over every Q surface against §9. | 4.2 | |

## Cross-lane waits

- E and Q need W1's stubs: on `dev` within W1's first 20 minutes. Until then E1 and Q1 touch nothing that needs them.
- E3 after W2 (title bar). E5 and Q4 want W3. E2's Share and wallpaper rows want W7. W8 after E6 is on `dev`. Q7's `label:` after E9; if E9 is not merged, Q7 leaves it as an ask.
- A lane that is blocked takes its next unblocked unit and records the swap in its progress file.

## When all three are done

One Sonnet session on `dev`: full batched checks, both themes on every screen, Julian's list walked item by item against the running app, the roadmap updated, the stale `.worktrees/lane-{a,b,c,d1,d2}` and the three X worktrees removed after Julian says so.
