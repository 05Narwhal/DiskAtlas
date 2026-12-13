#!/usr/bin/env bash
# Disk Atlas Y4: the outside checker of every writable format (design y4-writers.md section 3). Runs in WSL as root:
#
#   wsl -d kali-linux -u root --exec bash <repo>/tools/y4/check-linux.sh <format> <image> [options]
#
# (--exec: without it WSL's shell eats the backslashes of a Windows path.)
#
#   format   fat | exfat | ext | xfs | btrfs | udf | f2fs | squashfs | cramfs | littlefs | affs
#            | hfs | hfsplus | ntfs | apfs
#   image    a raw image or a fixed VHD (not a VHDX: qemu-img cannot open 4096-byte-sector ones), bare file system or partitioned (GPT/MBR). Linux or Windows path.
#
#   --partition N     the partition to check (default: 1 when the image has a partition table)
#   --sector-size N   the disk's logical sector size when it is not 512 (a partitioned 4096-byte-sector disk)
#   --expect FILE     an expect.json (as tools/y4/check-win.ps1): read every listed file back with the outside
#                     reader and compare size and sha256; "absent" paths must not exist
#   --replay          check a COPY on which the format's own replay ran first (mount read-write, unmount):
#                     the "documented replay" of a crash cut. ext, xfs, btrfs, f2fs, ntfs; fat: fsck.fat -a on the copy; exfat: fsck.exfat -y on the copy
#   --block-size N    littlefs: the block size, when the superblock does not give it; cramfs: other than 4096
#
# The image is never written: it is attached read-only, and --replay works on a copy.
# Exit: 0 clean, 1 the checker or the read-back found a problem, 2 the check could not run.
set -uo pipefail
exec </dev/null   # fsck.f2fs asks "Do you want to fix?" and would wait on an open stdin

VENV=/opt/y4-venv/bin/python
FSTOOL=/home/julian/.cargo/bin/fstool

die() { echo "check-linux: $*" >&2; exit 2; }
usage() { sed -n '2,/^set -uo/{/^#/p}' "$0" >&2; exit 2; }

[ $# -ge 2 ] || usage
FMT=$1; IMG=$2; shift 2
PART=''; EXPECT=''; REPLAY=0; BLOCK=''; SECTOR=()
while [ $# -gt 0 ]; do
    case $1 in
        --partition) PART=$2; shift 2 ;;
        --expect) EXPECT=$2; shift 2 ;;
        --replay) REPLAY=1; shift ;;
        --block-size) BLOCK=$2; shift 2 ;;
        --sector-size) SECTOR=(-b "$2"); shift 2 ;;
        *) usage ;;
    esac
done
[ "$(id -u)" = 0 ] || die "run as root (wsl -u root): loop devices and mounts need it"

linux_path() {
    case $1 in
        [A-Za-z]:*) wslpath -u "$1" ;;
        *) printf '%s' "$1" ;;
    esac
}
IMG=$(linux_path "$IMG")
[ -f "$IMG" ] || [ -b "$IMG" ] || die "no such image: $IMG"
[ -n "$EXPECT" ] && { EXPECT=$(linux_path "$EXPECT"); [ -f "$EXPECT" ] || die "no such expect file: $EXPECT"; }
need() { command -v "$1" >/dev/null || [ -x "$1" ] || die "missing tool: $1 (run tools/y4/setup-wsl.sh)"; }

TMP=$(mktemp -d /var/tmp/y4-check.XXXXXX) || die "mktemp failed"
LOOP=''; LOOP2=''; MNT=''
cleanup() {
    [ -n "$MNT" ] && mountpoint -q "$MNT" && umount "$MNT" 2>/dev/null
    [ -n "$LOOP2" ] && losetup -d "$LOOP2" 2>/dev/null
    [ -n "$LOOP" ] && losetup -d "$LOOP" 2>/dev/null
    rm -rf "$TMP"
}
trap cleanup EXIT

FAILED=0
fail() { echo "FAIL: $*"; FAILED=1; }
# Run a checker, show its output, fail on a nonzero exit. The output stays in $TMP/out.
run() {
    echo "--- $*"
    "$@" >"$TMP/out" 2>&1
    local rc=$?
    head -n 200 "$TMP/out"
    [ $rc -eq 0 ] || fail "$1 exit $rc"
    return $rc
}

# ---------- the device ----------
SRC=$IMG
if [ $REPLAY -eq 1 ]; then
    case $FMT in fat|exfat|ext|xfs|btrfs|f2fs|ntfs) ;; *) die "--replay has no meaning for $FMT" ;; esac
    cp --sparse=always "$IMG" "$TMP/replay.img" || die "could not copy the image"
    SRC=$TMP/replay.img
fi

# attach <-r|''> : sets LOOP and DEV (the file system's block device).
attach() {
    LOOP=$(losetup $1 "${SECTOR[@]}" -P -f --show "$SRC") || die "losetup failed"
    DEV=$LOOP
    local table
    table=$(blkid -p -o value -s PTTYPE "$LOOP" 2>/dev/null)
    # A FAT or NTFS boot sector can look like an MBR: only a table whose partition exists counts.
    if [ -n "$PART" ] || [ -n "$table" ]; then
        local p=${LOOP}p${PART:-1}
        for _ in 1 2 3 4 5 6 7 8 9 10; do [ -b "$p" ] && break; sleep 0.2; done
        if [ -b "$p" ]; then DEV=$p
        elif [ -n "$PART" ]; then die "no partition $PART in $IMG"
        fi
    fi
}
detach() { [ -n "$LOOP" ] && losetup -d "$LOOP"; LOOP=''; }

mount_type() {
    case $FMT in
        fat) echo vfat ;; ext) echo ext4 ;; ntfs) echo ntfs-3g ;;
        exfat|xfs|btrfs|udf|f2fs|squashfs|cramfs) echo "$FMT" ;;
        *) echo '' ;;
    esac
}

if [ $REPLAY -eq 1 ] && [ "$FMT" = fat ]; then
    # FAT has no journal: its replay is the checker repairing the copy. Exit 1 means it repaired something.
    need fsck.fat
    attach ''
    echo "--- replay: fsck.fat -a on a copy"
    fsck.fat -a -V "$DEV" >"$TMP/out" 2>&1; rc=$?
    head -n 200 "$TMP/out"
    [ $rc -le 1 ] || fail "fsck.fat -a exit $rc"
    detach
elif [ $REPLAY -eq 1 ] && [ "$FMT" = exfat ]; then
    # exFAT has no journal: its replay is the checker repairing the copy. Exit 1 means it repaired something.
    # (Measured, F3: -y truncates the later of two sets that share clusters, never the earlier; orphan name entries and
    # a wrong set checksum are deleted; lost clusters are not touched.)
    need fsck.exfat
    attach ''
    echo "--- replay: fsck.exfat -y on a copy"
    fsck.exfat -y "$DEV" >"$TMP/out" 2>&1; rc=$?
    head -n 200 "$TMP/out"
    [ $rc -le 1 ] || fail "fsck.exfat -y exit $rc"
    detach
elif [ $REPLAY -eq 1 ]; then
    attach ''
    mkdir -p "$TMP/rp"
    echo "--- replay: mount read-write and unmount a copy"
    if mount -t "$(mount_type)" "$DEV" "$TMP/rp" 2>"$TMP/out"; then
        umount "$TMP/rp" || fail "umount after replay"
    else
        cat "$TMP/out"; fail "the replay mount failed"
    fi
    detach
fi
attach -r
LOOPNAME=${LOOP#/dev/}

# UDF: the device must have the volume's own block size (a second loop over the partition, so the partition table is
# still read with the disk's sectors), and a write-once (VAT) volume is only found from the last written block of the
# image (a drive reports it; a file has to be searched).
LASTBLOCK=''
if [ "$FMT" = udf ]; then
    need udfinfo
    bs=$(udfinfo "$DEV" 2>/dev/null | sed -n 's/^blocksize=//p')
    case $bs in 1024|2048|4096) ;; *) bs=512 ;; esac
    if [ "$bs" != "$(blockdev --getss "$DEV")" ]; then
        LOOP2=$(losetup -r -b "$bs" -f --show "$DEV") || die "losetup failed (block size $bs)"
        DEV=$LOOP2
    fi
    if udfinfo "$DEV" 2>/dev/null | grep -q -x 'accesstype=writeonce'; then
        LASTBLOCK=$(python3 -I -c 'import sys
bs = int(sys.argv[2]); f = open(sys.argv[1], "rb"); f.seek(0, 2); n = f.tell() // bs
while n:
    step = min(n, 512); f.seek((n - step) * bs); d = f.read(step * bs)
    used = len(d.rstrip(bytes(1)))
    if used:
        n = n - step + (used + bs - 1) // bs; break
    n -= step
print(max(n - 1, 0))' "$DEV" "$bs")
    fi
fi

# ---------- read back ----------
# Compare a directory tree against expect.json.
verify_tree() {
    [ -n "$EXPECT" ] || return 0
    echo "--- read back against $(basename "$EXPECT")"
    python3 -I - "$1" "$EXPECT" <<'PY' || fail "read back differs"
import hashlib, json, os, sys
root, expect = sys.argv[1], json.load(open(sys.argv[2], encoding="utf-8-sig"))
bad = 0
for f in expect.get("files") or []:
    p = os.path.join(root, f["path"])
    if not os.path.lexists(p):
        print("missing:", f["path"]); bad += 1; continue
    if os.path.isfile(p) and not os.path.islink(p):
        if f.get("size") is not None and os.path.getsize(p) != f["size"]:
            print("size:", f["path"], os.path.getsize(p), "expected", f["size"]); bad += 1
        if f.get("sha256"):
            h = hashlib.sha256()
            with open(p, "rb") as s:
                for b in iter(lambda: s.read(1 << 20), b""):
                    h.update(b)
            if h.hexdigest() != f["sha256"].lower():
                print("sha256:", f["path"], h.hexdigest()); bad += 1
for p in expect.get("absent") or []:
    if os.path.lexists(os.path.join(root, p)):
        print("absent path exists:", p); bad += 1
print("read back:", len(expect.get("files") or []), "listed,", bad, "problem(s)")
sys.exit(1 if bad else 0)
PY
}

# Mount read-only with the kernel's own driver, read every byte of every file, and fail on its errors.
walk_mounted() {
    local type opts=ro
    type=$(mount_type)
    case $FMT in
        fat) opts=ro,utf8 ;;
        ext) opts=ro,noload ;;
        xfs) opts=ro,norecovery,nouuid ;;
        f2fs) opts=ro,norecovery ;;
        # unhide: without it the kernel does not list files with the Hidden bit.
        udf) opts=ro,unhide; [ -n "$LASTBLOCK" ] && opts=$opts,lastblock=$LASTBLOCK ;;
    esac
    MNT=$TMP/mnt; mkdir -p "$MNT"
    echo "--- mount -t $type -o $opts, read every file"
    if ! mount -t "$type" -o "$opts" "$DEV" "$MNT" 2>"$TMP/out"; then
        cat "$TMP/out"; fail "mount failed"; MNT=''; return 1
    fi
    local count
    if ! find "$MNT" -type f -print0 2>"$TMP/walk" | xargs -0 -r cat 2>>"$TMP/walk" >/dev/null; then
        head -n 50 "$TMP/walk"; fail "reading the files failed"
    elif [ -s "$TMP/walk" ]; then
        head -n 50 "$TMP/walk"; fail "errors while walking"
    fi
    count=$(find "$MNT" 2>/dev/null | wc -l)
    echo "walked $count entries"
    verify_tree "$MNT"
    umount "$MNT" || fail "umount"
    MNT=''
    # The kernel log is shared with the other lanes: only lines naming this loop device are ours.
    if dmesg 2>/dev/null | grep -w -e "$LOOPNAME" -e "${DEV#/dev/}" | grep -i -E 'error|corrupt' | tail -n 20 >"$TMP/dmesg" && [ -s "$TMP/dmesg" ]; then
        # Old lines of an earlier use of the same loop number are filtered by time.
        awk -v since="$START" '{ t=$0; sub(/^\[ */,"",t); sub(/\].*/,"",t); if (t+0 >= since) print }' "$TMP/dmesg" >"$TMP/dmesg.new"
        if [ -s "$TMP/dmesg.new" ]; then cat "$TMP/dmesg.new"; fail "the kernel logged errors"; fi
    fi
}
START=$(awk '{print $1}' /proc/uptime)

# fsck.fat -n, with the one report Julian accepted (2026-12-02, e12022124016be): Windows keeps a volume's label only
# in the root folder, and fsck.fat also wants it in the boot sector. Accepted only when it is the whole of the
# verdict: any other line in the output keeps the failure.
fsck_fat() {
    echo "--- fsck.fat -n -V $DEV"
    fsck.fat -n -V "$DEV" >"$TMP/out" 2>&1
    local rc=$?
    head -n 200 "$TMP/out"
    [ $rc -eq 0 ] && return 0
    if [ $rc -eq 1 ] && grep -q '^There is no label in boot sector, but there is volume label ' "$TMP/out" &&
        ! grep -v -E -e '^$' -e '^fsck\.fat ' -e '^Starting (check/repair|verification) pass\.$' \
            -e '^There is no label in boot sector, but there is volume label .* stored in root directory$' \
            -e '^  Auto-copying volume label from root directory to boot sector\.$' \
            -e '^Leaving filesystem unchanged\.$' -e '^[^ ]+: [0-9]+ files, [0-9]+/[0-9]+ clusters$' "$TMP/out"; then
        echo "accepted: the volume label is only in the root folder, as Windows writes it"
        return 0
    fi
    fail "fsck.fat exit $rc"
}

case $FMT in
    fat)
        need fsck.fat
        fsck_fat
        walk_mounted
        fsck_fat
        ;;
    exfat) need fsck.exfat; run fsck.exfat -n "$DEV"; walk_mounted ;;
    ext) need e2fsck; run e2fsck -fn "$DEV"; walk_mounted ;;
    xfs)
        need xfs_repair
        # force_geometry: xfs_repair otherwise refuses the single-AG images small tests make.
        echo "--- xfs_repair -n -o force_geometry $DEV"
        xfs_repair -n -o force_geometry "$DEV" >"$TMP/out" 2>&1; rc=$?
        head -n 200 "$TMP/out"
        [ $rc -eq 0 ] || fail "xfs_repair exit $rc"
        walk_mounted
        ;;
    btrfs) need btrfs; run btrfs check --readonly --check-data-csum "$DEV"; walk_mounted ;;
    udf)
        if [ -n "$LASTBLOCK" ]; then run udfinfo --vatblock="$LASTBLOCK" "$DEV"; else run udfinfo "$DEV"; fi
        # udfinfo exits 0 when it only could not find a structure.
        if grep -q '^udfinfo: Error' "$TMP/out"; then fail "udfinfo reported an error"; fi
        walk_mounted
        ;;
    f2fs)
        need fsck.f2fs
        run fsck.f2fs --dry-run "$DEV"
        # fsck.f2fs reports damage in its text, not always in its exit code.
        if grep -q -E '\[Fail\]|\[ASSERT\]' "$TMP/out"; then fail "fsck.f2fs reported [Fail] or [ASSERT]"; fi
        walk_mounted
        ;;
    squashfs)
        need unsquashfs
        run unsquashfs -lls "$DEV"
        run unsquashfs -no-progress -d "$TMP/tree" "$DEV" && verify_tree "$TMP/tree"
        ;;
    cramfs)
        need fsck.cramfs
        # --block-size: needed for a block size other than 4096. fsck.cramfs refuses images with explicit holes
        # (-z), which the kernel reads: those are checked by the mount alone (lane B, B0).
        echo "--- fsck.cramfs ${BLOCK:+-b $BLOCK }--extract $DEV"
        fsck.cramfs ${BLOCK:+-b "$BLOCK"} --extract="$TMP/tree" "$DEV" >"$TMP/out" 2>&1; rc=$?
        head -n 200 "$TMP/out"
        if [ $rc -eq 0 ]; then verify_tree "$TMP/tree"
        elif grep -q 'unsupported filesystem features' "$TMP/out"; then walk_mounted
        else fail "fsck.cramfs exit $rc"
        fi
        ;;
    littlefs)
        need "$VENV"
        mkdir -p "$TMP/tree"
        echo "--- littlefs-python mount and walk"
        "$VENV" -I - "$DEV" "$TMP/tree" "$BLOCK" <<'PY' || fail "littlefs-python could not read the image"
import os, struct, sys
from littlefs import LittleFS
from littlefs.context import UserContext
dev, out, block = sys.argv[1], sys.argv[2], sys.argv[3]
data = bytearray(open(dev, "rb").read())
# SPEC.md "Superblock": the name "littlefs", then the tag of the inline struct: version, block_size, block_count.
at = data.find(b"littlefs")
if at < 0:
    sys.exit("no littlefs superblock")
version, bs, bc = struct.unpack_from("<III", data, at + 12)
if block:
    bs, bc = int(block), len(data) // int(block)
if bs < 128 or bc < 2 or bs * bc > len(data):
    sys.exit(f"implausible geometry: block size {bs}, {bc} blocks")
ctx = UserContext(len(data)); ctx.buffer = data
fs = LittleFS(context=ctx, block_size=bs, block_count=bc, mount=False)
fs.mount()
n = 0
for root, dirs, files in fs.walk("/"):
    local = os.path.join(out, root.strip("/"))
    os.makedirs(local, exist_ok=True)
    for d in dirs:
        os.makedirs(os.path.join(local, d), exist_ok=True)
    for name in files:
        with fs.open(root.rstrip("/") + "/" + name, "rb") as s, open(os.path.join(local, name), "wb") as t:
            t.write(s.read())
        n += 1
print(f"littlefs {version >> 16}.{version & 0xffff}: block size {bs}, {bc} blocks, {n} files read")
PY
        verify_tree "$TMP/tree"
        ;;
    affs|hfs|hfsplus)
        case $FMT in
            affs)
                # amitools' xdftool is the second outside reader; it picks the image type by the file name's
                # ending, so a copy is named .adf (a floppy) or .hdf. `fsck` says "Filesystem is clean".
                XDF=${VENV%/python}/xdftool; need "$XDF"
                AFFEXT=hdf; [ "$(stat -c %s "$IMG")" -eq 901120 ] && AFFEXT=adf
                cp "$IMG" "$TMP/aff.$AFFEXT" || die "cannot copy the image"
                run "$XDF" "$TMP/aff.$AFFEXT" fsck
                grep -q 'Filesystem is clean' "$TMP/out" || fail "xdftool fsck: the file system is not clean"
                run "$XDF" "$TMP/aff.$AFFEXT" list
                # DOS\6 and DOS\7 (long names): fstool cannot read them, so xdftool is the only reader.
                # AFF_NO_FSTOOL=1 leaves fstool out (one `fstool cat` a file: too slow for 10 000 files).
                AFFLONG=0; [ "$(head -c 4 "$IMG" | tail -c 1 | od -An -tu1 | tr -d ' ')" -ge 6 ] && AFFLONG=1
                if [ -n "$EXPECT" ]; then
                    run "$XDF" "$TMP/aff.$AFFEXT" unpack "$TMP/xtree" || fail "xdftool could not unpack the files"
                    verify_tree "$TMP/xtree"
                fi
                ;;
            hfs) need fsck.hfs; run fsck.hfs -n -f "$DEV" ;;
            hfsplus) need fsck.hfsplus; run fsck.hfsplus -n -f "$DEV" ;;
        esac
        if [ "$FMT" != affs ] && grep -q -E 'could not be (verified|repaired)|needs to be repaired|was found corrupt|Invalid ' "$TMP/out"; then
            fail "fsck reported damage"
        fi
        if { [ "$FMT" = affs ] || [ -n "$EXPECT" ]; } && [ "${AFFLONG:-0}" != 1 ] && [ -z "${AFF_NO_FSTOOL:-}" ]; then
            need "$FSTOOL"
            run "$FSTOOL" ls "$DEV" /
            if [ -n "$EXPECT" ]; then
                mkdir -p "$TMP/tree"
                python3 -I - "$FSTOOL" "$DEV" "$TMP/tree" "$EXPECT" <<'PY' || fail "fstool could not read the files"
import json, os, subprocess, sys
tool, dev, out, expect = sys.argv[1:5]
bad = 0
e = json.load(open(expect, encoding="utf-8-sig"))
for f in e.get("files") or []:
    local = os.path.join(out, f["path"])
    if f.get("sha256") is None and f.get("size") is None:
        listed = subprocess.run([tool, "ls", dev, "/" + f["path"]], capture_output=True)
        if listed.returncode == 0:
            os.makedirs(local, exist_ok=True); continue
    os.makedirs(os.path.dirname(local), exist_ok=True)
    with open(local, "wb") as t:
        r = subprocess.run([tool, "cat", dev, "/" + f["path"]], stdout=t, stderr=subprocess.PIPE)
    if r.returncode:
        os.remove(local); bad += 1
        print("fstool cat", f["path"], r.stderr.decode(errors="replace").strip())
for p in e.get("absent") or []:
    for cmd in ("cat", "ls"):
        if subprocess.run([tool, cmd, dev, "/" + p], capture_output=True).returncode == 0:
            print("absent path exists:", p); bad += 1; break
sys.exit(1 if bad else 0)
PY
                # "absent" was checked against the image above; the tree only holds what could be read.
                verify_tree "$TMP/tree"
            fi
        fi
        ;;
    ntfs)
        need ntfsfix
        run ntfsfix -n "$DEV"
        walk_mounted
        ;;
    apfs)
        need apfsck
        # `apfsck -c` also reports a stale block zero ("the filesystem was not unmounted cleanly"); Julian decided
        # (y3-apfs-write.md A3, e11300708519b6) that block 0 is never rewritten, so that one line is accepted and
        # nothing else is: `-w` (all warnings) must be silent, and `-cw` may say only that line.
        run apfsck -w "$DEV"
        echo "--- apfsck -cw $DEV"
        apfsck -cw "$DEV" >"$TMP/out" 2>&1
        head -n 50 "$TMP/out"
        if grep -qv '^Block zero: the filesystem was not unmounted cleanly\.$' "$TMP/out"; then fail "apfsck -cw reports more than the accepted block 0 line"; fi
        [ -z "$EXPECT" ] || die "no outside APFS reader: --expect is not available for apfs"
        ;;
    *) die "unknown format: $FMT" ;;
esac

if [ $FAILED -eq 0 ]; then echo "check-linux: CLEAN ($FMT $IMG)"; exit 0; fi
echo "check-linux: FAILED ($FMT $IMG)"
exit 1
