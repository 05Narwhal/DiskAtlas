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

**Checks**: fmt clean; clippy `-D warnings` clean for the app, with all features and with none; 329 focused tests passed (`test_pipe`, `state::{sources,index_store,sizes,properties,facts,listing}`, `views::{space_map,explorer,settings,preview}`, `components::storage_bar`); `tools/test-pipe/smoke.ps1` passed. The whole workspace test run was not made (low memory).

**Open.**
- missing: Duplicate and copy leave symlinks and junctions out without saying so (intended in `ops/mod.rs`; no message). Report `2026-12-23-duplicate-leaves-links-out-silently.md`; the wording is Julian's -> Z
- missing: after Duplicate the original stays selected, not the new copy -> Z
- missing: Properties of a host folder has no "What is inside" and no hard-link note (Julian chose Size and Contains); no Size when measuring is off or the folder is on a network -> Z
- unverified: the name editor following its item was driven in the list of a host folder only, not the grid, search results or a written volume -> Z
- missing: a confined instance still reads the Temp and Recycle Bin sizes for the storage page's cards (reads only) -> Z
- missing: the Quick Look header's type line is cut without an ellipsis at some widths -> Z
- unverified: new wording Julian has not seen: the space map's "There is no map" / "Nothing in this folder takes up space." -> Z
- missing: an editor closed by `follow_rename` leaves `emoji_hover` set, as a folder change already did -> Z
- note: the test images are deleted; `X:\disk-atlas-testing\y5-c\make-images.py` rebuilds them from `X:\disk-atlas-testing\images\hfs`. The other fixtures are gone; `preview-pass.ps1` and `narrow.ps1` need new ones.
- note: the write tests used the real Recycle Bin of `X:`; a few small scratch files of theirs may still be in it. Nothing was emptied.
- note: dev builds show "the disk helper is not next to the app" in the sidebar; expected.

NEXT: none (LANE-DONE)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
