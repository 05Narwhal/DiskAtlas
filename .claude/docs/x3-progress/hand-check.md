# X3 hand-check for Julian (2026-11-21)

Written by the closing Sonnet session on `dev` (4079c73). Everything below needs your hardware, an elevated terminal, or a clean user. Everything else in the 31 items was driven in the running release build or is covered by the lane notes (see "The 31 items").

## Gates (all on `dev`, 2026-11-21)

- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo test --workspace`: **2511 passed, 0 failed, 57 ignored**.
- Release build of `disk-atlas`: builds (41 MB).
- Fuzz runs: not run (Windows has no nightly libFuzzer here). Run `tools/fuzz-all.sh` on Linux or macOS before M6 work resumes; X3 added targets for CFB/Word/BIFF/PPT/RTF/ODF, VHD/VHDX/VMDK/VDI, XFS, Btrfs, LUKS and BitLocker.

## Do these (in this order)

### 1. Installer, "For everyone", on a clean user (items 25, 26, Z3)
1. `powershell -File tools\package-windows.ps1` (builds release binaries and `dist\disk-atlas-setup.exe`). Release payload size has never been measured; the debug one was 108 MB.
2. Create or use a second, clean Windows user. Run the setup exe. SmartScreen will warn (unsigned): "More info", "Run anyway".
3. Leave "For everyone" selected and the service box ticked. One UAC prompt. Check: Program Files\Disk Atlas has `disk-atlas.exe`, the helper, `disk-atlas-index.exe`, `pdfium.dll`, `ffmpeg.exe`, `ffprobe.exe`; Apps & features lists it; Start menu shortcut works; `sc query DiskAtlasIndex` says RUNNING.
4. Install "Just for me" on another user: no UAC, no service row, `%LOCALAPPDATA%\Programs\Disk Atlas`.
5. Upgrade over the existing install while the app runs; then uninstall (answer both "keep" and "delete" once, **on a scratch profile only**: never `--delete-data` on your real profile, it wiped your settings once on 2026-11-21). `sc query DiskAtlasIndex` must then say "service does not exist".
6. Not checked anywhere: 150 % DPI of the installer, reduced motion, the "Change…" folder dialog.

### 2. Index service and USN timings (items 27, Z2; elevated)
- In the worktree or on `dev`, elevated: `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture`. Paste the three timings (enumerate C:, `build_scan`, read changes) into `performance.md` "Index service, USN (X3 S4)"; they decide whether the service ships sizes.
- With the service installed and running: start the app, the log should show C: built from the service; search should be instant on first launch. Stop the service (`sc stop DiskAtlasIndex`) and the app must fall back silently. Settings › Disks › "Use the index service" off must stop the app using it.
- Not verified on a real pipe: that `CancelIoEx` aborts a blocked `ReadFile`.

### 3. iPhone (item 5, Z6)
Plug the phone in with Apple Mobile Device Support installed: **one** entry, named by the device, browsable through AFC. Remove Apple's support (or test on a PC without it): the same entry falls back to photos only with a one-line note.

### 4. BitLocker and LUKS images (item 31, Z10)
- BitLocker: run `tools\make-bitlocker-test-vhd.ps1` elevated (makes `bl-xts.vhd` XtsAes128 and `bl-cbc.vhd` Aes128, password `atlas-test`). Then `$env:ATLAS_BITLOCKER_SECRET='atlas-test'; cargo run -p disk-atlas-lib --example atlas_check -- <vhd>`. **BitLocker is unverified on any real image.** A successful unlock currently ends in "unlocked volume holds NTFS, which has no reader here" (NTFS reading is Windows-only by decision Z9), so the check proves the key path, not browsing.
- LUKS: open a LUKS1 and a LUKS2 image from a Linux install, "Unlock…", type the password, browse. Fixtures built in WSL pass the tests; a real distro image is the check.
- Other formats that only real files can test: a Windows-made dynamic VHD, a VHDX (sector-bitmap bit order assumed LSB first), a VMDK stream-optimized, a VirtualBox VDI, a real XFS disk, a real Btrfs disk (compressed file; multi-device says Unsupported).

### 5. CPM and Seelen for an hour (items 8, 10, 12)
Run the new build next to CPM and Seelen UI for an hour with normal use (copy, delete for good, Quick Look on video/PDF/3D, plug a device). One hang source (a Quick Look video thread) was found by repro and fixed; the 13:03 freeze had no video in it, so it is **not shown** that this was your freeze. If something hangs again, run `tools/window-probe/probe.ps1` against the Disk Atlas pid while it hangs and send me the output. Items 10 and 12 were closed by you; the plain-words "why our windows are different" is in `lane-s.md` S2.

## Seen by the closing session, for your decision

1. **"Index memory" in Settings › Disks (256 MB) is read by nothing.** The real cap is `INDEX_BUDGET` (1.5 GiB). The setting tells you something false. Wire it to the budget (default 1536) or remove it.
2. **Space map sizes can exceed the disk.** C: shows "2.0 TB used of 2.8 TB" but the map says Users › Julian 2.2 TB. Likely OneDrive cloud-only files counted by logical size. Say if you want those counted as zero.
3. **A faint clipped line of text sits on the very top edge of the window**, centred, in both themes (about 2 px tall). Not looked into; it is probably the OS caption title peeking out of the custom frame. Check with your eyes on your monitor.
4. **The disk helper is not next to a plain `cargo build --release -p disk-atlas`**, so the sidebar says "2 disks need permission". Not a bug for the packaged install; `package-windows.ps1` stages the helper.
5. Space map folder sizes read "0 bytes…" and settle as they are counted (the trailing "…" means still counting).
6. A second launch with no path only activates the window; it does not open a new one, so "New windows open at" does not apply there (L1 note).
7. The index kind split (storage bar expanded: Video, Pictures, …) needs C: or X: fully indexed (about 7 minutes for C:); the closing session's instance had not finished, so it was not re-seen. Earlier shots: `shots/l4-dark-expanded.png`, `shots/l4-light.png`. Expand the bar after a few minutes and check the colours and legend in both themes.
8. Only the Settings window's own "Space as a hotkey" recorder (item 11) was not re-driven: `shot.ps1 type` lands in the wrong window when Settings is open. Click Settings › Keyboard › Quick Look, press Space.

## The 31 items

How to read: **seen** = driven by the closing session in the running release build (dark and light unless noted); **lane** = seen on screen by the lane's own session (shots in `shots/`, notes in the lane files); **code** = verified by code reading and tests only; **you** = in the list above.

| # | Item | State |
|---|---|---|
| 1 | Program file icons | lane (L2: Windows' per-extension icons via shell, cached; dev app shows them in lists and icon views) |
| 2 | Folder-look setting | seen: Settings › Appearance "Show contents on folder icons" off; code: gates the only stacked path (L2) |
| 3 | Ellipsis and column widths | seen: Size cells end in `…` rather than hard clips; lane L2 (cause: GPUI truncation measured once per no-wrap cell; `ellipsize`). Column-divider drag in every view: lane only |
| 4 | Logo and installer banner | lane P (Julian's own picture; light twin; installer banner and window icon follow the theme) |
| 5 | Two iPhones | code + lane S2; **you** (3) |
| 6 | Drag from the middle of the top bar | lane L1 (200×100 drag moved the window) |
| 7 | Top bar heights | lane L1 at 100 %; 150 % not checked |
| 8 | The freeze of CPM and Seelen | one source fixed; **you** (5) |
| 9 | Compact Themes | seen, dark: two compact cards, labels under, "Open themes folder" on the heading row; light seen on the Appearance page |
| 10 | Seelen previews blank | closed by you; explanation in `lane-s.md` |
| 11 | Space as a hotkey | lane L1 code; **you** (8) |
| 12 | Why the windows are "jank" | closed by you; explanation in `lane-s.md` |
| 13 | .log, plain-text and binary fallback | lane P close-out (`.log` with ANSI escapes stripped; sniff first 64 KB; bytes view) |
| 14 | Toolbar menus and right-click in the space map | **seen**, dark: the View menu opens over the space map; right-click on a block gives the full item menu |
| 15 | No Home in This computer | **seen** (This computer: C:, X:, Volume (NTFS); Home only under Pinned) |
| 16 | Customizer drag and more sidebar items | lane L3; "Show hidden sidebar items" is in the View menu (seen) |
| 17 | Storage bar collapsed with media types | seen: collapsed by default, expands to a details area; kind split **you** (7) |
| 18 | Storage bar on every location | **seen**: Home, a drive root, a folder inside X:, and the space map all show the bar |
| 19 | Remove `X:\da_shot` | lane S1 |
| 20 | Path field grows | lane L1 |
| 21 | Path field drags the window | lane L1 |
| 22 | Zoom and pan in Quick Look | lane P close-out: images seen dark and light (a stage bug was fixed that day); wheel and pinch not driven (no wheel command in `shot.ps1`) |
| 23 | Play/pause overlay | code only (fades in about 0.3 s, shorter than the screenshot latency); **you**: click a video |
| 24 | Every Office document | lane P close-out: real `.doc`, `.pages`, `.rtf` (Windows preview handler overlays the built-in reader), `.log`; `.xls` and `.ppt` seen on synthetic files, so open a real Excel and PowerPoint file |
| 25 | The installer brings every dependency | lane P4/S4 on a temp folder; **you** (1) |
| 26 | Custom installer and uninstaller | same |
| 27 | Search efficiency | lane S3: Downloads on a cold launch, "pdf", Where: This folder, 80 results in 1 ms; Home answered from C:'s index in 2–6 ms; **you** (2) for the service |
| 28 | Autocomplete from real values | lane S4 Z4: "canon" offers only `Name contains "canon"` while indexing, dark and light |
| 29 | Custom launch path | **seen**: Settings › General "New windows open at: Home / This computer / Last location / Custom folder". The Custom folder row and the other start modes were not screenshot-driven |
| 30 | NTFS | seen: "Volume (NTFS)" (a volume without a letter) under This computer; BitLocker unlock and a partition opened from a disk view need you |
| 31 | More formats | lane F: code, tests and fixtures; **you** (4) |

## Light and dark coverage

Seen by the closing session in **both** themes: the main window with the storage bar expanded, Settings › Appearance. Seen in dark only: Settings › Disks and Keyboard, the space map, the View menu, the block context menu. Everything else was seen in both themes by its lane at its checkpoint (`shots/` and `target/checkpoint/` in the worktrees; installer screens `shots/p4-*`, `shots/s4-*`). The closing session did not repeat those.

## Worktrees

The four X3 worktrees (`.worktrees/x3-f`, `x3-l`, `x3-p`, `x3-s`) are still in place and every branch is merged into `dev` (zero commits ahead). Say when to remove them.
