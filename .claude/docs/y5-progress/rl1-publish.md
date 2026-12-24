# RL1: publishing 26.2.0-beta, after Julian's yes

Nothing below has been run. Every step pushes, publishes or deploys, so it needs Julian's answer first.

## Ready

- App: branch `release-26.2.0-beta` (worktree `.worktrees/rel-26.2.0`): `dev` plus the capability page as the released crates describe it, and the atlas crates from crates.io at 26.2.0-a. `Cargo.lock` is not committed: the crates are not online yet.
- Crates: branch `release-26.2.0-a` in each of the 43 repos under `Libraries\Rust`, worktrees in `X:\disk-atlas-testing\y5-n\rl1\crates` (pins in `rl1\pins.txt`; `atlas-f2fs` at a43c222, before L13's unfinished work). If the folder is gone, `git worktree add` each branch again.
- Publish script `rl1\publish-262.sh` with the order in `rl1\publish-order.txt` (dependency order). A copy of the order is at the end of this file.
- A local build of the release branch needs `--config X:/disk-atlas-testing/y5-n/rl1/patch.toml`, placed after the cargo subcommand (`cargo clippy --config ...`, not `cargo --config ... clippy`).
- Website: branch `release-26.2.0` in `disk-atlas-website`.

## Julian decides first

1. Publish at all. The app release is all of `dev` since 26.1.0-beta (Y5 and parts of Y6), not only the fixes; his hand checks are not done.
2. macOS arm64. The release workflow cannot build it: the FFmpeg download site (osxexperts.net) no longer resolves. Recommended: drop the arm64 package this time (the Intel .dmg runs under Rosetta). The release job `needs` the macOS job, so this needs a workflow change before tagging.
3. Trailer lines. Four commits that would be pushed for the first time (c841f272, 97ffafe9, a580d3ab, 2d7fe9cf) carry a `Claude-Session:` line, against the no-trailer rule. Removing them means rewriting `dev`. `atlas-archive` 4a01279 and af9b5a9 are already public.
4. Yank `atlas-ntfs` and `atlas-f2fs` 26.1.0-a and 26.1.1-a (both have data-loss bugs). Recommended: yank after 26.2.0-a is online.

## Steps

1. Crates: `bash X:/disk-atlas-testing/y5-n/rl1/publish-262.sh` (9 new names, rate limited: about an hour).
2. New repos for `atlas-erofs -hop -ldm -lvm -raid -simg -spaces -wim -zfs`, then push every crate's `release-26.2.0-a` to its `main` on GitHub. Do **not** run `create-github-repos.sh` as it is: it pushes every local `main`, L13's unfinished work included.
3. Merge each `release-26.2.0-a` into its local `main` (`atlas-f2fs` has moved on; `atlas-wim` has someone's uncommitted LZMS work in the main checkout).
4. App, in `.worktrees/rel-26.2.0`, without `--config`: `cargo check --workspace` (moves `Cargo.lock` to the registry), `cargo test --workspace --locked`, date the `## [26.2.0-beta] - unreleased` heading by hand (`bump.ps1` refuses: the version is already set), commit, no trailer.
5. Apply the macOS answer to `.github/workflows/release.yml` and the CHANGELOG lines about the packages.
6. Push `dev` and `release-26.2.0-beta`, tag `v26.2.0-beta`, push the tag. Wait for the workflow, check the draft release, publish it. This would be the first public binary release: 26.1.0-beta's workflow failed.
7. Website: merge `release-26.2.0`, `yarn build`, `vercel --prod`. Only after step 1: the pages document 26.2.0-a.
8. Yank, if answered yes: `cargo yank atlas-ntfs@26.1.0-a` and the other three.
9. Bring the release branch's CHANGELOG date back to `dev`.

## Publish order

atlas-casefold atlas-dsstore atlas-fs-core atlas-picker atlas-affs atlas-archive atlas-btrfs atlas-cramfs atlas-dc42 atlas-erofs atlas-ext atlas-f2fs atlas-fat atlas-hfsplus atlas-hop atlas-littlefs atlas-luks atlas-lvm atlas-ntfs atlas-partition atlas-qcow2 atlas-raid atlas-simg atlas-squashfs atlas-vdi atlas-veracrypt atlas-vhd atlas-vmdk atlas-wim atlas-xfs atlas-zfs atlas-apfs atlas-bitlocker atlas-corestorage atlas-dmg atlas-exfat atlas-hfs atlas-iso9660 atlas-ldm atlas-spaces atlas-sparsebundle atlas-udf atlas-optical
