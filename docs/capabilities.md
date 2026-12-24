# What Disk Atlas can do with each format

Generated from the `CAPABILITIES` of every `atlas-*` crate (`atlas_fs_core::capability`); do not edit by hand. To rewrite it after a change, run `DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib capabilities`.

Each cell says how it is known, weakest first: **n/a** (the format has no such thing), **not supported** (it has, and the crate does not do it), **partial**, **implemented** (the code is there, no test or checker proves it), **generated images** (proven on images this project generated, with the outside checker named), **real images** (proven on images another system made or accepted by that system's own checker), **real devices**. A `-` is a feature the description does not list for that side. Proofs are rows of `.claude/docs/y4-progress/release.md` (`release:`) or test names (`test:`).

| Format | Kind | Crate | Read | Write |
|---|---|---|---|---|
| HFS (classic) | filesystem | atlas-hfs | generated images | generated images |
| HFS+ and HFSX | filesystem | atlas-hfsplus | generated images | generated images |
| APFS | filesystem | atlas-apfs | generated images | generated images |
| NTFS | filesystem | atlas-ntfs | real images | real devices |
| FAT12, FAT16 and FAT32 | filesystem | atlas-fat | real images | real images |
| exFAT | filesystem | atlas-exfat | real images | real images |
| ext2, ext3 and ext4 | filesystem | atlas-ext | generated images | generated images |
| XFS | filesystem | atlas-xfs | generated images | generated images |
| Btrfs | filesystem | atlas-btrfs | generated images | generated images |
| F2FS | filesystem | atlas-f2fs | generated images | generated images |
| UDF | filesystem | atlas-udf | real images | real images |
| ISO 9660 | filesystem | atlas-iso9660 | generated images | not supported |
| SquashFS 4 | filesystem | atlas-squashfs | generated images | generated images |
| cramfs | filesystem | atlas-cramfs | generated images | generated images |
| EROFS | filesystem | atlas-erofs | generated images | not supported |
| littlefs 2 | filesystem | atlas-littlefs | generated images | generated images |
| Amiga OFS and FFS | filesystem | atlas-affs | generated images | generated images |
| LUKS1 and LUKS2 | layer | atlas-luks | generated images | generated images |
| BitLocker | layer | atlas-bitlocker | real images | real images |
| VeraCrypt and TrueCrypt | layer | atlas-veracrypt | generated images | generated images |
| Core Storage | layer | atlas-corestorage | generated images | generated images |
| Apple disk images (UDIF .dmg) | image | atlas-dmg | generated images | generated images |
| Apple sparse bundles and sparse images | image | atlas-sparsebundle | generated images | generated images |
| DiskCopy 4.2 | image | atlas-dc42 | implemented | no writer |
| VHD and VHDX | image | atlas-vhd | generated images | partial |
| VMware VMDK | image | atlas-vmdk | generated images | no writer |
| VirtualBox VDI | image | atlas-vdi | generated images | no writer |
| QEMU qcow2 | image | atlas-qcow2 | generated images | generated images |
| Android sparse image | image | atlas-simg | generated images | no writer |
| Windows Imaging (WIM) | archive | atlas-wim | generated images | no writer |
| Archives (ZIP, TAR, 7z, RAR) | archive | atlas-archive | generated images | partial |
| GPT, MBR and Apple Partition Map | partition map | atlas-partition | generated images | no writer |
| Linux MD RAID | layer | atlas-raid | generated images | generated images |
| LVM2 | layer | atlas-lvm | generated images | generated images |
| Windows Dynamic Disks | layer | atlas-ldm | real images | real images |
| Windows Storage Spaces | layer | atlas-spaces | real images | no writer |
| ZFS pools | layer | atlas-zfs | generated images | no writer |
| Optical drives and burning | layer | atlas-optical | implemented | generated images |
| ZFS | filesystem | none yet | not supported | no writer |
| Fusion Drive | layer | none yet | not supported | no writer |
| Macintosh File System (MFS) | filesystem | none yet | not supported | no writer |
| ReFS | filesystem | none yet | not supported | no writer |
| UFS and UFS2 | filesystem | none yet | not supported | no writer |
| bcachefs | filesystem | none yet | not supported | no writer |
| NILFS2 | filesystem | none yet | not supported | no writer |
| JFS | filesystem | none yet | not supported | no writer |
| BeFS | filesystem | none yet | not supported | no writer |
| HAMMER2 | filesystem | none yet | not supported | no writer |

### HFS (classic)

**HFS (classic)** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:HFS`) | - |
| Read data | generated images (`release:HFS`) | - |
| Resource forks | generated images (`release:HFS`) | generated images (`release:HFS`) |
| Times, mode, owner | generated images (`release:HFS`): Finder type and creator codes, flags, dates | - |
| Journal | n/a | n/a |
| ACLs | n/a | n/a |
| Extended attributes | n/a | n/a |
| Hard links | n/a | n/a |
| Symbolic links | n/a | n/a |
| Compression | n/a | n/a |
| Encryption | n/a | n/a |
| Create | - | generated images (`release:HFS`) |
| Rename and move | - | generated images (`release:HFS`) |
| Remove | - | generated images (`release:HFS`) |
| Overwrite | - | generated images (`release:HFS`) |
| Check | - | generated images (`release:HFS`): fsck.hfs -fn on the harness images and on mkfs.hfs volumes the Linux driver filled, which that driver then reads identically and writes (tools/y5/hfs-native.sh) |
| Crash safety | - | partial (`release:HFS`): 168 crash cuts: 153 repair with fsck.hfs -fy, 15 do not; Julian accepted it (e1214144610ea3) |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:lost_blocks_and_blocks_marked_free_are_put_right_by_the_first_write`): blocks nothing holds are freed, blocks of files marked free are marked used and the free count corrected, as fsck.hfs -fp does, with a repair journal that keeps the old bytes first; nothing is freed when anything else is wrong, and a volume whose used blocks are marked free and cannot be repaired is then refused; judged by fsck.hfs on a volume mkfs.hfs made and the Linux driver filled |

Limits and unsupported features:

- Names are stored in the volume's Mac text encoding (Roman by default); a name is at most 31 bytes and holds no colon.
- A volume inside an HFS wrapper is HFS+ and is handled by atlas-hfsplus; wrapped volumes are not written.

Names: up to 31 bytes, Mac Roman (or the encoding the volume is mounted with); refused: colon.

### HFS+ and HFSX

**HFS+ and HFSX** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:HFS+ (HFSX, journaled)`) | - |
| Read data | generated images (`release:HFS+ (HFSX, journaled)`) | - |
| Journal | generated images (`release:HFS+ (HFSX, journaled)`): dirty journal replayed in memory, never written on a read | generated images (`release:HFS+ (HFSX, journaled)`): 764 cut images on journaled volumes: old or new state; a journal never initialised (mkfs -J) gets its header with the first write |
| Compression | implemented: decmpfs: zlib, LZVN, LZFSE | - |
| Extended attributes | generated images (`doc:tools/y5/hfs-native.sh`) | - |
| Resource forks | implemented | - |
| Hard links | generated images (`doc:tools/y5/hfs-native.sh`): to files and folders; files compared with the Linux driver | - |
| Symbolic links | generated images (`doc:tools/y5/hfs-native.sh`) | - |
| Case folding | implemented: HFSX is case-sensitive; HFS+ folds | - |
| ACLs | partial: the ACL is an extended attribute, readable raw and not interpreted | - |
| Encryption | n/a: FileVault 2 is Core Storage (atlas-corestorage) | n/a |
| Create | - | generated images (`release:HFS+ (HFSX, journaled)`) |
| Rename and move | - | generated images (`release:HFS+ (HFSX, journaled)`) |
| Remove | - | generated images (`release:HFS+ (HFSX, journaled)`) |
| Overwrite | - | generated images (`release:HFS+ (HFSX, journaled)`) |
| Check | - | generated images (`release:HFS+ (HFSX, journaled)`): fsck.hfsplus -fn, also on volumes mkfs and the Linux driver made, which that driver then reads and writes (tools/y5/hfs-native.sh); Linux fsck does not replay a journal |
| Crash safety | - | generated images (`release:HFS+ (HFSX, journaled)`) |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:lost_blocks_and_a_stale_count_are_put_right_by_the_first_write`): blocks nothing holds are freed, blocks of files marked free are marked used and the free count corrected, as fsck.hfsplus -fp does, with a repair journal that keeps the old bytes first; nothing is freed when anything else is wrong, and a volume whose used blocks are marked free and cannot be repaired is then refused; judged by fsck.hfsplus on volumes mkfs.hfsplus made and the Linux driver filled |

Limits and unsupported features:

- A volume inside an HFS wrapper, and a volume that needs First Aid, are read and not written.
- A file's hard links are renamed and removed one name at a time; none is made, and a linked file's data is not replaced.
- Folder hard links (Time Machine backups) are read and not changed.

Names: up to 255 UTF-16 units, UTF-16, decomposed form on disk; refused: colon is stored as a slash.

### APFS

**APFS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:APFS`) | - |
| Read data | generated images (`release:APFS`) | - |
| Snapshots | generated images (`test:a_snapshot_is_listed_and_reads_back`): opened as read-only views; files are restored by copying them out or into the volume | generated images (`release:APFS`): kept unchanged while the volume is written; snapshots are never created or deleted |
| Clones | generated images (`test:a_clone_shares_the_blocks_and_reads_back`): cloned extents | generated images (`release:APFS`): a copy inside one volume shares its blocks; volumes of one container share none, and a file of more than 4,096 extents is copied byte for byte |
| Sparse files | generated images (`test:truncated_content_is_corrupt_unless_the_file_is_sparse`) | - |
| Compression | generated images (`test:lists_describes_and_reads_a_volume`): decmpfs through atlas-hfsplus | - |
| Encryption | generated images (`test:an_encrypted_volume_opens_with_its_password_and_reads_like_the_plain_one`): software encryption: password or recovery key; Secure Enclave keys are reported unreadable | generated images (`release:APFS Encrypted`): judged by our check and libfsapfs; no outside checker can exist |
| Case folding | generated images (`test:insensitive_volumes_use_hashed_keys_and_fold_names`): case-sensitive and case-insensitive volumes | - |
| Extended attributes | generated images (`test:lists_describes_and_reads_a_volume`) | - |
| Multi-device | generated images (`test:files_on_the_second_device_read_whichever_order_the_devices_come_in`): Fusion Drive: SSD and hard drive read as one container (second-tier addresses, the middle tree's newer copies); images built from Apple's reference, no oracle (no Mac); a write-back cache with entries not written back is refused | - |
| Create | - | generated images (`release:APFS`): apfsck silent; Apple's own check has not run |
| Rename and move | - | generated images (`release:APFS`) |
| Remove | - | generated images (`release:APFS`) |
| Overwrite | - | generated images (`release:APFS`) |
| Hard links | - | generated images (`release:APFS`): one name of several is renamed or removed; the others stay |
| Check | - | generated images (`release:APFS`) |
| Crash safety | - | generated images (`release:APFS`): every prefix of the write log |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | not supported: only what the native checker fixes without asking may be repaired, and apfsck only reports (Apple's fsck_apfs needs a Mac) |

Limits and unsupported features:

- One writer serves every volume of a container (mount_apfs_writable); a single volume is not opened alone.
- The write path has never met a Mac: Apple's check is a hand-check.

### NTFS

**NTFS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | real images (`release:NTFS`): Windows-made base volumes | - |
| Read data | real images (`release:NTFS`) | - |
| Compression | generated images (`test:a_compressed_file_reads_through_a_mounted_volume`): LZNT1 | - |
| Alternate data streams | generated images (`test:streams_are_written_replaced_and_removed`): read as extended attributes | generated images (`test:streams_are_written_replaced_and_removed`): named streams of files and folders are created, replaced and removed (up to 128 an item), with crash cuts for both; Windows chkdsk was clean after a copy that wrote one (Y5 N2c), and has not judged a removal |
| Symbolic links | generated images (`test:links_to_paths_are_read_back_and_indexed`): reported as stored, never followed | - |
| Hard links | generated images (`test:a_link_is_one_file_under_two_names`) | - |
| ACLs | real images (`test:every_node_of_a_windows_made_volume_reads_back_a_valid_descriptor`): owner, group and every entry of the DACL and SACL are parsed (`security::Descriptor`); every item of a Windows-made volume with ACL folders reads back a valid descriptor, and `$Secure` is checked link by link; Properties shows them | real images (`release:NTFS`): a new item takes the parent's inheritable entries; `set_security` for one item and below a folder; Windows chkdsk clean with no event 55 on the images where the engine wrote `$Secure` (s5-inherit, s5-root, s5b-set, s5b-push, s5b-cross); a copy inside the volume keeps owner and explicit entries and re-inherits (the app, Y5 N2); reading the descriptors back with `icacls` was a hand check (y3 hand-check row 6) |
| Encryption | real images (`test:windows_made_efs_files_decrypt_to_the_recorded_hashes`): EFS (AES-256) files are listed and marked (`EntryFlags::ENCRYPTED`) and read, with their alternate streams, through a `KeyProvider` (a `.pfx` file with feature `pfx`; a provider can also be written over a certificate store, and Disk Atlas has a Windows one that has not been run yet): every file of a Windows-made volume decrypts to the SHA-256 Windows recorded before encrypting; ECC keys and files made with DESX or 3DES are not read; the entry of a recovery agent is tried and has not been tested on a real one; a copy leaves encrypted files out | not supported (`test:nothing_is_written_into_an_encrypted_folder_and_an_encrypted_file_is_not_overwritten`): EFS is never written: an encrypted file's content and streams are not changed, nothing is made in an encrypted folder; renaming and removing them is allowed |
| Journal | partial (`test:finished_changes_are_redone_and_unfinished_ones_taken_back`): an unclean $LogFile is replayed in memory: six crash images Windows 11 made (writers paused during the copy, 2 MiB logs only) match its own recovery file for file; a version 1.1 log (Windows 11 cannot make one, so none was measured) or an operation not measured is not replayed and Ntfs::log_status says so | not supported: the writer adds no $LogFile records: it refuses an unclean log or hibernation and marks the volume dirty while it writes |
| Create | - | real devices (`release:NTFS`): on Windows, proven on a real device (Julian) |
| Rename and move | - | real devices (`release:NTFS`): on Windows, proven on a real device (Julian) |
| Remove | - | real devices (`release:NTFS`): on Windows, proven on a real device (Julian) |
| Overwrite | - | real devices (`release:NTFS`): on Windows, proven on a real device (Julian) |
| Check | - | real images (`release:NTFS`): Windows chkdsk after its own replay; ntfsfix -n |
| Crash safety | - | partial (`release:NTFS`): cuts on Windows-made bases, judged by chkdsk: 25 through file operations (clean on 9, the other 16 clean after chkdsk /f /x: the $MFTMirr lags the $MFT), 44 through splits and merges of a folder index and 16 through a growth of the $MFT (all clean, after chkdsk /f at most, which reconnects new files the cut left out of their folder and frees what the cut leaked; no name that was there before is lost); on a volume too full for a second copy of the index blocks a removal updates them in place and is not crash safe |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:the_first_write_mends_the_space_maps_and_keeps_the_old_bytes`): clusters and MFT records marked used that nothing holds are freed, and ones in use that are marked free are marked used (`$Bitmap`, `$MFT:$BITMAP`), as chkdsk /f does, with a repair journal that keeps the old bytes first; nothing is repaired when anything else is wrong, and a volume whose space in use is marked free and cannot be repaired is then refused; `$MFTMirr` is not repaired (the mount refuses a mirror that disagrees), nor are system files' clusters marked free; judged by chkdsk on copies of two Windows-made volumes with the faults put in: repaired ones are clean; a cut during the repair leaves the faults it had, which chkdsk /f mends, and a later cut leaves what the same new file leaves without a repair (leaked clusters, unused security descriptors, an orphaned file), which chkdsk /f also mends; clusters BitLocker owns are never freed, and no repair under BitLocker has been judged by chkdsk |

Names: up to 255 UTF-16 units, UTF-16, case-insensitive through $UpCase; refused: NUL, slash, backslash, colon, and the Windows device names.

### FAT12, FAT16 and FAT32

**FAT12, FAT16 and FAT32** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`) | - |
| Read data | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`) | - |
| Journal | n/a | n/a |
| ACLs | n/a | n/a |
| Extended attributes | n/a | n/a |
| Hard links | n/a | n/a |
| Symbolic links | n/a | n/a |
| Compression | n/a | n/a |
| Create | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`): fsck.fat and Windows chkdsk |
| Rename and move | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`) |
| Remove | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`) |
| Overwrite | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`) |
| Times, mode, owner | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`): attributes and times |
| Check | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`) |
| Crash safety | - | real images (`release:FAT12`, `release:FAT16`, `release:FAT32`): leftovers a cut makes are put right by the checkers' own repair |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:lost_clusters_are_freed_at_the_first_write_with_the_old_bytes_kept`): lost clusters and a stale FSInfo count only, with a repair journal that keeps the old bytes first; not on a volume left dirty (refused); mkfs.fat images judged by fsck.fat, no chkdsk run on a repaired volume |

Limits and unsupported features:

- Names get Windows-style 8.3 aliases and NT case bits. A name that needs one also gets long-name entries, as Windows writes them: a reader that knows only 8.3 (DOS) sees the alias, so a volume it uses is never damaged, and nothing on the volume says whether its readers know long names, so none is refused for lacking them.
- The search-index marker (`identity`, on a read mount; a write mount has none) is a best effort: it covers the FAT (the first and last 64 KiB of one over 64 MiB) and the root folder's first 512 entries, so a file rewritten in place in a subfolder, with the same number of clusters, is not noticed.
- The health verdict reads the boot sector and the FAT's marks (dirty, FAT32 version, active FAT, a short medium); damage inside the tree is found by the check, which `write::write_check_with` and the write mount both run.

Names: up to 255 UTF-16 units, UTF-16 long names plus an OEM code page 437 8.3 alias; refused: control characters and \ / : * ? " < > |.

### exFAT

**exFAT** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | real images (`release:exFAT`) | - |
| Read data | real images (`release:exFAT`) | - |
| Journal | n/a: TexFAT is not used | n/a |
| ACLs | n/a | n/a |
| Hard links | n/a | n/a |
| Symbolic links | n/a | n/a |
| Compression | n/a | n/a |
| Create | - | real images (`release:exFAT`): fsck.exfat and Windows chkdsk; the mount for writing refuses, writing nothing: a volume left dirty or with a medium failure noted, TexFAT, a damaged up-case table, a medium shorter than the volume, and a volume its check finds damaged; also refused: a name Windows refuses, a folder over 256 MiB |
| Rename and move | - | real images (`release:exFAT`): refused when one write cannot make it: an entry set or a folder's own set that straddles a sector (copy to a new name instead) |
| Remove | - | real images (`release:exFAT`) |
| Overwrite | - | real images (`release:exFAT`) |
| Check | - | real images (`release:exFAT`): reports, never writes |
| Crash safety | - | real images (`release:exFAT`): a lost cluster is put right by chkdsk /f |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:lost_clusters_are_freed_at_the_first_write_with_the_old_bytes_kept`): lost clusters, stale FAT entries and clusters that files own marked free, only with a repair journal that keeps the old bytes first (without one the last refuses the volume); not on a volume left dirty (refused); mkfs.exfat images: fsck.exfat -n flags a file's free cluster before the repair and is clean after (fsck.exfat -p fixes that one the same way, by setting the bit); it does not look for lost clusters, so there it confirms the result and not the fault; no chkdsk run on a repaired volume |

Limits and unsupported features:

- The search-index marker (`identity`, on a read mount; a write mount has none) is a best effort: it covers the allocation bitmap (its two ends when it is over 1 MiB) and the root folder's first 64 KiB, so a file rewritten in place in a subfolder, with the same number of clusters, is not noticed.
- The health verdict reads the boot sector (dirty, medium failure, TexFAT, active FAT, a short medium); damage inside the tree, a wrong up-case checksum and bitmap faults are found by the check, which `write::write_check_with` and the write mount both run.

Names: up to 255 UTF-16 units, UTF-16, folded by the volume's up-case table; refused: control characters and the characters Windows refuses.

### ext2, ext3 and ext4

**ext2, ext3 and ext4** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:ext2`, `release:ext3`, `release:ext4`) | - |
| Read data | generated images (`release:ext2`, `release:ext3`, `release:ext4`) | - |
| Journal | generated images (`release:ext3`, `test:fast_commits_read_as_the_kernel_replays_them`): JBD2 replay in memory (checksums v2 and v3, revokes) and pending fast commits; those damaged from the first on, or of inline files, are not applied and are reported | generated images (`release:ext3`, `test:a_volume_with_fast_commits_is_written_and_reads_as_before`, `test:changes_over_an_external_journal_survive_cuts_on_either_disk`): every journaled cut passes e2fsck -fn after replay; pending fast commits are first written as one journal transaction (not those of inline files, nor on bigalloc, nor without room in the journal); the library reads and writes a journal on a device of its own when that device is given with the volume; in Disk Atlas it is picked under Journal device |
| Extended attributes | generated images (`test:kernel_made_volume_reads_back`) | generated images (`release:ext4`, `test:values_in_inodes_are_set_replaced_and_given_back`): large values go into inodes of their own on a volume with ea_inode |
| Symbolic links | generated images (`test:kernel_made_volume_reads_back`) | - |
| Hard links | generated images (`test:links_on_a_journaled_1k_volume`) | generated images (`release:ext4`) |
| Sparse files | generated images (`test:kernel_made_volume_reads_back`) | - |
| Case folding | generated images (`test:casefold_folders_match_folded_names`): casefold folders | - |
| ACLs | generated images (`test:acls_the_kernel_wrote_read_as_getfattr_shows_them`): POSIX ACLs in the form Linux hands to programs, byte for byte what the kernel shows | generated images (`test:an_acl_in_the_form_programs_see_is_kept_in_ours_and_read_back_in_theirs`): an ACL in either form is stored compactly; the kernel and e2fsck read it; new items take their folder's default ACL |
| Compression | n/a | n/a |
| Encryption | not supported: fscrypt folders are not opened | - |
| Create | - | generated images (`release:ext2`, `release:ext3`, `release:ext4`): e2fsck -fn and the kernel |
| Rename and move | - | generated images (`release:ext2`, `release:ext3`, `release:ext4`) |
| Remove | - | generated images (`release:ext2`, `release:ext3`, `release:ext4`) |
| Overwrite | - | generated images (`release:ext2`, `release:ext3`, `release:ext4`) |
| Check | - | generated images (`release:ext4`) |
| Crash safety | - | partial (`release:ext2`, `release:ext3`, `release:ext4`): a torn write of the 1 KiB superblock on a one-group volume has no backup and cannot be repaired (as for the kernel) |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:stale_free_counts_are_saved_and_put_right_at_the_first_change`): the superblock's free block and inode counts only, with a repair journal that keeps the old superblock first; e2fsck judged |

Limits and unsupported features:

- e2fsck has been run on test images only, not on real disks.

### XFS

**XFS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:XFS`) | - |
| Read data | generated images (`release:XFS`) | - |
| Journal | generated images (`test:a_linux_log_reads_as_the_kernel_recovers_it`): an unclosed log is taken in on every mount, in memory: this crate's own and one Linux wrote on a version 5 volume; an unfinished block mapping, attribute or exchange intent makes the state partial; version 4 and external logs are reported, not replayed | generated images (`release:XFS`): every operation is one logged transaction; the writer replays what it logged itself |
| Extended attributes | generated images (`test:attributes_and_acls_the_kernel_wrote_read_as_getfattr_shows_them`) | generated images (`release:XFS`): every form is written; a list too large for one leaf block (hundreds of attributes, or about 140 hard links on a volume with parent pointers) goes into the node form, checked by xfs_repair -n and Linux 7.2.15 |
| ACLs | generated images (`test:attributes_and_acls_the_kernel_wrote_read_as_getfattr_shows_them`) | generated images (`test:an_access_list_and_the_mode_stay_in_step`): set, removed and followed by chmod; a new file or folder inherits its folder's default list, as measured against Linux 7.2.15 |
| Multi-device | generated images (`test:realtime_files_read_through_the_realtime_device`): a volume with a realtime section keeps its realtime files on a second device: mount_with_realtime reads them (holes and unwritten extents too); without it the volume mounts and those files are refused by name. Disk Atlas asks for that device in the volume menu | not supported (`test:a_volume_with_a_realtime_section_is_refused_for_writing_and_left_untouched`): a volume with a realtime section is never written |
| Compression | n/a | n/a |
| Encryption | n/a: XFS has no encryption feature; an encrypted volume is a layer below it (LUKS) | n/a |
| Create | - | generated images (`release:XFS`): xfs_repair -n and the kernel mount |
| Rename and move | - | generated images (`release:XFS`) |
| Remove | - | generated images (`release:XFS`) |
| Overwrite | - | generated images (`release:XFS`) |
| Hard links | - | generated images (`release:XFS`) |
| Symbolic links | - | generated images (`release:XFS`) |
| Times, mode, owner | - | generated images (`release:XFS`) |
| Check | - | generated images (`release:XFS`) |
| Crash safety | - | generated images (`release:XFS`): 144 kernel-replayed cut images |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:stale_counts_are_saved_and_put_right_at_the_first_change`): stale free block and inode counts in the superblock, with a repair journal that keeps the old sector first; xfs_repair judged |

Limits and unsupported features:

- Writing opens version 5 volumes without quotas, a realtime section or an external log; the others stay read-only.
- Realtime files are read when the volume is opened with its realtime device (`mount_with_realtime`; without it they are refused by name) and have no extents to report; the free-space map and the metadata directory feature of the newest kernels are not supported.

### Btrfs

**Btrfs** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:Btrfs`) | - |
| Read data | generated images (`test:a_damaged_device_is_covered_by_the_mirror_or_the_parity`): data checked against the checksum tree where the volume holds a checksum; a bad copy is replaced by another or rebuilt from parity, and a file with no good copy fails with its inode and offset; nothing is written | - |
| Compression | generated images (`release:Btrfs compressed`): zlib, LZO, zstd | generated images (`release:Btrfs compressed`) |
| Snapshots | generated images (`test:a_snapshot_opens_as_it_was`): snapshots listed with path and creation time and opened read only, as btrfs subvolume list -s lists them (checked on a kernel-made image); copying out restores | not supported: snapshots are not created, deleted or rolled back; files in a writable snapshot are written like any others |
| Extended attributes | generated images (`test:every_profile_reads_with_all_its_devices`): read and listed, in every namespace; checked on kernel-made images | implemented (`test:attributes_are_set_replaced_listed_and_removed`): set, replaced and removed; the namespaces user., trusted. and security. |
| Multi-device | generated images (`test:every_profile_reads_with_all_its_devices`): RAID0, RAID1, RAID10, RAID1C3, RAID1C4, RAID5, RAID6, DUP and SINGLE read from kernel-made images, with devices missing where the profile allows it (RAID5: one, RAID6: two, through the Q parity); read only, writing a volume of several devices is refused | not supported: writing a volume of several devices is refused |
| Journal | generated images (`test:a_mixed_log_reads_as_the_kernel_recovers_it`): the log tree (what fsync saved after the last commit) is replayed in memory on reading, checked against what kernel 7.2 shows after its own replay; logs of older kernels (name-hash folder items) are reported and not replayed; nothing is written | - |
| Encryption | not supported | - |
| ACLs | generated images (`test:every_profile_reads_with_all_its_devices`): POSIX ACLs are extended attributes, read in the version 2 form programs see (checked on a kernel-made setfacl); an invalid ACL is refused on write | implemented (`test:access_control_lists_are_kept_in_the_form_the_kernel_reads`): either POSIX ACL attribute, version 2 form, checked before it is stored |
| Create | - | generated images (`release:Btrfs`): btrfs check and the kernel mount |
| Rename and move | - | generated images (`release:Btrfs`) |
| Remove | - | generated images (`release:Btrfs`) |
| Overwrite | - | generated images (`release:Btrfs`) |
| Check | - | generated images (`release:Btrfs`) |
| Crash safety | - | generated images (`release:Btrfs`): every cut checks clean |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | n/a | n/a: btrfs check changes nothing unless told to repair, so there is no fault it puts right without asking |

### F2FS

**F2FS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:F2FS`) | - |
| Read data | generated images (`release:F2FS`) | - |
| Compression | generated images (`release:F2FS compressed`): LZO, LZ4, zstd, LZO-RLE clusters | generated images (`release:F2FS compressed`) |
| Case folding | generated images (`release:F2FS`): casefold folders, hashed by their fold | generated images (`release:F2FS`) |
| Extended attributes | generated images (`test:plain_volume_matches_the_kernel`) | generated images (`release:F2FS`): in the inode's inline area and one attribute node |
| Symbolic links | generated images (`test:plain_volume_matches_the_kernel`) | generated images (`release:F2FS`) |
| Hard links | generated images (`test:plain_volume_matches_the_kernel`) | generated images (`release:F2FS`) |
| Sparse files | generated images (`test:plain_volume_matches_the_kernel`) | - |
| Encryption | not supported: encrypted files do not open; names list as base64 | - |
| ACLs | generated images (`test:acls_read_as_the_kernel_shows_them`): POSIX ACLs in the form Linux hands to programs | generated images (`test:acls_are_written_as_the_kernel_writes_them`): set, removed, followed by chmod, inherited from a folder's default list |
| Journal | generated images (`test:a_crashed_volume_reads_as_the_kernel_recovers_it`): what fsync saved after the last checkpoint is rolled forward in memory | generated images (`test:the_first_change_writes_what_fsync_saved_into_a_checkpoint`): what fsync saved is written into a checkpoint of its own before the first change, which also gives back files removed while still open when power went (orphan inodes) |
| Create | - | generated images (`release:F2FS`): fsck.f2fs and the kernel mount |
| Rename and move | - | generated images (`release:F2FS`) |
| Remove | - | generated images (`release:F2FS`) |
| Overwrite | - | generated images (`release:F2FS`) |
| Times, mode, owner | - | generated images (`release:F2FS`): mode, owner and times |
| Check | - | generated images (`release:F2FS`) |
| Crash safety | - | generated images (`release:F2FS`): 1062 images of cuts in every kind of operation pass fsck.f2fs with no line saying otherwise |
| Multi-device | - | not supported: several devices stay read-only |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | generated images (`test:a_stale_spare_checkpoint_is_saved_before_it_is_written_over`): a stale spare checkpoint pack is saved before the next checkpoint takes its place |

Limits and unsupported features:

- Volumes whose fsync chain cannot be taken whole, that fail the check after a crash, casefold folders of another Unicode table, encrypted and released-compressed files, and zoned volumes stay read-only.

### UDF

**UDF** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | real images (`release:UDF (in place)`, `test:discs_other_tools_wrote`): volumes Windows formatted (1.02 to 2.50) and mkudffs made, discs mastered by Windows' IMAPI2 (1.02 to 2.50, plain and ISO bridge) and by genisoimage -udf; no disc macOS wrote has been tried | - |
| Read data | real images (`release:UDF (in place)`, `test:discs_other_tools_wrote`) | - |
| Sparse files | real images (`test:links_and_holes_the_kernel_wrote`) | - |
| Symbolic links | real images (`test:links_and_holes_the_kernel_wrote`) | - |
| Write-once media (VAT) | generated images (`release:UDF VAT and sparable`): UDF 1.50 to 2.60 | - |
| Sparable media | generated images (`release:UDF VAT and sparable`): CD-RW and DVD-RW | - |
| Journal | n/a | n/a |
| Compression | n/a | n/a |
| Create | - | real images (`release:UDF (in place)`): kernel mount, udfinfo and Windows chkdsk; rewritable media and images, written in place on UDF 1.02 and 2.01 (mkudffs) and 1.02 to 2.50 (Windows format, 2.50 with its metadata partition), and CD-RW and DVD-RW sparable volumes; 2.60 is accepted but no rewritable 2.60 volume has been made to try it; the mount for writing refuses, writing nothing: a write-protected volume (mastered discs), a write-once or read-only partition, ICB strategy 4096, a revision above 2.60, and a volume another system left open, damaged (two files on one block included) or not consistent |
| Rename and move | - | real images (`release:UDF (in place)`, `test:a_cut_file_rename_loses_one_name_and_never_the_file`): a power cut during a rename or move can leave both names until the next write, whose replay keeps one |
| Remove | - | real images (`release:UDF (in place)`) |
| Overwrite | - | real images (`release:UDF (in place)`) |
| Append to write-once media | - | generated images (`release:UDF VAT and sparable`): VAT forms 1.50 and 2.00+; new volumes are UDF 2.01 on CD-R and DVD-R and 2.50 on BD-R; on an emulated drive, a real burner is a hand-check |
| Check | - | real images (`release:UDF (in place)`) |
| Crash safety | - | real images (`release:UDF (in place)`, `release:UDF VAT and sparable`): a volume Disk Atlas left open is replayed by the next write; until then a read shows what the cut left |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, in the app's writer); a difference stops the job and names the file; on by default except NTFS on Windows |
| Repair inside a write | - | not supported: nothing is repaired: a damaged or inconsistent volume is refused for writing until the disk check of the system that wrote it has run; only a volume Disk Atlas itself left open is replayed |

Limits and unsupported features:

- In-place writing is for rewritable media and images; mastered (write-protected) discs, write-once volumes, strategy 4096, a revision above 2.60 and a volume that is damaged or that another system left open are read-only for it.
- A power cut during a rename or move can leave a file or folder under both names, with no data lost, until the next write on the volume, whose replay keeps one: the name the file had or the one it was getting. Removing one of a file's two names as that write removes exactly that one.
- The volume UUID is the first 16 characters of the volume set identifier when they are hexadecimal digits (a 64-bit number), as UDF asks; a volume whose identifier starts otherwise has none.
- The search-index marker (`identity`) comes from the integrity descriptor's recording time, next unique ID and counts (and a write-once disc's VAT length): a system that changes a disc without recording it there is not noticed. A volume without a readable integrity descriptor has no identity.
- The health verdict reads the logical volume descriptor's write-protect flags, each partition's access type and the integrity descriptor (left open by another system: refused as unfinished; by Disk Atlas: allowed after its replay). A write-once volume has no verdict. Damage in the tree is found by `write_check`, which the first write repeats.

### ISO 9660

**ISO 9660** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): Joliet and Rock Ridge picked automatically; genisoimage images, both forms | - |
| Read data | generated images (`doc:tools/y5/diff-check.sh`) | - |
| Symbolic links | generated images (`doc:tools/y5/diff-check.sh`): Rock Ridge | - |
| Times, mode, owner | generated images (`doc:tools/y5/diff-check.sh`): Rock Ridge modes, owners and times | - |
| Journal | n/a | n/a |
| Compression | n/a | n/a |
| Create | - | not supported: an ISO image is authored whole (see atlas-optical); there is no in-place writer |

### SquashFS 4

**SquashFS 4** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): mksquashfs images: tree, metadata and content hashes equal | - |
| Read data | generated images (`doc:tools/y5/diff-check.sh`) | - |
| Compression | implemented: gzip, lzma, lzo, xz, lz4, zstd | - |
| Extended attributes | implemented | - |
| Symbolic links | generated images (`doc:tools/y5/diff-check.sh`): targets compared; opening a link gives its target path | - |
| Hard links | generated images (`doc:tools/y5/diff-check.sh`): names share one inode; link_count from extended inodes (squashfs-hardlinks case), none for a basic file inode | - |
| Times, mode, owner | generated images (`doc:tools/y5/diff-check.sh`) | - |
| Journal | n/a | n/a |
| Encryption | n/a | n/a |
| Create | - | generated images (`release:SquashFS and cramfs rebuild`): the image is rebuilt whole and swapped in (Apply); there is no in-place write |
| Rename and move | - | generated images (`release:SquashFS and cramfs rebuild`) |
| Remove | - | generated images (`release:SquashFS and cramfs rebuild`) |
| Overwrite | - | generated images (`release:SquashFS and cramfs rebuild`) |
| Crash safety | - | generated images (`release:SquashFS and cramfs rebuild`): the original stays byte-identical until the swap; cuts are sampled every 37th byte |
| Verify after write | - | implemented (`test:a_rebuilt_squashfs_that_reads_back_wrong_names_the_file_and_leaves_the_original`): Apply reads the rebuilt image back (every entry and every file) before it replaces the original; a copy into the pending overlay is not read back, it reads from its own source |

Limits and unsupported features:

- Versions before 4.0 and images with a compressed compressor-options block are not read.

### cramfs

**cramfs** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): mkfs.cramfs images (little-endian, no big file: the format stops at 16 MiB); both byte orders and the padded form are read, not differentially checked | - |
| Read data | generated images (`doc:tools/y5/diff-check.sh`) | - |
| Compression | generated images (`doc:tools/y5/diff-check.sh`) | - |
| Symbolic links | implemented | - |
| Times, mode, owner | implemented: no timestamps: the format has none | - |
| Journal | n/a | n/a |
| Extended attributes | n/a | n/a |
| Hard links | n/a | n/a |
| Create | - | generated images (`release:SquashFS and cramfs rebuild`): the image is rebuilt whole and swapped in (Apply) |
| Rename and move | - | generated images (`release:SquashFS and cramfs rebuild`) |
| Remove | - | generated images (`release:SquashFS and cramfs rebuild`) |
| Overwrite | - | generated images (`release:SquashFS and cramfs rebuild`) |
| Crash safety | - | generated images (`release:SquashFS and cramfs rebuild`): cuts are sampled every 61st byte |
| Verify after write | - | implemented (`test:a_rebuilt_cramfs_that_reads_back_wrong_names_the_file_and_leaves_the_original`): Apply reads the rebuilt image back (every entry and every file) before it replaces the original; a copy into the pending overlay is not read back, it reads from its own source |

Limits and unsupported features:

- Images over 256 MiB with shifted offsets and execute-in-place pointers are not read; the encoder refuses a file over 16 MiB and a name over 252 bytes.

### EROFS

**EROFS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`test:every_layout_and_compressor_reads_back_like_its_source`): compact and extended inodes, block sizes 1 KiB and 4 KiB, compressed directories; made by mkfs.erofs; the mount of the Linux kernel lists the same tree | - |
| Read data | generated images (`test:every_layout_and_compressor_reads_back_like_its_source`): plain, inline, chunked, fragment and deduplicated data; every file equals its source | - |
| Compression | generated images (`test:every_layout_and_compressor_reads_back_like_its_source`): LZ4 (legacy and current), LZMA, DEFLATE and Zstandard clusters; metadata compression is refused by name | - |
| Symbolic links | generated images (`test:every_layout_and_compressor_reads_back_like_its_source`) | - |
| Times, mode, owner | generated images (`test:xattrs_modes_times_and_hard_links`) | - |
| Journal | n/a | n/a |
| Extended attributes | generated images (`test:xattrs_modes_times_and_hard_links`) | - |
| Hard links | generated images (`test:xattrs_modes_times_and_hard_links`) | - |
| Create | - | not supported |
| Rename and move | - | not supported |
| Remove | - | not supported |
| Overwrite | - | not supported |
| Crash safety | - | not supported |
| Verify after write | - | not supported |

Limits and unsupported features:

- Read only: the format is built once by mkfs.erofs and never changed in place.

### littlefs 2

**littlefs 2** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:littlefs`): littlefs-python mounts and compares 472 images | - |
| Read data | generated images (`release:littlefs`) | - |
| Extended attributes | implemented: user attributes | generated images (`release:littlefs`) |
| Journal | n/a: commit logs are the format itself | n/a |
| ACLs | n/a | n/a |
| Hard links | n/a | n/a |
| Create | - | generated images (`release:littlefs`) |
| Rename and move | - | generated images (`release:littlefs`) |
| Remove | - | generated images (`release:littlefs`) |
| Overwrite | - | generated images (`release:littlefs`) |
| Check | - | generated images (`release:littlefs`) |
| Crash safety | - | generated images (`release:littlefs`): every pair is written whole to its older block |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, read-back in the app's writer); a difference stops the job and names the file |

Limits and unsupported features:

- littlefs-python has read the images of test volumes, not those of real devices.

### Amiga OFS and FFS

**Amiga OFS and FFS** (filesystem)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:AFFS`) | - |
| Read data | generated images (`release:AFFS`) | - |
| Hard links | partial: listed as other entries and not opened | not supported: refused (Julian, 2026-12-13) |
| Extended attributes | implemented: the file comment as affs.comment | - |
| Journal | n/a | n/a |
| Create | - | generated images (`release:AFFS`): xdftool fsck, unpack and fstool |
| Rename and move | - | generated images (`release:AFFS`) |
| Remove | - | generated images (`release:AFFS`) |
| Overwrite | - | generated images (`release:AFFS`) |
| Check | - | generated images (`release:AFFS`) |
| Crash safety | - | generated images (`release:AFFS`): a leaked block at worst, put right by the next writable mount |
| Verify after write | - | implemented (`test:a_copy_that_reads_back_wrong_stops_and_names_the_file`): every file copied in is read back after the commit and compared with the source (Y5 A2, read-back in the app's writer); a difference stops the job and names the file |

Limits and unsupported features:

- Directory caches (DOS\4, DOS\5) and block sizes over 512 bytes are refused for writing.

### LUKS1 and LUKS2

**LUKS1 and LUKS2** (layer)

| Feature | Read | Write |
|---|---|---|
| Password unlock | generated images (`release:LUKS`): cryptsetup opens the same images | - |
| Encryption | generated images (`release:LUKS`): AES-XTS and AES-CBC | - |
| Overwrite | - | generated images (`release:LUKS`): the inner filesystem is written through |
| Crash safety | - | generated images (`release:LUKS`): 4,251 cuts |
| Create new | - | not supported: making a LUKS volume is disk management (P4) |

### BitLocker

**BitLocker** (layer)

| Feature | Read | Write |
|---|---|---|
| Password unlock | real images (`release:BitLocker To Go`): Windows opens the same volumes | - |
| Recovery key or key file | implemented: recovery password | - |
| Encryption | implemented: AES-XTS and AES-CBC | - |
| TPM and key-file protectors | not supported | - |
| Overwrite | - | real images (`release:BitLocker To Go`): exFAT, FAT32 and NTFS inside; Windows chkdsk clean |
| Crash safety | - | real images (`release:BitLocker To Go`): after the documented chkdsk /f /x replay |
| Create new | - | not supported: encrypting a volume is disk management (P4) |

### VeraCrypt and TrueCrypt

**VeraCrypt and TrueCrypt** (layer)

| Feature | Read | Write |
|---|---|---|
| Password unlock | generated images (`release:VeraCrypt`): veracrypt --mount opens the same containers | - |
| Encryption | generated images (`release:VeraCrypt`): five hashes, cascades, hidden volumes | - |
| System-encrypted drives | generated images (`release:VeraCrypt system`) | generated images (`release:VeraCrypt system`): 345 cuts, all clean |
| Serpent and Twofish TrueCrypt | partial: read back only; no outside check | - |
| Overwrite | - | generated images (`release:VeraCrypt`): 23 containers written and opened by VeraCrypt |
| Crash safety | - | generated images (`release:VeraCrypt`): 1,483 cuts |
| Create new | - | not supported: creating a container is disk management (P4) |

Limits and unsupported features:

- Fuzz inputs are at most 11 bytes, bound by key derivation.

### Core Storage

**Core Storage** (layer)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:CoreStorage HFS+`) | - |
| Password unlock | implemented: FileVault 2 | - |
| Encryption | implemented | - |
| Multi-device | generated images (`test:a_group_reads_across_both_disks_whichever_holds_the_metadata_and_whatever_the_order`): Fusion Drive: the volume group over two disks, from the specification; no oracle, no Mac made the images; an encrypted Fusion boot volume (0x0505) is not read | not supported: a volume group over several disks is read only (Fusion Drive) |
| Overwrite | - | generated images (`release:CoreStorage HFS+`): HFS+ inside |
| Crash safety | - | generated images (`release:CoreStorage HFS+`): 330 and 126 cuts |
| Writes into unmapped space | - | not supported: refused by decision (Julian e1214121156f96) |

### Apple disk images (UDIF .dmg)

**Apple disk images (UDIF .dmg)** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:DMG (compressed)`) | - |
| Image compression | implemented: zlib, bzip2, LZFSE, LZMA, ADC | partial (`release:DMG (compressed)`): written images are tested as zlib only |
| Encryption | not supported: encrypted .dmg files | - |
| Overwrite | - | generated images (`release:DMG (compressed)`): HFS+ inside a zlib image |
| Crash safety | - | generated images (`release:DMG (compressed)`) |

Limits and unsupported features:

- hdiutil on a Mac has not run on a saved image (hand-check).

### Apple sparse bundles and sparse images

**Apple sparse bundles and sparse images** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:sparse bundle`, `release:sparse image`) | - |
| Dynamic image | generated images (`release:sparse bundle`, `release:sparse image`) | - |
| Overwrite | - | generated images (`release:sparse bundle`, `release:sparse image`) |
| Crash safety | - | generated images (`release:sparse bundle`, `release:sparse image`) |

Limits and unsupported features:

- A sparse image with a single header only; larger disks are refused.

### DiskCopy 4.2

**DiskCopy 4.2** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | implemented | - |

### VHD and VHDX

**VHD and VHDX** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): fixed and dynamic made by qemu-img, a FAT volume inside; differencing is read, not differentially checked | - |
| Dynamic image | generated images (`doc:tools/y5/diff-check.sh`) | - |
| Overwrite | - | partial: fixed VHD through the raw path; dynamic and differencing images are read-only |

### VMware VMDK

**VMware VMDK** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): monolithic sparse and stream-optimized made by qemu-img, a FAT volume inside; descriptor-based is read, not differentially checked | - |
| Dynamic image | generated images (`doc:tools/y5/diff-check.sh`) | - |

### VirtualBox VDI

**VirtualBox VDI** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): a dynamic image made by qemu-img, a FAT volume inside; fixed is read, not differentially checked | - |
| Dynamic image | generated images (`doc:tools/y5/diff-check.sh`) | - |

### QEMU qcow2

**QEMU qcow2** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`release:qcow2`) | - |
| Dynamic image | generated images (`release:qcow2`) | - |
| Overwrite | - | generated images (`release:qcow2`): qemu-img check: no corruption |
| Crash safety | - | partial (`release:qcow2`): qemu-img check reports leaks only after cuts (exit 3), as qemu's own writers do |

### Android sparse image

**Android sparse image** (image)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`test:every_chunk_kind_and_a_trailing_hole_read_back`): raw, fill and don't-care chunks; checked against simg2img | - |
| Dynamic image | generated images (`test:every_chunk_kind_and_a_trailing_hole_read_back`): holes read as zeros | - |

### Windows Imaging (WIM)

**Windows Imaging (WIM)** (archive)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`test:xpress_and_lzx_small_images_read_back`): every image as a folder; stored, XPRESS and LZX chunks; made by wimlib | - |
| Read data | generated images (`test:xpress_and_lzx_small_images_read_back`): streamed chunk by chunk; hashes match the originals | - |
| Compression | generated images (`test:xpress_and_lzx_small_images_read_back`): XPRESS and LZX | - |
| Symbolic links | partial: reparse points are listed with their target; never followed | - |

### Archives (ZIP, TAR, 7z, RAR)

**Archives (ZIP, TAR, 7z, RAR)** (archive)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): ZIP, 7z, TAR (plain, gz, xz) and cpio made by the native tools, tree and content hashes equal; RAR through libarchive is read from the seeds, not differentially checked | - |
| Create | - | partial: creation exists in part (crates/lib/src/archive/write.rs): lane R finds out what, then builds ZIP, 7z and TAR |

### GPT, MBR and Apple Partition Map

**GPT, MBR and Apple Partition Map** (partition map)

| Feature | Read | Write |
|---|---|---|
| Browse | generated images (`doc:tools/y5/diff-check.sh`): MBR (sfdisk) and GPT (sgdisk) with a FAT volume read through the map; Apple Partition Map is read, not differentially checked; damage is reported, not hidden | - |
| Hybrid and protective maps | implemented | - |

Limits and unsupported features:

- Writing partition tables is general disk management and is out of Y5 (P4).

### Linux MD RAID

**Linux MD RAID** (layer)

| Feature | Read | Write |
|---|---|---|
| Read data | generated images (`test:every_level_reads_like_the_kernel_complete_and_degraded`): RAID 0, 1, 4, 5, 6 and 10, every layout mdadm makes, byte for byte against what the kernel read from 53 mdadm-made arrays, with every single member left out (every pair for RAID 6 and 10); a parity array that was not shut down cleanly is not rebuilt; reshaping, journals not yet replayed and unknown features are refused | - |
| Multi-device | generated images (`test:mdadm_arrays_match_what_mdadm_says`): superblocks 0.90, 1.0, 1.1 and 1.2; members grouped by array, stale and rebuilding members left out, degraded arrays named | - |
| Check | generated images (`test:damaged_superblocks_stay_members_but_take_no_part`): superblock checksums, slot, size and chunk bounds, stale and rebuilding members | - |
| Overwrite | - | generated images (`test:random_writes_match_a_model_and_touch_only_the_data_areas`): RAID 0, 1 and 10 of a complete, clean array with no journal; array bytes go into the data areas only; RAID 1 and 10 are marked dirty (superblocks, all members alike) before the first write and clean after the flush, and every bit of an internal write-intent bitmap is set for as long, so a cut is resynchronised whole by Linux; the kernel's own check finds no mismatch; parity arrays, journals and bitmaps of another version (clustered) stay read only |

### LVM2

**LVM2** (layer)

| Feature | Read | Write |
|---|---|---|
| Read data | generated images (`test:lvm_volumes_match_what_lvm_says`): linear, striped, legacy mirror and raid1 volumes, degraded mirrors too, a raid1 leg still being rebuilt skipped; thin pools and snapshots are listed, not read | - |
| Multi-device | generated images (`test:lvm_volumes_match_what_lvm_says`): groups across several physical volumes; a missing one is named | - |
| Check | generated images (`test:a_damaged_metadata_copy_gives_way_to_the_other`): label, area header and text checksums; the newest valid copy; extents checked against the disk | - |
| Overwrite | - | generated images (`test:random_writes_land_where_the_model_says_and_nowhere_else`): linear and striped volumes of a complete, current group, into the volume's own extents; mirrors, snapshots and their origins stay read only, as does a group whose metadata names a disk or volume twice, or with a PV that keeps no metadata copy; LVM's metadata is never changed |

### Windows Dynamic Disks

**Windows Dynamic Disks** (layer)

| Feature | Read | Write |
|---|---|---|
| Read data | real images (`test:every_windows_made_set_reads`): simple, spanned, striped, mirrored and RAID-5 volumes of Windows Server 2003 R2 and 2008 R2 disks, hashed against ldmtool; 512-byte sectors only | - |
| Multi-device | real images (`test:every_windows_made_set_reads`): volumes across several disks; a mirror and a RAID-5 volume read with one disk missing | - |
| Check | partial (`test:hostile_databases_are_refused`): header and table-of-contents checksums, record bounds, overlapping partitions | - |
| Overwrite | - | real images (`test:ntfs_writes_through_every_writable_volume`): simple, spanned and striped volumes of the same disks: files written by atlas-ntfs, read back through ldmtool's mapping by the Linux and Windows NTFS drivers, nothing changed outside the written volumes; chkdsk finds the same single thing before and after (the old uppercase table of these volumes); never mirrored or RAID-5; the database is never changed |

### Windows Storage Spaces

**Windows Storage Spaces** (layer)

| Feature | Read | Write |
|---|---|---|
| Read data | real images (`test:every_windows_made_space_reads`): simple, two- and three-way mirror, single parity (three to five columns), dual parity (seven to ten columns, the second parity included), tiered and thin-provisioned spaces of pools made by Windows 11 (pool version 29), hashed against Windows' own reading; what Windows has not yet moved out of a space's write-back cache is read from it | - |
| Multi-device | real images (`test:every_windows_made_space_reads`): pools of two to ten disks; every layout read with each disk missing in turn, a three-way mirror and dual parity with each pair | - |
| Check | partial (`test:hostile_pools_are_refused`): header checksums, record bounds, extents inside their disks | - |

### ZFS pools

**ZFS pools** (layer)

| Feature | Read | Write |
|---|---|---|
| Multi-device | generated images (`test:pools_say_what_zdb_and_zpool_import_say`): pool discovery only: name, GUID, state, the vdev tree (disk, mirror, raidz, dRAID, log) and the devices that are missing, from pools made by OpenZFS 2.4; datasets and files are not read | - |
| Check | generated images (`test:labels_that_do_not_hold_up_are_not_believed`): the SHA-256 checksum of each label and uberblock | - |

### Optical drives and burning

**Optical drives and burning** (layer)

| Feature | Read | Write |
|---|---|---|
| Read discs through a drive | implemented | - |
| Burn on an emulated drive | - | generated images (`release:burning (emulated drive)`): CD-RW, DVD-RW, DVD+RW, BD-RE and the write-once media |
| Burn on a real drive | - | not supported: a real burner is a hand-check (no burner to test on) |

### ZFS

**ZFS** (filesystem)

Not supported yet.

Limits and unsupported features:

- Datasets are not read: atlas-zfs finds pools and their devices only (Y5 V4); the filesystem is a P3 study (A5).

### Fusion Drive

**Fusion Drive** (layer)

Not supported yet.

Limits and unsupported features:

- Read in atlas-apfs (two-device containers) and atlas-corestorage (volume groups), generated images, no oracle; the app groups the two disks and lists the volumes read only (Y5 W4); an encrypted boot volume is refused.

### Macintosh File System (MFS)

**Macintosh File System (MFS)** (filesystem)

Not supported yet.

Limits and unsupported features:

- The probe names it; there is no reader.

### ReFS

**ReFS** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

### UFS and UFS2

**UFS and UFS2** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

### bcachefs

**bcachefs** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

### NILFS2

**NILFS2** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

### JFS

**JFS** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

### BeFS

**BeFS** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

### HAMMER2

**HAMMER2** (filesystem)

Not supported yet.

Limits and unsupported features:

- P3 scope study only (A5).

## Gaps

Cells where the format has the feature and the crate lacks it or does it in part.

- HFS (classic) write Crash safety: partial (`release:HFS`): 168 crash cuts: 153 repair with fsck.hfs -fy, 15 do not; Julian accepted it (e1214144610ea3)
- HFS+ and HFSX read ACLs: partial: the ACL is an extended attribute, readable raw and not interpreted
- APFS write Repair inside a write: not supported: only what the native checker fixes without asking may be repaired, and apfsck only reports (Apple's fsck_apfs needs a Mac)
- NTFS read Journal: partial (`test:finished_changes_are_redone_and_unfinished_ones_taken_back`): an unclean $LogFile is replayed in memory: six crash images Windows 11 made (writers paused during the copy, 2 MiB logs only) match its own recovery file for file; a version 1.1 log (Windows 11 cannot make one, so none was measured) or an operation not measured is not replayed and Ntfs::log_status says so
- NTFS write Crash safety: partial (`release:NTFS`): cuts on Windows-made bases, judged by chkdsk: 25 through file operations (clean on 9, the other 16 clean after chkdsk /f /x: the $MFTMirr lags the $MFT), 44 through splits and merges of a folder index and 16 through a growth of the $MFT (all clean, after chkdsk /f at most, which reconnects new files the cut left out of their folder and frees what the cut leaked; no name that was there before is lost); on a volume too full for a second copy of the index blocks a removal updates them in place and is not crash safe
- NTFS write Encryption: not supported (`test:nothing_is_written_into_an_encrypted_folder_and_an_encrypted_file_is_not_overwritten`): EFS is never written: an encrypted file's content and streams are not changed, nothing is made in an encrypted folder; renaming and removing them is allowed
- NTFS write Journal: not supported: the writer adds no $LogFile records: it refuses an unclean log or hibernation and marks the volume dirty while it writes
- ext2, ext3 and ext4 read Encryption: not supported: fscrypt folders are not opened
- ext2, ext3 and ext4 write Crash safety: partial (`release:ext2`, `release:ext3`, `release:ext4`): a torn write of the 1 KiB superblock on a one-group volume has no backup and cannot be repaired (as for the kernel)
- XFS write Multi-device: not supported (`test:a_volume_with_a_realtime_section_is_refused_for_writing_and_left_untouched`): a volume with a realtime section is never written
- Btrfs read Encryption: not supported
- Btrfs write Snapshots: not supported: snapshots are not created, deleted or rolled back; files in a writable snapshot are written like any others
- Btrfs write Multi-device: not supported: writing a volume of several devices is refused
- F2FS read Encryption: not supported: encrypted files do not open; names list as base64
- F2FS write Multi-device: not supported: several devices stay read-only
- UDF write Repair inside a write: not supported: nothing is repaired: a damaged or inconsistent volume is refused for writing until the disk check of the system that wrote it has run; only a volume Disk Atlas itself left open is replayed
- ISO 9660 write Create: not supported: an ISO image is authored whole (see atlas-optical); there is no in-place writer
- EROFS write Create: not supported
- EROFS write Rename and move: not supported
- EROFS write Remove: not supported
- EROFS write Overwrite: not supported
- EROFS write Crash safety: not supported
- EROFS write Verify after write: not supported
- Amiga OFS and FFS read Hard links: partial: listed as other entries and not opened
- Amiga OFS and FFS write Hard links: not supported: refused (Julian, 2026-12-13)
- LUKS1 and LUKS2 write Create new: not supported: making a LUKS volume is disk management (P4)
- BitLocker read TPM and key-file protectors: not supported
- BitLocker write Create new: not supported: encrypting a volume is disk management (P4)
- VeraCrypt and TrueCrypt read Serpent and Twofish TrueCrypt: partial: read back only; no outside check
- VeraCrypt and TrueCrypt write Create new: not supported: creating a container is disk management (P4)
- Core Storage write Multi-device: not supported: a volume group over several disks is read only (Fusion Drive)
- Core Storage write Writes into unmapped space: not supported: refused by decision (Julian e1214121156f96)
- Apple disk images (UDIF .dmg) read Encryption: not supported: encrypted .dmg files
- Apple disk images (UDIF .dmg) write Image compression: partial (`release:DMG (compressed)`): written images are tested as zlib only
- VHD and VHDX write Overwrite: partial: fixed VHD through the raw path; dynamic and differencing images are read-only
- QEMU qcow2 write Crash safety: partial (`release:qcow2`): qemu-img check reports leaks only after cuts (exit 3), as qemu's own writers do
- Windows Imaging (WIM) read Symbolic links: partial: reparse points are listed with their target; never followed
- Archives (ZIP, TAR, 7z, RAR) write Create: partial: creation exists in part (crates/lib/src/archive/write.rs): lane R finds out what, then builds ZIP, 7z and TAR
- Windows Dynamic Disks read Check: partial (`test:hostile_databases_are_refused`): header and table-of-contents checksums, record bounds, overlapping partitions
- Windows Storage Spaces read Check: partial (`test:hostile_pools_are_refused`): header checksums, record bounds, extents inside their disks
- Optical drives and burning write Burn on a real drive: not supported: a real burner is a hand-check (no burner to test on)
