# X5 hand-check for Julian

The final X5 session completes this file (spec §6). Lane K wrote the release part on 2026-11-24 (K4).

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
