# X1. Explorer parity: the 2026-11-16 list

Written by Fable on 2026-11-16 from Julian's list of 33 items. This is the spec. The work plan (lanes, sessions, hand-off rules, start prompts) is `.claude/docs/x-lanes.md`. Read only the sections your session unit names.

**Intent.** Disk Atlas is meant to replace the system file explorer, not sit beside it. The list closes the gap: the window behaves like a native one, the everyday explorer features exist, Quick Look shows real content, and the app can stand in for Explorer (Win+E, default file manager, file picker).

**Non-goals.** No new filesystem formats. No redesign of what R1 settled (layout, tokens, type). No tabs, no dual pane. No replacement of the native file dialog on Windows or macOS (decision X4).

**Anti-goals.** A build that passes checks but looks generated: mixed icon weights, literal colours, unanimated state changes, menus with ragged columns. Tests that restate the UI. Opus doing work Sonnet or Haiku can do.

## 0. Rules for every item

1. `.claude/CLAUDE.md` rules 1 to 9 and `.claude/rules/app-ui.md` hold. Lean build policy holds (`orchestration.md`).
2. **Design quality.** Every colour, size, radius and duration comes from `theme`. One icon set, one stroke weight. Sentence case. 4 px grid. No gradients, glows or emoji. Every surface is checked in dark and in light.
3. **Everything animates** (Julian, 2026-11-16: "animate everything, even settings"). Every state change a user can see has a transition from `theme::motion` and a reduced-motion form (a short fade). §9 lists the motions. Lists never animate row reordering (speed budget).
4. **Focus rings show for keyboard focus only.** A mouse click never draws the ring (item 22).
5. **GPUI calls are read from source first** (rule 6). Items marked *verify* name what to check before building.
6. **Tests.** Pure logic with real branches only: parsers (path input, tag query, EXIF, registry values, saved sizes file), the delete decision, drop semantics, hotkey parsing. Hostile-input test for anything that reads a file or the registry. Nothing for rendering.
7. A setting's default may change (item 26) but a value the user saved is never overwritten.

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| X1 | **Win+E and "default file manager" use per-user registry keys**, as the Files app does: `HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command` (Default = `"<exe>"`, `DelegateExecute` = empty) for Win+E, and `HKCU\Software\Classes\Directory\shell` / `Folder\shell` `open\command` = `"<exe>" "%1"` for folders opened by other apps. Off by default, undone exactly (saved previous values). | Works when the app is not running, no hook, no background process. Seelen's way is a low-level keyboard hook (`WH_KEYBOARD_LL`) inside its always-running shell; that only works while a process is resident. |
| X2 | **A custom global shortcut needs a resident agent**: `disk-atlas --agent`, started at sign-in only when the user sets a custom shortcut. `RegisterHotKey` for ordinary chords; `WH_KEYBOARD_LL` only when the chord includes the Windows key. macOS: the same agent with a Carbon/`CGEventTap` hotkey (later, needs signing; setting hidden until then). Linux: no agent; Settings shows the command to bind in the desktop's own shortcut settings and registers `inode/directory` with `xdg-mime` for the default-file-manager toggle. | Smallest resident footprint; nothing resident by default. |
| X3 | **HTML previews use a webview; this is the one exception to "no webview"** (Julian, 2026-11-16). `wry` child webview (WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux) inside the Quick Look body and the preview pane. Markdown is rendered natively with `pulldown-cmark`, no webview. Remote content is blocked until the user presses "Load remote content"; navigation away from the file is blocked; files inside a disk or image are served through a custom protocol from extracted bytes. If WebView2 is missing, the preview falls back to source text with a notice. | Local files are hostile input; a preview must not phone home. |
| X4 | **File picker: an explicit mode, plus Linux portal.** `disk-atlas --pick` (§7) is what apps such as Lumen call. "Replace the system dialog" exists only on Linux (xdg-desktop-portal `FileChooser` backend). On Windows and macOS the switch is shown disabled with one line saying the system offers no supported way. | Replacing the common dialog in other processes needs code injection into every app; not built. |
| X5 | **Permanent disk permission: a demand-start Windows service** `DiskAtlasHelper`, installed by one UAC prompt from Settings or the permission notice. Read-only block reads over a named pipe, speaking `provider-protocol.md`'s elevated-helper protocol. Guards, all required: pipe DACL allows only the installing user's SID; the service checks the client process image path equals the installed `disk-atlas.exe`; service and app must live in a folder only administrators can write (else the option is refused and the per-launch helper is used); device paths are validated against the enumerated disk list; the service exits when its last client disconnects; no write operation exists in the protocol. Writes to disks keep their own explicit elevation and confirmation (rule 1). Linux: a polkit action with `auth_admin_keep`. macOS: later (needs a signed privileged helper). | One prompt ever, without a process that runs when the app is closed. The remaining risk is stated in §6.4. |
| X6 | **Windows shell COM lives in one module**, `crates/app/src/platform/shell.rs`, owned by lane W, built on the `windows` crate. Other lanes call its safe functions (§6.6). `unsafe` there is approved by the lane W lead (Opus) with `// SAFETY:` comments. | Keeps `unsafe` in one reviewed place; Sonnet lanes write none. |
| X7 | **Labels are stored by the app** in `labels` in the config folder, path-keyed, loaded into memory at start; in-app rename, move and delete keep it in step. On macOS the label is also written to the Finder tag xattr. Seven Finder colours with editable names. | Per-file reads of xattrs or alternate streams during a listing would break the listing budget. |
| X8 | **Saved folder sizes.** The host sizes index is written to the cache folder (on quit, and at most every 5 minutes when changed). On launch it is loaded and shown at once; a low-priority background walk then re-measures and swaps results in silently. No "calculating" state when a saved value exists. | The walk is already fast (500k files in under 3 s warm); persistence removes the wait, the background pass keeps it right. |
| X9 | **Delete goes straight to the Recycle Bin**, no alert, with a toast "Moved to Recycle Bin · Undo". `confirm_recycle` default becomes off. If the bin cannot take it (error from the system, or `FOFX_RECYCLEONDELETE` refusal), one alert offers permanent deletion. Shift+Delete always asks. | Item 19. |
| X10 | **Lanes merge themselves**: at a checkpoint a lane rebases on `dev`, runs the batched checks, and fast-forwards `dev` (`git -C <main worktree> merge --ff-only <branch>`). No lead session. | Three sessions, no fourth. |
| X11 | **Thumbnails for host files on Windows come from the shell** (`IShellItemImageFactory`), which covers video, PDF, Office and anything with an installed handler. Files inside disks and images use in-app decoders. | Widest coverage for the least code. |
| X12 | New dependencies, each recorded in `Cargo.toml` with a comment and re-checked for licence and an 18-month release by the lane that adds it: `windows` (W), `winreg` (W, E), `wry` (Q), `pulldown-cmark` (Q), an EXIF reader (`kamadak-exif`, or `nom-exif` if the first is stale) (Q), `zip` (E), `zbus` (W, Linux only), `windows-service` (W). | Rule 7. |

## 2. Lane W items: window and system

### 2.1 Logs first (items 18 part, 24)
- Add a file sink: `tracing` writes to `<cache>/logs/disk-atlas.log`, rotated at 2 MB, three files kept, plus an in-memory ring of the last 5,000 lines. Install a panic hook that logs the panic and backtrace before the default hook.
- **Log console**: an aux window (`views/log_console.rs`). Virtualised list, level chips (Error, Warning, Info, Debug), a find field, "Copy", "Open log folder", follow-tail toggle. Opened from Settings › Advanced, the title bar's overflow, and Ctrl+Shift+L.

### 2.2 The invalid-handle errors and the crash (items 18, 31)
Evidence in hand: `window not found` is GPUI's `app.rs:1388/2201` and `window.rs:4725`: the app updates a window handle after the window is gone. `0x80040102` is `DRAGDROP_E_INVALIDHWND` and `0x80070578` is `ERROR_INVALID_WINDOW_HANDLE`: GPUI's window teardown (`RevokeDragDrop`, `DestroyWindow`) runs on a window already destroyed. Both appear when an aux window (Properties, Quick Look) closes.

Hypotheses, most likely first. Test in this order; stop at the first that explains the evidence:
1. `aux_window::close_window` / `close_all` call `remove_window()` on a window the platform is already closing (double teardown). Check every path: caption close, Esc, main-window close, `window_closed`.
2. A task or subscription outlives its aux window and calls `handle.update` (Quick Look loaders, Properties checksum, thumbnails).
3. `keep_on_top::set` or another raw-HWND call runs with a stale handle. A recycled HWND can belong to another process, which would explain other apps misbehaving.
4. The DirectX device is lost (GPUI's `directx_renderer`), which also disturbs other GPU apps. Look for device-removed lines in the new log file around a crash.

Deliver: the cause written in "Changes during build", the fix, and no `window not found` / invalid-handle lines when opening and closing each aux window 20 times. If the cause is inside GPUI 0.2.2 and cannot be avoided from app code, stop and report (do not patch GPUI without Julian).

### 2.3 Drag regions (items 1, 4, 32)
`titlebar.rs:401` already marks a `WindowControlArea::Drag` region, yet dragging fails. *Verify* how GPUI 0.2.2 hit-tests `WindowControlArea` on Windows (`platform/windows/events.rs`, `WM_NCHITTEST`) and what occludes it (the translucent material layer, a full-size child, the breadcrumb). Fix so that every empty pixel of the main bar, the Quick Look bar, the Properties bar, Settings and the log console drags the window; double-click zooms; interactive children still take clicks. One helper in `aux_window.rs` so all bars share it.

### 2.4 Window controls (item 5, 27)
Right cluster of the main bar, left to right: **Settings** (gear), **Keep on top** (pin, a toggle with a filled state), **Full screen** (expand/contract), a hairline divider, **Minimize**, **Maximize/Restore**, **Close**. Each 46×32 hit box on Windows (the system metric), icons from the app set, hover fill from tokens, close hovers red (the one fixed system colour, token `caption_close_hover`). Min/Max/Close keep `WindowControlArea::{Min,Max,Close}` so Snap Layouts appears on Maximize hover. Full screen calls `toggle_fullscreen` (F11); in full screen the bar stays, the button shows contract. Keep on top uses `keep_on_top::set` on the main window; the state is per window, saved as `window.main.on_top`. Aux windows get Minimize where it makes sense (log console, Settings), plus pin on Quick Look (existing setting stays as its default). macOS keeps traffic lights; only gear, pin and full screen are drawn. Linux: client-side controls as on Windows.

### 2.5 Missing drive (item 2)
Two physical disks with the same model show as one. Find where `sources.rs` keys or merges disks by model or label (`host_disk_label`, `add_disk`, the disk-strip join) and key by device path. When two disks share a label, the sidebar adds a quiet disambiguator: the drive letters or mount points, else the device number ("Lexar SSD NM790 4TB · D:" ). Test: two prepared disks with equal models stay two.

### 2.6 Permanent permission (item 33): §6.4.
### 2.7 Default file manager, Win+E, custom shortcut (item 28): decisions X1, X2. Settings › General › "System integration": "Open folders with Disk Atlas" (off), "Win+E opens Disk Atlas" (off), "Global shortcut" (a recorder field, empty). `disk-atlas <path>` opens that folder; a second launch hands its path to the running instance (single instance over a named pipe / Unix socket) and exits.
### 2.8 File picker (item 29): §7.
### 2.9 Shell module: §6.6.

## 3. Lane E items: the explorer

### 3.1 Icons (item 9)
*Verify* what `assets/` and `theme/glyphs.rs` hold. Continue that set if it is a real set; otherwise adopt Lucide (ISC), 16 px, 1.5 px stroke, `currentColor`. Add the icons the menus, command bar, sidebar and window controls need (about 70). One naming scheme in `glyphs.rs`. A Haiku runner imports and registers the files from a list the lead writes.

### 3.2 Right-click menu (items 10, 15)
`components/menu.rs` gains: a leading icon column (16 px, fixed), a right-aligned shortcut column in the muted text colour, section dividers, a top **action row** of icon buttons with tooltips. Structure for a file or folder row:

```
[ Cut ][ Copy ][ Rename ][ Share ][ Delete ]        ← icon row
Open                                      Enter
Open with                                     ›
Quick Look                                Space
Open in new window                    Ctrl+Enter
──
Copy as path                        Ctrl+Shift+C
Copy to… / Move to…
Paste (when the clipboard has files)
──
Pin to sidebar / Unpin
Label                          ● ● ● ● ● ● ●  ✕
Compress to ZIP
(Set as desktop background, Rotate left, Rotate right: pictures only)
──
(Mac rows: Copy Mac path, Copy node id, Show original: under "More" ›)
Copy to this computer (disk rows)
──
Properties                           Alt+Enter
```
Copy and Copy as path are top level; "Copy as" disappears. "Open in Explorer / Show in Explorer" is removed everywhere (`file_manager_name` goes); for a disk image the row becomes "Show in folder", navigating inside Disk Atlas. Folder background, sidebar and disk menus get the same icon and shortcut treatment and keep their rows. Menus open with the §9 motion and keep keyboard navigation and type-ahead.

### 3.3 Command bar (item 16) and the image buttons (item 6)
A bar under the top bar (in `toolbar.rs`): **New ▾** (Folder, Text file), Cut, Copy, Paste, Rename, Share, Delete, divider, **Sort ▾**, **View ▾**, divider, context actions for the selection (pictures: Set as background, Rotate left, Rotate right; archives and images: Open; disk rows: Copy to this computer), **⋯** overflow (Select all, Open disk image… Ctrl+O, Open disk image folder…, Log console, Settings), and at the right **Preview** (toggles the details pane). Buttons disable, not vanish, when nothing is selected; context actions cross-fade. Narrow windows move items into ⋯ from the right. The two "Open disk image" buttons leave their current place: images open by double-click, by dropping onto the window, by Ctrl+O, and from ⋯.

Rotate: lossless formats are re-encoded; JPEG is rotated by rewriting the EXIF orientation tag (insert a minimal APP1 when absent), never re-compressed. Share and Set as background call §6.6. Compress uses `zip` on the transfers queue with the existing progress UI.

### 3.4 Editable path (item 17)
Clicking empty breadcrumb space, Ctrl+L or Alt+D turns the crumbs into a text field holding the full path, selected. Enter navigates; Esc restores. Accepts host paths, `~`, `%VAR%`, `shell:` names that §6.6 can resolve, device paths, and the app's own paths for places inside disks (the form "Copy as path" produces, so the two round-trip). A bad path shakes the field once and says why under it. Completion lists child folders (background, generation-tagged). Crumb right-click keeps "Copy address". New `components/path_field.rs`; reuse the text input behind `search_field.rs` (extract it to `components/text_input.rs` if it is not already shared).

### 3.5 Delete and the Recycle Bin (items 19, 20): decision X9
*Verify* in the `trash` crate source what happens today when an item is too large for the bin, and which flags it passes. **Recycle Bin** sidebar row under the pinned folders, with a count badge off by default. Its view lists `trash::os_limited::list()` with columns Name, Original location, Date deleted, Size; actions Restore, Delete permanently, Empty Recycle Bin (asks). On macOS and Linux the same through the crate where it supports listing; else the row opens the Trash folder.

### 3.6 Sidebar: pinned folders and other apps' places (items 7, 8)
- **Pinned** section: add by menu or by dragging a folder in; reorder by drag; remove by menu. Stored in the existing `pinned` key.
- **First run** (the key is empty): import the system explorer's pins. Windows: `shell::quick_access()` (§6.6). macOS: Finder favourites from `com.apple.LSSharedFileList.FavoriteItems.sfl3` (bplist; use `lib::mac::bplist` and `alias`; on any parse error, fall back to Desktop, Documents, Downloads, Pictures). Linux: `~/.config/gtk-3.0/bookmarks` (Nautilus, Nemo, Thunar) and `~/.local/share/user-places.xbel` (Dolphin), merged without duplicates.
- **Settings › Browsing › "Sync pinned folders now"** re-imports and adds what is missing; never removes.
- **Cloud and app places** section, detected at start and on the sync button. Windows: every CLSID under `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace` whose class has `System.IsPinnedToNameSpaceTree = 1`; name from the class default value, folder from `Instance\InitPropertyBag\TargetFolderPath` (or `TargetKnownFolder` through §6.6), icon from `DefaultIcon`. That covers OneDrive, iCloud Drive, iCloud Photos, Dropbox, Google Drive. WSL: a "Linux" row listing `\\wsl.localhost\` distributions. macOS: `~/Library/CloudStorage/*` and iCloud Drive. Linux: GVFS mounts under `/run/user/<uid>/gvfs`. Registry and file contents are hostile input: bounded reads, missing folders skipped.
- Icons from other apps are shown at 16 px from the icon resource through `shell::icon()`; when that fails, a generic cloud glyph.

### 3.7 Drag and drop (item 3)
In-app, with GPUI `on_drag` / `on_drop` / `on_drag_move` (*verify* signatures in `elements/div.rs`):
- Sources: selected rows and icon tiles (the whole selection travels), sidebar pinned rows (reorder).
- Targets: folder rows and tiles, breadcrumb crumbs, sidebar pinned folders, sidebar volumes and cloud places, the list background (current folder), the Pinned section itself (pins a folder).
- Meaning: same volume moves, different volume copies; Ctrl forces copy, Shift forces move; from a disk Disk Atlas reads to the host it is "Copy to this computer"; onto a volume with no writer the drop is refused and the cursor says so. All through `ops` and the transfers queue, with undo.
- Hovering a folder for 700 ms opens it (spring-loading); the list edges auto-scroll.
- The ghost: the first item's icon and name with a count badge; the target shows the selection fill at low opacity and a 1 px outline (§9).
- From outside: `ExternalPaths` dropped on a folder or the list copies or moves in; an image file dropped on the window frame area opens it as a disk image when the list is not a host folder.
- Dragging out to other apps uses `shell::drag_out` (§6.6) when lane W has delivered it; until then rows drag only inside the app.
- Dropping a file onto itself or a folder into its own descendant is refused (tested).

### 3.8 Hotkeys (item 12)
The keymap exists (about 160 bindings). Add what Explorer users expect and is missing after a read of `keymap.rs`: Ctrl+Shift+N new folder, F2, Alt+Enter, Ctrl+L / Alt+D, Alt+Up, Alt+Left/Right, Backspace, F5, Ctrl+Shift+C, Delete / Shift+Delete, Ctrl+N new window, Ctrl+W, Ctrl+, settings, F11, Ctrl+Shift+L, Ctrl+1/2/3 views, Ctrl+Z / Ctrl+Y, Ctrl+A, Ctrl+F, Ctrl+O. macOS equivalents with Cmd. Menus and tooltips show the binding (one lookup function, so a rebinding shows everywhere). **Settings › Keyboard**: a searchable list of every action with its binding, a recorder to change it, conflict notice, "Reset". Overrides saved as `key.<action> = <chord>`.

### 3.9 Settings (items 21, 22, 23, 26)
- Theme choices read **System, Light, Dark**; stored values become `light` / `dark`, and `day` / `night` are read as those forever.
- The focus ring rule of §0.4 applies to switches, choices, buttons and rows: track the last input kind (pointer or key) in one global and draw the ring only after a key.
- Motion: section change (cross-fade with an 8 px slide), switch thumb, choice pill sliding between options, search results filtering (fade), help text reveal. §9.
- Defaults reviewed against what the system explorer does: `copy_system_items` on, `keep_forks_on_copy` on, `confirm_recycle` off, `watch_changes` on, `details_pane` on, `folder_sizes` stays `open_folders`. Record the final table in "Changes during build".

### 3.10 Labels (item 11): decision X7
`state/labels.rs`: load, set, clear, rename/move hooks from `ops`. Menu row of seven dots plus clear (§3.2); a dot beside the name (the existing `label_dots` drawing); a **Labels** sidebar section, one row per colour in use, that runs the search `label:<name>`; Settings › Appearance lets names be edited. On Mac disks the existing read-only Finder labels show the same way. The `label:` search tag is lane Q's (§4.5); E exposes `Labels::matches(path, colour)`.

### 3.11 Saved folder sizes (item 30): decision X8
Engine work in `crates/lib/src/sizes/`: a writer and reader for the host index (`index.rs` already validates an index "from a saved file"; reuse `search/persist.rs`'s framing: magic, version, length, checksum, every count bounded). Reader tests: round trip, truncated, wrong version. App: `state/sizes.rs` loads at start off the UI thread, serves saved values immediately, starts the walk at background priority after the first listing is on screen, replaces values without a "calculating" flash (numbers cross-fade only when they change). A drive whose saved file is older than 30 days or whose volume serial changed is ignored.

## 4. Lane Q items: Quick Look, details, search

### 4.1 Rendered Markdown and HTML (item 14): decision X3
- `.md`, `.markdown`: `pulldown-cmark` events to a native GPUI document: headings, emphasis, lists, task lists, tables, block quotes, code blocks (monospace, no highlighting needed), links (open in the browser after a confirm showing the URL), images (relative paths resolved through the same filesystem, decoded by the existing image path, bounded size). A **Rendered / Source** segmented control in the preview bar, remembered.
- `.html`, `.htm`, `.xhtml`, `.svg` (as a document), `.mht` not included: the webview pane. *Verify* that `wry`'s `build_as_child` accepts GPUI's window handle (`raw-window-handle` 0.6) and how to position the child over the preview body on resize and scroll; the webview is hidden while a menu or modal overlaps it (a child window draws over GPUI content). Same Rendered / Source control. JavaScript on; new windows, downloads and navigation off; devtools off.
- The preview pane in the main window and the Quick Look window share one component.

### 4.2 3D models (item 14, second half)
The designs exist: find the G0, G1 and Q1 sections (`grep -n "G0\|G1\|Q1" .claude/docs/design/*.md .claude/docs/roadmap.md`) and build them as written, in their order, starting with the formats whose parser is smallest (STL, OBJ, PLY, then glTF/GLB, then 3MF). The `ql_model_view` setting already exists. If a design section is missing or contradicts GPUI 0.2.2, stop and report rather than design.

### 4.3 Details and EXIF (item 16)
The Details pane and Properties gain, where the file has them: dimensions, colour space, bit depth, DPI; **all EXIF, GPS, IPTC and XMP fields** grouped (Camera, Lens, Exposure, Date, Location, Software, Other), with raw tag names on hover and copy on click; audio and video container facts that need no decoder (duration, codec names, sample rate, from the container header; MP4/MOV, MKV, WAV, FLAC, MP3 ID3) only if a small maintained crate gives them, else skipped; for any file: created, modified, accessed, attributes, owner, link target, allocated size, alternate streams or forks, the 12-byte signature and detected type; for folders: counts and saved size. GPS shows coordinates and "Open in maps". Parsing runs on the background executor over a bounded prefix (EXIF lives in the first 256 KiB in practice; cap at 1 MiB), hostile-input tested.

### 4.4 Thumbnails (item 15): decision X11
`state/thumbnails.rs` gains providers in order: embedded EXIF thumbnail (JPEG, HEIC, RAW: instant), in-app decoders (existing formats, plus SVG through the `resvg` already in the lock file, ICNS, ICO), then for host files on Windows `shell::thumbnail(path, edge)`. Linux reads `~/.cache/thumbnails` (freedesktop, MD5 of the URI) when present. macOS: later. Folder tiles show up to three child thumbnails fanned, only in icon view at 96 px and above. Thumbnails persist in `<cache>/thumbs` keyed by path, size and modified time, capped at 256 MB, evicted oldest first. Fade in on arrival.

### 4.5 Search tags (item 17)
Model on Lumen (`X:\Documents\Coding\Projects\Desktop-Apps\Tauri\Lumen\src\lib\search-tags.ts`, `search-expr.ts`, `hooks/use-tag-search.ts`; read those three, nothing else): a tag is a chip `{label, value}`; typing shows a suggestion list where the start of each matched word is bold; Enter or Tab turns the suggestion into a chip; chips sit before the text, Backspace at the start removes the last, each has a close button; tags combine as AND, same-kind tags as OR.

Tags: **Kind** (folder, picture, video, audio, document, archive, disk image, …from `search/kind.rs`), **Extension**, **Size** (ranges and `> 100 MB` typed), **Modified**, **Created** (today, this week, this month, this year, a year, a typed range), **Label**, **Location** (this folder, this disk, everywhere), and from pictures **Taken** (date), **Camera**, **Lens**, **ISO**, **Focal length**, **Dimensions**, **Has GPS**. Typed forms work too: `kind:picture modified:2025 camera:"X-T5"`.

Engine (`crates/lib/src/search/query.rs`): add filter predicates for dates and sizes if `m4-search.md`'s filters do not already cover them (read its filter section first). Picture tags need metadata the index does not hold: a **metadata cache** built on first use of a picture tag for the pictures in scope (progress shown in the field, cancellable), saved in `<cache>/meta` keyed by path, size and modified time, and reused. The cache reader is a parser of a saved file: bounded and tested.

### 4.6 Byte viewer (item 13)
Read `views/bytes.rs` and `state/bytes.rs` first and add only what is missing from: a **data inspector** side panel for the cursor (i8 to i64 and unsigned, both endiannesses, f32, f64, Unix / HFS / FILETIME / FAT dates, GUID, 4-char code, UTF-8, UTF-16, Mac OS Roman); **Go to offset** (Ctrl+G; hex, decimal, `+`/`-` relative, percent); **Find** bytes or text with next/previous and a match count (background, cancellable); selection with offset and length in the status line; **Copy as** hex, spaced hex, C array, Base64, text; bytes-per-row 8/16/32/auto; grouping 1/2/4/8; a **minimap** strip coloured by byte class with the viewport marked; highlight of equal bytes under the cursor; the existing structure overlay stays. Everything reads through the existing windowed reader; nothing loads a whole file.

## 5. Shared files and who edits them

| File | Owner | Others may |
|---|---|---|
| `components/titlebar.rs`, `views/aux_window.rs`, `platform/*`, `elevation.rs`, `main.rs`, `state/sources.rs`, `crates/helper` | W | E adds one mount line for the path field in `titlebar.rs` |
| `components/{menu,toolbar,sidebar,breadcrumb,file_row,icon_tile}.rs`, `state/{menus,listing,navigation,selection,transfers,sizes,settings}.rs`, `views/{explorer,settings}.rs`, `ops/*`, `keymap.rs`, `theme/*`, `assets`, `crates/lib/src/sizes` | E | W and Q append settings entries, actions, key bindings and glyphs at the end of the relevant block; never reorder |
| `preview/*`, `views/{preview,bytes,properties}.rs`, `state/{bytes,quick_look,thumbnails,properties,facts,search}.rs`, `components/{details,search_field}.rs`, `crates/lib/src/{search,preview,extract}` | Q | none |
| `Cargo.toml` | all | append, with the comment |

`app.rs` (the workspace) is shared: add fields and handlers at the end of their blocks. A lane that needs a change in another lane's file writes it in its progress file under "Asks" and the owner picks it up at its next session start.

## 6. Platform pieces (lane W)

### 6.4 The helper service (decision X5)
Read `provider-protocol.md` (the elevated helper part) and the R9 notes; build `crates/helper` (`disk-atlas-helper`) from them. Additions for the service form: `--install` / `--uninstall` (run elevated once; registers a demand-start service with an SDDL that lets the installing user start it), `--service` (the service entry). The app: when a disk needs permission, try the service pipe first; if not installed, show the notice with two buttons, **Allow once** (the per-launch elevated helper, one prompt per app run, shared by every window) and **Always allow** (installs the service). Settings › Disks shows the state and a **Remove permission** button. No window ever relaunches the app elevated again; `elevation::restart_elevated` is retired once the helper works.

**The risk Julian asked about.** A permanent privileged reader means any bug in the pipe's client check is a local information leak: raw disk reads bypass file permissions. The guards in X5 bound that; they are all required, and the lane W lead reviews each against the code before merge. This is why "Allow once" stays as a choice.

### 6.6 `platform/shell.rs` (decision X6)
Safe functions; on non-Windows each returns the empty or `None` value unless noted. Lane W commits these signatures as stubs in its first session and fast-forwards `dev`, so E and Q compile against them from the start.

```rust
pub struct ShellPlace { pub name: String, pub path: PathBuf, pub icon: Option<Arc<RenderImage>> }
pub fn quick_access() -> Vec<ShellPlace>;                       // Explorer's pinned folders
pub fn known_folder(id: &str) -> Option<PathBuf>;               // "shell:Downloads", a KNOWNFOLDERID
pub fn icon(resource: &str, edge: u32) -> Option<image::RgbaImage>; // "C:\x.dll,-12" or a file path
pub fn thumbnail(path: &Path, edge: u32) -> Option<image::RgbaImage>;
pub fn share(window: &Window, paths: &[PathBuf]) -> bool;       // the system share sheet
pub fn open_with(window: &Window, path: &Path) -> bool;         // the system "Open with" chooser
pub fn set_wallpaper(path: &Path) -> std::io::Result<()>;
pub fn drag_out(window: &Window, paths: &[PathBuf]) -> DragOutcome; // OLE drag to other apps
```
All block; callers run them on the background executor except `share`, `open_with` and `drag_out`, which need the UI thread and return quickly. COM is initialised per thread inside the module.

## 7. The file picker (decision X4)

`disk-atlas --pick <mode> [options]`, mode `open | open-multiple | save | folder`. Options: `--title`, `--start <dir>`, `--name <suggested>`, `--filter "Label|*.a;*.b"` (repeatable), `--parent <window id>` (HWND or X11 id, for modality and placement), `--allow-disks` (let the user pick files inside disks and images; they are extracted to a temp folder and those paths returned). Output on stdout, one JSON object: `{"paths":["…"],"filter":0}`; exit 0 picked, 1 cancelled, 2 bad arguments. Nothing else is printed to stdout in this mode.

The window is the normal workspace in `Mode::Picker`: the list, sidebar, path field, search and Quick Look work; the command bar hides; a bottom bar holds the file-name field (save), the filter choice, and **Cancel** / **Open** or **Save**; Enter accepts, Esc cancels; save asks before replacing. Linux: `disk-atlas --portal` implements `org.freedesktop.impl.portal.FileChooser` with `zbus`, plus the `.portal` file and Settings switch "Use Disk Atlas for file dialogs" (off). A short `docs/file-picker.md` documents the protocol for Lumen's extension.

## 8. Items to their homes

| Item (Julian's list, in order) | Section | Lane |
|---|---|---|
| 1 main bar drag · 4 Quick Look drag · 32 Properties drag | 2.3 | W |
| 2 second 4TB drive | 2.5 | W |
| 3 drag and drop | 3.7 | E |
| 5 window controls, full screen, keep on top · 27 settings button | 2.4 | W |
| 6 open disk image buttons · 16 quick options | 3.3 | E |
| 7 pinned folders · 8 other apps' folders | 3.6 | E |
| 9 icons · 10 right-click menu · 15 remove "open in Explorer" | 3.1, 3.2 | E |
| 11 labels | 3.10 | E |
| 12 hotkeys | 3.8 | E |
| 13 byte viewer | 4.6 | Q |
| 14 rendered Markdown and HTML, 3D formats | 4.1, 4.2 | Q |
| 15 thumbnails | 4.4 | Q |
| 16 details and EXIF | 4.3 | Q |
| 17 search tags | 4.5 | Q |
| 18 log errors · 31 drag crash | 2.2 | W |
| 17 editable path | 3.4 | E |
| 19 delete without alert · 20 Recycle Bin row | 3.5 | E |
| 21 Dark and Light · 22 focus outline · 23 animation · 26 defaults | 3.9, §9 | E |
| 24 log console | 2.1 | W |
| 28 Win+E and default shortcut | 2.7 | W |
| 29 file picker | §7 | W |
| 30 saved folder sizes | 3.11 | E |
| 33 permanent permission | 6.4 | W |

## 9. Motion table

All durations and curves are `theme::motion` tokens (add a token when one is missing; never a literal). Reduced motion: every row becomes a fade at the shortest token.

| What | Motion |
|---|---|
| Menu, submenu, popover, completion list | fade and scale from 0.98 at the pointer corner, fast token; close is the reverse, shorter |
| Tooltip | fade after the standard delay |
| Hover and pressed fills (rows, buttons, caption buttons) | colour cross-fade, fastest token |
| Switch thumb, choice pill, segmented control | slide with the spring token |
| Settings section change; Rendered / Source; crumbs / path field | cross-fade with an 8 px slide |
| Sidebar rows added, removed, reordered; chips added, removed | height or width from 0 with a fade |
| Drop target | fill fades in; a refused drop shakes 4 px once |
| Toast ("Moved to Recycle Bin · Undo") | slides up 12 px with a fade, leaves the same way after 5 s |
| Thumbnails, previews, sizes arriving | fade in; a number changes with a cross-fade |
| Window controls: pin and full-screen state | icon cross-fade |
| Command bar context actions | cross-fade; overflow moves without animation |
| Log console new lines | none (speed) |

## Changes during build

(Each lane appends here: one line per change that alters how later work is done.)
- W1 (§2.2 cause): GPUI 0.2.2 on Windows removes a window from the app before `DestroyWindow`. A close by the system (Alt+F4, caption ✕) destroys the HWND first, so GPUI's `Drop` then calls `RevokeDragDrop`/`DestroyWindow` on a dead handle (`0x80040102`, `0x80070578`); every close also delivers the deactivation (a task GPUI queues, `window.rs:1110`) after removal (`window not found`). Fix in app code: `aux_window::close_from_system` refuses the system close and every close goes through `close_window`, which hides the window (`platform::hide`), yields once so GPUI's queued activation task runs, then removes it. Any new window must install `close_from_system` (or `aux_window`'s frame) as its `on_window_should_close`. Hypotheses 2 to 4 not needed; the drag crash (item 31) did not reproduce in Julian's hand check after the fix.
- W1: logs go to `<cache>/logs/disk-atlas.log` with file and line; `logging::ring()` and `logging::log_dir()` are the log console's data source.
- W2 (§2.3 cause): GPUI 0.2.2 on Windows sends the caption's `WM_NCLBUTTONDOWN` to the app first and swallows it when any listener prevents default; every hovered `track_focus` ancestor's focus listener prevents default (`div.rs:2035`), so the system never started the move. Fix: the Drag layer is `occlude`d, which keeps ancestors out of the hover set. All bars use `aux_window::caption_drag(bar, window)`; a new bar must use it, and interactive children on it must `occlude`.
- W2 (§2.1 console): `views::log_console::open(cx)` opens it (Ctrl+Shift+L, Settings › Advanced). The title bar has no overflow menu yet, so that entry point is left to whoever adds one (lane E's command bar, E3). Level colours are ink weights (no error/warning tokens exist); long lines clip, no wrap or horizontal scroll.
- Q2 (2026-11-17): on Windows the HTML webview is NOT a child of GPUI's window (GPUI presents through DirectComposition, which hides child HWNDs). It is an owned top-level popup (`DiskAtlasHtmlPreview`, WS_POPUP, no activation, tool window) carrying the wry webview, laid over the preview body and followed by a timer on the worker thread. Any later host of `components::html_pane::html_view` gets this; a host that shows GPUI popovers over the body must call `HtmlPane::hide`.
- W3 (§2.5): the two disks were never merged (keyed by device path already); twins of one model looked identical. `Sources::disk_label` / `disk_twin_note` tell them apart. In the sidebar the note goes in the detail column ("C: · 3.7 TB") because the name column clips; headers and the storage bar use "Model · C:".
- W3 (§6.6): `quick_access`, `known_folder`, `icon`, `thumbnail` are real on Windows (`windows` 0.61, same as GPUI). COM is STA per calling thread. Quick access keeps only items with `System.Home.IsPinned` true when the build exposes it. Thumbnails are thumbnail-only (no icon fallback; call `icon` for that). Live check: `cargo test -p disk-atlas shell_live_report -- --ignored --nocapture`.
- Q6 (§4.5 engine): the name index has no creation time; `Created` and the picture tags go through `search::meta` (`MetaCache`, `refine`, read on first use). `Query.extensions` is the new scan-time filter. Q7 wires them (see lane-q.md).
- E2: defaults table now `copy_system_items` on, `keep_forks_on_copy` on, `confirm_recycle` off, `watch_changes` on, `details_pane` on, `folder_sizes` `open_folders`. Theme values are `system`/`light`/`dark`; `day`/`night` are read as those. `context::ShowInFileManager` and `file_manager_name` are gone; `MenuState.file_manager` became `can_paste_files`; `RowFacts` gained `picture`. New actions `context::{Share, OpenWith, SetWallpaper}` call the `platform::shell` stubs (notice shown until W7).
- E5: `pinned` holds absolute host paths one per line; `pinned_imported = yes` records the first-run import. `Sources::open_host_folder(path)` exists (adds a host source); `state/goto.rs::go_to_host` opens any host folder through it.
- E7 (§3.11): saved sizes are `<cache>/sizes/<16 hex of root hash>.dsz`, keyed by root and volume serial (`platform::volume::serial`), loaded in `Sizes::create_host`, written at most every 5 minutes and on quit (`state/saved_sizes.rs`). Not done: the cross-fade of a changed number (rows are stateless; needs a per-row previous value), left to E9.
- W8 (§7): `crates/app/src/picker.rs` holds the args, the session (`picker::active()`) and the exits (`finish` 0 / `cancel` 1 / `bad_arguments` 2; nothing else on stdout). Picker mode dims files that do not match the filter instead of hiding them (hiding would break the hidden-count and reveal button in `Rule::hides`); accept refuses them. Esc cancels through the list's `LeaveSearch` fall-through and the name field, not a root binding (that would steal Esc from the path field). Folder mode's button reads "Select folder". `--allow-disks` copies picked files to `temp/disk-atlas-pick-<pid>/` with `copy_out`; the caller deletes them. Delete, rename and paste still work in the picker, as in the system dialog. Protocol: `docs/file-picker.md`.
- 2026-11-18 (W9): the Linux portal runs each request as a child `disk-atlas --pick` and maps its JSON; MIME filters are dropped (globs only) and `current_filter` is ignored until the picker takes a starting filter. The switch writes the user-level `<desktop>-portals.conf` as a copy of the one in effect, because xdg-desktop-portal reads only the first file it finds.
