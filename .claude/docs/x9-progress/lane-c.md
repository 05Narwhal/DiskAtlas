# X9 lane C progress (HFS and HFS+ writing)

## Setup (C1, 2026-11-26)

- App worktree: `.worktrees/x9-c` on `x9-c-write`, from `dev` at `a89b260`.
- Crate worktrees: all 20 atlas crates have `X:/Documents/Coding/Projects/Libraries/Rust/x9/<crate>` on branch `x9-write` from `main` (every crate at "Version 26.0.2-a"). Lane C edits only these. At the end of each C unit: commit in each changed crate's `x9-write`, then `git -C X:/Documents/Coding/Projects/Libraries/Rust/<crate> merge --ff-only x9-write`.
- Lane C's `Cargo.toml` (uncommitted, **never staged**): every `atlas-*` path points at `.../Libraries/Rust/x9/<crate>`, and every `version = "0.1"` is `"26.0.2-a"`. `cargo check -p disk-atlas-lib` builds with it (6 min cold).
- **For lanes A and B:** the committed `Cargo.toml` on `dev` says `version = "0.1"` for the atlas path dependencies, but the crates are `26.0.2-a`, so cargo does not resolve ("if you are looking for the prerelease package it needs to be specified explicitly"). Change the versions to `"26.0.2-a"` locally (keep the original paths) and do not stage it.
- Outside checker: WSL `kali-linux` has `hfsprogs 540.1` (`fsck.hfs`, `fsck.hfsplus`, `mkfs.hfs -h`, `mkfs.hfsplus [-J] [-s]`). Results and the HFSX quirk: design §8.2. No stop-and-ask needed.

## Unsafe asks reviewed

- C1: no `lane-a.md` or `lane-b.md` yet, so nothing to review.
- C2 (2026-11-26): **lane A, A1 (`x9-a-transfers` at `4ccb438`): accepted.** `platform/drop_data.rs` `moveable_block` (alloc, lock, null-lock frees, exact-length copy, unlock), `set_hdrop` (block freed only when `SetData` fails, as the COM contract says), `pump` (`PeekMessageW` / `TranslateMessage` / `DispatchMessageW` on a live `MSG`, WM_QUIT re-posted, bounded at 256 per round), and the test-only `SHCreateDataObject` / `QueryContinueDrag` calls are sound. Not a soundness question but still open on lane A's side: the re-entrancy of the nested pump (A1 risks 2 and 3, `RefCell already borrowed`) is A1b's hand check. A panic there crosses an `extern "system"` COM boundary and aborts the app, so A1b must run those checks before A2 builds on it. **Lane B: no asks** (B1).

## Units

- **C1 done (2026-11-26):** `design/x9-hfs-write.md`. No code. Flagged for Julian: the elevated helper gains a bounded write path (design §7).
- **C2 split in two** (the lead's context): C2a and C2b, one `opus-engineer` brief each.
- **C2a done (2026-11-26):** `atlas-fs-core` write interface (`BlockTarget`, `WritableSlice`, `MemTarget`, `FileTarget`, `FileSystem::writer`, `FileSystemWrite`, `NewTimes`, `WriteSupport`, `Allowed`, error variants), `atlas-hfsplus::alloc` (`Allocator`, `Run`, `Checkpoint`), `atlas-hfs::order` (measured from `fsck.hfs`: design "Changes during build"). Reviewed by the lead. Checks run by the builder: `cargo test` passes in fs-core (40), hfsplus (287) and hfs (112); clippy `-D warnings` and fmt clean in those three; atlas-dmg and atlas-ntfs still check. Shared crate target dir: `CARGO_TARGET_DIR=X:/Documents/Coding/Projects/Libraries/Rust/x9/.target`.
- Next: **C2b**: §3.2 B-tree writer (`atlas-hfsplus::btree_write`, the test builders in `btree.rs` become real encoders), the classic HFS fork writer core (§3.6: allocate up front, stream in 1 MiB pieces, cancel frees; extents-overflow records past 3 extents), and the `hfs_write` fuzz target in `atlas-hfs/fuzz` (WSL kali has nightly and cargo-fuzz; run 60 s on the seeds). Tests per §8.3 (a split at every record position, a delete that empties the first and last leaf, root growth and collapse, index key = first child key; a cancel leaves the image byte-equal except the data blocks). The `atlas-hfs::order` comparator is the classic key order for the catalog.
