# X3. Polish, speed and formats: the 2026-11-19 list

Written by the Opus lead on 2026-11-19 from Julian's list after testing X2 (28 items, plus NTFS and more formats added in conversation), with his answers to twelve questions. This is the spec. The work plan (lanes, sessions, hand-off rules, start prompts) is `.claude/docs/x3-lanes.md`. Read only the sections your unit names.

**Intent.** X2 made Disk Atlas look finished; Julian's testing found it still harms the desktop (it froze two other apps four times), several X2 items did not hold in the real app, and search is slow ("it had to index all files just to search the downloads folder ... this is rust not python"). X3 fixes those, finishes the chrome, makes search instant through a background, cached, incrementally updated index, ships a real installer with its own look, and adds the formats Windows users expect (NTFS volumes Windows has but the app misses, virtual disks, Btrfs, XFS, encrypted volumes).

**Non-goals.** An in-house NTFS parser (Windows reads NTFS for us; other platforms later, Julian). Writing Btrfs, XFS, NTFS, VHD/VMDK/VDI or encrypted volumes. Btrfs multi-device RAID. ReFS. Code signing. Auto-update.

**Anti-goals.** Anything of ours that can stall another process (§3.1). Indexing that makes the machine feel slow or reads the whole disk again on every launch. Suggestions for values that do not exist. An installer that looks like NSIS or needs extra downloads after it finishes. A fix "done" because a test passed while the running app still shows the bug: several X2 items (columns, autocomplete) were marked done and did not hold. **Every UI item is accepted only from a screenshot of the running release-like build doing the thing.**

## 0. Rules for every item

1. X2 §0 rules 1 to 5 hold (CLAUDE.md rules, theme values only, platform `unsafe` reviewed by lane S, hostile input, memory caps). X1 §0 and §9 (everything animates, both themes) hold.
2. **Regression items** (marked *R*) were built in X2. Before changing code, find out why the running app still shows the bug (wrong code path, setting not read, a second view not covered) and write one line on the cause in "Changes during build".
3. **Lean testing** (Julian, again): two or three tests per task that has real logic, hostile-input tests and a fuzz target for every raw-byte parser in `crates/lib`, no tests that restate UI. Fuzz runs are batched at checkpoints and only where nightly runs (not on Windows).

Item numbers are Julian's list in order: 1 program file icons, 2 folder-look setting, 3 ellipsis and column widths *R*, 4 logo and installer banner, 5 two iPhones, 6 drag from the middle of the top bar, 7 top bar heights, 8 the freeze of CPM and Seelen, 9 compact Themes, 10 Seelen previews blank, 11 Space as a hotkey, 12 why the windows are "jank", 13 .log, plain-text and binary fallback, 14 toolbar menus and right-click in the space map, 15 no Home in This computer, 16 customizer drag and more sidebar items, 17 storage bar collapsed with media types, 18 storage bar on every location, 19 remove `X:\da_shot`, 20 path field grows, 21 path field drags the window, 22 zoom and pan in Quick Look, 23 play/pause overlay, 24 every Office document, 25 the installer brings every dependency, 26 custom installer and uninstaller, 27 search efficiency, 28 autocomplete from real values *R*, 29 custom launch path, 30 NTFS, 31 more formats.

Screenshots (Julian's images #2 to #11, confirmed): #2 item 2, #3 item 3, #4 item 5, #5 item 6, #6 item 9, #7 item 10, #8 and #9 items 17 and 18, #10 item 20, #11 item 28.

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| Z1 | **Search indexes every attached volume in the background from launch**, at low IO and CPU priority, saved to the cache folder and loaded on the next launch, then caught up rather than rebuilt. A search inside a folder never waits for the index: until the index covers that folder, the folder is walked directly on all cores and results stream in; when the index is ready the two agree. | Julian: "start indexing everything on launch in the background, then updating and caching it ... the user gets the data immediately". |
| Z2 | **NTFS through an optional index service** (Julian chose the hybrid). The installer offers "Disk Atlas index service" (on by default for all-users installs). It runs as LocalSystem, enumerates each NTFS volume with `FSCTL_ENUM_USN_DATA` (seconds for a whole disk), follows `FSCTL_READ_USN_JOURNAL` from the saved USN (rebuild only when the journal ID changes or the saved USN was purged) and serves records to the app over a named pipe. It never writes to a volume. **Without the service** (Just-me install, other filesystems, other OS): parallel directory walk for the first build, `ReadDirectoryChangesW` (or the platform watcher) while running, and on launch only directories whose mtime changed are re-read. Mac disks read through the engine are indexed from their catalog; the cache key includes the volume's modify date. | No UAC prompts, exact cache, as Everything does. |
| Z3 | **The service's privacy rule.** It serves names on a volume to local users who run the app, like Everything. The pipe ACL admits interactive users only; the installer's checkbox text says so; Settings › Search can turn the service's use off. | It reads names the user might not be able to open. |
| Z4 | **Suggestions only from values that exist** (Y11 again, *R*). While a field's dictionary is not ready, the only suggestion is "Name contains …". A tag-field suggestion ("Camera: …") appears only for a value in that field's dictionary. | #11 showed guesses during indexing. |
| Z5 | **The storage bar is about the whole disk** (Julian): collapsed by default, shown at the top of every folder, pin, search and disk root; expanding shows the split by kind (Video, Pictures, Music, Documents, Apps, Archives, Other, plus free). The split comes from the index (`kind_totals(volume)`, Z1), cached, refreshed as the index changes. Until the index has the volume, the bar shows used/free only. | Items 17, 18. |
| Z6 | **One iPhone** (Julian): a device seen by both WPD and `idevice` (same UDID; the WPD device ID carries the USB serial) shows once, named by the device ("Julian's iPhone"), browsed through AFC; when Apple Mobile Device Support is missing, the same entry uses WPD (photos only) with a one-line note. | Item 5. |
| Z7 | **Installer: Rust + GPUI**, its own crate `crates/installer` (`disk-atlas-setup.exe`), drawn with the app's theme tokens and motion. One exe carries the payload compressed (app, helper, index service, `pdfium.dll`, `ffmpeg.exe`/`ffprobe.exe`, licences). Default "For everyone" (Program Files, elevates once, offers the service); "Just for me" (`%LOCALAPPDATA%\Programs\Disk Atlas`, no elevation, no service). Registers in Apps & features; the uninstaller is the same exe in uninstall mode (asks whether to keep settings and the search cache). Upgrades in place. Unsigned for now: the hand-off tells Julian SmartScreen will warn. | Julian chose all four parts. |
| Z8 | **Office: built-in readers** (Julian): legacy `.doc` (CFB + Word 97 piece table), `.xls` (BIFF8), `.ppt` (text and slide records), `.rtf`, OpenDocument (`.odt`, `.ods`, `.odp`), and Apple iWork (`.pages`, `.numbers`, `.key`: the preview image or PDF stored inside the package). Text, tables and basic formatting, not exact layout. The Windows preview handler is still preferred when Office is installed. | Item 24. |
| Z9 | **NTFS on Windows reads through Windows** (Julian: "only add it to windows so windows users can read their disks"). Every NTFS volume Windows has is reachable, letters or not: volumes without a letter appear under This computer by label, and an NTFS partition reached from a disk or partition view opens through its `\\?\Volume{GUID}\` path in the native provider. NTFS inside an image or on another OS shows a clear "NTFS is read through Windows; not available here yet" state. A BitLocker-locked host volume offers "Unlock…", which hands off to Windows' own unlock prompt. | Item 30; no in-house parser now. |
| Z10 | **More formats, read-only**: VHD (fixed, dynamic, differencing), VHDX, VMDK (monolithic sparse, flat, stream-optimized), VDI as `BlockSource`s in `crates/lib/src/image/`; XFS (v4 and v5) and Btrfs (single device; zlib, LZO, zstd) in `crates/lib/src/fs/`; LUKS1 and LUKS2 unlock (AES-XTS, PBKDF2 and Argon2id) and BitLocker in images and on non-Windows (AES-CBC/XTS, FVE metadata, password and recovery key) as unlockable `BlockSource`s with the password sheet S5 built. Each reader in-house, fuzzed, with valid and hostile fixtures. Crypto from RustCrypto crates (rule 7 checked by the lane). | Julian chose virtual disks, Btrfs + XFS, BitLocker/LUKS. |
| Z11 | **Logo: the platter as a map** (Julian): a disk platter at an angle, its tracks drawn as contour lines, one magenta pin. Works at 16 px (simplified: fewer contours). The installer banner is built from it. SVG source in `assets/brand/`; `.ico` with 16, 20, 24, 32, 48, 64, 256. | Item 4. |
| Z12 | **Sidebar extras, hidden by default**, addable in the customizer: Recent files, Frequent folders, one smart folder per colour label, Network locations and mapped drives, OneDrive/iCloud folders, WSL distros, Libraries, the other known folders (Music, Videos, Saved Games, …). | Julian picked three groups. |
| Z13 | **Launch location**: Settings › General "New windows open at: Home / This computer / Last location / Custom folder…" (lead's call; Julian asked for the custom path). | Item 29. |

## 2. Lane L: chrome and list

### 2.1 Top bar and small settings (items 6, 7, 9, 11, 15, 20, 21, 29). Unit L1.
- **Heights (7)**: back/forward, path field, search field, gear and caption buttons share one theme height (`bar.control_height`, 32 px in Day/Night) and one vertical centre; check at 100 % and 150 % scaling.
- **Drag (6, 21)**: every pixel of the top bar that is not a control is a window drag region (GPUI's `WindowControlArea::Drag` on the filler, check the pinned source); double click maximizes. The path field in breadcrumb mode: press and move more than the drag threshold moves the window; a click without movement enters edit mode as now. In edit mode the field is a normal text field.
- **Path field width (20)**: in edit mode it grows with its text up to the space left before the search field (search keeps its minimum width), then scrolls so the caret stays visible; width change animates.
- **Themes (9)**: one row, two compact cards (Light slot, Dark slot) about half today's height, labels under; "Open themes folder" as a text button on the same row as the heading.
- **Space hotkey (11)**: the shortcut recorder reads `keystroke.key == "space"` (GPUI 0.2.2 gives no `key_char` for Space on Windows, as S8 found). Check every special key the recorder may miss (Tab, Enter, arrows, F-keys) while there.
- **This computer (15)**: no Home row.
- **Launch location (29)**: Z13; the setting is used by first window, Ctrl+N and a second launch.

### 2.2 List and space map (items 1, 2, 3, 14). Unit L2.
- **Program icons (1)**: list and icon views show the icon Windows shows: per-extension icons from the shell (`SHGetFileInfo` or `IShellItemImageFactory` with icon-only flags), cached per extension and size; per-file for `.exe`, `.lnk`, `.ico`, `.url`, `.msc`. Files on Mac disks use the host's icon for their extension. Fallback is today's glyph. Fetch off the UI thread; extend `platform/shell.rs` (unsafe goes to `opus-engineer` and lane S review).
- **Folder look (2)**: verify `folder_contents` (off by default) controls every place the stacked look is drawn, including the shell thumbnail path for folders (#2 may be Windows' own folder thumbnail). Off means plain folder icons everywhere.
- **Columns *R* (3)**: every text cell ends in an ellipsis (`…`) when cut, never a hard clip (#3 shows hard clips in Name and Kind); every column divider drags in every view kind (folder, disk, search, archive), as Explorer. Find why L4's work does not show in #3 first.
- **Space map (14)**: every toolbar menu (View, New, Sort, More and the rest) opens over the space map (likely a z-order or hitbox issue: the map draws above the menu layer); right-click on a block opens the same item context menu as the list.

### 2.3 Sidebar customizer (item 16). Unit L3.
Drag the real item: the row lifts (shadow, slight scale) and follows the pointer; the other rows move out of the way with the motion tokens; the drop lands exactly where the gap is, across sections too. Keyboard reorder still works. Add the Z12 items to the palette, hidden by default. Recent and Frequent come from the app's own history (no shell jump lists); label smart folders run a label query through the search index.

### 2.4 Storage bar (items 17, 18). Unit L4.
Z5. Collapsed: one thin bar and "2.6 TB of 3.7 TB" on one line. Expanded: segmented bar by kind with a legend (kind, size); segments animate in as totals arrive. The bar is the same component for every location on that disk. Reads `kind_totals` from S3; if S3 is not on `dev`, ship collapsed/expanded with used/free only and leave the wiring as an ask.

## 3. Lane S: system, windows, search

### 3.1 The freeze (items 8, 19). Unit S1.
Facts: CPM and Seelen UI (both Tauri apps, WebView2) became unresponsive four times while Disk Atlas ran, once right after a permanent delete, and recovered only when Disk Atlas closed. The log has four `timed out waiting on app_windows` at quit (gpui app.rs:716) and `Invalid window handle` errors.
Lead hypothesis to test first: **a window or clipboard owner of ours sits on a thread that stops pumping messages.** Apps that `SendMessage` to every top-level window (broadcasts, Seelen's window enumeration, WebView2's) or that ask our clipboard for delayed-rendered data block until we answer. Candidates: the shell file operation used for permanent delete (an STA thread with hidden windows), the preview handler host thread, WPD and device-notification windows, OLE clipboard ownership (`OleSetClipboard` on a non-pumping thread; CPM may be a clipboard tool).
Method: script that lists every window of our process per thread (`EnumThreadWindows`) and calls `SendMessageTimeout(WM_NULL, 200 ms)` on each, run during delete, copy, Quick Look, device plug, idle for an hour; `IsHungAppWindow`. Fix at the cause: every thread that owns a window or STA COM object pumps messages, or the work moves to a thread that does; clipboard formats rendered at set time. Also fix the quit timeout. Record the cause and the rule in `architecture.md` threading.
Item 19: list `X:\da_shot`'s contents, delete it if it is only our screenshot/zip-test output, and make the tool that created it write under the scratch or `target` folder instead.

### 3.2 Windows that behave (items 5, 10, 12). Unit S2.
Julian sees blank Alt-Tab/taskbar and Seelen thumbnails (#7) and PowerToys not detecting the window. Investigate with the real HWND: styles and extended styles (`WS_EX_NOREDIRECTIONBITMAP` from the DirectComposition swap chain), `WM_SETICON` big and small, AppUserModelID, owner windows, `DwmGetWindowAttribute(DWMWA_CLOAKED)`, what `PrintWindow(PW_RENDERFULLCONTENT)` and Windows.Graphics.Capture return. Fix from our side through the raw window handle where possible; if the fix needs a GPUI patch, **stop and ask** Julian (x3-lanes rule 10). Write the explanation Julian asked for ("why are Disk Atlas windows different?") as a short section in the S progress file, in plain words, for the hand-off. Item 5: Z6.

### 3.3 Search engine (items 27, 18 data). Unit S3.
Z1, Z2 without the service. Index store: compact (string arena, `u32` parent ids, kind and size per entry), persisted per volume in the cache folder with a format version, loaded on launch, caught up by directory mtime. Live watcher. Low-priority background threads (`THREAD_MODE_BACKGROUND_BEGIN` on Windows). Scoped search: direct parallel walk with streaming results while the index lacks the scope, deduplicated with index results. `kind_totals(volume)` for L4. Memory budget for 1M and 5M entries measured and written to `performance.md`. Budget claim per rule 5: a traced timing for "search Downloads on a cold launch" and "full index of X: from cache".

### 3.4 Index service and suggestions (items 27, 28). Unit S4.
Z2 service (`crates/index-service` or a mode of the helper; lead decides), Z3, install/uninstall entry points for the installer (P4), the pipe protocol versioned and every message bounded (hostile). The app prefers the service when present and falls back silently. Z4: fix why #11 happened, then suggestions from dictionaries only.

## 4. Lane P: preview, installer, brand

### 4.1 Quick Look (items 13, 22, 23). Unit P1.
- **Fallback (13)**: `.log` opens as text (with tail-follow off). Any unsupported file is sniffed (first 64 KB): valid UTF-8 or UTF-16 with BOM and few control bytes means text; otherwise the Bytes view (hex). Large text is paged, never loaded whole.
- **Zoom and pan (22)**: images, video frames, PDF pages and the 3D still: wheel and pinch zoom around the pointer, drag to pan, double click toggles fit and 100 %, `0` fits, `+`/`-`; a small zoom % chip fades in while zooming. GPU path (GPUI transforms), no re-decode per frame.
- **Overlay (23)**: clicking a video toggles play/pause and shows a large play or pause glyph in the centre that scales in and fades out (motion tokens; reduced motion: fade only).

### 4.2 Office readers (item 24). Unit P2.
Z8. Parsers in `crates/lib` (hostile input: caps on streams, records, sheets, cells, text length; fuzz target each): CFB container (or the `cfb` crate after the rule 7 check), Word 97 text with paragraphs and basic runs, BIFF8 sheets (or `calamine` after the check, which also covers `.ods`), PPT text per slide, RTF, ODF through `zip` + `quick-xml`. Rendered by the existing built-in fallback renderer. `opus-engineer` builds the binary parsers; the lead integrates.

### 4.3 Logo and banner (item 4). Unit P3.
Z11. SVG mark in light and dark variants, the `.ico`, the exe resource icon, the window icon (taskbar), the installer banner (wide, on the theme background) and a 1-line wordmark. Show Julian the mark at 16, 32 and 256 px in both themes in the hand-off screenshots.

### 4.4 Installer and uninstaller (items 25, 26). Unit P4.
Z7. Screens: Welcome (banner, version, "Install" primary, "Options" secondary) → Options (For everyone / Just for me, location, Start menu and desktop shortcut, index service with Z3 text) → Progress (one bar, current file, animated) → Done (Launch). Uninstall: one screen with "Keep settings and search cache". Compact window (about 560×380), no native NSIS chrome, own caption. Payload: every runtime dependency, so nothing is downloaded after install (pdfium, ffmpeg, the service, the helper). Elevation: start unelevated, relaunch elevated only for "For everyone". Registry through a safe crate (`winreg`), shortcuts through a safe crate or a reviewed COM call. Build script `tools/package-windows.ps1` that builds release binaries and the setup exe.

## 5. Lane F: formats

### 5.1 NTFS on Windows (item 30). Unit F1.
Z9. Volume enumeration (`FindFirstVolumeW`, `GetVolumePathNamesForVolumeNameW`, `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` to map partitions to volumes) built by `opus-engineer`, reviewed by lane S. BitLocker state through the shell property `System.Volume.BitLockerProtection` and "Unlock…" through the shell verb.

### 5.2 Virtual disks. Unit F2. Z10, the image part.
### 5.3 XFS. Unit F3. Z10.
### 5.4 Btrfs. Unit F4. Z10.
### 5.5 LUKS and BitLocker unlock. Unit F5. Z10.
Ask Julian at the start of F5 for a LUKS and a BitLocker test image (or make them in WSL/a VM if he has none and says so). Keys never logged, zeroized after use.

## Changes during build

(One line per change later work must know.)
- Brand (2026-11-21, Julian): Z11's platter mark is replaced by Julian's folder-and-drive logo and wide banner, supplied as one picture (`assets/brand/source.png`). `tools/brand/make_brand.py` now only crops it: `logo.png`, `banner.png`, `installer-banner.png` (opaque, one for both themes), `disk-atlas.ico` (16 to 256). The SVG marks, wordmarks, per-theme banners and previews are gone.
- F4: `PROBE_BYTES` is now 64 KiB + 4096 because the Btrfs magic sits at byte 65600; every filesystem probe reads 4 KiB more.
- S1 (2026-11-20): the quit log line is `timed out waiting on app_will_quit`, not "app_windows"; its cause (folder-size saves at quit) was fixed in X2 by `825b85b` and none has been logged since. `tools/window-probe/probe.ps1` checks every window of a process answers `WM_NULL`.
- S3 (2026-11-20): under `cfg(test)` `IndexStore::sync_sources` never launch-indexes host drives (tests list the real drive letters; each GPUI test scanned C:\ and X:\ and wrote the user's cache, and twenty at once overflowed a stack). A test that needs a host index adds its own tree with `Sources::add_host_for_test`.
- S3 (2026-11-20): the Z1 folder walk also serves "This volume" while the volume's index is not ready: it shows the start folder's hits, the field says "N in <folder> · indexing…" (`Search::partial`), and the volume's hits replace them on `IndexEvent::Finished`. Item 27 was this: Where defaults to This volume, which used to show nothing until the whole drive was indexed.
- S3: a host source inside a local drive (Home) builds no index of its own; its searches use a view of the drive's index (`Index::view_below`, shares the arrays, crumbs start at the source's root; `IndexStore::ready/state/want/kind_totals` map through `Sources::covering_drive`). Code that walks index entries from 0 must start at `view_root()`.
- S3 (2026-11-21): `INDEX_BUDGET` is 1.5 GiB, not 768 MiB (Julian's choice): launch indexing holds every local drive, and C: (7.8M entries) with X: (4.2M) is about 940 MB, so at 768 MiB every launch built X: and dropped it at once.
- L2 (cause of item 3): GPUI 0.2.2 text truncation is measured once for no-wrap cells, so fixed-width columns hard-clipped; `file_row.rs::ellipsize` cuts the text itself.
- S4 (2026-11-21), cause of #11 (item 28 *R*): `suggest_with` had an "old behaviour" branch for when no dictionary exists yet (any search while the place is still indexing): free text became a guessed extension (≤5 letters), a year (`Taken: 2025`), `Camera: …`/`Lens: …` (≥3 letters) and every catalogue kind, and with dictionaries but no picture read it still guessed camera and lens. All guessing is gone: without dictionaries only a typed form (`key:value`, `.ext`) is offered beside "Name contains …"; kinds and labels need a count; picture presets need picture metadata. Typed forms stay: they are the user's own tag, not a guess.
- P4 (2026-11-20): the installer is `crates/installer` (`disk-atlas-setup.exe`, plus the build tool `disk-atlas-pack`). The payload is a zstd zip appended to the setup exe with a 16-byte trailer (`DAPAYLD1` + length); `tools/package-windows.ps1` stages the app, helper, `pdfium.dll`, `ffmpeg.exe`, `ffprobe.exe` and licences and packs them into `dist\disk-atlas-setup.exe`. `uninstall.exe` is the same program without the payload, driven by `install-manifest.txt` (it deletes only the files listed there). Shortcuts are written in-house (`lnk.rs`, no COM, no `unsafe`); a link needs a target ID list, LinkInfo alone does not resolve. **S4 must add:** the index service to the payload, the Z3 checkbox on the Options screen (For everyone only), its `--install` call in `job.rs::install` and its removal in `job.rs::uninstall`.
