#!/usr/bin/env bash
# Disk Atlas X4 F1: VHD, VHDX, VMDK and VDI images made with qemu-img, each holding one FAT32 volume.
#   wsl -d kali-linux -u root -- bash tools/test-images/make-vm-images.sh tools/test-images/out
set -eu
dest="${1:-./out}"; mkdir -p "$dest"; dest="$(cd "$dest" && pwd)"
work="$(mktemp -d)"; trap 'umount "$work/m" 2>/dev/null || true; rm -rf "$work"' EXIT
mkdir -p "$work/m"; raw="$work/base.raw"
truncate -s 128M "$raw"; mkfs.vfat -F 32 -n ATLASTEST "$raw" >/dev/null
mount -o loop "$raw" "$work/m"
echo "hello from disk atlas" > "$work/m/hello.txt"; mkdir -p "$work/m/docs"
head -c 3000000 /dev/urandom > "$work/m/docs/random.bin"; yes "compressible line" | head -c 2000000 > "$work/m/docs/text.txt"
umount "$work/m"
conv() { qemu-img convert -f raw -O "$2" ${3:+-o "$3"} "$raw" "$dest/$1" && echo "made $1"; }
conv fat32-vhd-dynamic.vhd vpc subformat=dynamic
conv fat32-vhd-fixed.vhd vpc subformat=fixed,force_size
conv fat32-vhdx.vhdx vhdx
conv fat32-vmdk-sparse.vmdk vmdk subformat=monolithicSparse
conv fat32-vmdk-stream.vmdk vmdk subformat=streamOptimized
conv fat32-vdi.vdi vdi
