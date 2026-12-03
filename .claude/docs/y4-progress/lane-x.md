# Y4 lane X: XFS, UDF, F2FS

## X0: measurements (2026-12-02), done

No code. Measurements are in `../design/y4-writers.md` "Changes during build" (the "Lane X, unit X0" block); scripts, images and dumps in `X:\disk-atlas-testing\y4-x\` (`README.md` there; about 7 GB, delete after X8).

Julian's answers:
- e12022047390b4: XFS parent pointers and exchange-range (both on by default in mkfs.xfs 7.2.0) are **written** (X2/X3).
- e1202205201946: UDF 2.50 rewritable references are Windows `format`; 2.60 is covered only by mkudffs write-once images (X7).

For the next units:
- **X1/X2/X3**: reference images `xfs\{default,reflink0,rmapbt0,finobt0,sect4k,d}.img`. Parent pointers belong to X2 (the attribute and its hash, to be measured) and to every create, rename, link and remove in X3; the `exchange` bit is accepted, nothing logs an exchange. No wrapped AGFL exists in the references.
- **X4**: references `udf\hd-1.02.img`, `hd-2.01.img`, `udf-win\udf-{1.02..2.50}.vhd` (partition at LBA 128). `udfdesc.py` lists descriptors.
- **X6/X8**: the WSL kernel cannot mount compressed or casefold F2FS; use `qemu-run.sh` (Kali kernel 7.2.15, set up in `/root/y4-x/kernel`). Compressed references: `f2fs\q-{lzo,lz4,zstd,lzo-rle}.img` (inode 7 = `/cdir/child`).
- Installed as root in WSL by X0: `busybox-static` (replaces `busybox`; qemu was already there).

X1 starts after F1 is on `dev` (it was not at the end of X0).

**Open.**
- unverified: the XFS parent-pointer attribute's hash and its leaf and node placement are not measured -> X2
- missing: no wrapped-AGFL reference image (section 6.1 prints) -> X1
- unverified: the F2FS kernel check runs in QEMU, not WSL (asked, e1202205944c2a) -> X6

## X1: XFS space (2026-12-03), done

`atlas-xfs` `src/write/` (crate-private until X3): AG headers (AGF, AGFL with its wrap, AGI checked), the bnobt, cntbt, rmapbt (overlapping) and refcountbt with splits, merges and redistribution, free-list refill and trim, allocate / free / share across AGs with reflink counts, busy extents, superblock free count, the writer's own space check. Merged into the crate's `main` (also a separate commit for the pending 26.0.3-a bump). Nothing in the app changed.

Went ahead of F1: no piece of F1 is used.

Checks: 24 crate tests on kernel-made fixtures (every node's keys compared, byte round trip, random use that returns to the start, a short last AG, hostile damage with checksums put right); clippy on the library without features (the rule 2 lints: `cargo clippy --lib -- -D warnings`; `--all-features` turns them off) and with all targets; outside, `tools/y4/check-linux.sh xfs` and `xfs_repair -n` plus a kernel mount, read back and kernel churn on nine images, and on five images left with two-level trees and a wrapped free list the kernel's own churn and 300 range lookups (details and the accepted messages: design "Changes during build", lane X unit X1). Scripts: `X:\disk-atlas-testing\y4-x\x1-{outside,hold,hold-kernel,more,short}.sh`, `x1-fsmap.py`; images under `x1\` are made by copying a reference (or `x1-more.sh`, `x1-short.sh`) and running the `stress_an_image` test on it (`XFS_STRESS_IMAGE`, `XFS_STRESS_HOLD`, `XFS_STRESS_LAST_AG`).

Carried from X0: the wrapped-AGFL reference is done (`xfs\churn.img`, `measure-xfs4-agfl.sh`, crate fixture `w_churn`).

Julian's answer e1202205944c2a: "Use the QEMU kernel" (X6, X8: `qemu-run.sh`).

For the next units:
- **X2**: `Space::{allocate, free, share, shared}` take packed block numbers, an owner and a file offset with `OFF_ATTR` / `OFF_BMBT` / `OFF_UNWRITTEN` (`write/shapes.rs`). The AGI is only checked; inode trees are X2's, and the generic B+tree (`write/btree.rs`, `Shape`) takes per-AG trees with 56 byte headers (inobt and finobt fit; BMBT has long headers and does not).
- **X3**: new metadata may land on blocks freed earlier in the same transaction (the free list refill and the refcount tree's blocks ignore `Busy`; only file data keeps off them). That is safe only if metadata is written in place strictly after the commit record is durable: do not reorder that to save log space.
- **X3**: `Space::write_back` is the placeholder for the logged commit: `Buffers::dirty` gives old and new bytes, `Buffers::stale` the blocks needing a cancel record; set the LSNs; call `sync_super` at close; a failed operation must `discard`. `Space::check` returns strings: map them to F1's `CheckReport`. The fuzz target `xfs_write` must reach `write/`.

**Open.**
- unverified: crash cuts of the space operations; there is no log yet and `write_back` writes in place -> X3
- unverified: no fuzz run over the writer's parsers (the `xfs_write` target is X3's) -> X3
- unverified: no volume the writer filled up to its per-AG reserve has been mounted by the kernel -> X3
- missing: writing volumes the writer refuses at open though the design does not name them (quotas on, a realtime section, an external log): X3 writes them or keeps the refusals with Julian's yes (ask.ps1 -Kind decide) -> X3

## X2: XFS inodes and names (2026-12-03), done

The names layer in `atlas-xfs` `src/write/` (crate-private until X3): name and parent-pointer hashes, inode chunks (dense and sparse) with the inobt and finobt, v3 inode records, data forks in local, extent-list and BMBT form, folders in short, block, leaf and node form with their hash index, attributes in short and leaf form with remote values, parent pointers on every name, long symbolic links, and make, link, rename, move and remove of names. Merged into the crate's `main` (the unit's commits are `Y4 X2: …`; the last one, `f9943d2`, moves attribute values out to remote blocks when together they overflow a leaf). Nothing in the app changed. The session before this one ended without a hand-off: it had committed everything except that last change; this session finished and tested it, re-ran every outside check with the current code and wrote the notes. No trailer in any commit.

Checks: 35 crate tests (hostile folder, attribute and inode blocks, refusals, trees of every form on three fixtures, a fragmented volume); clippy `--lib` with no features and with all targets and features, `fmt --check`, clean; outside, 11 images (`x2\x2-make.sh`, `x2-outside.sh`): `check-linux.sh xfs`, kernel mount with every reference file equal and the engine's tree equal to the manifest, kernel churn and full removal, `xfs_repair -n` clean after each (22 of 22). Details and the measured parent-pointer hash and placement: design "Changes during build", lane X unit X2.

Carried from X0: the parent-pointer hash and placement are measured and checked outside (done): the hash is `name_hash ^ low32(parent) ^ high32(parent)`; shortform up to about 10 links, one leaf to about 110, node form beyond (refused on write, as §6.3 allows). `xfs_db parent` equals the kernel's names for the engine's 31- and 101-link files, and `xfs_repair -n` rejects a damaged pointer by its hash.

For the next units:
- **X3**: first unit to rebase on F1 (`CheckReport`, `FileSystemWrite`, the row in `writable.rs`). Operations needed by the trait that `names.rs` already has: make file/folder/symlink, link, move, remove; set_mode/owner/times and xattr calls go through `attr.rs` (`set_attr`, `remove_attr`). Metadata only changes in memory until `write_back`; the log (X3) must wrap it as the notes of X1 say.
- **X3**: refusals to write or to keep with Julian's yes (`ask.ps1 -Kind decide`): a folder block in pieces, realtime, quotas on, external log. The node-form attribute fork (about 110 hard links on one file) stays refused: §6.3 allows it.
- **X3**: no crash cut exists for X2's operations (no log yet); X3 owns every crash cut.

**Open.**
- unverified: crash cuts of the names operations (no log yet; `write_back` writes in place) -> X3
- unverified: no fuzz run over the names parsers (`xfs_write` target) -> X3
- unverified: no volume filled to its per-AG reserve and then worked on has been mounted by the kernel -> X3
- missing: refusals not named by the design (a folder block in pieces, realtime, quotas on, external log): X3 writes them or keeps them with Julian's yes -> X3
