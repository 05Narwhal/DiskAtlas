# RL1: publishing 26.2.0-beta, after Julian's yes

Nothing below has been run. Every step pushes, publishes or deploys, so it needs Julian's answer first.

**Open with Julian (2026-12-24, e122415164891b).** The manager answered "Wait" because Julian is away and irreversible steps are skipped until he decides. That is not a refusal by Julian: the question below is still his. Keep the prepared branches as they are.

## Ready

- App: branch `release-26.2.0-beta` (worktree `.worktrees/rel-26.2.0`): `dev` at `d0ef29d2` (not today's `dev`) plus RL1's commits, the capability page as the released crates describe it, and the atlas crates from crates.io at 26.2.0-a. `Cargo.lock` is not committed: the crates are not online yet.
- Crates: branch `release-26.2.0-a` in each of the 43 repos under `Libraries\Rust`, worktrees in `X:\disk-atlas-testing\y5-n\rl1\crates` (pins in `rl1\pins.txt`; `atlas-f2fs` at a43c222, before L13's unfinished work). If the folder is gone, `git worktree add` each branch again.
- Publish script `rl1\publish-262.sh` with the order in `rl1\publish-order.txt` (dependency order). A copy of the order is at the end of this file.
- A local build of the release branch needs `--config X:/disk-atlas-testing/y5-n/rl1/patch.toml`, placed after the cargo subcommand (`cargo clippy --config ...`, not `cargo --config ... clippy`).
- Website: branch `release-26.2.0` in `disk-atlas-website`.

## Julian decides first

1. Publish at all. The app release is all of `dev` since 26.1.0-beta (Y5 and parts of Y6), not only the fixes; his hand checks are not done.
2. macOS arm64. The release workflow cannot build it: the FFmpeg download site (osxexperts.net) no longer resolves. Recommended: drop the arm64 package this time (the Intel .dmg runs under Rosetta). The release job `needs` the macOS job, so this needs a workflow change before tagging.
3. Trailer lines. Four commits that would be pushed for the first time (c841f272, 97ffafe9, a580d3ab, 2d7fe9cf) carry a `Claude-Session:` line, against the no-trailer rule. Removing them means rewriting `dev`. `atlas-archive` 4a01279 and af9b5a9 are already public.
4. Yank `atlas-ntfs` and `atlas-f2fs` 26.1.0-a and 26.1.1-a (both have data-loss bugs). Recommended: yank after 26.2.0-a is online.

## Crates alone, the app held back (manager's question)

Yes. The fixes need only four crates at 26.2.0-a, none of them a new name: `atlas-casefold`, `atlas-fs-core`, `atlas-f2fs`, `atlas-ntfs`. In that order, `cargo publish` in each worktree under `rl1\crates`, push those four branches, then yank `atlas-ntfs` and `atlas-f2fs` 26.1.x. The app can follow after Julian's hand checks.

- crates.io lists no published crate that depends on `atlas-ntfs` or `atlas-f2fs`, so yanking them breaks no other crate.
- The public source at `v26.1.0-beta` asks for 26.1.1-a. Its committed `Cargo.lock` still builds after a yank; a build that resolves afresh fails.
- These are the whole Y5 state of the four crates, not the fixes alone.
- A user who takes `atlas-ntfs` 26.2.0-a beside other 26.1.x atlas crates gets two `atlas-fs-core`, whose traits do not match.
- `atlas-ntfs` 26.0.1-a and 26.0.2-a are also online and were not tested for the bugs.

## Not in the pinned `dev` (manager's question)

`d0ef29d2` lacks EJ2's fixes. They are on branch `y6-e-eject` (73c8a3a2 and its parents) and reached `dev` later on 2026-12-24 (10658f4f), after the pin:

- uninstalling can leave the Hop firewall rule behind, and installing can fail to make it (the step runs out of its 30 s);
- the 0 B sizes and empty dates on drives read from the index service: size and date searches there walk the drive instead.

Both are listed under Known problems. They should go in before the app is published:

- Cherry-pick EJ2's code from `dev` onto `release-26.2.0-beta`: 982431e1, 0563b4da, ce9d832a, e136142d. A dry run on 2026-12-24 applied them with conflicts in `.claude/docs/y5-progress/lane-y.md` only.
- Drop the two Known problems lines, run the gates again, rebuild the installer and rerun `rl1-upgrade.ps1`.
- The crates-only route does not depend on this.

**Do not rebase `release-26.2.0-beta` onto `dev` without pinning the crates again.** `dev` also has later work (L13, IX3, BG2 and after) whose crate side is not in the pins: the app would claim what its crates do not do. If it is done with new pins, and that `dev` has BG4 (286dc3e1, on `y6-b-bugs` as of 2026-12-24; lane O's warning), drop BG4's Hop lines from `CHANGELOG.md` and `THIRD-PARTY.md` and regenerate `Cargo.lock`. Otherwise the release claims post-quantum Hop while it ships the classical `atlas-hop` 26.2.0-a.

## Steps

1. Crates: `bash X:/disk-atlas-testing/y5-n/rl1/publish-262.sh` (9 new names, rate limited: about an hour).
2. New repos for `atlas-erofs -hop -ldm -lvm -raid -simg -spaces -wim -zfs`, then push every crate's `release-26.2.0-a` to its `main` on GitHub. Do **not** run `create-github-repos.sh` as it is: it pushes every local `main`, L13's unfinished work included.
3. Merge each `release-26.2.0-a` into its local `main` (`atlas-f2fs` has moved on; `atlas-wim` has someone's uncommitted LZMS work in the main checkout). `atlas-hop` has too (lane O, main e69419d: post-quantum key exchange, `aws-lc-rs` instead of `ring`): the merge touches `Cargo.toml` next to those lines. 26.2.0-a is the pin without it, so the next publish of `atlas-hop` needs a new version number. The two still connect to each other (X25519). **Bump `dev`'s `Cargo.toml` in the same sitting:** it pins `version = "26.1.1-a"` beside the `path` keys, which a 26.2.0-a crate does not satisfy, so every lane's build would break.
4. App, in `.worktrees/rel-26.2.0`, without `--config`: `cargo check --workspace` (moves `Cargo.lock` to the registry), `cargo test --workspace --locked`, date the `## [26.2.0-beta] - unreleased` heading by hand (`bump.ps1` refuses: the version is already set), commit, no trailer.
5. Apply the macOS answer to `.github/workflows/release.yml` and the CHANGELOG lines about the packages.
6. Push `dev` and `release-26.2.0-beta`, tag `v26.2.0-beta`, push the tag. Wait for the workflow, check the draft release, publish it. This would be the first public binary release: 26.1.0-beta's workflow failed.
7. Website: merge `release-26.2.0`, `yarn build`, `vercel --prod`. Only after step 1: the pages document 26.2.0-a.
8. Yank, if answered yes: `cargo yank atlas-ntfs@26.1.0-a` and the other three.
9. Bring the release branch's CHANGELOG date back to `dev`.

## Publish order

atlas-casefold atlas-dsstore atlas-fs-core atlas-picker atlas-affs atlas-archive atlas-btrfs atlas-cramfs atlas-dc42 atlas-erofs atlas-ext atlas-f2fs atlas-fat atlas-hfsplus atlas-hop atlas-littlefs atlas-luks atlas-lvm atlas-ntfs atlas-partition atlas-qcow2 atlas-raid atlas-simg atlas-squashfs atlas-vdi atlas-veracrypt atlas-vhd atlas-vmdk atlas-wim atlas-xfs atlas-zfs atlas-apfs atlas-bitlocker atlas-corestorage atlas-dmg atlas-exfat atlas-hfs atlas-iso9660 atlas-ldm atlas-spaces atlas-sparsebundle atlas-udf atlas-optical
