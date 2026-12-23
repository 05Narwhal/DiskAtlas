#!/bin/bash
# Disk Atlas Y5 N4: the HFS and HFS+ writers on volumes another system made, judged by it.
#
#   mkfs.hfsplus (plain, HFSX, journaled) and mkfs.hfs make volumes, the Linux driver fills
#   them (and HFSX's hard links are chained as a Mac does, hfs-chain.py), atlas_check compares our reader with the kernel's view, the crates' ignored test
#   `writes_on_a_volume_linux_made` changes them with our writers, fsck judges the result, the
#   kernel reads it (compared with our reader again) and goes on writing to it, and fsck judges
#   once more. Image files only: nothing here touches a disk.
#
#   wsl -d kali-linux -u julian --exec bash <repo>/tools/y5/hfs-native.sh <workdir> <kdir>
#
# <workdir> gets the images and logs (under X:\disk-atlas-testing, never the repository; about
# 1 GiB). <kdir> holds the kernel packages (see hfs-kernel.sh). Before running: build
# atlas_check (cargo build --release -p disk-atlas-lib --example atlas_check).
# ATLAS_HFS_CRATE and ATLAS_HFSPLUS_CRATE name the crate folders (default: the siblings of
# the app repository), ATLAS_TARGET_DIR the cargo target folder. Needs hfsprogs, qemu and the
# Windows cargo (run through WSL's interop).
#
# The last line is `PASS` or `FAIL <n>`; the exit status is 1 on a failure.

set -u
OUT="${1:?usage: hfs-native.sh <workdir> <kdir>}"
KDIR="${2:?usage: hfs-native.sh <workdir> <kdir>}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
LIBS="${ATLAS_LIBS:-/mnt/x/Documents/Coding/Projects/Libraries/Rust}"
HFS_CRATE="${ATLAS_HFS_CRATE:-$LIBS/atlas-hfs}"
PLUS_CRATE="${ATLAS_HFSPLUS_CRATE:-$LIBS/atlas-hfsplus}"
TARGET="${ATLAS_TARGET_DIR:-$REPO/target/crates}"
CHECK="$REPO/target/release/examples/atlas_check.exe"
CARGO="${CARGO_EXE:-/mnt/c/Users/$USER/.cargo/bin/cargo.exe}"
[ -x "$CHECK" ] || { echo "build atlas_check first: $CHECK" >&2; exit 2; }
[ -x "$CARGO" ] || { echo "no cargo at $CARGO (set CARGO_EXE)" >&2; exit 2; }

mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
KDIR="$(cd "$KDIR" && pwd)"
cd "$OUT" || exit 2
FAILED=0
fail() { echo "FAIL: $*"; FAILED=$((FAILED + 1)); }

kernel() { # kernel <image> <ro|rw> <guest script> <outdir>
    bash "$HERE/hfs-kernel.sh" "$KDIR" "$1" "$2" "$HERE/$3" "$4" || fail "$1: kernel $3 (see $4/log)"
}

fsck() { # fsck <image> <fstype>
    local tool=fsck.hfsplus
    [ "$2" = hfs ] && tool=fsck.hfs
    "$tool" -fn "$1" > "fsck-$1.log" 2>&1 && grep -q "appears to be OK" "fsck-$1.log" || fail "$1: $tool (see fsck-$1.log)"
}

compare() { # compare <name> <fstype>: the kernel's view against ours, content included
    kernel "$1.img" ro hfs-manifest.sh "man-$1"
    local m="man-$1/manifest"
    # Classic HFS stores no owners or modes.
    if [ "$2" = hfs ]; then
        awk -F'\t' -v OFS='\t' '/^#/ { print; next } { $5 = $6 = $7 = "-"; print }' "$m" > "$m.blank" && m="$m.blank"
    fi
    DISK_ATLAS_CHECK_UNSTORED=1 WSLENV=DISK_ATLAS_CHECK_UNSTORED \
        "$CHECK" "$(wslpath -w "$1.img")" --manifest "$(wslpath -w "$m")" --read-data > "check-$1.log" 2>&1 ||
        fail "$1: our reader differs from the kernel (see check-$1.log)"
}

write() { # write <crate dir> <env prefix> <name>: our writer on base-<name> into out-<name>
    local in out
    in="$(wslpath -w "base-$3.img")"
    out="$(wslpath -w "$OUT")\\out-$3.img"
    (cd "$1" && env "$2_NATIVE=$in" "$2_NATIVE_OUT=$out" CARGO_TARGET_DIR="$(wslpath -w "$TARGET")" \
        WSLENV="$2_NATIVE:$2_NATIVE_OUT:CARGO_TARGET_DIR" \
        "$CARGO" test --release --lib writes_on_a_volume_linux_made -- --ignored) > "write-$3.log" 2>&1 ||
        fail "$3: our writer (see write-$3.log)"
    grep -q "1 passed" "write-$3.log" || fail "$3: the writer's test did not run (see write-$3.log)"
}

rm -f base-*.img out-*.img churn-*.img
truncate -s 96M base-plus.img base-hfsx.img base-jnl.img
truncate -s 64M base-hfs.img
mkfs.hfsplus -v Native base-plus.img > /dev/null
mkfs.hfsplus -s -v Native base-hfsx.img > /dev/null
# Linux's mkfs leaves the root's HasFolderCount flag unset on HFSX.
fsck.hfsplus -fy base-hfsx.img > /dev/null
mkfs.hfsplus -J -v Native base-jnl.img > /dev/null
mkfs.hfs -h -v Native base-hfs.img > /dev/null

for name in plus hfsx jnl hfs; do
    echo "== $name"
    type=hfsplus
    [ "$name" = hfs ] && type=hfs
    kernel "base-$name.img" rw hfs-populate.sh "pop-$name"
    # One volume gets the hard link chain a Mac writes and Linux does not.
    if [ "$name" = hfsx ]; then
        python3 "$HERE/hfs-chain.py" "base-$name.img" > "chain-$name.log" || fail "$name: chaining the hard links"
    fi
    fsck "base-$name.img" "$type"
    compare "base-$name" "$type"
    if [ "$name" = hfs ]; then
        write "$HFS_CRATE" ATLAS_HFS "$name"
    else
        write "$PLUS_CRATE" ATLAS_HFSPLUS "$name"
    fi
    [ -f "out-$name.img" ] || continue
    fsck "out-$name.img" "$type"
    compare "out-$name" "$type"
    # The kernel goes on writing to our volume. A journaled volume is mounted without its
    # journal (the driver keeps none), which is a forced mount.
    cp "out-$name.img" "churn-$name.img"
    kernel "churn-$name.img" rw hfs-churn.sh "ch-$name"
    fsck "churn-$name.img" "$type"
done

if [ "$FAILED" -eq 0 ]; then echo PASS; else
    echo "FAIL $FAILED"
    exit 1
fi
