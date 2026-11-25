#!/bin/sh
# Installs Disk Atlas under /usr (the polkit action and the portal service name absolute /usr paths).
# Packed into the Linux .tar.gz as install.sh.
#   sudo ./install.sh              install
#   sudo ./install.sh --uninstall  remove
set -e
here=$(cd "$(dirname "$0")" && pwd)
[ "$(id -u)" = 0 ] || { echo "run as root: sudo $0" >&2; exit 1; }
files="usr/bin/disk-atlas usr/bin/disk-atlas-helper usr/lib/disk-atlas/ffmpeg usr/lib/disk-atlas/ffprobe usr/lib/disk-atlas/libpdfium.so
usr/share/applications/disk-atlas.desktop usr/share/icons/hicolor/256x256/apps/disk-atlas.png
usr/share/polkit-1/actions/org.diskatlas.helper.policy usr/share/xdg-desktop-portal/portals/diskatlas.portal
usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.diskatlas.service"
if [ "${1:-}" = "--uninstall" ]; then
    for f in $files; do rm -f "/$f"; done
    rm -rf /usr/share/doc/disk-atlas /usr/lib/disk-atlas
    echo "Disk Atlas removed."
    exit 0
fi
for f in $files; do
    install -D -m "$(stat -c %a "$here/$f")" "$here/$f" "/$f"
done
mkdir -p /usr/share/doc/disk-atlas
cp -r "$here/usr/share/doc/disk-atlas/." /usr/share/doc/disk-atlas/
echo "Disk Atlas installed. Start it from the applications menu, or run: disk-atlas"
