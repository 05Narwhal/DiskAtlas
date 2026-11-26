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

## B3 indexing starts late: done (2026-11-26)
- Cause, decisions and result: spec "Changes during build". Code: `state/search.rs` `run_job` (`catch_up` flag), `state/index_store.rs` (`start_catch_up`, `loading_saved`, `catching_up`, `save_now`), `state/index_watch.rs` `Plan::CatchUp`, footer in `components/statusbar.rs`, field in `components/search_field.rs`.
- Traced timings (`DISK_ATLAS_TRACE_INDEX=1`, debug build, C: 7.8M and X: 5.3M saved entries):

| Step | Before | After |
|---|---|---|
| Window made | +1.07 s | +0.86 to 1.07 s |
| C: saved index loaded | +4.75 s | +4.08 to 4.09 s |
| C: count in the footer | 0, still 0 at +240 s | saved count by +2.2 s |
| C: searchable | not within 240 s | +4.1 to 4.4 s |
| X: searchable | queued behind C: | +7.0 s |
| X: compared and swapped | n/a | +76 to 84 s |
| C: compared and swapped | 93 to 180 s compare in the app log | +163 s |

- Checked: clippy `-D warnings` on `disk-atlas`, fmt, and the `state::index_`, `state::search`, statusbar and search_field tests. Screenshots (dark): `shots/x8/b3-loading-dark.png`, `b3-updating-dark.png`, `b3-done-dark.png`. Settings backed up and restored; no Disk Atlas left running.
- Open for Julian: both drives now compare at once (2.3 GB peak working set). One at a time would hold less and leave X: out of date for about two minutes longer.
- Not tried by hand: typing a search while "updating". Not covered by a test: the store's start of the catch-up (tests do not index real drives); the live trace shows it running.
- No `unsafe` added. Nothing for lane A to review.
