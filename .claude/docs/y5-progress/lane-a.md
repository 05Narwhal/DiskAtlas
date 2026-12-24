# Y5 lane A progress

## A1: capability discovery and the matrix (2026-12-15)

**Done.** What was built, and where it lives:

- `atlas-fs-core::capability` (fast-forwarded into the crate's `main`, additive, version unchanged): `Capabilities` (id, name, `Kind`, crate, read and write `Cell`s, limits, `NameRule`), `Feature`, `Level` (not applicable, not supported, partial, implemented, generated images, real images, real devices), `validate`, `render_table`, `render_matrix`, `sync_block` and `sync_file`. Read and write sides are separate; "n/a" is not a gap, "not supported" and "partial" are. Q4's name rule is the `NameRule` field (max length with its unit, encoding, refused characters); a format's rule is filled where I knew it (HFS, HFS+, NTFS, exFAT, FAT) and left out elsewhere.
- Each of 30 `atlas-*` crates exports `CAPABILITIES` (`src/capabilities.rs`), has a test `tests/capabilities.rs` that validates it and fails when the README table between `<!-- capabilities:<crate> -->` markers is out of date (rewrite with `DISK_ATLAS_UPDATE_CAPABILITIES=1`), and a generated "Capabilities" section in its README. Every crate's branch `y5-a` was fast-forwarded into its `main` (sibling worktrees `atlas-<crate>-y5a`); nothing pushed or published.
- `crates/lib/src/fs/capabilities.rs`: `all()`, `by_id`, `for_content` (a lookup by probe content for the app and Q4), the `PLANNED` records (LVM2, MD, ZFS, Storage Spaces, LDM, Fusion, MFS, ReFS, UFS, bcachefs, NILFS2, JFS, BeFS, HAMMER2, WIM, EROFS, Android sparse: they claim nothing), `render_page`, and five tests: every description sound, every probed content described, `WRITERS` and the descriptions agree both ways, every `release:` / `doc:` / `test:` proof points at something that exists, `docs/capabilities.md` current. `docs/capabilities.md` is generated.
- Gap lists by lane: `lane-a.md` (below), `lane-n.md`, `lane-l.md`, `lane-m.md`, `lane-r.md`, `lane-w.md` (the other lanes append their entries under it). Ranked tier 1 (a write path that is partial or unproven), tier 2 (the verify-after-write and repair contracts), tier 3 (missing features and limits).

**Gates:** `cargo fmt` clean; clippy `-D warnings` clean for fs-core (all targets and features, and `--lib` with no features), for every crate (both forms) and for `disk-atlas-lib --lib`; the 7 fs-core, 30 crate and 5 app tests pass. No `Cargo.toml` change in this repo (the app already depends on the crates by path, and the new items are additive).

**How honest the evidence is.** Cells were filled from `y4-progress/release.md` (every `release:` proof is a real row, checked by a test), the `WRITERS` notes, the READMEs and the probe, not from reading the crates' source. A cell with no release row is `implemented` (the code exists and is used) and nothing stronger; the read side of a format with a writer is `generated images` or better only through its release row (read back is part of the bar). A1 did not read the code: cells the notes call "lane N audits" and the like (NTFS ACLs, alternate-stream writes, `$LogFile`; ext and Btrfs depth; HFS+ ACLs) are what the lead's audit and the plan said to check, **not findings**; the owning lane's first step is to confirm or correct them. READMEs of several crates still say "read-only" or "no public write API" above the generated table (NTFS, ext, HFS+...): the prose is stale, the table is current.

**Open.**
- missing: `test:` proofs (the kind is supported and checked, none used yet) and the upgrade of `implemented` read cells (ISO 9660, SquashFS, cramfs, DC42, VHD, VMDK, VDI, archives, partition maps) to `generated images` or `real images` through the differential harness -> A2
- missing: verify-after-write in the write contract and its Settings row (every writer's `VerifyAfterWrite` cell is `not supported`) -> A2
- missing: the repair-inside-a-write contract and `RepairInWrite` for FAT (lost clusters, stale FSInfo), then exFAT (bitmap and free-count mismatch) -> M1
- missing: `RepairInWrite` for exFAT -> M2
- missing: name rules (`NameRule`) for every format but HFS, HFS+, NTFS, exFAT and FAT, from each writer's limits -> Q4
- missing: NTFS `$LogFile` (read replay and write) and the ACL and alternate-stream cells -> N1
- unverified: NTFS ACL and EFS cells (a plan item A1 did not confirm by reading code) -> N2
- unverified: HFS+ ACL cell and the stale README prose above the generated tables of HFS+ and NTFS ("read-only") -> N4
- unverified: ext and Btrfs depth cells ("lane L audits": ACL and xattr preservation, Btrfs snapshots and multi-device) and the stale ext README prose ("no public write API") -> L1
- unverified: `implemented` cells and cells proven only by `release.md` were not re-run in A1; the evidence is the Y4 release rows, the `WRITERS` notes and the READMEs -> A2
- unverified: a defaulted `FileSystem::capabilities()` method was not added (the lookup is by probe content); A3 decided to add it with the additive set (api-review.md item 9) -> A4
- unverified: the website's capability page (fed from `docs/capabilities.md`) is not built or published; nothing is pushed by rule -> Z

## Gap list for lane A (the formats it owns: images, encryption layers, small filesystems) (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- Amiga OFS and FFS, write side, HardLinks: not supported (refused (Julian, 2026-12-13))
- QEMU qcow2, write side, CrashSafety: partial (qemu-img check reports leaks only after cuts (exit 3), as qemu's own writers do)

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- SquashFS 4, write side, VerifyAfterWrite: not supported (the rebuilt image is not read back: unit A6)
- cramfs, write side, VerifyAfterWrite: not supported (the rebuilt image is not read back: unit A6)

**Tier 3 missing feature or limit**

- ISO 9660, write side, Create: not supported (an ISO image is authored whole (see atlas-optical); there is no in-place writer)
- Amiga OFS and FFS, read side, HardLinks: partial (listed as other entries and not opened)
- Optical drives and burning, write side, Burn on a real drive: not supported (a real burner is a hand-check (no burner to test on))
- LUKS1 and LUKS2, write side, CreateNew: not supported (making a LUKS volume is disk management (P4))
- BitLocker, read side, TPM and key-file protectors: not supported
- BitLocker, write side, CreateNew: not supported (encrypting a volume is disk management (P4))
- VeraCrypt and TrueCrypt, read side, Serpent and Twofish TrueCrypt: partial (read back only; no outside check)
- VeraCrypt and TrueCrypt, write side, CreateNew: not supported (creating a container is disk management (P4))
- Core Storage, write side, Writes into unmapped space: not supported (refused by decision (Julian e1214121156f96))
- Apple disk images (UDIF .dmg), read side, Encryption: not supported (encrypted .dmg files)
- Apple disk images (UDIF .dmg), write side, ImageCompression: partial (written images are tested as zlib only)
- VHD and VHDX, write side, Overwrite: partial (fixed VHD through the raw path; dynamic and differencing images are read-only)


## A2: P0 gaps (2026-12-15)

**Done.**

- **Verify after write** (the write contract, `atlas-fs-core::verify`, fast-forwarded into the crate's `main`): `Tee` (fingerprints the source while it streams out: one pass, no second read of the host file), `Fingerprinter`, `read_back`, `VerifyPolicy` (`Auto` = on for every writer not proven on real devices, `Always` = the setting), `Error::VerifyFailed` (names the file). The app side is `disk_atlas_lib::fs::verify` (`required(format)`: NTFS on Windows is trusted, every other writer is read back; a test checks the policy against the matrix's `RealDevices` cells). The copy-in path in `crates/app/src/state/hfs_writer.rs` (every writer shares it) tees each file, commits the batch, then reads every file back from the volume and compares length and fingerprint; a difference stops the job and names the file. **Error path:** every `batch` of the writers commits the files that were finished when the closure fails or is cancelled (HFS+ says so in code; APFS and Btrfs flush pending work; NTFS may drop uncommitted work after a failed mutating step), so the finished files are read back too; when the batch itself failed, a file that is no longer on the volume is skipped and the batch's own error (a cancel) is returned, a file that is there and differs still outranks it (test `a_batch_that_fails_after_some_files_reports_its_own_error_and_the_finished_files_are_checked`). **Other write paths:** `create_file`, `create_file_with` and every copy in the app are in `hfs_writer.rs` (`copy_in`, `copy_within`), both read back; the app has no other call that writes file data (an APFS clone shares extents and writes none; a rebuilt image or a disc is checked when rebuilt or burned, which A6 covers for SquashFS and cramfs). Settings row `disks.verify_always` ("Verify every write", off by default; the app sets the policy at start and on every settings change). Test: `a_copy_that_reads_back_wrong_stops_and_names_the_file`. Every writer's `VerifyAfterWrite` cell is `implemented` with that `test:` proof, **except SquashFS and cramfs** (their rebuilt image is not read back; a copy into the pending overlay reads from its own source and proves nothing) -> A6.
- **`test:` proofs** are now in use (the verify cells above); the matrix test checks that each one names a real test.
- **Differential harness** `tools/y5/diff-check.sh` (WSL, no root, nothing mounted): native tools make 18 cases (SquashFS, cramfs, ISO 9660 with and without Rock Ridge and Joliet, qcow2, fixed and dynamic VHD, monolithic and stream-optimized VMDK, VDI, ZIP, 7z, TAR plain/gz/xz, cpio, MBR, GPT); `atlas_check --manifest --read-data` compares tree, metadata and content hash against a manifest of the folder the tool was given. **All 18 pass** (`X:\disk-atlas-testing\y5-a\diff\summary.txt`). Two comparison rules, both in `atlas_check` (`DISK_ATLAS_CHECK_UNSTORED=1`): a manifest column left blank is one the format does not store (an archive without owners reports 0, cramfs keeps a gid in 8 bits) and is not compared; a symlink with no data stream (SquashFS, archives) is not an error. `atlas_check` now also reads an archive file as a folder tree. The harness found **no read bug**; what it found are the two rules and the findings below.
- **Read cells upgraded** `implemented` -> `generated images`, proof `doc:tools/y5/diff-check.sh`: SquashFS, cramfs (little-endian only; the format stops at 16 MiB), ISO 9660 (both forms), qcow2 (already), VHD fixed and dynamic, VMDK monolithic and stream-optimized, VDI dynamic, archives (ZIP, 7z, TAR, cpio; RAR not), MBR and GPT. Not upgraded, and said so in each cell's note: VHD differencing, VMDK descriptor-based, VDI fixed, cramfs big-endian and padded, Apple Partition Map, RAR, DC42. Crates fast-forwarded into `main`: squashfs, cramfs, iso9660, vhd, vmdk, vdi, archive, partition.
- **Fuzz targets.** Every `atlas-*` crate but `atlas-fs-core` (no raw-byte parser) has at least one target, the app's `fuzz/` folder holds the mount, container and format ones. The four crates that had them only in the app's folder (`atlas-partition`, `atlas-archive`, `atlas-luks`, `atlas-veracrypt`) now have their own `fuzz/` (`tools/y5/fuzz-crates.sh`, WSL, from a native copy). 600 s run, no crash: `atlas-partition` read (cov 587, 6.8 M runs), `atlas-archive` parse (cov 1360, 5.9 M runs). `atlas-luks` unlock did not build the first time (a wrong import path, fixed in `cb09d83`); re-run for 300 s with the app's seeds: no crash, cov 2023, 126 k runs (the plan's bar is 600 s; the 300 s is short for a target that never ran before, and the slow key derivation limits it to 420 exec/s). `atlas-veracrypt` unlock ran 300 s **unseeded** (`seeds/veracrypt_mount` does not exist): no crash, 18.8 M runs, but cov stayed at 41 on a one-byte corpus, so it does not reach the unlock path; seeds that do are in A6. Results: `X:\disk-atlas-testing\y5-a\fuzz-run.out`, `fuzz-run2.out`.

**Replay and detect: what each writer refuses** (read from the refusal sites; the "test" column is the test that exists today).

| Format | A dirty or unreplayed volume | Where | Test |
|---|---|---|---|
| HFS | refused ("not cleanly unmounted: run First Aid") | atlas-hfs `write.rs:1457` | `write_tests.rs:182` |
| HFS+ / HFSX | journal replayed on mount; a dirty volume with nothing to replay is refused | atlas-hfsplus `write.rs:2068` | `journal_write_tests.rs:1028` |
| APFS | refused (`REFUSED_UNCLEAN`) | atlas-apfs `write/tx.rs:267, 275, 280, 924` | none found |
| NTFS | `$LogFile` not clean is refused (no replay: N1); a hibernated volume is refused | atlas-ntfs `write/volume.rs:238` | in the crate |
| ext | journal replayed on mount (`recovering`); a checked volume is refused | atlas-ext `mount_write.rs:83`, `write/mod.rs:83` | `writable.rs:999` |
| Btrfs | a non-zero log root is refused ("unreplayed log"); the read side does not replay it | atlas-btrfs `write/commit.rs:84` | none found |
| F2FS | no clean-unmount checkpoint flag is refused | atlas-f2fs `write/engine.rs:175` | `writable.rs:1031` |
| FAT, exFAT | dirty flag refused in words | atlas-fat `write/mod.rs:235`, atlas-exfat `write/mod.rs:170` | `writable.rs:1109` |
| AFFS / OFS | a cut-off write repaired on mount; a damaged volume refused by `write_check` | atlas-affs `write.rs:1057, 1080` | in the crate |
| XFS | the writer replays its own log on mount; a log with changes only Linux can replay is refused (the read side does not replay) | atlas-xfs `write/mount.rs:117`, `write/log.rs:262` | none found |
| UDF | **not located** (the integrity descriptor is stamped at `write/mount.rs`, no refusal read) | atlas-udf | none |
| littlefs | **none located** (its own power-cut design makes every state mountable; to be confirmed) | atlas-littlefs `write.rs:1340` | none |
| SquashFS, cramfs, ISO 9660 | no in-place write mount: the image is rebuilt | n/a | n/a |

**Findings (the harness and the audit).** None is a read bug; each is a repair, collected as **unit A6** (in the plan and registered with the supervisor) for what A owns: verify-after-write for the SquashFS and cramfs rebuild; the dirty-mount refusal tests for littlefs and AFFS; one rule for `open()` on a symlink (SquashFS and the archives give no data stream, other formats the target); the archives report owner 0 where nothing is stored (with lane R); the veracrypt seeds that reach the unlock path. Refusals and tests that belong to another lane's crates are in `lane-l.md`, `lane-m.md` and `lane-n.md` (the table above).

**Merged:** `y5-a-audit` is fast-forwarded into `dev` (conflicts in `settings.rs`, both sides kept, and in the generated `docs/capabilities.md`, regenerated).

**UI:** the Settings row seen in the running window, by pid, on the scratch profile `X:\\disk-atlas-testing\\profiles\\y5-a`, dark and light: `X:\\disk-atlas-testing\\y5-a\\shots\\verify-dark.png` and `verify-light.png` (row under "Disks and writing", toggle off by default; no input was sent).

**Gates:** `cargo fmt --all --check` clean; clippy `-D warnings` on `disk-atlas-lib` and `disk-atlas` (all targets and features, and the lib with no features) and, in both forms, on archive, cramfs, iso9660, partition, squashfs, vdi, vhd, vmdk, luks, veracrypt and fs-core; 5 capability tests, the verify tests and `a_copy_that_reads_back_wrong_stops_and_names_the_file` pass; every crate's `tests/capabilities.rs` passes. No new dependency.

**How honest the evidence is.** The 18 harness cases are what native tools make small (a few hundred files and a 1 MiB to 40 MiB image); nothing is on a real device. The verify read-back is one more read of what was written: it proves the volume returns the bytes that were sent, not that another system would accept the volume (that is the outside checker's job, per release row). The replay table lists refusal *sites* read in code; only the rows with a test have been shown to refuse.

**Open.**
- missing: verify-after-write for the SquashFS and cramfs rebuilt image (read back after Apply) -> A6
- missing: a test that a dirty or unreplayed write mount is refused for littlefs and AFFS, and the refusal itself for littlefs if it needs one -> A6
- missing: the 600 s run of the `atlas-luks` unlock fuzz target (A2 ran 300 s, no crash, cov 2023) -> A6
- missing: one rule for `open()` on a symlink, owner 0 in archives, veracrypt seeds that reach the unlock path -> A6
- missing: `test:` proofs beyond the verify cells for the cells A owns (the kind works; the other rows still cite `release.md`) -> A6
- missing: a test that a dirty `$LogFile` or hibernated NTFS volume is refused for writing -> N1
- missing: a test that an unclean APFS container is refused for writing -> N5
- missing: a test that a Btrfs volume with an unreplayed log root is refused for writing -> L2
- missing: a test that an XFS volume with a log only Linux can replay is refused -> L3
- missing: the refusal of an unclosed or damaged UDF volume for writing, with its test -> M3
- unverified: `implemented` cells and cells proven only by `release.md` for the formats A owns (images, encryption layers, small filesystems) were not re-run -> A6
- unverified: the same for APFS and NTFS -> N5; Btrfs and ext -> L2; F2FS and XFS -> L5; UDF, FAT and exFAT -> M3
- unverified: Windows host `chkdsk` and the real-device claims (NTFS) are Julian's hand-check, not re-run -> Z

## A3: P5 review (2026-12-15)

**Done.** `atlas-fs-core/docs/api-review.md` (in the crate's `main`, docs only, no code, no version change). It takes the seven topics (hard links, volume identity, health and state, structured diagnostics, a write transaction, async I/O, consistent errors) plus the common ACL form and the carried `capabilities()` item. Each has what exists today with file and line, the gap, a proposal marked additive or breaking, what stays per format, the owning lane and an order. What fixed the order: `Error`, `JournalState`, `Level`, `Feature` and `Capabilities` are `#[non_exhaustive]`, but `Metadata`, `VolumeInfo`, `VolumeIdentity`, `CheckReport` and `CheckProblem` have public fields and are built as literals in about 20 crate files. So every proposal is a defaulted trait method or a new type, and no field is added to those structs while N, L and M edit them. Findings recorded: a dirty or unreplayed volume is refused with `ReadOnly` by HFS, HFS+, APFS, NTFS and XFS but with `Unsupported` by Btrfs and F2FS (one rule proposed, two small moves for lane L); FAT, exFAT and UDF have no `identity()`, so their search index is never saved; xfs, btrfs and f2fs have a private `link_count` that can be lifted to the trait; `batch` semantics differ by writer and verify-after-write rests on them. Recommendations: no async in the engine; the ACL view and a transaction type wait for the N and L audits (Y6). The carried item is settled: `FileSystem::capabilities()` is added with the additive set (item 9).

**Question to Julian:** ask `e12151754432ee` (not blocking): which additions Y5 builds. Recommended: the additive set (link count, identity for FAT, exFAT and UDF with `volume_uuid`, `health()`, the error rule, `capabilities()`, the written batch semantics).

**Gates:** documentation only; nothing compiled. The `batch` and atomicity table in item 5 comes from A2's notes and the doc comments, not from reading each writer.

**Open.**
- missing: Julian's choice of what Y5 builds (ask e12151754432ee), then those additions in fs-core and each crate -> A4
- unverified: the per-writer `batch` and atomicity semantics in api-review.md item 5 come from A2's notes and doc comments, not from reading each writer -> A4
- unverified: the ACL cells (NTFS, ext, Btrfs, HFS+) the common ACL form would stand on are not yet audited -> N2

```
NEXT: A4
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## A4: the P5 additions Julian accepted (2026-12-15)

**Julian's answer (ask e12151754432ee): the additive set.** Built: the four defaulted methods and their types in `atlas-fs-core` (fast-forwarded into `main`, additive, version unchanged, entry under Unreleased), the error rule, the written `batch` semantics, and the one-line implementations in the crates A owns. Not built (Y6, as A3 recommended): `ProblemCode`, the common ACL view, a transaction type, a vectored read, async I/O; `Feature::Atomicity` and `FileSystemWrite::atomicity()` were left out on purpose (a new `Feature` regenerates the README of every crate, and a method on `FileSystemWrite` must be forwarded by every wrapper, for a fact the `batch` doc now states).

- **fs-core** (`atlas-fs-core`, commit `2eaf376`): `FileSystem::link_count(node) -> Result<Option<u32>>` (default `Ok(None)`), `volume_uuid() -> Option<VolumeUuid>` (`Uuid`, `Serial32`, `Serial64`, with `Display`: 8-4-4-4-12, `XXXX-XXXX`, 16 hex), `health() -> VolumeHealth { flags: Vec<HealthFlag>, write: WriteVerdict }` and `capabilities() -> Option<&'static Capabilities>`. All types `#[non_exhaustive]`, built through constructors. **The default verdict is `WriteVerdict::Unknown`, never `Allowed`** (a crate that never implements `health()` cannot look writable); a format with no writer is the absence of a writer, not a verdict. `Refused(flag)` means a write mount refuses with `Error::ReadOnly`. Tests: defaults and constructors, `VolumeUuid` display.
- **The error rule**, written on `Error::ReadOnly` and `Error::Unsupported`: a volume in a state that forbids writing is `ReadOnly`; a format or writer that lacks a feature is `Unsupported`. The moves for Btrfs and F2FS are in L6.
- **`batch` semantics read from the writers** (closes A3's unverified item 5): only HFS+, APFS, Btrfs and NTFS override `batch`; HFS+, APFS and Btrfs commit what `f` finished when `f` fails and return `f`'s error; NTFS commits staged work but drops the whole uncommitted group when an operation fails after it began to change the volume (files `f` saw succeed can be gone and `batch` fails: A2's read-back skip path depends on exactly this); every other writer (FAT, exFAT, ext, XFS, F2FS, HFS, UDF, AFFS, littlefs) uses the default (nothing pending, nothing atomic across operations). No writer promises all-or-nothing for `f`. The table is in `api-review.md` item 5 and the `FileSystemWrite::batch` doc.
- **Crates A owns** (each fast-forwarded into `main`): `capabilities()` for AFFS, littlefs, SquashFS, cramfs, ISO 9660 and EROFS; EROFS `volume_uuid()` (the superblock UUID, `None` when all zero); littlefs `health()` (`Allowed` in every state: its design leaves none that forbids writing; a volume past the writer's block limit gets no verdict) with a test that the write mount opens the volume the verdict allowed; AFFS: a damaged volume is refused with `ReadOnly` (was `Unsupported`), with a test; AFFS `health()` is left at the default on purpose (damage needs a walk, which is I/O, and `write_check` is its decider). No `link_count` where it is not already reliably parsed: SquashFS stores `nlink` only in extended inodes, so a count for a basic inode would be a guess (check against `mksquashfs` hard links in the harness first); ISO 9660, cramfs, AFFS and littlefs have no count.
- **Wrappers forward the new methods** (a defaulted method on a wrapper would silently answer `None`): `ScopedFs` (all four: its node ids are the inner's), `SidecarFs` and `PendingFs` (all but `link_count`: sidecar nodes and pending nodes are not the inner volume's, so the inner count would be wrong). `disk_atlas_lib::fs::capabilities` re-exports `Capabilities`.
- **Other lanes**: units **N6**, **L6** and **M4** added to the plan (rows in the Units tables, notes, and the lane files): `capabilities()`, `volume_uuid()`, `link_count()`, `health()` for their crates, the Btrfs and F2FS moves to `ReadOnly`, and **`identity()` for FAT, exFAT and UDF** (their search index is never saved today).

**Gates:** `cargo fmt` clean; clippy `-D warnings` clean in both forms (all targets and features, and `--lib`) for fs-core, affs, littlefs, squashfs, cramfs, iso9660, erofs and the app workspace (`disk-atlas-lib`, `disk-atlas`); fs-core 69 unit tests, each touched crate's tests (all pass but the EROFS one below), the 5 capability tests in the app lib. `cargo check --workspace --all-targets` of the app after fs-core reached `main`: 0 errors. No `Cargo.toml` change; no new dependency. The dependants of fs-core are built from `main` by path, so the lanes' branches pick the change up on their next rebase; it adds only defaulted items and names that no crate used (checked by a grep of every `atlas-*` crate and the app for `link_count`, `volume_uuid`, `health`, `capabilities`, `atomicity` and the type names: only the inherent `link_count` of xfs, btrfs, f2fs and ntfs, which an inherent method wins over).

**How honest the evidence is.** The fs-core methods have defaults and unit tests; nothing yet *returns* a verdict except littlefs, so `health()` shows nothing in the app until N6, L6 and M4 land. The `batch` table comes from reading the four overrides, not from running them. The littlefs verdict is tested on a clean volume only (no dirty state exists to test).

**Open.**
- missing: `capabilities()`, `volume_uuid()`, `link_count()` and `health()` for HFS, HFS+, APFS, NTFS -> N6
- missing: the same for ext, Btrfs, XFS, F2FS, and the Btrfs and F2FS refusal moved from `Unsupported` to `ReadOnly` -> L6
- missing: `identity()`, `volume_uuid()`, `capabilities()` and `health()` for FAT, exFAT, UDF -> M4
- missing: app consumers: a state badge and the "cannot be written" reason from `health()` before a write, the UUID or serial and the link count in Properties, `identity()`-backed index for FAT, exFAT and UDF volumes (no UI in A4) -> Q (Properties and the disk strip belong to U; list it for the Z pass if neither takes it)
- missing: `link_count` for SquashFS (extended inodes only) after a check against `mksquashfs` hard links in `tools/y5/diff-check.sh` -> A6
- unverified: `capabilities()` is not forwarded by `ArchiveFs`, `NativeFs` and the other lib types (their default `None` is right: they are not described volumes) -> none
- unverified: the EROFS test `every_layout_and_compressor_reads_back_like_its_source` fails on this checkout (the fixture `hello.txt` is read back with CRLF vs LF: a git autocrlf checkout of the fixture on Windows, not caused by A4; it fails without the change) -> A6
- unverified: the other unfinished Open items of A1 to A3 (the `implemented` read cells, verify-after-write for SquashFS and cramfs, A2's refusal tests) are unchanged -> A6, N, L, M as listed there

```
NEXT: A5
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```


## A5: P3 scope study and the app consumers of A4 (2026-12-15)

**Done.** `.claude/docs/y6-scope.md`: ZFS, ReFS, UFS/UFS2, bcachefs, NILFS2, JFS, BeFS and HAMMER2 with sources (clean room), size, writer, oracle, value and a recommended order. **Julian's answer (ask e1215183632499): ZFS read-only first** (single-vdev and mirror pools, after V3's discovery). ReFS is blocked: no public specification (only reverse-engineered, which clean room forbids). Nothing built. The sizes and document names are from the lead's knowledge, not fetched today; checked today only: none of the eight formats' native tools is installed in WSL and the WSL kernel (6.18.58.1) lists none of the filesystems.

**App consumers carried from A4** (Properties): a volume shows its UUID or serial and a "Writing" row from `health()` (Yes / Yes after its journal is replayed / No with the reason; no row when the format says nothing); a file with more than one name shows a "Names" row from `link_count()`, asked off the UI thread. Files: `state/facts.rs`, `state/properties.rs`. Tests: 2 new in `facts` (the rows and their absence). Gates: fmt clean, clippy `-D warnings` clean, `cargo test -p disk-atlas facts::` 58 pass. **Not screenshotted** (dark and light) and no crate returns a verdict but littlefs yet, so the rows show nothing in the running app until N6, L6, M4.

**Open.**
- missing: a screenshot of the new Properties rows, dark and light, once a crate returns `health()` -> Z
- missing: the state badge and the "cannot be written" reason shown before a write (outside Properties), in the disk strip -> U (Z if U does not take it)
- missing: `identity()`-backed saved index for FAT, exFAT, UDF (needs the crates' `identity()`) -> M4
- unverified: `capabilities()` not forwarded by `ArchiveFs`, `NativeFs` and other lib types; default `None` is right -> none
- unverified: the remaining open items of A1 to A4 (A6, N, L, M lists above) are unchanged -> A6, N, L, M
- missing: the ZFS read-only unit and the order of the rest -> Y6 plan

```
NEXT: A6
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## A6: A2's findings, the repairs (2026-12-16)

**Done.**

- **Verify-after-write of a rebuilt SquashFS or cramfs image.** `apply_atomically_verified` (`fs/rebuild.rs`): build into `<name>.rebuild`, `sync_all`, close the writer's handle, **read the new image back, then rename**. The check mounts the `.rebuild` and compares its tree with the tree that was encoded (`squashfs::build::verify_written`, `cramfs::build::verify_written`, in the crates): every name, kind, mode, owner, time, attribute, link target, which names are one file, and every file's length and bytes (a hash read of both sides). A difference, or an image that cannot be mounted or read, is `Error::VerifyFailed` naming the path; the `.rebuild` is removed and the original is untouched (stronger than the in-place writers, which commit first). On by `verify::required(format)` (Settings row "Verify every write" forces it; the default is on, as neither format is proven on real devices). Tests: `a_rebuilt_squashfs_that_reads_back_wrong_names_the_file_and_leaves_the_original` and the cramfs twin (one flipped byte inside a stored file in the `.rebuild`: `VerifyFailed` naming `/a`, the original byte-identical, no `.rebuild` left). Both `VerifyAfterWrite` cells are `implemented` with those `test:` proofs. **Measured** (`verify_cost_of_a_rebuild`, release, 64 files, 128 MiB, one change): rebuild 0.61 s without the read-back, 0.87 s with it (`X:\disk-atlas-testing\y5-a\verify-cost.out`).
- **The two `state/sources/rebuild.rs` failures lane U reported** (`the_view_after_apply_covers_the_whole_new_file`, `changes_made_through_the_explorers_writer_are_in_the_rebuilt_image`; `VerifyFailed "0 bytes were written, 300000 read back"`) were **A2's copy-in read-back, not this one**: the explorer's writer read back a file copied into the *pending overlay*, which holds a source and writes nothing until Apply, so the tee saw 0 bytes and the view showed 300000. `HfsWriter::verifies()` is now false for SquashFS and cramfs (`RebuildFormat::from_name`): their check is the rebuild's read-back above. Both tests and the other three of the file pass.
- **One rule for `open()` on a symlink** (the one `FileSystem::open` already states: the stored target path). SquashFS, AFFS and the archives (`ArchiveFs`: tar, ZIP, 7z, RAR, cpio...) conformed; cramfs, EROFS and ISO 9660 already did, littlefs has no symlinks (checked each `open`). Tests: the tiny SquashFS image, AFFS `soft_link_target`, tar and RAR in `archive/tests.rs` (they asserted the old "refused"). Callers checked: extract and the explorer's copy branch on `NodeKind::Symlink` before opening (`extract/mod.rs:755, 820`, `hfs_writer.rs:1075`, `virtual_files.rs:273` takes files only); Quick Look already admitted links. A host source changed between encoding and the read-back gives a spurious failure that stops the Apply and keeps the pending changes (it fails safe).
- **`link_count` for SquashFS**: the stored count of every inode type that has one; a basic file inode stores none, so `None` (never a guess). New harness case `squashfs-hardlinks` in `tools/y5/diff-check.sh` (`mksquashfs` over files with 2 and 3 names plus a lone file; `atlas_check --link-counts` compares `link_count`): **PASS**, so `mksquashfs` writes a file with several names as an extended inode and a lone file as a basic one. The `HardLinks` read cell is `generated images`.
- **EROFS test on a CRLF checkout**: `.gitattributes` in `atlas-erofs` (`tests/fixtures/** -text`); the fixture source and `make.sh` are no longer converted, all 8 tests pass on this Windows checkout.
- **Fuzz.** `atlas-luks` unlock **600 s**: no crash, cov 2049, 163,801 runs (A2: 300 s, cov 2023). `atlas-veracrypt` unlock, now **seeded** (`tests/fuzz_seeds.rs` makes four TrueCrypt volumes the target's own credentials open, one with hostile header fields; `tools/y5/fuzz-crates.sh` generates them in WSL): 600 s, no crash, **cov 1667** (was 41), but only 1,400 runs (2 exec/s: each unlock derives keys for three PRFs at two header places; a faster target is below). Results: `X:\disk-atlas-testing\y5-a\fuzz-run3.out`.
- **Dirty or unreplayed write mounts of A's writers.** AFFS: a damaged volume is refused with `ReadOnly` (test `a_damaged_volume_is_refused_with_read_only_not_unsupported`, A4); a cut-off write is repaired when the write mount opens (the cut tests `a_cut_in_any_operation...` read it back). littlefs: **no refusal is needed** (its design leaves every cut state mountable; `a_cut_in_any_operation_leaves_the_old_volume_or_the_new_one` and `a_torn_write_leaves_the_old_volume_or_the_new_one` mount the write side after each cut; `health()` says `Allowed`, A4). The matrix cells were not changed.
- **Re-run of A's `implemented` and `release.md`-only cells (bounded).** The differential harness was re-run in full against the rebuilt `atlas_check`: all **19 cases PASS** (squashfs, squashfs-hardlinks, cramfs, iso-rr, iso-plain, qcow2, vhd-fixed, vhd-dynamic, vmdk, vmdk-stream, vdi, zip, 7z, tar, targz, tarxz, cpio, mbr, gpt), which is also the regression check for the symlink rule. The crates' own tests pass (squashfs, cramfs, affs, erofs, veracrypt). Not re-run, still `implemented` or `release.md` only: the write-side `release:` rows of the small filesystems (needs the Y4 conformance run), the encryption layers' write paths, Xattrs of SquashFS, compression of SquashFS (only gzip and zstd are made by the harness's tools by default) -> listed below.

**Gates:** `cargo fmt --all --check` clean; clippy `-D warnings` (all targets and features) clean for `disk-atlas-lib` and `disk-atlas`, and `--lib` without features for the lib; for squashfs, cramfs, affs, erofs and veracrypt both forms; `cargo test -p disk-atlas-lib --lib` 832 passed (the one failure, RAR's old symlink assertion, fixed and re-run: archive tests 39 pass), app `rebuild` tests 5 pass; capability tests 5 pass, `docs/capabilities.md` regenerated. The crates are fast-forwarded into their `main` (squashfs, cramfs, affs, erofs, veracrypt). No new dependency.

**How honest the evidence is.** The read-back compares what the encoder was *asked* to write with what a fresh mount of the file returns, through the same reader: a bug the reader and the encoder share is not seen (the harness against `mksquashfs` and `mkfs.cramfs` covers the reader, the other direction is not covered by an outside tool: `unsquashfs` on a rebuilt image would be, and was not run). The flipped-byte test proves detection for stored data only. The measured cost is one 128 MiB run on this PC.

**Fix-now pass (2026-12-16, after the manager's gate).** The three missing items are done:
- **Outside checker on the app's rebuild.** The ignored test `b0_images_changed_through_the_explorers_writer` ran with the current code (verify-after-write in), then `changes-check.sh` ran on its 28 images in WSL as root (`unsquashfs -d` for SquashFS, a kernel mount or `fsck.cramfs --extract` for cramfs, plus `check-linux.sh`): **28 of 28 pass**, every extracted tree equals our manifest (`images=28 rc=0`). The rebuild now has an outside check, not only our read-back.
- **Archives.** tar hard links are files with the content of their target (a map of the earlier regular files; a target missing from the archive is `Other`, never a symlink whose text opens); test `a_tar_hard_link_is_a_file_with_the_content_of_its_target`. zip and 7z report **no owner** (they store none) instead of owner 0/0; the cost is that Properties no longer shows their stored Unix mode. Archive tests 40 pass. `docs/capabilities.md` regenerated (it was out of date from lane N's NTFS rows).
- **Fuzz.** New `atlas-veracrypt` target `header` (`fuzz_header`: the decrypted-header parser with the magic and both CRCs fixed up, no key derivation), added to `tools/y5/fuzz-crates.sh`: 600 s, **14,297,132 runs** (23,788 exec/s; `unlock` runs at 2 exec/s), no crash, cov 70 (a small parser). Result: `X:\disk-atlas-testing\y5-a\fuzz-run4.out`. The `unlock` target stays (KDF and cipher trial).
- **The ext ACL test.** `state::hfs_writer::tests::copy_within_an_ext_volume_keeps_mode_owner_and_attributes` builds its ACL in the form programs see (lane L made the same change on `dev` while this pass ran; the rebase kept theirs) (version 2, a 4-byte id on every entry, `0xFFFF_FFFF` for none), which is what `atlas-ext` returns since L1, instead of the compact ext form; the test passes (hfs_writer tests 18 pass, the app clippy `-D warnings` and fmt clean). It was L1 that changed the form; the test was the only reader of the old one.

**Open.**
- unverified: the `release.md`-only write cells of the small filesystems and the encryption layers, and SquashFS Xattrs and its compressors beyond gzip and zstd, were not upgraded (no outside tool run for them today) -> Z
- unverified: the read-back of the rebuilt image in the running app (engine and `state/sources/rebuild.rs` tests only; no screenshot, no UI change) -> hand-check

```
NEXT: Z (lane A is done)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## From N2 (2026-12-16): a change to `atlas-fs-core`

- `EntryFlags::ENCRYPTED` (bit 5, "the filesystem encrypts the entry's content"), additive, on `atlas-fs-core` `main` (fc23965). Set by `atlas-ntfs` for EFS items; no other format sets it yet. The capability description of a format that can show encrypted entries (APFS per-file keys are not one) may use it.
- unverified: the Btrfs `Acls` cell says "not applicable: POSIX ACLs are extended attributes"; Btrfs does carry POSIX ACLs as xattrs, so the cell should be `partial` or `implemented` (raw) like HFS+ -> L2

## From M1 (2026-12-18): fs-core addition

`atlas-fs-core` has `repair` (commit 32b9267, on `main`): the `RepairJournal` trait (`save` the old bytes, then `note` one line) and the contract for repair inside a confirmed write. The app side is `fs/repair.rs` (`FileJournal`, `set_journal`). FAT uses it; exFAT is M2, UDF M3.

## From N6 (2026-12-24): a change to `atlas-fs-core`

`JournalState::ReplayedChanges { redone, undone }` (c4cfe3e, on `main`): a log replayed in memory by a format that counts changes (NTFS). Doc comments corrected (5707812): `VolumeUuid::Uuid` covers HFS+ (not `Serial32`), and `WriteVerdict::AllowedAfterReplay` no longer names HFS+, whose writer refuses a journal that needs a replay.
