# X8 lane B progress

## B1 double-click to open: done (2026-11-26)
- Cause and fix: spec "Changes during build". Code: `views/explorer.rs` `open_row`, called from `press_row`.
- Checked: clippy `-D warnings` on `disk-atlas` clean. Not run by hand yet (no screenshot: nothing visible changed). Julian checks double-click on a file in list, icons, results at the end.
- Env note: the committed `Cargo.toml` asks the atlas crates for `0.1`, but they are `26.0.2-a` on disk, so the worktree needs a local, never-staged edit: `sed -i -E 's/(atlas-[a-z0-9-]+ = \{ version = )"0\.1"/\1"26.0.2-a"/' Cargo.toml` (lane A's worktree needs the same).
- No `unsafe` added. Nothing for lane A to review.
- Behaviour choice: in search results a double-click on a file now opens Quick Look (what Enter does); before, it did nothing too (activate_result opened the folder only for folder hits).

## B2 the disk section: done (2026-11-26)
- Cause and decisions: spec "Changes during build". Both disks were read correctly; the sidebar mapping dropped C: and the system partitions. Code: `state/sources.rs` (`bare` rule removed, drive-letter names, `Disk::unallocated`), `components/sidebar.rs` (`disk_rows`, `unallocated_item`).
- Real data only shows elevated (no `disk-atlas-helper.exe` beside a `cargo run` build): a non-elevated run shows each disk as one "needs permission" row. Julian OK'd one UAC prompt for a read-only dump of the mapping and one for the screenshot.
- Tests: this machine's two disks in `this_machines_two_disks_each_list_their_one_volume` and `unallocated_space_is_what_no_partition_covers`. Clippy `-D warnings` on `disk-atlas`, fmt and the sidebar, sources, settings and disk_strip tests clean.
- No `unsafe` added. Nothing for lane A to review.
- Screenshot (dark, elevated, disk rows forced open by a temporary one-line change, since reverted): C: and "Server & Data" rows, "3 other partitions" + "Unallocated, 976.6 GB" on disk 0, "1 other partition" on disk 1. The EFI rename ("Basic data partition" to "EFI System") came after the shot and is covered by a test only.
- For Julian's hand check (elevated run): open EFI and Recovery from "other partitions".
- Seen in passing, not touched: the status bar read "indexing... 0 items" 25 s after launch (B3).
