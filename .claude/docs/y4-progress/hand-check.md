# Y4 hand-check list (Julian)

Written by Unit Z from the carried ledger (`X:\disk-atlas-testing\y4-run\open-items.jsonl`, owner `hand-check` and the Z items that need hardware or a person). One line per thing a machine here could not check. **The release does not wait for any line of this file** (`y4-lanes.md`, Unit Z step 4); the writers' release bar is `release.md`.

Julian has no Mac and no real burner (memory: no-mac-no-burner), so those rows are in their own sections: nothing here is asked of him until he has the hardware.

## On this PC (Windows)

- **Camera or phone (U1).** Plug a real phone or camera in: it must still be listed with the shim filter in place (the `usb#vid_` ids are covered by a test, no device was plugged in).
- **Unplugged stick (F4).** The app's idle-close-then-pull path on a real removable FAT stick.
- **BitLocker To Go made by Windows 11 (F4).** The stick's `MSWIN4.1` header (metadata GUID at 424) was only made synthetically; format a stick with Windows 11 and open it. `bdetogo.raw` (Vista style, elephant diffuser) stays refused as "not supported".
- **UDF 2.50 and 2.60 (X4, X7).** This machine formats up to 2.50 and `mkudffs` has no 2.50/2.60 image with a metadata partition: a Windows 11 `format /fs:udf /v:2.60` volume written by the app, then `chkdsk`. Also how Windows reads data recorded through long ADs into the physical partition.
- **The ext cut with no backup superblock (E4, E5).** Open the "no backup" images in `X:\disk-atlas-testing\y4-e\e4\cuts\` in the app and say whether the refusal text is enough.
- **Windows system drive with VeraCrypt (C5, C6).** A real fully encrypted system drive (`area_len == volume_size`, GPT/UEFI, 4Kn): nothing here can make one. On Windows the write guard refuses a disk that holds a Windows volume, so a real system drive with a recovery partition probably never passes; try it.
- **Streebog system volumes (C5).** The iteration count 2048 x PIM (200,000 at PIM 0) is from the documentation; only a real VeraCrypt can map such a drive.
- **Elevated close (U4).** Alt+F4 and the taskbar's right-click "Close window" on one and on several windows while elevated (the thumbnail X was the measured path).
- **Multi-monitor tabs (U2).** A maximized source window, a second monitor with another scale, and a drop between two existing tabs of the target window.
- **Motion (U1, U2, U3, U5, U6, U7).** Watch once at 60 fps: the size's fade while the sidebar is dragged, the tab dock and strip entry (looked at in 9 to 12 fps contact sheets only), the selection's slide between tabs, the scrollbar's fade and the bar waking from a wheel scroll alone, the Columns strip's animated scroll and a folder with thousands of children scrolled with a held key, the storage review's fades.
- **Real deletes in Storage (U6).** A real delete from the Temp, Recycle Bins and review squares (the confirmations were driven and cancelled to keep Julian's data).
- **A Storage review beside an open disk (U7).** The open-image guard on a scratch image opened in the running page.
- **Real FAT and exFAT, a Windows-made volume (F2, F3).** `chkdsk` after a write session on a stick of each.
- **Burning with a real drive (F7, F8), when one is bought.** The host hold (Windows lock and dismount, whether `\\.\CdRomN` reads while the volume is locked, whether Explorer's handle on the drive letter makes the hold refuse a burn as `InUse`, blank discs especially; Linux udisks2 unmount), a burn on each media Julian owns, the Windows write-access handle that reads a disc's state, the ejected row of a real drive, the speed and time left against a real drive's pace, whether a plain user may burn, whether Windows opens a burned VAT disc, the write unit a real drive wants (the emulated drive's `blocking()`), the CD-R gaps and DVD-R reservation (emulator rules are from the MMC-3 draft, not a drive).
- **A real Amiga disk (B6).** AFFS read on a dump with a boot block of another size or a root block not in the middle, AFFS written onto a real HDF; a cut during a rename or move leaves the item hidden or leaked blocks until the next writable mount (the confirmation says so).
- **A real flash dump (B6).** littlefs written onto one.
- **Btrfs made and used by Linux (B7).** LZO and compressed writes on a Linux-made volume the kernel then uses with its own compression mount options; compression speed on a removable or spinning drive.
- **A SquashFS or cramfs image on a FAT, exFAT or network folder (B5).** Apply's replace there.
- **The delete wording on SquashFS and cramfs (B5).** The question says "This cannot be undone." although Discard undoes it until Apply (kept as the conservative text).
- **Real installers (E7).** LZX and Quantum cabinets from a real installer (multi-folder, a cabinet set, other windows); a StuffIt archive written by StuffIt (layouts the forged sample lacks fail as "entry without its marker", not wrong bytes); a real crashed qemu's image with lazy refcounts (E6).
- **Real USB stick on Linux (F5).** The guard's partition-type choices, udisks2 unmount and remount and the polkit prompt (WSL has no systemd or system bus).
- **Screens Z3 did not drive in a window (session 3; the ones it did drive are in `X:\disk-atlas-testing\y4-z\shots\`):** a Btrfs image (Enable writing, a refusal, the bin) and an F2FS image; Properties of a link and of a hard-linked pair on ext, a copy of the pair; the SquashFS and cramfs pending bar's busy band and a second tab after Apply; qcow2's Enable writing note; extract from an archive and search inside one; the dirty-volume refusal; the two `linux_owner.*` rows; X9's casefold name; U8; the UDF and FAT Delete-to-bin dialogs; the BitLocker To Go copy; the compressed-DMG paragraph; the Columns keys; the duplicates review. Also the new text for an unrecognised volume ("Disk Atlas does not recognise this volume"; open `ext-in`-style damaged image). To look: open the image, right-click the volume in the sidebar for Enable writing, in both themes.

## Linux

- **A Linux checkout (F5, U5, U6, U7, U8).** The Disks section (loop devices, the Enable writing confirmation), Columns, the temp rules in the Storage squares (written from the design's table, only Windows built), the picker's window (it opened under X11 in WSLg, no screenshot) and the rfd fallback through a running xdg portal. No Linux GPUI build under WSLg was made.
- **Kernel mounts the engine's own images (E5).** Casefold volumes written through `ops.rs` were checked with `e2fsck`; Kali's kernel in QEMU was not run (the WSL kernel cannot mount casefold). 1 KiB-block volumes of 1 GiB from `mke2fs` 1.47.4 have a 1 MiB orphan file this kernel refuses; retry with `-E orphan_file_size=256k` or Kali's kernel.
- **F2FS (X6, X9).** The normal (not compact) checkpoint summary layout was never produced by a kernel, so the writer refuses it and the reader reads it from the documentation only; zoned and several-device volumes are refused but the refusal was not exercised; `lsattr` shows the index flag on every folder the kernel makes and not on ours (no effect found).
- **UDF write-once (X7).** "Previous VAT ICB" in the new VAT's header, and the write into a remapped packet on a real spare, were not seen by any other implementation.

## The Mac rows (after Julian has a Mac)

- **APFS Encrypted (C1, C2).** The recovery-key path on a real external APFS volume (no public sample has a recovery key; the typed-key layout is checked and the test container's record opens in our tests and libfsapfs). A Mac's own view (Disk Utility First Aid, a mount on macOS 12 or later) of a volume written here.
- **Core Storage (C3, C4, C7).** A Mac-made volume with a recovery key, a hint, several users or the iCloud user; refusals tested on synthetic volumes only (`EncryptedRoot.plist.wipekey` on the Recovery HD, a compressed or chained context, a conversion in progress, `0x0505` boot extents, a Fusion Drive over two disks); Disk Utility First Aid and a mount of a volume written by C4. A volume with unmapped space is refused for writing on purpose (Julian e1214121156f96); a Mac that can check one would let the C7 notes be built.
- **DMG, sparse image, sparse bundle (F6).** `hdiutil verify` and attach a saved compressed DMG, a written sparse image and a written bundle. The Apple targets were type-checked in WSL; none ran.
- **Disks on macOS (F5).** `list()` (`diskutil` plists), unmount and `authopen`: type-checked, never run. APFS written from Linux has no outside file comparison except `apfsck` and our own read-back.
- **The lib for macOS (F5, F7, F8).** `cargo check -p disk-atlas-lib --target aarch64-apple-darwin` (and `-p atlas-qcow2`) on a Mac or with a darwin cross toolchain: from Windows and WSL it stops in `zstd-sys`'s build script, which needs a C compiler for the target. The pure-Rust writer crates (`atlas-dmg`, `-sparsebundle`, `-fat`, `-exfat`, `-ext`, `-udf`, `-optical`, `-fs-core`) type-check for `x86_64-apple-darwin` here.
- **Burning on macOS (F7, F8).** Refused with its own sentence (Julian e1214081551a93, "Accept: burning stays refused on macOS"); the IOKit SCSI transport is not built.
- **The app (U2, U5, U6, U7, U8).** The non-Windows arms of `platform/tab_window.rs` (written, not built), Columns, the temp rules, the picker (`mdfind` lookup, bundle id, rfd fallback on the main thread).

## Not hardware: known limits kept on purpose

These are engine limits the lanes measured and left, so they are not checks for Julian; they go to the crates' READMEs and the release notes.

- ext (E5): attribute values in their own inodes (`ea_inode`) refused on write; `largedir`, `mmp` writes and block sizes other than 1 and 4 KiB only lightly exercised; `meta_bg` with `s_first_meta_bg` above 0 and 64 KiB-block folders never on a real image; larger kernel-written journals (wrapped, revokes), journals on bigalloc or 64 KiB blocks; one-group fixtures have no superblock backup; a move into a project folder shows a refusal where Linux's `mv` copies.
- qcow2 (E6): the writer never compresses a cluster; backing files of other formats refused, a backing file is only read; chains up to 16 files; images over 16 777 216 L1 entries or a refcount table over 64 MiB refused for memory; a 4 KiB-cluster copy writes at 0.12 of raw speed and a 64 KiB one at 0.75 (a write-back of table entries until `flush()` would cut it, not built).
- StuffIt 1.x to 4 and Installer methods 6, 8 and 14 list and say "unsupported" (Julian e1213190730e26: "Leave unsupported").
- UDF (X7): the fixture-only limits listed in the X7 Open block (no reach control for the fuzz targets, `check` does not verify FID tag locations, a second remap, files over about 114 GB, other revisions for new blank discs, the UDF 1.50 blank form).
- Classic HFS (Julian e1214144610ea3, "Accept the limit and document it"): the format has no journal, and 15 of 168 crash cuts (cuts inside writes that touch two catalog leaves) leave a volume Apple's `fsck.hfs -fy` cannot repair; the other 153 repair clean. The Enable writing confirmation for classic HFS says so.
- Renaming a file that has several names is refused on UDF (Julian e1211150435dc1); deleting `C:\Windows\Temp` through an elevation helper is not built (Julian e1211135926f05, "Keep as built"); writes into unmapped Core Storage ranges are refused (Julian e1214121156f96).
