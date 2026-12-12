#!/usr/bin/env bash
# Disk Atlas Y4 F5 (writers section 9): the drive test on a disk Windows hands to WSL with `wsl --mount --bare`, the
# way a USB disk reaches Linux (a SCSI disk, /dev/sdX, not a loop device). Two steps, in WSL as root:
#
#   make <vhd>                 a fixed VHD with a GPT whose disk GUID is $F5_GUID: partition 1 FAT32 (basic data),
#                              partition 2 ext4 (Linux data). Made on a loop device, then converted with qemu-img.
#   drive <test-binary> <logs> after tools/y4/wsl-mount.ps1 attached the VHD: finds the ONE disk whose GPT disk GUID
#                              is $F5_GUID, runs drive_tests on each partition, then check-linux.sh on the device.
#
# Never a real disk: `drive` refuses unless exactly one disk carries the GUID, and the test itself reads the GPT
# header and refuses any other disk before it opens anything for writing.
set -uo pipefail
exec </dev/null
F5_GUID=f5d15c00-a71a-4e5a-9c4b-0000000000f5
HERE=$(cd "$(dirname "$0")" && pwd)
[ "$(id -u)" = 0 ] || { echo "run as root"; exit 2; }
GPT_BASIC=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7
GPT_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4

case ${1:-} in
make)
    VHD=$2; RAW=/var/tmp/y4-f5/f5-vhd.raw
    mkdir -p /var/tmp/y4-f5; rm -f "$RAW"; truncate -s 256M "$RAW"
    sgdisk -o -U "$F5_GUID" -n 1:2048:+96M -t "1:$GPT_BASIC" -n 2:0:-1M -t "2:$GPT_LINUX" "$RAW" >/dev/null
    LOOP=$(losetup -P --find --show "$RAW")
    mkfs.fat -F 32 -s 1 -n F5VHD "${LOOP}p1" >/dev/null && mkfs.ext4 -q -F -L F5VHD "${LOOP}p2"
    rc=$?; losetup -d "$LOOP"
    [ $rc = 0 ] || { echo "mkfs failed"; exit 1; }
    rm -f "$VHD"; qemu-img convert -f raw -O vpc -o subformat=fixed,force_size=on "$RAW" "$VHD" && echo "made $VHD"
    ;;
drive)
    BIN=$2; LOGS=$3; mkdir -p "$LOGS"
    # The disk shows up a moment after `wsl --mount`: look for up to 20 s.
    for _ in $(seq 1 20); do
        # lsblk's PTUUID comes from udev, which WSL has not: the GPT header's disk GUID is read from LBA 1 (offset 56).
        mapfile -t DISKS < <(python3 - "$F5_GUID" <<'PY'
import os, sys, uuid
want = uuid.UUID(sys.argv[1])
for name in sorted(os.listdir("/sys/block")):
    if name.startswith(("loop", "ram", "zram", "sr", "dm-", "md", "nbd")):
        continue
    try:
        with open("/dev/" + name, "rb") as f:
            f.seek(512)
            head = f.read(92)
    except OSError:
        continue
    if head[:8] == b"EFI PART" and uuid.UUID(bytes_le=head[56:72]) == want:
        print(name)
PY
        )
        [ ${#DISKS[@]} -ge 1 ] && break; sleep 1
    done
    [ ${#DISKS[@]} = 1 ] || { echo "FAIL: ${#DISKS[@]} disks carry the test GUID (need exactly one): ${DISKS[*]}"; lsblk -o NAME,SIZE,PTTYPE,PTUUID,MODEL; exit 1; }
    DISK=${DISKS[0]}; DEV=/dev/$DISK
    echo "the test VHD is $DEV ($(cat /sys/block/$DISK/device/model 2>/dev/null | xargs))"
    export Y4_F5_DEV=$DEV Y4_F5_DISK_GUID=$F5_GUID
    fail=0
    for n in 1 2; do
        fmt=fat; [ $n = 2 ] && fmt=ext
        P=/sys/block/$DISK/${DISK}$n
        export Y4_F5_START=$(( $(cat $P/start) * 512 )) Y4_F5_LEN=$(( $(cat $P/size) * 512 ))
        log=$LOGS/f5-vhd-p$n.log
        if "$BIN" --ignored --exact --nocapture io::device::drive_tests::y4_f5_every_writer_through_a_device >"$log" 2>&1; then
            python3 - "$LOGS/f5-vhd-p$n.expect.json" <<'PY'
import hashlib, json, sys
hello = b"second version: overwritten through /dev on Linux by Disk Atlas\n"
big = bytes((((i * 2654435761) & 0xFFFFFFFF) >> 13) & 0xFF for i in range(300 * 1024))
files = [{"path": p, "size": len(b), "sha256": hashlib.sha256(b).hexdigest()} for p, b in (("f5/hello.txt", hello), ("moved.bin", big))]
json.dump({"files": files, "absent": ["gone.txt", "f5/big.bin"]}, open(sys.argv[1], "w"), indent=1)
PY
            if bash "$HERE/check-linux.sh" $fmt "$DEV" --partition $n --expect "$LOGS/f5-vhd-p$n.expect.json" >>"$log" 2>&1; then
                echo "ok   vhd p$n ($fmt): written through $DEV, our check and read-back, check-linux CLEAN"
            else echo "FAIL vhd p$n ($fmt): check-linux (see $log)"; fail=1; fi
        else
            echo "FAIL vhd p$n ($fmt): the drive test (see $log)"; grep -m3 -E "panicked|assert" "$log"; fail=1
        fi
    done
    exit $fail
    ;;
*) echo "usage: f5-vhd.sh make <vhd> | drive <test-binary> <logs>"; exit 2 ;;
esac
