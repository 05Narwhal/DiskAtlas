# Y4 U: Julian's fixes, Storage, Columns, the picker crate, the website

Written by the Opus lead on 2026-12-02 (answers in §0). Plan: `../y4-lanes.md`. Lane U, units U1–U9; §15 is unit Z's release text. **Read §0 and only your unit's sections.** Images: `y4-images/<n>.png`, numbered in the order Julian pasted them (the table below names each).

**Intent.** Everything Julian found after Y3 works and looks right: one card is one disk, tabs move between windows as smoothly as in a browser, the selected tab looks like it belongs, hover never sticks, wide lists scroll sideways, the taskbar closes windows, preview text can be copied. Plus a macOS-style Columns view, a Storage page in Settings like macOS's, a small crate other apps (Lumen first) use to open Disk Atlas as their file picker, and a website that does not clip.

**Non-goals.** A theme store or new themes; changing the disk bar beyond removing what §12.6 says; replacing the system file dialog (Julian chose the client crate only); changing Lumen itself.

**Anti-goals.** Any `*R*` (regression) fixed without its cause written under "Changes during build" first. Any UI change accepted without a screenshot of the running app, dark and light (memory: UI verified by screenshot; design quality: animate everything, no vibe-coded look). Disk work on the UI thread (rule 4). Driving the UI while Julian uses the mouse (wait for idle, PrintWindow, pid-targeted, never by title).

## §0 Julian's list and answers (2026-12-02)

*R* = bug or regression: cause first.

| # | Item (his words, shortened) | Image | Unit |
|---|---|---|---|
| 1 | "finish the selector dialog for Lumen and other apps to use (add for all os's if possible efficiently)" | | U8 |
| 5 | "fix clipping on the website" | 1 | U9 |
| 7 | *R* "Fix the way those volumes get merged … My camera's sd card has 2 different storages. Fix it so that the disks show properly" (like "the double apple iphone bug") | 2 | U1 |
| 8 | "when dragging a tab out to make it a window make the transition between window and not window seamless" | 3 | U2 |
| 9 | "when dragging a tab from a window into the top bar of another window, make the window view turn into a tab in the top bar that you can move around and arrange like a normal tab … currently it stays as that window view … and than magically gets put into the bar without any visual indication" | | U2 |
| 10 | *R* "instead of properly collapsing the disk size it just doesn't show now" | 4 | U1 |
| 11 | "no horizontal scrollbar for when the types overflow and shift scroll is needed, add a scrollbar when it overflows" | 5 | U3 |
| 12 | "make a better visual indication of a tab being selected … it doesn't fit the design" | 6 | U3 |
| 13 | "add the columns view like mac os has as a view option" | | U5 |
| 14 | "in preview of text data like code or textfiles … make the text selectable so you can copy it" | | U4 |
| 15 | *R* "hover effects on the sidebar of settings stay if you hover quickly just like they used to on the 4 title bar buttons (use that fix as help)" | 7 | U3 |
| 16 | "change the appearance icon in settings be a color pallet instead of a picture" | | U3 |
| 17 | *R* "when trying to close a window of disk atlas from the hover view of the app in the taskbar it does not want to close" | 8 | U4 |
| 18 | Storage in Settings like macOS's (below) | 9 | U6, U7 |

Item 18 in his words: "I want a progress bar like this one also in the settings menu where you have the cleanup. Like the storage tab in apple. Where you have a bar, then it shows cleanup suggestions as squares underneath and then it lists how much space every part of the app and disk (in apple's case app) is using. Do that instead. And look for system files for cleanup like temp files and disk atlas's files that can be cleared like cache if it gets to big. Do not show it in the disks bar. Scan all disks and the apps data in the settings menu, not per disk."

Answers:

1. **The bar**: "By default it is one combined bar, but you can expand it to see each disk individually" (he wrote it twice: **one combined bar by default, expandable to a bar per disk**).
2. **Cleanup squares**: all four: **Temp files**, **Disk Atlas data**, **Recycle Bins**, **Large and old files** (review only, never deleted automatically). Each shows its size and asks for one confirmation before it deletes.
3. **The SD card**: "My camera's SD card from a SD slot that is in a dongle connected to a USB-C port on my motherboard. On Windows File Explorer it shows only one disk." One card in a reader; the app shows it twice (a "Generic STORAGE DEVICE" with the exFAT volume NIKON D7100, and a separate "NIKON D7100" device whose M: shows as MTP).
4. **The picker**: "atlas-picker client crate" (Windows, macOS, Linux). Not chosen: a macOS picker unit of its own, picker UI polish, replacing the system dialog.

Lead decisions (Opus, 2026-12-02; in the draft review):

- **The disk bar** (item 18 "do not show it in the disks bar"; **Julian confirmed in the draft review, 2026-12-02: "Yes, plain used/free"**): the cleanup tips ("Looking for things you can clean up…") and the per-category legend leave the disk bar; it keeps its plain used / free bar and the numbers.
- **"All disks"** in Storage: every mounted host volume plus every disk and image open in Disk Atlas at the time; removable ones are marked.
- **Selected tab** (item 12): U3 builds two variants (§5) and asks Julian to pick from screenshots before finishing (**Julian, draft review: "Build both, I pick"**).

## §1 One card, one disk (U1, item 7, *R*)

Cause first. Expected cause, to confirm: Windows exposes a removable mass-storage volume also as a WPD (portable) device (the WPD "MSC" driver), and `platform/wpd.rs` lists it as a camera with an MTP storage, so `state/portable.rs` / `state/sources.rs` show it beside the real volume. The iPhone was the same pattern (`x3-progress/lane-s.md` item 5, `x6-fixes-after-x5.md` item 6): read how it was matched there. Measure the WPD properties of Julian's card while it is plugged in (read-only: protocol, PnP device id, the functional object's volume path) with a small read-only probe, and match on them, not on the name. Fix: a WPD device backed by a mounted volume is dropped (the volume row wins); a real camera or phone (MTP/PTP protocol) stays. Expected sidebar: "Generic STORAGE DEVICE" (the reader, 119.1 GB) with one volume "NIKON D7100" (exFAT), as Explorer shows one disk. If Julian's card is not plugged in when U1 runs, ask him (`-Kind run`, by hand: "plug in the camera's SD card reader") and go on meanwhile with §2.

## §2 The disk size that disappears (U1, item 10, *R*; image 4)

At narrow sidebar widths the disk row's size column shows "…" instead of the size (image 4: "Lexar SSD NM790 4TB · C:" then "…"). Cause first (the Y2 items 3 and 4 ellipsis change is the likely source). Expected: the name truncates first with an ellipsis; the size stays whole; only when even "C: 2.8 TB" no longer fits does the size fade out (animated), and it comes back when the sidebar widens. Same rule in This computer, Disks and Devices rows.

## §3 Tear-off that becomes a window seamlessly (U2, item 8; image 3)

Today the dragged tab chip slides outside the window, then a window appears on release. Expected (as browsers and Windows 11 Explorer do): when the tab leaves the strip by the tear-off distance, a real window appears **under the cursor at once**, already showing the tab's content at the window's size of the source (or the default new-window size), and follows the cursor while the button is held; the chip morphs into the new window's tab; release leaves it where it is; dragging it back over any window's tab strip goes to §4. One continuous motion, no jump, no flash, no empty frame. Read `state/tab_drag.rs`, `components/tab_ghost.rs`, `drag_ghost.rs`, Y2's tear-off notes (`y2-formats-tabs-drag.md` items 6, 16) first. GPUI rule 6 for window creation and positioning while a drag is in progress; on Windows the window moves with `SetWindowPos` driven from the drag, the new window is created hidden and shown on its first painted frame.

## §4 A dragged tab joins another window's tab bar (U2, item 9)

When the dragged window (§3) or a dragged tab enters another window's tab strip: the floating window hides (fades and shrinks into the tab, ~QUICK), a **tab placeholder opens in that strip at the insertion point** (the other tabs slide apart, animated), and the tab follows the cursor along the strip like a normal reorder; release drops it there and the tab's state (path, history, selection, view) moves with it; dragging out of the strip again brings the floating window back under the cursor. The source window closes if it had only that tab. The target window shows the placeholder within one frame of entry (no "magically gets put in the bar").

## §5 The selected tab (U3, item 12; image 6)

Today: the active tab is a lighter filled rectangle with a close button, the inactive a darker one (image 6), which Julian says does not fit the design. Build two variants behind a temporary setting and ask Julian with dark and light screenshots of both (`-Kind decide`, the two as options, your recommendation first):
- **A, joined**: the active tab has the toolbar's surface colour and joins it (rounded top corners, the small inverse curves at its feet, no border), inactive tabs have no fill, a soft fill on hover, and a thin separator between two inactive tabs.
- **B, accent**: tabs as now but flatter; the active one gets the accent as a 2 px line along its top (or bottom, whichever reads better against the title bar) and full-contrast text; inactive text dims.
Both animate the change of selection (fill and line slide, `QUICK`). Remove the setting after his answer.

## §6 Settings sidebar hover that stays (U3, item 15, *R*; image 7)

Several rows stay highlighted after a quick pass (image 7: General, Quick Look, Disks and writing). The same bug on the title-bar buttons was fixed in X6 (`x6-fixes-after-x5.md` item 2; read its "Changes during build" and `components/hover_tween.rs`). Cause first, then the same fix; then audit every other hover-faded list (sidebar, menus, Settings rows, the command bar, the Storage page) for the pattern and fix each the same way.

## §7 The Appearance icon (U3, item 16)

Settings › Appearance uses a palette icon (the icon set's "palette": a painter's palette with paint dots), in the sidebar and the page header, at the same size and weight as the others.

## §8 The list's horizontal scrollbar (U3, item 11; image 5)

When the columns are wider than the list (image 5: Size cut off at the right), a horizontal scrollbar appears along the bottom of the list, styled and animated like the vertical one (overlay, fades in on hover or scroll, draggable thumb, click on the track pages), and hides when everything fits. Shift+wheel and touchpad sideways keep working. The header scrolls with the rows. Same in every view that can overflow sideways (Details, Columns §11, the Recycle Bin).

## §9 Closing from the taskbar thumbnail (U4, item 17, *R*; image 8)

The X on a window's taskbar thumbnail does nothing. Cause first: what Windows sends (`WM_SYSCOMMAND` `SC_CLOSE`, then `WM_CLOSE`) and where the app's window procedure or GPUI drops it (the custom title bar, the resident-process close handling). Expected: exactly what the title bar's Close does for that window (the last window follows the resident setting). Also check Alt+F4 and the taskbar's right-click "Close window" on one and on several windows.

## §10 Selectable text in the preview (U4, item 14)

In Quick Look and the preview pane for text, code, markdown source, logs, JSON and the like: select with the mouse (drag, double-click a word, triple-click a line, Shift+click to extend), Ctrl+A selects the whole text while the preview has focus, Ctrl+C and the right-click menu's Copy copy it, the selection colour is the theme's. Works on huge files (selection kept as line and column positions; copying a multi-megabyte selection streams from the source, it does not hold a second copy for display). GPUI has no selectable text element: build one on the existing text renderer (rule 6: read the pinned GPUI's text layout and input examples first) as a shared component, used by every text preview.

## §11 The Columns view (U5, item 13)

A fourth view mode, "Columns", beside the existing ones (toolbar view menu, the keymap's view shortcuts, per window as Y2 says):
- One column per folder level from the window's root crumb to the selection; selecting a folder opens its column to the right; selecting a file opens the preview column (the existing preview pane's content, fitted).
- Keys: Up/Down in a column, Right enters the selected folder (or the preview), Left goes back a column, typing selects by name, Enter / Space / F2 as in the list.
- Columns resize by their right edge (Shift: all of them), the window scrolls sideways to keep the active column whole (animated), with §8's scrollbar.
- Each column streams its listing like the list (virtualized, batched; a big folder opens as fast as in Details: measure against the list's budget, rule 5), with icons, the folder chevron, the size of a selected file in the preview column.
- Drag and drop, the context menu, rename, copy and paste work in it as in the list. Search results and the Recycle Bin have no Columns (the mode falls back to Details there and says so in the view menu).

## §12 Settings › Storage (U6, U7, item 18; image 9)

**12.1 Scope (U6)**: every mounted host volume and every disk or image open in Disk Atlas, plus Disk Atlas's own data (thumbnail cache, saved search indexes, logs, settings, crash reports). Removable volumes are marked; volumes that are not readable are listed with their used/free only.

**12.2 The scanner (U6)**: fast first (rule 11): take sizes from what exists (the search index's entries where a volume has one, the folder-size engine's cache, the NTFS MFT reader for NTFS host volumes where the app has it), scan the rest in parallel per volume on background executors, and stream partial results to the page so the bar fills while it scans. Each file goes into one category by its kind and location:

| Category | What |
|---|---|
| Apps | Program Files, `/Applications`, `~/Applications`, `/usr` and `/opt` apps, Flatpak and Snap |
| Documents | document, text, PDF, office and code files outside app and system folders |
| Pictures, Movies, Music | by kind, anywhere outside app and system folders |
| Archives, Disk images | by kind |
| System | the Windows folder, `pagefile.sys`, `hiberfil.sys`, `swapfile.sys`, `/System`, `/Library`, `/usr`, `/var` (not caches), recovery partitions' contents where readable |
| Temp and caches | the temp folders §12.4 lists |
| Recycle Bins | every bin the merged bin reads |
| Disk Atlas | the app's own data, split into its parts |
| Other | the rest |
| Free | free space |

Results are cached (per volume, with the time), shown at once next time, and refreshed in the background; "Rescan" redoes them. Permission-denied folders are counted as "Not readable" in Other, never an error dialog.

**12.3 Budgets (U6)**: the page appears instantly with cached data; a first full scan of Julian's C: and X: is measured and recorded (rule 5); nothing blocks the UI.

**12.4 The page (U7)**: as macOS's Storage, in the app's own style, dark and light, animated:
1. **The bar**: one combined bar for all disks (used by category, then free), with total "used of total" and a legend; a chevron expands it into **one bar per disk** (name, letter, used of total, the same categories), animated open and closed; collapsed by default; the state is kept.
2. **Recommendations**: a row of squares (cards) under the bar, each with an icon, a title, the size it frees and one action:
   - **Temp files**: `%TEMP%`, `C:\Windows\Temp` (through the elevation helper), Windows' and other apps' temp files older than one day and not in use; on Linux `/tmp` and `~/.cache` entries older than a day; on macOS `~/Library/Caches` and `/tmp` likewise. "Clean up…" lists what will go, one confirmation, deletes permanently (temp files skip the bin), reports what could not be removed.
   - **Disk Atlas data**: shown when it is above the threshold set in Settings (default 2 GB; the row is in this page): clear thumbnails, indexes of disks not seen for 30 days, logs older than 14 days.
   - **Recycle Bins**: the merged bin's size, "Empty…" (Y3's one confirmation).
   - **Large and old files**: "Review…" opens a list (largest files over 1 GB; Downloads older than 90 days; duplicate files by size then hash, hashed in the background) where Julian picks what to delete (to the bin); nothing is ever selected for him.
3. **The list**: every category with its size and share, largest first; each row opens a detail with the biggest folders and files of that category (Open in Disk Atlas, Reveal); the Disk Atlas row lists its parts, each with its own "Clear".

**12.5 Safety**: every delete goes through the app's normal delete path (host operations, never a volume the app has open raw), shows what it removes before it removes it, and works on all three systems.

**12.6 The disk bar (U7)**: remove the cleanup tips and the category legend from the disk bar (image 9) and from `components/storage_tips.rs`'s callers; the disk bar keeps used / free and its numbers (§0 lead decision). Delete code that only served the tips.

## §13 `atlas-picker` (U8, item 1)

A new publishable crate (`Libraries\Rust\atlas-picker`, GPL-3.0-or-later like the others, no GPUI) that another app calls to show Disk Atlas as its file dialog, on Windows, macOS and Linux:

```rust
let files = atlas_picker::Dialog::open_files()
    .title("Import photos").start_dir(dir).filter("Images", &["jpg", "png", "heic"]).multiple(true)
    .parent(window_handle)            // raw-window-handle, optional: the dialog stays above it
    .pick()?;                         // Ok(None) = cancelled
let file = atlas_picker::Dialog::save_file().default_name("export.zip").pick()?;
let dir  = atlas_picker::Dialog::folder().pick()?;
atlas_picker::is_available()          // Disk Atlas installed and picker enabled
```

- It finds Disk Atlas (Windows: the installer's registry entry, then `App Paths`, then `PATH`; macOS: LaunchServices for the bundle id, then `/Applications`; Linux: `PATH`, then the `.desktop` file's `Exec`), runs `disk-atlas --pick …` with the contract in `docs/file-picker.md` (the existing exit codes and stdout JSON), and returns typed results. A running Disk Atlas is reused through its single-instance channel as the app already does for `--pick`.
- **Fallback**: feature `native-fallback` (default on) shows the system dialog through `rfd` (MIT, maintained; rule 7, recorded) when Disk Atlas is missing, too old, or disabled by the user in Disk Atlas's Settings ("Let other apps use Disk Atlas as their file dialog", one new row). Without the feature, `Error::NotInstalled`.
- Blocking calls plus `pick_async()` (a thread and a oneshot, no runtime dependency) for Tauri commands.
- In the app: whatever `--pick` lacks for the crate's options (`--parent <handle>` for modality, `--title`, multiple filters) is added to `picker.rs` and `docs/file-picker.md`; macOS and Linux compile, Linux is driven through the portal path in WSLg if it runs, else hand-check.
- README with a Tauri example (Lumen's case); Lumen itself is not changed.
- Done when: the crate's tests (a fake `disk-atlas` binary that prints the contract's outputs, every exit code, a missing install with and without the fallback), a driven run on Windows from a tiny example program (screenshot of the picker over it, dark and light), `cargo package` clean.

## §14 The website clipping (U9, item 5; image 1)

`Websites\Vite\disk-atlas-website` (its own repo, `main`, no trailer): in image 1, the flying format chips in the archives part clip and overlap (the "Archives" label over the "Ar" chip, chips cut at the section edge). Cause first (an `overflow: hidden` container, a transform outside its box, or the label's z-order). Fix at every breakpoint the site has, both themes, reduced motion included; `yarn lint` and `yarn build`; a **preview** deploy, link to Julian with `-Kind review`. Production is Z's, with the release.

## §15 The release text (unit Z)

README, CHANGELOG (26.1.0-beta), `docs/`, each crate's README feature table (read / write / experimental per format), and the website's formats section and privacy text: every format of `y4-writers.md` §1 and `y4-crypto-images.md` read and write, behind Experimental, "proven by our checker and the format's own tools; still experimental, back up first". The Mac-made encrypted formats say "not yet checked on a Mac".

## Changes during build

(Lane U: one line per decision or cause, with the unit, the date and how it was found.)

- **U1, 2026-12-02, cause of §1** (measured on Julian's card with `probe_device_properties` in `platform/wpd.rs`, read-only): the second "NIKON D7100" row is not a camera. Windows exposes the mounted exFAT volume once more through WPD's mass-storage shim: PnP id `\\?\swd#wpdbusenum#_??_usbstor#disk&ven_generic&prod_storage_device&rev_1404#8&1c82f92a&0#{53f56307-…}#{6ac27878-…}` (it wraps the reader's own `USBSTOR` disk), `WPD_DEVICE_PROTOCOL` `MSC:`, no transport property, device type neither phone nor camera, one storage whose object id and name are the volume (`M:\`, `M:`). Nothing filtered it. Fix: `list_devices` leaves out every id under `swd#wpdbusenum#` (the enumerator that only creates these shims), decided from the id alone, so a shim is never opened and the 5 s poll costs nothing for it. MTP and PTP devices have `usb#vid_…` ids and stay.
- **U1, 2026-12-02, cause of §2** (image 4 reproduced with an elevated run of the lane build and a temporary trace in `middle_text.rs`): Y2 B1 made the row's right-hand text a shrinking, ellipsized line (`detail_text`: `flex_shrink`, `min_w_0`, `end_line`), and the flex row takes the width it is short of out of that text although the name still has plenty: the size boxes were laid out 9 px wide for "3.7 TB" and 26 px for "119.1 GB", painted as "…" and "11…". (Every painted line matched its box, so it was not a stale shaping painted into a wider box. `end_line` does report whatever it has already cut as its size, "…" for a min-content pass, where the new `whole_line` always reports its natural width; how much of the narrow box that explains was not isolated.) Fix: facts (sizes, formats, "Unlock…", "Writing on") are a new `middle_text::whole_line`: whole while the row holds them, faded out (`QUICK`) when even a name cut to 20 px leaves no room, and back when the sidebar widens; the name gets the ellipsis.
- **U1, 2026-12-02, decisions on §2**: a disk heading of a twin model says the drive letter in its fact ("Lexar SSD NM… · C: · 3.7 TB" read as name, then "C: · 3.7 TB"), as the single-row disks already did, because an end ellipsis on the name cut the letter first and made two headings read alike. The This computer rows' right-hand text is the disk's model, not a size: it keeps sharing the row with the name (96 px for the name, Y2 B1), and paints nothing where only "…" would be left.
- **U1, 2026-12-03, lead decision**: at the narrowest sidebar (180 px) a removable disk's heading reads "G…" without its size (`after-narrow2-clicked.png`), because its Eject button keeps its width while invisible and there is no room for both. Kept: giving the button's room to the size would move the row's text whenever the pointer crosses it.
- **U2, 2026-12-03, mechanism of §3 and §4 (lead decision, differs from "created hidden, shown on its first painted frame")**: the Y2 ghost window (`tab_ghost`) is gone. A tab pulled `PULL_DISTANCE` (14 px) from its strip makes the real window at once: `open_floating_tab_window` (no focus, no show, not yet a main window), **cloaked** (`DWMWA_CLOAK`) until it has drawn two frames (500 ms cap), then moved to the pointer with `SetWindowPos`. A cloaked window keeps its swap chain and paints, which a hidden one does not, so there is no empty frame at the hand-over. The chip-to-window morph is a click-through, no-activate **stage** window (`platform/tab_window.rs`, "STATIC" class, no redirection bitmap) showing a DWM **thumbnail** of the floating window, grown from the tab's rectangle to the window's (and the reverse when docking), `SWAP` 32 ms before the real window is uncloaked. The window that began the drag keeps the mouse capture and runs the whole drag (`app/tab_carry.rs`); a button watch (`GetAsyncKeyState`, 3 × 100 ms) ends it when a release is lost. A window with only one tab has no home to leave: the window itself is lifted (unmaximized if need be) and follows the pointer; it closes when it docks. Another window's strip opens a placeholder (`TabStrip::visit`) while the pointer is on its strip (`docks`, hysteresis of the tear distance); the tab changes hands only on release (path, history, selection and view travel as a `TabSnapshot`); Esc leaves every window as it was. macOS and Linux: `tab_window::supported()` is false, a tab becomes a window or joins another on release, as in Y2. New `windows-sys` features: `Win32_Graphics_Dwm`, `Win32_UI_HiDpi`.
- **U2, 2026-12-03, measured** (non-elevated build on the lane profile, dark and light, real mouse via `mouse_event` after 6 s idle, `X:\disk-atlas-testing\y4-u\u2\multi.ps1`; the composed screen recorded with ffmpeg `ddagrab` at 60 fps and looked at in contact sheets of 9-12 fps): tear-off, a whole window onto another strip, a tab of a two-tab window carried onto another window's strip (in, along, out, back, release) and Esc behave as above; no empty or white frame in the sheets. Floating window drawn 408-467 ms after the pull (debug build); `SetWindowPos` per pointer move mean 1.4-2.3 ms, worst 8.6 ms.
- **U3, 2026-12-03, cause of §6**: `hover_tween` wrapped the whole Settings row in `with_animation`, whose key changes at each hover change, so the row's element state was reset and `on_hover(false)` never came (the X6 fault). Fix: `hover_fill` puts the fade on its own layer behind the content. Reproduced on a build with the fix reverted (real mouse, one jump per row: three rows stay lit, as in image 7) and gone with it (only the row under the pointer). Audit of every `with_animation` in a file with `on_hover`: the others animate a child layer (title bar buttons, the tab strip's `tab-hover-fade`, the Properties stars) or are not keyed by hover; the sidebar, menus, command bar and storage bar have no hover-keyed animation.
- **U3, 2026-12-03, §7**: the code has no page-header icon, so only the sidebar's row changed.
- **U3, 2026-12-03, §5 variant A (lead decision, found by screenshot)**: with the plate painted in `chrome` the "joined" tab did not join anything: the back/forward row is the bare window background, so under glass the plate was a box of another shade and without glass it was invisible. In A the plate, its feet and the back/forward row are now painted with `sheet` (`tab_strip::toolbar_surface`), so tab, that row and the content panel read as one surface, with and without Transparency.
- **U3, 2026-12-03, §8**: the Recycle Bin's columns are fractions of the row (`relative`), so it cannot overflow sideways and has no bar; the Columns view gets one when U5 builds it.
- **U3, 2026-12-03, Julian's answer on §5 (e1203154743627)**: "Do accent line style but without the blue line at top at all. Just remove it". So: B's flatter tabs, no accent line. The active tab is the plate that reaches the row's bottom, with the small corner radius, full-contrast text and its close button; inactive tabs keep their darker fill and dimmed text. A (joined), the line, `TabStyle`, `toolbar_surface` and `DISK_ATLAS_TAB_STYLE` are gone. The §5 notes above about A describe the variant that was not kept.
- **U4, 2026-12-03, cause of §9 (Julian's answer to e1203172146209: it was running as administrator)**: Julian runs Disk Atlas elevated and his dock is Seelen UI (MSIX, unelevated). Windows' message isolation (UIPI) drops `WM_CLOSE` / `WM_SYSCOMMAND` sent from a lower integrity level to a higher one, so the thumbnail's X never reaches the window. Measured on the unelevated build with the real mouse on Seelen's thumbnail (`X:\disk-atlas-testing\y4-u\u4\thumb.ps1`): one and two windows, first and second thumbnail, the lane build and the 12-02 dev build all close, and posted `SC_CLOSE` / `WM_CLOSE` close too, so the app's own close path (`close_from_system`) is sound and only the elevated case differs. Fix: `platform/close_filter.rs`, `ChangeWindowMessageFilterEx(MSGFLT_ALLOW)` for those two messages on every window we open (main, floating, auxiliary), only when the token is elevated. The elevated before/after run is queued with the admin runner (`thumb-elev.ps1 -Which prefix|fixed`). The process staying alive after the last window is the resident setting (default on), not a fault.
- **U4, 2026-12-03, §9 verified** (elevated runner, real mouse on Seelen UI's thumbnail X, two windows, `thumb-elev.ps1`): the build without the filter leaves both windows open (`e1-after.png`, "windows after=2"); the build with it closes the clicked one ("windows after=1", `e2-after.png`). Julian's answer (elevated) and the measurement agree.
- **U4, 2026-12-03, §10 decisions**: one component, `components/selectable_text.rs`, for the Quick Look text tab (which also serves Markdown and HTML *Source* and the HTML fallback) and the Details pane's text peek. The selection is (row, byte column in the source row); a tab is four columns on screen, so a point inside one snaps to its nearer side, and the copy is one slice of the file's own text (rows are contiguous: a long line cut into rows has no newline between pieces), so tabs and line ends survive. Hit-testing uses the `TextLayout` of each row painted last frame (recorded by a canvas inside the row, so a row that was only measured is never asked). Ctrl+A / Ctrl+C are `quick_look::SelectAllText` / `CopyText` in the `QuickLook` context only (the Explorer's Ctrl+C stays "copy files"); the pane has no key, only the right-click menu (Copy, Select all), whose actions go to the pane's own focus handle because the copy button is not always there. Text is capped at 256 KiB (`MAX_TEXT_BYTES`), so Ctrl+A on a larger file selects what is loaded. Not selectable: a rendered Markdown page, tables, the Bytes grid. A drag held still past the list's edge does not keep scrolling (it scrolls per pointer move).
- **U4, 2026-12-04, §10 menu focus**: the Details pane's right-click menu hands keyboard focus to the pane (its actions need a home), so after Esc the arrow keys stopped moving the list. `Details::open_text_menu` now remembers the focused element and gives it back when the menu closes, unless the close was a click elsewhere (blur or focus lost). Driven (`u4-shot.ps1`, `r7-*`): right-click, Esc, Down moves the selection a.txt -> sample.rs.
- **U4, 2026-12-04, Julian's answer on §10's huge files (e1204095314c63)**: "Keep the 256 KiB preview prefix". Selection and copy cover what the preview loads.
- **U5, 2026-12-04, approach for §11 (lead decision, reviewed by the advisor before any code)**: (1) The trail is derived from the window's navigation, not kept apart: column k lists `location.ancestor(k)` and highlights crumb k+1; the active column is the last crumb. Left = `go_up` with focus on the folder left, Right = `open_child`, a click in column k = navigate to `ancestor(k)` with `navigate_focus` on the clicked name, so the breadcrumb, the sidebar, Back/Forward and go-to-path work with no guard. (2) The Explorer's own `Listing` is the active column, so selection, the context menu, rename, paste, drag and drop, the status bar and the Details pane keep working; the ancestor columns and one child column (one entity, its navigation pointed at each new folder) have private `Listing`s on private `Navigation`s, wired with `follow_layout`, with no sizes, host or device tables. (3) When the active column moves, the column keeps drawing from its private listing until the main listing's first page for the new generation arrives (no blank or scroll jump); the Explorer's slide, selection glide and `scroll_memory` are off in this mode. (4) A press, right-click, F2 or drop in a non-active column first makes it active through `pending_select`; decide per action and record it here. (5) Every `icons(cx)`-style branch in `explorer.rs` (`item_height`, `step_across`, `reveal_cursor`, `page_rows`, `row_anchor`, `target_at`, `in_name_column`, `content_point`, marquee, `edge_scroll`) treats Columns as List and reads Details geometry; the active column needs its own scroll handle and these must be checked. (6) Search results and the Recycle Bin draw Details. (7) Built so far: `FileRow::compact`, `Widths::name_only`, the mode, its saved name and the action (`ShowColumns`); menu entry and `secondary-shift-4` (checked free) come with the strip. Order for the rest: trail and keys, preview column, resize and the sideways bar (`h_scrollbar`; the strip is a scrolling div, read its API first) with an animated scroll from `theme::motion`, non-active column actions, then timing (`first_page` against Details on one big folder) and dark and light screenshots under `ui.lock`.
- **U5, 2026-12-05, §11 as built (decisions per the approach above)**: (4) a left press, right-click (menu opens once the folder is read: `pending_menu`) or double-click on a row of a non-active column makes that column active with the row selected (`navigate_focus`); F2 and keys act on the active column only; a drag starts from the active column's rows only (private rows have no drag source), but a host folder row of any column takes drops (dnd::accept_drops, as the breadcrumb does: held over it opens, outline while over; driven with a real drag, f.txt moved from the active column into a folder of the first column). Left = back a column with the folder just left selected, its contents staying shown; Right = into the selected folder with its first item selected once read (`pending_first`), or the preview column for a file. The preview column is the Details pane (`PREVIEW_WIDTH`), so the toolbar's Preview toggle is the same pane. The strip's sideways bar is `components/h_scrollbar` on the strip's `ScrollHandle`. Search results and the Recycle Bin draw Details and the View menu's Columns entry is disabled there with "Search results and the Recycle Bin show Details". A compact row keeps room after the name for the folder chevron (`file_row.rs`). **Timing (debug build, 20,000-entry folder, the listed folder line, one line per run, four runs each; rule 5):** opened as the window's folder: first page Details 7.2 / 5.2 ms, Columns 4.1 / 4.6 ms; done Details 239 / 239 ms, Columns 228 / 238 ms. Opened as the private child column (start one level up, click the folder; the Columns run logs the child's line and the main listing's): first page 2.5 to 16 ms, done 183 to 222 ms, against the list's 3.4 to 13 ms and 206 to 222 ms. Columns is not later than Details; the done times overlap within the run-to-run noise. Seen with the driver: a `z:` resize followed by a click shows "Cannot drop an item onto itself." in Details too (a driver artifact, not Columns). A posted mouse move wakes the bar for one frame only (also in Details); the real mouse path wakes it and holds it.
- **U5, 2026-12-05, accepted by Julian (e12051604272f7: "Accept: drag starts from the active column")**: in Columns a drag starts only from the active column's rows; a drop onto any column's folder row works. §11's "drag and drop as in the list" is met with that limit.
- **U5, 2026-12-05, drag from any column (Julian, after the supervisor's hold: "Fix now")**: supersedes the limit above. A private column's row is a drag source of its own row (`DragPaths`, name cell), and its click (`on_click`, a press that does not become a drag) now makes the column active instead of the press itself, so a press-and-drag carries the row without first navigating. Driven with a real drag: f.txt pulled from the child column (a non-active one) into the open folder; clicks through three levels, right-click and a slow second click (rename) behave as before.
