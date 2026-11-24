# X5 hand-check for Julian

Final X5 session, 2026-11-24 (Sonnet). Lane K wrote the release part (K4).

## Final-session checks (all four lanes are merged into `dev`)

- `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; `cargo test --workspace`: **1799 passed, 49 ignored**, 0 failed.
- Dark and light screenshots of the running build (scratch profile): `shots/x5/final-main-a.png` (dark), `shots/x5/final-main-light.png` (light). Both show the host-drive storage bar with the indexing sweep and "Indexing… N items" on C: (items 2, 20), no stuck hover, iPhone row in the sidebar.
- Not re-walked in the final session (seen by their lanes in dark only, see `lane-*.md`): light theme of Quick Look (subtitle settings, full-screen glass Details), the "N %" label, GLB thumbnails in Icons view.

## The 22 items

| # | Item | State |
|---|---|---|
| 1 | Libraries to crates.io | 20 crates extracted, dry-run publish passes; **you publish** (steps below) |
| 2 | Storage bar animation while indexing | Built, sweep seen; "N %" label and fade-out not seen |
| 3 | iPhone names, Photos, sizes | Built; **needs a real iPhone** |
| 4 | GLB thumbnails | Fixed (cause: timer re-armed every repaint); seen in list view |
| 5 | Details glass overlay in full screen | Built, seen |
| 6 | Top-bar click pauses | Fixed in code; **not driven in full screen** |
| 7 | Win+E also opens Start | Fixed in the hook; **real keyboard only** |
| 8 | Win+Shift+E default | Built; real keyboard; macOS/Linux registration not done |
| 9 | Subtitle settings | Built; box/shadow variants not seen playing |
| 10 | MKV that does not play | Cause: ancient ffmpeg first on PATH; `locate()` now finds 9.1; confirm on a dev run |
| 11 | Hide cursor with controls | Built; **not seen** (screenshots omit the pointer) |
| 12 | Skip animation | Seen (shot at a raised duration) |
| 13 | `.` and `,` frame step | Seen with `,` |
| 14 | Autoplay | Built, seen |
| 15 | Ctrl+zoom anchor | Code only; Ctrl+wheel and pinch not driven |
| 16 | Subtitles in MP4 etc. | Built; try mov_text |
| 17 | Volume curve | Built (10^(3(p-1))), unit-tested |
| 18 | Black fill in full screen | Fixed, seen |
| 19 | Stuck hover | Fixed for the close button; others share the mechanism |
| 20 | Indexing never starts; C: without parts | Three lost paths fixed; one test; slow warm catch-up (150 s on C:) remains |
| 21 | Ctrl+C on a dev run | Built; **needs a real Ctrl+C** |
| 22 | GitHub release | Ready to run (below) |

## Needs you (hardware or real input)

1. **Win+E / Win+Shift+E** (real keyboard; injected keys are skipped by the hook): `cargo run -p disk-atlas` from a terminal, Settings › General "Win+E opens Disk Atlas" on. Press Win+E fast and slow, releasing Win before and after E: a new window each time, Start never opens, a lone Win tap still opens Start. Win+Shift+E does the same; Settings shows it under Global shortcut (Change…, Reset).
2. **Ctrl+C** in that terminal ends the app and returns the prompt; no `disk-atlas.exe` left in Task Manager.
3. **iPhone** (unlocked, trusted): Photos, Internal Storage, Apps. Photos opens into DCIM and a photo copies out; folder sizes in Internal Storage fill in. Locked phone: the Unlock/Trust message, no empty Photos.
4. **Quick Look video, full screen:** the cursor disappears with the controls and returns on a real move; clicking the top bar does not pause; `.` after `,` steps forward and back; `I` shows the glass Details with controls full width under it; bands are black in both themes.
5. **MKV:** play Pegasus 3 and a VP9/AV1 MKV from a dev run (a current ffmpeg is found without setup now). MP4 with mov_text subtitles; Settings › Quick Look subtitle options, including box and shadow backgrounds.
6. **Zoom:** Ctrl+wheel and Ctrl+= over a point of an image, a video and a PDF.
7. **Storage bar:** after a second launch the label reads "Indexing… N %", the sweep fades out and the categories grow in.
8. **macOS and Linux:** the global-shortcut registration (item 8) and the hover fix are Windows only; the first CI run will say whether those platforms compile.
9. Carried over from X4 (still open): the index service install, the installer upgrade on a clean user, BitLocker and LUKS images, CPM and Seelen beside the resident process for an hour.

## Release: publish the libraries, then the app (items 1 and 22)

Nothing has been pushed or published. Do these in order.

### 1. Publish the 20 libraries to crates.io

Each library is its own git repo under `X:\Documents\Coding\Projects\Libraries\Rust\atlas-<name>`,
on `main`, committed and clean (cargo refuses a dirty tree). They are separate repos, not one
workspace, so publish from each folder:

```powershell
cargo login            # once; paste the token from crates.io › Account Settings › API Tokens
cd X:\Documents\Coding\Projects\Libraries\Rust
foreach ($n in 'fs-core','btrfs','dc42','fat','hfsplus','luks','ntfs','partition','vdi','vhd',
               'vmdk','xfs','apfs','bitlocker','dmg','exfat','hfs','iso9660','sparsebundle','udf') {
    Push-Location "atlas-$n"; cargo publish; $ok = $LASTEXITCODE -eq 0; Pop-Location
    if (-not $ok) { Write-Host "stopped at atlas-$n"; break }
}
```

The order is the one cargo verified in K3: every crate comes after the ones it depends on
(`fs-core` first; `hfsplus` before `hfs`, `apfs` and `dmg`; `fat` before `exfat`, `iso9660` and `udf`;
`iso9660` before `udf`; `luks` before `bitlocker`; `dmg` before `sparsebundle`). crates.io limits how
fast new crate names can be published: if it answers "429 Too Many Requests", wait the time it names
and rerun the loop from the crate it stopped at. A published version cannot be replaced, only yanked.

Each library's `repository` points at `https://github.com/05Narwhal/atlas-<name>`: create those
repos and push each folder's `main` when you want the links to work.

### 2. Screenshots for the README

The README shows `docs/screenshots/main-dark.png`, which does not exist yet: the screenshots in
`shots/` show `.claude`, the iPhone's name and personal pinned folders. Take one of the main window
(dark, about 1200 × 760) on a folder with nothing private, save it there, and commit it on `dev`.
The export refuses to commit while the README points at a missing image.

### 3. Export the public repository

After step 1, from the main checkout on `dev`:

```powershell
powershell -ExecutionPolicy Bypass -File tools\release\export.ps1 -Out D:\scratch\DiskAtlas
```

It copies the tracked tree without `.claude\`, `shots\`, `graphify-out\`, `.worktrees\`, any
`CLAUDE.md` and the paths in `tools\release\denylist.txt`; drops the `path = "X:/…"` keys so the
`atlas-*` crates come from crates.io and moves `Cargo.lock` onto them; scans for your git email,
`X:\`, `C:\Users\<you>`, "Claude", "Anthropic" and co-author trailers; and, when the scan is clean,
makes one commit on `main` as your git `user.name`/`user.email`, no trailer. The scan list is
written beside the folder as `<Out>.scan.txt`.

K4's dry run (2026-11-24, before publishing): 864 files, scan clean except the missing screenshot,
and `Cargo.lock` not yet moved (the libraries are not on crates.io). A test export committed with
`-CommitAnyway` showed one commit, author `05Narwhal`, no trailer, no excluded paths, the largest
file 0.9 MB (`assets/brand/source-light.png`).

### 4. Push and release

1. Create an **empty, public** repo `05Narwhal/DiskAtlas` on GitHub (the README links there). If a
   repo of that name already holds the private history, rename or delete it first: the public one
   must start from the export's single commit.
2. In the export folder: `git remote add origin https://github.com/05Narwhal/DiskAtlas.git`,
   `git push -u origin main`. CI runs fmt, `cargo check` on Windows, macOS and Linux, and clippy and
   tests on Windows.
3. Release: `git tag v26.0.1-alpha` (it must equal `version` in `Cargo.toml`), `git push origin
   v26.0.1-alpha`. The Release workflow builds `disk-atlas-setup.exe` with
   `tools/package-windows.ps1`, writes `SHA256SUMS.txt`, and publishes a GitHub release with both
   (marked pre-release because the version has a `-`).
4. Turn on **Settings › Code security › Private vulnerability reporting**, which `SECURITY.md` and
   the issue form point to.

Later releases: bump `version`, run the export into a new folder, and copy its tree over a clone of
the public repo (or push it as the next commit) before tagging.

### Things to look at

- **No updater:** confirmed none exists. There is no HTTP client in the workspace and no update
  check; the README says so.
- **macOS and Linux:** CI only compile-checks them. Whether they compile today is unknown (this
  machine cannot build them); the first push will tell.
