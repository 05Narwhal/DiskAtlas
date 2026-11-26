# X7 lane R: what Julian does to release

Written in U5 (session 9, Sonnet, 2026-11-26). Nothing below has been done: no push, no tag, no repository, no crates published.

## State of the release files

- `CHANGELOG.md` has `## [26.1.0-beta] - unreleased`; `tools/changelog-notes.sh` turns it into the release notes.
- `tools/release/bump.ps1 26.1.0-beta -DryRun` ran clean; a real run was tried on a scratch copy (Cargo.toml, 6 workspace packages in Cargo.lock, the changelog date all moved).
- `tools/release/export.ps1` ran into the scratchpad: 889 tracked files, 29 MB, no file over 5 MB, scan clean (0 for git email, `X:` paths, user folder, "Claude", "Anthropic", co-author trailer, missing README images). `.claude/`, `shots/`, `graphify-out/`, `CLAUDE.md` and `tools/release/` are not in it. The `atlas-*` crates resolved from crates.io (`26.0.2-a`), so the export's `Cargo.lock` is good; the public `Cargo.toml` has the local path keys stripped by the script.
- **Your uncommitted files** (`Cargo.toml`, `Cargo.lock`, `README.md`, `.claude/CLAUDE.md`): the export reads them from the working tree, so commit them first. README got my edits on top of yours (two screenshots, a formats table, the write-safety paragraph, Linux packages, Beta badge); look at `git diff README.md`.
- macOS packaging and CI have never run anywhere; the first tag is their first test (draft release, so nothing goes public by accident).

## Order

1. Finish U6: its hand-check list; confirm.
2. Commit your own files (`Cargo.toml`, `Cargo.lock`, `README.md`, `.claude/CLAUDE.md`).
3. `powershell -File tools\release\bump.ps1 26.1.0-beta`, review `git diff`, commit "Release 26.1.0-beta".
4. `powershell -File tools\release\export.ps1 -Out D:\scratch\DiskAtlas` (an empty folder outside the repo). Read `D:\scratch\DiskAtlas.scan.txt`: all zeros.
5. On GitHub: create the repository `05Narwhal/DiskAtlas` (public, empty, no README). Settings: enable private vulnerability reporting (SECURITY.md relies on it), Actions allowed, and for the release job "Read and write permissions" for `GITHUB_TOKEN` (or leave the workflow's own `permissions: contents: write`).
6. In the export folder: `git remote add origin https://github.com/05Narwhal/DiskAtlas.git`, `git push -u origin main`. Watch `ci.yml` go green on all three systems; fix on `dev`, bump nothing, re-export.
7. Tag in the export folder: `git tag v26.1.0-beta` then `git push origin v26.1.0-beta`. `release.yml` checks the tag against `Cargo.toml`, builds Windows, Linux and both macOS packages, and makes one **draft** release with `SHA256SUMS.txt`.
8. Download the draft's files, check the checksums, install the Windows one, then press Publish.
9. Not needed for the release: crates.io publishing (the `atlas-*` crates are already there), signing certificates, update checks.

## Things only you can decide or see

- Whether the README's claims (Linux and macOS install lines) are ones you want to make before anyone has run the macOS build.
- Windows on Arm and Linux arm64 are listed as not built.
- Each repository you publish carries your name and the GPL headers; `tools/release/export.ps1` commits as your git `user.name`/`user.email` for this repo (the scan checks the email is not in the files, not in the commit).
