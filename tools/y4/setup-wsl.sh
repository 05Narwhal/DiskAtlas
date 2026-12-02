#!/usr/bin/env bash
# Disk Atlas Y4: the tools of the lanes' outside checkers in WSL (kali-linux), design y4-writers.md section 3.
#   wsl -d kali-linux -u root --exec bash <repo>/tools/y4/setup-wsl.sh
# Safe to run again. Only the binaries are used: no lane reads the source of any of these (y4-lanes.md "Clean room").
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "run as root (wsl -u root)" >&2; exit 2; }
export DEBIAN_FRONTEND=noninteractive

FSTOOL_VERSION=0.5.4
VERACRYPT_VERSION=1.26.31
VERACRYPT_KEY=5069A233D55A0EEB174A5FC3821ACD02680D16DE   # VeraCrypt Team <veracrypt@amcrypto.jp>
CARGO_USER=${CARGO_USER:-julian}                          # the WSL user that has rustup

apt-get update -q >/dev/null
apt-get install -y -q dosfstools exfatprogs e2fsprogs xfsprogs btrfs-progs udftools f2fs-tools squashfs-tools \
    util-linux util-linux-extra cryptsetup qemu-utils hfsprogs ntfs-3g libfvde-utils python3-venv gnupg curl

# littlefs-python (the littlefs outside reader), in its own venv.
[ -x /opt/y4-venv/bin/python ] || python3 -m venv /opt/y4-venv
/opt/y4-venv/bin/pip install -q littlefs-python

# apfsprogs comes from the Y3 setup (unit F0 of Y3); say so if it is gone.
command -v apfsck >/dev/null || echo "note: apfsck is missing: apt-get install apfsprogs"

# VeraCrypt console: not in Kali's repositories. The release's own package, its PGP signature checked.
if ! command -v veracrypt >/dev/null; then
    d=$(mktemp -d /var/tmp/y4-vc.XXXXXX)
    base=https://github.com/veracrypt/VeraCrypt/releases/download/VeraCrypt_$VERACRYPT_VERSION
    deb=veracrypt-console-$VERACRYPT_VERSION-Debian-13-amd64.deb
    curl -fsSL -o "$d/$deb" "$base/$deb"
    curl -fsSL -o "$d/$deb.sig" "$base/$deb.sig"
    curl -fsSL -o "$d/key.asc" https://amcrypto.jp/VeraCrypt/VeraCrypt_PGP_public_key.asc
    mkdir -m 700 "$d/gpg"
    GNUPGHOME=$d/gpg gpg -q --import "$d/key.asc"
    GNUPGHOME=$d/gpg gpg --status-fd 1 --verify "$d/$deb.sig" "$d/$deb" 2>/dev/null | grep -q "VALIDSIG $VERACRYPT_KEY" \
        || { echo "VeraCrypt signature check failed; nothing installed" >&2; exit 1; }
    apt-get install -y -q "$d/$deb"
    rm -rf "$d"
fi

# fstool (KarpelesLab, MIT): the binary only, as a reader to measure against.
if [ ! -x "/home/$CARGO_USER/.cargo/bin/fstool" ]; then
    su - "$CARGO_USER" -c "cd /tmp && ~/.cargo/bin/cargo install fstool --version $FSTOOL_VERSION --locked"
fi

echo "--- versions"
dpkg-query -W -f='${Package} ${Version}\n' dosfstools exfatprogs e2fsprogs xfsprogs btrfs-progs udftools f2fs-tools \
    squashfs-tools util-linux-extra cryptsetup-bin qemu-utils hfsprogs ntfs-3g libfvde-utils veracrypt-console apfsprogs
/opt/y4-venv/bin/pip show littlefs-python 2>/dev/null | head -2
"/home/$CARGO_USER/.cargo/bin/fstool" --version
echo "kernel $(uname -r)"
for f in udf vfat exfat ext4 xfs btrfs f2fs squashfs cramfs hfsplus ntfs3; do
    modprobe $f 2>/dev/null || true
    if grep -qw $f /proc/filesystems; then echo "kernel fs $f: yes"; else echo "kernel fs $f: no"; fi
done
