# X5 lane K: libraries, then release

Worktree `.worktrees/x5-k`, branch `x5-k-libraries`. Spec §5, decisions Y1 to Y3, Y12.

## Status

| Unit | State |
|---|---|
| K1 | done 2026-11-24 |
| K2 | done 2026-11-24 |
| K3 | done 2026-11-24 |
| K4 | done 2026-11-24 |

## Decisions made in K1

- **The core crate is `atlas-fs-core`**, not `atlas-core`: `atlas-core` is taken on crates.io (RedGear-Studio, a scripting language). Julian chose the name on 2026-11-24 (first `atlas-disk-core`, then changed to `atlas-fs-core` the same day). The other 19 Y1 names were free on 2026-11-24.
- **Core holds** `error` (the whole `Error` enum, unchanged, including `InUse`, `WrongPassword`, `PasswordRequired`, `Cancelled`: every engine function returns this one type, so splitting it would change the API), `io::block` (`BlockSource`, `Slice`, `MemSource`, `check_range`), `io::file` (`FileSource`, needed by every image reader) and `fs` (the `FileSystem` trait, `DirStream`, `DirBatch`, the model types, `default_scan`, the scan and allocation limits). It has no `unsafe` and carries `#![forbid(unsafe_code)]`.
- **Stays in `disk-atlas-lib`**: `io::cache`, `io::device`, `io::space`, `fs::probe`, `fs::native`, `fs::ext`, archive, extract, search, sizes, mac, usn, ipc, model, office, sys.
- **Shared format internals become public modules** of the crate that owns them. `atlas-hfsplus` exposes `btree`, `extents`, `catalog`, `compression`, `unicode`, `volume_header`, `allocation` and (doc-hidden) `bytes`, because HFS, APFS, UDIF and `mac::sidecar_fs` use them. `atlas-hfs` will depend on `atlas-hfsplus`, `atlas-apfs` and `atlas-dmg` too.
- **Test fixtures cross the crate boundary through a `test-util` feature.** Fixture modules (`test_volume`, `btree::fixtures`, `attributes::fixtures`, `compression::fixtures`) are `#[cfg(any(test, feature = "test-util"))] #[doc(hidden)] pub mod`. `disk-atlas-lib` lists the crate a second time under `[dev-dependencies]` with `features = ["test-util"]`, so its tests keep using them and its normal build does not.
- **Licence header** in every library file:
  ```
  // SPDX-License-Identifier: MIT OR Apache-2.0
  // Copyright (C) 2026 Julian A. Loy.
  ```
  K1 checked the 20 moved files: each carried only Julian's copyright, and every commit touching them is his.
- **No `#[non_exhaustive]` on `NodeKind`, `Metadata`, `VolumeInfo`, `Stream`, `AllocationMap`** in `atlas-fs-core` (removed in K1): every format builds `Metadata { .. }` literals and matches `Stream` exhaustively, which `non_exhaustive` forbids across crates. `JournalState` and the error types keep it. Adding a field to these types is therefore a 0.2 release. Bringing the attribute back needs constructors and every build site changed: a possible later unit, not K2/K3.
- **`rust-version = "1.88"`** (the code uses let-chains; edition 2024).

## Decisions made in K3

- **Crate contents.** `atlas-partition`: `partition/{mod,apm,gpt,mbr}`. `atlas-dmg`: `udif` (with `udif/lzma`) and `plist`, depends on `atlas-hfsplus` (`lzfse_decode`). `atlas-sparsebundle`: `sparseimage` and `sparsebundle`, depends on `atlas-dmg` (`plist`). `atlas-dc42`, `atlas-vmdk`, `atlas-vdi`: one module each. `atlas-vhd`: `vhd` and `vhdx`. `atlas-luks`: `luks`, `kdf`, `xts`, `source` (all public; the shared crypto). `atlas-bitlocker`: `bitlocker`, `ccm`, depends on `atlas-luks` (`source`, `xts`, `kdf`). The `crypt/mod.rs` error helpers are copied into each crate. `image/mod.rs` (detect, sniff, `open`, `ImageFormat`) and `image/raw.rs` stay in the app and re-export: multi-module crates as `pub use atlas_dmg::{plist, udif};`, single-module ones as `pub use atlas_dc42 as dc42;`.
- **Unlocking without probe.** `LockedVolume::unlock` mounts the decrypted payload, which needs the app's `fs::probe`. The libraries now take it as an argument: `pub type Mounter = fn(Arc<dyn BlockSource>) -> Result<Arc<dyn FileSystem>>` in `atlas-luks` (bitlocker uses the same), `mount(source, mounter)`, and a private wrapper type (opened volume + mounter) implements `LockedVolume`. `open`/`open_with_limits` are unchanged. The app's `probe.rs` passes its own mounter, which keeps today's error messages.
- **Test fixtures used by `end_to_end.rs`** (`udif::tests::{Block, ChunkSpec, build}`, `sparsebundle::tests::plist_xml`, `plist::tests::HEADER`) become `test-util` fixtures as in K1.

## The recipe (K2 and K3 follow it for each crate)

Names: crate `atlas-<name>`, folder `X:/Documents/Coding/Projects/Libraries/Rust/atlas-<name>`, Rust name `atlas_<name>`. Old module `crates/lib/src/<area>/<name>` (area is `fs`, `image`, `partition` or `crypt`).

1. **Find what crosses the boundary** before moving anything:
   - `grep -rn "crate::" <old module>`: everything that is not `crate::error`, `crate::io::block`, `crate::io::file` or `crate::fs::<model item>` is a dependency on the app engine. In non-test code that is a stop: report it (it means the module needs a piece of another library first, or the piece moves with it).
   - `grep -rn "<area>::<name>::" crates fuzz` outside the module: every item used from outside must be `pub` after the move (no `pub(crate)` across crates), and every `#[cfg(test)]` item used from outside becomes a `test-util` fixture.
   - `git log --format=%an -- <files>` and `grep -i copyright`: only Julian. Anything else is a stop-and-ask (lanes rule 5).
2. **Create the crate folder** (haiku-runner can do this from the `atlas-hfsplus` folder as the template): `Cargo.toml`, `src/`, `README.md`, `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE` (copied from `atlas-fs-core`), `.gitignore` (`/target`, `/Cargo.lock`, `/fuzz/target`, `/fuzz/corpus`, `/fuzz/artifacts`, `/fuzz/seeds`).
   - `Cargo.toml`: copy `atlas-hfsplus/Cargo.toml`, change name, description, keywords (≤5), categories (`filesystem`, `parser-implementations`), `repository = "https://github.com/05Narwhal/atlas-<name>"`. Dependencies: `atlas-fs-core = { version = "0.1", path = "X:/Documents/Coding/Projects/Libraries/Rust/atlas-fs-core" }`, other `atlas-*` the same way, external crates at the version the workspace `Cargo.toml` pins. `exclude` any fixture over 1 MB.
3. **Copy the source** with `git mv`-free copying (the old files are deleted from the app in step 5): the module's `mod.rs` becomes `src/lib.rs`, the other files keep their names under `src/`.
4. **Rewrite paths** in the library (sed, then fix by hand):
   - `crate::error` → `atlas_fs_core::error`; `crate::io::block` / `crate::io::file` → `atlas_fs_core::io::block` / `::file`; `crate::fs::` model items → `atlas_fs_core::fs::`.
   - `crate::<area>::<name>::` → `crate::`; `super::` paths inside the module are unchanged (the old `mod.rs` is now the crate root).
   - Other moved formats: `crate::fs::hfsplus::` → `atlas_hfsplus::`, and so on.
   - Replace the GPL header with the SPDX header above. Copy the `#![warn(clippy::…)]` block and its `cfg_attr(test, allow(…))` from `crates/lib/src/lib.rs` into `src/lib.rs`, extend the allow to `any(test, feature = "test-util")`, and add `#![forbid(unsafe_code)]` when the crate has no `unsafe` (`#![deny(unsafe_code)]` plus lane S's review otherwise).
   - Crate rustdoc at the top of `lib.rs`: one paragraph on what the format is and what the crate reads (and writes, if a writer moved), then a ```` ```no_run ```` example that opens a `FileSource` and mounts or lists the root. It must compile (`cargo test --doc`).
   - Tests that need app-engine modules (probe, search, mac, extract, sizes) move back into `disk-atlas-lib` (step 5) instead of the library; everything else stays with the code.
5. **Wire the app engine** (`crates/lib`):
   - root `Cargo.toml` `[workspace.dependencies]`: `atlas-<name> = { version = "0.1", path = "X:/Documents/Coding/Projects/Libraries/Rust/atlas-<name>" }` with a one-line comment.
   - `crates/lib/Cargo.toml`: `atlas-<name>.workspace = true` under `[dependencies]`, and `atlas-<name> = { workspace = true, features = ["test-util"] }` under `[dev-dependencies]` when the crate has fixtures.
   - Delete the old module folder or file; in its parent `mod.rs` replace `pub mod <name>;` with `pub use atlas_<name> as <name>;`. No file in `crates/app` changes; if one would have to, stop and fix the re-export instead.
   - Moved-back tests go to `crates/lib/src/<area>/<name>_tests.rs` as `#[cfg(test)] mod <name>_tests;`.
6. **Fuzz**: copy the format's targets from `fuzz/fuzz_targets/` into the library's `fuzz/fuzz_targets/` (own `fuzz/Cargo.toml`, `[workspace] members = ["."]`, `publish = false`, `libfuzzer-sys = "0.4"`, path dep on the library), imports rewritten to `atlas_*`. A target that also drives app-engine code (extract, probe) stays in the app's `fuzz/` and loses only its import paths; a target that is pure format moves (delete it and its `[[bin]]` from the app's `fuzz/Cargo.toml`). The seed writer moves with the format minus seeds for app-only targets; its env var is `ATLAS_FUZZ_SEEDS`.
7. **Checks**, in the library folder: `cargo check --all-targets --all-features`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test` (the moved module tests and the doctest), `cargo package --list` (no file over 1 MB, no `.claude`). In the worktree: `cargo check -p disk-atlas-lib`, `cargo check -p disk-atlas`, `cargo clippy -p disk-atlas-lib --all-targets -- -D warnings`, and `cargo test -p disk-atlas-lib <name>` for the moved-back tests. `cargo publish --dry-run` waits for K3 (it needs `atlas-fs-core` on crates.io first; until then use `cargo package --no-verify`).
8. **Commit**: in the library, `git init -b main`, one commit "atlas-<name> 0.1.0: initial import from Disk Atlas" with Julian's git config, no trailer. In the worktree, one commit on `x5-k-libraries`.

## Sessions

(Each session appends: done, left, asks, surprises, Julian's items addressed.)

### K1, 2026-11-24 (Opus lead, sonnet-builder built it)

- **Done.** The crate names were checked on crates.io: `atlas-core` was taken, and Julian chose `atlas-fs-core` instead. `atlas-fs-core` and `atlas-hfsplus` were extracted into `X:/Documents/Coding/Projects/Libraries/Rust/`, each its own git repo on `main` with one commit. `disk-atlas-lib` re-exports both (`error`, `io::{block,file}`, `fs::*`, `fs::hfsplus`); `crates/app` is unchanged.
  - The app's fuzz dir lost `decmpfs`, `hfsplus_journal` and `hfsplus_volume_header`, which moved to the library; `hfsplus_mount` stays because it drives extract.
  - New in the app: `fs/hfsplus_tests.rs` (the probe and search tests that moved back) and `fs/hfsplus_fuzz_seeds.rs` (the app's seed writer).
- **Checks.**
  - Both libraries: clippy `-D warnings` with all features, and `cargo test` (fs-core 32 + doctest, hfsplus 274 + doctest).
  - Worktree: `cargo check -p disk-atlas` with no new warnings, clippy on `disk-atlas-lib`, `cargo test -p disk-atlas-lib hfsplus` (5) and `end_to_end` (18).
  - Not run: fuzzing (Windows) and `cargo package --list`. K3 runs the package checks on every crate.
- **Made public in atlas-hfsplus** (needed by HFS, APFS, UDIF and tests): the `allocation` module, the doc-hidden `bytes` module, `compression::lzfse_decode`, `extents::ForkMap::from_runs`, and the doc-hidden `journal::calc_checksum` (test-util only). `finder_volume()` moved into `test_volume`.
- **Surprises.** The `#[non_exhaustive]` problem (see Decisions). Two probe tests moved back to the app use a small purpose-built volume instead of the library's private `main_volume()`, so they lost their hard-link and symlink asserts; those asserts still run inside the library's own tests.
- **Left for K2.** The other nine filesystems, by the recipe. Do `hfs` first (it depends on `atlas-hfsplus`), then `apfs` (it uses hfsplus `compression` and `unicode`).
- **Asks for other lanes.** None. Other lanes' imports are unchanged.
- **Julian's items.** Item 1 (libraries to crates.io): core and HFS+ are done.

### K2, 2026-11-24 (Opus lead, sonnet-builder built it in three batches)

- **Done.** Nine crates extracted by the recipe into `X:/Documents/Coding/Projects/Libraries/Rust/`, each its own repo on `main` with one commit: `atlas-fat`, `atlas-exfat`, `atlas-iso9660`, `atlas-udf`, `atlas-ntfs`, `atlas-btrfs`, `atlas-xfs`, `atlas-hfs`, `atlas-apfs`. `disk-atlas-lib` re-exports each at `fs::<name>`; `crates/app` unchanged. All have `#![forbid(unsafe_code)]` (no `unsafe` found).
  - Library tests: fat 21, exfat 28, iso9660 8, udf 11, ntfs 22, btrfs 16, xfs 8, hfs 104, apfs 32, each plus its doctest; clippy `-D warnings` with all features clean.
  - Moved back to the app: `fs/<name>_tests.rs` (the probe tests; none for ntfs) and `fs/<name>_fuzz_seeds.rs` (probe seeds; hfs also the DC42 seed, since `dc42` moves in K3).
  - Fuzz: `fat_mount`, `exfat_mount`, `iso9660_mount`, `udf_mount`, `ntfs_mount`, `btrfs_mount`, `xfs_mount`, `hfs_records`, `apfs_btree_node` moved to the libraries; `hfs_mount` and `apfs_mount` stay in the app (they drive extract).
- **atlas-fs-core gained** `ContainerVolume`, `VolumeRole`, `VolumeState`, `LockedVolume` (second commit in its repo): APFS returns them, so they could not stay in the app's `probe.rs`, which now re-exports them. K3's BitLocker and LUKS implement `LockedVolume` from there.
- **Dependency edges:** exfat, iso9660 and udf depend on `atlas-fat` (chain reader, DOS time); udf also on `atlas-iso9660` (`days_from_civil`, doc-hidden pub); hfs and apfs on `atlas-hfsplus`. Publish order: fs-core, hfsplus, fat, iso9660, then the rest.
- **test-util:** fat, exfat (pulls fat's), iso9660, udf, btrfs, xfs (pulls optional `zstd`), hfs (pulls hfsplus's), apfs. ntfs has none: its fixtures need test-only helpers and nothing outside uses them.
- **Checks.** Worktree: `cargo check -p disk-atlas-lib --all-targets`, `cargo check -p disk-atlas`, clippy on `disk-atlas-lib`, `cargo fmt -p disk-atlas-lib`; `cargo test -p disk-atlas-lib --lib` for each moved-back filter, `probe` (31), `end_to_end` (18). Not run: fuzzing (Windows), `cargo package` (K3).
- **Surprises.** Some module files contain bytes that make grep call them binary: survey with `grep -a` (batch 1 missed udf's iso9660 dep that way). The app's `fuzz/` crate does not build: `luks_mount.rs` misses the `argon2_total` field of `Limits` (from before K2; K3 moves LUKS and fixes it there).
- **Left for K3.** Images, partitions, BitLocker, LUKS by the recipe; `cargo package --list` and `cargo publish --dry-run` (or `package --no-verify`) on all crates.
- **Asks for other lanes.** None.
- **Julian's items.** Item 1: all ten filesystem crates are extracted.

### K3, 2026-11-24 (Opus lead, sonnet-builder built it in two batches)

- **Done.** Nine more crates by the recipe and the K3 decisions above, each its own repo on `main` with one commit: `atlas-partition` (55 tests), `atlas-dmg` (62), `atlas-sparsebundle` (39), `atlas-dc42` (6), `atlas-vhd` (15), `atlas-vmdk` (9), `atlas-vdi` (6), `atlas-luks` (26), `atlas-bitlocker` (31), each plus its doctest; clippy `-D warnings` with all features clean; `#![forbid(unsafe_code)]` on all. `disk-atlas-lib` re-exports them (`partition` at the crate root, the images in `image/mod.rs`, crypt in `crypt/mod.rs`); `crates/app` unchanged. Worktree commits `b5dd677`, `071f630`.
  - Moved back to the app: `image/udif_tests.rs` (sniffing a built dmg), `crypt/luks_tests.rs` and `crypt/bitlocker_tests.rs` (everything that unlocks through probe), `crypt/fuzz_seeds.rs` (whole; still `DISK_ATLAS_FUZZ_SEEDS`).
  - Unlock: `atlas_luks::luks::Mounter`; `probe.rs` has `mount_unlocked(payload, "LUKS" | "BitLocker")` with the old bodies and messages.
  - Fuzz: eight image targets moved to the libraries. `partition_map`, `luks_mount`, `bitlocker_mount` stay in the app (they probe); the luks target got its missing `argon2_total`, and the app's `fuzz/` crate builds again (`cargo check --bins`).
  - Visibility added: test-util fixtures `udif::tests`, `plist::tests`, `sparsebundle::tests`, `dc42::fixtures`, `gpt::testutil`, `mbr::testutil`, `luks test_image`, `bitlocker_image`; doc-hidden pub `xts::AesKey` and `xts::tweak_of` (bitlocker's CCM uses them).
  - `crypt/hdr.tmp` (a stray, unreferenced GPL-header fragment) deleted.
- **Publish check, all 20 crates.** `cargo package` alone fails on every crate but core: it resolves `atlas-fs-core` on crates.io even with `--no-verify`. So the 20 were copied into a scratch workspace with sibling path deps and run through `cargo publish --dry-run --workspace` (cargo 1.98 publishes path deps through a local overlay): **all 20 packaged, built and verified, exit 0, no manifest warnings**. Largest is `atlas-luks` at 770 KB compressed (its LUKS fixtures). Cargo's verified upload order, a valid publish order for K4: fs-core, btrfs, dc42, fat, hfsplus, luks, ntfs, partition, vdi, vhd, vmdk, xfs, apfs, bitlocker, dmg, exfat, hfs, iso9660, sparsebundle, udf. Recipe step 7's "`publish --dry-run` waits for K3" is answered: use that workspace trick, or publish in that order.
- **Checks.** Worktree: `cargo check -p disk-atlas-lib --all-targets`, `cargo check -p disk-atlas`, clippy on `disk-atlas-lib`; `cargo test -p disk-atlas-lib --lib` for `udif_tests` (1), `end_to_end` (18), `image::` (16), `mac::` (67), `crypt` (13, 2 ignored seed writers), `probe` (32). Not run: fuzzing (Windows).
- **Surprises.** The library files were written LF (the app's are CRLF). The BitLocker probe test now runs the real 0x100000-round stretch (~0.5 s), because probe opens with default limits. `atlas-luks` needed `#[allow(clippy::large_enum_variant)]` on `AesKey` (fires only standalone).
- **Left for K4.** `disk-atlas-lib` may still list crypto and image dependencies (`aes`, `argon2`, `hmac`, `pbkdf2`, `sha1`, `zeroize`, …) that only the moved code used; prune them in K4 when the export drops the `path` keys. Then the release (spec §5.3).
- **Asks for other lanes.** None; no `unsafe` moved.
- **Julian's items.** Item 1: all 20 libraries are extracted and pass a publish dry run; publishing itself is Julian's.

### K4, 2026-11-24 (Opus lead, built inline)

- **Done.**
  - `tools/release/export.ps1` (+ `denylist.txt`): copies `git ls-files` minus `.claude/`, `shots/`, `graphify-out/`, `.worktrees/`, `target/`, `dist/`, every `CLAUDE.md` and the denylist (which holds `tools/release/*` itself); strips absolute `path = "X:/…"` keys from every `Cargo.toml` and lets `cargo metadata` move `Cargo.lock` onto crates.io (fails until the libraries are published, and says so); scans text files for the git email, `X:\`, `C:\Users\<USERNAME>`, Claude, Anthropic, co-author trailers, and README images missing from the export; writes `<Out>.scan.txt`; commits once on `main` as git `user.name`/`user.email`, no trailer, only when the scan is clean (or `-CommitAnyway`).
  - Public files: README rewritten (what it does, download + SmartScreen note, no-updater note, build steps, library table, layout), `THIRD-PARTY.md` (FFmpeg 9.1 gyan essentials GPL-3.0, PDFium, vendored libarchive/ext4-view/xattr, Atkinson fonts OFL), `CONTRIBUTING.md`, `SECURITY.md` (GitHub private reporting), `CONTRIBUTORS.md` (placeholder names removed), issue forms (bug, feature, security link).
  - CI (`ci.yml`): on `main` pushes and PRs: fmt, `cargo check --workspace --all-targets --locked` on Windows/macOS/Linux, clippy + tests on Windows only; fuzz smoke moved to weekly + manual. `release.yml`: on `v*`, checks the tag equals the workspace version, runs `tools/package-windows.ps1`, writes `SHA256SUMS.txt`, `gh release create` with both (pre-release when the version has `-`).
  - No updater: none exists (no HTTP client crate in the workspace, no update check).
  - Pruned from `disk-atlas-lib` and the workspace: `aes`, `argon2`, `hmac`, `pbkdf2`, `sha1`, `sha2-next`, `zeroize`, `lzfse_rust` (only the moved code used them).
  - Scrubbed from tracked files: 15 `` `.claude/docs/…` `` references in rustdoc (now just the design file name), "Tell Claude" and `X:\` defaults in `make-bitlocker-test-vhd.ps1`, `C:\Users\Julian` in a `sources.rs` test (now `someone`), `X:\` in two test strings and a bench doc, `.gitignore`'s `.claude/settings.local.json` line (now `settings.local.json`, same effect).
  - `hand-check.md` created with the release part: publish loop in K3's order, screenshot, export, push, tag.
- **Export dry run** (scratchpad, before publishing): 864 files; scan 0 for every pattern except `docs/screenshots/main-dark.png` missing; `Cargo.lock` not moved (libraries unpublished). Test commit with `-CommitAnyway`: one commit by `05Narwhal`, no trailer, no excluded path, largest file 0.9 MB.
- **Checks.** `cargo check -p disk-atlas-lib --all-targets`, `-p disk-atlas`, `-p disk-atlas-installer -p disk-atlas-index-service --all-targets`; clippy `-D warnings` on `disk-atlas-lib`; the two tests whose strings changed (`names_below…`, `resident_run_value…`). Not run: the workflows (need GitHub), macOS/Linux builds.
- **Deviation.** The scan checks `C:\Users\<this user>` rather than every `C:\Users`: 14 generic test paths (`C:\Users\a`, `C:\Users\Public`) would otherwise block every export.
- **Left for Julian** (hand-check): publish the 20 crates, take a README screenshot without private folders (existing `shots/` show `.claude`, the iPhone name, personal pins), rerun the export, create the public repo, push, tag.
- **Asks for other lanes.** None. Note for the final session: the export takes tracked files only, so commit before exporting.
- **Julian's items.** Item 22 (GitHub release) ready to run; item 1 waits only on publishing.
