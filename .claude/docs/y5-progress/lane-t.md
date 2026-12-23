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

The first hand-off said only the window in use saves its tabs. The committed hang fix lacked that guard (the hang
itself was fixed by the other half of it), and the test did not look at a window behind. The manager's "Fix now"
round adds the guard, with a check that fails without it.

### Fixed

| Bug | Root cause and fix | Test |
|---|---|---|
| Opening a second window hangs the app (`bugs\2026-12-23-new-window-hangs-app.md`, release affected) | Each window saved its own `start.tabs`; every settings write made `IndexStore` emit `Changed`; each window's search passed it on and saved its tabs again, so one effect flush never ended. A search change now redraws the strip without saving, and only the window in use saves | `app::two_windows` |
| A window behind, and the file picker, wrote the saved place and tabs | No guard in `save_session_tabs` | `app::two_windows` |
| Closing the window in use left its tabs saved | Nothing saved when it closed. The window that takes its place now saves | `app::two_windows`, and driven in the running app |
| A second process (the picker a program opens) undid settings the app had saved | Each process rewrote the whole file from the copy it read at start. A write reads the file again and rewrites only the changed keys, under `settings.lock` | `state::settings::tests` (`two_processes_…`, `a_write_waits_…`) |
| A list setting (pins, history, recent images) was replaced by the last writer | Same cause. A list another process changed is merged; a history line is matched by its path | `two_processes_that_change_one_list_keep_both_changes` |
| A label set in one process was removed by a save from the other | The labels file was written whole. A save puts this process's changed paths on the file as it is, under `labels.lock` | `state::labels::tests::two_processes_saving_one_labels_file_keep_each_others_labels` |
| Two processes saving one file could mix their bytes (search index, metadata, dictionaries, saved folder sizes, labels, storage result, settings) | One fixed `.tmp` name. `state/temp_file.rs` names it per process and save, and removes those a stopped process left after a day | `state::temp_file::tests` |

### Tested, no bug

Debug build with the test pipe; every instance cloaked, tagged, with scratch APPDATA / LOCALAPPDATA / test root.

- Seeded random runs over up to 6 windows (open, launches, tabs, views, images, search; one with the space map,
  one with indexing on): settings not rewritten while idle, the pipe always answered.
- Restart with `start_at = last_place`: the tabs of the window used last come back.
- Three processes launched at the same moment with one tag, four times: one is left, with one window.
- Four separate instances at once: each shows its own folder.
- `--new-window <path>`, closing windows down to one, `toggle_hidden` (per window by design).
- T1's follow-ups: tabs and several windows are covered here.

Logged, no effect on what the app did: GPUI's `window.rs:704 ... The operation completed successfully` (its
`activate` on a window that cannot take the foreground) and, once in one run, three `RefCell already borrowed` lines
from its frame callback.

Note for test scripts: the scratch settings file is `<APPDATA>\DiskAtlas\settings` on Windows. An instance with
two windows and every core busy is usually `folder_sizes` or the space map measuring, not a loop: compare the
settings file's write time across a few idle seconds.

### Open

**Open.**
- unverified: real key presses and Quick Look's own picture, T1's follow-ups that the test pipe cannot drive -> hand-check

## Hand-off

NEXT: none (LANE-DONE).
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
