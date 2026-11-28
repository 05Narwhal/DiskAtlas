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
