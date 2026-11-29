#!/bin/bash
# Y3 F3: the Linux device target on a loop device, in WSL as root. Usage (from Windows):
#   wsl -d kali-linux -u root -- bash /mnt/x/.../tools/y3/f3-loop-test.sh <test-binary> <work dir>
# The test binary is `cargo test -p disk-atlas-lib --no-default-features --no-run` built as the normal user.
# The image lives in <work dir> (must be under /mnt/x/disk-atlas-testing/y3-* or /tmp/y3-*); the test refuses
# any device that is not a loop device backed by a file there.
set -euo pipefail
BIN=$1; WORK=$2
case "$WORK" in /mnt/x/disk-atlas-testing/y3-*|/tmp/y3-*) ;; *) echo "work dir not allowed: $WORK"; exit 2;; esac
mkdir -p "$WORK"; IMG="$WORK/f3-loop.img"
rm -f "$IMG"; truncate -s 64M "$IMG"
sfdisk "$IMG" >/dev/null <<SF
label: gpt
start=2048, size=100000, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7
SF
DEV=$(losetup -P --find --show "$IMG")
cleanup() { umount "$WORK/mnt" 2>/dev/null || true; losetup -d "$DEV" 2>/dev/null || true; }
trap cleanup EXIT
mkntfs -F -Q "${DEV}p1" >/dev/null
export Y3_F3_LOOP="$DEV" Y3_F3_ALLOWED="$WORK" Y3_F3_START=$((2048*512)) Y3_F3_LEN=$((100000*512))
"$BIN" --ignored --exact io::device::linux::loop_tests::unmounted_partition_opens_and_stays_in_its_range
mkdir -p "$WORK/mnt"; mount -t ntfs-3g "${DEV}p1" "$WORK/mnt" 2>/dev/null || mount "${DEV}p1" "$WORK/mnt"
"$BIN" --ignored --exact io::device::linux::loop_tests::mounted_partition_is_refused
echo F3-LOOP-OK
