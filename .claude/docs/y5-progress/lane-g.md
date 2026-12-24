# Lane G: hostile input (added overnight 2026-12-24)

## G1 (2026-12-24)

**Fuzzed** (WSL, libFuzzer with `-timeout=20` and a memory cap, 90 to 200 s a target): 37 targets of
the image, container, layer, archive, small-filesystem, optical and Hop crates, and 15 targets of
`disk-atlas-lib` (archives, partition map, probe, icons, plists, models, Office, Mac metadata).
Where a target had barely run (LVM, qcow2, VHDX, partition maps), it was seeded and run again.

**Crafted images in the app** (a debug build with the test pipe, cloaked, scratch profile): 112
files (looping extended partitions, absurd GPT and APM counts, each format's magic over zeros, 0xff
and random bytes, truncated files, a 1 EiB qcow2). No crash, no hang, each under 1 s, 138 to 175 MB.

**Fixed, in the crates' `main`:**

- `atlas-qcow2`, `atlas-vhd` (VHD and VHDX): a backing or parent path taken from the image was
  opened wherever it led. A downloaded image naming `\\server\share\x` made Windows send the
  user's credentials to that server on opening; `\\.\PhysicalDrive0` reached a raw disk. Network
  shares other than the image's own, and device paths, are now refused before the path is touched
  (`src/link.rs` in both, with tests).
- `atlas-archive`: a damaged CAB underflowed a subtraction in the LZX tree reader (a panic in
  debug builds, a silent wrap in release). Found by the 7z, zip and rar targets; test
  `a_repeated_run_code_is_refused`.

No finding in the NTFS, HFS, APFS, ext, XFS, Btrfs or F2FS engines, so no report for N or L.

**Open.**

- Unverified: archives inside the running app, since the test pipe cannot enter one. Owner: manager
  (a tester unit once the pipe can).
- Unverified: unlock paths behind a password; the VeraCrypt targets stay shallow without a real
  header. Owner: manager (lane A's crates).
- Unverified: `app.probe` had no filesystem seeds, so it only exercised detection. Owner: manager.
- Missing: on Linux and macOS only device files and `//` paths are refused as parent paths; an
  automounted network folder (`/net`, a mount point) is still followed. Owner: manager (lane A's
  image crates).
