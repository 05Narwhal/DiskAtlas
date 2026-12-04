#!/bin/bash
# F3: blank exFAT images from mkfs.exfat for the writer's outside checks.
#   f3-make.sh <dir>   makes f3-exfat-4k.img (64 MiB), f3-exfat-32k.img (128 MiB), f3-exfat-128k.img (256 MiB)
#                      in <dir>, and the small cuts/cut-exfat-*.img of the ignored test outside_cuts
# Run as root in WSL: wsl -d kali-linux -u root --exec bash <repo>/tools/y4/f3-make.sh /mnt/x/disk-atlas-testing/y4-f/f3
set -euo pipefail
D=${1:?directory}
mkdir -p "$D"
rm -f "$D"/f3-*.img "$D"/f3-*.expect.json
rm -rf "$D/cuts"; mkdir -p "$D/cuts"
mk() { # path size_MiB cluster_bytes
    truncate -s "${2}M" "$1"
    mkfs.exfat -L ATLAS -c "$3" "$1" >/dev/null
}
mk "$D/f3-exfat-4k.img" 64 4096
mk "$D/f3-exfat-32k.img" 128 32768
mk "$D/f3-exfat-128k.img" 256 131072
mk "$D/cuts/cut-exfat-4k.img" 16 4096
mk "$D/cuts/cut-exfat-32k.img" 32 32768
echo "made: $(ls "$D"/f3-*.img | tr '\n' ' ')"
