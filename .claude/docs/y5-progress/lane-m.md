# Y5 lane M progress

## A1 gap list for lane M (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- UDF, write side, Rename: partial (a power cut during a rename or move can leave the file under both names)
- UDF, write side, CrashSafety: partial (replay is the documented first write; see the rename caveat)

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- exFAT, write side, RepairInWrite: not supported (lost clusters, bitmap mismatch (lane M))
- FAT12, FAT16 and FAT32, write side, RepairInWrite: not supported (lost clusters, stale FSInfo (lane M))
- UDF, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)


## From A2 (2026-12-15): replay and detect

- unverified: FAT and exFAT refuse a dirty volume in words (`atlas-fat write/mod.rs:235`, `atlas-exfat write/mod.rs:170`; test `writable.rs:1109`)
- missing: UDF has no refusal for an unclosed or damaged volume that A2 could locate (`atlas-udf write/mount.rs`); `write_check` reports a bool and no test shows a dirty volume refused -> M3

## From A4 (2026-12-15): the P5 additions (unit M4)

fs-core has new defaulted `FileSystem` methods (`link_count`, `volume_uuid`, `health`, `capabilities`) and the rule that a state that forbids writing is `Error::ReadOnly`. Your part is unit M4 (row in the plan).

- missing: `identity()` for FAT, exFAT and UDF (the search index of those volumes is never saved today), `volume_uuid()`, `capabilities()` and `health()` -> M4
