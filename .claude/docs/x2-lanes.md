# X2 lanes: the work plan for `design/x2-look-reach-preview.md`

Three sessions in parallel, each in its own worktree, run like the X lanes (`x-lanes.md`). Written by the Opus lead on 2026-11-18. No Fable needed unless a stop-and-ask case below comes up.

| Lane | Worktree / branch | Lead model | Owns |
|---|---|---|---|
| **L** look | `.worktrees/lane-l` / `lane-l-look` | **Sonnet** | spec §2 |
| **S** system and reach | `.worktrees/lane-s` / `lane-s-system` | **Opus** | spec §3, and the `unsafe` review for every lane |
| **P** preview and search | `.worktrees/lane-p` / `lane-p-preview` | **Sonnet** | spec §4 |

Only lane S uses Opus. It holds the leak and crash, the platform `unsafe` (devices, eject, WPD, property store, WIC), and the review of `unsafe` built in other lanes. Lanes L and P never use Opus, as lead or as subagent.

## Rules for every session

1. **Start**: read this file's "Rules", your lane table, your progress file `.claude/docs/x2-progress/lane-<l|s|p>.md` (create it in your first session) and only the spec sections your unit names. Run `git branch --show-current` (it must be your lane branch), then `git fetch . && git rebase dev` when your tree is clean. Do the "Asks" other lanes left for you first.
2. **One unit per session.** Never start the next unit.
3. **Context budget.** Opus: stop before 70k tokens. Sonnet: stop before 100k. If a unit will pass it, stop at the next commit and hand off the rest. Keep context small: `graphify query` or Grep before reading, read ranges not files, never dump command output.
4. **Who does the work.**
   - Lane S (Opus lead): Opus does root-cause debugging and reviews every `unsafe` line by line. Anything the spec specifies well enough goes to `opus-engineer` (runs on Sonnet; for COM, IOCTL, the archive engine, device protocols) or `sonnet-builder` (UI, plumbing), one at a time, with a brief giving the spec section, the files it owns, the checks to run, and "stop after 2 failed attempts and report". Opus reviews the diff.
   - Lanes L and P (Sonnet lead): build inline. Use `sonnet-builder` only for a self-contained piece whose brief is much shorter than the work. `unsafe` goes to `opus-engineer` and is left as an ask for lane S's review (spec §0.3).
   - Every lane: `haiku-runner` for mechanical work (icon SVGs from a given list, GPL headers, token renames, literal sweeps, fmt/clippy runs and reports).
   - Never pass `model: opus` to a subagent. One subagent at a time.
5. **Checks per task**: `cargo check -p <crate>`, the focused tests, and one dark screenshot of the running app when there is something to see (`tools/screenshot/shot.ps1 -ProcId <pid> -Print`, run with `powershell.exe`; never target by title). **Per checkpoint** (marked ◆): `cargo fmt --all`, clippy `-D warnings`, `cargo test --workspace`, and light and dark screenshots of the changed screens. Then rebase on `dev` and run `git -C X:/Documents/Coding/Projects/Desktop-Apps/Cargo/disk-atlas merge --ff-only <branch>`. If the fast-forward fails, rebase again; never force. If the main checkout holds uncommitted work, do not touch it: record "dev fast-forward pending" in your progress file.
6. **Tests**: spec §0 and X1 §0.6. Two or three per task that has real logic, hostile-input tests for every reader, none for rendering.
7. **Design**: X1 §0.2 to §0.4 and §9, spec §0.2. A task with UI is not done until it is animated, checked in dark and light at the checkpoint, and uses only theme values.
8. **Commit** after each task (no push, no co-author trailer). Append one line to the spec's "Changes during build" only when later work must know.
9. **End of every session, always, in this order:**
   1. Update the progress file: done, left, asks for other lanes, anything surprising, and what Julian should hand-check.
   2. Commit.
   3. Send a phone notification (load it with ToolSearch `select:PushNotification`): "Disk Atlas lane <X>: unit <id> done, ready to resume". If the tool is not available, say so in the hand-off.
   4. Print the hand-off block:
      ```
      NEXT: /clear, then paste:
      <the lane's start prompt below, with the next unit id>
      MODEL: <opus | sonnet>   EFFORT: <medium | high>
      ```
10. **Stop and ask Julian** (notification, then wait) when GPUI 0.2.2 cannot do what the spec assumes, a fix would need patching GPUI, a dependency fails the licence or freshness check with no alternative (Y5's libarchive is the likely one), or the spec contradicts the code in a way that changes a public interface.

## Start prompts

Paste after `/clear`, in a terminal opened in the lane's worktree.

```
Lane L of .claude/docs/x2-lanes.md. Do unit L<n> only. Read the Rules there, then .claude/docs/x2-progress/lane-l.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane S of .claude/docs/x2-lanes.md. Do unit S<n> only. Read the Rules there, then .claude/docs/x2-progress/lane-s.md, then the spec sections the unit names. End with the hand-off block.
```
```
Lane P of .claude/docs/x2-lanes.md. Do unit P<n> only. Read the Rules there, then .claude/docs/x2-progress/lane-p.md, then the spec sections the unit names. End with the hand-off block.
```

## Lane L (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| L1 ◆ | Theme engine: theme files, validation, Settings › Appearance picker and Transparency, live reload, glass switch, `docs/themes.md`. No layout change. **Fast-forward `dev` as soon as it passes**: every other UI unit builds on it. | 2.1 | Sonnet / **high** | haiku-runner: the literal sweep. Carry in tokens other lanes added meanwhile |
| L2 | Caption (gear, buttons removed), compact and collapsible command bar, collapsible storage header, top bar in space map, keyboard-only focus rings, path field blur, scrollbar and path field widths. | 2.2 | Sonnet / medium | haiku-runner imports the cog glyph |
| L3 ◆ | Sidebar order with Home and Recycle Bin as pins, resizable width, folder/known-folder/disk icons. | 2.3 | Sonnet / medium | Disk icons use what facts exist; S3 adds bus types later |
| L4 | Column resize and auto-fit, ellipsis and tooltips, overflow fixes, coloured Label menu, folder-look setting. | 2.4 | Sonnet / medium | |
| L5 ◆ | "More" menu, Properties redesign with `MetaProvider`, log window. | 2.5 | Sonnet / medium | "Open in new window" stays hidden until S2 is on `dev` |
| L6 ◆ | Customize toolbar and sidebar in place. | 2.6 | Sonnet / **high** | Reuse E6's drag machinery |
| L7 ◆ | Glass pass over every screen; items 27 and 28 (ask Julian for the two screenshots first); L motion pass. | 2.7 | Sonnet / medium | Last L unit; rebase on `dev` first |

## Lane S (Opus)

| Unit | Work | Spec | Model / effort | Who builds |
|---|---|---|---|---|
| S1 | The leak and the crash (CPM, Seelen), the quit timeout, the missing second Lexar, the memory budget in `performance.md`. | 3.1 | Opus / **high** | Opus debugs; sonnet-builder for the sampling script and the fix if it is plain |
| S2 ◆ | Ctrl+N new windows in one process; no console (Y10); `shell::decode_image` (WIC) for P2. | 3.2 | Opus / medium | sonnet-builder: windows. opus-engineer: WIC, AttachConsole; Opus reviews `unsafe` |
| S3 ◆ | Hot-plug, removable and optical facts, Eject everywhere, empty optical drives, discs through `fs/iso9660`/`fs/udf`. | 3.3 | Opus / medium | opus-engineer: notifications, IOCTLs, Restart Manager; Opus reviews |
| S4 | Archive engine: `ArchiveFs`, formats, extraction cache, caps, fuzz targets, writer. | 3.4 | Opus / **high** | opus-engineer; Opus reviews the caps one by one. Stop and ask if libarchive will not build (Y5) |
| S5 ◆ | Archives in the app: open as folder, Extract, Compress sheet, password sheet, drag out. | 3.5 | Opus / medium | sonnet-builder |
| S6 | Android phones and PTP cameras through WPD; Linux GVfs devices. | 3.6 | Opus / **high** | opus-engineer: WPD COM; Opus reviews |
| S7 ◆ | iPhone and iPad through `idevice` (AFC, house_arrest), from Lumen's code. | 3.7 | Opus / **high** | opus-engineer; Opus reviews |
| S8 ◆ | Labels, ratings and comments sync with Finder, Dolphin and Explorer. | 3.8 | Opus / **high** | opus-engineer: adapters (property store `unsafe`); sonnet-builder: Properties fields; Opus reviews |

At the start of every S session, before the unit: review any `unsafe` other lanes left as asks in `lane-s.md` (P3's job object, P5's preview handler host), record "accepted" or the fixes, and commit them on the asking lane's branch only if that lane's progress file says it is parked; otherwise write the fixes as an ask back.

## Lane P (Sonnet)

| Unit | Work | Spec | Model / effort | Notes |
|---|---|---|---|---|
| P1 | Code highlighting in the pane and Quick Look; one Quick Look button cluster. | 4.1 | Sonnet / medium | Add `syntax_*` tokens to `Colors` (or the theme files if L1 is on `dev`) |
| P2 | Image formats, animated GIF/WebP, RAW previews, WIC fallback. | 4.2 | Sonnet / medium | WIC through S2's `shell::decode_image`; until then the shell thumbnail |
| P3 ◆ | Video and audio player over the ffmpeg sidecar, posters, video thumbnails inside disks, Media section in Properties. | 4.3 | Sonnet / **high** | Port Lumen's `Ffmpeg`; job object via a safe crate or an ask to S |
| P4 | PDF through pdfium; CSV grid. | 4.4 | Sonnet / medium | |
| P5 ◆ | Office: Windows preview handler host plus the built-in fallback renderer. | 4.5 | Sonnet / **high** | opus-engineer builds the handler host; ask lane S to review its `unsafe` before the checkpoint's fast-forward |
| P6 | 3D still render in the pane, 3D thumbnails. | 4.6 | Sonnet / medium | |
| P7 ◆ | Search suggestions from real values, persisted dictionaries, incremental index refresh. | 4.7 | Sonnet / **high** | Read S1's findings in `lane-s.md` first |
| P8 ◆ | Glass and motion pass over every P surface. | 4.8 | Sonnet / medium | After L7 is on `dev`; if not, wait or swap with an unblocked unit |

## Cross-lane waits

- **L1 first.** Other lanes may start before it lands, with units that need no new look: S1, S4, P1 (tokens in `Colors`), P2, P4 engine work. Anyone adding tokens before L1 adds them to `colors.rs` for both themes.
- L5's "Open in new window" after S2. P2's WIC fallback after S2. L3's bus-type icons after S3 (they fall back meanwhile).
- S5 uses L4's columns if they are on `dev`; otherwise the current list.
- P3, P4, P5 and S8 add Properties sections through L5's `MetaProvider`. If L5 is not on `dev`, they write their provider function and leave the wiring as an ask for L.
- P3's job object and P5's preview handler need lane S's `unsafe` review before their fast-forward.
- P7 after S1 (the leak may be in search). P8 after L7.
- A lane that is blocked takes its next unblocked unit and records the swap in its progress file.

## When all three are done

One Sonnet session on `dev` (medium): full batched checks, both themes on every screen, the spec's 35 items walked one by one against the running app, `x2-progress/hand-check.md` written for Julian (what needs his hardware: phones, iPhone, discs, SD cards, UAC, Office installed), the roadmap updated, and the X2 worktrees removed after Julian says so.
