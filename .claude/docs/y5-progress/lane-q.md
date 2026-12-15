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
- Name bar (`components/name_bar.rs`, `state/name_match.rs`): one bar for two modes, opened from the list without taking focus (arrows keep moving through the rows). **Filter this folder** (Ctrl+Shift+F) narrows the folder in place as you type through `Rule.filter` in the listing's visibility rule, so filtered rows are not "hidden" (status bar counts, reveal unaffected); the bar shows "98 of 123"; Esc clears the text and closes; "No names match" empty state. **Select by pattern** (Ctrl+Shift+S): `*` and `?` wildcards match the whole name, plain text is a case-blind substring; Enter selects the matches. **Invert selection** (Ctrl+Alt+I; Ctrl+Shift+A is a Windows global hotkey for some shortcuts). "Select all of this kind" already existed (context menu).
- All three are in the command registry (`state/keybinds.rs`, so rebinding and the shortcut list pick them up) and in the toolbar's More menu. The bar closes on leaving the folder.
- The pattern matcher is iterative with backtracking only to the last `*` (linear on hostile patterns; test `a_hostile_pattern_stays_linear`).

**Checks**: fmt clean; `cargo clippy -p disk-atlas --all-targets -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas` 1513 passed, 0 failed. New tests: matcher (substring, wildcards, hostile pattern), `Selection::invert`.
**Fixed after the first hand-off**: (1) Invert selection was bound to Ctrl+Shift+A, which Windows takes as a global hotkey for some shortcuts (a "Missing Shortcut" dialog opened); it is now Ctrl+Alt+I. (2) `watchdog` keeps its "what is the UI thread doing" label per thread under `cfg(test)` only, so scope tests no longer see other tests' render scopes (the failure was a cross-test race on a global, test-only). (3) The player tests' 10 s wait is 60 s: the junk-file test failed in the full run under load from other lanes and passes alone in 0.2 s. The clipboard virtual-files test failed once in one full run (system clipboard shared with other programs) and passed on every other run.
**Screenshots** (scratch profile, by pid, `X:\disk-atlas-testing\y5-q\`): light: filter with "char" narrowing 8 rows to 3 and "3 of 8" (`q2-b1`), select by pattern "txt" then Enter selecting Bravo.txt and Delta.txt (`q2-b3`); dark: filter (`q2-d1`), select by pattern then invert selecting the other six (`q2-d4`). The shot tool's `type` command does not reach the bar (it sends Unicode packets without a key_char), so text was sent with `key`; this is the tool's limit, not the bar's.

**Wildcards verified** (dark, `X:\disk-atlas-testing\y5-q\q2-w0`/`w1`, `x0`/`x1`): `*txt` selects the two .txt files; `?elta*` selects only Delta.txt. `tools/screenshot/shot.ps1` gained `Slash` and `Period` keys to send `?` and `.`.

**Open.** none

## Q3 (2026-12-15)

**Done**
- **Command palette** (Ctrl+Shift+P, `components/palette.rs`, `state/palette.rs`): every command of the registry with its group and shortcut, fuzzy search (in-order letters, word starts and runs score higher, a contiguous run beats scattered letters: "enc" puts "Go to the enclosing folder" first), recent commands first (saved as `palette.recent`, 8 kept), Enter runs the command in place by giving the focus back to where it was and dispatching its action; Esc closes; it stays out of the way while a name is being renamed or in the picker. Commands that exist only as menu items got registry entries (`open_terminal`, `new_text_file`, `command_palette`).
- **Open terminal here** (Ctrl+Shift+T, context menu already had it): Windows Terminal (`wt.exe`, found even though it is an app execution alias, `;` in the folder escaped), else PowerShell; macOS Terminal; Linux `$TERMINAL`, then the desktop's own terminal from `XDG_CURRENT_DESKTOP`, then the generic ones. On a non-host folder a notice says why nothing opened.

**Checks**: fmt clean; clippy `-D warnings` clean for the app; `cargo test -p disk-atlas --bin disk-atlas` 1521 passed. New tests: matcher order and hostile query (100k chars), recent list, contiguous ranking, terminal choice per desktop, `;` escaping.
**Screenshots** (scratch profile, by pid, `X:\disk-atlas-testing\y5-q\q3-*.png`): light: palette with recents (`q3-a1`), fuzzy "te" (`q3-a2`), "enc" ranking after the fix (`q3-d1`), "Edit the path" run from the palette puts the path field in edit (`q3-f1`); dark: empty palette with recents (`q3-g1`), "set" (`q3-g2`).

**Verified after the hand-off** (scratch profile, pid-targeted, `X:\disk-atlas-testing\y5-q\q3-t0` to `t6`): Open terminal here opens a real Windows Terminal window in the folder, both from the palette (Enter on "Open a terminal here": a new `OpenConsole.exe` and a window titled `pwsh :: termprobe_9137`) and from Ctrl+Shift+T on the list (a new `OpenConsole.exe`); Select all run from the palette (Enter) changes "1 selected" to "2 selected" with both rows highlighted (`q3-t4`, `q3-t5`), so a list command gets the list's focus back.

**Open.** none

## Q4 (2026-12-15)

**Done**
- **Name rules** (`crates/lib/src/fs/name_rules.rs`): one table with a rule for every writable format (classic HFS, HFS+/HFSX, APFS, NTFS, exFAT, FAT, ext, XFS, Btrfs, F2FS, SquashFS, cramfs, UDF, littlefs, AFFS), read from each writer's own `check_name`/`valid_name` (limits in the unit the format counts: bytes, UTF-16 units, UDF CS0 bytes; MacRoman and Latin-1 repertoires; Windows-forbidden characters; trailing dot/space). `check` names the problem in a sentence ("😀 has no place in classic HFS names, which are Mac OS Roman text."), `suggest` makes a name that fits (unrepresentable grapheme becomes `_`, cut by grapheme before the extension, never through an emoji). Test: every row of `writable_formats()` has a rule. This is the carried item "name rules for every format but HFS, HFS+, NTFS, exFAT and FAT": **done in the app's lib, not in each crate's `CAPABILITIES`** (Rules: Q never edits another lane's writer crate).
- The writer's `check_name` stays the gate. `HfsWriter::check_name` (rename, New folder) now returns the rule's sentence when the writer says `InvalidName` and the format has a rule; `write_error_text` shows an `InvalidName` reason as it is.
- **Copy asks**: before a copy onto a volume starts, `refused_names` walks the sources (off the UI thread, same bounds as the copy), asks the writer which names it refuses, and the explorer asks once: **Rename** (the suggested names, made free) / **Skip** (as before) / **Cancel** (`views/explorer.rs` `copy_to_device`, `ask_about_names`; `state/portable.rs` `names_prompt`; `Work::CopyIn.renames`; `HfsWriter::copy_in_renamed`). Test: refused name found, rename copied under the new name.
- **Graphemes**: the rename field's caret, Backspace, Delete, arrows and pointer presses move by grapheme (`state/rename.rs`, `unicode-segmentation`, already in the lock through GPUI, MIT OR Apache-2.0, added under rule 7). Sorting: a keycap (`1️⃣`) is one token, not a number, and the order stays total (`state/order.rs`; test with a hostile 50k-keycap name and all-pairs antisymmetry).
- **Emoji**: Win+. keeps working (GPUI's WM_CHAR code joins surrogate pairs into `key_char`, which the rename field already inserts; read in `gpui-0.2.2/src/platform/windows/events.rs`, not driven for real: no way to open the system panel from a synthetic input). Added an emoji row shown while a name is typed in Rename and New folder (New folder goes straight into rename): 41 everyday emoji, wraps, a press on it does not end the rename (`components/emoji_bar.rs`).

**Checks**: fmt clean; `cargo clippy -p disk-atlas --all-targets -D warnings` clean; `cargo clippy -p disk-atlas-lib --lib -D warnings` clean; `name_rules` tests 6 passed; new app tests: grapheme caret, emoji sort, emoji bar choice, refused names + rename copy. `cargo test -p disk-atlas --bin disk-atlas` 1525 passed, 0 failed.
**Screenshots** (scratch profile, by pid, `X:\disk-atlas-testing\y5-q\`): dark `q4-b1` (rename with the bar), `q4-c1` (🎉🔥 inserted by clicking, field shows them), `q4-c2`; light `q4-l1` (❤️ inserted). The renamed file really became `🎉🔥.txt` on disk (listed with Get-ChildItem), then renamed back. Not done: a screenshot of the Rename / Skip / Cancel question (needs a writable volume with a refused name; the system prompt is a native dialog), and a run against a real classic HFS image.
**Not measured**: the sort change adds one byte check on the digit path; no benchmark.

**Open.**
- missing: the name rules live in `disk-atlas-lib` (`fs/name_rules.rs`), not in each crate's `CAPABILITIES` (`NameRule` is prose and not checkable); moving them there with a checkable `NameRule` is a change to `atlas-fs-core`'s capability type -> A
- unverified: limits that depend on the volume are the common case (FAT without long names takes 8.3 only; littlefs's `name_max`; AFFS long-name volumes hold 107 bytes, not 30) and the table says so in its `note` but checks the common one; the writer's own `check_name` still refuses the rest -> N/M/L owners, or A
- unverified: the writers' own acceptance of emoji was not differentially tested per format (the names_rules tests check the table, `check_name` on a real volume was exercised only through the mock) -> A2's harness
- missing: ISO 9660 has no writer, so no rule row; a burn names files through atlas-optical -> R/M if it ever writes
- missing: `cargo clippy -p disk-atlas-lib --all-targets` still fails on `fs/capabilities.rs:264` (collapsible `if`, A1's test code, listed in Q1) -> A
- missing: names that the host walk already leaves out (not UTF-8, device-reserved) are counted as skipped by the copy but not offered a rename -> lead
