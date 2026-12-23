# Lane D: two UI bugs from the T2 tester

Added while the plan ran; the plan has no section for it. Branch `y5-d-ui-bugs`.

## D1 (2026-12-23)

**Done**
- **A password question belongs to the window that asked, and leaves with it** (report `2026-12-23-unlock-sheet-stays-over-other-places.md`). Cause: `Sources::volume_ask` was only cleared by an unlock or Cancel, nothing looked at navigation, and every window showed it. `Sources::window_moved` now drops the unlock sheet's question when its window moves off the volume (the same effect as Cancel, a password still being tried included) and the archive strip's when its window moves off the folder the archive was opened from, or had moved while the archive was still being read. Only a real move counts, so a sheet asked for from another place stays until then. Another window shows neither and cancels neither; closing the window drops them. An extract's question is a job's, not a place's: it stays, and passes to the other windows if its own closes.
- **The sheet names the disk or image** ("This BitLocker volume on bl-cbc.vhd is encrypted."): two images may both hold a "Partition 1". The sentence is the lane's; reword at will. Their questions also no longer count as one, so a half-typed password, keyfiles or recovery mode do not carry over.
- **A searched source, or a shown image, no longer waits for a drive scan** (report `2026-12-23-image-search-waits-for-drive-scan.md`). Cause: `IndexStore` ran one build at a time and a search only moved its source up the queue. A source some window is searching, and an opened image or archive some window shows (its storage bar waits for the index), now starts beside the running build. Queued builds still run one at a time, and a drive that is only shown waits its turn. Planned with the Opus advisor. It suggested one extra "search slot"; not taken, because a drive searched and then left would hold that slot for its whole scan and bring the bug back. So there is no cap below one build per source.
- **Found on `dev`, fixed as its own commit:** closing Quick Look panicked ("cannot update `Workspace` while it is already being updated"). The `App::on_window_closed` closure from T3 updated `Workspace` while the app, inside that update, was removing the window. It now defers, as the Quick Look closure above it does. Two `app::quick_look_window` tests failed on it.

**Checks**: fmt clean; clippy `-D warnings` clean for the app; `state::index_store`, `state::sources`, `state::search`, `state::navigation`, `state::settings`, `app::`, both password components and `storage_bar` tests on the rebased tip: 211 passed. New tests: `a_searched_source_does_not_wait_for_the_running_build` (shown image included), `a_password_question_goes_with_the_window_that_asked`.
**Through the test pipe** (debug build, cloaked, scratch settings, `DISK_ATLAS_TEST_INDEX_DRIVES=1`): the sheet shows for a locked BitLocker image, names it, and is gone after `open` of a folder, after `go_back` and on an HFS+ image; the HFS+ image was indexed for its storage bar with no search while the `C:` scan was still running, and a search in it answered after 54 ms (the report waited 1343 s). Debug timings, not a performance measurement.

**Open.**
- unverified: leaving was driven by the pipe (`open`, `open_image`, `go_back`), not by a real sidebar click; the sidebar's "Unlock…" asked from another place was not driven -> Z
- unverified: the archive strip, and anything with a second window, rest on unit tests: the pipe cannot open an archive row or drive a second window -> Z
- unverified: two drives scanning at once, and a second build while the index service serves the first (a failed connect falls back to a scan, by the code) -> Z
