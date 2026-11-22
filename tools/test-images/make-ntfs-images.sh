#!/usr/bin/env bash
# Disk Atlas X4 F2: real NTFS images for the NTFS reader, made by mkntfs and populated through ntfs-3g.
# Run as root inside Kali WSL (needs ntfs-3g, /dev/fuse):
#   wsl -d kali-linux -u root -- bash tools/test-images/make-ntfs-images.sh tools/test-images/out
# Output stays out of git. Every image holds the same tree (see `populate`):
#   hello.txt (resident), café-ünïcode.txt, empty.txt, docs/random.bin (3 MB, non-resident),
#   docs/text.txt (2 MB), docs/sparse.bin (sparse, holes at both ends), docs/frag.bin (fragmented),
#   docs/deep/nested.txt, many/f0000.txt .. f2999.txt (forces $INDEX_ALLOCATION), long/<250-char name>.
set -eu
dest="${1:-./out}"; mkdir -p "$dest"; dest="$(cd "$dest" && pwd)"
work="$(mktemp -d)"; mnt="$work/mnt"; mkdir -p "$mnt"
trap 'umount "$mnt" 2>/dev/null || true; rm -rf "$work"' EXIT

populate() {
  cd "$mnt"
  echo "hello from disk atlas" > hello.txt
  echo uni > "café-ünïcode.txt"; : > empty.txt
  mkdir -p docs/deep many long
  head -c 3000000 /dev/urandom > docs/random.bin
  yes "compressible line of text" | head -c 2000000 > docs/text.txt
  echo nested > docs/deep/nested.txt
  # sparse: 1 MB hole, 4 KB of data, 1 MB hole
  truncate -s 2100000 docs/sparse.bin; printf 'sparse-data-marker' | dd of=docs/sparse.bin bs=1 seek=1048576 conv=notrunc status=none
  # fragmented: grow two files in turns so the clusters interleave
  for i in $(seq 1 40); do
    head -c 40000 /dev/urandom >> docs/frag.bin; head -c 40000 /dev/urandom >> docs/frag2.bin
  done
  for i in $(seq 0 2999); do printf 'f%04d\n' "$i" > "many/f$(printf %04d "$i").txt"; done
  : > "long/$(printf 'n%.0s' $(seq 1 250)).txt"
  # ground truth for the reader's tests: sha256 of every file as ntfs-3g reads it
  sha256sum hello.txt docs/random.bin docs/text.txt docs/sparse.bin docs/frag.bin docs/frag2.bin docs/deep/nested.txt > "$work/$cur.sha256"   # random files differ per image, so one manifest per image
  cd /
}

make() { # name size cluster-size sector-size
  local img="$work/$1"; cur="$1"
  truncate -s "$2" "$img"
  mkntfs -F -Q -L "AtlasTest" -c "$3" -s "$4" "$img" >/dev/null 2>&1
  ntfs-3g -o rw "$img" "$mnt"; populate; umount "$mnt"; echo "made $1"
}
make ntfs-4k.img   128M 4096 512
make ntfs-512c.img 128M 512  512      # 512-byte clusters: runs and indexes at their smallest
make ntfs-4kn.img  128M 4096 4096     # 4Kn sectors: MFT record 1 KiB < sector
cp --sparse=always "$work"/*.img "$dest"/; cp "$work"/*.sha256 "$dest"/; echo "copied to $dest"
