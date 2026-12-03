#!/bin/bash
# F2: blank FAT images from mkfs.fat for the writer's outside checks.
#   f2-make.sh <dir>     makes f2-fat12.img, f2-fat16.img, f2-fat32.img in <dir>, and in <dir>/cuts the
#                        small cut-fat12.img, cut-fat16.img, cut-fat32.img of the ignored test outside_cuts
# Run as root in WSL: wsl -d kali-linux -u root --exec bash <repo>/tools/y4/f2-make.sh /mnt/x/disk-atlas-testing/y4-f/f2
set -euo pipefail
D=${1:?directory}
mkdir -p "$D"
rm -f "$D"/f2-*.img "$D"/f2-*.expect.json
rm -rf "$D/cuts"; mkdir -p "$D/cuts"
mk() { # name size_MiB mkfs-args...
    local n=$1 s=$2; shift 2
    truncate -s "${s}M" "$D/f2-$n.img"
    mkfs.fat -n ATLAS "$@" "$D/f2-$n.img" >/dev/null
}
mk fat12 8 -F 12
mk fat16 64 -F 16
mk fat32 128 -F 32
# One sector per cluster keeps FAT32 small.
cut() { local n=$1 s=$2; shift 2; truncate -s "${s}M" "$D/cuts/cut-$n.img"; mkfs.fat -n ATLAS "$@" "$D/cuts/cut-$n.img" >/dev/null; }
cut fat12 4 -F 12
cut fat16 16 -F 16
cut fat32 40 -F 32 -s 1
echo "made: $(ls "$D"/f2-*.img | tr '\n' ' ')"
