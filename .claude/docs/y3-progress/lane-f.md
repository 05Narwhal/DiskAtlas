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

## F2: fixed VHD and raw UDIF images writable; the guard for NTFS, BitLocker and APFS partitions (2026-11-29)

**Done.**
- `atlas-vhd` `VhdTarget` (fixed disks only; the footer is out of reach) and `atlas-dmg` `UdifTarget` (raw, gap-free, non-overlapping, checksum-free images; property list and trailer never written), each with a read-only `check`. Built in sibling worktrees on `y3-f2` and fast-forwarded into `main` (`atlas-vhd` `aaf8a54`, `atlas-dmg` `3fffc4f`); both crates pass tests, `clippy --all-targets -D warnings` and `fmt`; `atlas-sparsebundle` still passes. The two fuzz targets also open and write through the new targets (compiled, not run).
- `disk-atlas-lib`: `fs::writable::image_write_check` and `open_image_writable` for Raw, fixed VHD and raw UDIF (a refused image never gets a write handle); the app's preflight calls the check. The end-to-end test mounts an HFS+ volume inside a fixed VHD, writes a folder, and the footer bytes are identical afterwards.
- The helper guard: `WriteKind`, the content head (NTFS or BitLocker OEM id at byte 3, `NXSB` at byte 32), 10 new guard tests (wrong type, FAT or exFAT in the same type, near-miss signatures, MBR types, mounted, unknown disk, off-by-one ranges, damaged map, unread head). Service description updated. `writable_formats()` still lists HFS only, so no NTFS or APFS device or image gets a write handle before N3 and A3.
- Julian decided e1129181351731: a checksummed DMG stays read-only (recorded in the design). Advisor moment 3 held before the fast-forward; it found the `mish` checksum type at byte 64 (not 60) and the preflight regression, both fixed.
- Checks: `cargo clippy --workspace --all-targets --all-features -D warnings` clean; lib `writable` and `write_guard` tests, the app's `preflight` test and the helper tests pass. This also settles F1's open clippy item (lane A's `atlas-apfs` compiles again).

**Open.**
- unverified: a raw DMG written by `UdifTarget` was not attached on a Mac (`hdiutil attach`), and the claim that macOS verifies checksums is from documentation, not measured -> hand-check
- unverified: the helper guard was not driven against a real offline NTFS, BitLocker or APFS partition on a physical disk (only pure and in-memory tests) -> hand-check
- unverified: a fixed VHD that Windows made (`New-VHD -Fixed`) was not opened by `VhdTarget` (check-ntfs `-Make` has not been run) -> chkdsk
- unverified: the `VhdTarget` / `UdifTarget` additions to the two fuzz targets compiled only, not run -> Z

## F3: Linux and macOS write targets (2026-11-29)

**Done** (the engine side). `disk-atlas-lib` `io/device/`: `device::open` and `open_writable` on Linux and macOS (read-only look, the guard, then the write handle; a refusal never gets a write handle), `mounted_volumes`, `unmount`, `mount`. Linux: sysfs geometry, mounted/swap/holder check that fails closed, `O_EXCL | O_SYNC`, udisks2 (`OpenDevice`, `Unmount`, `Mount`) when the direct open is denied. macOS: `authopen` (no `-w`, see the design), `diskutil`, APFS refused on devices. Dependencies: `rustix` (unix), `zbus` (Linux). Design notes under "Changes during build" (F3).
- Driven: Linux loop-device run in WSL as root (`tools/y3/f3-loop-test.sh`): opens, writes stay in range, refusals, mounted refusal. 60 `io::device` tests pass on Windows (the pure parsers: mountinfo, swaps, `mount`, plist, authopen arguments); Linux `clippy` clean for `crates/lib`; Windows clippy clean; macOS **type-checks** (`cargo check --target x86_64-apple-darwin` with the C compiler stubbed for the `-sys` build scripts), never run.
- Advisor moment 1 held (the plan; its points 1-8 followed). Moment 3 (before the fast-forward) not held: the session was stopped at 88% usage; the Linux path is `unsafe`-free and the shared guard change is `check_writable_with`.

**Open.**
- unverified: the macOS target (`authopen`, `diskutil`, the `SCM_RIGHTS` receive) was only type-checked, never run on a Mac -> hand-check
- unverified: the udisks2 path (`Block.OpenDevice` with `flags` = `O_SYNC | O_EXCL`, `Unmount`, `Mount`) built, not run (WSL has no systemd/udisks2); udisks may reject the `flags` option -> hand-check
- unverified: the kernel's `O_EXCL` refusal (a mounted partition while opening the whole disk) was not tested apart from our own mount check; the direct-open AccessDenied path for a non-root user was not run -> hand-check
- unverified: `cargo test --workspace` and the app were not run after this change (lib only), and the new guard path `check_writable_with` has no macOS APFS test -> Z
- missing: the app wiring of `mounted_volumes`, `unmount` and `mount` (Unmount button on Linux, macOS unmount in the confirmation flow, remount on Turn writing off) -> S3 (Julian e1129185927dd6: "S3 adds the wiring")
- missing: Linux and macOS disk listing (`device::list` returns no disks there) -> Julian e1129185927dd6 (accepted: "listing stays lane D")

## F4: BitLocker reading proven on Windows-made volumes; `BitLockerTarget` and its refusals (2026-11-30)

**Done.** Resumed after a session that ended without a hand-off: nothing of F4 existed (no commits, no uncommitted work in `y3-f` or in `atlas-bitlocker`, whose only change was Julian's version bump); unit F3 was already committed.
- **Reading proven** on Julian's four `-Make` bases (AES-CBC 128 and 256, AES-XTS 128 and 256): unlock, NTFS mounts, 10 files read, 0 errors; header fields and the relocated-header IV settled (the reader had two `UNVERIFIED` items). Measurements are in the design's "Changes during build" (F4 lines): state words 4 and 4, encrypted size = partition length, the 64 KiB metadata blocks and the header copy as `FVE2.{...}` files, and **the last sector is all `0x57`** (`ntfsfix -n` says "alternate boot sector BAD" on every BitLocker image: Windows' own state).
- `atlas-bitlocker`: `BitLockerTarget` (`open_writable`, `write_check`, `reserved_ranges`, `unlock_target`). Exact inverse of the reader: all four Windows volumes rewritten through it give identical ciphertext; 0.8 to 1.2 GB/s single-thread; partial sectors read-modify-write under a mutex; four reserved ranges refused whole, then the target stays failed; the fully-encrypted check (size and states 4/4) fails closed. 14 new unit tests (every cipher, 4096-byte sectors, hostile offsets, eight writers, a failing medium, crash cuts). `atlas-luks`: `encrypt_sector` and `encrypt_with_tweak` public. `atlas-ntfs` (lane N's file, a small commit): `Ntfs::check_writable_under_bitlocker(&reserved)` (the `0x57` backup sector accepted only there, plus `check_reserved_in_use`; plain `check_writable` still refuses it). All fast-forwarded into the crates' `main`; clippy `-D warnings`, `fmt` and tests clean in each; `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean in Disk Atlas; `cargo test -p disk-atlas-lib crypt::bitlocker_tests` passes, including the ignored full-chain test on the four Windows volumes.
- `disk-atlas-lib`: `fs::writable::unlock_bitlocker_writable`; the chain unlock writable, NTFS mount over the target, `check_writable_under_bitlocker` passes on the four Windows volumes.
- **Windows' verdict: the four `f4-bitlocker-*` queue images are CLEAN** (Julian ran `check-ntfs.ps1` at 07:07: unlocked with the password, chkdsk read-only exit 0, `secret.txt` hash = `SECRET`, 0 failures). Our encrypting writer's output is accepted by Windows; this is also the first run of the script's BitLocker path.
- Asked Julian (non-blocking): the chkdsk run (e1130070553db2, done) and whether the `0x57` acceptance is global or scoped to BitLocker (e1130070553c44; the advisor recommended scoping, e1130070942521; **Julian answered: only when the caller says it is under BitLocker**, built in a follow-up commit of this session).
- Advisor moments held: 1 (after reading: finish the reading proof first, measure the reserved ranges, the header copy as a fourth range, the dependency trap) and 3 (before the fast-forward: no commit trailers per Julian's rule, ntfs `main` checked, dependants built, the asks, the design lines, a crash-cut test).

**Open.**
- missing: (N3's `mount_writable` is on lane N's branch, not on `dev`: the arm cannot be written before it lands) the `Content::Ntfs` writable arm in `fs/writable.rs` must accept an unlocked BitLocker target: call `unlock_bitlocker_writable`, mount NTFS over `target`, then `Ntfs::check_writable_under_bitlocker(&reserved)` (not `check_writable`) and refuse writing when it fails; and the NTFS writes through BitLocker end to end with a chkdsk image -> Julian e1130072935ccf (accepted: lane N's N3 resume builds both when its engine lands; F builds nothing more)
- missing: N3's `check` (§10.1) must accept the `0x57` backup boot sector when the volume is under BitLocker (the same caller-told flag) and never write it; `ntfsfix -n` runs of lanes N, S and Z on BitLocker images show "alternate boot sector BAD" by design -> Julian e1130072935ccf (accepted: lane N's N3 resume builds both when its engine lands; F builds nothing more)
- missing: the app's unlock-then-enable-writing flow for a BitLocker volume (password prompt, "Enable writing" on the unlocked NTFS) -> S3
- unverified: only Windows 11, a password protector, 4 KiB clusters, 512-byte sectors and full encryption were measured. Not measured: 64 KiB clusters, 4Kn disks, used-space-only encryption, older Windows, BitLocker To Go, a recovery-password unlock on a real volume -> hand-check
