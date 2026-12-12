#!/usr/bin/env bash
# Disk Atlas Y4 F5 (writers section 9): every writer driven through a Linux block device, in WSL as root.
#
#   wsl -d kali-linux -u root --exec bash <repo>/tools/y4/f5-drive.sh <test-binary> <log dir> [case ...]
#
# <test-binary> is `cargo test -p disk-atlas-lib --lib --no-run` built for Linux (as the normal user).
# For each case: a sparse image under /var/tmp/y4-f5, a partition map (GPT or MBR, with the type a system
# would give it) or none, the format's own mkfs, a loop device (losetup -P), then the ignored test
# io::device::drive_tests::y4_f5_every_writer_through_a_device (list, guard, O_EXCL open, probe, writer, our
# check, close, read-back), the device detached, and tools/y4/check-linux.sh on the image with the expected
# files. One case also mounts the volume and checks that the open is refused. Never a real disk: the test
# refuses any device that is not a loop device backed by a file under /var/tmp/y4-f5.
# Prints one line per case; exit 0 when every case passed.
set -uo pipefail
exec </dev/null
BIN=$1; LOGS=$2; shift 2
ONLY="$*"
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=/var/tmp/y4-f5
mkdir -p "$WORK" "$LOGS"
[ "$(id -u)" = 0 ] || { echo "run as root"; exit 2; }

GPT_BASIC=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7
GPT_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
GPT_HFS=48465300-0000-11AA-AA11-00306543ECAC
GPT_APFS=7C3457EF-0000-11AA-AA11-00306543ECAC

# name  checker-format  size-MiB  map:type (gpt:<guid> | mbr:<hex> | bare)  mkfs command ({} = the volume's node)
CASES=(
  "hfs       hfs      64  gpt:$GPT_HFS    mkfs.hfs -v F5 {}"
  "hfsplus   hfsplus  128 gpt:$GPT_HFS    mkfs.hfsplus -v F5 {}"
  "hfsx      hfsplus  128 gpt:$GPT_HFS    mkfs.hfsplus -s -v F5 {}"
  "ntfs      ntfs     128 gpt:$GPT_BASIC  mkntfs -F -Q -L F5 {}"
  "apfs      apfs     256 gpt:$GPT_APFS   mkapfs -L F5 {}"
  "fat12     fat      8   mbr:01          mkfs.fat -F 12 -n F5 {}"
  "fat16     fat      64  mbr:0e          mkfs.fat -F 16 -n F5 {}"
  "fat32     fat      128 gpt:$GPT_BASIC  mkfs.fat -F 32 -s 1 -n F5 {}"
  "fat32mbr  fat      128 mbr:0c          mkfs.fat -F 32 -s 1 -n F5 {}"
  "fat32bare fat      128 bare            mkfs.fat -F 32 -s 1 -I -n F5 {}"
  "exfat     exfat    128 gpt:$GPT_BASIC  mkfs.exfat -L F5 {}"
  "exfatbare exfat    128 bare            mkfs.exfat -L F5 {}"
  "ext2      ext      64  gpt:$GPT_LINUX  mkfs.ext2 -q -F -L F5 {}"
  "ext3      ext      64  gpt:$GPT_LINUX  mkfs.ext3 -q -F -L F5 {}"
  "ext4      ext      128 gpt:$GPT_LINUX  mkfs.ext4 -q -F -L F5 {}"
  "ext4mbr   ext      128 mbr:83          mkfs.ext4 -q -F -L F5 {}"
  "xfs       xfs      320 gpt:$GPT_LINUX  mkfs.xfs -q -f -L F5 {}"
  "btrfs     btrfs    256 gpt:$GPT_LINUX  mkfs.btrfs -q -f -L F5 {}"
  "udf       udf      64  gpt:$GPT_BASIC  mkudffs --media-type=hd --blocksize=512 --label=F5 {}"
  "udfbare   udf      64  bare            mkudffs --media-type=hd --blocksize=512 --label=F5 {}"
)

# The files the test leaves (drive_tests.rs `expected`), as an expect.json for check-linux.sh.
write_expect() { # file name format
    python3 - "$1" "$2" "$3" <<'PY'
import hashlib, json, sys
out, name, fmt = sys.argv[1:4]
hello = b"second version: overwritten through /dev on Linux by Disk Atlas\n"
big = bytes((((i * 2654435761) & 0xFFFFFFFF) >> 13) & 0xFF for i in range(300 * 1024))
files = [{"path": p, "size": len(b), "sha256": hashlib.sha256(b).hexdigest()} for p, b in (("f5/hello.txt", hello), ("moved.bin", big))]
json.dump({"name": name, "format": fmt, "unit": "F5", "files": files, "absent": ["gone.txt", "f5/big.bin"]}, open(out, "w"), indent=1)
PY
}

LOOP=''
cleanup() { [ -n "$LOOP" ] && { umount "${LOOP}p1" 2>/dev/null; losetup -d "$LOOP" 2>/dev/null; }; LOOP=''; }
trap cleanup EXIT

fail=0
run_case() { # the fields of one CASES line
    local name=$1 fmt=$2 mib=$3 map=$4; shift 4
    local mkfs="$*" img="$WORK/f5-$name.img" log="$LOGS/f5-$name.log" node start len part=()
    rm -f "$img"; truncate -s "${mib}M" "$img"
    local sectors=$(( mib * 2048 ))
    case $map in
        gpt:*) sgdisk -o -n 1:2048:$(( sectors - 2048 - 34 )) -t "1:${map#gpt:}" "$img" >/dev/null 2>&1 || echo "sgdisk failed" ;;
        mbr:*) printf 'label: dos\nstart=2048, size=%d, type=%s\n' $(( sectors - 4096 )) "${map#mbr:}" | sfdisk -q "$img" >/dev/null 2>&1 || echo "sgdisk failed" ;;
    esac
    LOOP=$(losetup -P --find --show "$img") || { echo "FAIL $name: losetup"; fail=1; return; }
    if [ "$map" = bare ]; then node=$LOOP; start=0; len=$(( mib * 1024 * 1024 ));
    else
        udevadm settle 2>/dev/null; [ -b "${LOOP}p1" ] || partx -a "$LOOP" 2>/dev/null
        node=${LOOP}p1; start=$(( 2048 * 512 )); len=$(( $(blockdev --getsz "$node") * 512 )); part=(--partition 1)
    fi
    ${mkfs//\{\}/$node} >"$log" 2>&1 || { echo "FAIL $name: mkfs ($mkfs)"; cat "$log"; cleanup; fail=1; return; }
    # mkfs.hfsplus -s leaves the root's HasFolderCount flag unset, which fsck_hfs 540 wants on HFSX
    # (x9-hfs-write.md 8.2): the base gets one repair before the writer touches it.
    if [ "$name" = hfsx ]; then fsck.hfsplus -fy "$node" >>"$log" 2>&1; fsck.hfsplus -fn "$node" >>"$log" 2>&1 || { echo "FAIL $name: the base is not clean"; cleanup; fail=1; return; }; fi
    local through=$LOOP
    export Y4_F5_DEV=$LOOP Y4_F5_ALLOWED=$WORK Y4_F5_START=$start Y4_F5_LEN=$len
    if [ "$name" = ext4 ]; then
        mkdir -p "$WORK/mnt"; mount "$node" "$WORK/mnt"
        "$BIN" --ignored --exact io::device::drive_tests::y4_f5_a_mounted_volume_is_refused >>"$log" 2>&1 \
            && echo "ok   $name: refused while mounted" || { echo "FAIL $name: not refused while mounted"; fail=1; }
        umount "$WORK/mnt"
    fi
    if "$BIN" --ignored --exact --nocapture io::device::drive_tests::y4_f5_every_writer_through_a_device >>"$log" 2>&1; then
        cleanup
        write_expect "$WORK/f5-$name.expect.json" "f5-$name" "$fmt"
        # No outside APFS reader exists to compare files with (check-linux refuses --expect): the drive test's own
        # read-back after a fresh mount stands for it.
        expect=(--expect "$WORK/f5-$name.expect.json"); [ "$fmt" = apfs ] && expect=()
        if bash "$HERE/check-linux.sh" "$fmt" "$img" "${part[@]}" "${expect[@]}" >>"$log" 2>&1; then
            echo "ok   $name: written through $through, the writer's own check where it has one, read-back, outside checker CLEAN"
        else
            echo "FAIL $name: check-linux (see $log)"; fail=1
        fi
    else
        cleanup
        echo "FAIL $name: the drive test (see $log)"; grep -m3 -E "panicked|assert|Error" "$log"; fail=1
    fi
}

for line in "${CASES[@]}"; do
    set -- $line
    if [ -n "$ONLY" ] && [[ " $ONLY " != *" $1 "* ]]; then continue; fi
    run_case "$@"
done
exit $fail
