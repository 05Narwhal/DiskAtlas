# X2. Look, reach and preview: the 2026-11-18 list

Written by the Opus lead on 2026-11-18 from Julian's list of 34 items (plus one added in conversation), with his answers to eight questions. This is the spec. The work plan (lanes, sessions, hand-off rules, start prompts) is `.claude/docs/x2-lanes.md`. Read only the sections your unit names.

**Intent.** X1 made Disk Atlas behave like an explorer. X2 makes it look and feel finished. It also lets it reach every device and archive the user owns, and preview every file they open. Julian wants it modern (glass, compact, customizable, themeable for a future theme store). It must stop harming the rest of the desktop: on 2026-11-18 it took down his other apps (CPM and Seelen UI).

**Non-goals.** The theme store itself (only the theme format, loader and picker). Editing an archive in place, and creating RAR files (licence). MTP on macOS. Interactive 3D in the preview pane. Tabs, dual pane. New disk filesystem formats.

**Anti-goals.** Glass that makes text hard to read. A theme format that can crash the app or hide controls. A preview that phones home or hangs the UI. Sync that silently rewrites files the user did not touch. Memory that grows without a bound. Everything X1 lists: mixed icon weights, literal colours, unanimated state changes, tests that restate the UI, Opus doing Sonnet's work.

## 0. Rules for every item

1. `.claude/CLAUDE.md` rules 1 to 9, `.claude/rules/app-ui.md` and X1 §0 (design quality, everything animates, keyboard-only focus rings, GPUI from source, tests, saved settings never overwritten) all hold. X1 §9 lists the motions; new surfaces follow the same table.
2. **After L1 lands, every visual value comes from the theme** (§2.1): colour, alpha, radius, spacing, bar and row heights, font, icon. Before L1 lands, add new tokens to `theme/colors.rs` (both `day` and `night`); L1 carries them into the theme files when it rebases.
3. **Platform `unsafe`** (COM, Win32, IOCTL) is built by `opus-engineer` and reviewed line by line by lane S's Opus lead before it reaches `dev`, wherever it was built. A Sonnet lane that needs `unsafe` either calls a safe function lane S provides (§3) or leaves the review as an ask in `x2-progress/lane-s.md`.
4. **Hostile input**: archives, Office files, PDFs, CSVs, phone file lists, metadata read back from files and theme files are all hostile. They get caps, no panics, and a fuzz target for every raw-byte parser in `crates/lib`.
5. **Memory is a budget too** (Y12): anything that caches has a cap and an eviction rule, written next to it.

Item numbers below are Julian's list in order: 1 switch outline, 2 code highlighting, 3 label/rating/comment sync, 4 customizer, 5 external devices, 6 path field deselect, 7 caption buttons and gear, 8 compact command bar, 9 top bar in space map, 10 second Lexar, 11 pinned and known-folder icons, 12 sidebar order, 13 sidebar width, 14 Ctrl+N, 15 crash (CPM, Seelen), 16 3D in pane, 17 Properties, 18 Quick Look buttons, 19 label menu colours, 20 "More" menu, 21 archives, 22 collapsible storage header, 23 text overflow, 24 column widths and ellipsis, 25 video and image formats, 26 Office, CSV, PDF, 27 "this UI looks bad", 28 "improve this UI as well", 29 real search suggestions, 30 scrollbar and path field width, 31 folder stacked-look setting, 32 log window, 33 no terminal window, 34 glass and themes, 35 disk icons in the sidebar.

Items 27 and 28: their screenshots did not arrive (files 9/10 and 16/17/18 of the paste were duplicates). **L7 asks Julian to re-paste them at the start of its session.** Everything else is matched to a screenshot: 8 is the command bar, 22 is the disk header with the storage bar, 23 is the folder rows, 19 is the Label submenu.

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| Y1 | **Themes are data.** A theme is a folder: `theme.toml` plus optional `fonts/` and `icons/<glyph>.svg`. It can change colours, glass, radii, spacing and bar/row heights, fonts and icons ("everything", Julian). `extends = "night"` lets a theme override only some keys. Day and Night ship embedded as themes. User themes live in `<config>/themes/<id>/` and reload live. Every value is validated and clamped; a bad value falls back to the base theme's and is reported in Settings, never a crash. | Future theme store; Julian chose "everything". |
| Y2 | **Glass is window-level blur plus translucent chrome.** `WindowBackgroundAppearance::Blurred` (GPUI 0.2.2 supports it: acrylic on Windows, vibrancy on macOS); sidebar, bars, menus and popovers get theme alpha; the file list stays near-opaque for legibility. GPUI cannot blur one element over another, so nothing pretends to. Settings has a "Transparency" switch, which also follows the OS's reduce-transparency setting. On Linux it defaults to off, and on Windows 10 too if acrylic lags on resize (*verify*). | What GPUI can do without a patch. |
| Y3 | **Main caption: gear, Min, Max, Close only.** The list/grid buttons go (the View menu covers them). Pin and full screen leave the main window (F11 still works) and live in Quick Look only. The gear is a real cog glyph styled as a caption button, before Minimize (Julian). | Items 7, 18. |
| Y4 | **Customizer is edit-in-place** (Julian): "Customize toolbar…" and "Customize sidebar…" put the bar or sidebar into an edit mode with a palette sheet, drag in/out/reorder, Reset, Done. No separate Settings page. | Item 4. |
| Y5 | **Archives open like folders**, plus Extract and Compress (Julian). Read: zip, 7z, tar (+gz/bz2/xz/zst), single gz/bz2/xz/zst, RAR (read only). Write: zip, 7z, tar.gz, tar.zst, always to a new file. RAR through libarchive (BSD), never `unrar` (its licence is not GPL-compatible); if libarchive cannot be built statically on Windows MSVC, **stop and ask** (the rest ships without RAR). | Items 21; rule 7. |
| Y6 | **Previewers are mixed** (Julian): ffmpeg as a sidecar process for video and audio (Lumen's pattern: bundled `ffmpeg`/`ffprobe` beside the exe, killed with the app), sound through `cpal`; `pdfium` (dynamic, bundled `pdfium.dll`/`.so`/`.dylib`) for PDF; Windows' own preview handlers for Office on host files, with a built-in Word/Excel/PowerPoint/ODF fallback renderer everywhere else; CSV in a native grid; Windows WIC as the image fallback. A missing sidecar or library degrades to a notice plus the shell thumbnail, never an error dialog. | Items 25, 26. |
| Y7 | **Devices: all four kinds** (Julian): SD cards and USB sticks (hot-plug, Eject), optical drives (Eject, discs through the existing `fs/iso9660` and `fs/udf`), Android phones and PTP cameras (Windows Portable Devices; Linux through GVfs paths), iPhone/iPad (WPD for DCIM; full AFC through the `idevice` crate as Lumen uses it). Copy both ways where the device allows, behind the normal explicit action and confirmation. | Item 5. |
| Y8 | **Labels, ratings and comments sync both ways** with the OS (Julian). The app store (X7) stays the source of truth and the listing never reads file metadata. Write-through on set; read back on demand (Properties, Quick Look) and by a throttled background pass per visited folder, cached by (path, mtime). macOS: Finder tags xattr and Finder comment xattr. KDE/Dolphin: `user.xdg.tags`, `user.baloo.rating`, `user.xdg.comment`. Windows: `System.Keywords`, `System.Rating`, `System.Comment` through `IPropertyStore`, only where the file's property handler can write (JPEG, TIFF, MP4, Office, …). Other kinds keep the value in the app only, and Properties says so. Setting "Keep labels in step with Explorer/Finder/Dolphin", default on (lead's call). | Item 3. Same reason as X7 for not reading during listings. |
| Y9 | **Ctrl+N (Cmd+N) opens a new window in the same process.** All windows share global state. A second launch can ask for a new window over the single-instance socket. No new process, so no console. | Items 14, 33. |
| Y10 | **No console window, ever, for a user launch.** Debug builds also use `windows_subsystem = "windows"` unless `DISK_ATLAS_CONSOLE=1`. CLI modes (`--pick`, `--portal`, `--agent`, `--help`, unknown arguments) call `AttachConsole(ATTACH_PARENT_PROCESS)` so a terminal still sees their output; redirected stdout already works. | Item 33. |
| Y11 | **Search suggestions come only from values that exist** (item 29): per-field value dictionaries built during indexing, persisted next to the index, ranked by count. Typed text that matches no value offers only "Name contains …". | The current list guesses "Camera: matura". |
| Y12 | **Memory budget**, added to `performance.md` by S1 from its measurements: private bytes and GPU memory with 1M indexed items, a big picture folder in icon view, and Quick Look open. Every cache named in this spec has a cap. | Item 15: Windows flagged a memory leak (RADAR_PRE_LEAK, 10:04 on 2026-11-18) while indexing 475k items; two other apps crashed. |
| Y13 | **New dependencies** (rule 7: each recorded in `Cargo.toml` with a comment, licence and 18-month release re-checked by the lane that adds it): `syntect` with `default-fancy` (+ `two-face` for extra syntaxes) (P), `cpal` (P), `pdfium-render` (P), `csv` (P), `quick-xml` (P), `sevenz-rust2` (S), a libarchive binding (S, Y5), `bzip2`/`xz2` or pure-Rust equivalents and `zstd` (S), `idevice` (S), a job-object wrapper such as `win32job` (P/S) if no `unsafe` is wanted. `zip` and `image` exist already: extend features rather than add crates. | Rule 7. |

## 2. Lane L: the look

### 2.1 Theme engine and glass (item 34): decisions Y1, Y2. Unit L1.

- `crates/app/src/theme/` becomes data-driven. `Theme { meta, colors, glass, shape, density, fonts, icons }`, where the existing `Colors` fields become the `colors` table 1:1 and every literal size used by components moves into `shape` (radii) or `density` (bar heights, row heights, paddings, gaps, scrollbar width). `theme::get(cx)` stays the single accessor; components read fields, never literals. A Haiku sweep lists remaining literals (`rgb(`, `hsla(`, bare `px(<n>)` in `components/` and `views/`); the lead decides which become tokens.
- Files: `assets/themes/day/theme.toml`, `assets/themes/night/theme.toml` embedded with `include_str!`. User themes: `<config>/themes/<id>/theme.toml`. Schema:
  ```toml
  schema = 1
  name = "Night"
  extends = "night"          # optional; built-in or another installed theme, max depth 4
  appearance = "dark"        # dark | light: which day/night slot it can fill
  [colors]  # every Colors field, "#rrggbb" or "#rrggbbaa"
  [glass]   enabled = true, window_blur = true, sidebar_alpha = 0.72, bar_alpha = 0.80, menu_alpha = 0.86, list_alpha = 0.96
  [shape]   radius_small = 4, radius = 6, radius_large = 10, border = 1
  [density] bar_height = 36, row_height = 24, tile_gap = 8, scrollbar = 10, scrollbar_hover = 12, sidebar_row = 26
  [fonts]   ui = "Inter", mono = "JetBrains Mono", size = 13, size_small = 11   # fonts/ may supply the files
  [icons]   set = "default"   # icons/<glyph>.svg overrides by glyph name; missing ones fall back
  [syntax]  # P1's scope colours (keyword, string, comment, number, function, type, constant, tag, attribute, punctuation)
  ```
  Validation: unknown keys are logged; numbers are clamped to sane ranges (row height 18–40, radius 0–16, alpha 0.4–1.0); unreadable colours fall back to the base; a font that fails to load falls back to the base font; an SVG over 256 KB or one that does not parse is skipped. Text/background contrast below 4.5:1 shows a warning in Settings; the theme still loads.
- Settings › Appearance: theme picker (cards with a live mini preview, animated selection), "Follow system" using `theme.day` and `theme.night` slots, "Transparency" switch, "Open themes folder", and the validation warnings of the active theme. Migration: existing `theme = day|night|system` maps to the slots; nothing the user saved is lost.
- Live reload: while a user theme is active, poll its folder's mtimes once a second (no watcher dependency); on change, re-validate and cross-fade (`motion::QUICK`).
- Glass: main and aux windows choose `Blurred` when `glass.enabled && window_blur && transparency setting on`, else `Opaque`. *Verify* `Window::set_background_appearance` exists in 0.2.2 so toggling needs no restart; if it does not, the switch says "applies to new windows". Measure resize on Windows 11 (and 10 if available); if acrylic lags visibly, default `window_blur` off there and note it.
- `docs/themes.md`: the format above, for theme authors and the future store.
- L1 changes no layout. Screens look the same with glass off. L7 does the visual redesign.

### 2.2 Caption, command bar, top of window (items 1, 6, 7, 8, 9, 22, 30): Y3. Unit L2.

- Caption (7): remove the list/grid view buttons, pin and full-screen from the main window. Retire `window.main.on_top` (ignore the saved key). New glyph `settings` (a cog: six or eight teeth, same stroke as the set). The gear is a caption-style button with the same size and hover as Min/Max/Close, sitting directly before Minimize, with no divider.
- Command bar (8): the screenshot's bar is too tall. Target total height `density.bar_height` (36 px default) with 28 px buttons, 4 px gaps, labels only on New, Sort, View and Preview; measure before and after in a screenshot. Make the bar collapsible (item 22 also covers the storage header, below): a small chevron at the bar's right end hides the bar and leaves a 6 px reveal strip; state `command_bar.collapsed`; height animates.
- Storage header (22): the disk view's header (name, capacity, storage bar, category legend) gets a chevron; collapsed it is one line (name · used of total · a 4 px bar). Saved `disk_view.header_collapsed`; height animates; the legend fades.
- Space map (9): the title bar, command bar and path field stay visible in space map view (today they are hidden there).
- Focus outline (1): the Settings switch shows a ring after a mouse click. Audit every focusable component (switch, buttons, chips, segmented controls, menu rows) against X1 §0.4: the ring is drawn only for keyboard focus.
- Path field (6): clicking anywhere outside it, focus moving elsewhere, or Esc ends editing and brings the breadcrumb back (animated). Find why blur does not reach it today (*verify* GPUI's `on_blur`/`FocusHandle` in 0.2.2) and fix the cause.
- Widths (30): scrollbar `density.scrollbar` 10 px (12 px on hover, 14 px hit area), thumb min 32 px. Path field: `flex_grow` with a max of 480 px (or 40% of the bar); the search field keeps at least 200 px.

### 2.3 Sidebar (items 10 display, 11, 12, 13, 35). Unit L3.

- Order (12): **Disks** first, then **Pinned**: Home, Recycle Bin, then the default pins (Desktop, Downloads, Documents, Pictures, Music, Videos) and the user's pins, then Cloud and apps, Labels. Home and Recycle Bin become entries in the pinned list (`home:` and `bin:` markers in the `pinned` setting) so they can be unpinned and reordered like any pin. The section's menu gets "Restore default pins". Migration once (`sidebar.pins_v2`): insert Home and Bin at the top of the saved list if absent; keep everything else as saved.
- Width (13): a drag handle on the sidebar's right edge (8 px hit area, resize cursor), min 180 px, max 420 px, double-click resets to the default. Saved as `sidebar.width`, read by every new window (S2's Ctrl+N windows too).
- Icons (11, 35): new glyphs, all in the one stroke weight: `folder_pin` (a folder with a pin: every user pin), known folders `home`, `desktop`, `documents`, `downloads`, `pictures`, `music`, `videos`, `recycle_bin` (empty/full). Disk glyphs `disk_internal` (SSD/HDD), `disk_external`, `usb_stick`, `sd_card`, `optical`, `phone`, `camera`, `disk_image`, `network`. Choose from the sources' facts (bus type, removable, device kind; S3 adds bus types). Known folders are found through `shell::known_folder` on Windows, XDG user dirs on Linux and the fixed home paths on macOS. The same glyph appears on that folder's row and tile in the list.
- The second Lexar (10) is S1's: L3 only makes sure a disk with no readable volume still shows (the permission state is its detail).

### 2.4 The list (items 19, 23, 24, 31). Unit L4.

- Column widths (24): drag the dividers in the header to resize (min 48 px, Name min 120 px); double-click a divider to fit the widest visible value. Saved per view kind: host folders, disk folders, search results (`columns.<kind>.<column>`). The header shows a divider line on hover.
- Ellipsis (24, 23): every text cell clips to its column and ends in "…" (*verify* `truncate()`/`text_ellipsis()` in GPUI 0.2.2). A truncated cell shows its full text in a tooltip after the hover delay. Fix the same overflow in the storage header ("WI…", "26…" in the screenshot) and in sidebar rows.
- Label menu (19): each colour row shows a filled dot in that label's colour instead of the grey tag glyph; the file's current label gets a check; "Clear label" keeps its glyph.
- Folder look (31): Settings › Appearance "Show contents on folder icons", **off by default**. Off: plain folder glyph, or the known-folder glyph (§2.3). On: today's stacked thumbnails.

### 2.5 "More", Properties, log window (items 17, 20, 32). Unit L5.

- "More" (20): today it holds only Copy name. New contents, each greyed with a reason where it cannot act (read-only volume, not a host file): Copy name · Copy path in quotes · Duplicate (Ctrl+D) · Open in new window (S2's command; hidden until S2 is on `dev`) · Open in terminal (Windows Terminal, else PowerShell; Terminal.app; `$TERMINAL` or `x-terminal-emulator`) · Checksum… (uses `state/checksum.rs`: MD5, SHA-1, SHA-256 with copy buttons) · Hide / Show (hidden attribute on Windows, dot-rename asks first on Unix) · Select all of this kind. Archive and Extract items arrive with S6.
- Properties (17): one compact window. Header: icon or thumbnail, name (editable), kind, size. Body: a two-column key/value grid with small section headings, each section collapsible (state saved): General (location, size, size on disk, items, created, modified, accessed, attributes), Labels, rating and comment (editable; S9 sync state), Image and camera (every EXIF field the reader knows, GPS with copy and "open in map" link-free), Media (P3: codec, resolution, frame rate, bit rate, audio, duration), Document (P4/P5: pages, title, author, producer), Mac (forks, Finder info, type/creator) for disk files, Checksums (on demand). Values longer than two lines fold with "More". Add `state/properties.rs` `MetaProvider` (path or entry → `Vec<MetaSection>` on a background executor) so P3, P4, P5 and S9 add sections without touching the layout.
- Log window (32): wrap long lines by default (a Wrap toggle), which means variable row heights: replace the fixed-height list with GPUI's measured `list` (*verify*) so lines never draw over each other. Colour by level with new tokens `log_error`, `log_warn`, `log_info`, `log_debug`, `log_trace`; timestamp and target dimmed; the `file:line` shortened to the crate-relative path. Click a line to select it, Ctrl+C copies the selection. Chips become tab stops. No terminal button (Julian kept the window).

### 2.6 Customizer (item 4): Y4. Unit L6.

- Toolbar: right-click the command bar → "Customize toolbar…". The bar shows each item with a light outline and accepts drags; a sheet slides down under it with every available command as a tile (icon + label): the command table's actions (New, Cut, Copy, Paste, Rename, Share, Delete, Undo, Redo, Select all, Sort, View, Preview, Quick Look, Properties, Hidden files, Space map, Refresh, Up, Back, Forward, Open in terminal, New window, Compress, Extract), plus Divider and Flexible space. Drag tiles in, drag items out to remove (poof fade), drag to reorder, with the E6 drag machinery. A "Show" choice: Icon and text / Icon only. "Restore defaults" row at the bottom of the sheet; Done or Esc leaves. Saved `toolbar.items`, `toolbar.labels`. Commands that do not exist yet (Extract before S6) are left out of the sheet.
- Sidebar: right-click a section heading → "Customize sidebar…". Section headings get drag handles (reorder sections) and an eye toggle (hide a section); rows in Disks, Pinned and Cloud get an eye toggle (hide one disk or place) and Pinned keeps its reorder and remove. "Restore defaults", Done. Saved `sidebar.sections`, `sidebar.hidden`. Hidden disks stay reachable from the View menu's "Show hidden sidebar items".
- Everything animates: entering edit mode, the sheet, tiles lifting, gaps opening while dragging.

### 2.7 Glass pass (items 27, 28, 34). Unit L7.

Restyle every screen to the glass look in both themes. The sidebar and bars are translucent over the blur, the content surface is slightly raised, and menus, tooltips and popovers are translucent with a one-pixel highlight edge and a soft shadow from the theme. Radii come from `shape`. The screens: main, disk view, space map, Quick Look, Properties, Settings, log, picker, menus, toasts and the Recycle Bin. Items 27 and 28 come first: Julian re-pastes the two screenshots. Last, a motion pass against X1 §9 for every L surface.

## 3. Lane S: system and reach

### 3.1 The leak, the crash, the missing disk (items 10, 15): Y12. Unit S1.

Evidence so far: no panic in `<cache>/logs/disk-atlas.log`. The last two runs end with GPUI's `timed out waiting on app_will_quit`. Windows Error Reporting has `RADAR_PRE_LEAK_64` for `disk-atlas.exe` at 10:04 local on 2026-11-18, while search indexed about 475k items. Julian ran elevated ("admin") builds, and CPM and Seelen UI crashed; both are Tauri apps on WebView2. Earlier `0xc0000409` faults came from lane debug builds (16 and 17 Nov).

Hypotheses, in order. Measure each one with a sampling script: private bytes, commit and GPU dedicated/shared memory every second (`Get-Counter` or `Get-Process`, plus `\GPU Process Memory(*)`):
1. Search indexing and the metadata refine (`state/search.rs`, `state/search_tags.rs`, `state/picture_meta.rs`, `lib/search/*`) keep file bytes or unbounded caches alive. Commit grows until other processes' allocations fail.
2. Thumbnails and images: GPUI's image cache or `thumb_cache` never evicts, so GPU memory fills. WebView2's GPU process is the first thing outside our app to die when that happens, which fits Seelen and CPM.
3. The quit path blocks (saving sizes or the index on quit). That is the `app_will_quit` timeout, and the elevated instance lingers.
4. The elevated build specifically: the helper, or the low-level keyboard hook agent stalling input for other apps.

Fix the cause, not the symptom: caps and eviction where caches grow, and a bounded quit (each quit task gets ~500 ms, then is dropped). Write the measured budget into `performance.md` (Y12). If the cause is inside search-index or tag code that lane P's P7 rewrites, write the finding and the fix as an ask for P.

The second Lexar (10): W3 showed both NM790 twins on 2026-11-17, and today only the one with `C:` shows. Find where the second is dropped (strip/sources enumeration, a merge by model or serial, or filtering out a disk with no letter or no access). A disk is never hidden because it cannot be read; it shows with its permission state.

### 3.2 New windows, no console, image decode (items 14, 33): Y9, Y10. Unit S2.

- `NewWindow` command (Ctrl+N / Cmd+N, rebindable through the E8 table, in the "More" menu and the toolbar palette): opens a main window on the current folder, cascaded 24 px, with the saved sidebar width and window size. Global state (settings, labels, sources, search index, device access) is shared; per-window state (navigation, selection, view) is not. Closing the last window quits on Windows/Linux; macOS keeps the app. The single-instance protocol gains `Request::NewWindow { path }`. *Verify* that every `Global` the workspace assumes is per-app, and that `aux_window` owners work with several main windows.
- Console (33): Y10.
- `shell::decode_image(bytes_or_path, max_edge) -> Option<RgbaImage>` through WIC (`IWICImagingFactory`, an `IStream` over bytes for files inside disks), for P2's fallback (HEIC, AVIF, JXL, camera RAW with installed codecs). It never decodes more than `max_edge` (WIC scaler) and has a 256 MB input cap.

### 3.3 Removable media and optical drives (items 5, 35 facts): Y7. Unit S3.

- Hot-plug: Windows `CM_Register_Notification` (or `WM_DEVICECHANGE` on a message-only window) for volume and disk arrival/removal. Linux: UDisks2 signals over `zbus` (already a dependency), else polling `/sys/block` every 2 s. macOS: DiskArbitration, later; poll `/Volumes` every 2 s for now. The sidebar adds and removes rows with the slide/fade motion; a disk that is open when removed shows "Disconnected" in its view instead of erroring.
- Facts for L3's icons: bus type (`STORAGE_BUS_TYPE`: USB, SD, MMC, SATA, NVMe), removable, optical, and media present.
- Eject: an eject button on the row (hover) and in its menu. Windows: lock, dismount, then `IOCTL_STORAGE_EJECT_MEDIA` for removable media and optical drives, or `CM_Request_Device_Eject` for USB disks. Linux: UDisks2 `Unmount` then `PowerOff`. macOS: `diskutil eject`. On refusal, name the process holding the volume when the OS says (Windows Restart Manager, `RmGetList`), else "in use by another program". An app-open disk is closed first (rule 1).
- Optical: drives show even when empty ("No disc"); disc label and format; Eject and Close tray (`IOCTL_STORAGE_LOAD_MEDIA`). Data discs the host does not mount, or opened as raw, go through the existing `fs/iso9660` and `fs/udf` (UDF 2.50 metadata partitions are already handled; *verify* 2.60 for Blu-ray). `.iso` files open as images (*verify* the probe). Audio CDs show their tracks read-only, with no rip.
- SD/USB and optical write through the host filesystem like any host folder.

### 3.4 Archive engine (item 21): Y5. Unit S4.

- `crates/lib/src/archive/`: `ArchiveFs` implements the engine's read-only filesystem trait (*verify* the trait in `fs/mod.rs`), so the explorer, Quick Look, search, sizes and `extract::copy_out` work unchanged. Formats: zip (zip64, deflate, deflate64 if `zip` has it, bzip2, lzma, zstd, AES with a password callback), 7z (`sevenz-rust2`: LZMA, LZMA2, PPMd, BCJ, AES), tar and its gz/bz2/xz/zst forms, single gz/bz2/xz/zst files (one entry), RAR 4/5 read-only (Y5).
- Listing reads only headers or the central directory. Random access for zip and stored entries. Solid 7z, RAR and compressed tar need a stream, so reading one entry goes through a bounded extraction cache in the cache folder (LRU, default cap 2 GB, setting `archive.cache_gb`), with a progress callback.
- Hostile input: entry count cap of 1M; total-uncompressed and ratio caps (zip bomb: stop at a 1000:1 ratio past 1 GB); names through `extract::names::sanitize` (no `..`, no absolute or drive paths, no device names); symlinks listed but never followed outside the archive; recursion depth 0 (an archive inside an archive opens only when the user opens it). Fuzz targets `archive_zip`, `archive_7z`, `archive_tar`; seeds from small valid archives.
- Writer: `archive::create(format, level, password, sources, dest)` streams, reports progress, can be cancelled, writes to a temp name and renames at the end, never overwrites (unique name).

### 3.5 Archives in the app (item 21). Unit S5.

- Double-click an archive opens it as a folder. The breadcrumb shows the archive with an archive glyph, Back leaves it, and every list feature works (L4's columns too). Quick Look on an archive lists its top level. Password prompt sheet for encrypted archives; a wrong password says so.
- Menu and toolbar: Extract here (smart: a single top-level folder is not wrapped again), Extract to "<name>/", Extract to…; Compress replaces E9's "Compress to ZIP" with "Compress to <name>.zip" (one click) and "Compress…" (sheet: format, level, name, optional password for zip/7z). Progress and cancel through `state/transfers.rs`; a toast at the end with "Show".
- Drag entries out of an archive (copy-out path), and drop files onto an archive row to "Add to a new archive…": never modifies the existing one.

### 3.6 Android phones and cameras (item 5): Y7. Unit S6.

- Windows: `platform/wpd.rs`. `IPortableDeviceManager` enumerates devices; `IPortableDevice` + `IPortableDeviceContent` list objects; `IPortableDeviceResources` streams file bytes. A phone or camera shows under Disks with `phone` or `camera` glyph, its storages as volumes. Listing is lazy per folder (MTP is slow: show the first page as it arrives, budget-trace it). Copy from the device through the existing copy UI. Copy to the device, New folder and Delete go through WPD, behind the same explicit action and confirmation as host operations; there is no undo on the device, so Delete always asks.
- Linux: GVfs already exposes MTP and PTP under `/run/user/<uid>/gvfs/mtp:*`; list those as devices and treat them as host folders. No libmtp.
- macOS: no MTP (non-goal); PTP cameras show through ImageCapture later.
- Hostile input: object names through `names::sanitize` before they become host paths; caps on object counts per folder (100k).

### 3.7 iPhone and iPad (item 5): Y7. Unit S7.

- Read Lumen first: `X:\Documents\Coding\Projects\Desktop-Apps\Tauri\Lumen\src-tauri\crates\photos-import\src\iphone.rs` and `tests\iphone_spike.rs` (both GPL-3.0-or-later, same author, code may be reused with its header). Lumen uses `idevice = { version = "0.1.68", default-features = false, features = ["ring", "usbmuxd", "afc", "pair"] }`.
- Photos (DCIM) already come through WPD on Windows (S6). S7 adds the full view over `idevice`: AFC for the media partition (DCIM, Downloads, Books, Recordings…) and house_arrest for apps with File Sharing (their Documents folders, one folder per app). It needs Apple Mobile Device Service (Windows: the Apple Devices app or iTunes) or `usbmuxd` (Linux; macOS has it). If the service is missing, the row says what to install. Pairing uses the system's pair record; "Trust this computer" on the phone shows as a waiting state.
- Write: upload into AFC folders and app Documents, New folder, Delete, behind the explicit action and confirmation.

### 3.8 Labels, ratings and comments sync (item 3): Y8. Unit S8.

- Extend `state/labels.rs` (X7) with `rating: Option<u8>` (0–5) and `comment: Option<String>` (cap 2 KB) per path, with a `changed_at` timestamp.
- Platform adapters in `platform/file_meta.rs`: `read(path) -> Option<ExternalMeta>`, `write(path, &ExternalMeta) -> Result<WriteOutcome>` where `WriteOutcome` says whether the file kind can carry it.
  - macOS: `com.apple.metadata:_kMDItemUserTags` (binary plist array of `"Name\n<colour index>"`; reuse `crates/lib` `bplist`), `com.apple.metadata:kMDItemFinderComment`. Finder has no rating; keep it app-only there. Note in Properties that Finder may also keep comments in `.DS_Store`; Disk Atlas never writes `.DS_Store`.
  - Linux (Dolphin): `user.xdg.tags` (comma-separated), `user.baloo.rating` (0–10, stars × 2), `user.xdg.comment`.
  - Windows: `SHGetPropertyStoreFromParsingName` with `GPS_READWRITE`, `System.Keywords`, `System.Rating` (1, 25, 50, 75, 99 ↔ 1–5 stars), `System.Comment`; `IPropertyStore::Commit`. A file whose handler refuses (txt, folders, many others) returns `Unsupported`.
  - Mac disks inside Disk Atlas: Finder tags read from HFS+ xattrs (existing read-only); no writes until that format's writer exists.
- Label ↔ tag: the label's display name (editable in Settings) is written as the tag; on macOS the colour index too. Tags that are not label names are kept and shown in Properties (read-only list in this round).
- When: write-through after the user sets a value (background, toast on failure). Read back on Properties and Quick Look open, and by a throttled background pass over the folder being viewed (≤ 50 files/s, idle priority), cached by (path, mtime) so listings never pay. Conflict: if the file's mtime is newer than our `changed_at`, the file wins; else ours wins.
- Properties shows the three fields editable plus a line when the OS cannot store them on this kind of file.
- Tests: the plist/xattr/rating mappings and the conflict rule; hostile plists and xattr values.

## 4. Lane P: preview and search

### 4.1 Code highlighting and Quick Look's buttons (items 2, 18). Unit P1.

- `syntect` (`default-fancy`, pure Rust) plus `two-face` for syntaxes syntect lacks (TypeScript/TSX, TOML, Dockerfile…). Language from extension, then shebang, then first line. Scope → token mapping into the theme's `[syntax]` table (add the tokens to `Colors` now for both themes; L1 moves them).
- Highlight on a background executor: the first screen at once, then the rest in chunks of 2,000 lines; files over 5 MB or lines over 10,000 chars stay plain. Shared by the preview pane and Quick Look (`preview/text.rs`). The highlighted line cache has a cap and evicts with the preview.
- Quick Look buttons (18): the screenshot shows our pin + close row and the native maximize + close under it. Quick Look gets one cluster, styled like the main caption: pin, full screen, close (in that order, 46×32, same hover). No native caption buttons show. *Verify* the `TitlebarOptions` used by `aux_window` for Quick Look.

### 4.2 Images (item 25). Unit P2.

- In-app decoders first: extend the `image` crate's features to png, jpeg, gif (animated, played in Quick Look), webp (animated too), bmp, ico, tiff, tga, dds, hdr, exr, qoi, pnm; svg via `resvg`; icns via the existing reader. Camera RAW (CR2, CR3, NEF, ARW, DNG, ORF, RW2, RAF, PEF, SRW): the largest embedded JPEG preview, found through the TIFF/EXIF reader (no demosaic).
- Fallback: S2's `shell::decode_image` (WIC) for HEIC/HEIF, AVIF, JXL and anything with an installed codec. Until S2 is on `dev`, the shell thumbnail stands in.
- Large images decode at the view's size (never full-size into memory past 64 MP); zoom re-decodes the visible region at 1:1 for formats that allow it (jpeg, png, tiff), else scales.

### 4.3 Video and audio (item 25): Y6. Unit P3.

- Sidecar: port Lumen's `Ffmpeg` handle (`X:\...\Tauri\Lumen\src-tauri\crates\photos-media`): bundled `ffmpeg`/`ffprobe` beside the exe, then `PATH`; children die with the app (job object on Windows through a safe wrapper crate, or an ask for lane S's review). A missing ffmpeg gives a poster from the shell thumbnail and the line "Install ffmpeg to play videos" with a link-free path hint.
- Player in Quick Look. `ffprobe` gives streams and duration. Video: `ffmpeg -ss <t> -i <f> -f rawvideo -pix_fmt bgra -vf scale=<fit to view, max 1920 wide> -` piped into a double-buffered GPUI image (*verify* the cheapest per-frame image update in 0.2.2; measure the frame time and record it). Audio: a second process to `f32le` 48 kHz stereo into a `cpal` stream, and the audio clock drives video frame timing. Controls: play/pause (click the video, or K), scrub bar with hover time, ±5 s (←/→), volume, mute (M), loop, elapsed/total. They fade out after 2 s idle and fade back on mouse move. Files inside disks and images are copied to the bounded extraction cache first (seeking needs a file).
- Audio files (mp3, flac, wav, ogg, opus, m4a, aiff) get the same player, with cover art and title/artist/album from `ffprobe` tags.
- Preview pane: a poster frame at 10% and the duration; icon-view thumbnails for videos inside disks through the same path (host files keep the shell thumbnail, X11).
- Properties: a Media section through L5's `MetaProvider`.

### 4.4 PDF and CSV (item 26): Y6. Unit P4.

- PDF: `pdfium-render`, binding `pdfium` dynamically from beside the exe (bblanchon/pdfium-binaries, BSD-3/Apache-2.0). Quick Look: pages rendered on a background executor at the view's DPI, virtual scroll, page n of m, fit width / fit page / zoom, Find (pdfium text search with highlights). Pane: first page. Properties: title, author, subject, producer, pages, page size. Encrypted PDFs ask for the password. Missing library: a notice and the shell thumbnail.
- CSV/TSV: `csv` crate; delimiter sniffed from the first 64 KB (`,` `;` tab `|`); encoding UTF-8, UTF-16 with BOM, else Windows-1252; a virtual grid with a sticky header row, row numbers and column widths from the first 200 rows, streaming up to 1M rows with a "showing first 1,000,000" line. The grid is a component P5 reuses for spreadsheets.

### 4.5 Office (item 26): Y6. Unit P5.

- Host files on Windows: the file type's preview handler (`HKCR\.<ext>\ShellEx\{8895b1c6-b41f-4c1c-a562-0d564250836f}` → CLSID), created out of process. Initialize with `IInitializeWithFile`, falling back to `IInitializeWithStream`, call `SetWindow` on a child HWND placed inside the Quick Look body (the same placement Q2 uses for the `wry` webview in `components/html_pane.rs`), then `DoPreview`. `SetRect` runs on resize and `Unload` on close or file change. A handler that hangs for 5 s is abandoned, and the fallback shows. `opus-engineer` builds it; lane S's lead reviews the `unsafe` before P5's checkpoint (ask in `lane-s.md`).
- Built-in fallback (other OSes, no Office installed, files inside disks, handler failure): docx: `word/document.xml` via `quick-xml`, giving headings, paragraphs, bold/italic/underline, lists, tables and inline images from `word/media`, laid out natively. xlsx: shared strings plus sheet XML into P4's grid, with sheet tabs and basic number and date formats. pptx: one card per slide with its title, text and images. ODF: odt and ods the same way through `content.xml`. Legacy doc/xls/ppt: preview handler only, else the shell thumbnail and "No preview for this format".
- Hostile input: zip caps from S4 (or the `zip` crate with the same entry count, size and ratio caps until S4 lands), XML depth cap of 256, text cap of 20 MB per part, image caps as P2.

### 4.6 3D in the preview pane (item 16). Unit P6.

- The pane shows a still render of STL, OBJ, PLY, glTF/GLB and 3MF through Q8's wgpu readback renderer, at a fixed three-quarter view sized to the pane. It re-renders when the pane is resized (debounced 150 ms) and takes no input. Icon-view thumbnails for the same formats come from a bounded background queue (one shared GPU device, at most 2 renders in flight) into `thumb_cache`.

### 4.7 Search suggestions from real values (item 29): Y11. Unit P7.

- During indexing and the metadata refine, build per-field dictionaries: camera make and model, lens, extension and kind, label names, year, folder names (top 64k by count). Each value is interned once (string arena plus `u32` ids, with counts). They persist next to the index (`lib/search/persist.rs`, versioned, a hostile-input reader with a fuzz target `search_dicts_load`) and load with it.
- Suggestions: "Name contains …" first, then values matching the typed text at a word start (case and accent folded with `lib/search/fold.rs`), ranked by count, at most 8, each showing its count ("Camera: Canon EOS R6 · 1,204"). Typed text that matches nothing offers only the name item.
- Efficiency: the index loads from disk at start and refreshes incrementally by comparing folder mtimes, re-listing only changed folders, at idle priority. Record the memory and time for 475k and 1M items in `performance.md` (with S1's budget). Act on S1's ask if the leak was here.

### 4.8 Glass and motion pass for P surfaces. Unit P8.

Quick Look (every previewer), the preview pane, the search field and suggestions, and the CSV/PDF/video controls get L1's tokens and L7's glass look in both themes, then a motion pass against X1 §9.

## 5. Changes during build

(One line per change later work must know, with the unit id and date.)
- L1 (2026-11-18): themes are in `crates/app/src/theme/{data,library}.rs`; new colour tokens go in both `assets/themes/*/theme.toml` and `theme/colors.rs` (`Colors::set` needs the key). Built-ins ship `glass.enabled = false` until L7, and `density.row_height` / `sidebar_row` are 30 / 28 (today's look; live through `scale::Density`). Only those two density keys are read by components so far; `shape`, `bar_height`, `scrollbar*`, `fonts.size*` and the glass alphas are parsed and carried in `Theme` for L2 to L7 to read. The theme choice per slot is the settings family keys `theme.day` and `theme.night`; Transparency is the `window_material` key.
- 2026-11-18 P1: highlighting runs on the whole text at load (<= 256 KB), not in chunks; Colors::syntax holds the 8 code colours until L1 moves them.
- 2026-11-18 P3: the player is `media/player.rs` (engine) + `views/media_view.rs`; opens paused; volume/mute are process statics; in-disk video thumbnails are capped at 128 MiB; the Media section of Properties waits for L5 (`MediaPreview::facts()` is the function to call).
- 2026-11-18 S2: several main windows share `Sources` and `Transfers` through `app::Shared`; `Search` and `Sizes` stay per window until P7 moves the index store out (so two windows can each hold an index of the same place). New windows go through `open_main_window` in `main.rs`; `aux_window::main_window()` is the active main. `shell::decode_image` is P2's WIC fallback.
- 2026-11-18 L6: the toolbar is a saved list (`toolbar.items`, `components/bar_items.rs`); a new command goes into `Cmd` (key, icon, name, action) and `Cmd::PALETTE`. Preview is an ordinary item, no longer fixed. The sidebar order and hidden rows are `sidebar.sections` and `sidebar.hidden` (`state/sidebar_layout.rs`); a new sidebar section needs a `Section` variant and a push in `Sidebar::render`.
- P5 (2026-11-18): the preview handler is parented to an **owned popup** (the `html_pane.rs` mechanism), not a child HWND: GPUI draws through DirectComposition above child windows. Code: `platform/preview_handler.rs` (`unsafe`, awaiting lane S's review), `components/handler_pane.rs`. `DISK_ATLAS_NO_PREVIEW_HANDLER=1` forces the built-in renderer. The popup shows only after the handler's `DoPreview` returned; until then (and after a failure or the 5 s limit) the built-in view is what you see. The shot tool's PrintWindow capture does not include owned popups: use a screen grab to see a handler.
- P7 (2026-11-19): search dictionaries are `lib/search/dict.rs` (saved as `<id>.dict` beside the index); suggestions go through `search_tags::suggest_with`; `Search` evicts indexes past `INDEX_BUDGET` (768 MB). Host indexes are not persisted yet (P7 part 2).
- 2026-11-19 S4: RAR is read through libarchive 3.8.11 vendored in `vendor/libarchive/`, built by CMake from `crates/libarchive-sys` (so building the workspace needs CMake; feature `rar` on `disk-atlas-lib`, default on). libarchive cannot read RAR4 solid archives or decrypt RAR: both are `Unsupported`, not a password prompt.
- S5 (lane S, 2026-11-19): drag-out works for rows of any non-host source (disk, image, archive), as a copy-out job, within the window only (GPUI has no outgoing OS drag). A drop onto an archive row opens the Compress sheet as "Add to a new archive" beside it. Zip volumes report `local_times` (MS-DOS times).
- S8 (lane S, 2026-11-19): the conflict rule has one exception: a file that carries none of label, rating and comment never wins (a kind that cannot store them reads as blank on Windows, and save-by-replace drops xattrs), so clearing all three in Finder or Dolphin does not clear ours. A tag matches a label by its custom name or its default name. On macOS the rating is not compared (Finder has none). After a write-through the entry is stamped with the file's new mtime (`labels::stamp`).
- S8 part c (lane S, 2026-11-19): the background pass over the folder shown only reads: it takes a file's values when the file wins and never writes ours back (a write needs the user's action; Properties and the label menu still write through). Mac disks' Finder tags colour the rows only; they are not copied into the labels store. GPUI 0.2.2 has no executor priority, so "idle priority" is the 20 ms-per-read throttle.
