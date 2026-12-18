# Y5 lane W progress

## A1 gap list for lane W (generated from the capability descriptions, 2026-12-15)

**Tier 3 missing feature or limit**

- Core Storage, read side, MultiDevice: not supported (Fusion Drive (lane W))

## W1: Fusion Drive (2026-12-18)

**Done and committed** (both crate repos under `Libraries\Rust`, sibling worktrees on branch `y5-w`):

- `atlas-corestorage-y5w` @ `595a449`: `open_group(members)`, `open_group_with_limits`, `mount_group`; `CoreStorage::headers/group_members/is_group`. Members in any order, matched by the volume group descriptor's `lvg.physicalVolumes` list (header 0x0011 data offsets 160/164, plist at the descriptor). Each member has its own key and UUID for the metadata it holds; the segment's PV index counts in the list; missing member = that volume `Unsupported` ("a physical volume of this group is missing ... Fusion"), the others open; metadata found on the other member's copy when the primary's disk is missing. A group is read only (`open_writable` volumes refuse with `ReadOnly`; `LogicalVolume::plan` refuses `pv != 0`). New `testkit::build_group`, `group_tests.rs` (8 tests), fuzz target `open_group` (+ `group_seeds`). **The real FileVault 2 sample confirms the list offsets** (`group_members() == [header UUID]`), and both real-sample tests still pass. Capabilities: MultiDevice read = generated images (no oracle); write = not supported. README, CHANGELOG, lib docs updated. fmt, clippy (all features and `--lib` no features), `cargo test` all green.
- `atlas-apfs-y5w` @ `bda3fb4`: `mount_fusion`, `mount_fusion_with(FusionOptions { allow_unflushed_cache })`; new `src/fusion.rs` (tier-2 marker `0x4000000000000000 >> log2(bs)`, middle tree read into an overlay of DIRTY|TENANT runs, write-back cache state check, `main_hint` from the Fusion UUID's top bit at either end), `Blocks::{with_tier2, contains, read_bytes}`, `Container::open_fusion` (tries the hinted order, then the other: the order that gives a verifying checkpoint wins), file content reads go through `Blocks::read_bytes` so extents on the second device and cached runs read right; a tier-2 read before the overlay is installed is refused. Opening one device says "the other device of the Fusion Drive is missing"; the writer still refuses (`write_check` -> ReadOnly/Unsupported). New `fusion_testkit.rs` (`make_fusion`), `fusion_tests.rs` (8 tests: both device orders, both UUID-bit ends, keys with and without the marker, flags 0/1/2/3, wrong pairs, pending cache refused/allowed, hostile tree, cut device, byte-flip sweep), fuzz target `apfs_fusion` (`fuzzing::fusion`, seeds in `fuzz_seeds.rs`). Capabilities: MultiDevice read = generated images. fmt, clippy (both ways), `cargo test --lib fusion` green (8/8). **The full `cargo test` of atlas-apfs was started and not seen to finish** (memory limit `CARGO_BUILD_JOBS=2`, `--test-threads=2`): re-run it first.

**Finished (session 3, 2026-12-18), W1 is done:**

- The full `atlas-apfs` suite passes (190 passed, 43 ignored). Commit-time advisor call made.
- Found and fixed in `atlas-apfs` @ `e15d33f`: the hard drive of a Fusion Drive opened alone said "corrupt superblock" (the descriptor-area check ran before the Fusion check). Both halves now say the other device is missing, and the test pins `write_check`'s refusal for both.
- The write-path change in both crates is refusal only. `write_tests.rs` changed only for the new `pv` field and `members` list, so single-disk writes are unchanged; Y4's release bar (outside checker, writer fuzzing) does not apply.
- Both crates' `main` fast-forwarded: `atlas-corestorage` @ `595a449`, `atlas-apfs` @ `e15d33f` (before N3, by the manager's decision e1218131358965: N3 rebases onto it).
- `docs/capabilities.md` regenerated after a rebase on `dev`. It also carries the NTFS Encryption row (N2b) and the exFAT rows (M2) from those crates' committed `main`; a conflict there is settled by regenerating.
- The old question e1218125906310 (a permission prompt of the earlier session) no longer applies.

NEXT: W2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

**Open**
- unverified: no real Fusion Drive and no Mac oracle: every Fusion cell is *generated images*, built from Apple's *Apple File System Reference* (2020-06-22) and the FVDE specification; a real Fusion disk (a later hand-check) must confirm all items below -> hand-check
- unverified: which byte holds the "highest bit" of `nx_fusion_uuid` (both ends accepted, the verifying checkpoint decides) -> hand-check
- unverified: `fmv_length` is read as a count of blocks (the reference gives no unit) and `fmv_lba` and the key as block numbers (the key with or without the marker); entries with neither DIRTY nor TENANT are ignored (a clean cached copy equals the hard drive) -> hand-check
- unverified: the write-back cache state: "nothing pending" is `fwp_stableHeadOffset == fwp_stableTailOffset` (bytes 56 and 64 of `fusion_wbc_phys_t`); a cache that differs, or whose object the checkpoint does not map, is refused. It may refuse clean real drives; `FusionOptions::allow_unflushed_cache` reads anyway (stale blocks possible). The WBC list entries (`fwle_*`) are not read -> hand-check, then W4
- unverified: Core Storage Fusion: the order of `lvg.physicalVolumes` is the physical volume index order (the spec says "0 is the first physical volume"); each member's metadata is encrypted with its own header key and UUID; per-member entries in the `0x0405` table and the `check_areas` cross-check are skipped for groups -> hand-check
- missing: an encrypted Fusion boot volume (the `0x0505` extent table) is still refused -> W4 (needs a published sample; none exists)
- missing: the app does not open a Fusion Drive yet: `crates/lib` `fs/`, `io/`, the sidebar and disk view must group the two disks (APFS by `nx_fusion_uuid`'s low 127 bits, Core Storage by the group UUID in the header) and call `mount_fusion` / `mount_group`, and show a missing disk as degraded. This is the layer stack in the open path, owned by V (V1 is committed on `y5-v-layers`, not on `dev` yet on 2026-12-18) -> W4 (after V1 is on `dev`)
- missing: a test that a two-device APFS pair is refused by the explorer's write path in the app (the crate refuses; the app has no path to it yet) -> W4
- unverified: 10 minutes of the new fuzz targets (`open_group` in atlas-corestorage, `apfs_fusion` in atlas-apfs): cargo-fuzz needs Linux or macOS nightly; run both in WSL -> W4
- fixed: nothing found wrong in existing code; the old test that expected "several physical volumes" now expects "another physical volume" (the message changed)
