# Release bar for 26.2.0-beta, one row per write path new or changed since v26.1.0-beta (Y5 RL1)

Bar (`y4-lanes.md`, "The release bar"): every operation kind leaves an image that our `check` AND the outside checker pass; each operation kind has a crash-cut test after which both checkers pass (or the documented replay makes them pass); the writer's fuzz target ran 10 minutes in WSL without a finding; read back (ours and the outside reader) gives exactly the files written.

Built from written results only; no test, checker or fuzz run was made for this table. `[n N6b]` = `y5-progress/lane-n.md`, unit N6b (same for the other lanes); `[r4 XFS]` = the XFS row of `y4-progress/release.md`, which Y5 units extended. "no evidence" = those sources state no result for that cell. Numbers are as the sources give them.

A verdict is PASS only when all five cells hold a written result. "gaps" names the cells that do not.

## Faults fixed by this release

| Path | Our check | Outside checker | Crash cuts | Fuzz (min) | Read back | Verdict |
|---|---|---|---|---|---|---|
| NTFS folder index split and merge | `atlas-ntfs` 379 passed [n N6b] | `chkdsk`, `/f`, `chkdsk`: 0, 0, 0 on 500,050 entries [n N6b] | 44 cuts through splits and merges: `chkdsk` ends 0, no earlier name lost (writes land in order) [n N6b] | `ntfs_write` 601 s, rc 0 [n N6b] | every one of 500,000 files read after remount [n N6b] | PASS |
| NTFS `$MFT` growth in proportion ("MFT full") | our check clean before and after; old code fails at 407,000 files [n N6b] | `chkdsk` 0, 0, 0 [n N6b] | 16 cuts through a growth: `chkdsk` ends 0 [n N6b] | `ntfs_write` 601 s [n N6b] | 500,000 files read [n N6b] | PASS |
| NTFS `$MFT` attribute list written | regression test on fragmented free space; 365 tests [n N5f] | `chkdsk` 0, 0, 0 on 340,000 files [n N5f] | every write of 64 creates with a growth cut, each mounts (our reader) [n N5f] | no run named for this fix [n N5f]; the later `ntfs_write` 601 s includes it [n N6b] | the 500,000-file run [n N6b] | PASS |
| F2FS overwrite of a file Linux cached an extent for; writing over `fsync`'d files | `check` with the extent test [l L12] | strict `fsck.f2fs`; kernel 7.2.15 lists 30 of 31 writer images and 36 recovery images as expected (one listing timed out) [l L12] | 358 + 358 + 373 ordinary, 281 first-write on crashed volumes, 0 bad [l L12] | `f2fs_write` 630 s and 332 s, `f2fs_patched` 300 s [l L12] | kernel listing equals ours [l L12] | PASS |
| F2FS reserved (`fallocate`) file removal; crashed volume with nothing saved | 81 tests plus 3 cut tests [l L10] | `fsck.f2fs` 0 bad; kernel writes into a reservation, `fsck` clean [l L10] | 48 images of cuts removing reserved files, 0 bad [l L10] | `f2fs_write` about 600 s, 1,339 runs [l L10]; 1,146 runs, `f2fs_patched` 2,971 [l L11] | crashed volume: 6,175 files unchanged [l L10] | PASS |
| F2FS compressed files with reserved slots: removal and `i_compr_blocks` (Z) | 92 tests passed plus the new one [z] | image from kernel 7.2.15 (compressed and reserved files): `fsck.f2fs` and the kernel mount clean after removing them and after mutations [z] | no evidence (block counting only, no new write order) | `f2fs_write` 602 s, 812 runs, no finding [z] | our reader only | gaps: crash cuts, outside read back |
| FAT folder search (items two folders deep) | 67 tests; model tests, 4,000 sequences, no difference [k K1] | `fsck.fat -n` clean FAT12/16; FAT32 only the notes the unwritten image has [k K1] | standard-operation cuts pass [k K1] | `fat_write` 10 min over two runs (the first stopped for memory) [k K1] | writer's tree compared with a model [k K1]; outside reader: no evidence | gaps: outside read back |
| Windows names ending in a dot or space (host operations) | tab, `ops::`, `fs::native` tests [i I1] | n/a (host filesystem) | n/a | n/a | twins driven through the test pipe: the named file is used, the neighbour stays [i I1] | not a format writer |

## New or changed volume writers

| Path | Our check | Outside checker | Crash cuts | Fuzz (min) | Read back | Verdict |
|---|---|---|---|---|---|---|
| NTFS repair inside a write | clean on repaired copies [n N5e] | `chkdsk` 0, 0, 0, two bases, five fault cases [n N5e] | 19 writes cut, `chkdsk` on each: 0-3 leave the old faults (`/f` mends), 4-18 as the plain cuts [n N5e] | `ntfs_write` with repair journal 601 s; ran before the BitLocker change [n N5e] | no evidence | gaps: read back |
| NTFS copy with permissions, streams and attributes (within, between volumes, from the host) | tests with our checker [n N2c, N5b] | `chkdsk` 0 and `icacls` as expected [n N2c]; `chkdsk` 0 on four app-written images [n N5f] | no evidence (app path over writer operations) | no evidence for the copy walk (`efs_parse` 601 s is the parser) [n N2c] | file, stream and `icacls` expectations on Windows [n N2c] | gaps: cuts, fuzz |
| FAT repair inside a write | mount check; 77+2 `atlas-fs-core` tests [f M1] | `fsck.fat -n` exit 0 on `mkfs.fat` FAT16 and FAT32; no `chkdsk` [f M1] | cut-during-repair test [f M1]; no outside check of the cut images | `fat_write` 603 s [f M1] | no evidence | gaps: Windows check, outside check of cuts, read back |
| exFAT repair inside a write | 65 tests [f M2] | `fsck.exfat -n` clean after repair (it does not see lost clusters); no `chkdsk` [f M2] | `run_crash_cuts` planned in the unit [f M2]; no result for outside-checked cuts | `exfat_write` 602 s [f M2] | no evidence | gaps: Windows check, cuts, read back |
| FAT, exFAT, UDF write preflight and health (M4) | 28 focused app tests [f M4] | no evidence | no evidence | seven targets 601 s each [f M4] | no evidence | gaps: a gate change, no new bytes |
| UDF: shared-block volumes refused; cut rename keeps one name | 93 lib tests [f M3] | `check-linux.sh` 79/79 [f M3]; `chkdsk` CLEAN 46 of 46, kernel and `udfinfo` CLEAN [r4 UDF] | 226/226 [f M3]; replay cut in two modes [r4 UDF] | M3: `udf_write`, `udf_append` 601 s [f M3]. M4b: the lane entry says 300 s each [f M4b], the row says 600 s [r4 UDF] | 79/79 with read-back [f M3] | gaps: M4b fuzz length is stated two ways |
| HFS+ and HFSX hard-link rename and remove; first write to an unused journal | `write_links_tests` [r4 HFS+] | `fsck.hfsplus` and the Linux driver clean on `mkfs` volumes [n N4] | journal initialisation cut after every write [r4 HFS+] | `hfsplus_write` 601 s [r4 HFS+] | the Linux driver reads the HFS+, HFSX and `-J` volumes after our writes [n N4] | PASS |
| HFS+ and HFSX repair inside a write | 380 tests [n N5c] | `fsck.hfsplus -fn` clean on repaired volumes [n N5c] | every write of repair and first change: `fsck.hfsplus -fp` mends each cut (journaled: our replaying reader only) [n N5c] | `hfsplus_write` 601 s [n N5c] | no evidence | gaps: read back |
| Classic HFS repair inside a write | 151 tests [n N5c] | `fsck.hfs -fn` clean on 3 volumes [n N5c] | repair cuts mended by `fsck.hfs -fp`; 2 cuts in the folder create are not (the accepted HFS limit) [n N5c] | `hfs_write` 601 s [r4 HFS] | no evidence | gaps: read back; accepted limit |
| APFS: one-name rename, held readers and listings, allocator wrap | 234 passed [n N5b]; 203 [n N5d] | `apfsck` silent [n N5b]; app-written volumes silent [n N5f]; never checked on a Mac [n N5] | rename of one of several names among the cut kinds, `apfsck` silent [r4 APFS] | `apfs_write` 601 s [r4 APFS]; with held streams 602 s [n N5d] | our reader only; outside reader: no evidence [r4 APFS] | gaps: outside read back; experimental |
| ext repair inside a write (stale totals) | `check` flags before, clean after [r4 ext3] | `e2fsck -fn` silent on repaired images [l L8] | 105 cut images: 86 clean, 15 stale counts, 4 torn superblock on one-group volumes [l L8] | `ext_write` 601 s with repair journal, `journal` 601 s [l L8] | no evidence | gaps: read back; known torn-superblock limit |
| ext4 attribute inodes, fast-commit volumes, default ACL | 140 tests [l L10] | `e2fsck` and kernel 6.18 / 7.2.15 [l L10] | 931 images; 42 refused, all a torn superblock [l L10] | `ext_write` about 600 s, 24,812 runs [l L10] | kernel [l L10]; per-file comparison not stated | gaps: read back; known torn-superblock limit |
| XFS ACLs and attributes, node form, default ACL | 85 tests [l L10]; kernel `getfacl` on our images: no evidence [l L3] | `xfs_repair -n` and the kernel [l L10] | crash cuts in the crate tests [l L9]; cuts in an outside checker for node form: no evidence | `xfs_write` about 600 s [l L10]; 601 s or more [l L9] | kernel [l L10] | gaps: outside-checked cuts |
| XFS repair inside a write (stale counts) | `check` flags before, clean after [r4 XFS] | `xfs_repair -n` 0 on four repaired images [l L8] | sampled writes, three modes: stale or clean, never changed and unrepaired [r4 XFS] | `xfs_write` 601 s [l L8] | no evidence | gaps: read back; cuts sampled |
| Btrfs: one-name rename, non-UTF-8 removal | 91 tests [n N5b] | `btrfs check` passes on 65 images [n N5b] | link cases rename one name between steps [r4 Btrfs] | `btrfs_write` 601 s [r4 Btrfs] | no evidence for the Y5 changes; kernel read-back is Y4's [r4 Btrfs] | gaps: read back |
| F2FS roll-forward recovery, ACLs, one-name rename | `check` [l L4] | strict `fsck.f2fs`; kernel reads ACLs [r4 F2FS] | 349 + 349 + 364, 0 bad [l L4] | `f2fs_write`, `f2fs_patched`, `f2fs_mount` 600 s [l L4] | kernel read-back [r4 F2FS] | PASS |
| SquashFS, cramfs rebuild with read-back before replace | read back before the rename [a A6] | 28 of 28 (`unsquashfs`, `fsck.cramfs`, kernel) [a A6] | sampled cuts are Y4's [r4 SquashFS]; none for the read-back step | `rebuild` 601 s is Y4's [r4 SquashFS]; none for this change | extracted trees equal our manifest [a A6] | gaps: cuts and fuzz not rerun |

## Writing through storage layers (new)

Disk images only; a set on a physical disk is refused.

| Path | Our check | Outside checker | Crash cuts | Fuzz (min) | Read back | Verdict |
|---|---|---|---|---|---|---|
| Linux MD RAID 0, 1, 10 | model test, 300 random writes on 10 arrays [v V3] | kernel oracle `check-md-write.sh` result 0 (bitmaps too); `qemu-img check`, `mdadm` on VHD and qcow2 members [v V3] | about 40 points: no array marked clean has differing copies [v V3] | `array` 601 s; again 601 s with hostile bitmap headers [v V3] | kernel read equals expected [v V3] | PASS (images only) |
| LVM2 linear and striped | app and crate tests [v V2] | `vgck`, `e2fsck -fn`, file hashes [v V2] | striped volume, TearSector included: nothing a plain disk does not show; linear: no evidence [v V2] | write 601 s, read 601 s [v V2] | hashes equal; bytes outside the volume unchanged [v V2] | gaps: cuts of linear volumes |
| Windows Dynamic Disks: simple, spanned, striped | read back and `check` clean [w W2] | `ldmtool`, Linux `ntfs3` and Windows read every file; `chkdsk` reports only "bad on-disk uppercase table", on written and unwritten images alike [w W2] | every member write cut, two volumes per release: always a prefix; no outside checker on cuts [w W2] | `ldm_assemble` two runs of 10 min [w W2] | right hashes on Linux and Windows [w W2] | gaps: cuts judged by our reader only |
| LVM or RAID inside LUKS | crate and app tests [j J1] | `e2fsck`, `fsck.vfat`, `mdadm --examine` clean [j J1] | no evidence | no evidence for this path | SHA-256 of four files equal [j J1] | gaps: cuts, fuzz |

## App and host write paths

| Path | Our check | Outside checker | Crash cuts | Fuzz (min) | Read back | Verdict |
|---|---|---|---|---|---|---|
| Copy verify-after-write (every volume writer but NTFS on Windows) | policy tested against the capability table [a A2] | no evidence | n/a | n/a | is itself the read back [a A2] | not a format writer |
| Copy, move, rename, Replace, delete, undo on the host and on images (E1 fixes) | a test per fix [e E1] | `fsck`/`chkdsk`-family checkers clean on every image writer but APFS [e E1] | no evidence | n/a | through the running app: no evidence [e E1] | gaps: app drive |
| Hop receiving files (new) | 27 lib and 9 integration tests [h H1] | n/a | five random cuts of a 64 MiB transfer, sender and receiver killed [h H1, H4] | `frames`, `journal` 601 s each [h H1] | SHA-256 of both ends equal [h H4] | tested on one PC only |
| TAR, TAR.XZ and split archive creation (new) | 37 archive tests [r R1] | `7z t`, `unzip -t`, `tar -t`, `xz -t` [r R1] | n/a (new file) | no evidence | round trip through our reader [r R1] | gaps: fuzz |

## Rows that lack evidence

- FAT folder search: no outside read back.
- NTFS repair: no read back. NTFS copy path: no crash cuts, no fuzz.
- FAT and exFAT repair: no `chkdsk`, no outside check of cut images, no read back. M4 preflight: no outside results.
- UDF M4b: fuzz length stated as 300 s by the lane entry and 600 s by the release row.
- HFS and HFS+ repair: no read back.
- APFS: no outside reader, never on a Mac (labelled experimental).
- ext and XFS repair: no read back. ext4 attribute inodes and fast commits: no per-file read back stated. XFS ACL and node form: no outside-checked cuts. Btrfs changes: no read back.
- SquashFS and cramfs read-back step: cuts and fuzz not rerun.
- Dynamic Disks: cuts not judged outside. LVM or RAID inside LUKS: no cuts, no fuzz. LVM linear: no cuts.
- E1 operations not driven through the app. Archive creation: no fuzz.

## Not run for this release

Y5 unit Z's gates (`y6-lanes.md`, RL1: "runs Y5's Z steps 2 and 4 for what ships") are not part of this table. The permission fix is not a write path; its tests are in `lane-y.md`, EJ1, and an update from a real 26.1.0-beta "For everyone" install has not been tried [y EJ1].
