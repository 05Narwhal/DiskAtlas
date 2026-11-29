# Y2: HFS finished, tabs, drag, per-window state, polish

Julian's 28 findings and wishes on 2026-11-28 after Y1, plus the Y1 leftovers unit Z saw. Written by the Opus lead on 2026-11-28 after five rounds of questions (answers in §0.2). Plan, lanes, sessions and start prompts: `../y2-lanes.md`. **Read §0, §1 and only your lane's section.** Each lane section says what is known, what to build, and when it is done.

**Intent.** HFS and HFS+ stop being "writes, but": every safety rule macOS keeps, the disk's own bin, paste straight in. Tabs, drag and drop and the conflict dialog feel like Explorer's at their best. Each window keeps its own layout. Text never clips.

**Non-goals.** The NTFS and APFS writers (Julian, 2026-11-28: both move to Y3; their designs are unit A0, an Opus planning session). Creating, deleting, resizing or formatting partitions (Julian: "only correct handling"). Writing through BitLocker or EFS encryption. Publishing the atlas crates.

**Anti-goals.** Any file staged through a temporary folder on the way to or from a foreign volume (Julian, 2026-11-28: "directly, super efficiently, without copying files to temporary folders"). A raw write to a volume the host OS has mounted. Any write path that is reachable while "Experimental features" is off. Disk work on the UI thread (rule 4).

## §0 Julian's list (numbers used everywhere)

*R* = bug or regression: cause first, one line under "Changes during build" before the fix. Images: `y2-images/<n>.png` (copied from the session; the number is the order Julian pasted them).

| # | Item | Image | Lane |
|---|---|---|---|
| 1 | Full NTFS, HFS, HFS+ support: every safety feature the OS has when reading and writing, partitions handled correctly, trash support, up to date. Y2: HFS and HFS+. NTFS and APFS writers: Y3 (designed in A0) | | H |
| 2 | Update the docs on disk-atlas.julianloy.com for the new format support (at the end) | | Z |
| 3 | This computer rows: name and device text don't space out and cut off instead of an ellipsis ("Lexar SSD NM790 4") | 3 | B |
| 4 | Disks section rows: same, ellipsis instead of cut off ("Lexar SSD NM790 4T") | 4 | B |
| 5 | *R* The tab's hover rect is offset to the right, not centred on the tab | 5 | T |
| 6 | Tear-off: the dragged tab leaves the window's bounds smoothly and becomes a window on release (today it stops at the edge) | | T |
| 7 | *R* Clicking the empty space right of the breadcrumb, or anything in the path box that isn't a segment, edits the path as a text field "like before" | 6 | L |
| 8 | Settings: the row's dot is off-centre and badly placed ("New windows open at") | 7 | U |
| 9 | Settings: centre the font preview text ("The quick brown fox…") in its box | 8 | U |
| 10 | Settings at narrow widths: the preset row cuts off ("Linux (GNOME File"). Responsive rows (wrap, or a dropdown when short) plus a modest minimum window width | 9 | U |
| 11 | Remove the Themes section (only dark and light exist, and that choice is at the top) | 10 | U |
| 12 | *R* Accent picker: the "Selected item" pill changes size between colours; the window's background blur drops out briefly while a colour is chosen | 11 | U |
| 13 | The storage bar: coloured and detailed, showing which folders are bigger than they should be and what can be deleted (caches, temp, Recycle Bin), each with "Open" and, for safe groups, "Clean up" | | B |
| 14 | *R* + new: "Open folders with Disk Atlas" (`ii .`) "not in Settings"; and the same on macOS (`open .`) and Linux (`xdg-open .`), each system's native mechanism | | U |
| 15 | Settings toggle "Experimental features", off by default; it gates "Enable writing" on HFS, HFS+, NTFS and later formats | | U (row), H (gate) |
| 16 | Tab overflow: always a drag area beside the tabs, ellipsis in titles, then at a threshold Explorer's arrows and a horizontal scroll strip that snaps to whole tabs; all of it animated | 12, 13 | T |
| 17 | Tabs: inactive tabs have a natural darker fill so they read against the title bar; the active one is lighter and joins the toolbar | 14 | T |
| 18 | The tab icon is the folder's own icon (Home, Documents, a drive, …), not always the plain folder | | T |
| 19 | Sidebar and preview widths and column widths apply to the window they're changed in and to windows opened later, never to windows already open. Same for view mode, sort, icon size, hidden files, preview on/off | | L |
| 20 | The disk bar's expanded details: per window, not saved | | L |
| 21 | *R* Column resizing goes the wrong way or stretches the wrong side; make it Explorer's | | L |
| 22 | A command for Quick Look full screen: F11 (Windows and Linux presets), Ctrl+Cmd+F (macOS preset) | | L |
| 23 | *R* X: "Server & Data" from This computer loads the storage bar; the same disk from Disks stays at "Measuring…" although the status bar says indexed | 15 | B |
| 24 | The conflict dialog: Windows' flow exactly (Replace / Skip / Let me decide, then a per-file chooser) | 16 | D |
| 25 | *R* Spring-loaded folders: the outline flashes on a hover-hold but the folder never opens | | D |
| 26 | *R* An item deleted from search results stays in the results | | L |
| 27 | Drag onto the Recycle Bin (the sidebar row, with the flash outline); on a writable foreign disk the item goes to that disk's own bin | | D (host), H (foreign) |
| 28 | Drag animations: on grab, the selected items gather smoothly into one stack; on release, they spread out in reverse | | D |
| 29 | Y1 leftovers: light-theme Settings cards invisible; "Start with Windows" reads the real registry in a scratch profile; light sidebar contrast; hover tweens; paste into a writable HFS volume; a `copy_out` worker pool (~2x on small files) | | U, B, H, D |

### §0.2 Julian's answers (2026-11-28)

- Y2 = HFS finish + all UI items. The NTFS and APFS writers are Y3 (Julian's later message); A0 designs both. The NTFS answers below are kept for A0.
- Partitions: correct handling only (bounds, hybrid MBR, protective MBR, APM, GPT backup), no editing.
- No Mac: HFS+ writes stay behind Experimental; Linux `fsck.hfsplus` / `fsck.hfs` (hfsprogs, in WSL) is the stand-in checker; NTFS is checked by Windows `chkdsk` on a VHD and by `ntfsfix -n` in WSL.
- (Y3) The NTFS writer is used for images, raw unmounted volumes, and every NTFS disk on macOS and Linux. A Windows-mounted NTFS volume keeps going through Windows.
- Experimental off: foreign volumes are read-only and "Enable writing" is hidden (**a behaviour change for HFS, which shows it today: hand-check line**). On: "Enable writing" per volume, with the modal confirmation each time.
- (Y3) NTFS "full" for its first version: core plus ADS, hard links, reparse points (symlinks, junctions), LZNT1 compressed and sparse files, `$UsnJrnl` records, 8.3 names, `$Secure` inheritance and ACL editing in Properties.
- Foreign bin: the bin folder that already exists on the disk (most recently used `$RECYCLE.BIN\<SID>` or `.Trashes/<uid>`), so the owner sees it in their Recycle Bin or Trash; if none exists, the disk's first user's.
- Columns: Explorer's. Conflicts: Windows' flow exactly. QL full screen: F11 / Ctrl+Cmd+F per preset. Settings: responsive plus a modest minimum width. Tabs: inactive darker, active lighter.
- Storage tips: caches, temp, Recycle Bin only. A tip opens the folder; safe groups also have "Clean up" (modal confirmation, to the Recycle Bin where possible).
- Bin drop: the sidebar Recycle Bin row, plus foreign disks' own bins. No floating bin zone.
- Per-window state: widths (sidebar, preview, columns), disk-bar expansion (not saved), view mode, sort, icon size, hidden files, preview on/off.
- Linux tests run in WSL2 with WSLg. macOS is built from Apple's documentation and marked "not driven".
- Docs site: edit and deploy a **preview**; Julian promotes it.
- Y1 leftovers: all into Y2. The Y1 worktrees are already removed.

## §1 Rules for every item

1. **Speed (rule 11).** Stream, never stage. A copy to or from a foreign volume goes from the source's extents straight into the destination's allocated clusters with bounded buffers; no temp folder, no whole-file buffer. Every speed claim is a traced timing (rule 5).
2. *R* items: trace before fixing. A guess is labelled as a guess in "Changes during build".
3. Lean tests (orchestration "Lean build policy"): engine parsers and writers get the valid case, the malformed case and the hostile case (rule 2); writers also get a round trip through our checker. App: pure logic only.
4. Checks per unit: `cargo check -p <crate>`, focused `cargo test -p <crate> <filter>`, `cargo clippy -p <crate> --all-targets -- -D warnings`. Workspace checks once, in unit Z.
5. Visible change: one dark screenshot by pid. Dark and light in unit Z.
6. Motion: every new state change animates, honours reduced motion, never blocks input. Dark and light always.
7. GPUI from source (rule 6). A fix that needs GPUI patched is a stop-and-ask.
8. **Licences.** The atlas crates are MIT OR Apache-2.0. Learn behaviour from ntfs-3g (GPL), Apple's sources (APSL) and Linux's ntfs3 (GPL) by reading their documentation and by measuring their tools' output, never by copying code. This is how X9 measured the HFS sort order.
9. Shared pieces have one owner (`../y2-lanes.md` "Shared files").

## §2 Lane H: HFS and HFS+ finished, the gate, foreign bins (items 1, 15, 27, 29)

**H1, the gate (item 15).** U1 adds the setting `experimental.enabled` (default false) and its row. H1 makes `state/sources/writing.rs` and the menus (`state/menus.rs`, the sidebar's context menu) hide "Enable writing" while it is off, and turns writing off on every writable source when it is switched off (through the same close path that Eject uses). The setting row's help text names the formats it unlocks, from a list the engine gives (`writable_formats()`), so NTFS and APFS join it in Y3 without a UI change.

**H2, safety audit.** Walk `atlas-hfsplus` and `atlas-hfs` writers against what macOS does before and while it writes, and add what's missing. Known list to check: refuse when the volume's `kHFSVolumeUnmountedBit` is clear (it wasn't unmounted cleanly) unless the journal replays cleanly first; set `lastMountedVersion` to our own four-char signature and clear the unmounted bit while writing, set it back on close; journaled HFS+ always writes through the journal (X9 `journal_write`); refuse a volume with `kHFSVolumeSoftwareLockBit` or the hardware lock; respect the HFS wrapper (HFS+ embedded in HFS); keep `.HFS+ Private Directory Data\r` and `.journal` / `.journal_info_block` untouched; update `fileCount`, `folderCount`, `freeBlocks`, `nextCatalogID` and the alternate volume header; set `kHFSCatalogNodeIDsReusedBit` correctly when IDs wrap. **Partitions:** every write is clamped to the partition (already `WritableSlice`); add tests that a write past the slice errors, that a hybrid-MBR disk's GPT partition is the one used, and that the GPT backup header is never touched. Each fix: a test that a malformed volume header is refused.

**H3, the foreign bin (item 27).** An engine call `trash_dir(fs, volume) -> TrashTarget` in `disk-atlas-lib` (format-agnostic) chooses the bin per §0.2: HFS+ `/.Trashes/<uid>` (the `uid` of the most recently modified existing subfolder; else the owner uid of the volume root's first user folder; else 501), with `.Trashes` mode `d-wx-wx-wt` and the per-user folder `drwx------` as macOS makes them; NTFS `\$RECYCLE.BIN\<SID>` (the Y3 NTFS writer fills this in through the same call; H3 leaves the variant and its choice rule in place, with a test of the SID choice on a fixture listing). Moving to the bin is a rename (no copy). On HFS+, a name clash in the bin gets macOS's ` 2`, ` 3` suffix. The app's Delete on a writable foreign volume goes there; Shift+Delete stays "delete permanently" with the modal. A read-only volume offers neither.

**H4, paste into a writable HFS volume (Y1 leftover).** The transfer queue's paste target `Target::Volume` (Y1 T1) gets the write path: host files stream into the HFS+ writer (`write_new_fork`) without staging, under the modal confirmation of "Enable writing". Measured: a 1 GiB file and the 2,000-file tree from `make_big_hfs`.

**H5, `copy_out` worker pool (Y1 leftover, rule 11).** `copy_out` from a foreign volume runs a bounded pool (a worker per device queue the medium handles well: 4 for SSD and images, 1 for a spinning disk if the platform says so), reading extents in order per file. Bar: within 1.2x of `robocopy /MT` on the 2,000-file tree (traced, S4's table format).

Done when: the gate hides and shows the item live; each H2 refusal and partition case has a test; a delete on a writable HFS+ image lands in `.Trashes/<uid>` and `fsck.hfsplus -fn` in WSL accepts the image; H4 and H5 timings are in the progress file.

## §3 Lane T: tabs (items 5, 6, 16, 17, 18)

Known: Y1 W1 and W2 built the tab model (`app/tabs.rs`), the strip (`components/titlebar.rs`), reorder by custom pointer tracking beyond the strip (not GPUI `on_drag`), tear-off at a drag of 180 px down, and merging. See `y1-progress/lane-w.md`.

**T1, look (5, 17, 18).** Item 5: trace why the hover rect sits right of the tab (likely the rect is drawn in strip coordinates and the tab's left padding or the slot offset is added twice); fix it so hover, active plate and the close button share one box. Item 17: inactive tabs get a fill a step darker than the title bar (a new token `tab_inactive` in both themes), the active tab is the toolbar's colour and joins the toolbar below with no line between them, as in Explorer; hover lightens an inactive tab half way to the active fill, tweened. Item 18: the tab icon comes from the same lookup the sidebar and the list use for the folder (known folders, drives, volumes, the folder's own icon when it has one); fall back to the folder glyph.

**T2, overflow (16).** Titles end in an ellipsis, never a clip. The strip always leaves a drag area between the last tab (or the + button) and the window buttons: at least 46 px, more if the system asks (Windows' caption area). Tabs shrink from their natural width (max 240 px) to a minimum of 96 px (icon, a few letters, the close button on hover only below 120 px). Past the minimum, Explorer's way: a left and a right arrow appear at the ends, the strip scrolls horizontally, the wheel and the arrows scroll by whole tabs and always end with a tab edge on the strip's edge (snap), the active tab is scrolled into view when it changes, and dragging a tab near an edge scrolls the strip. Every change of width, scroll and the arrows' appearance is tweened (reduced motion: instant).

**T3, tear-off past the window (6).** GPUI can't draw outside its window, so the lifted tab becomes a real window: once the pointer leaves the window's bounds while a tab is lifted, open a small borderless, transparent, always-on-top, non-activating window (the tab's plate and a thumbnail of the folder's view) that follows the pointer from the window-level mouse-move listener W2 already has, with a short scale-and-fade as it leaves the strip. Release over another window's strip merges (W2's path); release elsewhere opens the window at the pointer with the tab (W2's `open_main_window_with_tab`); Esc puts it back. First read the pinned GPUI's window options for transparent, borderless, `focus: false` and always-on-top on Windows, and whether a window's position can be set every frame without lag. If it can't follow the pointer smoothly, **stop and ask**: the fallback is the Y1 behaviour plus a drag-image of the tab from the OS (`DoDragDrop` with a custom image). Lane D's drag animations stay in-window and don't use this window.

Done when: the hover rect is centred (screenshot); 30 tabs scroll and snap with the arrows (screenshot mid-scroll); a tab dragged out of the window follows the pointer and opens a window where it's released (two screenshots mid-drag and after).

## §4 Lane D: drag and drop, conflicts (items 24, 25, 27 host, 28)

Owns `state/dnd.rs`, `state/drag_stage.rs` and `components/modal.rs`.

**D1, spring-loaded folders (25, *R*).** Trace why the flash on a hover-hold doesn't navigate: likely the timer's completion targets the drop row by an index that the list has since re-rendered, or the navigation is dispatched to a view that isn't the hovered window's. Fix: the hold opens the hovered folder in the hovered window (also a sidebar row, a breadcrumb segment and a tab: hovering a tab for the hold time activates it, as Explorer does), and the drag goes on in it. Timings stay X9's.

**D2, the bin drop (27, host part).** The sidebar's Recycle Bin row is a drop target with the same flash-and-open on hold. A drop there is Delete (host: the system's Recycle Bin, as `Delete` does today; a writable foreign volume: H3's bin; a read-only volume: refused, the row shows "not allowed" while hovered). Drops from other apps (OLE) onto the row work too.

**D3, the conflict dialog (24).** Windows' flow exactly, in the in-app modal. Step 1: "Replace or skip files". The title says "Copying N items from <source> to <dest>" and "The destination has N files with the same names". Three large rows: "Replace the files in the destination", "Skip these files", "Let me decide for each file". Step 2 (for "Let me decide"): "Which files do you want to keep?", two columns "Files from <source>" and "Files already in <dest>", one row per conflict with a checkbox for each side, its thumbnail (from the thumbnail cache), size and date; header checkboxes tick a whole column; both ticked = keep both (the incoming file gets " (2)"); "Skip N files with the same date and size"; Continue and Cancel. Folders merge as Windows does (a folder conflict asks once, "Merge"; files inside go through the same flow). Keyboard: arrows, Space toggles, Enter continues, Esc cancels.

**D4, drag animations (28).** On grab, each selected item's icon flies from its row or tile to the pointer and settles into a stack (up to 5 visible, a count badge), 180 ms, staggered by 15 ms, ease-out. On release in the window (drop or cancel), the reverse: a drop flies the stack into the target and fades; a cancel flies each icon back to its row. Out of the window, the OS shows the drag image (Windows' `IDragSourceHelper` image set from the stack); the animation only runs in-window. Reduced motion: none. Must not delay the drag's start (the OLE drag starts when the pointer leaves the window, as now).

**D5 (Y1 leftover):** hover tweens are U's. D has no leftover beyond the pool, which is H5.

Done when: a hover-hold opens the folder and the drop lands in it (driven); a file dropped on the Recycle Bin row goes to the bin; the two-step dialog with 3 conflicts (screenshots of both steps); the grab animation mid-flight (screenshot).

## §5 Lane L: list and per-window state (items 7, 19, 20, 21, 22, 26)

**L1, per-window state (19, 20).** Today a change of a width or view writes the settings file and every open window reads it live. Split it: each main window owns a `WindowLayout` (sidebar width, preview width, preview open, column widths per view kind, view mode, sort column and direction, icon size, hidden files, disk-bar expansion). A change updates this window's `WindowLayout` and writes the value to settings as the **default for new windows**; other open windows don't observe it. New windows (Ctrl+N, tear-off, second launch) start from the defaults. Disk-bar expansion is in `WindowLayout` and never saved. Audit for other window-shared UI state (grep every `cx.observe_global` and settings read in `views/`) and list each one in the progress file with its verdict; anything per-view moves into `WindowLayout` too. Settings → General's choices that are truly app-wide (theme, accent, units, keyboard preset) stay global and live. The test: two windows, change the width in one, the other doesn't move, a new third has the new width (a pure-logic test of `WindowLayout` plus a driven check).

**L2, columns (21, *R*).** Explorer's model: dragging the divider at a column's right edge resizes that column only; every column to its right keeps its width and moves; the total may exceed the view (horizontal scroll); a column stops at its minimum (the header text's ellipsis width, at least 40 px); double-click on a divider fits the column to its content. Trace what's wrong today first (likely the divider at index *i* resizes column *i+1*, or a flex column takes up the change). One pure-logic test of the resize maths per case.

**L3, the path box (7, *R*).** The breadcrumb box: a click on a segment navigates; a click anywhere else inside the box (the empty space to the right, the padding, the separators' gaps) turns it into the text field (Y1 F1's field) with the whole path selected; Esc or a click outside restores the breadcrumb. Trace which Y1 change (W1 moved the path bar) dropped it.

**L4, search results delete (26, *R*).** A delete (or move, or rename) of a search hit removes or updates it in the results at once. Trace whether results are a snapshot that the watcher doesn't reach; fix through the same event that updates folder listings.

**L5, Quick Look full screen (22).** An action `QuickLookToggleFullScreen` bound in the keymap presets (W owned `keymap.rs` in Y1; in Y2 L adds the single line per preset): F11 in Windows and Linux, Ctrl+Cmd+F in macOS. It shows in Settings → Keyboard.

Done when: two windows keep separate widths (screenshot of both); the column cases pass; the path box edits on an empty-space click; a deleted hit leaves the results.

## §6 Lane B: bars and sidebar rows (items 3, 4, 13, 23, 29 light sidebar)

**B1, text (3, 4).** This computer's rows and the Disks rows: name left, detail right; the name takes the space it needs up to the point the detail needs, then ellipses; the detail ellipses only when the name is at its minimum (about 8 characters). A gap of at least 12 px between them. Same rule in every row with two texts (audit the sidebar and the This computer view; list them in the progress file). The disk bar under a Disks row ends inside the row's padding.

**B2, the bar that never loads (23, *R*).** Trace: the storage bar keys its measurement by the path it was opened with (likely `X:\` from This computer and a volume id path from Disks), so V1's one identity didn't reach the bar. Fix: key by V1's volume identity; one measurement serves both entries.

**B3, the detailed bar (13).** The bar shows coloured segments by category (Apps, Documents, Pictures, Music, Videos, Archives, System, Caches and temp, Recycle Bin, Other), from the search index's sizes where the volume is indexed (no new scan), else from the folder-size walk. Hover on a segment: its size and share. Expanded details list the categories, then **Suggestions**: caches and temp (system and app temp folders, browser and app caches that are known to be safe, Disk Atlas's own caches from Y1 U1), the Recycle Bin; each with its size, "Open", and "Clean up" (modal: what goes, how much; then the Recycle Bin where the folder allows, else permanent with that said in the modal). Only these groups (Julian). Colours: a categorical palette that reads in both themes (check contrast with the `dataviz` skill's validator). Animated in (bar fill grows, segments slide), and the expansion is per window (L1).

**B4 (Y1 leftover):** the light sidebar's contrast against the content pane: pick it with Julian's eye in the checkpoint shot; propose two values.

Done when: no row in the sidebar or This computer clips (screenshots at three widths); X: from Disks loads; the coloured bar and its suggestions (screenshot, both themes in Z).

## §7 Lane U: Settings and system integration (items 8, 9, 10, 11, 12, 14, 15 row, 29)

Owns `views/settings.rs`.

**U1, Settings fixes (8, 9, 10, 11, 15 row, 29).** Item 8: the row's dot (the "changed from default" marker?) is centred on the label's first line and sits in the row's left padding, not on the card's edge. Item 9: the preview text is centred both ways in its box. Item 10: a segmented row whose options don't fit wraps onto a second line, and below about 420 px for the control becomes a dropdown; the Settings window's minimum width is the narrowest that keeps every label and control readable (measure, likely 640 px); test the layout rule as pure logic. Item 11: remove the Themes group and its folder button (keep the theme engine). Item 15: the row "Experimental features" (off by default) on General, with the help naming the formats from `writable_formats()` (H1 does the gate). Y1 leftovers: the light-theme cards (`raised` is nearly the window colour; give cards a visible fill or border in light); "Start with Windows" reads the real registry under a scratch profile (scope it by `DISK_ATLAS_INSTANCE`, or show the system's state with a note; trace first).

**U2, accent (12, *R*).** The "Selected item" pill keeps one size: likely its text weight or padding depends on the contrast choice ("Adjusted to stay readable…"); fix the box size. The blur dropping out: trace whether changing the accent rebuilds the window's appearance (e.g. `set_background_appearance` or a theme reload), and update only colours. Hover tweens (Y1 leftover): GPUI's `.hover()` is instant; build a small tweened hover for buttons, rows and tabs (one helper, used everywhere new).

**U3, the folder handler on all systems (14).** First trace "not in Settings": the row exists (`views/settings.rs:453`, General → System integration, `Toggle::Folders` available on Windows and Linux). Likely Julian's build predates V3, or the row can't be found: its label and search words don't say `ii .`, `open`, or "default file manager". Fix what's found, and rename it "Use Disk Atlas as the default file manager" with help naming the system's commands. Then:
- **Windows** (Y1 V3, keep).
- **Linux:** the desktop entry with `MimeType=inode/directory;`, `xdg-mime default disk-atlas.desktop inode/directory` (and undo by restoring the previous default, saved when it's turned on); also the D-Bus `org.freedesktop.FileManager1` service (`ShowFolders`, `ShowItems`, `ShowItemProperties`), which browsers' "Show in folder" use; only while the toggle is on. Tested in WSL2 with WSLg (`xdg-open .`, `gio open .`, `dbus-send` to FileManager1). If the app doesn't build in WSL within the unit's first steps (missing GUI libraries), test the integration layer on its own (desktop entry, `xdg-mime` set and restore, FileManager1 registration) and mark the end-to-end `xdg-open .` "not driven".
- **macOS:** LaunchServices: make Disk Atlas the default handler for `public.folder` (`LSSetDefaultRoleHandlerForContentType`, or `NSWorkspace.setDefaultApplication(at:toOpenContentType:)` on macOS 12+), the Info.plist's `CFBundleDocumentTypes` for `public.folder` with `LSHandlerRank` `Alternate`, and restore Finder on off. **Verify first** (Apple's docs) whether `open .` honours a non-Finder folder handler; if it doesn't, say so in the row's help instead of promising it. Built from the docs, "not driven", a hand-check line.

Done when: Settings at 640 px and full width (screenshots); the accent pill keeps its size across 5 colours, blur stays (screenshot); the handler on and off in Windows and in WSL with the default restored.

## §8 Units A0 and Z

**A0, the Y3 writer designs (Opus planning session, not a lane unit).** Two files. `design/y3-ntfs-write.md` from `atlas-ntfs`, `x4-resident-media-ntfs.md` and the public NTFS documentation, to the §0.2 answers: the refusals (hibernated or Fast Startup, dirty bit, unclean `$LogFile`, locked BitLocker, mounted by the host), `$LogFile` kept consistent, `$MFT`/`$MFTMirr`/`$Bitmap`, index B+ trees, ADS, hard links, reparse points, LZNT1 and sparse, `$UsnJrnl`, 8.3 names, `$Secure`, streaming into allocated clusters with no temp files; verification by `chkdsk /scan` on a VHD and `ntfsfix -n` in WSL. `design/y3-apfs-write.md` from `atlas-apfs`, `m7-apfs.md` and Apple's APFS Reference: copy-on-write object writes, checkpoints, the space manager, the object map, the file system tree, snapshots, clones, compression, the sealed system volume (refuse), encryption (refuse or keybag), fusion; the verification plan without a Mac (Y3 needs one, or stays experimental). Julian starts it with Opus when he wants.

**Z, after all lanes.** As Y1's Z, plus: the docs site (`X:\Documents\Coding\Projects\Websites\Vite\disk-atlas-website`, read its `CLAUDE.md` first): the format support table and pages say what reads and what writes (HFS and HFS+ write behind Experimental; NTFS and APFS read, writers coming), a **preview** deploy, the link sent to Julian. Hand-check list `y2-progress/hand-check.md`.

## Changes during build

(One line each, with the unit.)
- H2: an HFS wrapper (HFS+ embedded in HFS) stays refused in both writers; refusing is how a write never crosses it.
- H2: catalog ids keep a 2^20 margin below `u32::MAX` (mount and every new id), so `kHFSCatalogNodeIDsReusedBit` is never set by us and a volume with it set is refused.
- H2: a partition map the reader could only partly use (damaged header copy, dropped entries) refuses every write to that disk (`write_guard::Layout::Damaged`); a backup GPT header with a good primary is never read or written.
- H2: replaying a journal that holds transactions before the first write is not built yet; the refusal "the journal needs replaying" stays (see `y2-progress/lane-h.md`).

- 2026-11-28, D1 (item 25, cause traced): every window's `Explorer` observes `SpringState`; the oldest window's observer took the fired target and then dropped it because its own window was not the active one, so the hovered window never opened the folder (outline flashed, nothing opened). Fixed by tagging the held target with its `WindowId` and taking only a window's own target (`state/spring.rs`, `views/explorer.rs`). Hold-on-a-tab to activate left to lane T (their files).
- B2: cause (read from the code, not traced live): the bar's kind split was cut from the search index only for `SourceKind::Host` sources (`ensure_kinds`); a Disks row is a `SourceKind::Volume` source that read `sizes.classes(id)` alone, which nothing fills while the index is Ready, so it sat at "Measuring…". Fix: a Volume source resolves to its host drive with `same_volume_drive` (V1's identity) and uses that drive's cut kinds; one measurement serves both entries.
- H3: `trash_dir(fs)` drops the spec's second `volume` argument (it had nothing to carry) and lives in `disk-atlas-lib` as `fs::bin` with `move_to_trash(fs, from, items)`; D2 calls both.
- H3 (guess): `.Trashes` is made root:wheel `d-wx-wx-wt` (mode 1333) and `<uid>` is `<uid>:staff` `drwx------`; the spec names the modes, not the owners or groups. `FileSystemWrite::create_dir_as` (a default method, `atlas-fs-core`) carries the owner; `atlas-hfsplus` implements it and keeps only the permission, sticky, setuid and setgid bits of the mode.
- H3: with no `.Trashes/<uid>` and no account owner found in `/Users` (owners 0 and 99 count as none: our own writer stamps 99), the bin is `.Trashes/501`.
- H3: a name clash in the bin is numbered before the extension, as Finder does (`report 2.txt`, `Folder 2`), after `check_name` says the name is taken (so HFS+ case folding and HFSX case sensitivity come from the volume). The spec's wording was " 2", " 3" without saying where.
- H3: classic HFS has no `.Trashes`: its bin is a root `Trash` folder when one exists, otherwise Delete says so and Shift+Delete stays. NTFS only chooses (newest `S-1-...` folder in an existing `$RECYCLE.BIN`); nothing makes a `$RECYCLE.BIN` before the Y3 writer.
- H3: Delete on a writable disk moves straight to the bin with no question (the volume's "Enable writing" already asked); it does not use the `confirm_recycle` setting. A phone or camera still asks.
- L1, item 19 (cause by reading the code, not traced live): four process-wide globals carried one window's live value to all: `sidebar::LiveWidth` (also never cleared after a drag), `pane_resize::LiveWidth`, `columns::Live` and `columns::Room`; and every `Listing`/`Search` read the hidden-item switches from `Settings`. All gone: each window owns an `Entity<WindowLayout>` (`state/window_layout.rs`), a change updates that window and is saved as the default for windows opened later. The audit table is in `y2-progress/lane-l.md`.
- L1: the Settings window's "Show hidden items" toggle now sets only the default for new windows (literal reading of the spec; open windows keep their own).
- L1: view mode and sort stay in each window's `ViewState`/`Listing`; Ctrl+1/Ctrl+2 and a folder sort write the default for new windows (`view.mode`, `sort.order`, hidden keys). The map and search-only sorts (relevance, folder) are never a default. Icon size has no state yet (no zoom feature), so nothing to move. The disk bar's header expansion is per window and never saved.
- T1, item 5 (cause by reading the layout code and the advisor's check, not traced at runtime, confirmed by screenshot: the plate now aligns with the tab): in `TabStrip::tab`, the hover layer and the `measure` canvas were `absolute().size_full()` with no inset inside a tab that has `pl(12)`. An inset-less absolute child starts at the content box, 12 px right of the tab's edge. The hover was clipped by the tab, so it looked shifted; the measured bounds also positioned the active plate 12 px right. Fix: both pinned with `top_0().left_0()`.
- B3: the spec's categories are the existing kinds (the index splits by file type); Caches and temp and the Recycle Bin are Suggestions rows, not bar segments (walked bytes subtracted from index kinds would double-count). Temp and caches go to the Recycle Bin in one call and the modal says the space returns when it is emptied; Disk Atlas's own caches and a bin purge are permanent and say so. A clean-up takes only entries older than 24 h, never Disk Atlas's own folders, never hidden or special entries on unix.

- U1 (item 29, Start with Windows): cause by reading the code, not a traced run: `set_resident_run` and the startup `migrate_legacy` wrote the real HKCU Run key from a scratch profile. Both now skip when `DISK_ATLAS_INSTANCE` is set (debug builds). `integration::is_enabled` still reads the real system state for the other toggles (shown as the system's, as the rows already say).
- U1 (item 15): the Experimental row's help names HFS and HFS+ literally because `writable_formats()` does not exist yet. H1: switch the help to it when the gate lands.
- U2 (item 12, pill, cause read from the code, not traced): the preview column had no width; the "Adjusted to stay readable" note (max 160 px) only existed for some colours, so when it appeared the column widened and the pill, stretching with it, changed size. Fix: a fixed 160 px column with the note always laid out (hidden by opacity when not needed).
- U2 (item 12, blur, cause read from the code; live trace not run): `fade_in` mixed from the veiled palette (glass alpha on `chrome` and `sheet`) toward the unveiled `data.colors`, so the alpha climbed toward opaque for 90 ms and hid the blur, then `settle` snapped it back. Fix: fade toward `shown_colors`. Also (guess, harmless) `set_background_appearance` is now called only when the material changes.
- U2: hover tween helper is `components/hover_tween.rs` (`hover_tween(element, name, index, rest, over, window, cx)`); first user is the Settings section list. Lane T: use it for tabs once this is on `dev`.
- D3 (item 24): a name clash between a file and a folder is never Replace: the incoming item arrives beside it as `x (2)`, since replacing would bin a whole folder (or put a folder over a file). Windows refuses this case; we keep both instead, losing nothing. Continue in step 2 waits for at least one tick (a guess at Windows' behaviour, to confirm). Thumbnails in the grid are deferred: the explorer's Thumbnails `want` replaces queued wants, so sharing it needs its own care. A Replace bins the old file only after the last cancel check before the copy.
- H4: new shared interface `FileSystemWrite::batch` in `atlas-fs-core` (default: the closure runs on the writer as it is); HFS+ defers the commit of creations inside a batch (256 creations, a quarter of the journal room, a flush before files of 32 MiB or more, and at every non-creation call). The paste (`HfsWriter::copy_in`) uses it: 2,000 small files 11.9 s -> 0.46 s. A paste shows new items in the listing in steps of up to 256, not one by one.
- U3 (item 14, cause traced live in the registry, Windows): the row existed since V3 but Julian's build predates it, and its label and words never said `ii .`, `open` or "default file manager" (renamed to "Use Disk Atlas as the default file manager", help names the commands, search words added). Separately V3's handler never ran for a default-verb open: HKLM's `Directory\shell` default is `none`, so `ii .`, `Start-Process` and `start` resolve through `Folder\shell\open`, whose system `DelegateExecute` shows through the HKCR merge and beats our command; only an explicit `open` verb reached it (marker command, fresh pwsh). Fix: the toggle also writes `open` as the default value of HKCU `Directory\shell` and `Drive\shell` (undone with the rest; Recycle Bin, This PC, Control Panel stay with Explorer, not Directory class). A record saved by V3 is extended with the new values on the next turn-on (`extend_record`), or turning off would leave them behind.
- L2, item 21 (cause read from the code, not traced live): four things combined. `resizable` put the handle on a column's left edge, so the divider you grabbed resized the column to its right; `follow` inverted the direction (`width - dx`); Name was `flex_1` and took every change; and X4's squeeze (`fitted`/`widest`/`Room`) re-fitted every column into the row, while Kind's right edge had no handle at all. Now Explorer's model: every column has its own width (Name and Folder too, new keys `columns.<kind>.name`/`.folder`), the handle is on the right edge, only that column changes, the ones after it keep their widths and move, and the list scrolls sideways (`ListHorizontalSizingBehavior::Unconstrained`, the header follows the list's x offset). X4's squeeze, `Room` and the row probes are gone.
- L2: the column minimum is a flat 40 px (`MIN_WIDTH`, was 48); the "header text's ellipsis width" is (guess) under 40 px for every header label, so it was not measured. Name's default is 320 px, Folder's 280 px (they filled the rest before); a double click on Name adds the icon and gaps to the text width.
- L3, item 7 (cause by git history): X9 B2 (33223c5) removed the breadcrumb's click-to-edit on purpose, so the empty space could start a window drag. Now `Breadcrumb::on_edit` fires on a click of the bar only when the press did not become a window drag (the drag clears `press`); chevrons, padding, empty space and the current folder edit, a clickable segment and the fold button keep their own click. Not driven.
- L3, item 26 (cause read from the code, not traced live): results are a snapshot of the index, and the index refreshes every 10 s to 2 min (`refresh_every`), so a deleted hit stayed until then. Fix differs from the spec's wording: the explorer takes the deleted hits out where the operation ends (`OpOutcome.gone`, `Listing::drop_hits`, `ListingEvent::HitsDeleted` so Search's narrowing base loses them too), not through the watcher event. Recycle and Shift+Delete only; a rename or move in results still waits for the index.
- L3, item 22: the F11 / Ctrl+Cmd+F binding already existed, hard-coded since R5; it is now the rebindable command `quick_look_fullscreen` (new `Scope::QuickLook`), so it shows in Settings → Keyboard. With the Mac preset on Windows it reads Win+Ctrl+F.
