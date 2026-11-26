# X8 hand check (for Julian)

Unit F ran 2026-11-26 on `dev` (both lanes merged, commit `62c0122`): `cargo fmt --all --check` clean, `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean, `cargo test --workspace` 1824 passed, 49 ignored. Dark and light main-window shots from the release build: `shots/x8/f-main-dark.png`, `f-main-light.png`.

**Release trace, 1,000 files dragged into Explorer** (release build, C: indexing running, scratch files): item IDs 206 ms off the UI thread, image paint 3.3 ms off it, **data object 21.2 ms on the UI thread** (of which the image about 1.2 ms), all 1,000 moved, outcome `Moved`, source re-listed. Debug builds read 33–35 ms; release is back at the A2b figure of 18–21 ms, a little over one 60 Hz frame (16.7 ms) once, at the start of the drag.

## Check by eye (dev build)

1. **Double-click** opens a file or folder in the list, icons and search results (a file in search results opens Quick Look, like Enter).
2. **Drag out** (list and icons): drag a few files to a second Disk Atlas window, to Explorer, to the desktop and into a browser drop zone. The drag image is our ghost (icon, name, count badge). Ctrl copies, Escape cancels, a row inside a .zip shows the toast. "+ Copy" over our own window is a known limit (needs a GPUI patch). The real desktop surface was not driven (Explorer's folder view uses the same shell target).
3. **Disks in the sidebar** (elevated run): C: and "Server & Data" show as volumes, the system partitions under "other partitions", "Unallocated" on disk 0; open EFI and Recovery.
4. **Indexing** after launch: the footer shows the saved count within about 2 s and search works about 4 s in, with "updating" while the compare runs. Open choice: both drives compare at once (2.3 GB peak); one at a time uses less and leaves X: stale about two minutes longer.
5. **The crash**: enter and leave full screen in a preview a few times; the log should have no `RefCell already borrowed`. One harmless startup `RefCell` line (a nested first paint, one skipped frame) is still unfound. The system-wide hang is not tied to Disk Atlas by any evidence (the open question to you about what froze first still stands).

When you confirm these, the X7 bump to v26.1.0-beta and the release checklist follow. Removing the `.worktrees/x8-a`, `x8-b` worktrees and their branches waits for your word.
