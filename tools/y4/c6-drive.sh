#!/usr/bin/env bash
# Disk Atlas Y4 C6: the encrypted volumes driven through a Linux block device, in WSL as root.
#
#   wsl -d kali-linux -u root --exec bash <repo>/tools/y4/c6-drive.sh <test-binary> <log dir> [case ...]
#
# <test-binary> is `bash tools/y4/wsl-cargo.sh test -p disk-atlas-lib --lib --no-run` built for Linux. Each case
# copies one of C0's encrypted images (X:\disk-atlas-testing\y4-c\images) under /var/tmp/y4-f5, attaches it as a
# loop device (never a real disk: the test refuses any device that is not a loop device backed by a file there),
# runs the ignored test io::device::drive_tests::y4_c6_an_encrypted_volume_through_a_device (wrong secret writes
# nothing, unlock, the writers' operations, close, unlock again, read back), detaches it, and then reads the
# image with the outside tool (cryptsetup for LUKS, libfvde for Core Storage, veracrypt --text for VeraCrypt)
# and runs tools/y4/check-linux.sh on the plain volume with the expected files.
set -uo pipefail
exec </dev/null
BIN=$1; LOGS=$2; shift 2
ONLY="$*"
HERE=$(cd "$(dirname "$0")" && pwd)
IMG=/mnt/x/disk-atlas-testing/y4-c/images
SCRIPTS=/mnt/x/disk-atlas-testing/y4-c/scripts
WORK=/var/tmp/y4-f5
PW='correct horse battery staple 42'
mkdir -p "$WORK" "$LOGS"
[ "$(id -u)" = 0 ] || { echo "run as root"; exit 2; }

# name  kind  inner-format  source image  secret  pim
CASES=(
  "luks-fat32   luks        fat    luks/l1-xts256.img               @PW@  0"
  "luks-ext4    luks        ext    luks/l2-xts512-argon2id.img      @PW@  0"
  "luks-exfat   luks        exfat  luks/l2-xts512-4k-exfat.img      @PW@  0"
  "corestorage  corestorage hfsplus luks/fvdetest.qcow2             fvde-TEST 0"
  "veracrypt    veracrypt   fat    vc/fs-fat32.hc                   @PW@  1"
  "vc-sysdrive  veracrypt-system fat vc/sys-abs.img                 @PW@  1"
)

# The files the test leaves (drive_tests.rs `expected`), as an expect.json for check-linux.sh.
write_expect() { # file name format
    python3 - "$1" "$2" "$3" <<'PY'
import hashlib, json, sys
out, name, fmt = sys.argv[1:4]
hello = b"second version: overwritten through /dev on Linux by Disk Atlas\n"
big = bytes((((i * 2654435761) & 0xFFFFFFFF) >> 13) & 0xFF for i in range(300 * 1024))
files = [{"path": p, "size": len(b), "sha256": hashlib.sha256(b).hexdigest()} for p, b in (("f5/hello.txt", hello), ("moved.bin", big))]
json.dump({"name": name, "format": fmt, "unit": "C6", "files": files, "absent": ["gone.txt", "f5/big.bin"]}, open(out, "w"), indent=1)
PY
}

LOOP=''
cleanup() { [ -n "$LOOP" ] && losetup -d "$LOOP" 2>/dev/null; LOOP=''; veracrypt --text --dismount --non-interactive >/dev/null 2>&1; cryptsetup close c6drv 2>/dev/null; }
trap cleanup EXIT

fail=0
run_case() {
    local name=$1 kind=$2 fmt=$3 src=$4 secret=$5 pim=$6; [ "$secret" = @PW@ ] && secret=$PW
    local img="$WORK/c6-$name.img" log="$LOGS/c6-$name.log" start=0 len plain="$WORK/c6-$name.plain"
    rm -f "$img" "$plain"
    case $src in
        *.qcow2) qemu-img convert -O raw "$IMG/$src" "$img" ;;
        *) cp "$IMG/$src" "$img" ;;
    esac
    cp "$img" "$img.orig"
    if [ "$kind" = corestorage ]; then
        # The partition of the Core Storage physical volume (type 53746F72-...), from the image's GPT.
        read -r start len < <(sfdisk -J "$img" | python3 -c '
import json, sys
for p in json.load(sys.stdin)["partitiontable"]["partitions"]:
    if p["type"].upper().startswith("53746F72"):
        print(p["start"] * 512, p["size"] * 512); break')
        [ -n "${start:-}" ] || { echo "FAIL $name: no Core Storage partition"; fail=1; return; }
    else
        len=$(stat -c %s "$img")
    fi
    LOOP=$(losetup --find --show "$img") || { echo "FAIL $name: losetup"; fail=1; return; }
    local through=$LOOP
    export Y4_F5_DEV=$LOOP Y4_F5_ALLOWED=$WORK Y4_F5_START=$start Y4_F5_LEN=$len
    export Y4_C6_KIND=$kind Y4_C6_SECRET=$secret Y4_C6_PIM=$pim
    if ! "$BIN" --ignored --exact --nocapture io::device::drive_tests::y4_c6_an_encrypted_volume_through_a_device >"$log" 2>&1; then
        cleanup; echo "FAIL $name: the drive test (see $log)"; grep -m3 -E "panicked|assert|Error" "$log"; fail=1; return
    fi
    cleanup
    cmp -s "$img" "$img.orig" && { echo "FAIL $name: the image did not change"; fail=1; return; }
    # The outside reader: the plain volume, then its checker with the expected files.
    case $kind in
        luks)
            printf %s "$secret" | cryptsetup open --readonly "$img" c6drv - >>"$log" 2>&1 || { echo "FAIL $name: cryptsetup open"; fail=1; return; }
            cp /dev/mapper/c6drv "$plain"; cryptsetup close c6drv ;;
        corestorage)
            python3 -I "$SCRIPTS/fvde-export.py" "$img" "$start" "$plain" "$secret" >>"$log" 2>&1 ;;
        veracrypt-system)
            # The partition of the drive (the loop device scans it), mapped as VeraCrypt's own system volume.
            local dl; dl=$(losetup --find --show -P "$img") || { echo "FAIL $name: losetup -P"; fail=1; return; }
            sleep 1
            veracrypt --text --non-interactive --mount "${dl}p1" --filesystem=none -m system,nokernelcrypto,readonly --password="$secret" --pim="$pim" --keyfiles= --protect-hidden=no --slot=1 >>"$log" 2>&1 \
                || { losetup -d "$dl"; echo "FAIL $name: veracrypt system mount"; fail=1; return; }
            cp /tmp/.veracrypt_aux_mnt1/volume "$plain"
            veracrypt --text --unmount --slot=1 >/dev/null 2>&1; losetup -d "$dl" ;;
        veracrypt)
            veracrypt --text --non-interactive --mount "$img" --filesystem=none -m nokernelcrypto,readonly --password="$secret" --pim="$pim" --keyfiles= --protect-hidden=no --slot=1 >>"$log" 2>&1 \
                || { echo "FAIL $name: veracrypt mount"; fail=1; return; }
            cp /tmp/.veracrypt_aux_mnt1/volume "$plain"
            veracrypt --text --unmount --slot=1 >/dev/null 2>&1 ;;
    esac
    [ -s "$plain" ] || { echo "FAIL $name: the outside reader gave no volume (see $log)"; fail=1; return; }
    write_expect "$WORK/c6-$name.expect.json" "c6-$name" "$fmt"
    local head=ok
    if [ "$kind" != corestorage ]; then
        cmp -n 4096 "$img" "$img.orig" >/dev/null 2>&1 || head="HEADER CHANGED"
    fi
    if bash "$HERE/check-linux.sh" "$fmt" "$plain" --expect "$WORK/c6-$name.expect.json" >>"$log" 2>&1 && [ "$head" = ok ]; then
        echo "ok   $name: written through $through ($kind), read back, outside reader and checker CLEAN (container header $head)"
    else
        echo "FAIL $name: check-linux ($head; see $log)"; fail=1
    fi
    rm -f "$plain" "$img.orig"
}

for line in "${CASES[@]}"; do
    set -- $line
    if [ -n "$ONLY" ] && [[ " $ONLY " != *" $1 "* ]]; then continue; fi
    run_case "$@"
done
exit $fail
