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
