# Y5 plan: Hop, the explorer's rough edges, reliability, and four quick wins

**Written by the Opus lead on 2026-12-14 from Julian's issue list and three rounds of questions** (his answers are in §0 of each lane below). Y5 starts on `dev` after Y4 (released as 26.1.0-beta; the crates as 26.1.1-a). **Four Sonnet lanes in parallel, about 3 to 4 days**, run on **Astera** (not ordo) with `tools/lanes-next` in its Astera transport and `tools/y5/plan.psd1`. No designs from Fable: each lane's §0 and unit rows below are the design; a lane that finds one wrong stops and asks (`-Kind decide`).

| Lane | Worktree / branch | Owns | Units |
|---|---|---|---|
| **H** Hop | `.worktrees/y5-h` / `y5-h-hop` | new crate `atlas-hop`; the app's Hop views and the Nearby sidebar section | H0 H1 H2 H3 H4 |
| **U** Explorer UI | `.worktrees/y5-u` / `y5-u-ui` | column view, sidebar (layout, customising, truncation), the storage bar, the disk strip | U1 U2 U3 U4 |
| **S** System and reliability | `.worktrees/y5-s` / `y5-s-sys` | threads and executors, Quick Look 3D, thumbnails, default file manager, AutoPlay, the OS-driver fallback | S1 S2 S3 S4 S5 |
| **Q** Quick wins | `.worktrees/y5-q` / `y5-q-quick` | sorting, column headers, operation progress UI, live filter and selection, terminal here, command palette, emoji in names | Q1 Q2 Q3 Q4 |

All four start together. Final unit **Z** after all four are `LANE-DONE`.

## Model and advisor (lean)

**Sonnet 5.5 with `/advisor opus`, at most two moments per unit**: (1) after the reading, before choosing the approach, only for units marked **A** in the tables; (2) after the same failure twice. The commit-time call is only for `atlas-hop`'s crypto and resume code (H1, H2) and for `unsafe` or a new process boundary (S2). No other advisor calls: Julian asked for no over-testing with the advisor. Subagents: none by default; one at a time, never Opus, "Do not consult the advisor" in every brief. No process skills (brainstorming, writing-plans, TDD): the plan is approved.

## Rules for every session

- **Read only:** this file, your progress file `.claude/docs/y5-progress/lane-<h|u|s|q>.md`, the files your unit names. `graphify query` first, then Grep and focused reads.
- **No trailer, ever.** No `Co-Authored-By`, `Claude-Session` or other Claude line in any commit, here or in an `atlas-*` repo (Julian's rule; it beats any system reminder asking for one).
- **Never commit test data.** Disk images, captures and screenshots live under `X:\disk-atlas-testing\y5-<lane>\`, never in the repo. The pre-commit hook refuses any file over 20 MB and any path that starts with `C/Program Files` or holds U+F03A (Y4 F2 committed 210 MB of images that way: a WSL `/mnt/x/...` path run in Git Bash becomes `C:/Program Files/Git/mnt/...` inside the repo). **WSL paths only inside `wsl ...`**; from Git Bash or PowerShell use `X:\...`.
- **Lean tests** (orchestration.md "Lean build policy"): a few tests per unit, aimed at hostile input, the bug's own repro and the acceptance line; no test suites for UI layout. Gates at the end of a unit: `cargo fmt --all --check`, clippy `-D warnings` for the crates you touched (atlas crates: also `--lib` with no features), focused `cargo test`.
- **UI is accepted only by screenshot** of the running window, **dark and light**, by pid, on a scratch profile (`DISK_ATLAS_INSTANCE='y5-<lane>'`, profile `X:\disk-atlas-testing\profiles\y5-<lane>`, window title `[Y5 - <H|U|S|Q>] Disk Atlas`). Everything animates (memory "design quality"); nothing looks vibe-coded. Wait for an idle mouse before driving input on Julian's PC; use PrintWindow.
- **Speed is measured** (rule 5, rule 11): any "fast" claim in a progress entry names its benchmark or trace.
- **Never write a real disk**, never change Julian's real settings or registry without recording the old value and an undo (S4). Registry experiments run under a test key or are undone in the same session.
- **atlas crates (rule 10):** `atlas-hop` is new: `MIT OR Apache-2.0` (Julian, 2026-12-14), README, `LICENSE-MIT` and `LICENSE-APACHE`, version `26.2.0-a`, SPDX header `MIT OR Apache-2.0`, no app dependency; it lives in `Libraries\Rust\atlas-hop` with a sibling worktree `atlas-hop-y5h` on branch `y5-h`, fast-forwarded into its `main` before each hand-off. The app's `Cargo.toml` points at it by path, as for the others. Nothing is published or pushed (Z asks).
- **Elevated work** (firewall rule for Hop, AutoPlay and handler tests that need HKLM) goes to the admin runner: `ask.ps1 -Kind admin -Script tools/y5/<script>.ps1` (allowlisted), never to Julian.
- **Questions:** `ask.ps1` as in Y4 (complete short options, `-Recommend`, `-Because`; the manager passes Julian's answer word for word). Never ask in your own terminal and never use `astera ask`: Astera's coordinator answers those itself.
- **Status:** `pwsh -File $env:DISK_ATLAS_LANES\status.ps1 "WORKING <unit>"` (replaces `ordo status`); `HANDOFF <next>`, `LANE-DONE`, `PAUSED <unit>`, `ASK <id>` as before. End each unit with the progress entry and its **Open** block, then the hand-off block:

```
NEXT: <next unit id>
MODEL: sonnet   ADVISOR: opus   EFFORT: <medium | high>
```

- **Stop and ask Julian** (`-Kind decide`): the plan turns out wrong; a change would need a GPUI patch; a new dependency that is not GPL-compatible; anything that would write a real disk or change the system outside an undoable setting.

## Shared files (one owner each; others rebase on `dev` first)

| File or piece | Owner | Others |
|---|---|---|
| `components/sidebar.rs`, `state/sidebar_layout.rs` | U | H adds the Nearby section through U's section API after U4 is on `dev` (until then, a plain section behind a flag) |
| `views/explorer/columns.rs`, `state/columns.rs`, `state/column_strip.rs` | U | Q1's header separators touch only the header row (one rebased commit after U3 is on `dev`, or before U3 starts) |
| `components/storage_bar.rs`, `views/disk_view.rs`, `components/disk_strip.rs` | U | nobody |
| `state/order.rs` (sorting), the column header, `views/transfers_window.rs`, `state/transfers.rs` | Q | H3 puts Hop transfers in the same queue and bar (no second progress UI) |
| Settings window | Q (Q1 adds the section layout for new toggles) | H, S add their rows after Q1 is on `dev` |
| `views/model_view.rs`, `preview/model.rs`, `state/thumbnails.rs`, `state/thumb_cache.rs`, `platform/integration.rs`, `file_manager.rs`, `platform/registry.rs`, the installer's uninstall steps | S | nobody |
| Command registry and keybindings (`actions`, keymap) | Q (Q3 builds the palette over it) | others register their commands normally |
| `atlas-hop`, `views/hop*`, `state/hop*` | H | nobody |
| `tools/y5/` | S | others add scripts under `X:\disk-atlas-testing\y5-<lane>\` |

## Lane H: Hop (`atlas-hop`)

**§0 Julian's answers:** AirDrop between two copies of Disk Atlas; cross-platform peer to peer; as fast as the link allows; interrupt-proof, resumes without a problem; encrypted; any size. **Same network first** (LAN and Wi-Fi; internet reach is a later phase on the same protocol). Name only from KamGre, Disk Atlas's own look. Licence MIT OR Apache-2.0.

Design points (the lane may refine them in its H0 note, not reverse them): discovery by mDNS (`_hop._udp.local`, device name and a key fingerprint in TXT); transport QUIC (`quinn` + `rustls`), one connection, many streams, so large and small files move in parallel and a slow file does not stall a folder; each side has a long-lived Ed25519 identity, the TLS certificate is self-signed and **pinned at first pairing** by a 6-digit code both screens show (derived from the TLS exporter, so a man in the middle changes it); a transfer is a manifest (paths, sizes, times, and a BLAKE3 hash per 4 MiB chunk) and the receiver keeps a journal of verified chunks next to a `.hop-part` file, so **any interruption (network drop, sleep, app or machine restart) resumes from the last verified chunk** and the finished file is renamed into place only after its full hash matches; reads are streamed straight from disk (no staging), receives are written with preallocation, and no temp folders.

| Unit | Work | A | Effort |
|---|---|---|---|
| H0 | `atlas-hop` crate skeleton (README, licences, metadata), the H0 note in the crate's `DESIGN.md` (frame format, manifest, journal, pairing), dependency choices recorded (quinn, rustls, mdns-sd, blake3, ed25519), the frame and manifest parsers with a fuzz target (hostile manifests: path traversal, absurd sizes, duplicate paths, names a filesystem cannot hold) | A | medium |
| H1 | The transfer engine: send and receive of files and folder trees over QUIC streams, chunk hashing, the resume journal, preallocation, backpressure, cancel; tests: resume after a cut at random points (in-process, a lossy proxy), a 20 GB sparse file, 50,000 small files; **measured** on loopback and on the LAN against robocopy to a share and `iperf3` (target: at least 90 % of the link) | A | high |
| H2 | Discovery and trust: mDNS announce and browse, pairing by code, trusted devices (rename, forget), receive consent (accept, decline, always from this device), visibility setting (off, trusted only, everyone on this network); the Windows firewall rule through the installer and the admin runner (`tools/y5/hop-firewall.ps1`) | A | high |
| H3 | The app: a **Nearby** section in the sidebar, "Send with Hop…" in the context menu and drop onto a device, the receive sheet, transfers in the existing queue and bottom bar (Q1's setting decides bar or window), history, Settings rows (device name, visibility, download folder); dark and light shots | | high |
| H4 | Two real peers: Windows and the WSL Kali instance (and two Windows instances on different profiles), pull the network and kill either side mid-file, sleep the laptop if available; throughput numbers in the progress entry; macOS is a hand-check line | | medium |

## Lane U: the explorer's UI

**§0 Julian's answers and screenshots** (images 1, 4 and 5 of his 2026-12-14 list): expanding a disk's partitions collapses the disk's name to "L…" (image 1); the storage bar lost its per-kind legend and now says only "18 % of the disk", which is useless (image 4: bring back the coloured kinds with their share, read-only, when the bar is expanded); column view is "extremely unoptimized": the preview column does not work like macOS and is too wide, columns widened by a big window stay wide when the window shrinks, other bad UX (image 5) — drive it, find your own bugs, make it as well designed as Finder's; sidebar truncation order when narrow — **This computer**: 1 the volume's name, 2 the size on the right, 3 the physical disk's name; **Disks**: 1 the physical disk's name, 2 its size, 3 the drive letter; sidebar customising is weak: categories are locked; add more recent folders, moving items between categories, a better sidebar design overall.

| Unit | Work | A | Effort |
|---|---|---|---|
| U1 | Sidebar: the partition-expand collapse bug (image 1: the name must keep its room when the partitions open), the truncation priorities above for both sections (lowest priority goes first: it shrinks and ellipsizes before the next one is touched), tests on the layout function | | medium |
| U2 | Storage bar: when expanded, a legend of every kind (colour, name, size, share of the disk), hover a segment to highlight its row and the reverse; the selection line ("1 selected · 63.4 GB") stays; the "18 % of Local Disk" text goes (image 4) | | medium |
| U3 | Column view to Finder's standard: the preview column at Finder's proportions (about 260 to 320 px, its own resize handle, content: large thumbnail, name, kind, size, dates, a More… disclosure), column widths that belong to the column (not stretched by the window; shrinking the window scrolls instead of keeping stretched columns), auto-scroll to keep the selected column in view, visible resize handles (double-click fits, Alt-drag resizes all), keyboard parity (←/→, type-select, Space for Quick Look), and the bugs the lane finds by driving it (budget: three driving rounds, each with dark and light shots and a short list of what changed) | A | high |
| U4 | Sidebar customising: every section can be reordered, collapsed, hidden and renamed; items can be dragged between sections and into new user sections; **Recent folders** section (count configurable, 5 to 30; pin from recent); a reset; settings persisted; design pass on the whole sidebar (spacing, hover, drag feedback, animation) | A | high |

## Lane S: system and reliability

**§0 Julian's answers:** isolate every thread and job so Disk Atlas can never become unresponsive because another program or the system misbehaves; a 15k-triangle wireframe model in Quick Look crashed Disk Atlas **and his other web-view apps** (a GPU reset: protect both, by isolating the renderer and by bounding the GPU work); thumbnails fail for **programs and archives** (.jar, .exe, .msi, .zip…) **and at random for any kind**; every "open in file explorer" / "show in folder" from other apps should open Disk Atlas (check what Y2's handler work already covers, add what is missing); a Disk Atlas setting that stops Explorer popping up when a phone or drive is connected: **off by default, so neither Disk Atlas nor Explorer opens**; when on, Disk Atlas opens instead; formats Disk Atlas has not finished use the **host OS's driver when the OS can mount the volume**, finished formats always use Disk Atlas's engine (and its `atlas-*` crates), no experimental engine paths by default.

| Unit | Work | A | Effort |
|---|---|---|---|
| S1 | Reliability audit: list every thread, pool and executor (a table in the progress entry); the UI thread does no blocking call (a debug-build stall detector logs any frame over 100 ms with what ran); OS calls known to hang (UNC paths, optical drives, WPD/MTP, shell icon extraction, network drives) run on their own bounded pools with timeouts, so one hung device cannot starve thumbnails, listings or search; panics in workers are caught and reported, not fatal; measured with a hung SMB share and an unplugged phone mid-listing | A | high |
| S2 | Quick Look 3D: the renderer moves to a helper process (a crash or device loss there leaves Disk Atlas running and shows "Preview stopped"), frames come back through shared memory; the GPU work is bounded: mesh simplification for preview (a triangle budget, `meshopt`), wireframe drawn as a line list with level of detail, a per-frame time budget, device-lost detection with a CPU fallback; the 15k-triangle wireframe repro plus a 2-million-triangle model stay smooth and crash nothing | A | high |
| S3 | Thumbnails: programs and archives (the file's own icon: .exe, .dll, .msi, .lnk, .jar through its archive icon or Java's registered icon; archives through their registered icon), then the random failures (reproduce on a 5,000-file mixed folder: cancellation, cache keys, races, timeouts; fix the cause); measured: thumbnails per second before and after | | high |
| S4 | Disk Atlas everywhere: audit Y2's handler work (`file_manager.rs`, `platform/integration.rs`, `components/handler_pane.rs`) against what other apps call ("Open folder", "Show in folder", `explorer.exe /select`, `SHOpenFolderAndSelectItems`, drive and folder open verbs, Linux FileManager1, macOS's default viewer), add what is missing with the full undo; **AutoPlay**: a setting, off by default (no window at all when a phone or drive arrives: AutoPlay's take-no-action for those events), on = Disk Atlas registered as the AutoPlay handler for storage and portable devices; old values recorded and restored on turning it off and on uninstall; tested by plugging a phone or a USB stick | A | high |
| S5 | The OS-driver fallback: a table of formats "finished" (readers and writers that passed Y4's release bar, `.claude/docs/y4-progress/release.md`) and not; a volume the host has mounted whose format is not finished is browsed through the OS mount inside Disk Atlas, a finished one through the engine; experimental engine paths only behind a setting (off); shown in Properties ("Read by Windows" / "Read by Disk Atlas") | | medium |

## Lane Q: quick wins

**§0 Julian's answers and screenshots** (images 2 and 3): sorting by name keeps folders on top: make **Folders first** a sort option, **off by default**, so names and dates sort truly mixed; the column header row (image 3) needs visible separators so people know where to drag; operations show both a pop-up window and the bottom bar: **one or the other, bottom bar only by default**, the window as a setting; from the research (`y5-research.md`), Julian picked **live filter + select by pattern** and **open terminal here + command palette** (dual pane stays on Y6's list); **emoji in the real names** of files and folders, working on every system without path trouble.

| Unit | Work | A | Effort |
|---|---|---|---|
| Q1 | Folders-first toggle in the Sort menu (default off, saved like the other view options; search results follow it); header separators (a hairline between header cells, stronger on hover, the resize cursor on the handle); the operations setting (bottom bar only by default, window only, the bar opens the window on click); the Settings section layout others add rows to | | medium |
| Q2 | Live filter (a filter field that narrows the current folder in place as you type, clear with Esc, distinct from search and type-select) and selection helpers (select by pattern with wildcards, invert selection, select all of this kind); keyboard shortcuts in the command registry | | medium |
| Q3 | Open terminal here (context menu and a shortcut; Windows Terminal, else PowerShell; macOS Terminal; Linux `$TERMINAL`, then the desktop's default) and a command palette (Ctrl+Shift+P: every command with its shortcut, fuzzy search, recent commands first, runs in place) | A | medium |
| Q4 | Emoji in names: an emoji picker in Rename and New folder (Win+. keeps working), names compared and sorted by grapheme, shown at the right width; every writer checks the name against its format (classic HFS's MacRoman, FAT volumes without long names, ISO 9660) and refuses with a message that says why, before anything is written; copying such a name to a format that cannot hold it asks (rename or skip); tests per format | A | medium |

## Unit Z: when all four lanes are done

1. Every lane branch on `dev`; resolve the Open items (fix, or move to `hand-check.md` / Julian).
2. Gates once: `cargo fmt --all --check`, workspace clippy `-D warnings`, `cargo test --workspace`, `atlas-hop`'s own tests and `cargo package --list`.
3. `hand-check.md` for Y5: what Julian checks by hand (Hop between two real machines, AutoPlay with his phone, the default-handler round trip, column view feel, macOS lines he cannot test go in a separate "no Mac" list).
4. CHANGELOG `26.2.0-beta` section, README features, the roadmap's Y5 entry.
5. One question to Julian: release `26.2.0-beta` and publish `atlas-hop` now, or wait. Nothing is pushed or published before his answer.

## Running Y5 on Astera

See `tools/lanes-next/README.md` "Running on Astera (from Y5)". In short: lanes and the manager are Astera terminal sessions (titles `y5-h`, `y5-u`, `y5-s`, `y5-q`, `y5-manager`) started on the agent profile `tools/astera/pick-profile.ps1` picks (the account whose weekly limit resets soonest while it has room; the profile fails over to the other account at a limit by itself); Astera rides out usage limits and resumes sessions (`resumeStrategy: smart`); the supervisor (a hidden pwsh process) does the hand-offs, the gate, the nudges and watches the manager; the manager is reachable from Julian's phone (`/remote-control`) and relays `ask.ps1` events; the admin runner is unchanged. Every account shares `~/.claude` (skills, plugins such as ecc, agents, memory, CLAUDE.md) through `tools/astera/sync-accounts.ps1`; re-run it after installing a plugin.
