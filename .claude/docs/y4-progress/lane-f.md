# Y4 lane F: FAT, exFAT, platforms, Apple images, burning

Worktree `.worktrees/y4-f`, branch `y4-f-fat`.

## F0: WSL tools, the outside checkers, Windows' check, the reference VHDs (2026-12-02)

Done; facts under `design/y4-writers.md` "Changes during build" (the F0 lines).

- `tools/y4/setup-wsl.sh` (run once as root; installed): every tool of writers §3. `python3-littlefs` is `/opt/y4-venv` (littlefs-python, amitools); fstool is `/home/julian/.cargo/bin/fstool`.
- `tools/y4/check-linux.sh <format> <image> [--expect f.json] [--replay] [--partition N] [--sector-size N] [--block-size N]`: call it as `wsl -d kali-linux -u root --exec bash <repo>/tools/y4/check-linux.sh …`. Exit 0 / 1 / 2. `check-linux-selftest.sh`: 14 formats, own-maker image CLEAN and damaged FAILED. Handles write-once UDF and lane B's cramfs findings (`--extract`, `-b`, `-z` images by kernel mount): **B5 need not redo it**.
- `tools/y4/check-win.ps1` (queue `X:\disk-atlas-testing\y4-queue\`, contract in its header), `tools/y4/make-ref.ps1`, `tools/y4/wrap-vhd.py` (raw file system image → queue VHD, and back). Proven both ways: wrapped `mkfs` images CLEAN, damaged and wrong-expectation copies FAILED.
- References in `X:\disk-atlas-testing\y4-bases\`, all nine CLEAN in check-win: `ref-fat12`, `ref-fat16`, `ref-fat32`, `ref-fat32-small-clusters`, `ref-fat32-4kn` (`.vhdx`, and its raw disk `.img` for Linux), `ref-exfat-4k`, `ref-exfat-128k`, `ref-udf201`, `ref-udf250`. On the Linux side: exFAT and UDF CLEAN; FAT12 and FAT16 CLEAN with the label finding Julian accepted (e12022124016be); the three FAT32 ones fail only on Windows' stale FSInfo, which F2's writer corrects.
- Questions: e12022124016be (how to judge `fsck.fat` on Windows volumes): **Accept the label finding**.
- Advisor: 1 (approach: small partitions, event providers, shortName, admin scripts must be on dev first); 2 (run the Linux checker on the Windows references, 4 KiB sectors, carry the code page to F2); 3 (the `fsck.fat` findings are a stop-and-ask: ask, do not loosen).

**Open.**
- unverified: Windows stored the alias bytes of `Ünïcode name ✓.txt` as DC / CF (this PC: OEMCP 437), not CP437's values for Ü / Ï; F2 settles the OEM code page from the references before writing names, and asks Julian (`-Kind decide`) if it contradicts writers §4.1 -> F2
- unverified: Windows leaves FAT32's FSInfo free count and next-free stale, so the untouched FAT32 references fail `check-linux.sh` on that one line; F2 shows an image it wrote on such a reference passes -> F2
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4
