# X9 lane C progress (HFS and HFS+ writing)

## Setup (C1, 2026-11-26)

- App worktree: `.worktrees/x9-c` on `x9-c-write`, from `dev` at `a89b260`.
- Crate worktrees: all 20 atlas crates have `X:/Documents/Coding/Projects/Libraries/Rust/x9/<crate>` on branch `x9-write` from `main` (every crate at "Version 26.0.2-a"). Lane C edits only these. At the end of each C unit: commit in each changed crate's `x9-write`, then `git -C X:/Documents/Coding/Projects/Libraries/Rust/<crate> merge --ff-only x9-write`.
- Lane C's `Cargo.toml` (uncommitted, **never staged**): every `atlas-*` path points at `.../Libraries/Rust/x9/<crate>`, and every `version = "0.1"` is `"26.0.2-a"`. `cargo check -p disk-atlas-lib` builds with it (6 min cold).
- **For lanes A and B:** the committed `Cargo.toml` on `dev` says `version = "0.1"` for the atlas path dependencies, but the crates are `26.0.2-a`, so cargo does not resolve ("if you are looking for the prerelease package it needs to be specified explicitly"). Change the versions to `"26.0.2-a"` locally (keep the original paths) and do not stage it.
- Outside checker: WSL `kali-linux` has `hfsprogs 540.1` (`fsck.hfs`, `fsck.hfsplus`, `mkfs.hfs -h`, `mkfs.hfsplus [-J] [-s]`). Results and the HFSX quirk: design §8.2. No stop-and-ask needed.

## Unsafe asks reviewed

- C1: no `lane-a.md` or `lane-b.md` yet, so nothing to review.

## Units

- **C1 done (2026-11-26):** `design/x9-hfs-write.md`. No code. Flagged for Julian: the elevated helper gains a bounded write path (design §7).
- Next: **C2** (interface, allocator, B-tree writer, classic order table, fork writer core), `opus-engineer` builds, lead reviews.
