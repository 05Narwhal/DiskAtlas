# Lane F progress

## F0: WSL setup and `tools\y3\check-ntfs.ps1` (2026-11-29)

**Done.**
- WSL (kali-linux, root): ntfs-3g 2026.9.28-2 (all six tools of §10.2 present) and apfsprogs 0.2.1-4 (`mkapfs`, `apfsck`). Smoke tests: `mkntfs -F -Q` + `ntfsfix -n` exit 0; `mkapfs` + `apfsck` exit 0 on a 64 MiB file. `ntfssecaudit` needs an ntfs-3g mount, not an image file (recorded in the design).
- `tools\y3\check-ntfs.ps1`: queue checker (read-only attach, chkdsk by exit code, read-write-copy fallback, hashes, streams, attributes, links, icacls, reparse, USN), `-Make` for the base VHDs (4k/64k clusters, compressed folder, 8.3 on/off, USN, quota, recycle item, ACL folders, four BitLocker methods), `-ValidateOnly` (no admin). The queue contract and `expect.json` schema are in its header. The decision on read-only attach is in the design's "Changes during build".
- Driven here: PowerShell parse (0 errors); `-ValidateOnly` on a good and a bad sample `expect.json` (bad reports its three problems, exit 1); the non-elevated run refuses with exit 1. Not driven: anything that attaches a VHD (this session is not elevated).
- Julian asked (non-blocking) to run `check-ntfs.ps1 -Make` elevated.

**Open.**
- unverified: `check-ntfs.ps1` not run elevated (`-Make`, the read-only attach and fallback paths, BitLocker `Enable-BitLocker` flags, GUID-path access) -> chkdsk

## F1: shared interface, errors, `alloc::Bitmap`, `remove_name` (2026-11-29)

**Done.** Resumed after a session that ended without a hand-off; its uncommitted work in `atlas-fs-core-y3f1` was kept, finished, committed (`a28ea61`, branch `y3-f1`) and fast-forwarded into `atlas-fs-core` `main`.
- `atlas-fs-core`: the ten new `FileSystemWrite` methods with `Unsupported` defaults (`create_file_with`, `write_xattr`, `remove_xattr`, `link`, `remove_name`, `create_link`, `set_times`, `set_attributes`, `set_security`, `clone_file`), the types `NewFile`, `SetTimes`, `FileAttributes`, `LinkKind`, `ApplySecurity`, `WriteSupport` fields `links`/`streams`/`security`/`clone`, the `Forward` wrapper forwarding all of them, the `NoSpace` reasons in the docs; `FileSystem::security` was already on `main`. `alloc::Bitmap` (BitStore, LSB/MSB, next-fit with window, exclusions and run cap, hostile-range checks) with 8 tests; 3 new tests for the defaults. 51 unit tests, doctest, `clippy --all-targets -D warnings`, `fmt` and `doc` clean.
- `atlas-hfs` (`43c47c5`) and `atlas-hfsplus` (`f1f39f6`): their `WriteSupport` literals end in `..WriteSupport::all()`. `clippy -D warnings` and `cargo test` pass in atlas-hfs, atlas-hfsplus, atlas-ntfs, atlas-fat, atlas-exfat, atlas-bitlocker against the new fs-core.
- Design "Changes during build": the `remove_name` default, `WriteSupport::all()`, the forwarding-wrapper trap (`atlas-hfsplus` `Batch`), `Bitmap`.
- Advisor moment 3 held before the fast-forward; its three points (build the dependants, check wrappers, record the `remove_name` deviation and its owner) are all done.

**Open.**
- missing: the app's delete path (`state/hfs_writer.rs`) calls `remove_name(parent, name)` instead of `remove` where `WriteSupport::links` is allowed (the trait default cannot count names) -> S3
- unverified: `cargo clippy --workspace` in disk-atlas not run: the workspace cannot compile while lane A's uncommitted `atlas-apfs` (`write/btree.rs`, missing `omap`) is mid-edit; no WriteSupport literal exists in the app, so nothing there should break -> Z
