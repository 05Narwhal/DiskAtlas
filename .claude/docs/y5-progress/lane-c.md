# Lane C: test-pipe gaps and exploratory testing of what T1/T2 did not reach

Added while the plan ran; the plan has no section for it. Branch `y5-c-testing`.

## C1 (2026-12-23)

**Done.** All on `dev`. Bug reports with steps and shots are in `X:\disk-atlas-testing\bugs\`.

Test pipe (`test-driver` builds only):
- The T2 gaps (`de4cdd23`, `9538d6c3`, `a71b040a`): every window is cloaked and opens hidden, Quick Look keeps its size when opened again, rename without input is refused, no drive is indexed under a test root, a command does not move focus.
- The storage page no longer measures drives in a confined instance (`56dfc864`).
- A confined instance starts in its test folder and walks nothing outside it (`a747fb3e`). Before, the window opened at the real Home and four folder-size threads walked the whole profile (105 CPU seconds in 32 s; 0 after). Names and sizes were read and kept in scratch profiles; nothing was written. The same commit: a folder inside an unindexed drive stands alone, so a search in it answers.

App, found by testing:
- Quick Look at its narrowest keeps room for the name and type (`a9dfc213`; Julian: "Give name the room").
- Settings shows a setting's whole help text (`6b7fb6e0`); About no longer says the app never writes to a disk it reads (`f86da280`, Julian's sentence; its search test in `6741b0fa`, so `dev` had that one failing test in between).
- Properties of a folder on this computer and of several items shows Size and Contains (`37c225c1`; Julian: "Add Size and Contains now"). Junctions are not followed; nothing is asked when "Measure folders" is off.
- The space map of a folder where nothing takes space says so (`65ef87f7`).
- A volume that cannot be read no longer shows "Indexing…" for ever (`c4990592`).
- An empty partition is not called a format with no reader, and a folder holding only hidden items no longer says nothing is stored (`3379913b`).
- The name editor stays on its own item when another program changes the folder, and closes when the item is gone (`d7d7adf1`). Before, it was drawn over another file's row.

Looked at, with no further fault found: preview of about 50 fixture files (dark and light), the ten Settings pages (dark, light, minimum size), the space map, eight HFS+ and hostile or unreadable images, search inside images, new folder, new text file, duplicate, Recycle Bin, undo and redo in a scratch folder (a junction loop, a read-only file and non-ASCII names included).

Fix now (the manager, after the first hand-off; Julian's answers in brackets):
- A copy or duplicate says which links it left out: "Duplicate. 1 link not copied" (Julian). A link picked by itself is no longer reported as copied and no longer replaces or merges into its namesake. A duplicate selects its copy.
- "Calculate size" on the row menu of folders where sizes are off (the design's folder command; Julian: "Build it in this plan"). It measures the selected folders only. Properties reads what was calculated and says how hard links are counted.
- Removable drives are no longer measured while "Network and removable drives" is off (Julian: "Fix: removable drives are not measured while the setting is off"). Found while building the command: only network drives were left out.
- A confined instance leaves the real Temp folders and Recycle Bin unread; the Quick Look type line ends in an ellipsis; a name editor closed by a refresh drops the emoji button's hover.
- The space map's "Nothing in this folder takes up space." stays (Julian: "Keep it").
- Where sizes are off, the space map was blank; opening it now measures the folder shown (Julian: "Measure the folder shown when the space map is opened (no new words)"). A request made while the drive is still being probed is no longer dropped.

**Checks**: fmt clean; clippy `-D warnings` clean for the app (all features and none) and the engine; all 1621 app tests passed after the rebase on `dev` (the size and Properties tests again after the last fix), as did the engine's `io::device` and `sizes`; `tools/test-pipe/smoke.ps1` passed on the final build. After the space map change: clippy again, and the size, map, Properties, listing, menu and pipe tests. The whole workspace test run was not made (low memory).

- note: the test images are deleted; `X:\disk-atlas-testing\y5-c\make-images.py` rebuilds them from `X:\disk-atlas-testing\images\hfs`. The other fixtures are gone; `preview-pass.ps1` and `narrow.ps1` need new ones.
- note: the write tests used the real Recycle Bin of `X:`; a few small scratch files of theirs may still be in it. Nothing was emptied.
- note: dev builds show "the disk helper is not next to the app" in the sidebar; expected.

**Open.**
- missing: Properties of a host folder has no "What is inside" (Julian chose Size and Contains only) -> Julian e12231912163eb
- unverified: the name editor following its item was driven in the list of a host folder only, not the grid, search results or a written volume -> Z
- unverified: "Calculate size" was run through a temporary keyboard command, not picked from the row menu (the test pipe opens no menus), and not on a network or removable drive -> Z
- unverified: the space map measuring its folder where sizes are off was tried with the setting off on a fixed drive only, not on a network or removable drive -> Z
- unverified: the removable-drive check was tried against this computer's drives only (two internal NVMe, a USB card reader), not on Linux or macOS -> Z

NEXT: none (LANE-DONE)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
