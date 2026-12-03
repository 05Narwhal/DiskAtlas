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

## C1: APFS Encrypted read and the unlock sheet (2026-12-03)

Done. Engine: `atlas-apfs` (`8680b9c`, in its `main`) reads software-encrypted volumes (container and volume keybags, password and personal recovery key, hint, decrypting block device, crypto-state records, `zeroize`); `atlas-luks` (`fbabf44`, in `main`) gives AES-XTS 32 blocks at a time (908 to 1593 MiB/s decrypting). Measurements are in `design/y4-crypto-images.md` "Changes during build" (C1 lines). Fuzz: `apfs_keybag` ran 601 s (40.6 M runs, no finding) and 201 s on the final code; the `apfs_mount` target also tries an unlock on a locked volume (run in the resume below).

App: one unlock sheet for every locked volume (`components/unlock_sheet.rs`, `state/unlock.rs`, `Sources::password_ask` carries format, hint, failure): title and format line, password field (dots), "Use recovery key" switch only for APFS and BitLocker (typed as 24 letters/digits or 48 digits, hyphens added as typed), the hint, "Unlocking..." while the key is derived, "Wrong password. Try again." kept in the sheet, any other failure text shown in the sheet (it no longer closes into a toast). It replaces the volume half of the archive strip; the strip is archives only now. Space, Backspace and paste reach the field through `keymap::unlock` actions in their own `UnlockInput` context: in `PdfInput` the viewer's `Ignore` bindings (space, K, M, arrows) swallow the key before the field's key handler runs (GPUI matches bindings first), and in the list context Backspace is "go up", Ctrl+V is Paste.

Driven in the real window (profile `y4-c`, dark and light, by pid): APFS `apfs-TEST` (wrong password shows the sheet's message; pasted `apfs-TEST` unlocks, 3 items, `passwords.txt` previews decrypted), recovery switch (text grouped `ABCD-EFGH`), LUKS `l1-xts256.img` (31-character password with spaces unlocks, files listed), BitLocker (Y3's `bitlocker-xtsaes128.vhd` copy, light theme: wrong password, then right one, `secret.txt` listed). Tests: `cargo test -p disk-atlas unlock`, `cargo test -p disk-atlas-lib apfs`, `atlas-apfs` `crypt::tests`; fmt and clippy `-D warnings` clean for `disk-atlas` and `disk-atlas-lib`.

Resume (2026-12-03, the session before ended without a hand-off): rebased onto `dev` (`672b686`, no conflicts); again fmt, clippy `-D warnings` on both app crates, `cargo test -p disk-atlas unlock` (4 passed) and `-p disk-atlas-lib apfs` (5 passed), `atlas-apfs` `crypt` tests (7 passed, 2 ignored). `apfs_mount` ran 601 s in WSL on the rebased tree (170 k runs, no finding), on a copy under `~/y4c/ws` with the `X:/` crate paths rewritten to `/mnt/x/`. For C5: `atlas-luks` `main` has an uncommitted `Cargo.toml` bump to `26.0.3-a` (dated 2026-11-27, as in many other atlas crates; the app's workspace asks for that version); left as found, so the `atlas-luks-y4c` worktree still says `26.0.2-a`.

Held hand-off (e120315351337f, Julian: Fix now): the recovery-key item's owner was not a bare `hand-check` (the Mac note followed it); the note now stands before the arrow. Tried in this session: one more web search found no public APFS sample with a recovery key; `pyfsapfs` (already in WSL) opens our test container with its recovery key (design "Changes during build"). A Mac-made volume is still unchecked.

**Open.**
- missing: `atlas-apfs` `cargo clippy --lib -- -D warnings` with no features (the hostile-byte lints) fails with 42 errors, all in files C1 did not touch (`write/recs.rs` 27, `write/hash.rs` 9, `write/files.rs` 2, `write/links.rs` 2, `write/mount.rs` 1, `check_records.rs` 1); pre-existing before C1 (C1 changed no lint settings), `crypt/` is clean -> C2
- unverified: the recovery-key path on a real APFS volume (needs a Mac: FileVault-style recovery key on an external APFS volume): no public sample has a recovery key, so no Mac-made recovery record has been opened; the typed-key layout is checked, and our test container's record opens in our tests and in libfsapfs -> hand-check
- unverified: `bdetogo.raw` (dfvfs's BitLocker To Go) is Vista-style (elephant diffuser) and refused as "not supported", so BitLocker To Go through the sheet was driven with Y3's Windows-made VHD, not that sample -> F4
- missing: the sheet's keyfile and PIM fields for VeraCrypt (design §2.3) are not built; the sheet has no place for them yet -> C5
- missing: look check by lane U (dark and light, motion as every sheet): the sheet is `components/unlock_sheet.rs`, card, switch and field in `theme::metrics::UNLOCK_*` -> U3
- missing: the same swallowed keys in the archive password strip (`components/archive_password.rs`, `PdfInput`: a password with a space, K or M cannot be typed there; fix: the sheet's `UnlockInput` context and `keymap::unlock` actions) and in the Compress sheet's name field if it uses `PdfInput` the same way -> U3
