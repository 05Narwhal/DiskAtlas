#!/bin/bash
# F2: blank FAT images from mkfs.fat for the writer's outside checks.
#   f2-make.sh <dir>     makes f2-fat12.img, f2-fat16.img, f2-fat32.img (and a 4 KiB-cluster FAT32) in <dir>
# Run as root in WSL: wsl -d kali-linux -u root --exec bash <repo>/tools/y4/f2-make.sh /mnt/x/disk-atlas-testing/y4-f/f2
set -euo pipefail
D=${1:?directory}
mkdir -p "$D"
rm -f "$D"/f2-*.img "$D"/f2-*.expect.json
mk() { # name size_MiB mkfs-args...
    local n=$1 s=$2; shift 2
    truncate -s "${s}M" "$D/f2-$n.img"
    mkfs.fat -n ATLAS "$@" "$D/f2-$n.img" >/dev/null
}
mk fat12 8 -F 12
mk fat16 64 -F 16
mk fat32 128 -F 32
echo "made: $(ls "$D"/f2-*.img | tr '\n' ' ')"
