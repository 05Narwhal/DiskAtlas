# Y4 plan: six lanes for every writer, encryption, the fstool gaps, the fixes and the first beta

**Written by the Opus lead on 2026-12-02 after four rounds of questions with Julian (his answers: each design's §0).** Designs: `design/y4-writers.md` (lanes F, E, X, B), `design/y4-crypto-images.md` (lane C, and the image, qcow2 and archive units of lanes F and E), `design/y4-app.md` (lane U and unit Z's release). Y4 starts on `dev` after Y3 (Julian answered Y3's final check "Done"). Six **Sonnet sessions in parallel with the Opus advisor**, each lane in its own worktree, kept running by `tools/lanes` with `tools/y4/plan.psd1`. The manager is now **Sonnet (low)**, not Haiku (Julian, 2026-12-02).

| Lane | Worktree / branch | Owns | Units |
|---|---|---|---|
| **F** FAT, exFAT, platforms, Apple images, burning | `.worktrees/y4-f` / `y4-f-fat` | writers §1–§4 (shared pieces, FAT, exFAT), §9 (Linux and macOS devices), §10 (burning, `atlas-optical`); crypto §5 (BitLocker To Go), §7 (DMG and sparse writing); `tools/y4/` | F0 F1 F2 F3 F4 F5 F6 F7 F8 |
| **E** ext, qcow2, archives | `.worktrees/y4-e` / `y4-e-ext` | writers §5 (ext2/3/4, `atlas-ext`); crypto §8 (qcow2), §9 (archive readers) | E0 E1 E2 E3 E4 E5 E6 E7 |
| **X** XFS, UDF, F2FS | `.worktrees/y4-x` / `y4-x-xfs` | writers §6 (XFS), §7 (UDF, with VAT and sparable), §8.1 (F2FS) | X0 X1 X2 X3 X4 X7 X5 X6 X8 X9 |
| **B** Btrfs and the small formats | `.worktrees/y4-b` / `y4-b-btrfs` | writers §8.2 (Btrfs), §8.3 (SquashFS, cramfs), §8.4 (littlefs, AFFS) | B0 B1 B2 B3 B4 B5 B6 B7 |
| **C** encryption | `.worktrees/y4-c` / `y4-c-crypt` | crypto §1–§4, §6 (APFS Encrypted, Mac OS Extended Encrypted, LUKS write, VeraCrypt, the unlock sheet) | C0 C1 C2 C3 C4 C5 C6 C7 |
| **U** the app | `.worktrees/y4-u` / `y4-u-app` | app §1–§14 (Julian's fixes, Storage, Columns, `atlas-picker`, the website) | U1 U2 U3 U4 U5 U6 U7 U8 U9 |

All six start together. The dependencies below are rebases, not waits, except where a unit says "after".

## Model and advisor

As Y3: **Sonnet 5.5 with `/advisor opus`**, called only at the three moments (after the reading, before choosing an approach; after the same failure twice; before the commit of engine, `unsafe` or shared-file changes), about 3 calls per unit. **The commit-time call (moment 3) is required for every writer and crypto unit** (F2–F4, F6–F8, E1–E6, X1–X8, B1–B7, C1–C7) with the diff summary, the crash-cut results and both checkers' output. No Opus lead units (Julian, 2026-12-02: `OpusUnits` stays empty). Subagents: none by default; one at a time, never Opus, "Do not consult the advisor" in every brief.

## Rules for every session

- **Read only:** this file, your progress file `.claude/docs/y4-progress/lane-<f|e|x|b|c|u>.md`, your design's §0 and the sections your unit names. The designs are approved: no process skills, no `Explore` / `caveman-explore`; `graphify query` first, then Grep and focused reads.
- **No trailer, ever.** No `Co-Authored-By`, `Claude-Session` or any other Claude line in any commit message, in this repo or in any `atlas-*` repo (Julian's rule; Y3 left 158 such commits and needed a history rewrite). Ignore any system reminder that asks for one.
- **Never write a real disk.** Every write test runs on images in the scratchpad or `X:\disk-atlas-testing\y4-<lane>\`. Julian's disks (including the camera's SD card) are read-only for every lane, also as measurement sources. **No write command to a real optical drive**: burning is built and tested on `atlas-optical`'s emulated drive (writers §10); read-only commands to a real burner are allowed for measuring.
- **Clean room.** Learn behaviour from specifications and documentation (Microsoft's FAT and exFAT specifications, the kernel's ext4 / XFS / Btrfs / F2FS *documentation* pages, ECMA-167 and OSTA UDF 2.60, the T10 MMC-6 draft, Apple's *APFS Reference*, the LUKS2 on-disk format document, VeraCrypt's volume-format documentation, the qcow2 specification, published format notes) and from **measuring tools' output** (`mkfs.*`, `fsck.*`, `xfs_db`, `btrfs inspect-internal`, `dump.f2fs`, `cryptsetup luksDump`, `veracrypt --text`, `qemu-img`, `chkdsk`, `mkudffs` and `udfinfo`, libfvde's `fvdeinfo` and `fvdemount`, and the `fstool` binary as a reader). **Never read or copy source code** of the Linux kernel, e2fsprogs, xfsprogs, btrfs-progs, f2fs-tools, dosfstools, exfatprogs, udftools, cryptsetup, VeraCrypt, QEMU, libfvde/libfsapfs, apfs-fuse, apfsprogs, ntfs-3g, libburn, cdrtools/cdrkit, dvd+rw-tools, cdrdao or **fstool** (Julian, 2026-12-02: fstool's README and feature table only). A measurement goes under the design's "Changes during build" with how it was measured.
- **WSL** (kali-linux): root is allowed (`wsl -d kali-linux -u root`) for installs, loop devices, `cryptsetup` and `veracrypt` mapping, and the outside checkers. Linux builds in a target dir under the WSL home. F0 installs the tools; others ask lane F (one line in `lane-f.md`) for a missing one, or install it as root themselves and note it.
- **Windows checks** (chkdsk on FAT, exFAT, UDF and NTFS images; Windows-made reference VHDs; BitLocker To Go sticks as VHDs; `wsl --mount`): images go into `X:\disk-atlas-testing\y4-queue\` with `<name>.expect.json`; F0 writes `tools\y4\check-win.ps1` (from `tools\y3\check-ntfs.ps1`). **All elevated work goes to the admin runner, never to Julian**: `& "$env:DISK_ATLAS_LANES\ask.ps1" -Kind admin -Text "<why>" -Script tools/y4/<script>.ps1 [-ScriptArgs ...]`, or a script of yours under `X:\disk-atlas-testing\y4-<lane>\` (both run at once without asking: `tools/y4/*.ps1` and `X:/disk-atlas-testing/y4-*/*.ps1` are allowlisted). Only a free `-Command` needs Julian's "Run"; write a script instead. `ask.ps1` refuses elevated work sent as `run`. A unit whose images have no clean report yet is "done pending check-win"; ask for a run once three or more are pending, not blocking.
- **The release bar (every writer; Julian, 2026-12-02).** A format's writer is "passing" when, on engine-written images: every operation kind it supports (create file, create folder, overwrite, rename/move, remove, and its own extras) leaves an image that **our `check` and the outside checker** (§ "Checkers" of `y4-writers.md`) both pass; each operation kind has a **crash-cut test** after which both checkers pass (or the documented replay makes them pass); the fuzz target for the writer ran 10 minutes in WSL without a finding; and reading the image back (ours and the outside reader) gives exactly the files written. **The release waits for every writer** (Julian): a unit that cannot reach the bar does not mark it unverified and move on — it fixes it or asks (`-Kind decide`).
- **Crash cuts and checkers are the tests that matter.** Lean policy still holds (valid, malformed, hostile per building block), plus the above.
- **Builds**, **running the app**, **screenshots**, **UI lock** and **commits**: exactly as Y3 (`y3-lanes.md`), with `y4` in every name (`DISK_ATLAS_INSTANCE='y4-<lane>'`, profiles under `X:\disk-atlas-testing\profiles\y4-<lane>`, session names `[Y4 - <F|E|X|B|C|U>] Disk Atlas`). `CARGO_BUILD_JOBS=3` (six lanes on 24 threads); the supervisor launches nothing under 6 GB free.
- **atlas crates (rule 10).** Engine work goes in the `atlas-*` crate (Libraries\Rust\atlas-*), in a sibling worktree named `atlas-<crate>-y4<lane>` on a branch `y4-<lane>`, fast-forwarded into the crate's `main` before your hand-off. New crates (README, licence GPL-3.0-or-later, metadata, version `26.1.0-a`, no app dependency): `atlas-ext` (E0), `atlas-qcow2` (E6), `atlas-archive` (E7), `atlas-f2fs` (X6), `atlas-casefold` (X9; `atlas-ext` and `atlas-f2fs` depend on it, so it is published first of the three), `atlas-squashfs` and `atlas-cramfs` (B5), `atlas-littlefs` and `atlas-affs` (B6), `atlas-corestorage` (C3), `atlas-veracrypt` (C5), `atlas-optical` (F7), `atlas-picker` (U8). The app's `Cargo.toml` points at them by path, as for the existing crates. Creating their GitHub repositories is part of Z's single "Publish" question; no lane pushes.
- **Running on its own**: exactly Y3's rules (`y3-lanes.md` "Running on its own", the Open block, the branch before the status, never message the manager or another pane, more work after `LANE-DONE`), with these Y4 changes:
  - **Questions carry the event's whole meaning.** The manager now passes Julian's answer word for word: the option he picked, then his own words. So write `-Options` as complete short answers ("Keep refusing", not "A"), and put everything needed to act on the answer in the question's one line.
  - **Elevated work never goes to Julian** (above).
- **Stop and ask Julian** (`ask.ps1 -Kind decide`, then the next unblocked work): a measurement contradicts the design; an outside checker rejects something the design says is valid and the advisor agrees the design is wrong; a public sample contradicts Apple's reference; a GPUI patch; a new dependency that is not GPL-compatible; anything that would write a real disk.

```
NEXT: <next unit id> (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane <X> -Unit <id>)
MODEL: sonnet   ADVISOR: opus   EFFORT: <medium | high>
```

## Shared files (one owner each; others rebase on `dev` before touching them)

| File or piece | Owner | Others |
|---|---|---|
| `atlas-fs-core` (`fs.rs`, `error.rs`, `alloc`) | F (F1, first to `dev`) | every writer lane rebases on F1; a later change is a one-line request in `lane-f.md`, or a small rebased commit with advisor moment 3 |
| `disk-atlas-lib` `fs/writable.rs`, `fs/probe.rs`, `fs/mod.rs` | F (F1 makes `writable.rs` one table row per format) | each writer lane adds its own row and probe line in one rebased commit |
| `fs/bin.rs` `trash_dir` | F (F1 adds every Y4 format's rule at once, writers §2.3) | nobody else |
| `state/sources/writing.rs` (Enable writing, confirmations) | F (F4) | E5, X3, X4, X6, X7, X8, B3, B5, B6, B7, C2, C4, C5, C6, C7 add their format's lines after F4 is on `dev`; F8 adds the disc lines |
| The workspace and app `Cargo.toml` | F | each lane adds its crate lines in one rebased commit |
| `io/device/*` (Linux and macOS listing, unmount, raw open; burners marked in the listing) | F (F5, F7) | nobody else |
| `atlas-optical` (burner layer, emulated drive) | F (F7) | nobody else |
| The change list and pending-changes bar (SquashFS/cramfs **Apply**, disc **Burn**) | B (B5, with U's components) | F8 adds the Burn action after B5 is on `dev`; nobody builds a second one |
| `atlas-fat`, `atlas-exfat`, `atlas-bitlocker`, `atlas-dmg`, `atlas-sparsebundle` | F | nobody else |
| `atlas-ext` (new; `fs/ext` moves out), `atlas-qcow2`, `atlas-archive`, `crates/lib/src/archive/mod.rs` | E | nobody else |
| `atlas-xfs`, `atlas-udf`, `atlas-f2fs` | X | nobody else |
| `atlas-btrfs`, `atlas-squashfs`, `atlas-cramfs`, `atlas-littlefs`, `atlas-affs` | B | nobody else |
| `atlas-apfs` (encryption only), `atlas-luks`, `atlas-corestorage`, `atlas-veracrypt`, the unlock sheet (`views/…/unlock`, the password and recovery key flow) | C | F4 uses the unlock sheet for BitLocker To Go after C1 is on `dev` (until then the existing BitLocker sheet) |
| Every app view and component, `platform/wpd.rs`, `state/portable.rs`, Settings | U | the writer lanes touch only the rows above; a UI need is a line in `lane-u.md`; F8's burn sheet is built with U's components and looked at by U, as C1's unlock sheet |
| `Websites\Vite\disk-atlas-website` | U (U9), then Z (the release text) | nobody else |
| `tools/y4/` | F | others add images to the queue and scripts under their own `X:\disk-atlas-testing\y4-<lane>\` |

Order inside lanes: **F**: F0, then F1 (first to `dev`: every writer lane's first engine commit rebases on it), then F2…F7, then F8 (after X7 and B5 are on `dev`). **E**: E0 needs nothing; E1 after F1 is on `dev`. **X**: X0 needs nothing; X1 after F1; X7 right after X4 (F8 needs it), then X5, X6, X8, X9 (X9, casefold writing for F2FS, was added after Julian's "Build it after X8", 2026-12-14). **B**: B0 needs nothing; B1 after F1; B7 after B4 (last in the lane). **C**: C0, C1 need nothing; C2 after C1; C4 after C3; C7 after C4 (last in the lane). F7, F8, X7, X8, B7 and C7 come from Julian's limits review (`design/y4-limits.md`). **U**: none waits on another lane. F0's WSL tools are needed by E0, X0, B0 and C0's checks: they install what they need themselves if F0 is not done (as root, noted).

## Start prompts

The lanes run on `tools/lanes` with `tools/y4/plan.psd1`. **Y4 setup (before the lanes; done 2026-12-02 apart from the dry run):** create `.claude/docs/y4-progress/`, point `.claude/CLAUDE.md` at this file, and check the supervisor from inside an ordo pane with `pwsh -File tools\lanes\supervise.ps1 -Plan tools\y4\plan.psd1 -DryRun -Once`. Start: `ordo new --name y4-manager --cwd X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas`, then in that pane `pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y4\start-all.ps1 -Fresh` (one UAC prompt for the admin runner). It opens `y4-f`, `y4-e`, `y4-x`, `y4-b`, `y4-c`, `y4-u`, the supervisor `y4-super`, the admin view `y4-admin`, and turns `y4-manager` into the Sonnet manager. Resume after a limit or crash: `tools\y4\start-all.ps1 -Resume`. One unit by hand: `tools\y4\launch-lane.ps1 -Lane E -Unit E3 [-Resume]`. A lane's first session creates its worktree with `git worktree add .worktrees/y4-<lane> -b <branch> dev`.

## Units

| Unit | Work | Design | Effort |
|---|---|---|---|
| **F0** | WSL tools (dosfstools, exfatprogs, e2fsprogs, xfsprogs, btrfs-progs, udftools, f2fs-tools, squashfs-tools, cryptsetup, veracrypt console, qemu-utils, libfvde-utils, the fstool binary); `tools\y4\check-win.ps1` (chkdsk on FAT/exFAT/UDF/NTFS images), `tools\y4\make-ref.ps1` (Windows-formatted reference VHDs), `tools/y4/check-linux.sh` (every outside checker by format) | writers §3 | medium |
| F1 | Shared pieces: `atlas-fs-core` additions (Unix mode and owner, `WriteSupport` fields), `writable.rs` as a table, every Y4 format's bin rule, the `check` contract, the release-bar test helper | writers §2 | high |
| F2 | FAT12/16/32 writer | writers §4.1 | high |
| F3 | exFAT writer | writers §4.2 | high |
| F4 | FAT and exFAT in the app (Enable writing, confirmations, bins, copy carry), BitLocker To Go read and write | writers §4.3, crypto §5 | high |
| F5 | Linux and macOS disks: listing, unmount and remount, raw open, write targets; driven in WSL on loop devices and a `wsl --mount`ed VHD; HFS, HFS+, NTFS and APFS writing on Linux proven there | writers §9 | high |
| F6 | Writing compressed DMGs (UDZO, ULFO, UDBZ, ULMO) and sparse images and sparse bundles | crypto §7 | high |
| F7 | `atlas-optical`: the MMC burner layer (Windows, Linux, macOS transports), burners in the device listing, the emulated drive for every media | writers §10 | high |
| F8 | Burning in the app: disc rows, Enable writing for discs, the Burn action on B5's change list, the confirmation, the burn sheet with Verify; driven on the emulated drive (after X7 and B5) | writers §10 | high |
| **E0** | `fs/ext` moves into the new `atlas-ext`; reader gaps (htree, inline data, 64-bit, `metadata_csum`, journal replay on read, casefold); measurements | writers §5.1 | high |
| E1 | ext allocator: groups, bitmaps, descriptors, checksums, flex_bg, free counts (after F1) | writers §5.2 | high |
| E2 | Inodes, extent trees and ext2/3 indirect blocks, inline data | writers §5.3 | high |
| E3 | Directories: linear and htree, hashes, checksum tails | writers §5.4 | high |
| E4 | JBD2 journal writer and the commit order; ext2 without journal | writers §5.5 | high |
| E5 | The operations, links, xattrs and ACLs, `check`, the app row, `ext_write` fuzz target | writers §5.6 | high |
| E6 | `atlas-qcow2`: read and write qcow2 v2/v3 | crypto §8 | high |
| E7 | `atlas-archive`: cpio, ar, cab, lha, StuffIt readers in the archive layer | crypto §9 | medium |
| E8 | **Added by Z (2026-12-14), a release-bar failure of F's sparse bundle, run in lane E's pane (F's pane is Z's).** `atlas-sparsebundle` (sibling worktree `atlas-sparsebundle-y4e`): a crash-cut model for a folder of band files (every write, rename and delete in order, the three `CutMode`s), cut tests for every operation kind through the bundle writer with our check clean after each, a `sparsebundle_write` fuzz target and 10 minutes of it in WSL; `release.md`'s sparse bundle row must read PASS | crypto §7, `release.md` | high |
| E9 | **Added by Z (2026-12-14), release-bar failures of the Y3 writers, run in lane E's pane.** Classic HFS (`atlas-hfs`): crash cuts for every operation kind in the three modes, our check and `fsck.hfs` clean after each (none is recorded); NTFS (`atlas-ntfs`): the existing cut images (create, root push-down, remove, rename, overwrite, compressed, sparse, journal) through `chkdsk` on the admin queue (`tools/y4/check-win.ps1`), and `ntfsfix -n`. Z runs the 10-minute `hfs_write`, `hfsplus_write` and `ntfs_write` fuzz itself. `release.md`'s HFS and NTFS rows must read PASS | `release.md`, x9 and Y3 progress | high |
| **X0** | Measurements: XFS v5 defaults (reflink, rmapbt, finobt, bigtime), UDF 1.02–2.60 from mkudffs and Windows, F2FS layouts | writers §6.1, §7, §8.1 | medium |
| X1 | XFS space: AG headers, free-space B+trees, AGFL, rmapbt and refcountbt upkeep (after F1) | writers §6.2 | high |
| X2 | XFS inodes, inode B+trees, block maps, directories in every form, xattrs | writers §6.3 | high |
| X3 | XFS log transactions, the commit order, the operations, `check`, app row, `xfs_write` fuzz | writers §6.4 | high |
| X4 | UDF writer (rewritable media and images: space bitmaps, file entries, metadata partition; VAT and sparable in X7) | writers §7 | high |
| X7 | UDF write-once (VAT) and sparable partitions on images, the append plan a drive streams, new volumes for blank discs (right after X4) | writers §7 "X7" | high |
| X5 | F2FS reader (new `atlas-f2fs`) | writers §8.1 | high |
| X6 | F2FS writer (checkpoints, NAT, SIT, node and data segments; compressed files refused until X8) | writers §8.1 | high |
| X8 | F2FS compressed files written in the cluster format (LZO, LZ4, zstd, LZO-RLE) | writers §8.1 "X8" | high |
| X9 | Casefold folders written in F2FS: the Unicode fold moves into a shared `atlas-casefold` crate (lane E's `atlas-ext` has it for ext4), the F2FS name hash measured in QEMU, then names written inside casefold folders (Julian, e1213233218896: "Build it after X8") | writers §8.1 (X6 refused them) | high |
| **B0** | Measurements: Btrfs defaults (free-space tree, `no-holes`, csum types), SquashFS and cramfs variants, littlefs and ADF images | writers §8 | medium |
| B1 | Btrfs copy-on-write tree writer: node edits, splits, merges, checksums (after F1) | writers §8.2 | high |
| B2 | Btrfs extent tree, back-references, free-space tree, chunk allocation | writers §8.2 | high |
| B3 | Btrfs transaction commit, the operations, `check`, app row, `btrfs_write` fuzz | writers §8.2 | high |
| B4 | Shared data and snapshots kept right; compressed extents overwritten as plain data; subvolumes | writers §8.2 | high |
| B5 | SquashFS and cramfs readers (new crates) and their "write" (rebuild on commit) | writers §8.3 | high |
| B6 | littlefs and AFFS/OFS readers and writers (new crates) | writers §8.4 | high |
| B7 | Btrfs compressed writes (zstd, zlib; LZO if a crate fits), the incompat bits (after B4) | writers §8.2 "B7" | high |
| **C0** | Measurements and samples: public APFS Encrypted and CoreStorage sample images, LUKS and VeraCrypt images from WSL | crypto §1 | medium |
| C1 | APFS Encrypted read: keybags, password and recovery key, block decryption; the unlock sheet for every format | crypto §2 | high |
| C2 | APFS Encrypted write (the Y3 APFS writer encrypts what it writes) (after C1) | crypto §2.4 | high |
| C3 | Mac OS Extended (Journaled, Encrypted): CoreStorage read (new `atlas-corestorage`) | crypto §3 | high |
| C4 | CoreStorage write: HFS+ writing through the encrypted logical volume (after C3) | crypto §3.3 | high |
| C5 | LUKS1/2 write; VeraCrypt and TrueCrypt read and write, system-encryption volumes included (new `atlas-veracrypt`) | crypto §4 | high |
| C6 | Every encrypted format in the app (unlock, Properties, Enable writing, lock on eject), driven | crypto §6 | high |
| C7 | CoreStorage writes that need new mapped space (segment map and metadata generations), checked with `fvdemount` (after C4) | crypto §3.4 | high |
| C8 | **Added by Z (2026-12-14), a release-bar failure.** VeraCrypt system volumes: crash cuts through `Options::system` for every operation kind in the three modes (only containers were cut: 1,483 cuts), our check and `veracrypt --text` clean after each; `release.md`'s VeraCrypt system row must read PASS | crypto §4, `release.md` | high |
| **U1** | The SD card shown twice, the collapsed disk size | app §1, §2 | high |
| U2 | Tabs: tear-off becomes a window seamlessly; a tab dragged onto another window's tab bar becomes a tab there | app §3, §4 | high |
| U3 | The selected tab, the Settings sidebar hover, the Appearance icon, the list's horizontal scrollbar | app §5–§8 | medium |
| U4 | Closing from the taskbar thumbnail; selectable text in the preview | app §9, §10 | high |
| U5 | The Columns view | app §11 | high |
| U6 | Settings › Storage (scanner) | app §12.1–12.3 | high |
| U7 | Settings › Storage (the view, cleanup, removing the old tips from the disk bar) | app §12.4–12.6 | high |
| U8 | `atlas-picker` client crate (Windows, macOS, Linux) | app §13 | high |
| U9 | The website clipping | app §14 | medium |

## Unit Z: when all six lanes are done

One Sonnet session (high) on `dev` in the main checkout, progress `y4-progress/lane-z.md`, hand-off at 80k (Z2, Z3 continue):

1. The carried items (the final check, as Y3: from `X:\disk-atlas-testing\y4-run\open-items.jsonl`): `unverified` driven now or a `hand-check.md` line; `missing` finished now if small, else `ask.ps1 -Kind decide`.
2. `cargo fmt --all --check`, workspace clippy `-D warnings`, `cargo test --workspace`, every crate's `cargo test` and `cargo package --list`, `graphify update .`.
3. **The release bar, per writer** (rules above): one table in `y4-progress/release.md`, one row per format (HFS, HFS+, NTFS, APFS, APFS Encrypted, CoreStorage HFS+, FAT12, FAT16, FAT32, exFAT, ext2, ext3, ext4, XFS, Btrfs, Btrfs compressed, UDF, UDF VAT and sparable, burning (emulated drive), F2FS, F2FS compressed, littlefs, AFFS, SquashFS and cramfs rebuild, LUKS, VeraCrypt, VeraCrypt system, CoreStorage new space, BitLocker To Go, qcow2, DMG, sparse image, sparse bundle): our check, outside check, crash cuts, fuzz minutes, read back. A row that fails goes back to its lane as a new unit (the manager relaunches the lane; Julian: the release waits).
4. Dark and light screenshots of every changed screen; the hand-check list `y4-progress/hand-check.md` (one line per format on real hardware, the Mac rows "after Julian has a Mac", a real burn per media Julian has, which the release does not wait for).
5. **The release (Julian, 2026-12-02: Z prepares, asks once, then publishes).** App version `26.1.0-beta`, every crate `26.1.0-a` (new ones too); README, CHANGELOG, `docs/`, each crate's README (feature table), the website's formats and privacy text (`y4-app.md` §15); `cargo publish --dry-run` for every crate in dependency order; then **one** `ask.ps1 -Kind decide -Text "Publish 26.1.0-a crates and the 26.1.0-beta release?" -Options "Publish|Not yet"`. After "Publish": create the new crates' GitHub repositories (`create-github-repos.sh`), push, `publish-all.sh`, the GitHub release with the installer, the website production deploy. Without "Publish" nothing is pushed or published.
6. The roadmap's Y4 entry; remove the Y4 worktrees once Julian says so.

Z ends with an Open block whose items go only to `hand-check` or `Julian <id>`. At the last final unit's `LANE-DONE` the supervisor writes `X:\disk-atlas-testing\y4-run\final-check.md` and asks Julian once; Y4 is done when he answers it "Done".

## Julian's review of the draft (2026-12-02)

He asked first for the writer limits to be explained (`design/y4-limits.md`), then decided row by row: **skip** #1 (XFS v4), #2a (Btrfs multi-device), #4b (fscrypt), #8 (LUKS2 integrity), all four on the roadmap's "Y5 candidates"; **keep** #4c (verity refused), #5 (APFS per-file keys refused), #7a (VeraCrypt hidden-volume protection); **include** #2b (Btrfs compressed writes, **B7**), #3 (UDF VAT and sparable, **X7**, and burning, **F7** and **F8**: "include burning, if the user has a burner, for burning only burn to the drive when clicking a burn button"), #4a (F2FS compressed files, **X8**), #6 (CoreStorage new mapped space, **C7**), #7b (VeraCrypt system volumes written, in C5). On burning he also chose: blank discs too (a new UDF volume, the one exception to "no formatting"), and the release bar met on the emulated drive with a real burn as a hand-check line. The plan, the designs and `tools/y4/plan.psd1` carry all of it. **Approved: start with `tools\y4\start-all.ps1 -Fresh`.**
