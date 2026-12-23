# Lane D: two UI bugs from the T2 tester

Added while the plan ran; the plan has no section for it. Branch `y5-d-ui-bugs`.

## D1 (2026-12-23)

**Done**
- **The unlock sheet leaves with its volume** (report `2026-12-23-unlock-sheet-stays-over-other-places.md`). Cause: `Sources::volume_ask` was only cleared by an unlock or Cancel, and nothing looked at navigation. The window the user is in now calls `Sources::leave_unlock` when it shows another source: the same effect as Cancel, a password still being tried included. It does not touch an archive's question. A click that goes to a locked volume and asks at once keeps the sheet.
- **Found beside it:** two volumes with the same name ("Partition 1" of two images) counted as one question, so a half-typed password, keyfiles or recovery mode carried over to the other volume. `PasswordQuestion` now names the volume's source.
- **A searched source no longer waits for a drive scan** (report `2026-12-23-image-search-waits-for-drive-scan.md`). Cause: `IndexStore` ran one build at a time and a search only moved its source up the queue. A source some window is searching now starts beside the running build; queued builds still run one at a time. Planned with the Opus advisor. It suggested one extra "search slot"; not taken, because a drive searched and then left would hold that slot for its whole scan and bring the bug back. So there is no cap below one build per source.

**Checks**: fmt clean; clippy `-D warnings` clean for the app; `state::index_store`, `state::sources`, `state::search`, `state::navigation` and `app::` tests 167 passed. New tests: `a_searched_source_does_not_wait_for_the_running_build`, `an_unlock_question_goes_with_the_window`.
**Through the test pipe** (debug build, cloaked, scratch settings, `DISK_ATLAS_TEST_INDEX_DRIVES=1`, after the rebase on `dev`): the sheet shows for a locked BitLocker image and is gone after `open` of a folder, after `go_back` and on an HFS+ image; a second locked image shows its own; searching the HFS+ image gave its result after 125 ms while the `C:` scan was still running (the image's index took 35 ms; the report waited 1343 s). Debug timings, not a performance measurement.

**Open.**
- unverified: leaving was driven by the pipe (`open`, `open_image`, `go_back`), not by a real sidebar click; the sidebar's "Unlock…" asked from another place was not driven -> Z
- unverified: two drives scanning at once, and a second build while the index service serves the first (a failed connect falls back to a scan, by the code) -> Z
- missing: every window shows the unlock sheet (`Sources` is shared), so navigating in a second window the user is in cancels it for both -> Z
- missing: the archive password strip also stays after the window leaves the folder; not in the report, unchanged -> Z
- missing: an opened image that is shown but not searched still waits behind a drive scan for its storage bar sizes ("Indexing…") -> Z
- missing: the sheet's title names only the volume ("Partition 1"), not its image; after the fix this shows only for the sidebar's "Unlock…" from another place. Wording is Julian's -> Z
