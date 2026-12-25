# Y5 gate and release (the final unit)

## Z (2026-12-25): Y5 checked, 26.2.0-beta released

**Released.** 43 `atlas-*` crates at 26.2.0-a on crates.io and GitHub (nine new repos); `atlas-ntfs` 26.1.1-a and
`atlas-f2fs` 26.1.0-a and 26.1.1-a yanked; app tag `v26.2.0-beta`; website deployed. `atlas-ntfs` never had a
26.1.0-a; its 26.0.1-a and 26.0.2-a stay online and were not tested for the two bugs.

**Release tree.** Today's `dev` (all Y5 lanes; Y6 K1, K10, BG1, BG2, BG4 to BG6, IX1 to IX4, EJ1 to EJ3), not
RL1's pin. `release-26.2.0-beta` = `dev` plus the crates from crates.io; RL1's old branch is kept as
`backup/release-26.2.0-beta-rl1`. The four commits with `Claude-Session:` lines were rewritten (same trees); the old
history is `backup/dev-before-trailer-rewrite-1224`: never push it, and do not merge lane branches that still hold
the old hashes.

**Lane branches (2026-12-25, after the supervisor's check).** 22 of them showed commits not on `dev`: only the
pre-rewrite hashes (`git cherry dev <branch>` marked none as missing). Rebased onto `dev`, which drops the
duplicates; the old tips are in `y5-z\lane-tips-before-rebase.txt` and reachable from the backup branch.

**Fixed here.** Turning writing on while a copy read the volume (and read holds lost on a remount); F2FS compressed
files with reserved slots left counted after removal (`atlas-f2fs`); a slower walk to Home taking a new tab away
from the folder asked for; two fuzz targets that no longer compiled; macOS arm64 dropped from the workflow.

**Gates.** fmt; workspace clippy; 2,609 tests on the registry-resolved, `--locked` release tree; the five moved
crates (fmt, clippy with and without features, tests, package list); all 30 fuzz targets build; `atlas-wim` and
`f2fs_write` 10 min each, no finding; Linux `cargo check`; upgrade test 26.1.0-beta to 26.2.0-beta, 0 failed steps
(`y5-z\upgrade2`; the first run's one failure was the script checking before the uninstaller's temp copy ended).

**How the release was built.** `release.yml` built Windows and Linux (run 51689580029). Its macOS job got HTTP 429
from the FFmpeg host twice and sat in curl's retry wait (37 minutes the first time), so the dmg came from
`macos-fallback.yml` (run 51702761791: same tag, the two zips from a temporary draft, hashes checked), and the draft
was assembled by hand. `--retry-max-time` now bounds that wait. CI's own `setup.exe` passed the upgrade test (0
failed steps) and CI's Linux tarball started under WSL over X11. GitHub renames the `.deb`'s `~` to `.`;
`SHA256SUMS.txt` lists the new name.

**Not clean.** `state::sizes::tests::live::a_size_follows_a_change_inside_a_listed_folders_child` has a 5 s limit on
something that takes 3.6 to 8 s here, depending on where the test binary sits. No release workflow runs it.

**Carried items.** `X:\disk-atlas-testing\y5-run\open-items.jsonl` holds the earlier hand-offs' lines. Those owned by
hand-check are in `hand-check.md`; the `unverified:` ones owned by hand-check, Z, Julian or the lead are sorted, each
with an outcome, in `y6/unverified-y5.md` (K10); the `missing:` ones owned by Z are below or were finished in Y5.
Lines owned by a unit that was not built stay with that unit.

**Open.** Owners are Y6 units or Julian; "Y6" means no unit names it yet.
- missing: a preview on a writable non-APFS volume is not guarded in the engine (in Known problems) -> K2
- missing: NTFS removal in place on a full volume; NTFS listing held across index growth (both in Known problems) -> K2
- missing: a tab's volume with a journal device inside encryption is not written; ext volume inside encryption is not
  offered its journal device; journal devices over 4 Mi blocks and some fast-commit cases refused -> Y6
- missing: EROFS metabox and 48-bit layouts, LZMS and solid WIM (uncommitted work in `atlas-wim`'s main checkout,
  left as it was), Quick start for `atlas-hop` -> Y6
- missing: tooltip over a context menu, cut-off footer refusal, phone glyph on a disk-to-disk Transfers row; a tab on
  a letterless volume returns at Home; refused eject names nobody for folder handles; no Eject for VHDs -> Y6
- missing: APFS writing has no label of its own beyond the Experimental switch -> K2
- missing: Hop small-file speed and the busy answer after a crashed sender (in Known problems) -> Y6
- unverified: `release.md` rows marked "gaps" -> K2 to K5
- unverified: saved-index costs (hourly writes, quiet-PC writes, shutdown save, `push` CPU, C: refresh), IX4's list
  -> IX5
- unverified: the sizes timing test above -> Y6
- unverified: UDF identity and odd-packet health, FAT change marker over 64 MiB, XFS and Btrfs replay paths no kernel
  image reached, F2FS crash shapes not produced -> K3 to K5
- unverified: real devices, Windows restart and eject, Hop between two PCs, website on a phone -> Julian
  (`hand-check.md`)
- missing: the Linux build panics at start on Wayland compositors with `xdg_wm_base` 1 (WSLg); X11 works (GPUI
  0.2.2 requires 2; in Known problems) -> Y6
- missing: the release workflow cannot count on the FFmpeg download (the host limits GitHub's runners); mirror the
  zips where CI can read them, or keep using `macos-fallback.yml` -> Y6
- unverified: the macOS dmg was never opened on a Mac; the AppImage and `.deb` were not installed -> no-Mac list, Y6
- missing: no tar.xz writer benchmark; the name rules live in `disk-atlas-lib`, not in the crates' `CAPABILITIES`;
  names the host walk leaves out are skipped with no rename offered -> Y6
- missing: no host-mount lookup on Linux or macOS; a folder shown only by a background tab is not found by the
  shell's lookup -> Y6
- unverified: BG1's live checks (mouse drag in Quick Look and the side preview, the clipboard in several text fields);
  the once-flaky `state::sources` test (shared temp folder) -> Y6
- missing: the test-file cleanup (about 185 GB, list in `X:\disk-atlas-testing\y5-z\cleanup-list.md`) is not done.
  Asked as e122504073538d and skipped, which is not a decision (manager, 2026-12-25): nothing is deleted without
  Julian's yes -> Julian
- missing: `atlas-ntfs` 26.0.1-a and 26.0.2-a are online on crates.io, untested for the two bugs. Asked as
  e1225040735a28 and skipped: they stay until Julian says to yank -> Julian
- missing: known gap, not to be tested (Julian, 2026-12-24): EFS recovery agent images, DESX, 3DES
- not built, moved to Y6's new setup: N7 (at its start), BG3, BG7, BG8, IX5 to IX8, EJ4 to EJ6, K2 to K9, SP1 to SP3,
  X1 to X6, T1, T2

```
NEXT: none (Y5 is closed; Y6 starts in its new setup, with N7)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```
