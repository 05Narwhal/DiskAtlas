# Lane F progress (X3)

## F1 (2026-11-20) — partly done, branch x3-f-formats
Done:
- `crates/lib/src/io/device/volumes.rs`: `volumes()`, `volume_for_extent()`, `unlock_bitlocker()`, `VolumeEntry`, `BitLockerState` (built by opus-engineer, reviewed by lead). 5 tests pass; check and clippy pass.
- `fs/native.rs`: letterless NTFS/other readable volumes now appear in `host_roots()` (This computer) by label, opened through `\?\Volume{GUID}\`.

Left (not done, F1 is not complete):
- Partition/disk view: open an NTFS partition through its GUID path with `volume_for_extent` (needs the app's partition row code).
- "Unlock…" row/button for `BitLockerState::Locked` volumes calling `unlock_bitlocker` (app UI; needs a mount point, letterless locked volumes cannot be unlocked this way).
- The "NTFS is read through Windows; not available here yet" state for NTFS in images / other OS.
- Not checked against real hardware: extent and BitLocker fields, `unlock_bitlocker`, letterless volume screenshot. Recovery/EFI partitions with a filesystem and no letter will also show; filter if Julian dislikes it.
- Checkpoint (fmt, clippy, workspace tests, screenshots, ff-merge to dev) NOT run.

Asks for lane S (unsafe review), all in `volumes.rs`: FindFirstVolumeW/FindNextVolumeW/FindVolumeClose, GetDriveTypeW, GetVolumePathNamesForVolumeNameW, GetVolumeInformationW, ShellExecuteW. Known weakness: any ACCESS_DENIED from GetVolumeInformationW reads as Locked; `Unlocked` is never returned (needs COM).

Julian's items: 30 (NTFS), partly.
