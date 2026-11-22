#!/usr/bin/env bash
# Disk Atlas X4 F3: a real NTFS image with LZNT1-compressed files, written by ntfs-3g (mount option `compression`).
# Run as root inside Kali WSL:
#   wsl -d kali-linux -u root -- bash tools/test-images/make-ntfs-compressed.sh tools/test-images/out
# Holds cz/text.txt (2 MB, compresses well), cz/mixed.bin (text, random, text), cz/random.bin (incompressible, stored raw),
# cz/small.txt (under one unit) and plain.txt (not compressed), plus ntfs-compressed.img.sha256.
set -eu
dest="${1:-./out}"; mkdir -p "$dest"; dest="$(cd "$dest" && pwd)"
work="$(mktemp -d)"; mnt="$work/mnt"; mkdir -p "$mnt"
trap 'umount "$mnt" 2>/dev/null || true; rm -rf "$work"' EXIT
img="$work/ntfs-compressed.img"
truncate -s 64M "$img"
mkntfs -F -Q -L "AtlasZ" -c 4096 "$img" >/dev/null 2>&1
ntfs-3g -o rw,compression "$img" "$mnt"
cd "$mnt"
mkdir cz
setfattr -h -v 0x00000800 -n system.ntfs_attrib_be cz   # new files in cz inherit "compressed"
yes "compressible line of text for LZNT1" | head -c 2000000 > cz/text.txt
{ yes "first part" | head -c 300000; head -c 200000 /dev/urandom; yes "last part" | head -c 300000; } > cz/mixed.bin
head -c 500000 /dev/urandom > cz/random.bin
echo "a small compressed file" > cz/small.txt
yes "plain" | head -c 100000 > plain.txt
sha256sum cz/text.txt cz/mixed.bin cz/random.bin cz/small.txt plain.txt > "$work/ntfs-compressed.img.sha256"
cd /; umount "$mnt"
cp --sparse=always "$img" "$dest"/; cp "$work/ntfs-compressed.img.sha256" "$dest"/
echo "made ntfs-compressed.img"
