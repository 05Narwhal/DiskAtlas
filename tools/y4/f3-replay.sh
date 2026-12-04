#!/bin/bash
# F3: the documented replay of the crash-cut images: fsck.exfat -y on a copy of each, into <dir>/cuts-replayed.
#   wsl -d kali-linux -u root --exec bash <repo>/tools/y4/f3-replay.sh /mnt/x/disk-atlas-testing/y4-f/f3
set -euo pipefail
D=${1:?directory}
mkdir -p "$D/cuts-replayed"; rm -f "$D"/cuts-replayed/*.img
for f in "$D"/cuts/cut-exfat-*-*.img; do
    n=$(basename "$f")
    cp --sparse=always "$f" "$D/cuts-replayed/$n"
    fsck.exfat -y "$D/cuts-replayed/$n" >/dev/null 2>&1 || [ $? -le 1 ] || { echo "fsck.exfat -y exit $? on $n"; exit 1; }
done
echo "replayed: $(ls "$D"/cuts-replayed/*.img | wc -l) images"
