## V1: the layer stack (2026-12-16, session ended at a usage limit; not finished)

Built (uncommitted in `.worktrees/y5-v`, compiles, tests pass): `crates/lib/src/layer/` (probe members before the partition map and the filesystem; `probe_whole` ignores a superblock inside a partition; `assemble` into a block source; 3 tests); `crates/app/src/state/sources/sets.rs` (members grouped by set key across every listed disk and image, one disk per set under `layer://md/<id>`, rebuilt when a member's fingerprint changes, degraded text, depth limit 3, no writing offered; 4 tests in `sets/tests.rs`) and the `member` field and `layers` flag in `sources.rs`; `atlas-raid` (new crate, `Libraries\Rust\atlas-raid`, on `main`: 0.90 and 1.x superblocks, RAID 1 read, 11 tests, clippy clean, 10-minute fuzz run logged in `X:\disk-atlas-testing\y5-v\fuzz-raid.log`; mdadm-made images in `X:\disk-atlas-testing\y5-v\md`). `MD RAID` moved from PLANNED to `atlas_raid::CAPABILITIES` in `fs/capabilities.rs`.

**Open.**
- missing: `docs/capabilities.md` not regenerated (it picks up other lanes' crate changes too; run `DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib capabilities` after rebasing on `dev`). The proof test `every_proof_points_at_something_that_exists` fails on `a_rebuilt_squashfs_that_reads_back_wrong_names_the_file_and_leaves_the_original` (lane A's A6 row, not V's) -> A
- missing: gates (fmt, clippy -D warnings for `disk-atlas-lib` and `disk-atlas`, `--lib` with no features), then commit of the worktree and a rebase on `dev`
- missing: screenshots, dark and light, of a RAID 1 set (the images in `y5-v\md`) and of a degraded one in the sidebar and disk view; README/CHANGELOG of atlas-raid already carry the table
- unverified: the sidebar and disk view with a set (never run in the window) -> V

## V2: atlas-lvm (2026-12-18, session cut at an account limit; partly done)

V1 was committed first (`Y5 V1: the layer stack ...`, gates clean) and rebased onto `dev` (clean). `atlas-raid` was committed straight to its `main`, not through an `atlas-raid-y5v` sibling worktree; `atlas-lvm` was done the same way (new repo `Libraries\Rust\atlas-lvm`, branch `main`, hooksPath set, `MIT OR Apache-2.0`, 26.2.0-a, README table generated, fuzz target `fuzz/fuzz_targets/lvm.rs` written but **not run**).

Done in `atlas-lvm` (committed; tests, clippy `--all-targets --all-features` and `--lib` clean): label and PV header (CRC seed 0xF597A6CF, confirmed against real images), metadata areas (newest valid copy, wrapped circular text, damaged copy gives way to the other), bounded text parser, volume group model, assembly across PVs (dedupe, stale count, missing PVs named, degraded), linear, striped, legacy mirror and raid1 volumes (degraded legs skipped), hidden sub-LVs and pools not listed, old-style snapshot listed under its cow name. Differential oracle: `X:\disk-atlas-testing\y5-v\tools\mk-lvm.sh` (WSL, loop devices, own lvm.conf) makes 9 cases in `X:\disk-atlas-testing\y5-v\lvm`; `tests/lvm.rs` (env `DISK_ATLAS_LVM_FIXTURES`) matches the SHA-256 of every readable LV with what the kernel read (lin2, str2, raid1, mirror, cow origin, gptpv, wrap, twocopies). `tests/hostile.rs` has hand-built hostile groups. In WSL from Git Bash use PowerShell for `wsl ... /mnt/x/...` (Git Bash rewrites the path).

**Open (current, 2026-12-18, session paused by the manager; V2 not finished).**
- done since the paragraph above: app integration (`layer::LayerKind::Lvm`, a set holds several volumes, one disk per VG, `capabilities::all()` count 35, `lvm2` out of `PLANNED`), committed and rebased on `dev` (clean rebase, 17 commits); the 10-minute fuzz run of the lvm target (atlas-lvm `da1d956`, clean); screenshots of a VG and a degraded set, dark and light, in `X:\disk-atlas-testing\y5-v\shots`. Both trees are clean.
- decided (Julian, via manager, ask e12181827508ab): **thin pools, thin volumes and copy-on-write snapshots are deferred**; the cells stay "not read yet".
- missing: **write-through for linear and striped** (not started in code; design settled with the advisor): (1) share one address function (position -> leg, leg offset, length) between read and write in `mapped.rs`, give `Leg` an optional `Arc<dyn BlockTarget>`, `Mapped: BlockTarget` for linear/striped only, `flush` flushes every distinct leg; (2) `assemble_writable` over `Arc<dyn BlockTarget>` legs; `Member` gets `areas` (metadata area offset and size) so no mapped extent may touch a label or metadata area; (3) refuse when state is not `Complete`, `stale > 0`, any member has `damage`, `shared`, a PV seen twice (`assemble` drops duplicates silently today: count them), any segment of the LV that is not linear or striped, two LVs mapping the same physical extents, stripe size or leg offset not a multiple of the leg's sector size; (4) the app: `writing.rs::volume_target` returns `None` for `disk.set.is_some()` and `WriteTarget` is one path + start + len, so a multi-member target and the reopen of every member writable are needed, and the set rebuild in `sets.rs` (fingerprint per member) must not fire on our own writes while a writer holds the set; (5) Y4 bar: model test of random writes through the LV against a flat buffer that also asserts every byte outside the LV's extents is unchanged (this doubles as the writer fuzz target, 10 minutes), oracle in WSL after writing a whole ext image through the layer (`losetup`, `vgchange -ay`, `e2fsck -fn`, file hashes, hash of each PV's first `pe_start` bytes before and after), crash cuts (check `atlas-fs-core::testkit` for a reusable harness), `Overwrite` cell, README and `capabilities.md` in the same commit, commit-time advisor call mandatory. `Overwrite` stays `NotSupported` until then.
- missing: raid1 leg sync state from `rmeta`: a leg that is being rebuilt is read as if in sync and can serve stale bytes (the legacy mirror log is ignored too). Next unit should know this.
- missing: light screenshot of an MD set (only `sets-dark.png` exists); `docs/capabilities.md` regen after the final rebase (`DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib capabilities`); the gates (fmt, clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas`, atlas-lvm `--lib` with no features) were clean at the last commit but not re-run after the rebase.
- unverified: nothing of write-through exists, so nothing is claimed about it.
- Memory is low on this PC: `CARGO_BUILD_JOBS=2`, no parallel test runs.

NEXT: V2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## V2: write-through for linear and striped (2026-12-19, stopped by the supervisor at an account limit)

Decided (Julian, via manager, e1219172340174): **write-through for disk images only in V2**; a volume group on a physical disk stays read only and says why (the helper's write guard refuses a PV partition, and nothing checks that a Linux host has the group active).

Done:
- `atlas-lvm` (`main`): `assemble_writable` (`Volume::target`, `Volume::read_only`); one address function for read and write (`mapped.rs`); refused: degraded, stale, a PV twice, damaged metadata copy, shared, exported or read-only group, overlapping extents, snapshot origin and cow store, volumes others build on, locked volumes, non-linear/striped segments, extents reaching the label or a metadata area, `pe_start` differing from the PV header, stripes or segments off sector boundaries. Tests `tests/write.rs` (random writes against an independent address model, nothing else changed) and a hazard unit test; all tests with `DISK_ATLAS_LVM_FIXTURES`, clippy all features and `--lib` passed. Fuzz target `write` (seeds `X:\disk-atlas-testing\y5-v\fuzz-write-seeds`, `tools\fuzz-lvm-write.sh`): 601 s, 31128 runs, clean. README, CHANGELOG, capability `Overwrite` = generated images.
- `disk-atlas-lib`: `layer::assemble_writable`, `SetVolume::{target, read_only}`; `layer/write_tests.rs` passed with fixtures: ext4 written through lin2 and str2 reads back with the label, metadata and every byte outside the volume unchanged; crash cuts through the striped volume show no state a plain disk does not (`Fail`, `DropSilently`; TearSector not run).
- Outside checker `y5-v\tools\check-lvm-write.sh` (WSL root, input from `DISK_ATLAS_LVM_OUT`=`y5-v\write`): `vgck`, `e2fsck -fn`, file hashes and the other volume all good on both groups (`check-lvm-write.log`).
- App: `sets.rs` (`SetPart`, `SetSpan`, `SetTarget`, `write_in`, members reopened fresh when a set on images is rebuilt, writers closed before a set disk goes), `writing.rs` (`WriteTarget::set`, preflight checks each image, question adds a volume group note, `disk_is_writing` covers member disks). `cargo check -p disk-atlas --all-targets` passed before the last test-only edit.

**Open (current, 2026-12-19).**
- missing: the two new app tests in `sets/tests.rs` have never run (`cargo test -p disk-atlas sets::`; the build takes over 10 minutes here, run it in the background) -> V2
- missing: the commit-time advisor call for this writer change was NOT made (session ended first); do it before calling V2 done, and set the `Overwrite` cell back to not supported if it finds a data risk -> V2
- missing: screenshots dark and light of the write question, writing on, and a blocked tooltip (cloaked instance `y5-v`, test pipe `open_image` on copies of the lin2 images, right-click by PostMessage); then check the written copies with the WSL script -> V2
- missing: `docs/capabilities.md` not regenerated (`DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib capabilities`); gates (fmt ran; clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas` not run) -> V2
- missing: raid1 leg sync state from `rmeta` (a rebuilding leg can serve stale bytes; the mirror log is ignored); light screenshot of an MD set -> V2
- missing: a PV with no metadata copy (`--pvmetadatacopies 0`) is not grouped, so its group shows degraded and is not written -> V2
- unverified: physical disks, real devices and a `gptpv` write have not been tried -> hand-check

NEXT: V2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## V2: write-through checked in the window (2026-12-19, session 3)

Found at the start: the previous session had already run the two app tests (`cargo test -p disk-atlas sets::`: 11 passed), clippy for both crates, regenerated `docs/capabilities.md` and committed (`3e94d521`); in `atlas-lvm` it had also made a raid1 leg that is still being rebuilt unreadable (`249c416`, test in `tests/lvm.rs`) and a group that names a disk or volume twice read only (`8b9b9d6`, test in `tests/write.rs`). Only the progress entry was missing.

Done this session:
- Built `--features test-driver` and drove a cloaked instance `y5-v` (scratch profile, `experimental.enabled = true` in its settings file; boolean settings are `true`/`false`) on copies of the lin2 images in `X:\disk-atlas-testing\y5-v\ui`. Right-click on the volume `data` of "vglin (LVM)": the menu offers Enable writing; the question names the volume group ("the disk images the group lies on are changed. Do not have the group active on another system while writing is on"); after Enable writing the header says "writing on" and the row "Writing on"; New folder through the pipe wrote "New folder" through the layer; Turn writing off. The two written copies passed `tools\check-ui.sh` (WSL root: `vgck`, `e2fsck -fn`, `big.bin` and `folder/note.txt` hashes, the other volume unchanged; `New folder` is in the listing) -> `check-ui.log` result 0.
- Screenshots in `X:\disk-atlas-testing\y5-v\shots`: `lvm-write-question-dark/light.png`, `lvm-writing-on-dark/light.png`, `lvm-write-blocked-light.png` (a snapshot origin in `vgcow`: Enable writing is greyed). **Not got:** the tooltip with the reason and a dark blocked shot; hover needs the real mouse and the window is cloaked (PostMessage moves do not hover). The text itself is covered by `sets::tests::what_may_not_be_written_says_why`.
- A light screenshot of an MD set was not taken (only the dark one exists); low value, left.
- Gates: `cargo fmt --all --check` clean in both repos, both trees clean.

Left on purpose (recorded, safe by refusal):
- A PV made with `--pvmetadatacopies 0` carries no metadata, so the app cannot say which group it belongs to (LVM finds it by the UUID listed in the other PVs' metadata): its group shows degraded and is read only. Fix in `atlas-lvm::assemble` plus the grouping step in the app; no data risk.
- A volume group on a physical disk is read only by Julian's decision (via manager).
- Thin pools, thin volumes and copy-on-write snapshots are deferred (Julian).
- TearSector crash cut on the striped volume was not run.

**Advisor commit-time review (made; outcome).** Two blocking points, both settled:
- A PV inside a GPT partition (`gptpv`): new test `layer::write_tests::a_volume_on_a_partition_writes_inside_the_partition_and_nowhere_else` (ext4 written through the volume; every byte before and after the volume's extents, both GPT copies included, unchanged; putting the volume's own bytes back restores the disk exactly) passed with the fixtures; the written image passed `tools\check-gptpv.sh` (`sgdisk -v` no problems, `vgck`, `e2fsck -fn`, file hashes; `check-gptpv.log`).
- Two writers on one image: each writer opens the group's images itself and a qcow2 or sparse member has its own tables, so `Sources::write_offer` now blocks a second volume of the same group while one has writing on ("Writing is on for X of this volume group: turn it off first"). Seen in the window (`shots\lvm-write-blocked-dark.png`: `second` greyed with `data` on). No unit test (it needs the GPUI context).
- Fuzz recency: the write target's 601 s run (`fuzz-lvm-write2.log`, 40562 runs) started after the last source change; the read target was re-run after the raid1 and group changes: 601 s, 1472411 runs, clean (`fuzz-lvm2.log`). Clippy `-D warnings`: atlas-lvm `--lib`, atlas-lvm all targets and features, `disk-atlas-lib` and `disk-atlas` all targets and features: clean. fmt clean. Commit `df2fa72d`.
- Not done: the hover tooltip with the reason (needs the real mouse; the greyed item is visible without it), the light MD-set screenshot.

**Open.** (2026-12-19; nothing blocks V2, the items are unverified or later)
- unverified: a physical disk or real device is never written (decision); a VHDX/qcow2 member write through a group has not been tried (the one-volume-at-a-time rule is why that is safe, but no such image was written) -> hand-check (Julian, after the lanes merge)
- later (not blocking, owner V2 follow-up or Z): PV with no metadata copy (`--pvmetadatacopies 0`), TearSector crash cut on the striped volume, blocked-item tooltip screenshot, light MD set screenshot

NEXT: V3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## V2: the leftovers fixed (2026-12-19, session 4, resumed after a system crash)

The manager sent the V2 hand-off back (e12192052080ec: fix the items now, rewrite the Open block). The crashed session had started on them; this one finished them.

- **A PV with no metadata copy** (`--pvmetadatacopies 0`, or areas flagged ignored): `atlas_lvm::adopt_orphans` places it in the group whose newest metadata lists it, so the group reads and is listed complete. A PV two groups list stays out, and a blank area that is not flagged ignored means "in no group". **Such a group is never written.** The commit-time advisor review found the hole in writing it: an old copy of the other PV plus the current bare PV, since moved to another group, reads as whole and current, and nothing on the bare PV can show otherwise. `atlas-lvm` `26c8861`, `ea71be5` (`main`); app and lib in the two V2 commits before this entry.
- **Image members:** written through fixed VHD (footers unchanged) and sparse qcow2 (read back by our reader; `qemu-img check`, `vgck`, `e2fsck -fn` and file hashes clean). A VHDX member is refused before anything is opened.
- **TearSector crash cut** on the striped volume: run, no state through the volume that a plain disk does not show. The cuts that fail to mount fail on the plain disk too (ext superblock checksum), the torn-superblock caveat already accepted in the ext rows of `y4-progress/release.md`.
- **Outside checker** (`tools\check-lvm-write.sh`, `check-lvm-write4.log`): lin2, str2 and the qcow2 pair pass, result 0.
- **Fuzz** on the final code: writer target 601 s, 49,979 runs (`fuzz-lvm-write4.log`, half of its inputs now adopt a bare PV); read target 601 s, 1,858,180 runs (`fuzz-lvm4.log`); no crash.
- **Gates:** 12 layer tests, 12 app set tests, the capability tests, clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas`, fmt; atlas-lvm all tests with the `lvm`-made fixtures, clippy all targets and `--lib`.
- **Screenshots** (`y5-v\shots`): the RAID 1 set light (`sets-light.png`), the bare-PV group light and dark (`lvm-nomda-*.png`), the greyed Enable writing of a snapshot origin dark (`lvm-snapshot-blocked-dark.png`). The tooltip needs the real mouse and the PC was in use, so it was not moved.
- **Standing decisions, not open work:** a volume group on a physical disk is read only; thin pools, thin volumes and copy-on-write snapshots are deferred.

**Open.**
- unverified: the reason tooltip on a greyed Enable writing item has not been seen with a real mouse -> hand-check
- unverified: a volume group on a physical disk or real device has not been tried on real hardware -> hand-check
- unverified: writing through a group whose members are DMG, sparse image or sparse bundle files has not been run -> hand-check

NEXT: V3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## V3: atlas-raid (2026-12-20, session 2 after a crash; the first left `geometry.rs` uncommitted)

Found at the start: `atlas-raid-y5v` held an uncommitted `geometry.rs` (address functions for every level, never compiled: no `mod`) and superblock flags; 46 `mdadm`-made arrays with the kernel's own read of each (`X:\disk-atlas-testing\y5-v\md-levels`, `tools\mk-md-levels.sh`). Committed as it was, then built on it.

- **Reading** RAID 0, 1, 4, 5, 6 and 10, every layout `mdadm` makes (RAID 0 one zone or several, original and alternate; RAID 5 and 6 all rotations and the DDF three, RAID 6 with Q last; RAID 10 near, far, offset, odd member counts), 0.90, 1.0, 1.1 and 1.2. A missing member is rebuilt from parity (XOR; GF(2^8) P and Q for RAID 6 with one or two gone) or read from its copy. `tests/levels.rs` compares **50 arrays byte for byte** with what the kernel read, whole, in odd pieces, and with every single member left out (every pair for RAID 6 and 10): all pass, the geometry written the session before needed no fix. Refused, with the reason in `why_unreadable`: reshaping, unknown feature bits, a journal not replayed, a parity array degraded and not cleanly shut down (its parity may be stale), a used size of 0 or past a member, a chunk that is not a power of two, a layout nobody defined, RAID 0 with a member missing, RAID 10 where a chunk lost every copy. Array length is the superblock's used size (what `mdadm` reports), not the whole data area; the old RAID 1 test that expected the data area was wrong (`r1v10`) and is fixed.
- **Writing** RAID 0, 1 and 10 through to the members (`assemble_writable`; parity arrays stay read only). Allowed only for a complete array, every member in step, shut down cleanly, no journal, **no write-intent bitmap** (see Open), little-endian 0.90, same sector size. **Julian's decision via manager (e1220150528048): mark dirty while writing.** RAID 1 and 10: before the first data byte, every member's superblock gets events+1 and the clean flag off (resync offset 0 in 1.x, state bit 0 in 0.90, checksum redone), written and flushed all or none (old blocks put back on failure); after the last handle is dropped and the members are flushed, the same again with clean on. A cut leaves a dirty array that Linux resyncs. RAID 0 has no copy to disagree and is never marked. Only superblock bytes outside the data areas change (`tests/write.rs` checks every other byte of every member).
- **Tests** (`atlas-raid`): model test of 300 random writes against a flat buffer on 10 arrays; a power cut at ~40 points (a global write counter, writes after it lost, so marking and restoring are cut too) never leaves differing copies in an array marked clean, and 10+ cuts do leave differing copies (not vacuous); arrays refused for writing say why (bitmap fixtures `r1bm12`, `r1bm10`, parity, degraded). **Kernel oracle** `tools\check-md-write.sh` (`check-md-write.log`, result 0): images written through the layer and closed read the same as the model through `mdadm --assemble`, no resync starts, `mismatch_cnt` 0 after a `check` on all 7 arrays that have copies, superblocks clean; the images abandoned mid-session (`-crash`, superblocks still dirty) are resynchronised by the kernel and also end with mismatch 0 and the right bytes.
- **Fuzz** `fuzz/fuzz_targets/array.rs` (hostile level, layout, chunk, size, slots, flags and members, assemble for reading and writing, reads at the edges, writes, close): 601 s, 1,066,518 runs, clean (`fuzz-raid-array.log`; the older `members` target is unchanged). Gates: clippy `-D warnings` all targets and features and `--lib` no features, fmt; unit tests 13, `tests/levels.rs` 104 s in debug.
- **App.** `layer::assemble_writable` takes MD sets; `Set` gained `target` and `read_only` (an MD set carries `why_not_writable` even when assembled for reading, so the menu can grey Enable writing with the reason before anything is opened). In `sets.rs` an MD array is one span with the set's `read_only`; `write_in`, `open_read`, `open_writable` and the fresh reopen follow, the one-volume-at-a-time rule covers it ("of this set"), and the Enable writing question names a Linux RAID set and says the superblocks are marked until writing is turned off. Rebased on dev after lane W's W4 (Dynamic Disks, Spaces, Fusion): conflicts in `layer/mod.rs`, `sets.rs`, `sets/tests.rs` resolved, `is_writable` now includes MD. Tests: `layer::tests::a_mirror_is_written_through_both_legs_and_an_unclean_one_says_why_not`, `sets::tests::a_mirror_on_images_is_written_into_both_and_an_unclean_one_says_why_not`.
- **Window** (scratch profile `y5-v`, pid-targeted, cloaked): the two images of a RAID 1 listed as "r1v12 (RAID 1)"; right-click on its volume offers Enable writing; the question (dark `raid1-question-dark.png`, light `raid1-question-light.png`) names the RAID set (an earlier shot said "LVM volume group" and was fixed); after Enable writing the header says "writing on" and the row "Writing on", New folder through the pipe (`raid1-writing-on-dark/light.png`), Turn writing off. The two written images passed `tools\check-ui-raid.sh` (`check-ui-raid.log`, result 0: clean, no resync, mismatch 0, `e2fsck -fn`, file hashes, `New folder` present). Settings theme put back to dark. Shots in `X:\disk-atlas-testing\y5-v\shots`.
- Rows: `docs/capabilities.md` regenerated (it also moves other lanes' rows); `atlas-raid` README and CHANGELOG say the same (table generated). `atlas-raid` is on its `main` (fast-forwarded from `y5-v`, last commit `63d57d2`); nothing is published or pushed. **No speed claim is made**: the parity reader reads chunk by chunk on one thread and was not measured.

**Open.**
- unverified: writing a RAID set whose members are DMG, sparse image, qcow2 or VHDX files, and any RAID on a real disk or device (physical members stay read only by decision) -> hand-check (Julian, after the lanes merge)
- unverified: Linux booting from or mounting an array Disk Atlas wrote on real hardware; the kernel oracle ran on loop devices over images in WSL only -> hand-check
- later (not blocking, owner V follow-up): arrays with a write-intent bitmap are read only for writing (mdadm gives arrays over 100 GB one by default, so big real arrays stay read only until the bitmap is kept in step; the dirty/clean marking is not enough for them); members with 4 KiB sectors were not tried (writing requires all members' sector sizes equal); `linear` and multipath are not read; reshaping and journal replay are refused, not handled; read speed of parity arrays is unmeasured (single thread, chunk by chunk)

NEXT: V4
MODEL: sonnet   ADVISOR: opus   EFFORT: medium

## V3: the commit-time review and its fixes (2026-12-23, resumed without a hand-off)

Found at the start: V3 was complete and committed, but the commit-time advisor review that a layer's write path needs had not been made. Made it now. It found real holes; all are fixed. The Open block below replaces the one above.

- **`atlas-raid`** (`main`, `4bd8793`): a failed flush keeps the array marked dirty (a later good flush used to allow "clean"); two disks claiming one place (a copy of a member) refuse writing, and an old copy listed first no longer shadows the current member; a member the newest superblock does not list in its place counts as behind, so two mirror halves that ran apart to the same event count are not used together; every member, not only the newest, must be clean with no bitmap or journal. 16 unit tests; levels, mdadm and write tests with the fixtures; kernel oracle result 0 (`check-md-write2.log`); `array` fuzz target 601 s, 948,412 runs, clean (`fuzz-raid-array2.log`); clippy all targets and features and `--lib`, fmt.
- **One writer per image** (`35101865`). Writers open their image themselves, so two on one qcow2, sparse image or sparse bundle would each hold their own allocation tables. Blocked for sets (V3's part) and, **by Julian's decision** (via manager, e12231110061f9, "Fix in V3 now"), for two ordinary partitions of one image, which predates V3. Volumes of one APFS container share a writer and are not blocked. **As decided this also covers raw images**, where two partitions could safely be written at once before: they are now one at a time. Test `a_second_writer_never_opens_an_image_that_is_being_written`; seen in the window on a two-partition qcow2, dark and light (`shots\two-*.png`): Enable writing greyed on `beta` while `alpha` is written, offered again after.
- **RAID 1 written through fixed VHD and qcow2 members** (`layer::write_tests::a_mirror_on_vhd_and_qcow2_members_is_written_through`): `qemu-img check` clean, `mdadm` assembles both with the expected bytes, no resync, mismatch 0 (`check-md-images.log`).
- **Gates** on `dev` at `7f8da8f1`: app set tests 16, `write_` 5, layer tests 18, clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas` (all targets and features), fmt: clean. Built against clean checkouts of `atlas-spaces` `5f6737a` and `atlas-wim` `e8dd464`, because other lanes had uncommitted work in those crates' `main`.
- **Test data** (Julian's rule, 2026-12-22): V3's generated images and build folders are deleted at this hand-off. To remake: `tools\mk-md-levels.sh` (WSL root, 50 arrays), `tools\mk-md-qcow2.sh`, `tools\mk-two-parts.sh`. V1's and V2's images are left for Z's list.

**Open.**
- unverified: an array Disk Atlas wrote has not been booted or mounted on real hardware; physical members stay read only by decision -> hand-check
- unverified: writing a set whose members are DMG, sparse image or sparse bundle files -> hand-check
- unverified: the reason tooltip on a greyed Enable writing item needs a real mouse -> hand-check
- asked (not blocking): arrays with a write-intent bitmap, keep read only or add bitmap writing -> Julian via manager
- not V's, seen in the gates: two capability tests fail on `dev`: `docs/capabilities.md` is out of date (HFS, HFS+, XFS rows) and `tools/y5/hfs-native.sh`, which an `atlas-hfsplus` proof names, is not on `dev` -> N, Z
- later: 4 KiB member sectors not tried (writing needs equal sector sizes); `linear` and multipath not read; reshaping and journal replay refused; parity read speed unmeasured

NEXT: V4
MODEL: sonnet   ADVISOR: opus   EFFORT: medium

**Stall, 2026-12-23 13:00 to 13:50** (manager asked): my `atlas-raid` test run was not waiting on a lock. A new test helper scanned a whole image once per byte compared (quadratic), so the `write` tests spun for 53 CPU-minutes. Stopped my own run, fixed the test, reran. Julian meanwhile decided **add bitmap writing** (e1223124412231) and **allow raw and fixed VHD again** (e12231246069b3): both in progress, this entry and its Open block are rewritten when done.
