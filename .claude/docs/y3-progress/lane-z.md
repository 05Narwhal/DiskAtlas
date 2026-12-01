# Lane Z progress (unit Z, then Z2)

## Z: the carry ledger and the N4 engine leftover (2026-12-01)

### Carry ledger

Source: `X:\disk-atlas-testing\y3-run\open-items.jsonl` (the prompt's list is cut off), plus `-> Z` lines found in the lane files. Deduplicated.

| # | Item (from) | Resolution |
|---|---|---|
| 1 | N4's operations, their `$R` / `$O` upkeep and USN events, the Win32 + DOS link count (e1130064908225, e1130124104927) | **built** (`atlas-ntfs` `e8ef893`..`fb50be1`, on `main`); chkdsk of `z-*` queued (e1201210332d88) |
| 2 | NTFS streams, links, AFP stream mapping in the app's copy path | **built in Z** (Julian: Fix now); `z-app-copy` CLEAN in Windows |
| 3 | (clippy part done: `cargo clippy --workspace --all-targets --all-features -D warnings` clean; the app tests `ntfs`, `writable`, `writing`, `hfs_writer`, `bin` pass) Workspace clippy `-D warnings`, `cargo test --workspace`, `disk-atlas-lib` NTFS and writable tests, the app after F3's guard change (F0, F3, N4) | Z's checks |
| 4 | macOS APFS test for `check_writable_with` (F3) | Z's checks |
| 5 | `cargo fmt --check` on `theme/colors.rs`, `fs/bin_items.rs` (A7, S5) | **closed**: `cargo fmt --all --check` exit 0 on `dev` 7692000 |
| 6 | Fuzz: `ntfs_mount`, `ntfs_security`, `dsstore_roundtrip`, `vhd`, `udif`, `apfs_write` (S1, F2, S4, S5, A7) | **done**: 26.6 M, 11.9 M, 34.2 M, 6.2 M, 11.7 M runs (150 to 180 s each) and 5,799 runs of `apfs_write` (600 s); no crash, no hang |
| 7 | Fuzz: `ntfs_write` (N7, S5) | **done** on the new engine, driving the five new operations: 43.2 M runs in 421 s, no crash |
| 8 | Screenshots dark and light: Permissions section (also 640 px, Advanced rows), NTFS confirmation, APFS confirmation and "Writing on" (S1, S5, A7) | screenshot pass |
| 9 | NTFS writing driven in the app (copy in, idle timer, delete to bin, restore, empty) (S5) | driven pass |
| 10 | BitLocker flow driven in the app (S5) | driven pass |
| 11 | Permissions editor: push-down job, add by typed name, owner change, cancel a walk, keyboard path, 360 px (S5) | driven pass |
| 12 | Merged bin view with a writable disk's rows (restore, delete, empty, clash prompt) and at 640 px (S4) | driven pass |
| 13 | Host bin of 10,000 items (first rows' time), bin engine timings in release (S4) | measure |
| 14 | GPUI may wrap before the `)` of a bracketed name (S5) | screenshot pass, else `hand-check` |
| 15 | `check-ntfs.ps1` only looks for `icacls` lines, not that old entries are gone after a walk (S5) | script check, then the last chkdsk queue |
| 16 | `$Q` with `$INDEX_ALLOCATION` write path; BitLocker bases through the journal probes; journal cost per operation (N6) | test / measure, else `hand-check` |
| 17 | Fragmented-file image really has an attribute list; chkdsk on it. Mount cost of the free-record probe on a big old volume (N3) | last chkdsk queue; measure, else `hand-check` |
| 18 | All `hand-check` owned items (F2, A1, A4, A5, A7, S1, S4, S5, F3, F4) | lines of `hand-check.md` |
| 19 | All `chkdsk` owned items (S1 icacls wording, F2 `New-VHD` fixed VHD, N3, N4, N6, N7, S4 bin images, S5 BitLocker images) | the last chkdsk queue; what it cannot cover goes to `hand-check.md` |
| 20 | The co-author strip and force push of `dev` (e1201163801daf, e1201170324571) | Julian's; not run by any lane |

### Unit Z's own steps (not started unless noted)

fmt (done), clippy, workspace tests, `graphify update .`, the last chkdsk queue and every `apfsck` harness, screenshots, docs site (preview deploy, link to Julian), `hand-check.md`, roadmap Y3 entry, remove the Y3 worktrees once Julian says so.

### What Z did

- **Engine (`atlas-ntfs`, branch `y3-n-ntfs`, fast-forwarded into `main` at `fb50be1`; eight commits, no trailers):** the N4 leftover, built by one `opus-engineer` run (Sonnet, no advisor; it stopped at the 5-hour limit with the last piece uncommitted, the lead finished and committed it). Piece by piece: Windows' link count; `link`, `remove_name`, hard-link-aware `remove` / `rename`; `write_xattr` / `remove_xattr`; `create_link` and the `$R` / `$O` upkeep; the USN events; `write_support` and the refusals; the fuzz target. Details and measurements: design "Changes during build" (Z lines).
- **Reviewed by the lead (the agent's report never arrived):** whole-crate `cargo test` 327 passed (41 ignored), clippy `-D warnings`, fmt; the diff read for process, device and environment access (only the ignored image makers read `Y3_Z_*` variables); no trailers; `Batch` forwards all five methods; the refusals that remain are content or attribute changes on a link; the Windows-made bases were not touched (all older than today). `ntfsfix -n`: clean on 8 images; `ntfscat` hashes: 64 of 64 match (files and streams, 4 KiB and 64 KiB clusters).
- **Queue:** the six `z-*` images were rebuilt with the final engine (20:53) and validated (`check-ntfs.ps1 -ValidateOnly`); the first admin job (e1201210237921, 20261201-210246-b28) checked 0 images because `check-ntfs.ps1 -Only` was an exact name; it takes wildcards now (`-notlike`, one line in lane F's file) and the job `-Only z-*` was queued again (e1201210332d88, then e12012105093c9). `z-83` settles e1130124104927 (the count of 2).
- **APFS:** all 35 `apfsck` harnesses (every ignored test of `atlas-apfs`, release, WSL) pass, including the crash cuts, the clones, the snapshots and the big containers; the Mac queue is rewritten to `X:\disk-atlas-testing\y3-z\mac-queue`.
- **Not touched:** the app's delete path already calls `remove_name` where `WriteSupport::links` is allowed (`hfs_writer.rs`), closing F1's S3 item.
- **Advisor calls:** 2 (after the reading: split Z, write the ledger first, ask about Z3; before the fast-forward: the diff review above).

- **The z-* chkdsk result (admin job 20261201-210338-45c, 21:03):** chkdsk exit 0 and 0 event 55 on all six; the file stage passed on `z-83` (the link count of 2, e1130124104927), `z-hardlinks` and `z-streams`. `z-64k`, `z-reparse` and `z-windows-links` failed on one check only: `reparse.target`, which compares text in `fsutil reparsepoint query`. That output is the tag and a hex dump (the note shows only its first line), so the check was never able to pass; no earlier image used it. Fixed in `check-ntfs.ps1` (reads `Get-Item .LinkTarget` / `.Target`, shown in the failure text; the call was tried on a scratch symlink) and the six images queued again: run 3 (e12012105093c9) checked 0 images because the script skips an image whose report is newer than its VHD, run 4 with `-Force` (e1201210546cfb, job 20261201-210555-861, 21:06) **checked 6, 0 failed: z-64k, z-83, z-hardlinks, z-reparse, z-streams and z-windows-links are all CLEAN, event 55: 0**. So Windows accepts hard links (70 names), the link count of 2 on 8.3 pairs, named streams, symlinks and junctions written by the engine, on 4 KiB and 64 KiB clusters, and the Windows-made links the engine moved and renamed.

### The copy path (Julian: Fix now, e1201210657bc6)

- Built in the app: `platform/host_facts.rs` (`streams`, `link`, `file_id`), `platform/upload.rs` (`plan_sources_with_links`), `state/hfs_writer.rs` (`copy_in`: links, streams of files and folders, hard-linked sets). Details and the AFP layout: design "Changes during build" (the Z copy-path lines).
- **Unsafe blocks, approved by the lead session (rule 2):** `FindFirstStreamW` / `FindNextStreamW` / `FindClose` (one function, the find handle is closed on every path, the loop is bounded); `DeviceIoControl(FSCTL_GET_REPARSE_POINT)` into a local 16 KiB buffer, parsed in safe code; `GetFileInformationByHandle` into a local struct. Each has its `// SAFETY:` comment. With S5's two, the lane has five.
- **Checks:** workspace clippy `-D warnings` clean, fmt clean, `cargo test -p disk-atlas` 1,416 passed (13 ignored, the new copy test among them, run with `DISK_ATLAS_NTFS_BASES`); ntfs-3g and Windows (`z-app-copy`, job 20261201-211805-05e, CLEAN, event 55: 0); Linux compile and 6 unit tests of `host_facts.rs` through a stub crate. Advisor call 3 before the commit: Linux dead-code under `-D warnings` (fixed), refusal sites read, the `ntfsfix` boot-sector message traced to the cut, folder streams built.
- Not done and said so: the macOS and Linux host paths (Unix links, AFP streams) were compiled only on Linux and never driven; a copy from an opened HFS+ or APFS volume is still not offered.

### Left for Z2 (in this order)

1. (Done in Z, see "The copy path".) Nothing of the copy path is left except its hand-check lines.
2. Any other pending chkdsk image (`s5b-*`, N7's three, the BitLocker `s5-app-*`); the `z-*` set is settled (see "The z-* chkdsk result").
3. `cargo test --workspace` once, `graphify update .`.
4. Dark and light screenshots and the driven passes (ledger 8 to 14), docs site preview, roadmap Y3 entry, `hand-check.md` finished (the line "Streams, hard links, symlinks, junctions written by Disk Atlas" depends on 2).

### Events

- e12011857325db: may a Z3 be added if Z2 cannot finish? **Julian: "add Z3 if needed"** (via the manager). `Final.Units` in `tools/y3/plan.psd1` lists Z and Z2 only: Z2 asks the manager to add Z3 if it needs it.

**Open.**
- unverified: the dark and light screenshots, the driven passes and the measurements of ledger rows 8 to 14 (Permissions at 640 px and its editor, NTFS and APFS confirmations, NTFS writing and the BitLocker flow in the running app, the merged bin view, the bin timings, the GPUI `)` wrap) -> Z2
- unverified: `cargo test --workspace` once and `graphify update .` -> Z2
- unverified: `$Q` with `$INDEX_ALLOCATION` on a volume, the journal cost per operation, the free-record probe on a big old volume, and the attribute list of the fragmented-file test seen by chkdsk (ledger 16, 17) -> Z2
- unverified: the docs site preview and the roadmap's Y3 entry -> Z2
- unverified: the macOS host copy (`AFP_AfpInfo`, `AFP_Resource`; the 60-byte layout is from documentation, not measured), Unix symlinks into NTFS and `file_id` on Unix: `mac_streams` was never compiled, the Unix paths compiled and unit-tested on Linux only -> hand-check
- unverified: a Mac reading `AFP_AfpInfo` and `AFP_Resource` back over SMB, and a copy from an opened HFS+ or APFS volume (still refused by `ROWS_TO_VOLUME`, so the design's source case does not exist) -> hand-check
- unverified: `hand-check.md` is a draft; its streams, links and short-name lines are now backed by chkdsk (`z-*` CLEAN), the copy-path line waits for Z2's first item -> Z2
- unverified: the co-author strip and the force push of `dev` (e1201163801daf, e1201170324571) -> Julian e1201163801daf

```
NEXT: Z2 (the manager relaunches; by hand: tools\y3\launch-lane.ps1 -Lane F -Unit Z2)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Z2: the final checks (2026-12-01)

- **Tests:** `cargo test --workspace`: 2,143 passed, 0 failed, 64 ignored (10 test binaries; the `atlas-*` crates sit outside this workspace, so their runs are Z's: `atlas-ntfs` 327 passed, 35 `apfsck` harnesses). `graphify update .` done.
- **Chkdsk queue:** nothing pending. Every queued image has a CLEAN report with event 55: 0 (`z-*` six, `z-app-copy`, `s5b-*`, `s5-app-*`, `n3`/`n5`/`n6`, `s4-bin-*`, `f4-*`). `s5-cross`, `s5-push` and `s5-set` show FAILED from 12:31: that was the `icacls` check on SID names, the images were remade as `s5b-cross`, `s5b-push`, `s5b-set` (CLEAN at 12:56) and the old three are not part of the final queue.
- **Screens** (debug build, scratch profile `profiles\z2`, scratch copies of `z-app-copy` and `a3-base`, no real disk; shots in `X:\disk-atlas-testing\shots-z\z2-*.png`): NTFS and APFS "Enable writing" confirmations and "writing on" in dark; the same in light; Properties with the Permissions section in dark and light. The APFS confirmation says Apple's First Aid has not signed the writer off. The Properties window opened at 422 px, no `)` wrap seen. The app was closed, the lock removed, the scratch copies deleted.
- **Docs site** (`Websites\Vite\disk-atlas-website`, commit on its `main`, no trailer): the formats lead and the privacy card now say HFS, HFS+, NTFS (BitLocker once unlocked) and APFS can be written behind Experimental, APFS without a Mac run. `yarn lint` and `yarn build` pass. **Preview:** https://disk-atlas-o2n8oc6ny-jl-studios.vercel.app (not production). The generated crate API descriptions (`atlas-ntfs`, `atlas-apfs` "Read ...") are not changed.
- **Roadmap:** Y3 entry added. **`hand-check.md`** is final (32 lines).
- **Ledger:** 8 done in dark and light for the confirmations and Properties, rest to hand-check rows 28 to 30; 9, 10, 11, 12 to rows 26 to 29; 13 not measured (hand-check row 29, not built on the real bin); 14 not seen (row 28); 15 row 32; 16, 17 row 31; 20 closed (0 trailer lines on branches and remotes; backups under `refs/backup/`).
- **Advisor calls:** 2 (before the UI pass: fix the website trailer, close the strip item, keep the UI pass to static screens; none after).

**Open.**
- unverified: the multi-step driven passes in the running app (NTFS copy in, idle timer, delete, restore, empty; the BitLocker flow; the Permissions editor push-down, typed name, owner change, cancel, keyboard, 360 and 640 px; the merged bin at 640 px with a writable disk's rows) -> hand-check
- unverified: the 10,000-item host bin timing, `$Q` with `$INDEX_ALLOCATION`, the journal cost per operation, the free-record probe on a big old volume, the attribute list of the fragmented-file image seen by chkdsk -> hand-check
- unverified: the volume row's chips shorten to "Writin…" at the default sidebar width -> hand-check
- unverified: the macOS host copy and the Mac APFS run, the Linux paths, a Mac reading `AFP_AfpInfo` and `AFP_Resource` over SMB (see hand-check rows 15 to 24) -> hand-check
- unverified: the uncommitted `atlas-ntfs` version bump to 26.0.3-a (hand-check row 25) -> hand-check

```
NEXT: none (Y3 final check: Julian answers the review event "Done")
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## Z2: reopened after LANE-DONE (2026-12-01, no new Z2 work)

Z2 passed its hand-off check at 21:41. At 21:45 the supervisor logged this pane as "running again after LANE-DONE" because the lane manager sent two messages: Julian's answers (the docs preview and `hand-check.md` review: not yet, at the end; the four Y3 worktrees: kept until he has reviewed them, nothing removed) and a request to list what a Z3 unit would have to finish. The session answered both and changed no code, image, design or doc. The Z2 entry above and its Open block stand unchanged; the list for a Z3 went to the manager as a message and nothing in it was built.

**Open.**
- unverified: the multi-step driven passes in the running app (NTFS copy in, idle timer, delete, restore, empty; the BitLocker flow; the Permissions editor push-down, typed name, owner change, cancel, keyboard, 360 and 640 px; the merged bin at 640 px with a writable disk's rows) -> hand-check
- unverified: the 10,000-item host bin timing, `$Q` with `$INDEX_ALLOCATION`, the journal cost per operation, the free-record probe on a big old volume, the attribute list of the fragmented-file image seen by chkdsk -> hand-check
- unverified: the volume row's chips shorten to "Writin…" at the default sidebar width -> hand-check
- unverified: the macOS host copy and the Mac APFS run, the Linux paths, a Mac reading `AFP_AfpInfo` and `AFP_Resource` over SMB (hand-check rows 15 to 24) -> hand-check
- unverified: the uncommitted `atlas-ntfs` version bump to 26.0.3-a (hand-check row 25) -> hand-check

```
NEXT: none (Y3 final check: Julian answers the review event "Done")
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## Z3: the leftovers, driven (2026-12-01, Julian via the lane manager)

Julian asked for every leftover as one unit. The manager's list was partly stale (N7 is not held: its cause is fixed, all four lane branches are on `dev`), so Z3 did what was really open.

- **N7's last open item, closed with a Windows-made image.** `check-ntfs.ps1 -Make` now also makes `compressed-tiny` (a compressed folder with tiny, small and copied-in files, written by Windows). A raw scan of its MFT records: Windows puts `$DATA` flag `0x0001` on a **resident** file inside a compressed folder (`tiny.txt`, `small.txt`, the copied-in file), `0x0` on a plain one, and `$STANDARD_INFORMATION` `0x820` (archive + compressed) on them: what the engine writes since N7.
- **macOS and Linux compile.** `platform/host_facts.rs` and its tests build and pass clippy `-D warnings` for `x86_64-apple-darwin` and `x86_64-unknown-linux-gnu` in a stub crate (the `mac_streams` branch compiled for the first time). `afp_info` now writes the backup date `0x80000000` like Samba's `vfs_fruit` and the test pins every field of the 60 bytes. The layout comes from the `vfs_fruit` patch notes, not from a Mac.
- **Driven in the running app** (debug build, scratch `APPDATA`, scratch image copies; driver `tools/y3/drive-app.ps1`; shots in `X:\disk-atlas-testing\y3-z3\shots`, dark and light). Each result image was then queued for Windows' check, all **CLEAN with event 55: 0**:
  - `z3-app-copy`: NTFS Enable writing (confirmation in dark and light), a host folder pasted in (12 items: a stream, a hard-linked pair, a symlink, a junction), the Permissions editor (Everyone added by typed name, owner Administrators, push-down confirmation, "Changed the permissions of 10 items"), Turn writing off; the file stage passes hashes, the stream, links 2, the reparse tags and `icacls` `Everyone:(OI)(CI)(RX)`.
  - `z3-bitlocker`: wrong password message, unlock, Enable writing (confirmation says the disk stays encrypted, then the password strip), two files in, Turn writing off keeps the volume unlocked.
  - `z3-bin-delete`, `z3-bin-restore-empty`: delete to a Windows-made bin, the merged Recycle Bin view, Restore, "Empty this disk's bin" (confirmation scoped to 1 item; the host bin kept its other items); the second image was closed while writing was still on and is still CLEAN.
  - `z3-app-copy` again with Windows reading the owner (`(Get-Acl).Owner` = `BUILTIN\Administrators`, new `owner` key of `check-ntfs.ps1`) and the **pushed-down** entry on a child (`copyme/note2.txt` has `Everyone:(I)(RX)`, `copyme/folder/sub` has `Everyone:(I)(OI)(CI)(RX)`): CLEAN. `check-ntfs.ps1` also has an `icaclsAbsent` key now (an entry that must be gone) and prints icacls' text when a line is missing.
  - `z3-bitlocker-light`: the same BitLocker flow in light, CLEAN. Light: the NTFS and BitLocker confirmations, the password strip, Properties, the editor (also at 360 px), the merged Recycle Bin (default width and 640 px); the editor's keyboard path (typed name + Enter adds the entry).
  - Properties at 360 and 640 px (dark): no clipping, no `)` wrap.
- **Fixed, found while driving:** a long note under the file list ("Could not move to the bin of base-4k: this volume has no Recycle Bin, ...") was cut at the row's edge and lost "Shift+Delete deletes for good". Hovering the note now shows all of it (`views/explorer.rs`, seen in a screenshot).
- **Fuzz (item 4):** every fuzz item of the ledger was already run by Z after the last change to its code (`atlas-ntfs` last changed 20:52, `fb50be1`; the app's engine code 18:44): `ntfs_mount`, `ntfs_security`, `ntfs_write`, `dsstore_roundtrip`, `vhd`, `udif`, `apfs_write` (ledger 6 and 7). One target had no recorded run after Y3 changed its crate: `bitlocker_mount` (`atlas-bitlocker` got the write path in F4, 2026-11-30). Z3 ran it in WSL from a throwaway worktree with the `X:/` path dependencies pointed at `/mnt/x/` (the app's `fuzz/` cannot build in WSL otherwise): 10.3 M runs in 151 s, no crash, no hang (the worktree is removed). `usn_*`, `trash_info` and `partition_map` have no commit in Y3.
- **Fixed, second pass (driven in light, each seen in a screenshot):** (a) the BitLocker password strip cut its words at 34 characters ("Enter the password of bitlocker-ae"): the label is now "Password for {name}", the field gives way before the words (down to 120 px) and hovering the words shows all of them (`components/archive_password.rs`); (b) the Recycle Bin's column headers wrapped to three lines at a 640 px window ("Origin al locati on"): they stay on one line now (`views/recycle_bin.rs`); at that width the preview pane still leaves the list about 190 px, which is cramped but readable.
- **Seen, not fixed:** the volume chips still shorten to "Writin..." (hand-check 30). A posted click on a sidebar pinned row opens the customizer in the driver only; a real click opens the row (the hold clock is a driver artifact, see the header of `drive-app.ps1`).
- **Left (hand-check, rows updated):** cancel of a running walk (needs a large tree), the clash prompt, the idle timer, the 10,000-item bin, the Mac and Linux runs. The docs preview and `hand-check.md` are for Julian's review at the end.
- Gates: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; `cargo test -p disk-atlas` 1,416 passed (13 ignored); `graphify update .` run.
- Julian's clipboard was overwritten by the driver (it pasted host files and a test password through it).

**Open.**
- unverified: cancel of a running permission walk, the bin's clash prompt, the idle timer -> hand-check
- unverified: macOS and Linux host runs, a Mac reading `AFP_AfpInfo` / `AFP_Resource` -> hand-check
- unverified: the docs preview (unchanged since Z2) and the `hand-check.md` review (Julian: "not yet, he will review at the end") -> Julian e12012141146b2

```
NEXT: none (Y3 final check: Julian answers the review event "Done")
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```
