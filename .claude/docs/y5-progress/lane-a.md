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
- unverified: a defaulted `FileSystem::capabilities()` method was not added (the lookup is by probe content) -> A3
- unverified: the website's capability page (fed from `docs/capabilities.md`) is not built or published; nothing is pushed by rule -> Z

## Gap list for lane A (the formats it owns: images, encryption layers, small filesystems) (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- Amiga OFS and FFS, write side, HardLinks: not supported (refused (Julian, 2026-12-13))
- QEMU qcow2, write side, CrashSafety: partial (qemu-img check reports leaks only after cuts (exit 3), as qemu's own writers do)

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- SquashFS 4, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- cramfs, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- littlefs 2, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- Amiga OFS and FFS, write side, VerifyAfterWrite: not supported (built in Y5 A2)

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

```
NEXT: A2
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
