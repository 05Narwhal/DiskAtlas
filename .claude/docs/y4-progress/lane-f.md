# Y4 lane F: FAT, exFAT, platforms, Apple images, burning

Worktree `.worktrees/y4-f`, branch `y4-f-fat`.

## F0: WSL tools, the outside checkers, Windows' check, the reference VHDs (2026-12-02)

Done; facts under `design/y4-writers.md` "Changes during build" (the F0 lines).

- `tools/y4/setup-wsl.sh` (run once as root; installed): every tool of writers §3. `python3-littlefs` is `/opt/y4-venv` (littlefs-python, amitools); fstool is `/home/julian/.cargo/bin/fstool`.
- `tools/y4/check-linux.sh <format> <image> [--expect f.json] [--replay] [--partition N] [--block-size N]`: call it as `wsl -d kali-linux -u root --exec bash <repo>/tools/y4/check-linux.sh …`. Exit 0 / 1 / 2. `check-linux-selftest.sh`: 14 formats, own-maker image CLEAN and damaged FAILED. Handles write-once UDF and lane B's cramfs findings (`--extract`, `-b`, `-z` images by kernel mount): **B5 need not redo it**.
- `tools/y4/check-win.ps1` (queue `X:\disk-atlas-testing\y4-queue\`, contract in its header), `tools/y4/make-ref.ps1` (references in `y4-bases\`, all nine CLEAN), `tools/y4/wrap-vhd.py` (raw file system image → queue VHD, and back).
- Advisor: 1 (approach: small partitions, event providers, shortName, admin scripts must be on dev first); 2 (before hand-off).

**Open.**
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4
