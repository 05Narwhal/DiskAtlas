# Lane Q progress

## Q1 (2026-12-15)

**Done**
- Folders first is a sort option, off by default: `SortSpec.folders_first` (`state/order.rs`), "Folders first" item in the Sort menu (`SortFoldersFirst` action), saved with the sort in `sort.order` (`name asc folders`). Search results follow it: `atlas`'s `order_hits` got a `folders_first` parameter (`lib/src/search/order.rs`). Type-to-select's binary search (`find_prefix_by_name`) takes one run when folders are mixed.
- Header separators: a hairline at rest in every column handle, a stronger band on hover, resize cursor kept (`components/file_row.rs`). Only the header row is touched, so U3 rebases cleanly.
- Operations setting `transfers_view` (Browsing section): "Bottom bar" (default) or "Transfers window". Bar mode never opens the window by itself (new `TransfersEvent::Busy`); the bar's words still open it on click. Window mode hides the bar's running line.
- Settings section layout: the `Copying` section is merged into Browsing in the UI, so new toggles go in Browsing (`views/settings.rs`).

**Checks**: `cargo test -p disk-atlas --bin disk-atlas` 1492 passed; `search::order` tests passed; clippy `-D warnings` on both crates clean; fmt clean. New tests: mixed default sort, saved folders-first, mixed prefix search, menu items.
**Screenshots** (scratch profile `X:\disk-atlas-testing\profiles\y5-q`, `X:\disk-atlas-testing\y5-q\s1-s3.png`): dark only; mixed order, the Sort menu and Folders first on checked. Not done: light shots, the Settings row and the Transfers window mode, a window-mode copy.

**Verified in this session after the first hand-off** (scratch profile, pid-targeted, shots in `X:\disk-atlas-testing\y5-q\`): light theme (`l1`-`l3`: mixed order, Sort menu with Folders first, folders-first list, hairlines visible between header cells); Settings > Files and folders shows "Show copies and moves" with Bottom bar / Transfers window (`l8`); window mode: a 2.8 GB copy opened the Transfers window by itself and the bar stayed out of the way (`w7`); bar mode: the same copy shows "Copying 1 item · 2.6 GB · Cancel" in the bottom bar and no window (`b2`). After the rebase onto S1: `cargo test -p disk-atlas --bin disk-atlas` 1503 passed, 2 failed in the parallel run (`watchdog::...a_scope_names_the_work_and_gives_the_outer_one_back`, `state::sizes::...a_file_created_outside_appears_and_the_selection_stays`); both pass when run alone; app clippy and fmt clean.

**Open.**
- unverified: `watchdog::tests::a_scope_names_the_work_and_gives_the_outer_one_back` fails in the full parallel test run and passes alone (S1's code, shared global state) -> S
- unverified: `state::sizes::tests::live::a_file_created_outside_appears_and_the_selection_stays` fails once in the full run and passes alone (file watcher timing, not touched by Q1) -> lead
- missing: `cargo clippy -p disk-atlas-lib --all-targets -D warnings` is red on `crates/lib/src/fs/capabilities.rs:265` (collapsible `if`, lane A's A1 code, not Q1's) -> A
- missing: the Rules name `DISK_ATLAS_INSTANCE` for scratch profiles but the app does not read it (I set APPDATA and LOCALAPPDATA instead) -> lead

## Q2 (2026-12-15)

**Done**
- Name bar (`components/name_bar.rs`, `state/name_match.rs`): one bar for two modes, opened from the list without taking focus (arrows keep moving through the rows). **Filter this folder** (Ctrl+Shift+F) narrows the folder in place as you type through `Rule.filter` in the listing's visibility rule, so filtered rows are not "hidden" (status bar counts, reveal unaffected); the bar shows "98 of 123"; Esc clears the text and closes; "No names match" empty state. **Select by pattern** (Ctrl+Shift+S): `*` and `?` wildcards match the whole name, plain text is a case-blind substring; Enter selects the matches. **Invert selection** (Ctrl+Shift+A). "Select all of this kind" already existed (context menu).
- All three are in the command registry (`state/keybinds.rs`, so rebinding and the shortcut list pick them up) and in the toolbar's More menu. The bar closes on leaving the folder.
- The pattern matcher is iterative with backtracking only to the last `*` (linear on hostile patterns; test `a_hostile_pattern_stays_linear`).

**Checks**: fmt clean; `cargo clippy -p disk-atlas --all-targets -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas` 1509 passed, 2 failed in the parallel run (`watchdog::...a_scope_names_the_work_and_gives_the_outer_one_back`, known; `media::player::...a_junk_file_ends_at_once_instead_of_hanging`, load-timing); both pass alone. New tests: matcher (substring, wildcards, hostile pattern), `Selection::invert`.
**Screenshots**: one light shot of the filter bar open on the scratch profile (`X:\disk-atlas-testing\y5-q\q2-l1.png`: Filter chip, field, "98 of 123", "Esc to clear"). The typed-text, select-by-pattern and dark shots could not be taken: lane S's Quick Look window held the foreground and the screenshot tool sends keys to the foreground window, so I stopped driving input.

**Open.**
- unverified: filter with typed text, select by pattern result and the dark theme of the name bar, by screenshot -> lead (run when no other lane window is in the foreground)
- unverified: `watchdog::tests::a_scope_names_the_work_and_gives_the_outer_one_back` and `media::player::tests::a_junk_file_ends_at_once_instead_of_hanging` fail in the full parallel run, pass alone -> S
