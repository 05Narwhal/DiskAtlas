# Y5 gate and release (the final unit)

## Notes while running (2026-12-24). Not finished.

**Release tree (decided):** today's `dev` plus each atlas crate's `main`, not RL1's pin `d0ef29d2`. All lanes are
LANE-DONE and merged. Crates with work since `release-26.2.0-a`: bitlocker, corestorage, ext, f2fs, hop. The app's
release branch is rebuilt from the final `dev` plus RL1's commits that still apply. Hop's post-quantum claim is then true.

**Order** (a later step never starts before an earlier one is green):
1. Fix or refuse the wrong-data items: (a) a stream opened before writing was enabled, or a preview, can read reused
   blocks (items 71 and 72 of `y6/unverified-y5.md`); (b) F2FS reserved-slot count in compressed files.
2. Gate breakers: clippy `fs/capabilities.rs`, the `hfs` proof, stale `docs/capabilities.md`, two flaky tests,
   `atlas-wim` fuzz run, do the other fuzz targets compile, EJ2 checks not repeated after its rebase.
3. Rewrite the four commits with `Claude-Session:` lines (c841f272 97ffafe9 a580d3ab 2d7fe9cf): in a separate clone,
   same trees, `git update-ref`; the main checkout's uncommitted `tools/` edits stay untouched.
4. Gates on the tree that ships: fmt, workspace clippy and tests; moved crates: tests, clippy `--lib` without features,
   `cargo package --list`; `release.md` rows; installer and `rl1-upgrade.ps1`; a WSL build with the patch config.
5. Publish (rl1-publish.md): drop macOS arm64 from `release.yml` (and the job's `needs`), CHANGELOG, README, website;
   crates.io (`publish-262.sh`, read it first), 9 new repos, push crates, bump `dev`'s pins in the same sitting,
   push app, tag `v26.2.0-beta`, publish the draft, deploy the website (`release-26.2.0` + 599e770 7952ce9), yank
   `atlas-ntfs` and `atlas-f2fs` 26.1.x. Push named refs only.
6. `hand-check.md`, the no-Mac list, roadmap, this file's Open block; cleanup list to Julian (delete only on yes).

**Done so far:**
- Step 1: writing is not turned on while a job reads the volume, and read holds follow a remount (app commit);
  F2FS compressed files with reserved slots (atlas-f2fs 102547b; measured on Linux 7.2.15, `fsck.f2fs` clean).
- Step 3: the four session lines are gone (`dev` moved to e10a2809 by `update-ref`; old tip in
  `backup/dev-before-trailer-rewrite-1224`, never push it). Lane worktrees still hold old hashes: do not merge them.
- Step 5 prep: macOS arm64 dropped from the workflow, README and CHANGELOG (notes folded into 26.2.0-beta);
  release branches of bitlocker, corestorage, ext, f2fs, hop hold their `main` (in `y5-n\rl1\crates`).
- Gate: workspace clippy green. `hand-check.md` written.
- Known limit kept (display only, -> Y6 K2): a preview on a writable non-APFS volume is not guarded in the engine.

**Leave alone:** `atlas-wim`'s 5 uncommitted files (someone's LZMS work); `X:\disk-atlas-testing\y5-n\rl1` until published.
