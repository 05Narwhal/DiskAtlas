#!/bin/bash
# Disk Atlas Y5 A2: the differential harness. Native tools make the images, archives and disk
# layouts; Disk Atlas reads them back; the two are compared tree by tree, metadata and content
# hash (atlas_check --manifest --read-data against a manifest of the folder the native tool
# was given). The tools are other people's code, so a misreading shared by our writer and our
# reader cannot hide here. Nothing in this script writes to a real disk or needs root: every
# image is a file, nothing is mounted.
#
#   wsl -d kali-linux -u julian --exec bash <repo>/tools/y5/diff-check.sh <outdir> <atlas_check> [cases...]
#
# <atlas_check> is the built example (cargo build -p disk-atlas-lib --example atlas_check): a Linux
# binary, or the Windows .exe reached through WSL interop (paths are converted with wslpath).
# <outdir> holds the images, manifests, logs and summary.txt: keep it under
# X:\disk-atlas-testing\y5-a, never in the repository (use /mnt/x/... INSIDE wsl only).
#
# Cases (default: all):
#   disk images read by Disk Atlas that A carries (A2):
#     squashfs squashfs-hardlinks cramfs iso-rr iso-plain
#     qcow2 vhd-fixed vhd-dynamic vmdk vmdk-stream vdi      a FAT32 volume inside each container
#   archives (read as a folder tree):
#     zip 7z tar targz tarxz cpio
#   partition maps (a FAT volume inside a partition):
#     mbr gpt
# The formats with a writer and a Linux tool (ext, FAT, exFAT, UDF, HFS+) are in
# tools/conformance/linux-images.sh and tools/y4/check-linux.sh (their release rows).
#
# The summary line per case is `PASS`, `FAIL (exit N)` or `SKIP (tool missing)`; the log of a
# failing case names every difference. Exit status 1 when any case failed.
#
# Tools: mksquashfs, mkfs.cramfs, genisoimage, qemu-img, zip, 7z, tar, xz, cpio, sfdisk, sgdisk,
# mkfs.vfat, mtools, openssl, GNU coreutils.

set -u
export TZ=UTC

OUT="${1:?usage: diff-check.sh <outdir> <atlas_check> [cases...]}"
CHECK="${2:?usage: diff-check.sh <outdir> <atlas_check> [cases...]}"
shift 2
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CONF="$HERE/../conformance"
ALL="squashfs squashfs-hardlinks cramfs iso-rr iso-plain qcow2 vhd-fixed vhd-dynamic vmdk vmdk-stream vdi zip 7z tar targz tarxz cpio mbr gpt"
CASES="${*:-$ALL}"

# A manifest column left blank is one the format does not store: atlas_check does not compare it
# (an archive without owners reports 0). WSLENV carries the variable to a Windows .exe.
export DISK_ATLAS_CHECK_UNSTORED=1
export WSLENV="${WSLENV:+$WSLENV:}DISK_ATLAS_CHECK_UNSTORED"

mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
TREE="$OUT/tree"
TREE_LINKS="$OUT/tree-links"
[ -d "$TREE" ] || "$CONF/make-tree.sh" "$TREE"
[ -d "$TREE_LINKS" ] || "$CONF/make-tree.sh" "$TREE_LINKS" --links

case "$CHECK" in
    *.exe) winpath() { wslpath -w "$1"; } ;;
    *) winpath() { echo "$1"; } ;;
esac

need() { for t in "$@"; do command -v "$t" > /dev/null 2>&1 || { MISSING="$t"; return 1; }; done; }
blank() { dd if=/dev/zero of="$1" bs=1M count="$2" status=none; }

# Each make_<case> <artifact> sets TREE_USED (the folder the native tool was given) and BLANK (the
# manifest columns the format does not store), and writes the artifact.
make_squashfs() { need mksquashfs || return 77; TREE_USED="$TREE_LINKS"; BLANK=""
    mksquashfs "$TREE_USED" "$1" -quiet -no-progress -noappend > /dev/null; }
# SquashFS with hard links: mksquashfs writes a file with several names as an extended inode (which
# stores the link count), a lone file as a basic one (which does not: `-` = no count is known).
# atlas_check --link-counts compares FileSystem::link_count with what ln made (Y5 A6).
make_squashfs_hardlinks() { need mksquashfs rsync || return 77; TREE_USED="$OUT/tree-hardlinks"; BLANK=""
    if [ ! -d "$TREE_USED" ]; then
        rsync -a "$TREE_LINKS/" "$TREE_USED/"
        printf 'shared content\n' > "$TREE_USED/hl-a.txt"
        ln "$TREE_USED/hl-a.txt" "$TREE_USED/hl-b.txt"
        mkdir -p "$TREE_USED/hl-dir"
        ln "$TREE_USED/hl-a.txt" "$TREE_USED/hl-dir/hl-c.txt"
        printf 'alone\n' > "$TREE_USED/hl-alone.txt"
        printf 'pair\n' > "$TREE_USED/hl-pair-1.txt"
        ln "$TREE_USED/hl-pair-1.txt" "$TREE_USED/hl-pair-2.txt"
    fi
    LINK_COUNTS="$OUT/squashfs-hardlinks.counts"
    printf '%s\t%s\n' hl-a.txt 3 hl-b.txt 3 hl-dir/hl-c.txt 3 hl-pair-1.txt 2 hl-pair-2.txt 2 hl-alone.txt - > "$LINK_COUNTS"
    mksquashfs "$TREE_USED" "$1" -quiet -no-progress -noappend > /dev/null; }
make_cramfs() { need mkfs.cramfs rsync || return 77; TREE_USED="$OUT/tree-cramfs"; BLANK="mtime,gid"
    # cramfs keeps no times and the gid in 8 bits, and a file over 16 MiB does not fit it.
    [ -d "$TREE_USED" ] || rsync -a --exclude 'big-32m.bin' "$TREE/" "$TREE_USED/"
    mkfs.cramfs "$TREE_USED" "$1" > /dev/null; }
make_iso_rr() { need genisoimage || return 77; TREE_USED="$TREE_LINKS"; BLANK=""
    genisoimage -quiet -R -J -joliet-long -V ATLASISO -o "$1" "$TREE_USED"; }
make_iso_plain() { need genisoimage rsync || return 77; TREE_USED="$OUT/tree-joliet"; BLANK="mode,uid,gid"
    # Joliet cannot hold a ';' in a name, a name over 103 characters or a path deeper than 8
    # folders: genisoimage renames or drops them, which is the tool's limit, not an engine fault.
    [ -d "$TREE_USED" ] || rsync -a --exclude 'a, b; c*' --exclude 'nnnnnnnnnn*' --exclude 'deep' "$TREE/" "$TREE_USED/"
    # Joliet and no Rock Ridge: what a Windows-made ISO looks like (the plain ISO names are
    # 8.3 uppercase, which no folder tree survives).
    genisoimage -quiet -J -joliet-long -V ATLASISO -o "$1" "$TREE_USED"; }

# A FAT32 volume in a raw file, then the container made from it.
fat_raw() { # fat_raw <raw>
    need mkfs.vfat mcopy || return 77
    TREE_USED="$TREE"; BLANK="mode,uid,gid"
    blank "$1" 96
    mkfs.vfat -F 32 -n ATLASFAT "$1" > /dev/null
    (cd "$TREE_USED" && mcopy -s -p -m -Q -i "$1" ./* ./.hidden-file ./.hidden-folder ::)
}
container() { # container <artifact> <qemu-img -O format> [-o options]
    need qemu-img || return 77
    local art="$1" fmt="$2"
    shift 2
    local raw="$art.raw"
    fat_raw "$raw" || return $?
    qemu-img convert -f raw -O "$fmt" "$@" "$raw" "$art" && rm -f "$raw"
}
make_qcow2() { container "$1" qcow2; }
make_vhd_fixed() { container "$1" vpc -o subformat=fixed; }
make_vhd_dynamic() { container "$1" vpc -o subformat=dynamic; }
make_vmdk() { container "$1" vmdk -o subformat=monolithicSparse; }
make_vmdk_stream() { container "$1" vmdk -o subformat=streamOptimized; }
make_vdi() { container "$1" vdi; }

make_zip() { need zip || return 77; TREE_USED="$TREE"; BLANK="mode,uid,gid"
    (cd "$TREE_USED" && zip -q -r -y -X "$1" .); }
make_7z() { need 7z || return 77; TREE_USED="$TREE"; BLANK="mode,uid,gid"
    (cd "$TREE_USED" && 7z a -t7z -bd -y "$1" . > /dev/null); }
make_tar() { need tar || return 77; TREE_USED="$TREE_LINKS"; BLANK=""
    tar --format=pax -C "$TREE_USED" -cf "$1" .; }
make_targz() { need tar gzip || return 77; TREE_USED="$TREE_LINKS"; BLANK=""
    tar --format=pax -C "$TREE_USED" -czf "$1" .; }
make_tarxz() { need tar xz || return 77; TREE_USED="$TREE_LINKS"; BLANK=""
    tar --format=pax -C "$TREE_USED" -cJf "$1" .; }
make_cpio() { need cpio find || return 77; TREE_USED="$TREE_LINKS"; BLANK=""
    (cd "$TREE_USED" && find . | cpio -o -H newc --quiet > "$1"); }

# A partition map with one FAT32 volume at 1 MiB.
partitioned() { # partitioned <artifact> <mbr|gpt>
    need mkfs.vfat mcopy || return 77
    local art="$1" scheme="$2" off=$((2048 * 512))
    TREE_USED="$TREE"; BLANK="mode,uid,gid"
    blank "$art" 128
    if [ "$scheme" = mbr ]; then
        need sfdisk || return 77
        printf 'label: dos\nstart=2048, size=200000, type=c\n' | sfdisk -q "$art" > /dev/null
    else
        need sgdisk || return 77
        sgdisk -n 1:2048:202047 -t 1:0700 -c 1:ATLAS "$art" > /dev/null
        sgdisk -p "$art" | grep -q ATLAS || return 1
    fi
    mkfs.vfat -F 32 -n ATLASFAT --offset 2048 "$art" 100000 > /dev/null
    (cd "$TREE_USED" && mcopy -s -p -m -Q -i "$art@@$off" ./* ./.hidden-file ./.hidden-folder ::)
}
make_mbr() { partitioned "$1" mbr; }
make_gpt() { partitioned "$1" gpt; }

SUMMARY="$OUT/summary.txt"
: > "$SUMMARY"
FAILED=0
for c in $CASES; do
    art="$OUT/$c.img"
    log="$OUT/$c.log"
    manifest="$OUT/$c.manifest"
    rm -f "$art" "$art.raw"
    fn="make_${c//-/_}"
    if ! declare -F "$fn" > /dev/null; then
        echo "$c: unknown case" | tee -a "$SUMMARY"
        FAILED=1
        continue
    fi
    MISSING=""; LINK_COUNTS=""
    "$fn" "$art" > "$OUT/$c.make.log" 2>&1
    rc=$?
    if [ "$rc" -eq 77 ]; then
        echo "$c: SKIP (tool missing${MISSING:+: $MISSING})" | tee -a "$SUMMARY"
        continue
    fi
    if [ "$rc" -ne 0 ] || [ ! -s "$art" ]; then
        echo "$c: IMAGE BUILD FAILED (see $OUT/$c.make.log)" | tee -a "$SUMMARY"
        FAILED=1
        continue
    fi
    if [ -n "$BLANK" ]; then
        "$CONF/manifest-linux.sh" --blank "$BLANK" "$TREE_USED" > "$manifest"
    else
        "$CONF/manifest-linux.sh" "$TREE_USED" > "$manifest"
    fi
    extra=(); [ -n "$LINK_COUNTS" ] && extra=(--link-counts "$(winpath "$LINK_COUNTS")")
    "$CHECK" "$(winpath "$art")" --manifest "$(winpath "$manifest")" --read-data "${extra[@]}" > "$log" 2>&1
    rc=$?
    if [ "$rc" -eq 0 ]; then
        echo "$c: PASS ($(wc -l < "$manifest") manifest lines)" | tee -a "$SUMMARY"
    else
        echo "$c: FAIL (exit $rc) log $log" | tee -a "$SUMMARY"
        FAILED=1
    fi
done
echo
cat "$SUMMARY"
cp "$SUMMARY" "$OUT/summary-$(date +%Y%m%d-%H%M).txt"
exit "$FAILED"
