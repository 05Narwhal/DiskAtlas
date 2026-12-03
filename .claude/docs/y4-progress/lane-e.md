# Y4 lane E: ext, qcow2, archives

## E0: `atlas-ext` and the reader (2026-12-02/03)

**Built.**
- New crate `Libraries\Rust\atlas-ext` (GPL-3.0-or-later, Julian e12022048494ca; `26.1.0-a`; `main` at `db5cb5b`, from the sibling worktree `atlas-ext-y4e`, branch `y4-e`). An own reader replaces the third-party `ext4-view`: groups (`flex_bg`, `meta_bg`, `64bit`), extent trees and block maps, linear / htree / inline / casefold folders, inline data, xattrs, fast and slow links, `metadata_csum` and `gdt_csum` checks, JBD2 replay in memory, `extents`, `allocation_map`, `xattrs`, `orphans()`, `unknown_write_features()` (for E5's refusals).
- App: `fs/ext/` and `vendor/ext4-view` are gone; `fs/mod.rs` re-exports `atlas_ext as ext`; stubs `fs/ext_tests.rs`, `fs/ext_fuzz_seeds.rs`; `tools/fuzz-all.sh` gives `ext_mount` 4 MiB inputs. Node ids are inode numbers now (root 2); old saved ext indexes are retired, because the volume path compares the whole identity and `change` differs.

**Verified.** `examples/walk` equals the kernel's manifest on 16 images (list and measurements: `design/y4-writers.md` "Changes during build", E0); crate: 18 tests, clippy clean with and without features; app: `cargo check --workspace --all-targets`, `disk-atlas-lib` clippy, `cargo fmt --check`, 680 engine tests (before the rebase on F0's commits; the 3 ext tests again after it). Fuzz: the crate's `mount` target 601 s, 31 983 runs, no finding.

**Advisor.** Moment 1 (own reader, slices, traps); moment 3 before the app commit (shared files: root `Cargo.toml`, `fs/mod.rs`): its checks are done (ignorable folding against `debugfs`, saved-index keys, provenance note and question, README claims, depth-2 extent tree confirmed).

**Julian.** e12022048494ca: new crates GPL-3.0-or-later. e120309313121a (clean room, details from prior knowledge proven by measurement): "Acceptable: verified by measurement is enough".

**For E1.** E1 runs after F1, which was not on `dev` when E0 ended: rebase on `dev` first and wait for it. Work in `.worktrees/y4-e` and `atlas-ext-y4e` (both kept). `Volume`, `Superblock`, `Group` and `Inode` in the crate are read-only views; the group parser keeps only what reading needs, so E1 adds the counts and flags. WSL: `cargo` and `cargo-fuzz` are the default user's (`bash -l`), not root's; scripts `X:\disk-atlas-testing\y4-e\e0\` (`make.sh` makes the 16-image matrix, `fuzz.sh`). The kernel there cannot mount casefold volumes.

**Open.**
- unverified: Julian's relicensing request, relayed by the manager during E0, in his words: "oh could you also change high-value atlas-* packages like NTFS and APFS with a lot of efort put into read and write into the same GPL or later licensce you just sent to lane E?" (meaning GPL-3.0-or-later). Not part of E0. Note for Z: before editing, Z lists the existing atlas-* crates it proposes to relicense (NTFS, APFS and others with substantial read and write work) and gets Julian's OK on that list through ask.ps1, before Publish; already published MIT/Apache versions stay under that licence -> Z
- unverified: casefold folders checked only against an e2fsprogs-built image (`mke2fs -d`, `debugfs`, `e2fsck -fyD`), never a kernel's: the WSL kernel has no `CONFIG_UNICODE`; use Kali's stock kernel in QEMU as lane X does -> E3
- unverified: `Ext::orphans()` (superblock chain and orphan file) never run on a volume with a real orphan -> E5
- unverified: `bigalloc`, attribute values in their own inodes, `largedir`, `mmp`, block sizes other than 1 and 4 KiB: accepted at mount, never exercised on a real image -> E5
- unverified: ext in the running app (listing, disk-strip shading, selection marks, the new node ids) not looked at -> E5
- unverified: the app's `fuzz/ext_mount` target not rebuilt or run since the switch (the fuzz crate's atlas paths are Windows paths; only the crate's own target ran) -> E5
