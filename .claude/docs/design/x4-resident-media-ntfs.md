# X4. Always running, Quick Look media, NTFS: the 2026-11-21 list

Written by the Opus lead on 2026-11-21 from Julian's list after testing X3 (30 items, 8 screenshots), with his answers to eight questions. This is the spec. The work plan (lanes, sessions, hand-off rules, start prompts) is `.claude/docs/x4-lanes.md`. Read only the sections your unit names, and always §0.

**Intent.** X3 made search fast inside one run of the app; Julian's testing found it rebuilds when he closes every window and presses Win+E, two X3 items still show in the running app (ellipsis, space map menu), Quick Look video is not yet a player you could watch a film in, and NTFS is only readable where Windows reads it. X4 makes Disk Atlas behave like the system file explorer (always running, windows open instantly, the index never starts over), finishes Quick Look for video, PDF and 3D, cleans up the chrome, adds undo, and adds an in-house NTFS reader.

**Non-goals.** An NTFS writer (later milestone, Julian). Undo of settings, labels, tags or view state. A tray icon (Julian: none). Running the Linux build (Julian: test Linux-made images on Windows). FBX and 3MF. Animated or skinned 3D. Subtitle download.

**Anti-goals.** Anything of ours that can stall another process: the resident process must never block a broadcast or a hook chain (the CPM/Seelen freeze of X3 §3.1, "do not break the thread of Tauri apps again"). Re-indexing a volume the process has already indexed. A suggestion for a value no file in scope has. Blocking the taskbar's Explorer button. A fix marked done because a test passed while the running app still shows the bug: items 12 and 25 are regressions for the second time. **Every UI item is accepted only from a screenshot of the running build doing the thing.**

## 0. Rules for every item

1. X3 §0 rules 1 to 3 hold (CLAUDE.md rules, theme values only, platform `unsafe` reviewed by lane S, hostile input, memory caps, everything animates, both themes, lean testing).
2. **Regression items** (*R*): before changing code, find why the running app still shows the bug and write one line on the cause in "Changes during build". Then check the fix in **every** view that shows the thing (list, icons, details, search results, space map; dark and light).
3. Lean testing: two or three tests per task with real logic; hostile-input tests and a fuzz target for every raw-byte parser; none that restate UI. No fuzzing on Windows.

Item numbers are Julian's list in order: 1 3D textures, 2 PDF zoom and page sidebar, 3 "Page" fit, 4 playback bar threshold, 5 NTFS, 6 settings row layout, 7 path truncation and edit zone, 8 path hover, 9 autocomplete from the scope's real values *R*, 10 hide system volumes, 11 indexing animation, 12 space map View menu *R*, 13 resizable preview pane, 14 "All disks" scope, 15 volume slider drag, 16 video zoom, 17 Quick Look fullscreen, 18 subtitles, 19 "Reading this file" loading animation, 20 test BitLocker, 21 test LUKS, 22 test VHD/VHDX/VMDK/VDI, XFS, Btrfs, 23 column drag past its limit, 24 MKV video, 25 ellipsis *R*, 26 always-running background, 27 undo, 28 Win+E block only for the keys, 29 customizer from right-click and press-and-hold, 30 every customization listed in the customizer, 31 quit the whole app from Settings (added by Julian mid-planning).

Screenshots (Julian's images #8 to #15): #8 item 3, #9 item 6, #10 item 7, #11 item 10, #12 item 11, #13 item 12, #14 and #15 item 25.

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| W1 | **NTFS: an in-house reader in `crates/lib/src/fs/ntfs/`, read-only, every platform.** Used for NTFS inside disk images, after a BitLocker or LUKS unlock, for an NTFS partition opened from a raw disk view, and on macOS and Linux. NTFS host volumes on Windows keep reading and writing through Windows (Z9). The "NTFS is read through Windows" state goes away. | Julian: "Own reader, writer later". |
| W2 | **Disk Atlas is always running, like Explorer.** At sign-in it starts with `--background` (HKCU Run value, written by the installer and by Settings) and opens no window; it indexes and keeps caches in that process. Closing the last window does not exit. Win+E, the global shortcut, a folder opened with Disk Atlas, or a manual launch (Start menu, exe) opens a window in the running process at once; a manual launch with no process running starts it and opens one window. **No tray icon.** Settings › General: "Start with Windows and keep running in the background" (on), and a "Quit Disk Atlas" button (item 31: closes every window and ends the background process, after one confirmation that names what stops: indexing, Win+E, the global shortcut; the next manual launch starts it again). The separate global-shortcut agent process is folded into the resident process. | Julian, item 26: "the background tasks are always running so when you open a window with Win+E or the global shortcut it launches quickly and does not need to re-index". |
| W3 | **The resident process is a good neighbour.** Index work runs at background IO and CPU priority on a bounded pool (cores − 1, never the UI thread). The keyboard hook's callback only matches and posts; it returns within microseconds and never takes a lock that indexing holds. No `SendMessage` to other windows, no `HWND_BROADCAST` without `SendMessageTimeout(SMTO_ABORTIFHUNG)`. The cache is saved incrementally (dirty volumes, debounced), so a real restart only catches up (Z1). | Anti-goal; item 26. |
| W4 | **Win+E is caught only from the keyboard.** Remove the `{52205fd8-…}\shell\opennewwindow` registry redirect (it also catches the taskbar's Explorer button) through the existing undo record of `platform/integration.rs`; the resident process's low-level hook swallows Win+E and opens a window. Upgrading installs migrate once. "Open folders with Disk Atlas" stays a separate toggle. | Item 28. |
| W5 | **Three search scopes: This folder / This disk / All disks.** All disks means every attached host volume plus the Mac disks and images open in the app; not phones or network locations. The scope stays as the user left it. | Item 14. |
| W6 | **Suggestions only from the scope's real values.** A tag-field suggestion (camera, lens, kind, extension, author, every tag field) appears only if a file on the scope's volumes has that value: This folder and This disk use the volume's dictionary, All disks the union. Ranked by how many files carry it. While a volume's dictionary is not ready, only "Name contains …" is suggested (Z4). | Item 9, *R* of Z4. |
| W7 | **Undo**: one stack shared by every window of the process, 50 deep, in app state. Covers file operations (copy, move, rename, new folder/file, delete to Recycle Bin, drag and drop, extract) and the sidebar (pin, unpin, reorder, hide, show, customizer changes). Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z; Edit menu "Undo <action>" / "Redo <action>"; a toast "<action> · Undo" for 5 s. Undo of a copy sends the copies to the Recycle Bin; undo of a delete restores from it; an undo whose target changed since is refused with a one-line reason. Permanent delete says it cannot be undone (as now). | Julian chose file operations and sidebar. |
| W8 | **System volumes hidden by default**: EFI, Recovery, MSR, OEM and letterless volumes Windows marks hidden or no-automount (GPT type and attributes, MBR type). C: stays. Settings › Disks "Show system volumes" (off) and the same toggle in the View menu. | Item 10, Julian. |
| W9 | **Customizer**: "Customize sidebar…" in every right-click menu of the sidebar (items, headings, empty space). Press and hold 0.8 s without moving more than 4 px opens it; a ring fills under the pointer, releasing early cancels, moving starts the normal drag. The customizer lists **every** item that can be in the sidebar, built-ins included (Recycle Bin, Home, This computer, …), each with a show toggle, so nothing can be lost. | Items 29, 30; Julian chose 0.8 s. |
| W10 | **Quick Look fullscreen** is the content fullscreen on the window's monitor, over the taskbar; any area the content does not fill is black (fullscreen only). Space plays and pauses (closes Quick Look only when windowed); Esc leaves fullscreen. Moving the pointer into the top 64 px slides down a top bar (200 ms ease-out) in a dark glass gradient that fades into the content: file icon, title, size in bytes, kind, Details toggle, always on top, leave fullscreen, close. It hides 1.5 s after the pointer leaves it. The bottom controls follow W11. | Item 17. |
| W11 | **Playback controls appear only on a real pointer move**: a move of at least 6 px from where the pointer was when they hid (Windows sends `WM_MOUSEMOVE` with no movement), or any click or key. They hide after 2 s without movement while playing. | Item 4. |
| W12 | **Video is a full player**: every container and codec ffmpeg decodes plays with picture (MKV, WebM, AVI, MOV, TS/M2TS, FLV, WMV; 10-bit and HEVC included); the volume slider drags smoothly and reacts to the wheel; zoom and pan as for images (Ctrl+wheel, pinch, +/−, double-click fit/100 %), drawn on the GPU. | Items 15, 16, 24. |
| W13 | **Subtitles**: embedded text tracks (SRT, ASS/SSA, WebVTT, mov_text) are extracted with ffmpeg and drawn by us (crisp, scaled with the video, outlined white text; ASS gets position and basic style, no karaoke); bitmap tracks (PGS, VobSub, DVB) are burned in by ffmpeg. Sidecar files with the same base name (`.srt`, `.ass`, `.vtt`, with an optional language suffix) are picked up. A CC button lists Off and the tracks by language and title; the last language chosen is remembered. | Item 18. |
| W14 | **PDF**: Ctrl+wheel, Ctrl+± and pinch zoom anchored at the pointer; a page sidebar on the left (toggle button, thumbnails rendered lazily, current page marked, click to jump, resizable). "Page" fits exactly one whole page in view, centred, and scrolling snaps to pages in that mode; "Width" fits width. | Items 2, 3. |
| W15 | **3D textures**: OBJ with its MTL (`Kd`, `map_Kd`; texture paths resolved next to the file through the same source, so inside disks and images too, never above the model's folder), PLY vertex colours and UVs (`comment TextureFile`), and a new **glTF 2.0** reader (`.gltf` with `.bin` and images, `.glb`): base colour factor and texture, vertex colours, all meshes of the default scene. Parsers in `disk_atlas_lib::model` with caps (texture 8192 px, 256 MB of textures, existing vertex caps). | Item 1, Julian chose OBJ+MTL, PLY, glTF. |
| W16 | **Path bar like Explorer's**: as many trailing segments as fit; the earlier ones fold into a "…" button whose menu lists them. After the last segment, all remaining width (at least 48 px) is a click target that opens the edit field. Every segment and chevron has a hover background and a pointer cursor; the pressed state darkens. | Items 7, 8. |
| W17 | **Indexing shows on the storage bar**: while its volume indexes, a soft light band sweeps across the bar (1.6 s loop, theme accent at low alpha) and the label reads "Indexing… 43 %"; reduced motion shows the text only. | Item 11. |

## 2. Lane L: chrome, list, sidebar, undo

### 2.1 Cut-offs and widths (items 25 *R*, 23, 6, 13). Unit L1.
Item 25: images #14 and #15 show "25 Apr 20", "over 104", "Program Files (" and long file names clipped with no ellipsis, in the list of a drive root and of Downloads, after X3 L2's `ellipsize`. Find why first (rule 0.2): a column path not using it, a width measured before layout, a font fallback measuring differently. Every text cell in every view ends in "…" when it does not fit; dates and sizes switch to a shorter format before they would clip. Item 23: a column divider stops at the column's minimum width; dragging further does nothing and never pushes other columns off the right edge; the name column absorbs the rest. Item 6 (image #9): a settings row is label and description on the left (flexible, min 180 px, wrapping by words, never per letter) and the control on the right; when the window is too narrow the control moves under the label. Check every settings page. Item 13: the right preview pane resizes by dragging its left edge like the left sidebar (min 240 px, max half the window), and the width is saved.

### 2.2 Path bar, space map menu, system volumes, indexing bar (items 7, 8, 12 *R*, 10, 11). Unit L2.
W16, W8 (the hiding; the detection of a system volume is a small platform function L writes, `unsafe` to lane S), W17 (L reads the index progress S exposes; until S2 lands, use the existing indexing state). Item 12 (image #13): in the space map the View menu's items do nothing and show no state. Find why (rule 0.2): the space map probably swallows the click or the menu dispatches to the list's view state. Every toolbar menu in the space map works there and shows checkmarks for the current view and toggles.

### 2.3 Sidebar customizer (items 29, 30). Unit L3.
W9. Recycle Bin is the test: unpin it, then bring it back from the customizer.

### 2.4 Undo (item 27). Unit L4.
W7. One `UndoStack` in app state with `Op` entries that each know how to reverse themselves; file operations record the actual results (the destination names after collision renaming), not the request. The sidebar's undo is cheap state; file undo runs on the background executor like the operation. Two or three tests: reversing a move with a renamed collision, refusing when the target changed, redo after undo.

## 3. Lane S: the resident process and search

### 3.1 Always running, Win+E, quit (items 26 lifecycle, 28, 31). Unit S1.
W2, W3, W4. Launch modes: `--background` (no window), plain (open one window, or ask the running process to), `--agent` retired (old shortcuts and Run values written by X2/X3 migrate to `--background`). Single-instance hand-off over the existing activation pipe. GPUI: confirm in the pinned source that the app keeps running with zero windows and that a window can be opened from the background on request (rule 6); if it cannot, stop and ask. The installer (`crates/installer`) writes the Run value for the installing user and removes it on uninstall; Settings toggles it. Probe with `tools/window-probe/probe.ps1` that the resident process never shows as hung and that CPM and Seelen stay responsive while it indexes.

### 3.2 Index speed and cache (item 26 indexing). Unit S2.
W3, Z1, Z2. Measure first and write the numbers into `performance.md`: cold build of C: and X: (with and without the service), warm launch, a new window after the last one closed (target: no indexing at all, window in under 150 ms), memory. Then fix what the numbers show: parallel walk on the bounded pool, incremental cache saves, catch-up instead of rebuild, folder sizes and `kind_totals` served from the resident index. Expose per-volume progress for W17.

### 3.3 Scopes and suggestions (items 14, 9 *R*). Unit S3.
W5, W6. Find first why X3's Z4 still offers camera and lens values no file has (rule 0.2). Two tests: a value present only on another volume is not offered for This disk but is for All disks; an unready dictionary offers only "Name contains".

## 4. Lane P: Quick Look

### 4.1 Video player (items 24, 15, 4, 16, 19). Unit P1.
W12, W11. Item 24: diagnose MKV first (stream selection picking an attached cover or a subtitle stream, a pixel format the pipe does not convert, or the probe). Item 19: "Reading this file…" gets a spinner or indeterminate bar next to the text, animated, both themes, used for every preview that loads.

### 4.2 Fullscreen and subtitles (items 17, 18). Unit P2.
W10, W13. GPUI 0.2.2: read how fullscreen and window-level always-on-top are exposed before building (rule 6); the glass is a gradient scrim with alpha unless the pinned GPUI has a backdrop blur.

### 4.3 PDF (items 2, 3). Unit P3.
W14. Image #8 is the "Page" bug: the page is cut off at the bottom and the previous page shows at the top.

### 4.4 3D textures (item 1). Unit P4.
W15. `opus-engineer` builds the MTL and glTF parsers in `crates/lib` with hostile tests and fuzz targets; the GPU viewport gets UVs, a texture binding and sRGB sampling. Fixtures: a small textured OBJ, PLY and GLB made by the lane (no third-party models without a licence check).

## 5. Lane F: tests and NTFS

### 5.1 Real images (items 20 prep, 21, 22). Unit F1.
Make real images with real tools and open each in the running app: in Kali WSL `mkfs.xfs` (v4 and v5), `mkfs.btrfs` (with a zstd and a zlib compressed file), `cryptsetup luksFormat --type luks1` and `luks2` (Argon2id) holding ext4 or XFS; with `qemu-img` (found at the Android SDK's `emulator\qemu-img.exe`) VHD dynamic and fixed, VHDX, VMDK monolithic sparse and stream-optimized, VDI, each holding a FAT32 or HFS+ volume. Keep scripts in `tools/test-images/` and the images out of git. Ask Julian to run `tools\make-bitlocker-test-vhd.ps1` elevated once. Fix what breaks (reader bugs, UI states). Record each format as opened or not, with screenshots, in `x4-progress/lane-f.md`. BitLocker browsing waits for F3.

### 5.2 NTFS core (item 5). Unit F2.
W1. `opus-engineer` builds from the public format documentation (Linux `ntfs-3g` docs and the Flatcap NTFS documentation, not their code): boot sector, MFT records with update-sequence fixups, attribute parsing (resident, non-resident, attribute lists), run lists, `$INDEX_ROOT` and `$INDEX_ALLOCATION` directory B+trees, `$UpCase` for case-insensitive lookup, `$STANDARD_INFORMATION` and `$FILE_NAME` times and flags, reading unnamed `$DATA` with sparse runs. Every count, offset and run validated (rule 2), every walk bounded, fuzz target `ntfs_mount`, seeds. Behind the existing `FileSystem` trait.

### 5.3 NTFS complete and wiring (items 5, 20). Unit F3.
LZNT1 compression, alternate data streams shown in Properties, hard links, reparse points shown as links (not followed), `$Secure` ignored. Wire NTFS into probing so images, unlocked BitLocker/LUKS and raw partitions open with it, and on non-Windows hosts. Then the BitLocker image from F1 opens, unlocks and browses: item 20 end to end.

## Changes during build

(One line each, newest last, only what later work must know.)
- S1 (2026-11-21): GPUI 0.2.2 on Windows posts `PostQuitMessage` when its last window closes (`platform/windows/platform.rs` `close_one_window`). The resident process keeps one hidden keeper window (`show: false`, `PopUp`) for its whole life; no GPUI patch. Win+E opens a new window per press; the global shortcut brings one forward. Run value `DiskAtlas` = `"<exe>" --background`; the resident hook window class is `DiskAtlasResident` (the installer posts it a quit). Details: `x4-progress/lane-s.md`.
- F2 (2026-11-22): NTFS reader is in `fs/ntfs/` (`ntfs::mount`, read-only, no `unsafe`) and is not yet wired into `probe.rs`; F3 does that. Compressed and EFS files fail `open` with `Unsupported` until F3. Real NTFS test images: `tools/test-images/make-ntfs-images.sh`.
