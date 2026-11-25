# X6 lane P progress

## P1: done (2026-11-25)

- `tools/dev-setup.ps1` (ffmpeg 9.1 into `%LOCALAPPDATA%\DiskAtlas\ffmpeg`), run on this PC. Pin shared in `tools/dependencies.ps1`. `package-windows.ps1` parses; a full packaging run was not done.
- Volume gain `p^(5/3)`.
- Quick Look header and fullscreen bar: file name cut in the middle, full name in a tooltip.
- Checked: clippy on `disk-atlas`, the new and volume tests, a build, and the dev build playing one file from each of A4 beds (.mov, H.264), Anime (.mkv), Movies/Dune (HEVC 10-bit) and TV Series (HEVC 10-bit, ~24 fps in the log). Picture only: sound and the slider's feel are not checked.

## For Julian (hand-check)

- Dev runs: run `tools\dev-setup.ps1` once (done on this PC), or test the installed build. Run it from a PowerShell window, not from Git Bash.
- Volume: drag the slider while something plays; halfway should sound about half as loud.

## Notes

- Run a second instance beside another lane's with `DISK_ATLAS_INSTANCE=x6p` (debug builds).
- Seen in the fullscreen shot: two NVIDIA overlay icons bottom right (item 8, lane S).
- No `unsafe`. No cross-lane edits.

Next: P2.
