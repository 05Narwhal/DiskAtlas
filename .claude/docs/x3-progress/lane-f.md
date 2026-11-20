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

## F2 (2026-11-20) — done, branch x3-f-formats
Done (built by opus-engineer, lead-reviewed; no `unsafe`):
- `crates/lib/src/image/`: `vhd.rs` (fixed, dynamic, differencing; parent via W2ru/W2ku/name), `vdi.rs` (fixed, dynamic), `vhdx.rs` (fixed, dynamic, differencing with sector bitmap; log never replayed), `vmdk.rs` (monolithic sparse incl. stream-optimized zlib, descriptor + FLAT/VMFS/SPARSE/ZERO extents, embedded descriptor). Each has `open(path)` and `XSource::new(..)` for fuzzing, hostile-input tests, a fuzz target in `fuzz/fuzz_targets/` (not run: Windows) and a `[[bin]]` entry.
- `image/mod.rs`: `ImageFormat::{Vhd, Vdi, Vhdx, Vmdk}`, `sniff` by content (VHD "conectix" head or tail, VDI text + 0xBEDA107F, "vhdxfile", "KDMV", "COWD" -> Unsupported, text descriptor under 1 MiB), `open` arms. `vdi` added to the app's extension→kind table (`format.rs`).
- Checkpoint: fmt, clippy --workspace -D warnings clean, `cargo test --workspace` 2338 passed. No UI changed, so no screenshots.

Unsupported / left: differencing VDI; VMDK parents (`parentFileNameHint`), SeSparse, COWD, vsanSparse; VHD "Mac " locators; VHDX parent GUID not compared; VHDX/VHD/VMDK unchecked against real files (only own fixtures).
Risk to check on real images (Julian's hardware): VHDX sector-bitmap bit order (LSB first assumed), the VMDK stream-optimized path, a Windows-made dynamic VHD and a VirtualBox VDI. GUIDs in vhdx.rs were checked by the lead against MS-VHDX.
Seeds for the new fuzz targets were not written (the targets still run from empty corpora).

dev fast-forward pending: the branch also holds F1's `unsafe` (volumes.rs), which waits for lane S's review. F2 itself adds no `unsafe`. No asks for lane S from F2.

Julian's items: 31 (more formats), the virtual-disk part. Check: open a .vhd/.vhdx/.vmdk/.vdi in the app, partitions list, a folder opens.
