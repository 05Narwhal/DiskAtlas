#!/bin/bash
# Disk Atlas Y5 N4: the Linux kernel as an outside reader and maker of HFS and HFS+ volumes.
#
# The WSL kernel has no hfs or hfsplus module, so Kali's own kernel boots in QEMU (no KVM, no
# root, nothing mounted on this PC) with the image as a virtio disk. The guest mounts it, runs a
# script, and hands its output back on a second disk. The kernel is used as a black box: nothing
# here reads its source.
#
#   wsl -d kali-linux -u julian --exec bash <repo>/tools/y5/hfs-kernel.sh <kdir> <image> <ro|rw> <script> <outdir>
#
# <kdir>   holds the kernel packages (fetched once: apt-get download linux-binary-<ver>
#          linux-modules-<ver>); the initramfs is built into it on the first run.
# <image>  the volume image (the guest sees it as /dev/vda, mounted at /mnt).
# <script> run in the guest by bash with $MNT, $OUT, $HERE (the folder of manifest-linux.sh);
#          what it writes to $OUT comes back in <outdir>. `log`, `status`, `fstype` and
#          `dmesg` (the hfs lines) are added.
#
# Exit status: the guest script's, or 99 when the guest produced no result.

set -u
KDIR="${1:?usage: hfs-kernel.sh <kdir> <image> <ro|rw> <script> <outdir>}"
IMG="${2:?missing image}"
MODE="${3:?missing ro|rw}"
SCRIPT="${4:?missing guest script}"
OUTDIR="${5:?missing out folder}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

die() { echo "hfs-kernel: $*" >&2; exit 99; }

VMLINUZ="$KDIR/vmlinuz"
INITRD="$KDIR/initramfs.cpio.gz"

add_module() { # <kernel dir> <name> <root>: unpack a module, its dependencies first
    local k="$1" name="$2" r="$3" f dep
    grep -qx "$name.ko" "$r/modules/order" && return 0
    f="$(find "$k/kernel" -name "$name.ko*" | head -1)"
    [ -n "$f" ] || return 0 # built in
    for dep in $(modinfo -F depends "$f" | tr ',' ' '); do
        add_module "$k" "$dep" "$r"
    done
    case "$f" in
        *.xz) xz -dc "$f" > "$r/modules/$name.ko" ;;
        *) cp "$f" "$r/modules/$name.ko" ;;
    esac
    echo "$name.ko" >> "$r/modules/order"
}

build() {
    local t r k d prog lib so m
    t="$(mktemp -d /tmp/hfsk.XXXXXX)" || die "no temp folder"
    r="$t/root"
    mkdir -p "$t/pkg" "$r"/{bin,usr/bin,lib,lib64,proc,sys,dev,mnt,work,out,modules}
    for d in "$KDIR"/linux-binary-*.deb "$KDIR"/linux-modules-*.deb; do
        [ -f "$d" ] || die "no kernel package in $KDIR"
        dpkg-deb -x "$d" "$t/pkg" || die "cannot unpack $d"
    done
    k="$(echo "$t"/pkg/usr/lib/modules/*)"
    cp "$k/vmlinuz" "$VMLINUZ" || die "no vmlinuz"

    cp /usr/bin/busybox "$r/bin/busybox"
    # The guest runs manifest-linux.sh, which wants bash and GNU tools: copy them
    # with the libraries ldd names.
    for prog in bash find stat sort cksum readlink cat cp mv rm mkdir rmdir ln dd head \
        truncate touch chmod seq sha256sum tar basename dirname ls wc setfattr getfattr; do
        lib="$(command -v "$prog")" || continue
        cp -L "$lib" "$r/usr/bin/$prog"
        for so in $(ldd "$lib" | grep -oE '/[^ )]+'); do
            mkdir -p "$r$(dirname "$so")"
            [ -e "$r$so" ] || cp -L "$so" "$r$so"
        done
    done
    ln -s /usr/bin/bash "$r/bin/bash"

    : > "$r/modules/order"
    for m in virtio_blk nls_utf8 nls_cp437 nls_iso8859-1 cdrom hfs hfsplus; do
        add_module "$k" "$m" "$r"
    done

    cat > "$r/init" <<'INIT'
#!/bin/busybox sh
/bin/busybox --install -s /bin
export PATH=/usr/bin:/bin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
# bash's process substitution opens /dev/fd/N.
ln -sf /proc/self/fd /dev/fd
while read -r mod; do insmod "/modules/$mod" || echo "insmod $mod failed"; done < /modules/order
tar -xf /dev/vdb -C /work
MODE="$(cat /work/mode)"
status=99
: > /out/log
for type in hfsplus hfs; do
    opts="$MODE"
    # The driver keeps no journal, so it mounts a journaled volume read-only unless forced.
    [ "$MODE" = rw ] && [ "$type" = hfsplus ] && opts="rw,force"
    if mount -t "$type" -o "$opts" /dev/vda /mnt 2>>/out/log; then
        echo "$type" > /out/fstype
        break
    fi
done
if [ -f /out/fstype ]; then
    MNT=/mnt OUT=/out HERE=/work bash /work/run.sh >>/out/log 2>&1
    status=$?
    sync
    # The script's status is the result; a busy unmount still flushes (lazy).
    umount /mnt || { echo "umount busy" >>/out/log; umount -l /mnt; sync; }
fi
echo "$status" > /out/status
dmesg | grep -iE 'hfs|I/O error' > /out/dmesg
tar -cf /dev/vdc -C /out .
sync
poweroff -f
INIT
    chmod +x "$r/init"
    (cd "$r" && find . | cpio -o -H newc --quiet | gzip -1) > "$INITRD" || die "cannot pack"
    rm -rf "$t"
}

[ -f "$INITRD" ] && [ -f "$VMLINUZ" ] || build

t="$(mktemp -d /tmp/hfsk-job.XXXXXX)" || die "no temp folder"
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/job" "$OUTDIR"
cp "$SCRIPT" "$t/job/run.sh"
cp "$HERE/../conformance/manifest-linux.sh" "$t/job/"
echo "$MODE" > "$t/job/mode"
tar -cf "$t/job.tar" -C "$t/job" .
dd if=/dev/zero of="$t/out.img" bs=1M count=128 status=none

ro=""
[ "$MODE" = ro ] && ro=",readonly=on"
timeout 900 qemu-system-x86_64 -accel tcg -cpu max -smp 2 -m 1024 -nographic -no-reboot \
    -kernel "$VMLINUZ" -initrd "$INITRD" -append "console=ttyS0 panic=-1 quiet" \
    -drive "file=$IMG,format=raw,if=virtio$ro" \
    -drive "file=$t/job.tar,format=raw,if=virtio,readonly=on" \
    -drive "file=$t/out.img,format=raw,if=virtio" > "$t/console" 2>&1 < /dev/null

rm -f "$OUTDIR/status" "$OUTDIR/log" "$OUTDIR/dmesg" "$OUTDIR/fstype" "$OUTDIR/manifest"
tar -xf "$t/out.img" -C "$OUTDIR" 2>/dev/null
cp "$t/console" "$OUTDIR/console"
[ -f "$OUTDIR/status" ] || die "no result (see $OUTDIR/console)"
exit "$(cat "$OUTDIR/status")"
