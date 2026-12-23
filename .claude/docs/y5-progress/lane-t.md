# Lane T: tester — unit T1 progress

## Unit T1

### Build

- SHA: `9321704b2e73`
- cargo build -p disk-atlas --features test-driver --bin disk-atlas succeeded (89 MB debug binary)
- Git status at start: M tools/lanes-next/* (from Qwen session), M tools/astera/*, M tools/y5/*, ?? qwen-settings.json — none touched by tester

### T1: run summary

14/15 checks passed. 0 bugs filed. 1 blocked item.

| # | Task | Result |
|---|------|--------|
| 1 | smoke.ps1 unchanged | PASS (6/6 internal checks) |
| 2a | 3-file folder, rows=3 | PASS |
| 2b | 0-file folder, rows=0 | PASS |
| 2c | 10,000-file folder, rows=10000 | PASS |
| 2d | select by name (beta.txt) | PASS |
| 2e | select by path (alpha.txt) | PASS |
| 2f | command select_all, selected_count=3 | PASS |
| 3a | search beta -> rows=1, in_results=true | PASS |
| 3b | search zzznonexist -> rows=0, in_results=true | PASS |
| 3c | search empty -> returns all 3 rows | PASS |
| 4 | open_image VHD | **BLOCKED** — New-VHD and diskpart require elevation; admin runner not available to tester script |
| 5 | shots (5 PNGs, 179–267 KB each) | PASS — all valid PNGs |
| 6a | odd names (spaces, trailing dot, unicode, 255-char) open | PASS |
| 6b | select by name with spaces | PASS |

Shots under `X:\disk-atlas-testing\bugs\shots\`:
- t1-3folder.png (183 KB)
- t1-emptyfolder.png (179 KB)
- t1-manyfolder.png (267 KB)
- t1-search.png (190 KB)
- t1-oddn.png (215 KB)

### Needs a human pass

- Disk image open: requires creating a VHD on disk — elevation needed.
- Drag-and-drop, hover, native dialogs: out of scope for the pipe.
- Keyboard shortcuts beyond select_all: not tested.
- Quick Look / preview: not tested.
- Multi-window / tab behavior: not tested.
- Real input (IME, context menu): out of scope.

### Open

**Open.** none

## Hand-off

NEXT: T2 (disk image + any follow-up from T1 results)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium

## Unit T2 (2026-12-23, last unit of the lane)

Build: dev at c14cadc5 (dev moved while it built), debug, `--features test-driver`. Every run cloaked, scratch
APPDATA/LOCALAPPDATA, copies of the fixtures. No source file changed, no elevated job needed.

| Item | Result |
|---|---|
| open_image: 11 HFS / HFS+ / HFSX fixtures | PASS (rows and names shown; 3 of them compared with `atlas_check` entry counts) |
| open_image: empty, random, text, truncated files | PASS, no crash (an unreadable state each) |
| open_image: BitLocker VHD | PASS (asks for the password; not unlocked) |
| Write commands on an image | PASS (refused by the pipe); no image changed (SHA-256 before and after) |
| Search inside an image | BUG, waits for the drive scan |
| select_all, invert_selection, toggle_hidden, toggle_details, refresh | PASS |
| quick_look on .txt and .md (open, close) | PASS by state; the window's own picture was not checked |
| show_list, show_icons, show_columns, show_space_map | PASS (commands after the space map are lost, see pipe gaps) |
| command_palette, filter_folder, select_by_pattern, edit_path | palette open and close PASS; the other three accepted, state cannot show their input |
| new_tab, previous_tab, next_tab, tab_1, tab_last, close_tab, go_back, go_forward, go_up | PASS |
| new_window and a second launch with --new-window | BUG, the app hangs |

Bug reports in `X:\disk-atlas-testing\bugs\`:
- `2026-12-23-new-window-hangs-app.md` (high)
- `2026-12-23-unlock-sheet-stays-over-other-places.md` (medium)
- `2026-12-23-image-search-waits-for-drive-scan.md` (medium)

Test-pipe gaps (not product bugs):
- Only main windows are cloaked. Quick Look opens its own window, so it likely showed on Julian's screen
  briefly (twice, about 1.5 s each). Settings and Properties were left out for this reason.
- `command` always focuses the file list, so in the space map view every command is silently lost.
- `DISK_ATLAS_TEST_ROOT` does not stop the instance from indexing the real drives: it scanned C: (8.5 million
  entries, 815 MB) into the scratch LOCALAPPDATA. The scratch folders were deleted afterwards.
- `rename` is not in the refused write commands (nothing was renamed; it has no input through the pipe).

Minor wording, not filed: an empty image file says "Disk Atlas cannot read Empty yet".

Needs a human pass: the unlock sheet with real mouse clicks; the new-window hang on the installed release
build; drag and drop, hover, native dialogs, IME, context menus; Quick Look's picture.

The T1 notes (keyboard shortcuts, Quick Look, tabs and windows) are covered above; real key presses remain a
human pass.

### Open

**Open.** none

## Hand-off

NEXT: none (LANE-DONE). The manager triages the three bug reports and the pipe gaps into briefs.
## Unit T3 (2026-12-23): new-window hang, several windows and instances

Narrowed by the manager to the new-window hang, testing with several windows and several instances (with fixes for
what it finds), and T1's follow-ups. Branch `y5-t-tester`.

### Fixed

| Bug | Root cause | Test |
|---|---|---|
| Opening a second window hangs the app (`bugs\2026-12-23-new-window-hangs-app.md`, release affected) | Each window saves its own `start.tabs`; every settings write made `IndexStore` emit `Changed`; each window's search passed it on and saved its tabs again. Two different lists never settle, so one effect flush never ends. Now only the window in use saves `start.last` / `start.tabs`, a search change redraws the strip without saving, and the picker saves neither | `app::two_windows::two_windows_on_two_folders_settle_and_the_one_in_use_is_saved` |
| The picker a program opens (a second process) undid settings the app had saved since the picker started | Every process rewrote the whole file from the copy it read at start, through one `settings.tmp`. A write now reads the file again, rewrites only the keys this process changed, and uses a temporary file named for the process | `state::settings::tests::two_processes_on_one_file_keep_each_others_changes` |

Both tests fail with their fix switched off. The two new-window repros (the command and a second launch) answer
with the fix.

### Tested, no bug

Debug build with the test pipe; every instance cloaked, tagged, with scratch APPDATA / LOCALAPPDATA / test root.

- Seeded random runs over up to 6 windows (open, launches, tabs, views, images, search; one with the space map,
  one with indexing on): settings not rewritten while idle, the pipe always answered.
- Restart with `start_at = last_place`: the tabs of the window used last come back.
- Three processes launched at the same moment with one tag, four times: one is left, with one window.
- Four separate instances at once: each shows its own folder.
- `--new-window <path>`, closing windows down to one, `toggle_hidden` (per window by design).
- T1's follow-ups: tabs and several windows are covered here; key presses and Quick Look's picture stay a human
  pass (T2 says why).

Logged, not filed: `gpui ... window.rs:704 ... The operation completed successfully` (GPUI's `activate` on a
window that cannot take the foreground) and, once in one run, three `RefCell already borrowed` lines from GPUI's
frame callback. Neither changed what the app did.

Note for test scripts: the scratch settings file is `<APPDATA>\DiskAtlas\settings` on Windows. An instance with
two windows and every core busy is usually `folder_sizes` or the space map measuring, not a loop: compare the
settings file's write time across a few idle seconds.

### Open

**Open.**

- Found by reading, not reproduced: the search index, its metadata, its dictionaries and the saved folder sizes
  each go through one fixed `.tmp` name, so the app and a picker process saving the same volume at once can mix
  their bytes, and the index file has no checksum (`state/search.rs` `save_to_cache`, `save_meta`,
  `state/saved_sizes.rs`). A name per process also needs the pruning of temporary files a killed process left.
  Not changed here because lane B was working in that area.
- List settings (`history.folders`, `pinned`, `recent_image`) are still replaced as a whole by the process that
  writes them last, and a running process does not read another's changes until it restarts.
- Two processes writing the settings within the same few milliseconds can still lose one of the two changes
  (no lock file).
- Windows are never activated while cloaked, so "closing the window in use hands `start.tabs` to the next one"
  was not exercised.

## Hand-off

NEXT: none (LANE-DONE).
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
