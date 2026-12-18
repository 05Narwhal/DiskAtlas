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

**Open.**
- missing: **app integration** (nothing of atlas-lvm is in `disk-atlas-lib` yet): `layer::LayerKind::Lvm`, `Member::Lvm`, a set may hold several volumes (`Set.volumes`), `scan_set` builds a disk whose volumes are the LVs (each laid out and mounted on its own source), key = vg uuid, a PV with no VG (or all areas damaged) is a plain member with text and no set, `superblock_at` = `Member::super_offset`, `Cargo.toml` entries, `capabilities::all()` count 35 and `lvm2` removed from `PLANNED`. Keep MD on the single-source path.
- missing: thin pools and thin snapshots read (clean room: `thin_dump` output and hexdumps of the `thin` fixture only), old-style copy-on-write snapshots read (fixture `cow`): today listed as unavailable ("not read yet"); capability cell says so. If not learnable in budget, send a `-Category scope` ask.
- missing: raid1 leg sync state from `rmeta` (a leg being rebuilt is read as if in sync); legacy mirror log ignored.
- missing: write-through for linear and striped (refuse when the group is incomplete, metadata disagree, `shared`/lock_type, or the LV is not linear/striped; Y4 bar: fsck after `vgchange -ay`, metadata areas byte-identical, crash cuts, 10 min fuzz; commit-time advisor call). `Overwrite` stays `NotSupported` until then.
- missing: run the fuzz target 10 minutes (`X:\disk-atlas-testing\y5-v\tools\fuzz-raid.sh` is the model); screenshots dark and light of an MD set and an LVM VG (images in `y5-v\md` and `y5-v\lvm`); `docs/capabilities.md` regen after rebasing (`DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib capabilities`); V1's A-lane proof-test failure is not V's.
- unverified: the sidebar and disk view with any set (never run in the window) -> V
- Memory is low on this PC: `CARGO_BUILD_JOBS=2`, no parallel test runs.

NEXT: V2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

**Correction (later session, 2026-12-18): the Open block above is stale.** Done and committed: app integration (`950234b3`, now rebased), the 10-minute lvm fuzz run (atlas-lvm `da1d956`), screenshots of the VG (dark and light) and a degraded set in `X:\disk-atlas-testing\y5-v\shots`. Still open: thin pools and thin snapshots, copy-on-write snapshots, raid1 leg sync state, write-through, light screenshot of an MD set, capabilities regen.
