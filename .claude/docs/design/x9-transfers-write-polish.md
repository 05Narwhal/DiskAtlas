# X9: transfers, HFS and HFS+ writing, list polish

Julian's findings on 2026-11-26 after copying files from his HFS+ disk to C: with the X8 build plus X9 D1 (drag-out of disk rows, `x8-fixes-after-x7.md` last line). Written by the Opus lead on 2026-11-26. Plan, lanes, sessions and start prompts: `../x9-lanes.md`. Read §0, §1 and only the sections your unit names.

**Intent.** Moving files out of (and, from now on, into) a Mac disk should feel like Finder: one calm progress window, a window that never hangs, copy and paste everywhere, and a list that selects, renames and drags the way people expect.

**Non-goals.** APFS writing (later). Writing to any format other than HFS and HFS+/HFSX. Publishing the atlas crates (Julian does it). macOS and Linux behaviour beyond compiling, except the macOS key names in item 5. Patching GPUI (stop and ask).

**Anti-goals.** A write to a disk or image without an explicit user action and a confirmation (rule 1). A UI thread that waits on a copy, a stage or a disk (rule 4). A write test on Julian's real HFS+ disk before he says so for that run.

## §0 Julian's list (item numbers used everywhere)

*R* = bug: find the cause first and write one line under "Changes during build" before the fix (X6 rules).

1. A window of our own for file transfers, with progress.
2. Finish the file picker ("selector dialog") that Lumen and other apps call.
3. *R* Clicking outside the name field while renaming does not end the rename.
4. *R* Spaces cannot be typed into a folder name.
5. No word jumps in the name field (Ctrl+Left/Right; Alt+Left/Right on macOS).
6. *R* HEIC images: no Quick Look and no thumbnails.
7. *R* The old column-width bug is back on a volume's file page (seen on the HFS+ disk): columns start very narrow and do not use the width available.
8. *R* A click in the empty space right of the breadcrumb opens the path editor. It should not (screenshot: `… > MINECRAFT > transfer to win 10 edition > minecraftWorlds`, the click was to the right of the last crumb).
9. *R* Copying many files hangs the app ("not responding"). It should show the new progress window and stay smooth.
10. A drop goes into a folder only when the pointer is over that folder's **name column**. Further right on the row, it goes into the folder that is open.
11. *R* After Ctrl+A, a plain click on one item does not reduce the selection to that item.
12. Going back into a folder already visited selects the folder you came from. It should not.
13. *R* Quick Look gets the aspect ratio of many videos wrong.
14. *R* Quick Look ignores the photo rotation in the metadata, so some photos are sideways.
15. *R* Thumbnails keep loading and do not appear until Quick Look is opened.
16. Spring-loaded folders, as in macOS: hold a dragged item over a folder, its outline flashes, then the folder opens.
17. Write support for HFS and HFS+ (in the atlas crates).
18. Ctrl+C / Ctrl+V (and Ctrl+X) across windows, from any source format, HFS included.
19. A marquee (rubber-band) rectangle to select items.
20. Coming back to a folder within a while keeps its scroll position.
21. The rename field without the outline box: a line under the text, modern, in the app's design.
22. A default accent colour other than pink, which stands out too much.

## §1 Rules for every item

1. X6 §0 rules hold: cause first for *R*; lean tests (the few that pin the bug or the hostile case); `cargo check` and `cargo clippy -p <crate> --all-targets -- -D warnings` on what you touched; one dark screenshot per visible change, dark and light only in unit F.
2. GPUI from source (rule 6). Every new `unsafe` has `// SAFETY:` and is reviewed by lane C's lead (Opus).
3. Motion and themes: every new surface animates with `theme::motion` tokens, respects reduced motion, and is checked in dark and light (memory "design quality").
4. Julian's HFS+ disk may be read for repros (read-only). Writing tests run on images in the scratchpad or `target/`, never on his disk, until he says so for that run.

## §2 Transfers (lane A)

### 2.1 The hang (item 9, *R*). Unit A1.

**Leads (measure, do not guess; `DISK_ATLAS_FRAME_TRACE=1`, a UI-thread stall trace):**
- X9 D1's known limit: `drop_data::StagedSource` holds the drop **on the UI thread** until a large selection is staged. A big drag out of the HFS+ disk into Explorer freezes the window for the whole copy. This is the first suspect.
- The destination's watcher: thousands of create events, each re-listing the open folder or recounting folder sizes.
- `Transfers` events: one notify per drain is the design (50 ms timer). Check the copy through the shell (host to host) too: if it goes through `IFileOperation` on the UI thread, that is a modal loop inside dispatch (X8 §1).
- The search index and folder sizes reacting to the new files.

**Target:** no UI-thread stall over 50 ms (performance budget: check `performance.md`) during a 10,000-file, 5 GB copy from an HFS+ image, by drag, by Copy to…, and by paste (after A3). The release at the end of a drag never waits on the copy: the drop hands the list over at once, and the copy goes on in the transfer window (D1's "wait at release" goes away. If the target needs the real files at drop time, the stage completes in the background while the target shows Explorer's own wait, and our window stays responsive). If no shell path allows that, stop and ask with the measurements.

**Checks:** the trace before and after in the progress file; one test on whatever decision the fix moves into a plain function.

### 2.2 The transfer window (item 1). Unit A2.

**Decision (Julian):** one window for all transfers, Finder style. A new transfer is added **under** the running ones as a stacked queue.

- A separate GPUI window ("Transfers"), small (about 460 × 120 px per row, up to 5 rows before it scrolls), owned by the app, not modal. It opens when a job has run for 0.5 s (short copies never flash it), and comes to the front when a new job joins.
- Each row: icon, "Copying 1,204 items to minecraftWorlds", the source and destination, a bar, bytes and items done, speed, time left (after 2 s of samples), Pause/Resume and Cancel. Queued rows read "Waiting" with their place. Finished rows tick and fade out after 2 s. A row with errors stays, with "Details" (the existing failures panel from `copy_ui.rs`) and a dismiss.
- **Queue rule:** jobs that read or write the same device run one after another. Jobs on different devices run at the same time. (Replaces `Transfers`' one-at-a-time.)
- Every copy, move, extract and compress the app runs goes through it: disk to host, host to host, and (lane C) host or disk into an HFS/HFS+ disk. If host operations use the shell's `IFileOperation`, its own progress dialog is turned off and its progress (`IFileOperationProgressSink`) feeds our row, off the UI thread.
- The window closes 2 s after the last job ends without errors; it stays when a row has errors. Closing it with jobs running hides it: the footer line stays and clicking it brings the window back.
- Rows animate in (height and fade), the bar eases, Pause turns the bar to the muted colour. Dark and light. Reduced motion: no slide.

**Checks:** tests on the queue rule and the time-left arithmetic (plain functions); a dark screenshot with three stacked jobs (one running, one waiting, one with errors).

### 2.3 Copy and paste everywhere (item 18). Unit A3.

- **Keys:** Ctrl+C copy, Ctrl+X cut, Ctrl+V paste, in the list, icons, gallery and search results; Cmd on macOS. Also in the context menu and the Edit menu. Paste goes into the open folder, or into the selected folder with Ctrl+Shift+V, as Explorer does.
- **Host items:** the system clipboard gets the shell's data object (CF_HDROP plus "Preferred DropEffect" = copy or move), so paste works in Explorer, the desktop and other apps, and Explorer's Ctrl+C pastes into Disk Atlas.
- **Items with no host path (HFS, HFS+, images, archives, phones):** the app keeps its own clipboard record (source, node ids, names), and puts a data object on the system clipboard whose CF_HDROP is rendered late. A paste in any Disk Atlas window reads the record and copies straight from the source through the transfer queue (no stage). A paste in another app asks for CF_HDROP: the data object then stages the items into the cache folder (`drag_stage`) and answers. **The data object lives on a dedicated STA thread** (`platform/com_thread.rs` pattern), so the shell's calls are marshalled there and the stage can wait without the UI thread waiting. The stage shows as a row in the transfer window. If late rendering cannot avoid a UI-thread wait, measure and fall back to virtual files (`CFSTR_FILEDESCRIPTORW` + `CFSTR_FILECONTENTS` streamed from the source): a decision line, no new design.
- **Cut** from a read-only source is not offered (greyed out, tooltip "This disk is read-only"). Paste into a read-only volume is greyed out with the same words. Once lane C's writer is in, HFS and HFS+ volumes that were opened for writing accept paste (C5).
- The clipboard record is cleared when its source closes. A paste after that says "The disk you copied from was closed."
- Off Windows: the in-app record only, across the app's windows. Recorded.

**Checks:** a test that a host copy puts CF_HDROP with the right effect on a data object; a test that the late render asks for the stage once; by hand: Disk Atlas to Disk Atlas (two windows), Disk Atlas to Explorer, Explorer to Disk Atlas, HFS+ image to Explorer, cut and paste between host folders.

### 2.4 Quick Look and thumbnails (items 13, 14, 15). Unit A4.

- **13 aspect (*R*).** Leads: the sample aspect ratio (SAR, anamorphic video) and the rotation side data (`displaymatrix`, phone video) are ignored. The display size is width × SAR, swapped for 90/270°. Use what ffprobe reports. Check five of Julian's videos that look wrong (ask which, if he did not say).
- **14 rotation (*R*).** EXIF orientation (1–8) is applied in Quick Look, thumbnails, the gallery and Properties' dimensions (swapped for 5–8). Read it with the decoder already in use or the EXIF reader already in the tree. No new crate if one is there.
- **15 thumbnails stall (*R*).** Cause first: which wake-up Quick Look gives the thumbnail queue that the list does not (a notify, a visibility recompute, a frame request, the queue's pump). The fix is at the cause, not a timer.

**Checks:** a test on the display-size arithmetic (SAR, rotation) and on the EXIF orientation mapping; a dark screenshot of a rotated photo and an anamorphic video.

### 2.5 HEIC (item 6). Unit A5.

- **Cause first** for "thumbnails are not generated": which path rejects HEIC (extension list, the shell thumbnailer missing the HEIF extension on this PC, a disk source with no host path).
- **Decoder, in this order:** (a) the bundled ffmpeg sidecar (9.1 decodes HEIF with tile grids; feed it bytes, so files on HFS+ work too), with EXIF/`irot` rotation applied; (b) Windows WIC only if (a) fails a check. A C library dependency (libheif) is a stop-and-ask: it needs Julian's yes.
- HEIC and HEIF (and AVIF if it comes for free) in Quick Look, thumbnails and Properties.

**Checks:** one test on the format detection; a dark screenshot of a HEIC thumbnail grid and Quick Look on one from the HFS+ disk.

## §3 The list, the field and the picker (lane B)

### 3.1 The rename field (items 3, 4, 5, 21). Unit B1.

- **3 (*R*).** A press anywhere outside the field **cancels** the rename (Julian's word; Explorer and Finder commit instead. If Julian prefers that, it is a one-line change). Enter commits, Escape cancels, focus loss cancels.
- **4 (*R*).** Leads: `space` is bound to Quick Look (`keymap.rs`, `state/keybinds.rs`) in a context the field sits inside. Text input wins over every single-key binding while a text field has focus.
- **5.** In every text field of the app (rename, path field, search, picker name, settings): Ctrl+Left/Right word jump, Ctrl+Shift+Left/Right select by word, Ctrl+Backspace/Delete delete a word, Home/End; on macOS Alt+Left/Right, Alt+Backspace, Cmd+Left/Right. While a field has focus, Alt+Left/Right are not Back/Forward. Word boundaries: Unicode word segmentation, plus `.`, `-`, `_` and spaces as stops. One shared helper, unit-tested.
- **21.** No outline box. The text sits where the name was (no jump), on the row's own background, with a **1 px line under the text** (muted at rest, accent while focused, 2 px when focused) that grows in from the left with `theme::motion` (fast). Selection highlight in the accent's selection colour. The extension is not selected on start (as now, if so). Dark and light.

**Checks:** tests on the word-boundary helper and the key routing decision; a dark screenshot of the new field.

### 3.2 Breadcrumb and columns (items 8, 7). Unit B2.

- **8 (*R*).** The empty space right of the crumbs does nothing on click. The path editor opens with Ctrl+L, Alt+D, F4, and from the breadcrumb's context menu ("Edit path", "Copy path"). Find in `components/breadcrumb.rs` / `path_field.rs` which hit area opens it.
- **7 (*R*).** Cause first: where the X-milestone fix for column widths lives (`state/columns.rs`, the roadmap and earlier "Changes during build"), and why a volume's file page misses it (another column store key per source kind, defaults taken before the width is known, widths saved at their minimum). Target: on first view the columns fill the width available, with Name taking the rest; a user's width is kept per view kind as before.

**Checks:** a test on the default-width rule; a dark screenshot of the HFS+ image's file page.

### 3.3 Selection, return, scroll (items 11, 12, 20). Unit B3.

- **11 (*R*).** A plain click on an item in a selection of many selects only that item, on release if the press could start a drag (Explorer, Finder). Find why it does not after Ctrl+A.
- **12.** Back, Up and opening a folder already visited select nothing. The keyboard cursor starts at the top on the first arrow key.
- **20.** Each window remembers the scroll of the folders it showed for **10 minutes** (by source and path, at most 64 entries). Coming back within that keeps the scroll; after it, the top. No selection is restored.

**Checks:** tests on the selection rule and the scroll memory (expiry, cap); by hand.

### 3.4 Marquee selection (item 19). Unit B4.

- In the list: a press on a row **outside its name column**, or on empty space, then a drag, draws the marquee (Explorer's details view). A press on the name column drags the item (§3.5 uses the same column). In icons and gallery: a press on empty space.
- The rectangle: accent fill at about 12 %, 1 px accent border, 2 px radius, drawn over the rows. Items inside are selected live. Ctrl toggles against the selection at the press, Shift adds. Auto-scroll near the top and bottom edges, speed growing with distance.
- Hit-testing by row index arithmetic (rows have fixed height) and tile grid arithmetic, not per item. 100,000 rows stay smooth (traced, rule 5).

**Checks:** tests on the hit-test arithmetic and the Ctrl/Shift rules; a dark screenshot mid-marquee.

### 3.5 Drop targets and spring-loaded folders (items 10, 16). Unit B5.

- **10.** A folder row is a drop target only under the pointer **inside its name column** (icon and name cell). Elsewhere on the row, the target is the open folder (its outline drawn round the list, as now for empty space). Icons and gallery: the tile's icon and label.
- **16.** Over a folder target (row, tile, sidebar folder or disk, breadcrumb crumb) for **1 s** while dragging, the target's outline flashes twice (about 2 × 120 ms) and the folder opens in the window. The drag goes on. Leaving the target before then cancels. After the drop or Escape, the window goes back to the folder where the drag started (macOS). Settings → General: "Open folders while dragging" with Off / Short (0.5 s) / Medium (1 s) / Long (1.5 s), default Medium, animated like the other settings. Reduced motion: one fade instead of the flashes.
- Works for drags from other apps too (`ExternalPaths`), and for drags out of disks (D1).

**Checks:** a test on the target rule (name column vs rest of the row) and the spring timer; a dark screenshot of the flash.

### 3.6 The file picker (item 2). Unit B6.

Julian wants all of these:
- **Merge `lumen-select`** (eac4d7c, `--select <file>`) into the lane branch: S1's request channel and `Request` enum are the side to keep, `--select` added on top (`x4-progress/lane-s.md` note).
- **New folder** button in save and folder modes (uses the rename field of 3.1).
- **Search results can be picked** (host results by path; disk results only with `--allow-disks`, as browsing).
- **The starting filter** in a request (`current_filter` / a `--filter-index`) is honoured. Filter changes animate the dim.
- **Picker-mode clean-up:** the sidebar permission box hidden; then one dark screenshot pass over open, save, folder and multi-select modes, and anything that still looks unfinished is listed and fixed if small (one line each), or recorded.
- `docs/file-picker.md` updated.

**Checks:** existing picker tests plus one per fixed gap where it fits; dark screenshots of save mode with New folder and of a search result picked.

### 3.7 The accent colour (item 22). Unit B7.

- Find where the default theme's accent and its derived colours (selection, focus ring, hover, glow, the storage bar's accent) are defined (`theme/`). Only the default theme changes; other themes keep their own.
- Propose **three** candidates that fit the existing palette (for example a calm blue, a teal, an indigo), each with its light and dark values. Each passes contrast: 3:1 against the window and sidebar surfaces for UI marks, 4.5:1 for text on the accent. Make one dark and one light screenshot of the main window per candidate (six shots, a temporary theme override, not committed), send them to Julian (phone notification + `SendUserFile`), **wait for his choice**, and go on with B-units meanwhile.
- Then apply the chosen one with all derived colours, and check the screens that use the accent most (selection, Quick Look buttons, storage bar, settings switches).

## §4 HFS and HFS+ writing (lane C, item 17)

**Decision (Julian, 2026-11-26):** the Opus lead writes the write design itself (unit C1), not Fable. It goes in `design/x9-hfs-write.md` and covers, from the outline below and the crates' own code:

1. **Where the code lives (rule 10):** `atlas-fs-core` gets the writing interface (a separate `FileSystemWrite` trait or added methods with defaults, so every other atlas crate still builds unchanged against it); `atlas-hfs` and `atlas-hfsplus` implement it. The block device gets a write side in the engine (`BlockDevice` write, bounded to the partition, opened for writing only after confirmation).
2. **Building blocks:** the allocation bitmap allocator (and the free-block count in the volume header), B-tree insert and delete with node split, merge and tree growth (catalog, extents, attributes when touched), the fork writer (extents, then overflow extents), the catalog thread records, the volume header and its alternate copy, `nextCatalogID`, file and folder counts, dates.
3. **Crash safety:** HFS+ journaled volumes write through a journal transaction (write the transaction, flush, apply, mark done), reusing the reader's replay code; a volume whose journal needs replay, or that is marked dirty or not unmounted cleanly, is refused for writing with a reason. Classic HFS has no journal: order the writes so that a crash leaves a volume `fsck` can repair, and set and clear the "unmounted cleanly" bit.
4. **Names:** HFS+ Unicode decomposition (Apple's table) and HFSX case-sensitivity exactly as macOS does; HFS MacRoman names, 31 bytes; names that cannot be stored are refused before anything is written.
5. **Operations, by risk:** create folder → copy a file in (data fork) → rename → move within the volume → delete → overwrite. Read-only at first: hard links, writing resource forks, compressed (decmpfs) files' content (delete of such a file allowed), extended attributes beyond what a copy needs. Each read-only case says so in the UI.
6. **Classic HFS first** (no journal, 512-byte allocation blocks, 2 GB), to prove the allocator, B-tree and fork writer, then HFS+.
7. **The device:** HFS and HFS+ disks on Windows are not mounted by the host, so raw writes go to `\\.\PhysicalDriveN` within the partition's bounds through the elevated device helper. Images are written in place (raw `.img`/`.iso`-style and DMG only if uncompressed. Compressed DMGs and sparsebundles stay read-only).
8. **Tests and the decisive check:** writer fuzzing (random operations, then a full re-read and a structural check by our own checker), and an outside checker: find out in C1 whether this PC has WSL with `hfsprogs` (`fsck.hfsplus`) and `hfsutils`, or a Mac/VM. If none, ask Julian which to set up. "macOS's checker accepts it" stays the bar for turning writing on by default.
9. **The app (C5):** a volume opens read-only. "Enable writing…" in the volume's menu shows a confirmation (what it means, that the disk should be backed up, journaled or not), then reopens it writable. Drops, paste and New folder/rename/delete then work there, through lane A's transfer queue. An HFS+ disk open for writing is never also a host target (rule 1).

Stop and ask Julian if: a real disk or image contradicts the format notes in a way the design cannot absorb; no outside checker can be set up; a write path needs anything other than the device helper to get raw access.

## Changes during build

(Cause lines and decisions, one line each, with the unit.)
- **B4 (3.4, item 19), decision:** the name-column rule is `state::marquee::in_name_column(x, left, width)`, with `left` = list left + `ROW_INSET` + `ROW_PADDING` and `width` = the Name column's measured width (`Explorer::in_name_column`). B5 uses the same function for drop targets. To make "a press outside the name column marquees" true, the list row's `on_drag` moved from the whole row to its Name cell (`FileRow::drag_source`, `Explorer::drag_source`); tiles keep it on the whole tile (`tile_decorate`). GPUI starts a drag on any move after a press on the element, with no way to veto it, so the drag source cannot stay on the frame.
- **B5 (3.5, items 10 and 16), decision:** the drop target is decided once, by `Explorer::target_at`, and drawn from `drop_target` state; GPUI `drop` takes the active drag before any `can_drop` predicate, so a row that is not the target forwards the drop to the open folder itself. The spring is one global (`state/spring.rs`) that the list, the sidebar's and the breadcrumb's `accept_drops` report to; flash 240 ms after the wait; the window steps back when the drag ends.
- **B6 (3.6), found by eye, cause (item 21):** the rename field's line and text highlight were `mark`, and the row or tile being renamed is selected and filled with `mark`, so the field did not show at all. `rename_text` takes `on_fill` and draws both in `on_mark` there.
- **B6 (3.6), decision:** a search hit's path for the picker is `Listing::pick_path_of` (host root, then the index's crumbs); `host_path_of` stays `None` in results because host operations rely on it.
- **B7b (3.7, item 22), Julian's decision (2026-11-26):** all three candidates, chosen in Settings (Appearance, Accent colour), Blue by default. The accent is put over `mark` and `pin` of the built-in Day and Night themes only (`theme::with_accent`, `Colors::set_accent`); a theme from the themes folder keeps its own. The palettes, the built-in theme files and the installer are blue.
- **`--select` cold start (found in B7a), cause:** `show_result` kept the wanted name with no folder, so the first listing to become Ready (the start folder, still loading when the request arrived) used it up; the start place's walk also raced the target's. The pending selection now names its folder (`select_is_due`), a `--select` launch opens the window on that folder, and a resident process with no window opens one.
- **A1 (2026-11-26), cause:** `StagedSource::released` waited for the whole stage copy inside `QueryContinueDrag`, in the OLE drag loop on the UI thread. Now the release returns `DRAGDROP_S_DROP` at once and the target's `GetData(CF_HDROP)` waits (pumping messages) for the stage. Not yet measured with a frame trace or a real target (progress file, A1b).
- A1b (2026-11-26): measured, 750 MB zip of 3,000 files dragged to Explorer. Before: UI thread unanswered 3,833 ms at the release; after: 7 ms worst (10 runs 5–31 ms), 0 `RefCell`. **Own second window as target loses files** (1,009 of 3,000): GPUI reads CF_HDROP on enter and keeps it, so the no-wait release hands over a half-staged list. Fix (A1c): keep the wait at the release only when the drop target window is ours. Details: `x9-progress/lane-a.md`.
- **A2 (2.2), decision:** host copy, move and duplicate did not use `IFileOperation`; they are `Transfers` jobs now, file by file with `CopyFileExW` (flags 0, as `std::fs::copy`) for progress, pause and cancel. A device is the drive letter, share or raw device read from the path text (`transfer_queue::device_key`); off Windows everything is one device. A waiting job holds its devices, so later jobs do not overtake it. A clean host job leaves no footer line (the toast with Undo is enough).
