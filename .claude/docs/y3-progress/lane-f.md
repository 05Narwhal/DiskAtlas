# Lane F progress

## F0: WSL setup and `tools\y3\check-ntfs.ps1` (2026-11-29)

**Done.**
- WSL (kali-linux, root): ntfs-3g 2026.9.28-2 (all six tools of §10.2 present) and apfsprogs 0.2.1-4 (`mkapfs`, `apfsck`). Smoke tests: `mkntfs -F -Q` + `ntfsfix -n` exit 0; `mkapfs` + `apfsck` exit 0 on a 64 MiB file. `ntfssecaudit` needs an ntfs-3g mount, not an image file (recorded in the design).
- `tools\y3\check-ntfs.ps1`: queue checker (read-only attach, chkdsk by exit code, read-write-copy fallback, hashes, streams, attributes, links, icacls, reparse, USN), `-Make` for the base VHDs (4k/64k clusters, compressed folder, 8.3 on/off, USN, quota, recycle item, ACL folders, four BitLocker methods), `-ValidateOnly` (no admin). The queue contract and `expect.json` schema are in its header. The decision on read-only attach is in the design's "Changes during build".
- Driven here: PowerShell parse (0 errors); `-ValidateOnly` on a good and a bad sample `expect.json` (bad reports its three problems, exit 1); the non-elevated run refuses with exit 1. Not driven: anything that attaches a VHD (this session is not elevated).
- Julian asked (non-blocking) to run `check-ntfs.ps1 -Make` elevated.

**Open.**
- unverified: `check-ntfs.ps1` not run elevated (`-Make`, the read-only attach and fallback paths, BitLocker `Enable-BitLocker` flags, GUID-path access) -> chkdsk
