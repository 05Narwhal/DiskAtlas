#!/bin/bash
# Disk Atlas Y5 N4: run inside tools/y5/hfs-kernel.sh (rw) on a volume our writer changed: the
# Linux driver goes on writing to it (inserts, renames and deletes in our B-trees), and fsck
# judges the result. A tree our writer left subtly wrong breaks here or in fsck.
set -eu
FS="$(cat "$OUT/fstype")"
cd "$MNT/Native"
# The attribute the populate script set stays after our writer overwrote the file.
[ "$FS" = hfs ] || [ "$(getfattr -n user.big --only-values edit/shrink.bin | wc -c)" = 2000 ]
mkdir churn
for i in $(seq -w 1 600); do seq -f "churn $i %g" 1 20 > "churn/c$i"; done
for f in ours/*; do
    case "$f" in *[13579].bin) rm -- "$f" ;; esac
done
i=0
for f in churn/c*; do
    i=$((i + 1))
    case $((i % 3)) in
        0) rm -- "$f" ;;
        1) mv -- "$f" "$f.moved" ;;
    esac
done
[ "$FS" = hfs ] || mv many many-renamed
seq 1 2000 >> ours/big.bin
sync
