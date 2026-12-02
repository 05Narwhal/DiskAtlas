#!/usr/bin/env bash
# Proves tools/y4/check-linux.sh: for every format an image from the format's own maker must come out CLEAN, and the
# same image with one piece of metadata damaged must come out FAILED.
#   wsl -d kali-linux -u root --exec bash <repo>/tools/y4/check-linux-selftest.sh [format ...]
# Needs tools/y4/setup-wsl.sh, and amitools in /opt/y4-venv (installed here: the AFFS image maker).
set -uo pipefail
[ "$(id -u)" = 0 ] || { echo "run as root (wsl -u root)" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
CHECK=$HERE/check-linux.sh
VENV=/opt/y4-venv/bin
FSTOOL=/home/julian/.cargo/bin/fstool
[ -x $VENV/xdftool ] || $VENV/pip install -q amitools

W=$(mktemp -d /var/tmp/y4-selftest.XXXXXX)
trap 'mountpoint -q "$W/mnt" && umount "$W/mnt"; rm -rf "$W"' EXIT
mkdir -p "$W/mnt" "$W/src/dir"
printf 'hello disk atlas\n' >"$W/src/hello.txt"
head -c 300000 /dev/urandom >"$W/src/dir/random.bin"
python3 -I - "$W/src" "$W/expect.json" <<'PY'
import hashlib, json, os, sys
root = sys.argv[1]
files = []
for d, _, names in os.walk(root):
    for n in names:
        p = os.path.join(d, n)
        b = open(p, "rb").read()
        files.append({"path": os.path.relpath(p, root), "size": len(b), "sha256": hashlib.sha256(b).hexdigest()})
json.dump({"name": "selftest", "files": files, "absent": ["no-such-file"]}, open(sys.argv[2], "w"))
PY

fill() { # fill <mount type>
    mount -t "$1" -o loop "$W/img" "$W/mnt" || return 1
    cp -r "$W/src/." "$W/mnt/" && sync
    umount "$W/mnt"
}
# patch <python expression working on bytearray d>
patch() {
    python3 -I - "$W/img" "$1" <<'PY'
import struct, sys
path, code = sys.argv[1], sys.argv[2]
d = bytearray(open(path, "rb").read())
exec(code)
open(path, "wb").write(d)
PY
}

make_image() {
    rm -f "$W/img"
    case $1 in
        fat) truncate -s 64M "$W/img"; mkfs.fat -F 32 "$W/img" >/dev/null && fill vfat ;;
        exfat) truncate -s 64M "$W/img"; mkfs.exfat "$W/img" >/dev/null && fill exfat ;;
        ext) truncate -s 64M "$W/img"; mke2fs -q -t ext4 "$W/img" && fill ext4 ;;
        xfs) truncate -s 320M "$W/img"; mkfs.xfs -q "$W/img" && fill xfs ;;
        btrfs) truncate -s 256M "$W/img"; mkfs.btrfs -q "$W/img" && fill btrfs ;;
        udf) truncate -s 64M "$W/img"; mkudffs --media-type=hd --blocksize=512 "$W/img" >/dev/null && fill udf ;;
        f2fs) truncate -s 256M "$W/img"; mkfs.f2fs -q "$W/img" >/dev/null && fill f2fs ;;
        squashfs) mksquashfs "$W/src" "$W/img" -quiet -no-progress >/dev/null ;;
        cramfs) mkfs.cramfs "$W/src" "$W/img" ;;
        littlefs) $VENV/python -I - "$W/src" "$W/img" <<'PY'
import os, sys
from littlefs import LittleFS
fs = LittleFS(block_size=4096, block_count=256)
src = sys.argv[1]
for d, dirs, files in os.walk(src):
    rel = os.path.relpath(d, src)
    for n in dirs:
        fs.mkdir(os.path.normpath(os.path.join(rel, n)))
    for n in files:
        with fs.open(os.path.normpath(os.path.join(rel, n)), "wb") as t:
            t.write(open(os.path.join(d, n), "rb").read())
open(sys.argv[2], "wb").write(fs.context.buffer)
PY
            ;;
        # xdftool picks the image type by the file name's ending.
        affs) rm -f "$W/img.adf"; $VENV/xdftool "$W/img.adf" create + format selftest ffs + write "$W/src/hello.txt" + write "$W/src/dir" >/dev/null && mv "$W/img.adf" "$W/img" ;;
        hfsplus) truncate -s 64M "$W/img"; "$FSTOOL" create -t hfs+ --size 64MiB -o "$W/img" "$W/src" >/dev/null ;;
        ntfs) truncate -s 64M "$W/img"; mkntfs -q -F -f "$W/img" >/dev/null 2>&1 && fill ntfs-3g ;;
        apfs) truncate -s 64M "$W/img"; mkapfs "$W/img" >/dev/null ;;
    esac
}

damage() {
    case $1 in
        # FAT32: free the cluster chain of every file in both FATs.
        fat) patch 'bps=struct.unpack_from("<H",d,11)[0]; res=struct.unpack_from("<H",d,14)[0]; n=d[16]; spf=struct.unpack_from("<I",d,36)[0]
for f in range(n):
    s=(res+f*spf)*bps; d[s+3*4:s+40*4]=bytes(37*4)' ;;
        # exFAT: change a byte inside the first file entry set without fixing its checksum.
        exfat) patch 'at=d.find("hello.txt".encode("utf-16-le")); assert at>0; d[at]^=1' ;;
        ext) debugfs -w -R 'set_inode_field hello.txt links_count 7' "$W/img" >/dev/null 2>&1 ;;
        xfs) xfs_db -x -c 'path /hello.txt' -c 'write core.nlinkv2 9' "$W/img" >/dev/null 2>&1 ;;
        # Btrfs: one bit of a file's data, which only the data checksums see.
        btrfs) python3 -I - "$W/img" "$W/src/dir/random.bin" <<'PY'
import sys
d = bytearray(open(sys.argv[1], "rb").read())
at = d.find(open(sys.argv[2], "rb").read()[:4096]); assert at > 0
d[at + 100] ^= 1
open(sys.argv[1], "wb").write(d)
PY
            ;;
        # UDF: break the tag checksum of every (extended) file entry after the first.
        udf) patch 'n=0
for s in range(0,len(d)-512,512):
    t=d[s:s+16]
    if t[0] in (5,10) and t[1]==1 and t[2] in (2,3) and sum(t[:4]+t[5:])&255==t[4]:
        n+=1
        if n>1: d[s+4]^=0x55
assert n>1' ;;
        f2fs) patch 'import re
hits=[m.start() for m in re.finditer(b"random.bin",d)]; assert hits
for h in hits:
    b=h//4096*4096; d[b:b+4096]=bytes(4096)' ;;
        squashfs) patch 'bc=struct.unpack_from("<Q",d,64)[0]; d[bc:bc+64]=b"\xff"*64' ;;
        cramfs) patch 'd[200:260]=b"\xff"*60' ;;
        littlefs) patch 'd[0:8192]=bytes(8192)' ;;
        affs) patch 'd[880*512+20]^=0xff' ;;
        hfsplus) patch 'v=struct.unpack_from(">I",d,1024+48)[0]; struct.pack_into(">I",d,1024+48,v-9)' ;;
        ntfs) patch 'd[3:11]=b"XXXXXXXX"' ;;
        apfs) patch 'd[4096*0+200]^=0xff; d[4096+100]^=0xff' ;;
    esac
}

ALL="fat exfat ext xfs btrfs udf f2fs squashfs cramfs littlefs affs hfsplus ntfs apfs"
bad=0
for f in ${@:-$ALL}; do
    if ! make_image "$f" >"$W/make.log" 2>&1; then echo "$f: MAKE FAILED"; tail -5 "$W/make.log"; bad=1; continue; fi
    e=(--expect "$W/expect.json"); [ "$f" = apfs ] && e=()
    # A fresh mkapfs volume is empty.
    bash "$CHECK" "$f" "$W/img" "${e[@]}" >"$W/clean.log" 2>&1; c=$?
    damage "$f" >"$W/damage.log" 2>&1 || { echo "$f: DAMAGE FAILED"; cat "$W/damage.log"; bad=1; continue; }
    bash "$CHECK" "$f" "$W/img" "${e[@]}" >"$W/dirty.log" 2>&1; d=$?
    if [ $c -eq 0 ] && [ $d -eq 1 ]; then echo "$f: ok (clean 0, damaged 1)"
    else
        echo "$f: WRONG (clean $c, damaged $d)"; bad=1
        [ $c -ne 0 ] && { echo "  -- clean run:"; tail -n 25 "$W/clean.log"; }
        [ $d -ne 1 ] && { echo "  -- damaged run:"; tail -n 25 "$W/dirty.log"; }
    fi
done
exit $bad
