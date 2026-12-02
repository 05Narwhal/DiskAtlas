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
