# Y5 lane M progress

## A1 gap list for lane M (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- UDF, write side, Rename: partial (a power cut during a rename or move can leave the file under both names)
- UDF, write side, CrashSafety: partial (replay is the documented first write; see the rename caveat)

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- exFAT, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- exFAT, write side, RepairInWrite: not supported (lost clusters, bitmap mismatch (lane M))
- FAT12, FAT16 and FAT32, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- FAT12, FAT16 and FAT32, write side, RepairInWrite: not supported (lost clusters, stale FSInfo (lane M))
- UDF, write side, VerifyAfterWrite: not supported (built in Y5 A2)
- UDF, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
