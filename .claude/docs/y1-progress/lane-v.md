# Lane V progress (Y1)

Worktree `.worktrees/y1-v`, branch `y1-v-volumes`.

**Before building in this worktree:** copy Julian's uncommitted `Cargo.toml` and `Cargo.lock` from the main checkout into it (the committed ones do not resolve the external atlas crates). Never stage them. Before `git rebase dev`, restore them with `git checkout -- Cargo.toml Cargo.lock`. No `--autostash` (the stash stack is shared by the lanes).

## V1 (item 5): one volume identity, one index, names in This PC: done

Cause line is in the spec's "Changes during build" (found by reading). What changed:
- `crates/lib/src/fs/native.rs`: `drive_display_name` ("Local Disk (C:)", "Server & Data (X:)") for This PC's drive rows; `volume_key` and `stable_volume_id` (a drive root's volume GUID, the same by letter or by GUID path; Windows only, other platforms `None`).
- `crates/app/src/state/sources.rs`: `Through` (GUID path and mounts) recorded for every source read through a Windows volume; `Sources::same_volume_drive`; `covering_drive` returns the host drive with empty names for such a source, so `IndexStore` answers it from the drive's index (no second build, no second index in RAM).
- `crates/app/src/state/index_store.rs`: trace line "source A answered from source B: one volume, one index"; `sync_sources` drops an index or build a source already had when a cover appears later (listing order race).
- `crates/app/src/state/search.rs`: `host_identity` keys a whole volume by its volume id (not the drive letter's path); `migrate_path_keyed` moves an old path-keyed `.idx` and `.dict` to the new key without a rescan, then removes the old files.
- `crates/app/src/components/sidebar.rs`: a row's right-hand detail (disk model) is capped at 30% of the row so the drive's name stays readable.
- Tests: lib `drives_are_named_as_explorer_names_them`, `a_volume_has_one_key_whatever_the_slash_or_case`; app `a_volume_matches_its_drive_by_letter_or_guid_path_in_any_case_and_slash`, `a_volume_row_is_answered_by_the_host_source_of_its_drive`. Clippy `-D warnings` clean for both crates.

Checked live (dev run, scratch profile `X:\disk-atlas-testing\profiles\v`): This computer lists "Local Disk (C:)" and "Server & Data (X:)"; one build per drive in the index trace.

Not checked live, for Julian or unit Z: the dev build has no helper, so the Disks rows say "need permission" and no Volumes row is scanned; the alias (log line "answered from source ... one volume, one index") and the migration of an old `.idx` are covered by the unit tests only. Hand-check: open "Server & Data" from Volumes with the helper installed and read `DISK_ATLAS_TRACE_INDEX=1` stderr for one build and the alias line; results of a search inside the alias should open to the right folders (the alias view has `view_root() == 0`, which the search treats as the whole index, as intended).

Left over: macOS and Linux still key a drive by path (no UUID read there yet); `saved_sizes` identity untouched; Remote and optical drives keep the label "Z:".

Advisor calls: (1) after the reading: alias through `covers`, GUID key with migration, names in lib; (2) before the commit: rebase blocker, the cover-after-build race (fixed), three greps (clean), sidebar cap.

## V2 (item 6): search results as a full view: done (committed 24a482c, on dev)

Reading showed results were already the folder list (same rows, "Folder" column, marquee, selection, context menu, Copy and Cut through `HostPath::of_hit`, Quick Look through `primary_reach`). What was missing, and is now built:
- Thumbnails and file icons for hits on the host (`views/explorer.rs` `thumbnail_of`, `state/thumbnails.rs`): the hit's index id is not the filesystem's, so its key is `thumbnails::hit_node(path)` (bit 62 plus a path hash, apart from host ids and scan ids) and the worker reads the file by its path (`open_data`, `picture_from`). Directory hits get no picture (they would need the node).
- Drag out of a host hit, one or many, to Explorer or inside the window (`drag_source`, `drag_start` use `of_hit`).
- `Listing::host_path_of_cursor` answers a hit, so Shift+Enter, Open with, wallpaper, rotate and the recent-files note work in results.
- Test: `a_hit_is_keyed_by_its_path_apart_from_every_filesystem_id`. Clippy `-D warnings` clean for `disk-atlas`.

- Rename and Delete (and Duplicate, Open, Open with, Share, Hide or show, Open in terminal) of a host hit: the row menu treats a host hit as a host file (`menus.rs` `on_host`), `selected_host_paths`, the rename target and `open_row` use the hit path. The index follows file changes (watcher and refresh, `install_refreshed` re-runs the query), so the row goes or changes by itself; `finish_op` drops `pending_select` in results. Menu test updated.
- A drop on the results list (inside, from Explorer, or onto the empty space) used to land in the folder the search began in; `HostPath::folder_of` is now `None` in results, so such drops do nothing (advisor's finding).
- `thumbnails::open_data` takes the path branch only for a bit-62 key that has a path.
- Test: `a_hit_is_keyed_by_its_path_apart_from_every_filesystem_id`. Clippy `-D warnings` clean for `disk-atlas`.

Checked live (dev run, scratch profile, X: index of 5.5 M entries ready after 135 s): searching shows results with the Folder column and the pictures as icons on the hit rows.

Left over: the icon view of results, dragging two hits to Explorer and Rename/Delete of a hit were not exercised live (hand-check for Julian or unit Z). Hits on a disk, image or archive do not drag out (their ids need `Reach::resolve`). `thumbnail_of` calls `pick_path_of` for each visible hit row on each paint (a crumbs Vec, a PathBuf and a hash per row): cache the node per entry, cleared on `hit_epoch`, if it ever shows in a trace. The Folder column's Name column is narrow with the preview pane open (not touched).

Advisor calls: (1) after the reading: switch call sites one by one, keep `host_path_of` strict, check thumbnail key collisions (found: index ids are not fs ids, fixed with path keys); (2) before the commit: results background drop hazard (fixed), `open_data` bit test (fixed), rename and delete are in scope because the index is live (done), retry the live check (done).

## V3 (items 21 and 17): the `atlas` command and PATH: done (committed on `y1-v-volumes`)

Reading showed item 21 and "Open terminal here" were already built (X1 integration: Settings → "Open folders with Disk Atlas" / Win+E, per-user registry with saved prior values; `ops::launch::open_terminal` wt, then PowerShell, macOS Terminal, Linux `$TERMINAL`; in the row menu and the toolbar, greyed off the host through `on_host`). Not changed. What was missing and is now built (item 17):
- `crates/app/src/bin_atlas.rs` (second bin of the app crate, std only): `atlas [path]`, `atlas search <text> [--in <path>]`, `--help`, `--version`; starts `disk-atlas` beside it detached (`DETACHED_PROCESS`), exit 2 on a bad line.
- `platform/single_instance.rs`: `Request::Tab { path, search }` (wire `@path<TAB>search`), flags `--tab`, `--search`, `--in`, `tab_request`. `main.rs` serves it: a new tab of the active window (a fresh window uses its first tab); `Workspace::open_from_command_line`, `start_search`, and `command_search` (the search starts once the folder is shown, else the folder change ends it).
- Installer (`crates/installer/src/win.rs`): `register` adds the install folder to `Path` (user hive, or the machine one for an all-users install), keeping the value's type, `unregister` removes only that entry; WM_SETTINGCHANGE broadcast (`running::announce_environment`, the one `unsafe`, with `// SAFETY:`). A PATH that cannot be written does not fail the install.
- Packaging: `atlas.exe` in the Windows stage, `atlas` in the Linux package, `linux-install.sh` list and the macOS `.app`'s `Contents/MacOS`.
- Tests: `the_atlas_flags_make_a_tab_request`, parse_message `@` cases, atlas `plan` (2), installer `path_edits_add_once_and_remove_only_ours`. Clippy `-D warnings` clean for `disk-atlas` and `disk-atlas-installer`.

Checked live (dev run, scratch profile): `atlas .` and `atlas search readme --in X:\disk-atlas-testing` each opened a new tab of the running window; the search showed the one hit.

Left over: the installer's PATH step and the setup/uninstall round trip were not run (needs a real install; hand-check: install, new terminal, `atlas --help`; uninstall, `Path` back to what it was). The registry handler for Win+E and `ii .` was not re-tested (unchanged code). macOS: the symlink in `/usr/local/bin` offered from Settings is not built (the `atlas` binary is in the app bundle; `ln -s` by hand works). The Linux `.deb`/tarball put `atlas` in `/usr/bin` (not built here).

V3 follow-up after the advisor's review: `Drive\shell\open\command` added to the Folders toggle (test `undo_restores_exactly...` updated); `shell:` and `::{CLSID}` arguments are handed to `explorer.exe` (`integration::is_shell_place`, test `only_explorer_places_are_handed_back`); a first launch (`atlas search x --in dir`, no running instance) opens its window on the folder and runs the search there, one tab (checked live: 1 result); Win+E stays the X4 hook (see the spec's Changes line). **Registry round trip not run live** (turning the switch on and off with `reg export` before and after, and `ii .`): the toggle logic is the X1 code with unit tests, V3's addition is one more key; hand-check for Julian or unit Z, with `reg export` of `HKCU\Software\Classes\{Directory,Drive,Folder}` first. Seen, not fixed: after a first launch on a folder outside any open place the sidebar lists "disk-atlas-testing" as its own This computer row instead of highlighting X: (the same as `open_host_folder` for a path in no place; V1 area).

unsafe reviewed by advisor: `crates/installer/src/win.rs` `running::announce_environment` (the one SendMessageTimeoutW broadcast).
Advisor calls: (1) before the commit: amend the trailers off, check item 21 against §6 (Drive key, Explorer places, Win+E is the X4 hook), cold-start second tab, unsafe sound; registry round trip asked, not run.
