# Y5 lane N progress

## A1 gap list for lane N (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- HFS (classic), write side, CrashSafety: partial (168 crash cuts: 153 repair with fsck.hfs -fy, 15 do not; Julian accepted it (e1214144610ea3))
- NTFS, write side, CrashSafety: partial (25 cuts on a Windows-made base: chkdsk clean on 9, the other 16 clean after chkdsk /f /x (the $MFTMirr lags the $MFT))
- NTFS, write side, Acls: partial (set_security exists; the audit decides which operations keep descriptors right (lane N))
- NTFS, write side, AltStreams: partial (lane N audits create and remove of streams)
- NTFS, write side, Journal: not supported ($LogFile is not written (lane N))

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- HFS (classic), write side, VerifyAfterWrite: not supported (built in Y5 A2)
- HFS (classic), write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- HFS+ and HFSX, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- HFS+ and HFSX, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- NTFS, write side, VerifyAfterWrite: not supported (built in Y5 A2; on by default except NTFS on Windows)
- NTFS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- APFS, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- APFS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)

**Tier 3 missing feature or limit**

- HFS+ and HFSX, read side, Acls: partial (the ACL is an extended attribute, readable raw and not interpreted)
- NTFS, read side, Acls: partial (raw security descriptors through FileSystem::security; not interpreted (lane N audits))
- NTFS, read side, Encryption: not supported (EFS files report Unsupported)
- NTFS, read side, Journal: not supported ($LogFile is not replayed (lane N, P1))
- APFS, read side, MultiDevice: not supported (Fusion Drive containers (lane W))
