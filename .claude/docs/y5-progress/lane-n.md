# Y5 lane N progress

## A1 gap list for lane N (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- HFS (classic), write side, CrashSafety: partial (168 crash cuts: 153 repair with fsck.hfs -fy, 15 do not; Julian accepted it (e1214144610ea3))
- NTFS, write side, CrashSafety: partial (25 cuts on a Windows-made base: chkdsk clean on 9, the other 16 clean after chkdsk /f /x (the $MFTMirr lags the $MFT))
- NTFS, write side, Acls: partial (set_security exists; the audit decides which operations keep descriptors right (lane N))
- NTFS, write side, AltStreams: partial (lane N audits create and remove of streams)
- NTFS, write side, Journal: not supported ($LogFile is not written (lane N))

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- HFS (classic), write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- HFS+ and HFSX, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- NTFS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- APFS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)

**Tier 3 missing feature or limit**

- HFS+ and HFSX, read side, Acls: partial (the ACL is an extended attribute, readable raw and not interpreted)
- NTFS, read side, Acls: partial (raw security descriptors through FileSystem::security; not interpreted (lane N audits))
- NTFS, read side, Encryption: not supported (EFS files report Unsupported)
- NTFS, read side, Journal: not supported ($LogFile is not replayed (lane N, P1))
- APFS, read side, MultiDevice: not supported (Fusion Drive containers (lane W))


## From A2 (2026-12-15): replay and detect

- unverified: APFS refuses an unclean container (`atlas-apfs write/tx.rs:267, 275, 280, 924`); no test found -> N5
- unverified: NTFS refuses a `$LogFile` that is not clean and a hibernated volume (`atlas-ntfs write/volume.rs:238`), without replay (N1); no test of the refusal -> N1
- unverified: HFS refuses (`atlas-hfs write.rs:1457`, test `write_tests.rs:182`); HFS+ replays its journal and refuses a dirty one (`atlas-hfsplus write.rs:2068`, test `journal_write_tests.rs:1028`)

## From A4 (2026-12-15): the P5 additions (unit N6)

fs-core has new defaulted `FileSystem` methods (`link_count`, `volume_uuid`, `health`, `capabilities`) and the rule that a state that forbids writing is `Error::ReadOnly`. Your part is unit N6 (row in the plan).

- missing: `capabilities()`, `volume_uuid()`, `link_count()` and `health()` for HFS, HFS+, APFS and NTFS (read and write mounts), each verdict pinned by a test -> N6

## N1: NTFS `$LogFile` (2026-12-16)

**Done** (`atlas-ntfs`, fast-forwarded into its `main` at 586a7dd). `mount` replays a log Windows did not close, in memory: redo, then undo of unfinished transactions; `Ntfs::log_status` says clean, replayed or not replayed and why. Nothing is written by a mount. The writer keeps refusing an unclean log or hibernation (tests), `check_writable` also refuses a volume read through a replay, and `check::check` looks at the disk as it is. New: `lfs.rs`, `replay.rs`, fuzz target `ntfs_log`.

**Measured** (six dirty VHDs Windows 11 made, against Windows' own recovery of the same bytes; `replay_measure`): 1,156 differences in names, sizes and contents without replay, 0 with it; every listed name is also found by lookup; 11 changes of unfinished transactions taken back; the checker's findings differ only by our still-dirty log and by the USN journal trim Windows makes after recovering (its `$J` record has a later LSN than the log's last). Mount 7 to 31 ms with replay, under 1 ms without (release, 2 MiB logs). Fuzz: `ntfs_log` 10 + 4 minutes and `ntfs_mount` 4 minutes, no crash. Gates: fmt, clippy `-D warnings` and `--lib`, 343 tests.

**What the images taught** (not in the published descriptions as used here): the 2.0 log keeps 32 tail pages after the two restart pages; a tail copy holding only the end of a record names a record of the page before; all-zero payloads are logged as a length with no bytes; `0x0A` carries (cluster, count) pairs; `0x25` changes nothing.

**Making dirty images** (scripts in `X:\disk-atlas-testing\y5-n\`): the raw copy must be taken with the writers paused (`dirty-snap3.ps1`). With them running the copies were torn and Windows itself found them corrupt (`snaps2`); the first set (`snaps`) copied the log last and so never had anything to replay.

**Julian** (e1216151724b15): no `$LogFile` writing; the writer stays unlogged.

**Open.**
- unverified: the 32 tail pages are measured on 2 MiB logs only. A wrong count ends in "not replayed", not in a wrong replay (every record must carry its own LSN and the log must reach its newest page). Admin job e1216154139f5c (`dirty-snap4.ps1`, 64 MiB log) is queued; then `Y5_N1_SNAPS=X:\disk-atlas-testing\y5-n\snaps4 cargo test --release --lib replay:: -- --ignored --nocapture` -> N2
- missing: a version 1.1 log is reported and not replayed (none measured) -> N5
- unverified: the reader lists index entries whose MFT record is free (`snaps\snap-3.img`, a torn copy); Windows hides them -> N5
- unverified: a volume Windows has mounted and busy is now read through a replay fixed at mount time; `health()` should say so -> N6
- missing: the app shows nothing of `log_status()` -> N6
- missing: NTFS ACL cells -> N2
- missing: NTFS alternate-stream create and remove cells -> N5
- missing: NTFS crash-safety cell (the `$MFTMirr` lag) and RepairInWrite for NTFS, HFS, HFS+, APFS (from A1) -> N5
- unverified: a `disk-atlas-lib` `fs::capabilities` test fails on a SquashFS row that names a test lane A has not brought to `dev`, and the page lags the SquashFS and cramfs descriptions -> A6
- unverified: a `disk-atlas-lib` `fs::capabilities` test fails because `docs/capabilities.md` lags the ext description (only the NTFS lines were changed here) -> L5

**App** (`y5-n-ntfs`, fast-forwarded to `dev` d091e647 first): `cargo check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean against the new crate. The app's tests were not run beyond `capab`.

## N2: NTFS ACLs and EFS (2026-12-16, a checkpoint: the EFS content is N2b)

**Audit of the ACL cells.** Most of the ACL half was already built in Y3 and the matrix was stale. Read: `security::Descriptor` parses owner, group, DACL and SACL; every item of a Windows-made volume with ACL folders reads back a valid descriptor (`windows_made`, run today on `acl-folders.vhd`, 2 passed) and Properties and the permissions editor show them. Write: a new item takes the parent's inheritable entries (`security_for`, `security/inherit.rs`), `set_security` for one item and below a folder, Windows `chkdsk` CLEAN with 0 event 55 on the Y3 images (`s5-inherit`, `s5-root`, `s5b-set`, `s5b-push`, `s5b-cross`). Both ACL cells are now `real images` with those proofs; the `icacls` wording check stays a hand check (Y3 hand-check row 6). HFS+ stays `partial` (the ACL is a raw xattr, honest). ext is graded with a test already. The Btrfs cell ("not applicable") is wrong (POSIX ACLs are xattrs there) -> L2.

**Copy keeps the permissions** (app, `hfs_writer.rs`): `can_copy_within` now includes NTFS. A copy inside one NTFS volume keeps the source's owner and explicit entries, drops what came from the old parent and takes the new parent's inheritable entries (`reinherit`, the same function as the permissions editor; `robocopy /SEC`-like, no SACL logic of its own). It uses the existing `set_security` inside the one `batch`, so no new writer operation and no new release bar. Crate test `a_copy_keeps_owner_and_explicit_entries_and_takes_the_new_parents_inherited_ones`; app test `copy_within_an_ntfs_volume_carries_the_permissions` (ignored, needs `DISK_ATLAS_NTFS_BASES`, copy of a Windows-made base in memory, our check at the end; run today, passed).

**EFS: marked and never written** (`atlas-ntfs` 08d199c on `main`; `atlas-fs-core` fc23965 on `main`, a line in `lane-a.md`): new `EntryFlags::ENCRYPTED`, set from the `0x4000` attribute bit. The writer treats the bit, the `$DATA` flag and the `$EFS` stream alike: no overwrite and no stream change of an encrypted file, nothing created in an encrypted folder; rename and remove stay allowed. A copy inside a volume leaves encrypted files out and counts them under "other items were not copied". Tests: `an_encrypted_file_and_folder_are_marked_in_metadata`, `nothing_is_written_into_an_encrypted_folder_and_an_encrypted_file_is_not_overwritten`. Cells: Encryption read `partial`, write `not supported` (never written). Gates on the crate: fmt, clippy `-D warnings` (with features and `--lib`), 348 tests.

**N1's carried item closed.** The 64 MiB-log images were made (job db1, `snaps4`, a 1 GiB volume with `chkdsk /L:65536` asked; the log size itself was not read back). `replay_measure` on both: 0 differences from Windows with the replay (4,619 and 1,677 without), 226,162 and 19,462 records redone. The 32 tail pages hold. The first run of that job (f51) hung 90 minutes in `chkdsk /L` and was run again; why is unknown.

**Julian** (e12161643244bd, scope, answered 2026-12-16: build it in N2b): a direct volume-to-volume copy that carries permissions (today a paste between two open volumes goes out to a host folder and back in).

**Changes during build.** EFS content, keys and the host-to-volume carry did not fit one session: split off as unit **N2b** (row in the plan, added with `ctl.ps1 -Do add-unit`). The decision on what a copy keeps (owner and explicit entries kept, inherited ones recomputed from the destination parent) is mine, from Windows' rule that inherited entries follow the current parent.

**Open.**
- missing: EFS content: the Windows-made EFS image (admin script with the registry undo), the `$EFS` parse, key providers (`.pfx`, Windows store through CNG), decrypt, nothing decrypted in a cache, the app state -> N2b
- missing: a copy from a host NTFS folder into an engine NTFS volume carries the host descriptor -> N2b
- fixed (2026-12-16, same session): `docs/capabilities.md` regenerated for the NTFS ACL and Encryption cells (`DISK_ATLAS_UPDATE_CAPABILITIES=1`); all 5 `fs::capabilities` tests pass on `dev`, so the SquashFS and ext lags listed under N1 are gone too (A6 and L brought their rows). The Encryption read cell changes again when N2b reads EFS content -> N2b (with the code)
- missing: volume-to-volume copy carrying permissions (Julian said build it (e12161643244bd), so N2b item (8) is approved) -> N2b
- unverified: Windows' own check of an image after a copy inside the volume (the Y3 queue pattern, one image, `chkdsk` and `icacls`) -> N2b
- unverified: the listing marks EFS from the folder index entry's attribute bits; the tests set the record's bit (`metadata`). A Windows-made EFS volume confirms the index copy -> N2b
- unverified: the ACL `icacls` wording against our rows -> Z (hand check)
- missing: the Btrfs `Acls` cell says not applicable -> L2
- carried from N1, unchanged: version 1.1 log (N5); index entries of a free MFT record (N5); `health()` for a volume read through a replay and `log_status()` in the app (N6); alternate-stream create and remove cells (N5); NTFS crash-safety and RepairInWrite (N5)

## N2b: EFS content (2026-12-16, a checkpoint: the crate side is done and measured, the app side is partly built)

**Done, measured.** A Windows-made EFS image (admin script `X:\disk-atlas-testing\y5-n\efs-image.ps1`: records `HKCU ...\EFS\CurrentKeys` (absent), makes the certificate with Windows' own `cipher`, 96 MiB VHD, 14 files plus an alternate stream, plaintext SHA-256 taken before encryption, three test `.pfx`, removes only its own certificates from every user and machine store, `cipher /flushcache` at the end). It took five runs: runs 3 and 4 found that EFS keeps using a key cached by the logon session after its certificate is deleted (fixed by `/flushcache`); run 5 left certificates in `LocalMachine\TrustedPeople` and `CurrentUser\CA` (removed by `efs-cleanup.ps1`, and the script now sweeps every store). `cipher /adduser` failed (exit 1), so there is no two-key image.
- `atlas-ntfs` (`main` at the N2b commits): `efs.rs` parses `$EFS` (layout measured: header, key list at 0x40, entry `[len][credentials offset][key length][key offset]`, credentials with the certificate hash and the owner name), `KeyProvider` (the crate never sees a private key; the wrapped key is stored little-endian and handed over big-endian), AES-256 files and alternate streams decrypted as read (`EfsStream`: 512-byte sectors, CBC, IV = a constant measured on Windows' volumes with the byte offset added to both 64-bit halves, holes and bytes past the initialized size read as zeros), `efs_pfx::PfxKeys` (`.pfx`, features `efs`, `pfx`). **Every file of the Windows-made volume decrypts to the hash Windows recorded**, with the AES and the 3DES `.pfx`; ranged reads agree with the whole; the listing marks encrypted items from the index bits (the N2 item is now verified); our checker is clean on the volume. Fuzz target `efs_parse` and seeds written, **not run**. Gates on the crate: fmt, clippy `-D warnings` with `pfx`, with `efs`, `--lib` with none; 351 tests plus 6 EFS tests.
- New dependencies (rule 7): `aes` 0.9, `p12-keystore` 0.4.3 (MIT/Apache-2.0, updated 2026-12-13; pulls the RustCrypto pre-releases `cms 0.3.0-rc.2`, `pkcs12 0.2.0-rc.0`, `x509-parser`, `des`, `rc2`), `rsa` 0.10.0 (the release that fixes RUSTSEC-2023-0071), `sha1` 0.11. Note the RSA PKCS #1 v1.5 decrypt rejects implicitly (garbage, not an error), so the file key blob is checked by structure.
- App/lib (`y5-n-ntfs`, builds, **not committed before this entry's commit, no UI**): `fs/efs.rs` (a process-wide `Keyring`, `.pfx` and Windows-store sources, attached to every NTFS mount; **a key is unwrapped only inside `efs::granted`**, so thumbnails, previews, the index and checksums are refused: item 5 by construction), `CopyOptions::decrypt` (set only by the Copy-to-host job in `transfers.rs`), `fs/efs_windows.rs` (the Windows store through CNG and CAPI, silent, `unsafe` with SAFETY comments), workspace features `efs`, `pfx`.

**Changes during build.** The per-call gate replaces a volume-wide provider (advisor): the app cannot reach the concrete type behind `dyn FileSystem`, so the gate is a thread-local grant in the keyring. A "no key" refusal is `Error::Unsupported` whose text starts with `encrypted with EFS: ` (`efs::is_key_error`); no fs-core change.

**Open.**
- unverified: the Windows-store provider has not been run: `efs-import.ps1 add cng|capi` (puts the test certificate in the user's store, `remove` takes it out; I ran `add` and `remove` once, the store is back to 5 certificates), then `Y5_N2B_EFS=X:\disk-atlas-testing\y5-n\efs cargo test -p disk-atlas-lib --lib the_windows_store -- --ignored` for both kinds; the test compiles -> N2c
- missing: the fuzz run of `efs_parse` (10 minutes, WSL, Y4 bar) -> N2c
- missing: the app: "Encrypted (EFS)" state, certificate picker and password prompt, dark and light shots; the Settings and Properties lines; drag-out (`virtual_files.rs`), previews and Quick Look are refused encrypted files today (listed on purpose) -> N2c
- missing: `docs/capabilities.md` regeneration (`DISK_ATLAS_UPDATE_CAPABILITIES=1`) and the capability note in the crate says the Windows store is used by the app: reword until N2c, and add "ECC keys, DESX and 3DES files are not read" -> N2c
- missing: item (7), a copy from a host NTFS folder carrying the host descriptor, and item (8), the volume-to-volume copy carrying permissions (Julian said build it), both writer changes needing the commit-time advisor call; and the Windows `chkdsk`/`icacls` job on an image after a copy inside the volume -> N2c
- unverified: no image with two keys or a recovery agent (`cipher /adduser` failed); `open_key` also tries recovery entries, untested on a real one -> N2c
- unverified: files made by XP-era DESX or 3DES are named and refused, not tested on a real one -> N5
- carried unchanged: version 1.1 log, index entries of a free record, alternate-stream cells, NTFS crash safety and RepairInWrite (N5); `health()` and `log_status()` in the app (N6); `icacls` wording (Z); the Btrfs `Acls` cell (L2)

```
NEXT: N2c
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N2b: the carry from the host and the close (2026-12-18; the rest is unit N2c)

**Done.**
- Item (7): a copy from a host NTFS folder into an engine NTFS volume (`copy_in`) carries owner, explicit entries and the protected flag (no SACL), re-inherited from the new parent (d76e973a, 7b1d273e; `host_facts::security`, `HfsWriter::carried_security`). Where the host cannot give a folder's descriptor, its children now inherit from what creating the folder gave it, not from the parent's own (84583487; no test: the read failure cannot be provoked on a temp folder).
- `unsafe` review (advisor, commit-time): `host_facts::security` is sound. The wide path is NUL-terminated and outlives the call, the buffer length passed is its own, the retry is bounded to two calls, the size is capped at `MAX_DESCRIPTOR`, any other error is `None`, and links never reach it.
- `atlas-ntfs` `main`: the capability note says no Windows store provider has run and ECC, DESX and 3DES are not read (381034c); the test builds without `pfx` compile and lint clean (4c39ae3).
- `y5-n-ntfs` rebased onto `dev`; `docs/capabilities.md` regenerated. It also holds the APFS, exFAT and Core Storage rows that lanes W and M already have in their crate mains (69b429bb).

**Changes during build.** The crate mains move under the generated page while lanes run, so the page test passes only for the mains as they stand; a clash at merge is settled by regenerating.

**Tests** (after the rebase): fmt and workspace clippy `-D warnings` clean; lib `efs` and `capab` 12 passed, 1 ignored (the Windows store); app `security_tests` 2 passed (`ntfs` filter, 3 image tests ignored); with `DISK_ATLAS_NTFS_BASES=X:\disk-atlas-testing\y3-bases` the ignored `copy_in_from_the_host_carries_the_descriptor`, the copy-within test and the other `ntfs_volume` tests, 4 passed. Crate: clippy with `efs`, with `pfx`, with no features (all targets) and `--lib`; 354 tests with `efs` and with `pfx`.

**Open.**
- missing: item (8), a direct volume-to-volume copy that carries permissions (Julian: build it, e12161643244bd) -> N2c
- missing: the app side of EFS (state, certificate picker, `.pfx` password prompt, Settings and Properties lines, dark and light shots; drag-out, previews and Quick Look still refuse encrypted files) -> N2c
- unverified: the Windows-store provider has not been run (`efs-import.ps1 add cng|capi`, the ignored `the_windows_store` test, `remove`) -> N2c
- missing: the 10-minute `efs_parse` fuzz run in WSL -> N2c
- unverified: Windows' `chkdsk` and `icacls` on an image after a copy-in and a copy inside the volume -> N2c
- unverified: no image with two keys or a recovery agent (`cipher /adduser` failed) -> N2c
- unverified: DESX and 3DES files are named and refused, not tried on a real one -> N5
- unverified: the ACL `icacls` wording against our rows -> Z
- missing: a version 1.1 NTFS log is reported and not replayed -> N5
- unverified: the reader lists index entries whose MFT record is free (a torn copy); Windows hides them -> N5
- missing: NTFS alternate-stream create and remove cells -> N5
- missing: the NTFS crash-safety cell, and RepairInWrite for NTFS, HFS, HFS+ and APFS -> N5
- missing: `health()` for a volume read through a replay, and `log_status()` shown in the app -> N6

```
NEXT: N2c
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N2c: paused at the start (2026-12-18; Julian asked for a stop, nothing of the unit is built)

**Done.** Only the reading and the approach (advisor, approach moment). The repository, `atlas-ntfs-y5n` and `atlas-fs-core-y5n` are clean; no code was changed.
- Approach for item (8), decided and not yet written: generalise `HfsWriter::copy_within` into `copy_from(src: Option<&dyn FileSystem>, ...)` with a public `copy_between(from, dir, items, progress)`; `plan_within`, `ntfs_security_bytes`, `read_xattrs` and `children` read from the source; no `clone_file` across volumes (read-through branch with the `Tee` fingerprint); owners, xattrs and streams carried only when both formats are equal; names checked with `writer.check_name` while planning and a refused item left out and counted before the first write; EFS files left out and counted (never decrypted onto another volume: a policy change if wanted); `file_clipboard::plan` `(Held::Volume, Target::Volume{writable})` becomes a copy (cut refused), `paste()` gets a branch that queues `Work::CopyIn` with a new `from: Option<Arc<dyn FileSystem>>`; check drag and drop between volume tabs (`dnd.rs`) and that the source device is held in the queue; one ignored test on two in-memory copies of the Windows-made base; commit-time advisor call (writer path).
- `X:\disk-atlas-testing\y5-n\fuzz-efs.sh` (WSL, from a native copy, 600 s, seeds from `fuzz\seeds\efs_parse`) was started in the background; when this entry was written `~/y5n-fuzz/efs_parse.log` did not exist yet, so the run is not known to have started.
- The oracle plan: write the test's `MemTarget` snapshot back into a copy of the `.vhd` at the same offset, under `X:\disk-atlas-testing\y5-n\`, then an allowlisted admin script that dot-sources `tools\y5\vhd-only.ps1` (`Assert-TestDisk`) and runs `chkdsk` and `icacls`.
- The app side of EFS is a session of its own (picker, `.pfx` strip modelled on `PasswordStrip` with the password never kept or logged, Settings and Properties lines, dark and light shots): split it as N2d if the budget is half used after item (8).

**Open.**
- missing: item (8), a direct volume-to-volume copy that carries permissions (Julian: build it, e12161643244bd) -> N2c
- missing: the app side of EFS (state, certificate picker, `.pfx` password prompt, Settings and Properties lines, dark and light shots; drag-out, previews and Quick Look still refuse encrypted files) -> N2c
- unverified: the Windows-store provider has not run on this PC (it needs a certificate import that raises a trust dialog) -> Z
- missing: the 10-minute `efs_parse` fuzz run in WSL (`fuzz-efs.sh`; the log was not found, run it again and read the log) -> N2c
- unverified: Windows' `chkdsk` and `icacls` on an image after a copy-in and a copy inside the volume -> N2c
- unverified: no image with two keys or a recovery agent (`cipher /adduser` failed) -> N2c
- unverified: DESX and 3DES files are named and refused, not tried on a real one -> N5
- unverified: the ACL `icacls` wording against our rows -> Z
- missing: a version 1.1 NTFS log is reported and not replayed -> N5
- unverified: the reader lists index entries whose MFT record is free (a torn copy); Windows hides them -> N5
- missing: NTFS alternate-stream create and remove cells -> N5
- missing: the NTFS crash-safety cell, and RepairInWrite for NTFS, HFS, HFS+ and APFS -> N5
- missing: `health()` for a volume read through a replay, and `log_status()` shown in the app -> N6

```
NEXT: N2c
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N2c: the direct copy from one disk into another, built and checked by Windows (2026-12-19)

**Done.** Item (8), Julian's e12161643244bd. Commits `968300e7` and `06f9928b` (rebased onto `dev`). No crate changed.
- `HfsWriter::copy_between` (and `copy_within`) are one walk, `copy_rows`: read straight from the source volume, image or archive, no host folder. Owner, attributes and named streams go where both formats are equal; NTFS permissions between NTFS volumes (`reinherit`); a resource fork to APFS and NTFS (`AFP_Resource`). No clone across volumes. No new writer operation was added, so the Y4 release bar is not newly triggered.
- Names the destination cannot store are left out before the first write; names that meet in a volume that ignores case become "name (2)"; EFS files are left out (never decrypted onto another disk).
- What could not go is counted (`without_extras`) and said in the job's notice.
- App: paste of a disk's rows into a writable disk, drag and drop between two disk windows or tabs, a `Work::CopyIn { from }` job that holds both devices. Inside one volume that cannot copy within itself (HFS+) the old refusal stays.
- Two faults found and fixed on the way: a file's length came from its metadata (a source that reports no size would have made an empty copy that still verified), now from the opened stream; a symbolic link to a folder was copied as a link to a file, also in the copy inside one volume.
- Tests: APFS to APFS (data, fork, attribute, link, hard link, our checker clean), ext to APFS (case clash, attribute counted), both devices held; ignored NTFS test on the Windows-made base (permissions, stream, ext names). Gates: fmt, clippy `-D warnings` with all features, focused tests (31 and 3 ignored NTFS tests run by hand).
- **Windows** (admin job `20261219-175154-afc`, `X:\disk-atlas-testing\y5-n\oracle\summary.md`): the untouched base, a copy inside a volume, a copy in from a host folder and a copy between volumes are all CLEAN (`chkdsk` exit 0, 0 event 55, the file, stream and `icacls` expectations passed). Images made before the two fixes above; neither changes what those images hold.
- **Fuzz:** `efs_parse`, WSL, 13,593,508 runs in 601 s, rc 0, no crash.
- **Julian's answer to e12191806137c3** ("Note on a finished row"): what could not go with a copied item is a sentence on the finished row, not a Problems row.

**Changes during build.** The app side of EFS did not fit: split off as **N2d** (row in the plan, added with `ctl.ps1 -Do add-unit`). Julian's question e12191806137c3 (creative, not blocking): how a finished copy shows what could not go.

**Open.**
- missing: the app side of EFS (state, certificate picker, `.pfx` password prompt, Settings and Properties lines, dark and light shots; drag-out, previews and Quick Look still refuse encrypted files) -> N2d
- unverified: paste and drag and drop between volume tabs in the running app (no screenshot; the copy itself is tested below the window) -> N2d
- unverified: no image with two keys or a recovery agent (`cipher /adduser` failed) -> N5
- missing: a copy between or inside NTFS volumes carries only the hidden attribute: read-only, system, archive and compressed are not in `metadata()`, and the loss is not counted (a copy in from the host carries them) -> N5
- missing: a copy between disks does not keep holes (a sparse file becomes fully allocated: space and speed, rule 11) -> N5
- missing: folders get a new modification date in a copy of rows -> N5
- unverified: the copy reads the source without holding its writer's gate, as copy-out does: a direct delete or rename on a writable source while the job runs is not guarded against -> N5
- unverified: the Windows-store provider has not run on this PC (it needs a certificate import that raises a trust dialog) -> Z
- unverified: DESX and 3DES files are named and refused, not tried on a real one -> N5
- unverified: the ACL `icacls` wording against our rows -> Z
- missing: a version 1.1 NTFS log is reported and not replayed -> N5
- unverified: the reader lists index entries whose MFT record is free (a torn copy); Windows hides them -> N5
- missing: NTFS alternate-stream create and remove cells -> N5
- missing: the NTFS crash-safety cell, and RepairInWrite for NTFS, HFS, HFS+ and APFS -> N5
- missing: `health()` for a volume read through a replay, and `log_status()` shown in the app -> N6

```
NEXT: N2d
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N2d: EFS in the app (2026-12-19)

**Done.** The app side of EFS (commits `e6563c1b` and the fix after it), seen in the running window, dark and light (shots in `X:\disk-atlas-testing\y5-n\shots-n2d\`).
- **Listing and details:** an encrypted file's subtitle ends ", encrypted"; the details pane and Properties get an **Encrypted** row ("EFS. No loaded certificate opens it: add one in Settings to copy it out" / "A loaded certificate opens it, so a copy out is readable") and a **Certificate** row (owner name and short thumbprint, recovery agents counted). The record is read on the background executor; adding or removing a certificate re-reads the selected file.
- **Settings > Disks and writing:** an "Encrypted files (EFS)" card: Add certificate file…, Use Windows certificates, one row per source with Remove. A `.pfx` password is typed as dots in a field that takes every key until Enter or Escape, is handed to the importer and cleared; `Import` has no derived `Debug`, a test proves the password is in no debug output. A wrong password says so and keeps the file chosen; a file that is not a certificate says so in words. Nothing is saved: certificates live until the app closes.
- Refusals in words: Quick Look, previews and a copy's failures show "Encrypted with EFS. Add the owner's certificate in Settings > Disks and writing to read it" instead of the engine's text.
- **A bug the screenshots found** (and the first session had not seen): `efs_listen` starts by ending every other edit, which also cleared the file just chosen, so "Add certificate file…" did nothing visible. Fixed by listening first (`views/settings/efs.rs`); the shared focus handle of the password field and Add is split.
- Debug builds only: `DISK_ATLAS_EFS_PFX=<path>` stands in for the system's file prompt (a screenshot run cannot drive it); the password is still typed.
- **Julian's answer to e12191806137c3** (a sentence on the finished row) was applied in N2c (`3ee6354f`); nothing more to do here.
- **Paste between volume tabs, seen on screen** (two scratch NTFS images, writing enabled on both through the sidebar menu and its confirmation, `experimental.enabled = true` in the scratch profile): copy `linux` from `a.vhd`'s `to`, paste in `b.vhd`'s root with the toolbar button: "Copied 3 items to recycle-item", the folder is there.
- Gates: fmt, clippy `-D warnings` (all features, app and lib), 4 EFS tests in the app (password never in Debug, an oversize or junk file is an error in words, the rows say whether a certificate is loaded).

**Checked after the advisor's review (same day).**
- **Drag and drop between volumes: the two-windows part of N2c's claim holds, the two-tabs part does not** (correction to N2c's Done list: `tab_strip.rs` has no drop handling, a drop on a tab header copies nothing). Two windows: `linux` dragged from a window on `b.vhd` onto the listing of a second window on `a.vhd` (writing on): "Copied 3 items to recycle-item", the folder is there. Dark only.
- **A paste of a 50 MB file from a host folder into `a.vhd`** finished before the first frame could be captured (under 3 s with verify): the toast "Copied 1 item to recycle-item" and the bottom notice are seen, the Transfers row in flight is not (not measured: no speed claim).
- **Quick Look and the previews now say the true thing** when a certificate is loaded (a bug in my first version: it told the user to add a certificate that was already added): no certificate -> "Add the owner's certificate in Settings > Disks and writing"; a certificate loaded and the read not asked for -> "Encrypted files are not previewed" (no promise a copy works: the loaded key may be the wrong one); certificates loaded and none opens the file -> "None of the loaded certificates opens it". Seen in light with and without the key (shots). `atlas-ntfs` is unchanged by this; `disk-atlas-lib` gets `efs::NOT_ASKED`. Test added for the three wordings.
- **Crate gates for `atlas-ntfs` `38a477a`** (`read_xattr("$EFS")`): `cargo fmt --check`, clippy `-D warnings` with all features and with `--lib` and no features, all clean; the commit changes no capability (a new way to read the same record), so the matrix and README are unchanged.
- Question e121920270612e (technical, not blocking): who adds a drop on a tab and on a volume row for one-window use; it is unfinished N2c spec (\"between tabs\"), not a new feature. **Answered** (advisor, 20:29): lane N owns it, as the new unit **N2e** (in the plan).

**Finishing session (same day).** The last wording change (`91476643`) passes fmt, clippy `-D warnings` and the 5 EFS tests, and Quick Look's new sentence is seen dark and light (`shots-n2d\words-*-quicklook.png`). `atlas-ntfs` and `atlas-fs-core` worktrees are clean and equal to their `main`.

**Found and not fixed.**
- In one window a drag from a volume's listing onto a sidebar volume row or the other tab's header copies nothing and says nothing (the sidebar's rows accept drops only for Hop devices, the tab strip has none): question e121920270612e.
- Ctrl+V pressed right after a click in the sidebar did nothing (focus was in the sidebar); the toolbar's Paste worked.

**As specified, not open.** Drag-out, previews and Quick Look refuse encrypted files, also with a certificate loaded: the N2d row asks for exactly that.

**Open.**
- missing: a drop target on a sidebar volume row in one window (the copy job exists) -> N2e
- missing: a drop target on a tab header in one window -> N2e
- missing: Ctrl+V does nothing right after a click in the sidebar -> N2e
- unverified: the paste between disks in light theme -> N5
- unverified: the Transfers row of a disk-to-disk copy in flight, which finished before a capture -> N5
- unverified: the wrong-certificate sentence in a copy's notice since its one-word fix, seen only in dark before the fix -> N5
- unverified: no image with two keys or a recovery agent, since `cipher /adduser` failed -> N5
- missing: a copy between or inside NTFS volumes keeps only the hidden attribute and does not count the loss of read-only, system, archive and compressed -> N5
- missing: a copy between disks does not keep holes, so a sparse file becomes fully allocated -> N5
- missing: folders get a new modification date in a copy of rows -> N5
- unverified: a direct delete or rename on a writable source while its copy job runs is not guarded against -> N5
- unverified: DESX and 3DES files are named and refused, not tried on a real one -> N5
- missing: a version 1.1 NTFS log is reported and not replayed -> N5
- unverified: the reader lists index entries whose MFT record is free, which Windows hides -> N5
- missing: NTFS alternate-stream create and remove cells -> N5
- missing: the NTFS crash-safety cell -> N5
- missing: RepairInWrite for NTFS, HFS, HFS+ and APFS -> N5
- missing: `health()` for a volume read through a replay -> N6
- missing: `log_status()` shown in the app -> N6
- unverified: the Windows-store provider has not run on this PC -> Z
- unverified: the `icacls` wording against our rows -> Z

```
NEXT: N2e
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N2e: drop between volumes in one window (2026-12-20)

**Done.** The app side, seen in the running window, dark and light (shots in `X:\disk-atlas-testing\y5-n\shots-n2e\`, two scratch NTFS images, scratch profile).
- A drag from a volume's listing drops on another volume's **sidebar row** (`d06`/`d07`, `l01`/`l02`) and on a **tab header** (`d11`/`d12`, `l05`/`l06`): the existing copy job and notice. The paste's refusals: a read-only target says "... is read-only: nothing can be added to it." (`d15`, `l07`).
- A tab showing a folder of this computer takes rows as a copy out (`d21`: "Copied 3 items to drop-host-n2e"). Files of this computer dropped on a volume row copy in (`l12`). Dark only for the first, light only for the second.
- The fill **fades in** (`motion::QUICK`, 90 ms): the screen pixel of the row polled while a held drag entered it showed in-between colours in two runs.
- **Ctrl+V right after a click in the sidebar** pastes (`d08`, `l03`). The sidebar hands the keyboard back only when the file list is on screen; after a click on a disk row, Ctrl+T still works (`l09`).
- Gates: fmt, clippy `-D warnings` (app, all features), 6 `dnd` tests. Only `crates/app` changed, no write path.

**As specified, not open.** A drop back onto the source's own volume (its row, or a tab showing it) does nothing and shows the "not allowed" cursor: in a volume a drag would be a move, which the listing does not do either.

**For the manager.** The supervisor's launch line for this unit arrived as a message inside the running session; it was not run (one lane N process, checked).

**Seen, not changed (older than this unit).** A refusal line stays at the bottom after changing tab or folder, until the next file operation. Asked as e1220151623960 (creative, not blocking): clear it on a folder change, or leave it.

**Open.**
- unverified: a drag from another program onto a volume row or tab header was not driven (a drag of this computer's files from our own listing was) -> Z
- unverified: a drop onto a phone or camera row, which takes files of this computer only, needs a device -> Z

```
NEXT: N3
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N3: APFS snapshots and clones (2026-12-20, stopped at the account limit; almost done)

**Already there before this unit** (audit): a snapshot opens from the sidebar as a read-only tree; writes to it are refused; a copy inside one volume is a clone (`copy_within`, `clone_file`); a volume with snapshots is written and its snapshots are kept.

**Bug found and fixed (data safety).** A snapshot opened before the volume was written read reused blocks: the volume's object map is copied on write under it. Repro without the fix: `Corrupt object map tree` (`an_open_snapshot_survives_later_writes`); it needs a full device, so a plain churn does not show it.
- Crate: `atlas-apfs` d9e48b5, already fast-forwarded into its `main`. A snapshot opened through a writable volume is mounted again after each commit, and commits nothing itself. 192 tests, fmt, clippy `-D warnings` clean.
- App (58f1a372): turning writing on or off re-opens the volume's open snapshots (`reopen_snapshots`, from `swap_fs_in_windows`); test in `snapshots_list_newest_first_and_open_as_sources`.

**Restore** is the existing copy: paste (or drag) from the snapshot into the live volume, or "Copy to this computer". Seen in the running app, dark and light (`X:\disk-atlas-testing\y5-n\shots-n3\`, image `n3\snap-orig.img`): the old `report.txt` pasted beside the live one as "report (2).txt"; the snapshot still reads after writing goes on and off.

**Julian's e1220151623960** ("Clear it on folder change"): done (76c55201), seen dark and light (`d08`/`d09`, `l04`/`l05`).

**Matrix.** Snapshots and Clones cells and notes (crate and `docs/capabilities.md`, regenerated; the MD RAID and UDF lines in that commit are lanes V and M's crate mains). Gates: fmt, clippy `-D warnings` (app and lib, all features), 7 `capab` tests.

**Changes during build** (mine, not asked).
- Snapshot create and delete are **not built**: the row's condition ("if A1 finds the writer can do it safely") is not met. A1 graded only that writes keep snapshots intact; the writer never creates or deletes them (design `y3-apfs-write.md` §0) and there is no Mac oracle.
- No clone from a snapshot into the live volume: restore copies the bytes (macOS offers no per-file clone across a snapshot mount either). It would be a new writer operation with the Y4 bar; the advisor's note: the +1 `KIND_UPDATE` path is unmeasured with apfsck.
- No "Restore" menu command (put back into the original folder): that would be new behaviour; a next session may ask Julian as `-Category scope`, not blocking.

**Finished (2026-12-20, second session).** `y5-n-ntfs` rebased onto `dev` (2f8a430a, W4) without conflicts; fmt, clippy `-D warnings` (workspace, all targets, all features: clean; the one cargo note is a dependency's future-incompat), 7 `capab` tests and the snapshot test pass. Hand-off to N4.

**Open.**
- unverified: "Copy to this computer" from a snapshot was not driven on screen -> N5
- unverified: a listing or index scan of an APFS volume held across two commits can meet reused blocks too (the live view, not only snapshots); seen in the code, not reproduced -> N5
- missing: the writer's next-fit allocator never wraps in its first loop (`write/spaceman.rs` `alloc`, the last pass always skips), so holes before the cursor are found only by the largest-run fallback -> N5
- missing: snapshot creation and deletion -> Z (scope, Julian)

```
NEXT: N3
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## N4: HFS and HFS+ against volumes another system made (2026-12-23)

**Done.** `tools/y5/hfs-native.sh` (one command, about 6 minutes, image files only): `mkfs.hfsplus` (plain, HFSX, journaled) and `mkfs.hfs` make volumes, the **Linux driver** fills them (1,600+ files, fragmented files with overflow extents, holes, and on HFS+ hard links, a symbolic link, attributes, Unicode and a 255-unit name), our writers change them (the crates' ignored test `writes_on_a_volume_linux_made`: remove, rename, move, overwrite, 900 new files), then `fsck` and the driver judge: `atlas_check` compares our reader with the driver's view, contents included, before and after our writes, and the driver writes into our result with `fsck` still clean. **All four volumes pass.** The WSL kernel has no `hfs`/`hfsplus` module, so Kali's own kernel package boots in QEMU without KVM (`tools/y5/hfs-kernel.sh`; packages in `X:\disk-atlas-testing\y5-n\kernel`, used as a black box). Classic HFS had no outside reader of file contents before (`release.md` row noted it closed).
- **No engine bug found, no writer or journal code changed**, so no release row, fuzz run or advisor call was due. Found and fixed: `atlas_check` skipped classic HFS ("no reader yet").
- **Journal replay:** A1 and A2 named no open case; `atlas-hfsplus` `journal.rs` re-read for bounds, nothing changed. It still has no outside oracle (Linux's driver and `fsck.hfsplus` do not replay HFS+ journals).
- **Carried from A1, closed:** the HFS+ ACL cell stays `partial` and is accurate (`com.apple.system.Security` is read as an ordinary attribute, nothing interprets it); the "read-only" prose is gone from the READMEs and `Cargo.toml` descriptions of `atlas-hfsplus`, `atlas-hfs`, `atlas-ntfs` and `atlas-apfs`.
- **Matrix:** HFS+ hard links, symbolic links and extended attributes `implemented` -> `generated images`; two limits added (hard links are not renamed or removed; a journal no Mac has initialised, as Linux's `mkfs.hfsplus -J` leaves it, is refused).
- Crates, committed and in their `main`: `atlas-hfsplus` 5e52e25, `atlas-hfs` a5556fc, `atlas-ntfs` 9474239, `atlas-apfs` ef69021 (the last two: README and description only). Gates: fmt, clippy `-D warnings` (all features and `--lib`) on the HFS crates and `disk-atlas-lib`; `atlas-hfsplus` 368 tests, `atlas-hfs` 146, 7 `capab` tests.

**What the Linux driver cannot judge:** names above U+FFFF (it stores `????` and cannot look such a name up) and non-ASCII names on classic HFS (no Mac Roman table); the crates' own tests cover both.

**After the hand-off (the manager's "fix now" on the two `missing` items, 2026-12-23).**
- **Hard links:** one name of a hard-linked file is renamed, moved or removed (chain kept or left absent as found; the last name takes the file with it), and so is a folder holding one. `atlas-fs-core` gained `FileSystemWrite::rename_name` (c74c259); `atlas-hfsplus` cfc12a6 (`write_links.rs`). The app renames by name (inline rename, undo of a rename, Recycle Bin and restore) and deletes two picked names of one file. Refused: folder hard links (Time Machine; Julian: "Keep read-only", e1223132456a31), a wrong count, a damaged chain, a locked target. A linked file's data is still not replaced.
- **Journals:** one no Mac has initialised gets its header with the first change, then the flag is cleared.
- **Checks:** the harness now chains the HFSX volume as a Mac does (`tools/y5/hfs-chain.py`) and passes on all four; `fsck.hfsplus` judges the chain. Crash cuts over the initialisation; `hfsplus_write` extended to the linked names, 601 s, 8,023 runs, no finding; 372 tests, clippy clean; release row updated. Crate `main` is at 554007a. App commit ff0d1f15.
- **Not done:** the writer and journal changes had no advisor review (no advisor tool in this session).

**Second "fix now" (e1223140511748, 2026-12-23): renaming one name of a hard-linked file on NTFS, ext and XFS.**
- ext (470794f) and XFS (6b6a1c5) renamed whichever name the listing had noted last. NTFS did not act on a wrong name (the earlier note was wrong): it refused to rename a linked file at all. All three now implement `rename_name` (NTFS 1458d16), so the app renames the name picked.
- **`chkdsk` caught a bug our checker passed:** the first NTFS version gave each renamed name an 8.3 short name, three on one file, and `chkdsk` failed the Windows-made image. A linked file's new name now takes a short name only from the name it replaces; second run clean (admin jobs e1223142902d82, e1223143110264).
- **Checks:** NTFS 354 tests with crash cuts, ext 123, XFS 66; clippy and fmt clean; fuzz `ntfs_write` 175,208 runs and `xfs_write` 6,963 runs, no finding (10 minutes each; ext's write target does not reach the by-name lookup). Release rows updated.

**Open.**
- unverified: HFS+ journal replay, journal initialisation and names above U+FFFF have no outside judge without a Mac (Linux's driver only confirms what it can read) -> Z
- unverified: resource forks were not on the Linux-made volumes, so writes of them have `fsck` as their only outside check -> N5
- missing: APFS and UDF refuse to rename a file that has several names (they have no `rename_name`); nothing acts on a wrong name there -> N5
- missing: F2FS and Btrfs refuse the same way -> L5
- missing: `atlas-ntfs` `check` does not report a second short name on a linked file, which `chkdsk` does -> N5

```
NEXT: N5
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N5: the data-safety part of the gap list (2026-12-23; the rest is unit N5b)

**Done.**
- **A delete while a copy reads the volume** (app): deleting freed blocks the running copy had not read, the next write could reuse them, and the copy would take those bytes and still pass verify-after-write. `ReadHold` (`state/hfs_writer.rs`) is held by copy-out, stage, copy between volumes and copy inside one volume for the whole job; delete, Shift+Delete, emptying a bin and undo refuse with "a copy is reading from this volume. Delete when it has finished, or cancel it". Rename and move to a bin free nothing and stay allowed. Test `nothing_is_deleted_from_a_volume_a_copy_is_reading`. The wording is mine; not seen on screen.
- **APFS refuses an unclean container** (from A2): test `a_container_that_was_not_closed_cleanly_is_refused` covers the four refusals of `write/tx.rs`.
- **NTFS check** reports a second short name on a record, as `chkdsk` does; 0 problems on the five Windows-made bases.
- **Matrix:** NTFS read compression, streams, symbolic links, hard links and APFS read clones, sparse files, compression, encryption, case folding, xattrs: `implemented` -> `generated images`, each with its test. NTFS write alternate streams `partial` -> `generated images`: create and remove were built and tested before (N1's and A1's note was stale). NTFS crash safety stays `partial`: the `$MFTMirr` lag needs `$LogFile` writing, which Julian refused (e1216151724b15).
- Crates, committed and in their `main`: `atlas-ntfs` 73f7bc0, `atlas-apfs` 42151df. Gates: fmt, clippy `-D warnings` (all features and `--lib`), 354 and 193 tests. App: fmt, workspace clippy `-D warnings`, 54 writer and transfer tests, 7 `capab` tests.
- **Cells re-run** (from A2): all 32 `apfsck` tests of `atlas-apfs` pass and `apfsck` is silent on the 8 images the A1 and A2 oracle tests write, so the APFS release-row cells hold. The base images in WSL `~/a1` were gone and were made again with `mkapfs` (deleted after). The APFS Encrypted row has no outside checker to re-run. NTFS: the cells stand on the Y4 release row and N4's `chkdsk` runs of today; the 25-cut `chkdsk` run was not repeated, the NTFS write path being unchanged by this unit.
- Two background runs were stopped by Claude Code for low memory and run again one at a time; nothing failed from it.

**Not done:** no advisor review (no advisor tool in this session; no writer's write path changed).

**Open.**
- missing: an APFS writable mount's listing or scan held across two commits can read reused blocks (in the code, not reproduced) -> N5b
- missing: a copy of rows loses NTFS read-only, system, archive and compressed without counting it, gives folders a new date and fills holes -> N5b
- missing: APFS and UDF cannot rename one name of a file with several -> N5b
- missing: RepairInWrite for NTFS, HFS, HFS+ and APFS -> N5b
- missing: the APFS allocator's first loop never wraps -> N5b
- unverified: index entries of a free MFT record are listed; a version 1.1 log is not replayed and none can be made with Windows 11; no EFS image with two keys or a recovery agent; DESX and 3DES not tried; resource forks were not on the Linux-made volumes -> N5b
- unverified: on screen: the delete refusal above, paste between disks in light theme, the Transfers row of a disk-to-disk copy, the wrong-certificate sentence, "Copy to this computer" from a snapshot -> N5b
- unverified: HFS+ journal replay, journal initialisation and names above U+FFFF have no outside judge without a Mac -> Z
- missing: F2FS and Btrfs cannot rename one name of a file with several -> L5

```
NEXT: N5b
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N5b: held APFS readers, what a copy of rows carries, one-name rename, allocator wrap (2026-12-23; the rest is N5c and N5d)

**Done.**
- **APFS writable listing and scan** (item 1): both reproduced on a full device (listing: "corrupt file-system tree"; scan: entries silently skipped). A listing is now read whole under the writer lock, a scan in steps of 1,024 that it resumes, every single read holds the lock while it walks, and a snapshot is opened from a pinned reader. Tests `a_live_listing_survives_later_writes`, `a_live_scan_survives_writes_from_its_visitor`.
- **Copy of rows** (item 2): NTFS keeps read-only, hidden, system, archive and compressed; FAT and exFAT keep what they have; elsewhere hidden, and the file is counted when read-only, system or compressed stay behind. Folders keep created and modified dates. Holes stay holes into NTFS and APFS and are verified against the source. New defaulted `FileSystem::file_attributes` and `holes` (`atlas-fs-core`), implemented by NTFS and APFS (holes), forwarded by `SidecarFs`. Also found and fixed: APFS `create_file_with` dropped the owner and mode it was given.
- **One name of several on APFS** (item 3): `rename_name`; `apfsck` silent after each state (later name moved, case only, primary renamed and moved, linked again). **UDF keeps refusing** (Julian, e1223171028419).
- **Allocator** (item 5): the next fit wraps round (`next_fit_wraps_to_the_holes_before_the_cursor`).
- **Version 1.1 `$LogFile`** (from item 6): the matrix says none can be made with Windows 11, so none was measured.
- Crates, committed and in their `main`: `atlas-fs-core` c366529, `atlas-apfs` 361425a, `atlas-ntfs` 7fa263c and 0e80ef8.
- **Checks:** `atlas-apfs` all tests with the ignored ones, serially: 234 passed; 9 need inputs that were not set, of which the 3 `mkapfs` ones were then run with them and pass, `apfsck` silent on the 8 images (not run: published sample twice, saved encrypted fixture, fusion seeds, Mac queue, timing). `atlas-ntfs` 355 passed. Clippy `-D warnings` (all features; APFS also `--lib`). App: fmt, workspace clippy, the 5 copy tests with the NTFS base, 60 writer and transfer tests, 12 `sidecar_fs` and `capab` tests. Writer fuzz `apfs_write` with link and one-name rename: 604 s, 1,735 runs, no finding (before the owner and locking changes).
- **Speed:** a writable APFS folder of 30,000 entries, release build: first batch 33 to 44 ms warm, 188 ms on a first read (the read-only mount: 1.1 ms and 43 ms); the whole listing takes as long on both.
- **Advisor:** one commit-time review; followed (wrappers forwarded, single reads pinned, `apfsck` per rename state, listing timed).

**After the hand-off (the manager's "Fix now", e1223183937900): one name of a file with several on F2FS and Btrfs.**
- `rename_name` in both (`atlas-f2fs`, `atlas-btrfs`); the other names stay, and a name taken by another link of the same file is refused. On F2FS the case-only rename in a casefold folder now matches the directory entry, not only the file.
- The app calls `rename_name` for any item that takes links and falls back to `rename` only on "unsupported", so the old name is found as ext finds it: its exact bytes, else the one name that lists so (a test per crate with bytes that are not UTF-8).
- Crates, committed and in their `main`: `atlas-btrfs` c84682c, `atlas-f2fs` (rebased on lane L's 4bd12f5).
- **Checks:** Btrfs 91 tests with the ignored set aside, then the new ones; F2FS all tests but the ignored (crash cuts in one run, the other 59 in another); clippy `-D warnings` (all features; Btrfs also `--lib`). `btrfs check` passes on 65 images of the link cases, their cuts included; `fsck.f2fs` passes on 29 images of the one-name rename, its cuts included. Writer fuzz with `rename_name` among the operations, 10 minutes each, on the final code: `btrfs_write` 19,851 runs, `f2fs_write` 2,618 runs, no finding. The crash cuts and the checker images are from before the by-shown-name lookup was added (it only reads; its tests and the fuzz run cover it). `apfs_write` run again on the final N5b code: 2,288 runs, no finding.
- **Advisor:** second review, before these commits; followed (the name that is not UTF-8 was a regression it saw coming, the rest of the F2FS suite, APFS fuzz again).

**Open.**
- missing: RepairInWrite for NTFS, HFS, HFS+ and APFS -> N5c
- unverified: an open stream of a writable APFS file removed or overwritten while it is read can read reused blocks (in the code, not reproduced; the app's `ReadHold` refuses deletes during copies only) -> N5d
- unverified: a writable APFS listing of 100,000 entries was not timed, and its first batch now waits for the whole folder -> N5d
- missing: index entries of a free MFT record are listed; no EFS image with two keys or a recovery agent; DESX and 3DES not tried; resource forks were not on the Linux-made volumes -> N5d
- unverified: the images the app's new copy wrote (NTFS attributes and holes, APFS holes) were read back by our reader only, not by `chkdsk` or `apfsck` -> N5d
- unverified: N5d's on-screen runs need a build from `dev` a747fb3e or later (older test instances walk the whole profile) -> N5d
- unverified: on screen: the delete refusal, paste between disks in light theme, the Transfers row of a disk-to-disk copy, the wrong-certificate sentence, "Copy to this computer" from a snapshot -> N5d
- unverified: HFS+ journal replay, journal initialisation and names above U+FFFF have no outside judge without a Mac -> Z
- missing: F2FS and Btrfs `remove_name` cannot find a name that is not UTF-8 -> L9

```
NEXT: N5c
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N5c: repair inside a write for HFS and HFS+ (2026-12-23; NTFS is N5e)

**Done.**
- **What is repaired** (measured with `fsck.hfsplus` and `fsck.hfs`, hfsprogs 540.1: `-p` skips a clean volume, `-fp` mends these without asking): blocks nothing holds are freed, blocks of files marked free are marked used, the free count is corrected. With the app's repair journal the writable mount checks the whole volume; the first write makes the change after the journal has kept the old sectors, and writes one log line.
- **What is refused:** a B-tree or special file that cannot be read, or a block with two owners: not written. Blocks marked free that cannot all be repaired (other damage, more than 4,096 stretches, the journal cannot keep the old bytes): not written. Any other damage, or a check that could not finish: nothing repaired, written as before. Lost blocks that cannot be freed stay and the write goes on.
- **APFS: not supported.** `apfsck` only reports, and the rule allows only what the native checker fixes unasked; matrix cell and README say so. The manager kept it so (e12232142079db, 2026-12-23).
- **NTFS:** split to N5e (added to the plan and the units table).
- App: `open_hfs` and `open_hfs_plus` hand the journal to the writers (`crates/lib/src/fs/writable.rs`).
- Carried to this unit: F2FS and Btrfs one-name rename was done in N5b (after its hand-off).
- Crates, committed and in their `main`: `atlas-hfsplus` 4b918a0, `atlas-hfs` 1fa5c66, `atlas-apfs` 5edb1ea.
- **Checks:** `atlas-hfsplus` 380 tests, `atlas-hfs` 151, clippy `-D warnings` (all features and `--lib`). Oracle, on volumes `mkfs` made and the Linux driver filled: `fsck.hfsplus -fn` clean on the 9 repaired or left alone (plain, HFSX, journaled; healthy, lost, under-marked), `fsck.hfs -fn` on the 3 classic ones; the healthy ones got no repair. Crash cuts, every write of the repair and the first change: HFS+ plain, `fsck.hfsplus -fp` mends every cut; journaled, our replaying reader keeps every file; HFS, the repair's cuts are mended by `fsck.hfs -fp`, 2 cuts inside the folder create are not, the same 2 as with no repair (the accepted limit, e1214144610ea3). Writer fuzz with the repair path, final code: `hfsplus_write` 24,594 runs in 601 s, `hfs_write` 51,475 in 601 s, no finding. App: fmt, workspace clippy, 62 writable, HFS, repair and `capab` tests; `docs/capabilities.md` regenerated.
- **Speed:** the mount's added check, 50,000 folders, release build, image in memory: 71 ms (a writable mount without a journal: 0.14 ms).
- **Advisor:** one commit-time review; followed (a list of marked-free blocks cut short refuses the volume, a failed repair of lost blocks lets the write go on, a broken volume is refused, journaled crash cuts, the fuzz run seeds a file before upsetting the map).

**Open.**
- missing: RepairInWrite for NTFS -> N5e
- unverified: the check the writable mount now runs was not timed on a large real volume (millions of files, or hundreds of millions of blocks); it reads the whole catalog, so opening such a disk for writing is slower -> N5d
- unverified: no repaired volume was judged by a Mac's First Aid, and `fsck.hfsplus` does not replay a journal (journaled cuts are judged by our reader) -> Z
- missing: N5b's open items (APFS held stream and 100,000-entry listing, the small items, the on-screen runs) are N5d's row as written -> N5d

```
NEXT: N5d
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N5d: held APFS streams, the big writable listing (2026-12-23/24; the rest is N5f)

**Done.**
- **Held APFS stream** (reproduced first: the read succeeded and returned another file's bytes): `VolumeWrite::open` registers the file's blocks, the allocator marks the stream when it takes one of them, and the next read fails with "the file was changed or removed while it was being read: open it again". The content stays readable until the blocks are really used again. Read views are guarded too, snapshots need none. A stream whose writer was turned off fails the same way.
- **Big writable listing:** the whole folder was read before the first batch (456 to 524 ms for 100,000 entries, over budget at the edge). A listing now takes 4,096 entries a step and resumes by key after a commit.
- **App:** drag-out holds its volume, so a delete is refused while its stream lives. "Turn writing off" is refused while a copy job reads from any volume of the APFS container (turning all writing off is not: the copy then fails with the reason).
- **NTFS listing:** an entry whose record `$MFT:$BITMAP` calls free is no longer listed, as on Windows. The bitmap is read once per mount and dropped after a write. The NTFS README's capability table was stale on `main`; regenerated.
- **HFS+ mount check, made faster** (carried from N5c; the manager's "fix now", e1224012256312). A writable mount with a repair journal now looks only at the trees, every fork's blocks and the bitmap, and runs the whole check only when one of those is wrong; the blocks are compared 64 at a time and file names are built only for messages. On a sound volume the repair decision is the same, tested against the whole check on damaged volumes. One change: a volume with other damage and a sound map no longer logs "repair skipped".
- **Measured** (release, WSL ext4, 1 TiB sparse image, 1,000,000 files; a plain writable mount is 0.23 s). Sound volume: 6.4 to 8.6 s before, 0.9 to 1.3 s now, 1.4 to 1.8 s with the image dropped from the page cache. **A volume with a fault in its map is as slow as before:** 5.8 to 6.5 s warm, 6.5 to 11 s cold. That is until a write repairs it; one with other damage is not repaired and takes it at every mount. Sizing the check's maps at the start made no difference. Not timed on a real disk.
- **Classic HFS needs nothing:** 50,000 files on a 2 GB volume, 0.2 s.
- **The app says it is working:** a volume's row reads "Enabling writing…" from the confirmation until the writer is open (every format; off the UI thread, as before).
- Crates, committed and in their `main`: `atlas-apfs` a53f26f, `atlas-hfsplus` 5a88c94, `atlas-ntfs` cc4b33a.

**Speed** (release, `time_a_big_listing`, 1 GiB `mkapfs` image, 100,000 files in one folder): read-only first batch 11 to 13 ms, all 294 to 357 ms; writable first 12 to 14 ms, all 300 to 374 ms; listed again first 3 ms, all 264 to 275 ms. Budget: fully listed under 500 ms.

**Checks.** `atlas-apfs` 203 tests, `atlas-ntfs` 356 plus the capability test; fmt, clippy `-D warnings` (all features and `--lib`). Writer fuzz `apfs_write`, final code, with held streams read back against their first content: 1,729 runs in 602 s; `ntfs_mount`: 396,399 runs in 601 s; `ntfs_write`: 97,882 runs (stopped for low memory) and 59,365 more in 301 s from the same corpus; no finding. **The crate's seed variable is `ATLAS_FUZZ_SEEDS`** and there are two seed tests (filter `fuzz_seeds`): without them the NTFS targets never mount a volume (coverage under 100) and the run proves nothing. No on-disk bytes are written differently, so no `apfsck` or crash-cut run. App: fmt, workspace clippy, `hfs_writer` 23, `transfers` 33, `state::sources::writing` 30, `virtual_files` 6 tests. No test covers the two new holds (drag-out, turning writing off).

**Checks after the "fix now".** `atlas-hfsplus` 381 tests, clippy `-D warnings` (all features and `--lib`); `hfsplus_write` 18,886 runs in 601 s on the final `check.rs` (coverage 7,111, corpus 1,233), no finding. App: fmt, clippy `-D warnings` (app and library), the library's 30 `writable` tests and the app's 35 writing tests against the new crate `main`.

**Advisor:** two commit-time reviews; followed (read views guarded; the turn-off refusal covers the whole container; faulty and classic volumes timed, the busy note, the figure corrected, the test aimed at metadata with a shared-blocks case).

**Open.**
- missing: on screen, dark and light: the delete refusal while a copy reads, the turn-off refusal, paste between disks in light theme, the Transfers row, the wrong-certificate sentence, "Copy to this computer" from a snapshot -> N5f
- unverified: the images the app's copy wrote (NTFS attributes and holes, APFS holes) were not judged by `chkdsk` or `apfsck` -> N5f
- missing: no EFS image with two keys or a recovery agent; DESX and 3DES not tried; resource forks were not on the Linux-made volumes -> N5f
- unverified: a stream opened from the plain read-only mount before writing was turned on is unknown to the writer, so it can read reused blocks -> Z
- unverified: only APFS guards streams in its engine; a preview of a file on another writable volume that is removed or overwritten meanwhile is not guarded -> Z
- unverified: "Enabling writing…" on a volume's row has not been seen on screen, dark and light -> N5f

```
NEXT: N5e
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N5e: NTFS repair inside a write (2026-12-24)

**Measured first** (copies of Windows-made 128 MiB volumes with faults put in; admin runner, `vhd-only.ps1`; script `X:\disk-atlas-testing\y5-n\chkdsk-n5e.ps1`). Lost clusters, clusters of a file marked free, an in-use record's `$MFT:$BITMAP` bit cleared, bits set for free records, all four, a `$MFTMirr` record altered, an `$MFT` record altered: `chkdsk` 3, `chkdsk /f` 1, `chkdsk` 0 each time; untouched controls 0, 0, 0. `/f` asks only to force a dismount. For the mirror it keeps the `$MFT` copy and rewrites the mirror, whichever of the two was altered.

**Done.**
- `atlas-ntfs` `write/repair.rs`: with `WriteOptions::repair`, the mount reads every record of `$MFT` and compares what it holds with `$Bitmap` and `$MFT:$BITMAP`. The first write frees what nothing holds and marks what is in use, after the journal has the old bytes. `check::other_problems` decides whether anything else is wrong: then nothing is repaired, and a volume with space in use marked free is refused. A journal that fails skips the repair (and refuses the dangerous case). Clusters BitLocker owns are never freed.
- **Not repaired, by decision:** `$MFTMirr` (the mount already refuses a mirror that disagrees, and nothing says which copy is right) and system files' clusters marked free (refused as before).
- App: the journal is given to both NTFS write mounts (`fs/writable.rs`, plain and BitLocker).
- Crate commits b61ba7b, 4980967, e33a92f, in `atlas-ntfs` `main`. Matrix cell (generated images), README and CHANGELOG with them.

**Proof.**
- Our check and `chkdsk` on the repaired copies (two bases, five fault cases): clean, 0, 0, 0.
- Crash cuts, `chkdsk` on each: the first write with its repair is 19 writes, the same new file without one is 16. Cuts 0 to 3 leave the faults the volume had, which `/f` mends. Cuts 4 to 18 match the plain cuts 0 to 15 one for one, in exit codes and findings, on both bases: leaked clusters, unused security descriptors, an orphaned `new.bin`; `/f` mends all. A cut create is not clean on NTFS without `$LogFile` records, repair or not.
- Fuzz `ntfs_write`, now with a repair journal (and a failing one) and two seeds with wrong maps: 147,521 runs in 601 s, coverage 6,834, no finding. It ran before the BitLocker change, which only acts with reserved ranges; the target sets none.
- `atlas-ntfs` 364 tests and the capability test; fmt; clippy `-D warnings` (all features and `--lib`).

**Speed** (release, `time_the_repair_scan`, 1 GiB image, 200,000 files, warm cache): a write mount is 13 to 16 ms without the repair's scan and 120 to 123 ms with it, at every mount with a journal. Reading the records and parsing them is one thread.

**Advisor:** one commit-time review; followed (BitLocker's ranges, the cuts compared with plain cuts instead of assumed).

**Open.**
- unverified: the scan's time on a real disk, cold, with a large `$MFT`; parsing on several threads is the first thing to try if it is slow -> N5f
- unverified: no repair under BitLocker has been judged by `chkdsk` (only the test that its ranges are kept) -> N5f

```
NEXT: N5f
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## N5f: the checks N5d and N5e carried (2026-12-24)

Scripts, logs and screenshots: `X:\disk-atlas-testing\y5-n\n5f\`.

**On screen, dark and light** (debug `test-driver` build, scratch profile, three NTFS and APFS test images; all read off screenshots by pid):
- "Enabling writing…" on a volume's row. It was cut to "Enabling w…" beside the format tag; the tag is now hidden while writing is being enabled (`sidebar.rs`).
- Paste between two disks, and its Transfers window row ("Copying 1 item to DstDisk", "SrcDisk → DstDisk", bytes and speed).
- Delete refused while a copy reads; "Turn writing off" refused while a copy reads.
- The wrong-certificate sentence in a copy's Details (EFS).
- "Copy to this computer" from an APFS snapshot.

**Images the app's copy wrote.** `chkdsk` on the four NTFS ones (between volumes, copy in, rows, within): 0, 0, 0 each. `apfsck` silent on the two APFS ones from the tests (NTFS attributes and holes, APFS holes) and on the volume the app's window copied 5 GB to. The two tests now write their APFS volume on a `mkapfs` base when `DISK_ATLAS_APFS_BASE` and `DISK_ATLAS_APFS_OUT` are set.

**EFS.** Windows made an image with a second user added by `cipher /adduser`; that user's `.pfx` alone opens the file (`atlas-ntfs` 179c17c, in `main`). The certificates were removed from this PC afterwards.

**Repair under BitLocker.** A copy of `images\bitlocker\bl-xts.vhd` with 171 clusters of a file marked free and 40 free ones marked used; one write with the repair journal mended both. `chkdsk` on the unlocked volume: the faulted control 3, 1, 0; the repaired copy 0, 0, 0. (The harness was a temporary test, kept as `bitlocker_tests.with-temp.rs`; `chkdsk-bl.ps1`.)

**Resource forks on Linux-made volumes: not possible here.** The kernel driver refuses `file/rsrc` ("Not a directory"), and Kali's package list has no `hfsutils`.

**Gates.** fmt; clippy `-D warnings` on `disk-atlas` and `disk-atlas-lib` (all targets, all features); the 5 app copy tests; `atlas-ntfs` 6 EFS measurement tests on the new image and 3 on the old, its fmt and clippy.

**Writer bug found and fixed (data at risk).** Timing the repair scan on a large volume showed that `atlas-ntfs` never wrote `$MFT`'s attribute list when a growth moved it out of record 0, and never freed the old one. Creating 500,000 files in one batch failed with "entry length is outside the list" and left the volume unmountable, for us and for ntfs-3g. In the writer since `$MFT` growth was added (91d3f59, 2026-11-30), so 26.1.0-beta very likely has it. Fixed in `atlas-ntfs` e2d1d65 (in `main`). Judged: a regression test on fragmented free space; every write of 64 creates that include a growth cut, each cut mounting; `chkdsk` 0, 0, 0 on 340,000 files (340,480 records) with a non-resident list. Crate: 365 tests, fmt, clippy both ways.

**Repair scan, cold** (release, image file on the NVMe SSD, one sample): 340,000 files, the first write mount of a copy made with unbuffered I/O took 259 ms with the scan and 49 ms without; warm, 131 to 211 ms and 16 to 24 ms. The timing needed a temporary change to the test, which reads the whole image first and so warms the cache.

**Plain HFS resource forks.** Debian's `hfsutils` 3.2.6, unpacked without installing, wrote six files with known forks (up to 4 MB) onto an HFS volume; our engine read all 12 forks back byte for byte. (`hfsutils\make.py`; `fsck.hfs` rejects `hformat`'s volume, so it was no judge.)

**Open.**
- missing: known gap, not to be tested (Julian, 2026-12-24): no EFS image with a recovery agent, and DESX and 3DES not tried; both need machine-wide changes -> Z
- missing: 26.1.0-beta very likely has the unwritten `$MFT` list bug; release the fixes right after Y5 finishes (Julian, 2026-12-24, e1224072254eed) -> Z
- missing: a cut during an index split of a folder with thousands of entries leaves that index damaged ("sub-node outside the allocation", or a block no entry reaches); seen with and without an `$MFT` growth, data at risk on a crash, not looked into -> N6
- missing: past its zone `$MFT` grows 16 clusters at a time, so about 2,300 runs fill all 8 extension records and the writer stops with "MFT full" on a 2 GiB volume 77% free (between 340,000 and 500,000 files) -> N6
- unverified: the repair scan's time on a raw disk, cold; only an image file was timed -> Z
- unverified: HFS+ resource forks have no judge outside our own code; no Linux tool writes them, so it needs a Mac -> Z
- missing: the sidebar row's tooltip stays over the first item of its context menu -> U
- missing: a long refusal in the footer is cut off (the Recycle Bin one) -> Z
- missing: the Transfers row shows a phone-like glyph for a disk-to-disk copy -> Q

```
NEXT: N6
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N6 (2026-12-24): the P5 methods for HFS, HFS+, APFS and NTFS

**Done.** All four crates answer `capabilities()` and `health()` on read and write mounts; `volume_uuid()` for NTFS (64-bit serial), APFS (the volume's UUID) and HFS+ (the UUID macOS derives, matched to WSL `blkid` on one `mkfs.hfsplus` image); `link_count()` for NTFS, HFS+ and APFS. Each format's write mount and `health()` share one gate, and a test per verdict compares them. In the crates' `main`: `atlas-ntfs` fbe3a5f, `atlas-hfs` 6d50d1a, `atlas-hfsplus` a54a320, `atlas-apfs` 27b4c1b, `atlas-fs-core` 5707812.

**What `health()` does not run**: the deep checks (space bitmap, B-trees, NTFS `$MFT:$BITMAP` against the records, unusual system files). A volume can read "Writing: Yes" and still be refused by the write mount for one of these; the refusal says why.

**Differs from the plan row.** An HFS+ journal that needs replaying is `Refused(UnreplayedJournal)`, not `AllowedAfterReplay`: the HFS+ writer refuses such a journal and does not replay it. The two `atlas-fs-core` doc comments that said otherwise are corrected (a change to the core, for lane A's list).

**A volume read through a replay** (Windows has it mounted and busy): `health()` says `UnreplayedJournal` and "not writable", and the Properties Journal row says what was replayed. `atlas-fs-core` gained `JournalState::ReplayedChanges { redone, undone }`, and NTFS now fills `VolumeInfo::journal`. Seen on a Windows-made dirty image and an APFS image, dark and light (`X:\disk-atlas-testing\y5-n\n6\shots`). The Identity row is hidden where it is the UUID.

**New dependency** (to report to Julian): `md-5 = "0.10"` in `atlas-hfsplus` for the derived UUID (RustCrypto, MIT OR Apache-2.0, already in the app's `Cargo.lock`).

**Cost at mount** (release, image on the NVMe SSD, three samples): NTFS health adds 0.14 to 0.19 ms (mount 3.5 to 4.2 ms cold, 0.2 to 0.3 ms warm); APFS 17 to 87 us on an empty 4 GiB container. The HFS and HFS+ writers' reader refresh skips it.

**Gates.** Crates: tests ntfs 366, apfs 204, hfs 151, hfsplus 382; fmt; clippy `-D warnings` with all features and with `--lib`; the NTFS dirty-image test passes on `snaps`, `snaps3` and `snaps4` and fails on `snaps2`, whose copies are torn and which Windows itself found corrupt (above): the log is not replayed and writing is refused, the safe outcome. A dirty, unreplayed or hibernated volume is `Error::ReadOnly` in all four gates (the only `unsupported` left in the HFS and HFS+ writers is running out of catalog node ids). App: `cargo test --workspace` passes, clippy `-D warnings`, fmt. `a_marquee_step_over_a_huge_list_is_cheap` (timing) failed once under load and passed alone and on the next full run.

**Fuzzing the read mounts**, which now run the write gates on whatever they are given (10 minutes each, WSL, no crash or timeout): `ntfs_mount` 248,919 runs (cov 2621), `hfsplus_mount` 202,363 (cov 4377), and two temporary targets of `mount` plus unlock for the crates that have none, APFS 480,708 (cov 2465) and HFS 4,728,449 (cov 907). Script: `X:\disk-atlas-testing\y5-n\n6\fuzz-mounts.sh`.

**For the Y6 plan** (manager, e1224083021f86): the release unit RL1 is added after N6b, not after N6, since the index-split fix is N6b's.

**Open.**
- missing: a cut during an index split of a folder with thousands of entries leaves that index damaged, data at risk on a crash -> N6b
- missing: past its zone `$MFT` grows 16 clusters at a time and the writer stops with "MFT full" between 340,000 and 500,000 files -> N6b
- missing: known gap, not to be tested (Julian, 2026-12-24): no EFS image with a recovery agent, and DESX and 3DES not tried; both need machine-wide changes -> Z
- missing: 26.1.0-beta very likely has the unwritten `$MFT` list bug; release the fixes right after Y5 finishes, with N6b's (Julian, 2026-12-24, e1224072254eed) -> Z
- unverified: the repair scan's time on a raw disk, cold; only an image file was timed -> Z
- unverified: HFS+ resource forks have no judge outside our own code; it needs a Mac -> Z
- missing: the sidebar row's tooltip stays over the first item of its context menu -> U
- missing: a long refusal in the footer is cut off (the Recycle Bin one) -> Z
- missing: the Transfers row shows a phone-like glyph for a disk-to-disk copy -> Q

```
NEXT: N6b
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## N6b (2026-12-24): the two NTFS writer bugs

**Reproduced** (`atlas-ntfs` `write/split_tests.rs`, 4 tests, all failed on the unchanged writer): a cut during a split loses 5 to 12 names or leaves "sub-node outside the allocation"; a cut during an ordinary delete in a deep folder also loses a name (predecessor replacement writes the leaf first).

**Design (with the advisor).** Bug 1: a batch that moves entries between index nodes writes the new tree aside (every dirty block already on disk gets a new VCN, non-resident `$BITMAP` gets new clusters) and the folder record switches to it; blocks then flush then records; leaf-only edits stay in place; a remove on a full volume falls back to in place. Bug 2: `$MFT` grows in proportion to its size (halving down to 64 records when no run is that long), records zeroed in large writes.

**Where N6b stands (10:35, session ended by the account limit; the unit goes on in a fresh session).**

Done, committed on branch `y5-n` of `Libraries\Rust\atlas-ntfs-y5n` (up to 94d0f54; NOT yet in the crate's `main`):
- Bug 1 (index splits): written aside, flushed, switched by the folder record; also fixed "index root room" and torn blocks. 44 cut VHDs: `chkdsk` ends 0 on all, no name lost (`n6b\chkdsk-final\`; images deleted).
- Bug 2 (`$MFT` growth): the zone follows `$MFT`'s end and was too long at mount; growth in proportion, halved when no run is that long; new records zeroed in large writes. With files that have data: 4 runs, against 36 on the old code.
- Suite 377 passed, the ignored fragmented-`$MFT` cut test passed, clippy and fmt clean. CHANGELOG done.
- Commit-time advisor call made. Write order checked, no code change needed: `write_growth` flushes zeros, bitmap, list and extension records before record 0; a commit ends flushed. The `Traced` test asserts both.

In flight (look before redoing):
- admin e1224102340d6d: makes `X:\disk-atlas-testing\y5-n\n6b\big\base-2g.vhd` (`make-base-2g.ps1`).
- admin e12241026309ec: `chkdsk` of the 16 growth cuts; `n6b\growth\work-cuts\summary.txt`. Every line must end 0 with 4173 files or more.
- `ntfs_write` fuzz, `fuzz-n6b.sh` (run it from PowerShell with `wsl -e bash /mnt/x/...`; Git Bash rewrites the path). Log `~/y5n-fuzz/ntfs_write.log` in WSL, copied to `n6b\ntfs_write.log`. Accept only with `rc=0`, about 600 s in `Done`, seeds and `cov:`; it may die with the session, then rerun.

Next, in order:
1. Before the 500,000-file run (`split_tests.rs`, `half_a_million_files_fit_a_2_gib_windows_volume`): read only the first 16 MiB of the base (not 2 GiB into RAM); check the untouched base first and compare; `Y5_N_NTFS_BIG` in its own folder `n6b\filled\`; assert the `$MFT` run count (< 100); read every file's contents back after a remount.
2. Run it once on the old growth code (temporary worktree of a04ce20 beside `atlas-fs-core`, the test copied in). If the old code passes it too, use N5f's workload: 500,000 files in one batch.
3. `chkdsk-n6b.ps1 -In ...\n6b\filled -Recurse -Seconds 3600` (500,050 entries).
4. README "Crash safety" row: add the index and growth cuts with results; the app's `docs/capabilities.md` row if it says the same.
5. Rebase `y5-n` on the crate's `main`, gates again, fast-forward, the app's focused NTFS tests.
6. Delete the images (`n6b\growth`, `n6b\big`, `n6b\filled`, WSL `~/y5n-fuzz`); keep scripts and logs.
7. Open block below, hand-off block, status.

**Open at the first session's end (superseded by the block at the end of N6b).**
- missing: the 500,000-file acceptance with `chkdsk` and read-back, the growth cuts' `chkdsk` result, the fuzz result, README row, fast-forward into crate `main` -> N6b
- unverified: cuts model writes that land in order; reordering between flushes is covered by the flush tests only -> Z
- missing: on a volume with no room for a second copy of the blocks, a removal updates the index in place and is not crash-safe -> Z
- missing: a listing held open across commits that grow a folder's index ends in `OutOfBounds` (the unchanged writer does too) -> Z
- missing: known gap, not to be tested (Julian, 2026-12-24): no EFS image with a recovery agent, DESX and 3DES not tried -> Z
- missing: 26.1.0-beta very likely has the unwritten `$MFT` list bug; release it and N6b's fixes right after Y5 (Julian, 2026-12-24, e1224072254eed) -> Z
- missing: the sidebar row's tooltip stays over the first item of its context menu -> U
- missing: a long refusal in the footer is cut off (the Recycle Bin one) -> Z
- missing: the Transfers row shows a phone-like glyph for a disk-to-disk copy -> Q

### N6b, second session (2026-12-24 10:37-)

- The two admin jobs of the first session had been filed with `-Command` (waits for Julian's Run); re-filed as `-Script`: e122410410436d (2 GiB base), e12241041107bf (growth-cut chkdsk). Not yet run at 11:08 (e122411072875a asks the manager to queue them).
- Fuzz, rerun (the first died with its session): `ntfs_write` 113,059 runs in 601 s, `rc=0`, cov 7146, no crash.
- 500,000-file test hardened (16 MiB of the base read, untouched base checked, own folder, `$MFT` runs < 100, every file read back). Preview on a `mkntfs` 2 GiB image: old growth code (a04ce20) stops at 407,000 files, "MFT full"; new code 500,000 in 3 runs, created in 15.8 s (old: 196 s for 400,000), all read back, `check` clean. The Windows-made base and `chkdsk` still to do.

**Done (2026-12-24, second session).** Both writer bugs are fixed and in `atlas-ntfs` `main` (76dbb2d, not pushed); no writer code changed after the first session, only tests and the capability note.

- **500,000 files on a Windows-made 2 GiB volume:** `$MFT` 513,024 records in 1 run, created in 11.6 s, every file read back after a remount by 19.6 s, our check finds nothing before or after. `chkdsk`, `chkdsk /f`, `chkdsk`: exit 0, 0, 0, "no problems", 500,050 entries before and after, not dirty.
- **The old growth code** (a04ce20), same test on a `mkntfs` 2 GiB image: "no space (MFT full)" after 407,000 files.
- **Crash cuts, judged by `chkdsk` on Windows bases:** 44 through index splits and merges and 16 through an `$MFT` growth, all end at exit 0; `/f`, where needed, reconnects new files the cut left out of their folder or frees leaked space. No name that was there before is lost.
- **Gates:** `atlas-ntfs` 379 passed and the ignored fragmented-`$MFT` cut test, fmt, clippy `-D warnings` (all features and `--lib`); fuzz `ntfs_write` 601 s, `rc=0`. App: `disk-atlas-lib` 870 passed, `disk-atlas` 1634 passed, clippy `-D warnings`, fmt.
- `docs/capabilities.md` regenerated; it also picked up one F2FS limits line from `atlas-f2fs` `main`.
- **Test data deleted:** the N6b images (11 GB), `~/y5n-fuzz` in WSL, the crate worktree's and this worktree's `target`. Scripts, logs and `chkdsk` summaries are in `X:\disk-atlas-testing\y5-n\n6b` and beside it.
- An elevated script goes to `ask.ps1 -Kind admin -Script`, not `-Command`: a free command waits for Julian's Run.

**Open.**
- unverified: the crash cuts model writes that land in order; reordering between flushes is covered by the flush tests only -> Z
- missing: on a volume with no room for a second copy of the blocks, a removal updates the index in place and is not crash-safe -> Z
- missing: a listing held open across commits that grow a folder's index ends in `OutOfBounds` (the unchanged writer does too) -> Z
- missing: known gap, not to be tested (Julian, 2026-12-24): no EFS image with a recovery agent, and DESX and 3DES not tried; both need machine-wide changes -> Z
- missing: 26.1.0-beta very likely has the unwritten `$MFT` list bug; release it with N6b's two fixes (`atlas-ntfs` 76dbb2d) right after Y5 (Julian, 2026-12-24, e1224072254eed) -> RL1
- missing: the sidebar row's tooltip stays over the first item of its context menu (lane U is done) -> Z
- missing: a long refusal in the footer is cut off (the Recycle Bin one) -> Z
- missing: the Transfers row shows a phone-like glyph for a disk-to-disk copy (lane Q is done) -> Z

```
NEXT: RL1
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## RL1 (2026-12-24): release of the data-loss fixes and the permission fix

**Pins** (manager, e1224123534e4e: pin now; L13 is unfinished). App: `dev` `d0ef29d2`. Permission fix on `dev` as `b4226398`, `fbe62667`, `b1c5a7db` (rebased ids of the EJ1 commits). Crates, each a worktree on branch `release-26.2.0-a` under `X:\disk-atlas-testing\y5-n\rl1\crates\` (`rl1\pins.txt`): `atlas-f2fs` `a43c222` (its `main` `c999732` is L13, not handed off), every other crate its `main` of 12:35: `atlas-affs` d48f9210, `atlas-apfs` 27b4c1bd, `atlas-archive` 1115097c, `atlas-bitlocker` bae35be8, `atlas-btrfs` 70a45d62, `atlas-casefold` 818543eb, `atlas-corestorage` b4605ef9, `atlas-cramfs` f1b66e38, `atlas-dc42` 9168177a, `atlas-dmg` 6ef85398, `atlas-dsstore` 8682b175, `atlas-erofs` fa5dad58, `atlas-exfat` 25625459, `atlas-ext` 8132dff2, `atlas-fat` 60ddf79c, `atlas-fs-core` 3efb78f0, `atlas-hfs` 6d50d1ac, `atlas-hfsplus` a54a3204, `atlas-hop` b36e3429, `atlas-iso9660` 2241a542, `atlas-ldm` 5a311933, `atlas-littlefs` 0b59d94c, `atlas-luks` 5f798040, `atlas-lvm` ea71be5f, `atlas-ntfs` 76dbb2df, `atlas-optical` b88f2a48, `atlas-partition` 59740f1d, `atlas-picker` b1e5b2b4, `atlas-qcow2` 85a23715, `atlas-raid` 6640161b, `atlas-simg` 9a62251c, `atlas-spaces` 15714fae, `atlas-sparsebundle` 99fd533e, `atlas-squashfs` a37d4e27, `atlas-udf` 6259e8ef, `atlas-vdi` 224dc3dc, `atlas-veracrypt` afd94a1c, `atlas-vhd` a4811158, `atlas-vmdk` 62b8c2b0, `atlas-wim` e8dd4648, `atlas-xfs` a945223b, `atlas-zfs` 8edc4af7.

`atlas-wim`'s `main` checkout has uncommitted LZMS work; not touched, the committed head is pinned.

**Outcome.** 26.2.0-beta (app) and 26.2.0-a (43 crates) are prepared. **Nothing is pushed, published or deployed.** The publish question is Julian's (e122415164891b; the manager's "Wait" only skips it while Julian is away). Steps, the crates-only route and what the pin lacks: `rl1-publish.md`.

**What was checked.**
- Names ending in a dot or space: `fs::native::tests::exact_path_keeps_a_trailing_dot_or_space` passes.
- Release branch: fmt, clippy `-D warnings` (workspace, all features), `disk-atlas-lib` and the index service 896 passed, `disk-atlas` 1639 passed, the other targets passed, release build and Windows installer.
- Crates: `cargo test` 2504 passed, plus `atlas-lvm` 21 and `atlas-zfs` 4 (they need `--features test-util`); one stale capability table in `atlas-bitlocker`, regenerated. `cargo package --list`: a licence file in each, none near the 10 MB limit.
- Fixed on the way: a `disk-atlas` test allocated 16 GB and aborted the test binary when memory was short; `test:` capability proofs are skipped where the crates come from crates.io; an EROFS probe test read a fixture from the crate's folder; downloads and release jobs have time limits.
- Release notes, README, the release-bar table (`release.md`; rows without full evidence are marked), the roadmap's Y5 entry, the website (branch `release-26.2.0`).

**Upgrade test** (26.1.0-beta to the built 26.2.0-beta, `rl1-upgrade.ps1`, admin job 20261224-174014-d18, log `rl1\upgrade\upgrade.log`): 0 failed steps. Installed for everyone, 26.1.0-beta leaked names to a limited account; after the update the same account saw only names it may list, and the service has a restricted SID and two privileges. Uninstall left no service, folder, account or firewall rule (the known leftover did not show on this run).

**Before the push** (also in `rl1-publish.md`): four unpushed app commits carry a `Claude-Session:` line (c841f272, 97ffafe9, a580d3ab, 2d7fe9cf).

**On merged `dev`:** clippy `-D warnings` for `disk-atlas-lib` passes; of the capability and EROFS tests 7 pass and the page test fails (below).

**Test data.** Deleted the build folders. Kept until published: `rl1\crates`, the publish script and order, scripts, logs, both installers and the probe.

**Open.**
- unverified: `dev`'s `docs/capabilities.md` lags `atlas-ext` 843d757 by one line, so `the_capability_page_is_current` fails on `dev` (the release branch is not affected) -> L13
- missing: the permission fix and the data-loss fixes in a published release -> Julian e122415164891b
- missing: the release lacks EJ2's firewall-rule and 0 B fixes; both are under Known problems -> Julian e122415164891b
- missing: the macOS arm64 package cannot be built (FFmpeg host gone); the workflow needs the answer before a tag -> Julian e122415164891b
- missing: on a volume with no room for a second copy of the blocks, a removal updates the index in place and is not crash-safe -> Z
- missing: a listing held open across commits that grow a folder's index ends in `OutOfBounds` -> Z
- missing: known gap, not to be tested (Julian, 2026-12-24): no EFS image with a recovery agent, DESX and 3DES not tried -> Z
- missing: the sidebar row's tooltip stays over the first item of its context menu; a long refusal in the footer is cut off; the Transfers row shows a phone-like glyph for a disk-to-disk copy -> Z
- unverified: the `release.md` rows without full evidence -> Z
- unverified: the website's new copy, chips and ring (mobile and reduced motion not looked at) -> Julian
- missing: APFS writing has no experimental label of its own in the app (only the global switch) -> Z
- missing: no Quick start or Install in the READMEs of `atlas-raid`, `-lvm`, `-zfs`, `-ldm`, `-spaces`, `-hop` -> Z

**Lane N is done** (manager, 2026-12-24): RL1 was its last unit. Julian moved N7 (row L6) to the start of Y6; it is noted in `y6-lanes.md`. The upgrade test ran in this session, so nothing waits for a next one.

**Notes from 13:05.**
- Regression tests on the pins: `atlas-ntfs` split, growth and `$MFT`-list tests (9, and the ignored fragmented-`$MFT` cut test) and `atlas-f2fs` cached-extent tests (2) pass.
- **The published `atlas-ntfs` 26.1.1-a has the bugs** (its source at `a7447c36` with the tests added, `rl1\published`): the `$MFT` list test ends in "Corrupt NTFS attribute list: entry length is outside the list", and cuts during index splits and deletes lose names (all 6 tests fail). The growth fix (`5f8be41`) is also after it.
- **26.1.0-beta never got a GitHub release:** the workflow run of 2026-12-14 (49363026853) failed. macOS arm64: `www.osxexperts.net` did not resolve (still no address on 2026-12-24); macOS x86_64: `evermeet.cx` answered 429 and `curl`, without a time limit, hung for 6 h. Windows and Linux built; the installer is in `rl1\installer-261`.
- Release worktree `.worktrees/rel-26.2.0` (branch `release-26.2.0-beta` from `dev` `d0ef29d2`); crates built against `rl1\crates` through `cargo --config X:/disk-atlas-testing/y5-n/rl1/patch.toml`. Upgrade test script: `X:\disk-atlas-testing\y5-n\rl1-upgrade.ps1` (runs as SYSTEM in session 0: the installers quit every Disk Atlas in their session, and Julian's is running).
