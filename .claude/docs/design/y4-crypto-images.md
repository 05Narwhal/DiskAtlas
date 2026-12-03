# Y4 C: encrypted volumes, image writing, qcow2 and more archives

Written by the Opus lead on 2026-12-02 (answers in §0). Plan: `../y4-lanes.md`. **Read §0 and only your unit's sections.** Lane C (§1–§4, §6), lane F (§5 BitLocker To Go in F4, §7 images in F6), lane E (§8 qcow2 in E6, §9 archives in E7). The shared interface, bins, test kit and checkers are `y4-writers.md` §2–§3.

**Intent.** An encrypted disk is a disk like any other: unlock it with its password or recovery key and read and write it directly, on Windows, Linux and macOS. In particular "APFS (Encrypted)" and "Mac OS Extended (Journaled, Encrypted)", so Disk Atlas can take over from Apple's tools as they drop HFS+ (Julian: "since apple will be dropping HFS extended which my app could replace in practice"). Plus the fstool gaps Julian chose: qcow2, writing compressed DMGs and sparse images, and five more archive readers.

**Non-goals.** Encrypting a disk that is not encrypted, decrypting one for good, changing a password or adding a key slot. Encrypted DMGs and sparse bundles. Per-file encryption (NTFS EFS, ext4 fscrypt, APFS per-file keys). Writing archives. Hardware-encrypted internal Mac disks (T2, Apple silicon).

**Anti-goals.** A key, password or decrypted block written anywhere but memory (no swap file, no log line, no crash dump: keys live in `zeroize`d buffers, `mlock` where the system allows). A write through an encrypted volume that can leave a block encrypted with the wrong key or tweak. Any code from an implementation (`y4-lanes.md` "Clean room": libfvde, libfsapfs, apfs-fuse, cryptsetup, VeraCrypt, dislocker and QEMU sources are off limits; their documentation pages and papers are not).

## §0 Julian's answers (2026-12-02)

| # | Item (his words, shortened) | Where |
|---|---|---|
| 3 | "add full support to encrypted disks as well (all encrypted disks) also since apple will be dropping HFS extended which my app could replace in practice" | §1–§6 |
| 4 | the fstool gaps, "More images and archives" | §7–§9 |

1. **Which encryption**: "APFS extended or HFS extended. And other ways of encryption." Asked again with examples: **BitLocker To Go** and **LUKS write + VeraCrypt** (also TrueCrypt volumes, which VeraCrypt reads). Not chosen: encrypted DMG / sparse bundle, per-file encryption (EFS, fscrypt). So: APFS (Encrypted) and its case-sensitive variant; Mac OS Extended (Journaled, Encrypted), which is HFS+ on a CoreStorage encrypted logical volume; BitLocker To Go on FAT and exFAT; LUKS1/2 writing (read exists); VeraCrypt and TrueCrypt read and write. BitLocker on NTFS exists (Y3).
2. **Test volumes without a Mac**: "Spec + public samples, when I get a mac I will be able to test it manually, though that will be in a couple months so for now spec and public samples." So: Apple's *APFS Reference* and published CoreStorage format notes and papers, plus freely published sample images; every Mac-made format is a hand-check line "on a Mac, when Julian has one".
3. **Image writing**: qcow2 read and write; writing compressed DMGs (UDZO, ULFO, UDBZ, ULMO) and sparse images and bundles. Not VHDX, VMDK, VDI (earlier answer, still in force).
4. **Archives**: readers for cpio, ar, cab, lha, StuffIt.
5. **The release waits for every writer**, encrypted ones included.

Lead decisions (Opus, 2026-12-02; in the draft review):

- **APFS**: volumes with one key for the whole volume (`APFS_FS_ONEKEY`, what Disk Utility makes on external disks) are read and written; volumes with per-file keys are read where the keys unwrap and refused for writing (**Julian: keep**, for good: those keys never leave the Mac's Secure Enclave).
- **CoreStorage**: written inside extents the logical volume already maps (C4; Disk Utility's "Mac OS Extended (Encrypted)" maps the whole volume at creation, C3 measures this on samples), and **Julian: include** (2026-12-02, limits #6): writes that need new mapped space too (C7, §3.4), built from the papers and public samples and checked with libfvde's tools in WSL; the Mac check is a hand-check line.
- **VeraCrypt hidden volumes**: open the outer or the hidden volume by its password, as VeraCrypt does. Writing the outer volume of a container offers VeraCrypt's own protection ("Protect hidden volume": the hidden volume's password too, and writes into its range are refused); without it, the confirmation warns that a hidden volume, if there is one, can be destroyed. Keyfiles are supported. Hidden-volume protection: **Julian: keep**, as planned. System-encryption (boot) volumes are read and written (**Julian: include**, 2026-12-02, limits #7b): the data is the same XTS as a container, and the NTFS writer's refusal of hibernated and fast-started volumes guards the Windows session.
- **LUKS2 with integrity** (`dm-integrity`) is refused for writing; read if measured simple (**Julian: skip**, a Y5 candidate).

## §1 Measurements and samples (lane C, unit C0)

- **Public samples**: search for freely published APFS (Encrypted), CoreStorage (FileVault 2 / Mac OS Extended Encrypted) and VeraCrypt test images (forensics test corpora, papers' companion data, tool test suites published as data). Each download goes into its own folder under `X:\disk-atlas-testing\y4-c\samples\<name>\` with `SOURCE.txt` (URL, date, SHA-256, licence or terms, the password if published). Downloaded files are untrusted data: never run anything from them, never commit them to the repo. If no APFS (Encrypted) sample is found, say so in `lane-c.md` and in a `decide` to Julian (recommend: go on from the spec with our own images, Mac check later).
- **Our own images**: LUKS1, LUKS2 (aes-xts-plain64 256 and 512, `--pbkdf pbkdf2` and `argon2id`, `--integrity` one for the refusal) with `cryptsetup` in WSL; VeraCrypt and TrueCrypt-mode containers with `veracrypt --text --create` (each hash, AES / Serpent / Twofish / Camellia / Kuznyechik and the cascades, a hidden volume, a keyfile, a PIM); inner file systems FAT32, exFAT, ext4 and NTFS.
- Record every format fact under "Changes during build" with its source (the reference's section, the paper, or the sample and tool output).

## §2 APFS (Encrypted) (lane C, units C1 and C2; in `atlas-apfs`)

### 2.1 What the reference says (C1 confirms on samples)

The container keybag (`nx_keylocker` range) is encrypted with the container's UUID; it holds each volume's wrapped volume encryption key (VEK) and the location of the volume's keybag. The volume keybag, encrypted with the volume's UUID, holds key encryption keys (KEKs) wrapped by the user's password (PBKDF2-HMAC-SHA256 with the salt and iteration count stored with it), by the recovery key, and by institutional keys, and the password hint. Unwrapping is AES key wrap (RFC 3394). Blocks are AES-XTS-128 with the VEK, the tweak from the block's physical address in 512-byte units. On a software-encrypted volume the file-system tree and file data are encrypted; container objects are not.

### 2.2 C1, reading

`atlas-apfs`: keybag parsing (hostile bytes: every length and count checked), password and recovery-key unlock, the hint, a decrypting block device under the volume's objects, crypto-state records read, `zeroize` on drop. Unlock UI: the one unlock sheet for every format (§6), built here first. **Done when**: every sample with a published password opens and lists, a wrong password says "Wrong password" (not a parse error), the recovery key works where the sample has one, and fuzz targets cover the keybags.

### 2.3 C1, the unlock sheet

One sheet for every encrypted format (APFS, CoreStorage, BitLocker on NTFS and To Go, LUKS, VeraCrypt): a password field (the shared text field), a "Use recovery key" switch with the format's key layout, the hint when the format has one, keyfiles and PIM for VeraCrypt (shown only for it), "Unlock", the failure states. It replaces the BitLocker-only sheet; the existing BitLocker flow keeps working through it. Lane U owns the look (dark and light, motion as every sheet): C builds it with U's components and asks lane U through `lane-u.md` for a look check.

### 2.4 C2, writing

The Y3 APFS writer, on an unlocked ONEKEY volume, encrypts every block it writes for that volume (fs-tree nodes, extents) with the VEK and the new block's physical tweak; container objects it writes (space manager, checkpoints, the object map) stay plain as the reference says; new files get the crypto-state record the volume uses (measured on samples). Refused: per-file-key volumes, a volume whose keybag needs rewriting. **Done when**: the release bar (`y4-lanes.md`) with our check and `apfsck` where apfsprogs reads encrypted volumes (else our check and a full read-back through our decrypting reader, recorded), on images made by unlocking samples and on images our C1 code makes from the reference.

## §3 Mac OS Extended (Journaled, Encrypted) (lane C, units C3 and C4; new `atlas-corestorage`)

### 3.1 What is known (C3 confirms on samples)

A CoreStorage physical volume (the GPT partition type "Apple_CoreStorage") starts with a header (signature `CS`, checksums, the metadata block locations), followed by the logical volume group's metadata and the encrypted metadata (AES-XTS with a key derived from the physical volume header). `EncryptedRoot.plist.wipekey` holds the passphrase's KEK wrapping (PBKDF2-HMAC-SHA256) and the volume master key; the logical volume's data is AES-XTS-128 with the volume key and the tweak from the logical sector. The logical volume's segment map gives logical to physical extents. The HFS+ volume lives inside the logical volume. Sources: the published FileVault 2 analysis papers and format notes (documentation, not code).

### 3.2 C3, reading

Probe (partition type and the `CS` header), the metadata (every structure checked as hostile), unlock by password and recovery key, the logical-to-physical map, a decrypting block device that the existing HFS+ reader opens unchanged. Unencrypted CoreStorage (Fusion drives' single-disk part, converted volumes) read too.

### 3.3 C4, writing

A writable decrypting device over mapped extents (a write into an unmapped range is refused until C7, §3.4, is on `dev`); the HFS+ writer runs on it unchanged, journal included. **Done when**: the release bar on unlocked samples written by us, with `fsck.hfsplus -n` run on the decrypted logical volume (exported through our reader into a scratch image for the check) and our check; Mac: hand-check.

### 3.4 C7, mapping new space (Julian, 2026-12-02, limits #6)

When the HFS+ writer needs a logical range the segment map does not map yet (thin or partly converted volumes, the single-disk part of a Fusion drive): physical extents are allocated from the physical volume's free space (as CoreStorage's own free-extent records say), the segment map gets the new entries, and a new metadata generation is written: the logical volume group's metadata and the encrypted metadata blocks with their checksums and sequence numbers (what changes between two metadata generations is measured on the public samples and recorded), the older generation kept until the new one is whole, so a cut leaves the old map valid. Sources: the published FileVault 2 / CoreStorage format notes and papers (documentation only). libfvde's `fvdeinfo` and `fvdemount` are run as outside readers (running the binaries is allowed, reading libfvde's source is not, as with fstool; F0 installs `libfvde-utils`). If no public sample has unmapped space to grow into, C7 asks Julian (`decide`) before building the case from the papers alone. **Done when**: the release bar with our check, `fvdemount` in WSL reading every file equal, and `fsck.hfsplus -n` on the logical volume `fvdemount` exposes; a crash cut at each metadata step; the metadata parser's fuzz target extended. Mac: a hand-check line (Disk Utility First Aid on a C7-written volume).

## §4 LUKS write, VeraCrypt and TrueCrypt (lane C, unit C5)

- **LUKS** (`atlas-luks`): a writable sector-encrypting device for the ciphers it reads (aes-xts-plain64 first; cbc-essiv, the others measured), the header and key slots never written. Done when: the release bar with `cryptsetup open` in WSL and the inner file system's checker after our writes through each inner writer (FAT32, exFAT, ext4, NTFS).
- **VeraCrypt / TrueCrypt** (new `atlas-veracrypt`): the header at 0 and its backup at the end (hidden volume headers at 64 KiB and from the end), salt and PBKDF2 with every hash VeraCrypt and TrueCrypt use (SHA-512, SHA-256, Whirlpool, Streebog, BLAKE2s, RIPEMD-160 for TrueCrypt) and the PIM and keyfile rules from VeraCrypt's documentation, tried in VeraCrypt's order; the header's CRCs and the "VERA"/"TRUE" magic; ciphers AES, Serpent, Twofish, Camellia, Kuznyechik and the cascades in XTS; the data area; read and write; hidden-volume protection (§0). **System-encryption volumes** (Julian, 2026-12-02, limits #7b): the header where VeraCrypt's documentation puts it for system encryption (in the boot track; measured), the encrypted range of the partition or drive, read and written like a container; Enable writing is refused while the NTFS inside is hibernated or fast-started (the existing NTFS refusal), and the confirmation names it as a Windows system partition. Test images are built by C5 from the documentation and checked with `veracrypt --text --mount --mount-options=system` in WSL; a real system-encrypted Windows is a hand-check line. New dependencies (RustCrypto crates, MIT/Apache) recorded per rule 7. Done when: every container from C0 opens, the release bar with `veracrypt --text --mount --filesystem=none` in WSL and the inner checker.
- Both open as devices in the app like BitLocker (the disk shows locked, unlock sheet, then its file system).

## §5 BitLocker To Go (lane F, unit F4; in `atlas-bitlocker`)

BitLocker on FAT32 and exFAT (removable drives): measure with Windows (`manage-bde -on` on FAT32 and exFAT VHDs through an admin script `tools\y4\make-bitlocker-togo.ps1`, password protector and recovery password) how the volume header and the metadata blocks differ from NTFS BitLocker (the FAT-looking boot sector, the discovery volume area, the metadata offsets); read and write through the existing `BitLockerTarget` with the F2/F3 writers inside. Done when: the release bar with Windows' `chkdsk` on the unlocked volume (admin job) and our check; Windows opens the written stick image with the password.

## §6 The app (lane C, unit C6)

Every encrypted format through the unlock sheet (§2.3), on all three systems' device paths (lane F's §9); the sidebar shows a lock until unlocked, "Lock" on the row and on eject; Properties › General shows the encryption (format, cipher, "unlocked"); Enable writing and the confirmations name the encryption ("Writes are encrypted with this volume's key"); the copy path needs nothing new. Driven: each format on a test image, dark and light screenshots of the sheet for each format's variant. Mac-made formats are hand-check lines on a Mac.

## §7 Writing compressed DMGs and sparse images (lane F, unit F6; `atlas-dmg`, `atlas-sparsebundle`)

- **UDIF compressed** (UDZO zlib, ULFO LZFSE, UDBZ bzip2, ULMO LZMA): a write into a compressed chunk decompresses it, applies the change, recompresses it (same method) and appends it as a new chunk at the end of the data fork; the `blkx` tables (plist resource), the data-fork and master checksums and the `koly` trailer are rewritten last, so a cut leaves the old trailer pointing at the old chunks. Space of replaced chunks is not reclaimed (no compact). Signed images: the signature is removed on write and the confirmation says so. Checkers: `fstool verify` and a read-back with `dmg2img`/`7z`; macOS `hdiutil verify` is hand-check.
- **Sparse image** (`.sparseimage`): band allocation in the header's band map, new bands appended. **Sparse bundle**: new and changed band files in `bands/`, `Info.plist` and `token` unchanged unless the size changes (it does not: no resize). Checkers: `fstool` read-back, our check of the inner file system.
- The release bar applies (crash cuts on the container level: a cut never loses data written before the last completed trailer or band write).

## §8 qcow2 (lane E, unit E6; new `atlas-qcow2`)

Read v2 and v3: header and extensions, L1 and L2 tables (extended L2 with subclusters), refcount tables and blocks, compressed clusters (zlib, zstd), zero clusters, backing files (relative paths, read through the chain; a missing backing file is a clear error), internal snapshots listed (the active state is what opens), `crypt_method` ≠ 0 refused (not chosen). Write: allocate-on-write (new cluster, refcounts, L2 table allocation), a write to a compressed or backing cluster copies it first, the dirty bit (incompatible feature bit) while open, `lazy_refcounts` honoured. Opens as an image like VHD in the app. Done when: the release bar with `qemu-img check` (leaks after a cut are allowed, corruption is not) and `qemu-img compare` against the expected raw.

## §9 More archive readers (lane E, unit E7; new `atlas-archive`)

cpio (newc, crc, odc, binary), ar (GNU and BSD long names), cab (Store, MSZIP, LZX, Quantum; from Microsoft's published [MS-CAB] and LZX documentation), lha/lzh (headers level 0–3; lh0, lh5, lh6, lh7, and lh1 if simple), StuffIt (classic methods that are documented, and StuffIt 5's container; unsupported methods listed as "can't open this compression method"). Each plugs into `crates/lib/src/archive/mod.rs` as the existing formats do (browse, Quick Look, extract, search inside), with a fuzz target. The existing zip, 7z, tar and RAR readers stay where they are (moving them is not Y4).

## Changes during build

(Lanes: one line per decision or measurement, with the unit, the date and how it was measured.)
- C0, 2026-12-02 (dfvfs test data, Apache-2.0, `X:\disk-atlas-testing\y4-c\samples\*\SOURCE.txt`): public samples with published passwords exist for APFS (Encrypted) (`apfs-TEST`; GPT, container at LBA 40, `nx_flags` 4 = software crypto, `nx_keylocker` at block 88, count 1; volume `apfs_fs_flags` 0x8 = ONEKEY, case-insensitive), FileVault 2 CoreStorage (`fvde-TEST`; qcow2, 512 MiB, PV at LBA 40, LV 160 MiB, journaled HFS+), unencrypted CoreStorage (PV with no partition table, LV 11 MiB in a 47 MiB PV), LUKS1 and LUKS2 (`luksde-TEST`, aes-cbc-plain, sha1; the LUKS2 one asks argon2i with 1 GiB) and BitLocker To Go (`bde-TEST`, for F4). No recovery-key sample was found (C1, C3: tested on our own volumes only, Mac hand-check).
- C0, 2026-12-02 (`fvdeinfo`, `pyfvde`): Kali's `fvdemount` (libfvde 20240502) is built without FUSE and mounts nothing. The outside reader for C3, C4 and C7 is `y4-c\scripts\fvde-export.py` (python3-libfvde, `python3 -I`): it unlocks and writes the logical volume to a file, then `fsck.hfsplus -n -f` runs on that. Both CoreStorage samples export whole and pass.
- C0, 2026-12-02 (`apfsck -u -w`): apfsprogs refuses software-encrypted containers ("Software encryption: not supported"), so C2's checker is our `check` plus a full read-back (§2.4's else branch).
- C0, 2026-12-02 (`veracrypt --text` 1.26.31): KDFs are SHA-512, SHA-256, BLAKE2s-256, Whirlpool, Streebog and **Argon2** (not in §4's list: C5 reads it too, parameters from VeraCrypt's documentation); ciphers are the five and ten cascades (CLI names `AES-Twofish` for the menu's `AES(Twofish)`); a password under 20 characters needs PIM 485 or more; volume format version 2 with an embedded backup header. 1.26.31 refuses TrueCrypt volumes ("TrueCrypt format volumes are no longer supported"), so §4's checker cannot cover them: `tcplay` 3.3 makes and maps them (AES in this kernel; no Serpent or Twofish in WSL's dm-crypt). Asked Julian which checker C5 uses (e1202205538397; recommended: tcplay for AES, our read-back for cascades). VeraCrypt 1.25.9 console (it has TrueCrypt mode) is downloaded and hash-checked in `y4-cdownloads`; auto mode denied the script that would unpack and run it as root, so it was not run.
- C0, 2026-12-02 (`tcplay -i`): TrueCrypt PBKDF2 iterations RIPEMD-160 2000, SHA-512 1000, Whirlpool 1000 (info output per image); 8 MiB container: data offset 256 sectors, IV offset 256, volume 15872 sectors.
- C0, 2026-12-02: WSL's kernel has no dm-integrity (`CONFIG_DM_INTEGRITY` unset), so no `--integrity` LUKS image can be made; C5 tests that refusal on a header built by `atlas-luks`'s test builder.
- C1, 2026-12-02 (Julian, e1202205538397): C5's outside checker for TrueCrypt volumes is `tcplay` for AES and our own read-back for the cascades (Serpent, Twofish). The downloaded VeraCrypt 1.25.9 .deb stays unrun.
- C1, 2026-12-02 (Apple's *APFS Reference*, downloaded to `y4-c\downloads\apple-apfs-reference`; published format notes, jtsylve.blog "APFS Keybags" / "APFS Wrapped Keys" / "APFS Decryption"; measured with `y4-c`'s probe on the dfvfs sample and held by `atlas-apfs` `crypt::tests::published_sample_opens_with_its_password`):
  - Keybags are AES-128-XTS with the key UUID‖UUID (container: `nx_uuid`; volume: `apfs_vol_uuid`), 512-byte units numbered `paddr × bs / 512`. After decryption the object checks by Fletcher-64; `o_type` reads `keys` (container) and `recs` (volume), oid 0. `kl_nbytes` counts the locker's 16-byte header and the entries.
  - Wrapped keys: `SEQUENCE { [0], [1] HMAC, [2] salt(8), [3] { [0], [1] uuid, [2] flags, [3] wrapped(40), [4] iterations, [5] salt(16) } }` (`[4]`, `[5]` in a KEK only). HMAC-SHA256 over the whole TLV of `[3]`, keyed SHA-256(`01 16 20 17 15 05` ‖ `[2]`). Password key: PBKDF2-HMAC-SHA256 over `[5]`, 180,920 iterations in the sample; RFC 3394 twice (KEK, then VEK); the 32-byte VEK is the XTS-AES-128 key itself (the notes' "composite key" is not used). Flags as big-endian: KEK `0x0200a9ab`, VEK `0x0100a9ab`.
  - File-system tree nodes: those whose volume object map value has the ENCRYPTED flag, units `paddr × bs / 512`. Container objects, the volume object map, the superblocks: plain. `nx_flags` 4 (software), `apfs_fs_flags` 0x8 (ONEKEY).
  - File data and xattr streams: units start at `crypto_id × bs / 512` and step by one per 512 bytes (all 8 sectors of each block checked). `crypto_id` is a block address: used raw as the tweak it gives noise. In the sample it equals `phys_block_num` in every extent, so "`crypto_id`, not the address" rests on the reference, the notes and the test kit's shifted ids. Every extent has flag `0x01` (`FEXT_CRYPTO_ID_IS_TWEAK`).
  - For C2: inode `dstream.default_crypto_id` is 4 (`CRYPTO_SW_ID`), protection class 3; the crypto-state record with id 4 reads `01000000 0500 0000 00000000 03000000 87014112 0100 0000` (refcnt 1, major 5, class 3, os 0x12410187, revision 1, key length 0). The superblock's `apfs_meta_crypto`: major 5, class 6, os 0x12410187, revision 1.
  - The sample has no password hint, no recovery key, and no file over 512 bytes; `apfs_er_state_oid` (superblock offset 976) non-zero is refused.
- C1, 2026-12-02: choices with no sample behind them, each tried against its own checksum or check value: the password key is 16 bytes when the KEK's `KEK_FLAG_CORESTORAGE` (bit 48) is set, and a KEK with a zero second half is cut to 128 bits; a 128-bit VEK is extended with either half of SHA-256(VEK ‖ volume UUID) (the notes disagree), whichever opens the tree; a recovery key is tried hyphenated and plain.
- C1, 2026-12-02: AES-XTS in `atlas-luks` now gives the cipher 32 blocks at a time: 908 to 1593 MiB/s decrypting, one thread, release (`atlas-apfs` `crypt::tests::decrypt_throughput`). Whole decrypted payloads of `l2-xts512-4k.img` and `l1-xts256.img` hash the same as `cryptsetup`'s mapping (`y4-c\scripts\luks-plain-sum.sh`).
- C1, 2026-12-02 (for lane F): `atlas-fat` refuses the FAT inside `l2-xts512-4k.img` ("root entries 0"): `mkfs.vfat` forced FAT32 with 4096-byte sectors and 12,288 clusters, below FAT32's minimum, so the reader takes it for FAT16.
