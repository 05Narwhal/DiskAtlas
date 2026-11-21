#!/usr/bin/env bash
# Disk Atlas X4 F1: real images for the XFS, Btrfs and LUKS readers, made with the real tools.
# Run as root inside Kali WSL (needs cryptsetup for the LUKS images):
#   wsl -d kali-linux -u root -- bash tools/test-images/make-linux-images.sh tools/test-images/out
# Output stays out of git. LUKS password for every image: atlas-test.
# Files are populated by the mkfs tools themselves (no mount: the WSL kernel has no btrfs and
# refuses XFS v4), so the images are what mkfs.xfs, mkfs.btrfs and mke2fs write.
set -eu   # no pipefail: `yes | head` ends in SIGPIPE by design
dest="${1:-./out}"; mkdir -p "$dest"; dest="$(cd "$dest" && pwd)"
work="$(mktemp -d)"; out="$work/out"; mkdir -p "$out"   # build on the Linux filesystem, copy at the end
trap 'cryptsetup close da_test 2>/dev/null || true; rm -rf "$work"' EXIT
src="$work/src"; mkdir -p "$src/docs/deep"
echo "hello from disk atlas" > "$src/hello.txt"
head -c 3000000 /dev/urandom > "$src/docs/random.bin"
yes "compressible line of text" | head -c 2000000 > "$src/docs/text.txt"
echo nested > "$src/docs/deep/nested.txt"; echo uni > "$src/café-ünïcode.txt"
mkfs.xfs -V >/dev/null
xfs() { # name crc extra-size
  truncate -s 300M "$out/$1"; mkfs.xfs -q -f -m crc="$2" -p "$src" "$out/$1"; echo "made $1"; }
xfs xfs-v4.img 0; xfs xfs-v5.img 1
btrfs() { # name algo
  truncate -s 300M "$out/$1"; mkfs.btrfs -q -f --rootdir "$src" --compress "$2" "$out/$1"; echo "made $1"; }
btrfs btrfs-zstd.img zstd; btrfs btrfs-zlib.img zlib; btrfs btrfs-plain.img no
luks() { # name type fs [pbkdf options]
  local img="$out/$1" type="$2" fs="$3"; shift 3
  truncate -s 400M "$img"   # XFS needs 300 MB
  printf atlas-test | cryptsetup luksFormat --type "$type" ${@+"$@"} --batch-mode "$img" -
  printf atlas-test | cryptsetup open "$img" da_test -
  if [ "$fs" = ext4 ]; then mke2fs -q -t ext4 -d "$src" /dev/mapper/da_test
  else mkfs.xfs -q -f -p "$src" /dev/mapper/da_test; fi
  cryptsetup close da_test; echo "made $img"
}
luks luks1-ext4.img luks1 ext4
luks luks2-argon2id-ext4.img luks2 ext4 --pbkdf argon2id
luks luks2-argon2id-xfs.img luks2 xfs --pbkdf argon2id
cp --sparse=always "$out"/*.img "$dest"/; echo "copied to $dest"
