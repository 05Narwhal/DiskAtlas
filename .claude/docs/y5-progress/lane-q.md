# Lane Q progress

## Q1 (2026-12-15)

**Done**
- Folders first is a sort option, off by default: `SortSpec.folders_first` (`state/order.rs`), "Folders first" item in the Sort menu (`SortFoldersFirst` action), saved with the sort in `sort.order` (`name asc folders`). Search results follow it: `atlas`'s `order_hits` got a `folders_first` parameter (`lib/src/search/order.rs`). Type-to-select's binary search (`find_prefix_by_name`) takes one run when folders are mixed.
- Header separators: a hairline at rest in every column handle, a stronger band on hover, resize cursor kept (`components/file_row.rs`). Only the header row is touched, so U3 rebases cleanly.
- Operations setting `transfers_view` (Browsing section): "Bottom bar" (default) or "Transfers window". Bar mode never opens the window by itself (new `TransfersEvent::Busy`); the bar's words still open it on click. Window mode hides the bar's running line.
- Settings section layout: the `Copying` section is merged into Browsing in the UI, so new toggles go in Browsing (`views/settings.rs`).

**Checks**: `cargo test -p disk-atlas --bin disk-atlas` 1492 passed; `search::order` tests passed; clippy `-D warnings` on both crates clean; fmt clean. New tests: mixed default sort, saved folders-first, mixed prefix search, menu items.
**Screenshots** (scratch profile `X:\disk-atlas-testing\profiles\y5-q`, `X:\disk-atlas-testing\y5-q\s1-s3.png`): dark only; mixed order, the Sort menu and Folders first on checked. Not done: light shots, the Settings row and the Transfers window mode, a window-mode copy.

**Open.**
- Light-theme screenshots of the Sort menu, the header separators and the folders-first list: unverified, owner Q (next Q session, or Julian at the end-of-Y5 check).
- Settings row "Show copies and moves" not seen on screen, and "Transfers window" mode (window opens by itself, bar hidden) not driven with a real copy: unverified, owner Q.
- Header hairline is faint in dark; a contrast check in both themes belongs with the light shots: owner Q.
- No `DISK_ATLAS_INSTANCE` in the app: scratch profiles use APPDATA and LOCALAPPDATA; the Rules' wording is wrong: owner lead.
- After the rebase onto S1 only `cargo check --tests` was run, not the tests or clippy again: owner Q.
