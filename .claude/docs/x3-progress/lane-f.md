# Lane F progress (X3)

## F1 (2026-11-20) — done in code, branch x3-f-formats
Done:
- `crates/lib/src/io/device/volumes.rs`: `volumes()`, `volume_for_extent()`, `unlock_bitlocker()`, `VolumeEntry`, `BitLockerState` (opus-engineer, lead-reviewed). Tests pass.
- `fs/native.rs`: letterless readable volumes in This computer, opened through `\?\Volume{GUID}\`.
- `app/state/sources.rs` `through_windows`: an NTFS/BitLocker partition on a physical disk is matched to its Windows volume by extent and opened as a host folder; a locked one shows "Locked by BitLocker. Unlock it in Windows, then reopen this disk."
- Sidebar text for NTFS elsewhere: "NTFS is read through Windows; not available here yet."
- Checkpoint: fmt, clippy -D warnings (0 errors), workspace tests pass. Fast-forward to dev attempted (see git log).

Left / not done:
- An "Unlock…" button calling `unlock_bitlocker` (only the text hint exists; letterless locked volumes cannot be unlocked that way).
- No light/dark screenshots and no real-hardware check (extent and BitLocker fields, letterless volumes, partition rows opened through GUID path). Recovery/EFI partitions with a filesystem and no letter will also show; filter if Julian dislikes it.

Asks for lane S (unsafe review), all in `volumes.rs`: FindFirstVolumeW/FindNextVolumeW/FindVolumeClose, GetDriveTypeW, GetVolumePathNamesForVolumeNameW, GetVolumeInformationW, ShellExecuteW. Known weakness: any ACCESS_DENIED from GetVolumeInformationW reads as Locked; `Unlocked` is never returned (needs COM). Per rules, dev fast-forward should wait for S's review of this `unsafe`: NOT merged to dev.

Julian's items: 30 (NTFS), mostly; needs his hardware.
