# Y4 lane C (encryption)

## C0: measurements and samples (2026-12-02)

Done. Facts: `design/y4-crypto-images.md` "Changes during build" (C0 lines). Everything lives under `X:\disk-atlas-testing\y4-c\` (never committed):

- `samples\dfvfs-*\` (each with `SOURCE.txt`): `apfs_encrypted.dmg` (`apfs-TEST`), `fvdetest.qcow2` (`fvde-TEST`), `cs_single_volume.raw` (unencrypted CoreStorage), `luks1.raw` / `luks2.raw` (`luksde-TEST`), `bdetogo.raw` (`bde-TEST`, **lane F may use it in F4**). One web search for public VeraCrypt or TrueCrypt sample containers with known passwords found none; our own cover the matrix.
- `images\luks\` (`MANIFEST.txt`, `*.luksDump`, `*.files` = SHA-256 of the inner files): LUKS1 xts 256 (FAT32), xts 512 sha512 (exFAT), cbc-essiv (ext4); LUKS2 xts 256 pbkdf2 (NTFS), xts 512 argon2id (ext4), xts 512 4096-byte sectors (FAT32).
- `images\vc\` (`MANIFEST.txt`, `*.props`, `*.files`): 6 KDFs, 15 ciphers and cascades, inner FAT16/FAT32/exFAT/ext4/NTFS, keyfile (`keyfile.bin`), PIM 7, default PIM, a hidden volume (Serpent/SHA-256 inside AES/SHA-512); TrueCrypt by tcplay: RIPEMD-160, SHA-512, Whirlpool (AES, filled), one 3-cipher cascade (header only, no files).
- `scripts\`: `make-images.sh luks`, `make-vc.sh` (+ `make-vc-cascades.sh`), `tcplay-pty.py`, `fvde-export.py` / `.sh`, `inspect-samples.sh`.
- WSL packages installed as root by this lane: `tcplay`, `python3-libfvde` (veracrypt-console 1.26.31 and libfvde-utils were already being installed or present).
- For C5: dfvfs `luks2.raw` asks argon2i with 1 GiB: check `atlas-luks`'s KDF cap against it. For C7: both CoreStorage samples have free space in the PV beyond the LV (whether the segment map leaves holes inside the LV is C3's to measure).

**Open.**
- unverified: no LUKS `--integrity` image (WSL has no dm-integrity); the refusal is untested -> C5
- unverified: TrueCrypt cascades with Serpent or Twofish have header-only images that no outside tool run here has mapped; Julian (e1202205538397, answered in C1): tcplay for AES TrueCrypt volumes, our own read-back for cascades -> C5
