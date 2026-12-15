# Y5 plan: Hop, the explorer's rough edges, reliability, the audit, and completing what exists

**Written by the Opus lead on 2026-12-14 from Julian's issue list, his development-priorities list (P0 to P6) and seven rounds of questions** (his answers are in §0 of each lane below). Y5 starts on `dev` after Y4 (released as 26.1.0-beta; the crates as 26.1.1-a). **Eleven Sonnet lanes in two waves, at most six at once, about 2.5 to 3 weeks** (Julian: "All of the changes I added now I want to be in Y5"), run on **Astera** (not ordo) with `tools/lanes-next` in its Astera transport and `tools/y5/plan.psd1`. No designs from Fable: each lane's §0 and unit rows below are the design; a lane that finds one wrong stops and asks (`-Kind decide`).

**Out of Y5** (Julian, 2026-12-14): disk management (partitioning, formatting, cloning, secure erase, SMART: P4, planned later); testing on real devices (planned later: every "real devices" cell stays a hand-check); the macOS CI oracle; building any P3 filesystem (Y5 only studies them).

| Lane | Worktree / branch | Owns | Units |
|---|---|---|---|
| **H** Hop | `.worktrees/y5-h` / `y5-h-hop` | new crate `atlas-hop`; the app's Hop views and the Nearby sidebar section | H0 H1 H2 H3 H4 |
| **U** Explorer UI | `.worktrees/y5-u` / `y5-u-ui` | column view, sidebar (layout, customising, truncation), the storage bar, the disk strip | U1 U2 U3 U4 |
| **S** System and reliability | `.worktrees/y5-s` / `y5-s-sys` | threads and executors, Quick Look 3D, thumbnails, default file manager, AutoPlay, the OS-driver fallback | S1 S2 S3 S4 S5 |
| **Q** Quick wins | `.worktrees/y5-q` / `y5-q-quick` | sorting, column headers, operation progress UI, live filter and selection, terminal here, command palette, emoji in names | Q1 Q2 Q3 Q4 |
| **A** Audit, P0 and P5 | `.worktrees/y5-a` / `y5-a-audit` | capability discovery in `atlas-fs-core`, `docs/capabilities.md` and the per-crate tables, fuzz and differential-test coverage, verify-after-write, the P5 review and its accepted additions, the P3 scope study | A1 A2 A3 A4 A5 |
| **R** Archives and formats (P6) | `.worktrees/y5-r` / `y5-r-formats` | creating ZIP, 7z and TAR; reading WIM, EROFS and Android sparse images | R1 R2 R3 |
| **N** NTFS, APFS, HFS (P1) | `.worktrees/y5-n` / `y5-n-ntfs` | `atlas-ntfs`, `atlas-apfs` (not Fusion), `atlas-hfs`, `atlas-hfsplus` | N1 N2 N3 N4 N5 |
| **L** Linux filesystems (P1) | `.worktrees/y5-l` / `y5-l-linux` | `atlas-ext`, `atlas-btrfs`, `atlas-xfs`, `atlas-f2fs` | L1 L2 L3 L4 L5 |
| **M** FAT, exFAT, UDF (P1) | `.worktrees/y5-m` / `y5-m-small` | `atlas-fat`, `atlas-exfat`, `atlas-udf`, and the repair-inside-a-confirmed-write contract | M1 M2 M3 |
| **V** Linux storage layers (P2) | `.worktrees/y5-v` / `y5-v-layers` | new `atlas-lvm`, `atlas-raid` (MD), `atlas-zfs` (pool and vdev discovery only); the layer stack in the open path | V1 V2 V3 V4 |
| **W** Windows and Apple storage layers (P2) | `.worktrees/y5-w` / `y5-w-layers` | Fusion Drive (APFS multi-device and Core Storage Fusion), new `atlas-spaces` (Storage Spaces), `atlas-ldm` (Dynamic Disks) | W1 W2 W3 W4 |

**Waves** (Julian: two waves, six at a time). Wave 1 starts together: **H, U, S, Q, A, R**. Wave 2 starts lane by lane as a slot frees, in the order **N, L, M, V, W**, each only after **A1** is on `dev` (audit before implementing: its lane's capability rows are the list it works from). The supervisor does it (`MaxLanes = 6`, `StartAfter = @('A1')`). Final unit **Z** after all eleven are `LANE-DONE`. **"Fix everything found"** (Julian): every gap or bug A1 and A2 find in a format becomes a unit of the lane that owns it (wave 2) or is fixed by A itself (formats no lane owns: the images, the encryption layers, the small filesystems).

## Model and advisor (lean)

**Sonnet 5.5 with `/advisor opus`, at most two moments per unit**: (1) after the reading, before choosing the approach, only for units marked **A** in the tables; (2) after the same failure twice. The commit-time call is only for `atlas-hop`'s crypto and resume code (H1, H2), for `unsafe` or a new process boundary (S2), and for any change to a writer, a journal replay or a layer's write path (N, L, M, V, W, A2's verify-after-write): data safety first. No other advisor calls: Julian asked for no over-testing with the advisor. Subagents: none by default; one at a time, never Opus, "Do not consult the advisor" in every brief. No process skills (brainstorming, writing-plans, TDD): the plan is approved.

## Rules for every session

- **Read only:** this file, your progress file `.claude/docs/y5-progress/lane-<h|u|s|q>.md`, the files your unit names. `graphify query` first, then Grep and focused reads.
- **No trailer, ever.** No `Co-Authored-By`, `Claude-Session` or other Claude line in any commit, here or in an `atlas-*` repo (Julian's rule; it beats any system reminder asking for one).
- **Never commit test data.** Disk images, captures and screenshots live under `X:\disk-atlas-testing\y5-<lane>\`, never in the repo. The pre-commit hook refuses any file over 20 MB and any path that starts with `C/Program Files` or holds U+F03A (Y4 F2 committed 210 MB of images that way: a WSL `/mnt/x/...` path run in Git Bash becomes `C:/Program Files/Git/mnt/...` inside the repo). **WSL paths only inside `wsl ...`**; from Git Bash or PowerShell use `X:\...`.
- **Lean tests** (orchestration.md "Lean build policy"): a few tests per unit, aimed at hostile input, the bug's own repro and the acceptance line; no test suites for UI layout. Gates at the end of a unit: `cargo fmt --all --check`, clippy `-D warnings` for the crates you touched (atlas crates: also `--lib` with no features), focused `cargo test`.
- **UI is accepted only by screenshot** of the running window, **dark and light**, by pid, on a scratch profile (`DISK_ATLAS_INSTANCE='y5-<lane>'`, profile `X:\disk-atlas-testing\profiles\y5-<lane>`, window title `[Y5 - <H|U|S|Q>] Disk Atlas`). Everything animates (memory "design quality"); nothing looks vibe-coded. Wait for an idle mouse before driving input on Julian's PC; use PrintWindow.
- **Speed is measured** (rule 5, rule 11): any "fast" claim in a progress entry names its benchmark or trace.
- **Never write a real disk**, never change Julian's real settings or registry without recording the old value and an undo (S4). Registry experiments run under a test key or are undone in the same session.
- **Crate worktrees (every lane):** engine work goes in the crate's repo under `Libraries\Rust`, in a sibling worktree `atlas-<crate>-y5<lane>` on branch `y5-<lane>`, rebased onto the crate's `main` and fast-forwarded into it before your hand-off (several lanes share crates in Y5: rebase first, always). Every crate repo uses the same pre-commit hook (`core.hooksPath` set to this repo's `tools/hooks`; a new crate sets it when created).
- **Real disks under the admin runner:** every elevated script that touches disks (Storage Spaces, Dynamic Disks, firewall-free VHD work) dot-sources `tools\y5\vhd-only.ps1` and calls `Assert-TestDisk` for each disk number before acting: it refuses any disk that is not a VHD or VHDX file under `X:\disk-atlas-testing`. A script that skips it is a stop-and-ask.
- **atlas crates (rule 10):** `atlas-hop` is new: `MIT OR Apache-2.0` (Julian, 2026-12-14), README, `LICENSE-MIT` and `LICENSE-APACHE`, version `26.2.0-a`, SPDX header `MIT OR Apache-2.0`, no app dependency; it lives in `Libraries\Rust\atlas-hop` with a sibling worktree `atlas-hop-y5h` on branch `y5-h`, fast-forwarded into its `main` before each hand-off. The app's `Cargo.toml` points at it by path, as for the others. Nothing is published or pushed (Z asks).
- **Filesystem and layer work (A, N, L, M, V, W, R).** Julian's guidelines hold for every unit: audit before implementing (code, tests, docs, `release.md`); a feature is never "done" because a module or API exists; every cell of the capability matrix says how it is known (*implemented, partial, generated images, real images, real devices, not supported*); data safety over speed and breadth; native tools as differential oracles (WSL: `e2fsck`, `xfs_repair -n`, `btrfs check`, `fsck.f2fs`, `fsck.fat`, `fsck.exfat`, `lvm`, `mdadm`, `zdb`/`zpool import -d`; Windows: `chkdsk`, Storage Spaces and `diskpart` through the admin runner on VHDs); a regression test for every bug found; crates modular, no dependency between unrelated crates; the capability matrix and the crate's README change in the same commit as the code; existing functionality is never sacrificed. **Y4's release bar** (`y4-lanes.md`) applies to every changed write path: our check and the outside checker pass, crash cuts per operation kind, 10 minutes of the writer's fuzz target, read back. **Clean room** exactly as Y4 (specifications, documentation and tool output; never the source of the kernel, the native tools, OpenZFS, mdadm, lvm2 or libyal). **Recovery is replay and detect** (Julian): journals and logs are replayed when reading as the native drivers do; damage is detected and reported clearly, and a damaged volume is refused for writing. **Repair happens only inside a write the user already confirmed** (Julian, 2026-12-14): with writing enabled on a volume, the engine fixes small common faults (lost clusters, a bitmap or free-count mismatch, a stale checkpoint) before or during that write, after saving the sectors it changes to a backup file under the app's data folder and writing one line to the log; no UI, no repair on a read-only volume, nothing beyond the faults the native checker itself fixes without asking. **Verify-after-write** (Julian): on by default for every writer not proven on real devices (today all of them except NTFS on Windows), with a setting to force it everywhere; a failed verify stops the job and names the file.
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
| `atlas-fs-core` (capability discovery, the verify-after-write and repair-in-write contracts, any P5 addition) | A (A1 first to `dev`, then A3) | every filesystem lane implements the new trait items for its own crates after A1 is on `dev`; a change to the core is a line in `lane-a.md` |
| `docs/capabilities.md`, the website's capability page | A (A1 builds it, generated from capability discovery where it can) | each lane updates its own rows in the same commit as its code |
| `disk-atlas-lib` `fs/probe.rs`, `fs/writable.rs` | A (rows for verify-after-write) | each lane adds its own rows in one rebased commit |
| The layer stack in the open path (`io/`, `image/`, how a block source is probed for LVM, MD, ZFS labels, Storage Spaces, LDM, Fusion) | V (V1 first) | W adds its probes after V1 is on `dev` |
| `atlas-ntfs`, `atlas-apfs`, `atlas-hfs`, `atlas-hfsplus` | N | W touches `atlas-apfs` only for multi-device containers, after N's unit on APFS is on `dev` |
| `atlas-ext`, `atlas-btrfs`, `atlas-xfs`, `atlas-f2fs` | L | nobody |
| `atlas-fat`, `atlas-exfat`, `atlas-udf` | M | nobody |
| `atlas-archive`, `crates/lib/src/archive/`, new `atlas-wim`, `atlas-erofs`, `atlas-simg` if built | R | nobody |
| `atlas-luks`, `atlas-bitlocker`, `atlas-veracrypt`, `atlas-corestorage` (not Fusion), the image crates, the small filesystems (`atlas-squashfs`, `atlas-cramfs`, `atlas-littlefs`, `atlas-affs`, `atlas-iso9660`) | A (A2 fixes what the audit finds in them) | W takes `atlas-corestorage` for Fusion only |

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
| U2 | Storage bar (the legend was removed in Y4 U6, commit `2404b1b` on `dev` ("Y4 U6: disk bar without tips and legend"): start from its parent): when expanded, a legend of every kind (colour, name, size, share of the disk), hover a segment to highlight its row and the reverse; the selection line ("1 selected · 63.4 GB") stays; the "18 % of Local Disk" text goes (image 4) | | medium |
| U3 | Column view to Finder's standard: the preview column at Finder's proportions (about 260 to 320 px, its own resize handle, content: large thumbnail, name, kind, size, dates, a More… disclosure), column widths that belong to the column (not stretched by the window; shrinking the window scrolls instead of keeping stretched columns), auto-scroll to keep the selected column in view, visible resize handles (double-click fits, Alt-drag resizes all), keyboard parity (←/→, type-select, Space for Quick Look), and the bugs the lane finds by driving it (budget: three driving rounds, each with dark and light shots and a short list of what changed) | A | high |
| U4 | Sidebar customising: every section can be reordered, collapsed, hidden and renamed; items can be dragged between sections and into new user sections; **Recent folders** section (count configurable, 5 to 30; pin from recent); a reset; settings persisted; design pass on the whole sidebar (spacing, hover, drag feedback, animation) | A | high |

## Lane S: system and reliability

**§0 Julian's answers:** isolate every thread and job so Disk Atlas can never become unresponsive because another program or the system misbehaves; a 15k-triangle wireframe model in Quick Look crashed Disk Atlas **and his other web-view apps** (a GPU reset: protect both, by isolating the renderer and by bounding the GPU work); thumbnails fail for **programs and archives** (.jar, .exe, .msi, .zip…) **and at random for any kind**; every "open in file explorer" / "show in folder" from other apps should open Disk Atlas (check what Y2's handler work already covers, add what is missing); a Disk Atlas setting that stops Explorer popping up when a phone or drive is connected: **off by default, so neither Disk Atlas nor Explorer opens**; when on, Disk Atlas opens instead; formats Disk Atlas has not finished use the **host OS's driver when the OS can mount the volume**, finished formats always use Disk Atlas's engine (and its `atlas-*` crates), no experimental engine paths by default.

| Unit | Work | A | Effort |
|---|---|---|---|
| S1 | Reliability audit: list every thread, pool and executor (a table in the progress entry); the UI thread does no blocking call (a debug-build stall detector logs any frame over 100 ms with what ran); OS calls known to hang (UNC paths, optical drives, WPD/MTP, shell icon extraction, network drives) run on their own bounded pools with timeouts, so one hung device cannot starve thumbnails, listings or search; panics in workers are caught and reported, not fatal; measured with a hung SMB share and an unplugged phone mid-listing | A | high |
| S2 | Quick Look 3D: the renderer moves to a helper process (a crash or device loss there leaves Disk Atlas running and shows "Preview stopped"), frames come back through shared memory; the GPU work is bounded: mesh simplification for preview (a triangle budget, `meshopt`), wireframe drawn as a line list with level of detail, a per-frame time budget, device-lost detection with a CPU fallback; the 15k-triangle wireframe repro plus a 2-million-triangle model stay smooth and crash nothing | A | high |
| S2b | Reliability leftovers from S1 and S2 (their Open blocks in `lane-s.md`): the `scan-<n>` workers of `NativeFs::scan`, sizes and Properties on a network path, the storage scan and the WPD/iOS listings behind guarded pools with limits; the Recycle Bin / `trash` deletes that still use `com_thread::run` get a progress-aware bound (no plain timeout: a delete can take long); on Linux `viewport/shm.rs` is made safe against a helper that truncates the frame file (SIGBUS) | | high |
| S3 | Thumbnails: programs and archives (the file's own icon: .exe, .dll, .msi, .lnk, .jar through its archive icon or Java's registered icon; archives through their registered icon), then the random failures (reproduce on a 5,000-file mixed folder: cancellation, cache keys, races, timeouts; fix the cause); measured: thumbnails per second before and after | | high |
| S4 | Disk Atlas everywhere: audit Y2's handler work (`file_manager.rs`, `platform/integration.rs`, `components/handler_pane.rs`) against what other apps call ("Open folder", "Show in folder", `explorer.exe /select`, `SHOpenFolderAndSelectItems`, drive and folder open verbs, Linux FileManager1, macOS's default viewer), add what is missing with the full undo; **AutoPlay**: a setting, off by default (no window at all when a phone or drive arrives: AutoPlay's take-no-action for those events), on = Disk Atlas registered as the AutoPlay handler for storage and portable devices; old values recorded and restored on turning it off and on uninstall; tested by plugging a phone or a USB stick | A | high |
| S5 | The OS-driver fallback (after A1 is on `dev`; it reads A1's capability matrix, no table of its own): formats "finished" (readers and writers that passed Y4's release bar) and not; a volume the host has mounted whose format is not finished is browsed through the OS mount inside Disk Atlas, a finished one through the engine; experimental engine paths only behind a setting (off); shown in Properties ("Read by Windows" / "Read by Disk Atlas") | | medium |

## Lane Q: quick wins

**§0 Julian's answers and screenshots** (images 2 and 3): sorting by name keeps folders on top: make **Folders first** a sort option, **off by default**, so names and dates sort truly mixed; the column header row (image 3) needs visible separators so people know where to drag; operations show both a pop-up window and the bottom bar: **one or the other, bottom bar only by default**, the window as a setting; from the research (`y5-research.md`), Julian picked **live filter + select by pattern** and **open terminal here + command palette** (dual pane stays on Y6's list); **emoji in the real names** of files and folders, working on every system without path trouble.

| Unit | Work | A | Effort |
|---|---|---|---|
| Q1 | Folders-first toggle in the Sort menu (default off, saved like the other view options; search results follow it); header separators (a hairline between header cells, stronger on hover, the resize cursor on the handle); the operations setting (bottom bar only by default, window only, the bar opens the window on click); the Settings section layout others add rows to | | medium |
| Q2 | Live filter (a filter field that narrows the current folder in place as you type, clear with Esc, distinct from search and type-select) and selection helpers (select by pattern with wildcards, invert selection, select all of this kind); keyboard shortcuts in the command registry | | medium |
| Q3 | Open terminal here (context menu and a shortcut; Windows Terminal, else PowerShell; macOS Terminal; Linux `$TERMINAL`, then the desktop's default) and a command palette (Ctrl+Shift+P: every command with its shortcut, fuzzy search, recent commands first, runs in place) | A | medium |
| Q4 | Emoji in names: an emoji picker in Rename and New folder (Win+. keeps working), names compared and sorted by grapheme, shown at the right width; the app checks a name against the target format's name rule before anything is written (classic HFS's MacRoman, FAT volumes without long names, ISO 9660): the rule comes from A1's capability description in `atlas-fs-core` (Q4 adds the name-rule field with A, after A1 is on `dev`; Q never edits another lane's writer crate), and refuses with a message that says why; copying such a name to a format that cannot hold it asks (rename or skip); tests per format | A | medium |

## Julian's development priorities (2026-12-14), as Y5 takes them

His list: P0 reliability and completeness, P1 complete the existing filesystems, P2 storage layers, P3 new filesystems (evaluate before building), P4 general disk tools, P5 core API, P6 archives and more formats; "prioritize completing and validating existing functionality before expanding the supported-format list". His answers: **everything except P4 goes in Y5**; inside Y5, **audit first, then P1 before P2** (wave 2 order N, L, M before V, W); P1 focus **all four**: NTFS (`$LogFile`, ACLs, EFS), ext4 and Btrfs depth, APFS (snapshots, clones; Fusion in lane W), the small formats; P2 order **LVM2 + MD RAID, ZFS pool discovery, Fusion Drive, Storage Spaces + Dynamic Disks**; **P3 is a scope study only**; **P5: build capability discovery now**, the rest after his yes on A3's note; **P6: read WIM, EROFS, Android sparse images and create ZIP, 7z and TAR**, with mature crates where they fit; the capability matrix is **public** (website docs and READMEs, Z asks before publishing); **fix everything found**; fuzzing stays at **Y4's bar** (10 minutes per target when its code changes, a target for every parser that has none); no real-device testing and no macOS CI for now.

What exists already (the lead's audit, 2026-12-14; A1 checks it): every writer has a release-bar row in `.claude/docs/y4-progress/release.md` (our check, the outside checker, crash cuts, 10-minute fuzz, read back) with its caveats; ZIP, TAR, 7z and RAR are read (`crates/lib/src/archive`, RAR through libarchive); APFS encryption, Core Storage, LUKS, BitLocker and VeraCrypt exist. Missing: LVM2, MD RAID, Storage Spaces, Dynamic Disks (LDM), Fusion Drive, ZFS, ReFS, UFS, bcachefs, NILFS2, JFS, BeFS, HAMMER2, WIM, EROFS, Android sparse images, every P4 tool. Archive creation exists in part (`crates/lib/src/archive/write.rs`, `components/compress_sheet.rs`): R1 starts by finding out what it already creates. Starting points that already exist: LVM in `io/device/linux.rs`, ZFS in `io/device/sysfs.rs` and `fs/writable.rs`.

## Lane A: audit, P0 and P5 (wave 1; A1 opens wave 2)

| Unit | Work | A | Effort |
|---|---|---|---|
| A1 | **Capability discovery and the matrix** (first to `dev`: wave 2 waits for it). `atlas-fs-core` gets a capability description each filesystem, layer and image crate reports (read, write and each feature that matters for it: journals, snapshots, clones, compression, encryption, ACLs, xattrs, hard links, sparse files, multi-device), read-only and write sides kept separate, no lowest-common-denominator API. `docs/capabilities.md` and each `atlas-*` README's table are generated from it plus an evidence column per cell (*implemented, partial, generated images, real images, real devices, not supported*, with the test name or `release.md` row), checked against code and tests, not module names. Includes **unsupported features and compatibility limits** (P0 "document"). Ends with **the gap list**: per format, what is missing or wrong, ranked by data risk, each item assigned to its owning lane (`lane-<x>.md` gets its list) | A | high |
| A2 | **P0 gaps**: every raw-byte parser has a fuzz target and seeds (add the missing ones, 10 minutes each); one differential harness, `tools/y5/diff-check.sh` in WSL, reading a corpus of native-made images with ours and with the native tools and comparing trees, metadata and hashes (every format with a native tool in WSL); **verify-after-write** in the write contract (rules above) and its Settings row; **replay and detect**: every format's journal or log replay and its damage report listed with its tests, gaps fixed; a damaged volume refused for writing everywhere; the bugs the harness finds are listed in `lane-a.md`; their fixes become **units A6 onward** (`ctl.ps1 -Do add-unit`) or units of the owning lane, so A1 to A5 are never held up by repairs | A | high |
| A3 | **P5 review**: `atlas-fs-core/docs/api-review.md` on a common ACL form, hard links, volume identity, health and state, structured diagnostics, a write transaction, async I/O and consistent errors: what to add, what to leave per format, in what order; one question to Julian (which to build in Y5) | A | medium |
| A4 | **The P5 additions Julian accepts** from A3, with each filesystem crate updated by its owning lane (a unit added to that lane) or by A for the crates A owns | A | high |
| A5 | **P3 scope study**: ZFS, ReFS, UFS/UFS2, bcachefs, NILFS2, JFS, BeFS, HAMMER2: public specifications and clean-room sources, size of the work, test oracles in WSL, practical value, a recommended order and what a first read-only step would be; `.claude/docs/y6-scope.md`; one question to Julian (the order). Nothing is built | | medium |
| A6 | **A2 findings, the repairs** (added by A2, 2026-12-15): verify-after-write for the SquashFS and cramfs rebuild path (the rebuilt image read back after Apply; the copy into the pending overlay cannot be); a test per writer A owns that a dirty or unreplayed write mount is refused (littlefs, AFFS; the other formats' refusals and tests are listed in `lane-l.md`, `lane-m.md` and `lane-n.md`); one rule for `open()` on a symlink (SquashFS and the archives give no data stream, other formats the target); the archives report owner 0 where nothing is stored (with lane R); the veracrypt fuzz seeds that reach the unlock path; more `test:` proofs for the cells A owns | A | high |

## Lane R: archives and formats, P6 (wave 1)

| Unit | Work | A | Effort |
|---|---|---|---|
| R1 | **Create archives** (start from `archive/write.rs` and `compress_sheet.rs`: say in the progress entry what they create today): ZIP, 7z and TAR (plain, gz, xz, zst) from a selection, in the app (context menu "Compress…", the existing compress sheet extended: format, level, a password for ZIP AES and 7z, split size), streamed from source to archive with progress in the bottom bar, no temp copies; mature crates (licence-checked, maintained, rule 7), our code only for the glue; read back with ours and with `7z t` and `tar -t` | A | high |
| R2 | **Read WIM** (images, file tree, LZX/XPRESS/LZMS) and **Android sparse images** (`simg`: as a block source, so the filesystem inside opens like any image) | | medium |
| R3 | **Read EROFS** (uncompressed and LZ4/LZMA clusters, xattrs) as a filesystem; differential check against the kernel's `erofs` in WSL and `dump.erofs` | | medium |

New crates follow rule 10 and the licence rule in `docs/atlas-crates-licences.md` (images and small read-only formats: `MIT OR Apache-2.0`).

## Lane N: NTFS, APFS, HFS and HFS+, P1 (wave 2, after A1)

Starts from A1's gap list for its formats; each listed gap that is not below becomes a unit (`ctl.ps1 -Do add-unit`).

| Unit | Work | A | Effort |
|---|---|---|---|
| N1 | **NTFS `$LogFile`**: replay of a volume left dirty by Windows (redo and undo of the records the writer and Windows use), detection of what cannot be replayed (refuse writing, report), tests on Windows-made dirty VHDs (admin runner) and cut images; the writer's own logging checked against Windows' replay | A | high |
| N2 | **NTFS ACLs**: security descriptors read and shown (Properties, a readable owner and rules), preserved on copy between NTFS volumes, set on new files from the parent's inheritable rules; **EFS**: encrypted files listed and marked, read with the user's EFS certificate (the Windows certificate store, or a `.pfx` the user picks), never written; `chkdsk` and Windows' own reads as oracles | A | high |
| N3 | **APFS snapshots and clones**: browse a snapshot as a read-only tree, restore files from it, clone-aware copies inside a container (a copy is a clone, not a byte copy, where APFS allows), snapshot creation and deletion if A1 finds the writer can do it safely | A | high |
| N4 | **HFS and HFS+**: journal replay hardened (every case A1 and A2 find), the writers validated against native-made volumes in WSL (`fsck.hfsplus`, `fsck.hfs`, the kernel reading our output), compatibility gaps closed | | high |
| N5 | The rest of A1's gap list for N's formats, most dangerous first | | high |

## Lane L: Linux filesystems, P1 (wave 2, after A1)

| Unit | Work | A | Effort |
|---|---|---|---|
| L1 | **ext4**: writer completeness per A1 (the features the writer refuses today), JBD2 replay hardened (revoke blocks, checksummed journals, fast-commit detected and refused or replayed), ACL and xattr preservation on copy and write, modern features (`metadata_csum_seed`, `orphan_file`, large folders) | A | high |
| L2 | **Btrfs**: multi-device filesystems (assembling the devices, RAID0/1/10/1C3/1C4 read, RAID5/6 read with a missing device), snapshots (browse, restore, create and delete if the writer can do it safely), checksums verified on read with a clear report, writing on multi-device where A1 shows it is safe | A | high |
| L3 | **XFS**: writer completeness per A1, log recovery hardened, realtime subvolume read (and write if small), metadata validation on read | A | high |
| L4 | **F2FS**: roll-forward recovery, checkpoint validation (both packs, CRCs, the newer one chosen correctly), writer gaps per A1; repair-in-write for a stale checkpoint (rules above) | A | high |
| L5 | The rest of A1's gap list for L's formats | | high |

## Lane M: FAT, exFAT, UDF, P1 (wave 2, after A1)

| Unit | Work | A | Effort |
|---|---|---|---|
| M1 | **The repair-inside-a-confirmed-write contract** in `atlas-fs-core` (with A: the sector backup, the log line, the "only what the native checker fixes without asking" list per format) and **FAT**: full consistency check (cross-linked chains, lost clusters, size mismatches, both FATs) with a clear report; lost clusters freed and FSInfo corrected only inside a confirmed write | A | high |
| M2 | **exFAT**: allocation bitmap validation against the chains, the up-case table and checksums, free-count repair inside a confirmed write; the writer's coverage clarified in the matrix (what it does, what it refuses) | | high |
| M3 | **UDF**: writer coverage clarified (in-place, VAT, sparable, which revisions), compatibility with media written by Windows, macOS and Nero-style tools from images (real discs are a later hand-check), A1's gaps | | high |

## Lane V: Linux storage layers, P2 (wave 2, after A1)

Each layer is a composable block source (the existing BlockSource architecture): it takes the devices or images it needs and presents the volumes inside; a filesystem on top opens as on any disk. **Read first; write-through** only where the mapping is a plain function of the address (linear, striped, mirrored), behind the usual Enable writing; parity RAID writing and metadata changes (creating or resizing volumes) are not in Y5.

| Unit | Work | A | Effort |
|---|---|---|---|
| V1 | The layer stack: how the open path probes a device or image for layers, groups the members of a multi-device set (by UUID, from every disk and image the app sees), and shows an assembled volume in the sidebar and the disk view; a missing member shown as degraded | A | high |
| V2 | **`atlas-lvm`**: LVM2 metadata (text format, the PV labels, multiple copies, the newest valid one), linear, striped and mirrored LVs, thin pools read, snapshots read; write-through for linear and striped; oracles `lvm` and `dmsetup` in WSL on loop devices | A | high |
| V3 | **`atlas-raid`**: Linux MD superblocks 0.90 and 1.x, RAID 0, 1, 4, 5, 6, 10 read (degraded too, every layout), write-through for RAID 0, 1 and 10; oracle `mdadm` in WSL | A | high |
| V4 | **`atlas-zfs`, discovery only**: vdev labels, the uberblock ring, the vdev tree and pool configuration (name, GUID, state, vdev layout, devices missing), shown as a pool in the disk view with "ZFS datasets are not read yet"; oracle `zdb -l` and `zpool import -d` in WSL | | medium |

## Lane W: Windows and Apple storage layers, P2 (wave 2, after A1; its probes after V1)

| Unit | Work | A | Effort |
|---|---|---|---|
| W1 | **Fusion Drive**: APFS containers on two devices (the SSD and HDD tiers mapped as one container) and Core Storage Fusion logical volume groups; **read only in Y5** (there is no outside checker without a Mac: the matrix says *generated images, no oracle*); test containers built from Apple's documentation (real Fusion disks a later hand-check) | A | high |
| W2 | **`atlas-ldm`**: Windows Dynamic Disks (the LDM database, its copies and transaction log), simple, spanned, striped, mirrored and RAID-5 volumes read; write-through for simple, spanned, striped and mirrored; oracle Windows itself (`diskpart` on VHDs through the admin runner) | A | high |
| W3 | **`atlas-spaces`**: Storage Spaces pool metadata, simple, mirror and parity spaces read. The format has no public specification: clean room means **measuring only** (pools made by Windows on VHDs through the admin runner, `New-StoragePool`, bytes compared before and after each change); the largest unit of W, split with `add-unit` if it runs past one session | A | high |
| W4 | The rest of A1's gap list for W's layers, and the matrix rows | | medium |

## After Y5

P4 disk management (partitioning, formatting, cloning, secure erase, SMART), testing on real devices, the macOS CI oracle, the P3 filesystems in the order Julian picks from A5, ZFS datasets after V4's discovery, and dual pane (Y6 list) are planned when Y5 ends.

## Unit Z: when all eleven lanes are done

1. Every lane branch on `dev`; resolve the Open items (fix, or move to `hand-check.md` / Julian).
2. Gates once: `cargo fmt --all --check`, workspace clippy `-D warnings`, `cargo test --workspace`, every new or changed `atlas-*` crate's own tests and `cargo package --list`, and `release.md` rows for every changed write path (Y4's bar).
3. `hand-check.md` for Y5: what Julian checks by hand (Hop between two real machines, AutoPlay with his phone, the default-handler round trip, column view feel, macOS lines he cannot test go in a separate "no Mac" list).
4. CHANGELOG `26.2.0-beta` section, README features and the capability matrix, the website's capability page (public, Julian 2026-12-14), the roadmap's Y5 entry.
5. One question to Julian: release `26.2.0-beta`, publish the new and changed crates (`atlas-hop`, `atlas-lvm`, `atlas-raid`, `atlas-zfs`, `atlas-ldm`, `atlas-spaces` and any new format crate) and the website's capability page now, or wait. Nothing is pushed or published before his answer.

## Running Y5 on Astera

**Rehearse first (once, about 20 minutes):** `tools/y5/REHEARSAL.md` runs two toy lanes through the whole loop (a question to the phone, a hand-off, an admin job, a wave start, a killed manager recreated). Start Y5 only after it passes.

**Before the first start (once):** open Astera, start one session on each account and dismiss the first-run "Autocompact" notice (otherwise it can swallow a lane's first prompt); `pwsh -File tools\astera\sync-accounts.ps1` (already run 2026-12-14; again after installing a plugin); `mkdir .claude\docs\y5-progress`.

**One command (2026-12-15, `tools\y5\y5.ps1`)**, at the PC with Astera open: `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y5\y5.ps1` starts Y5 (preflight, the progress folder, one UAC prompt, then it waits until the supervisor, the manager's prompt, the admin runner and every session are up and resends a lost manager prompt). `-Resume` after a crash, `-Rehearse` for the rehearsal, `-Status`, `-Stop`. The admin runner and the supervisor run hidden: Astera's CLI and plugin API cannot put a shell in its grid (sessions are Claude or Codex only; the grid is UI-only, at most 4 panes), so `-AdminView` opens the runner's view window only on request. The next paragraph is what it runs. **Start** by hand: `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes-next\start-all.ps1 -Plan tools\y5\plan.psd1 -Fresh`. It starts the admin runner (elevated, hidden) and its view window, the wave-1 lane sessions `y5-a`, `y5-h`, `y5-u`, `y5-s`, `y5-q`, `y5-r`, the manager `y5-manager` (it sends `/remote-control`, so Julian reaches it from his phone) and the hidden supervisor. The supervisor starts `y5-n`, `y5-l`, `y5-m`, `y5-v`, `y5-w` one by one when A1 has passed and a slot is free. **Resume** after a crash: the same with `-Resume`. **See** what it thinks: `pwsh -File tools\lanes-next\ctl.ps1 -Plan tools\y5\plan.psd1 -Status` (or `-Phases`). **One lane now**: `ctl.ps1 -Do start-lane -Pane N`.

Every session starts on the agent profile `tools\astera\pick-profile.ps1` picks (the account whose weekly limit resets soonest while it has room); the profile fails over to the other account at a limit by itself; Astera rides out limits and resumes sessions (`resumeStrategy: smart`). The supervisor does the hand-offs, the gate, the nudges and the waves, and watches the manager (recreates it if it dies, nudges it when an event waits over 10 minutes, restarts it when it stays stuck). Details: `tools/lanes-next/README.md` "Running on Astera (from Y5)".
