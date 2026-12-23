#!/bin/bash
# Disk Atlas Y5 N4: run inside tools/y5/hfs-kernel.sh (rw): the Linux driver fills a volume that
# mkfs.hfsplus or mkfs.hfs just made, so our writers start from content another system wrote:
# a catalog with index nodes, fragmented files (overflow extents), holes in the free space,
# and on HFS+ hard links, symbolic links, attributes, Unicode and 255-unit names.
set -eu
FS="$(cat "$OUT/fstype")"
ROOT="$MNT/Native"
mkdir -p "$ROOT/deep/a/b/c/d/e/f/g/h" "$ROOT/many" "$ROOT/edit" "$ROOT/frag" "$ROOT/names"

# Content is a function of the name, so anything that reads it back can judge it.
fill() { # fill <path> <bytes>
    seq -f "${1##*/} line %g of the fill" 1 $(($2 / 24 + 2)) | head -c "$2" > "$1"
}

MANY=1500
[ "$FS" = hfs ] && MANY=700
for i in $(seq -w 1 "$MANY"); do fill "$ROOT/many/file $i.txt" 300; done
echo "deep" > "$ROOT/deep/a/b/c/d/e/f/g/h/bottom.txt"

fill "$ROOT/edit/grow.bin" 70000
fill "$ROOT/edit/shrink.bin" 200000
fill "$ROOT/edit/keep.txt" 1234
: > "$ROOT/edit/empty"
touch -d @1600000000 "$ROOT/edit/keep.txt"

# Two files grown in turns, synced each step: both get many extents.
for i in $(seq 1 60); do
    head -c 8192 /dev/zero | tr '\0' a >> "$ROOT/frag/a.bin"
    head -c 8192 /dev/zero | tr '\0' b >> "$ROOT/frag/b.bin"
    sync
done
# Holes in the free space.
for i in $(seq -w 1 200); do fill "$ROOT/frag/h$i" 12000; done
sync
for i in $(seq -w 1 2 199); do rm "$ROOT/frag/h$i"; done

if [ "$FS" = hfsplus ]; then
    for n in "café" "e$(printf '\xcc\x81') decomposed" "ẞ and ß" "ﬁ ligature" "日本語のファイル" "emoji 😀 name" \
        "x.y.z" ".hidden" "~tilde" "tab	name" "trailing space " "back\\slash" "semi;colon"; do
        echo "$n" > "$ROOT/names/$n"
    done
    echo long > "$ROOT/names/$(printf 'n%.0s' $(seq 1 255))"
    ln "$ROOT/edit/keep.txt" "$ROOT/edit/keep-link.txt"
    ln "$ROOT/edit/grow.bin" "$ROOT/names/grow-link.bin"
    ln "$ROOT/edit/keep.txt" "$ROOT/names/keep-third.txt"
    ln -s ../edit/keep.txt "$ROOT/names/symlink"
    setfattr -n user.note -v "made by linux" "$ROOT/edit/keep.txt"
    setfattr -n user.big -v "$(head -c 2000 /dev/zero | tr '\0' x)" "$ROOT/edit/shrink.bin" || true
    echo "attributes" >> "$OUT/made"
else
    for n in "plain" "with space" "UPPER.TXT" "a'b" "x.y.z" ".hidden" "~tilde" "abcdefghijklmnopqrstuvwxyz01234"; do
        echo "$n" > "$ROOT/names/$n"
    done
fi
sync
