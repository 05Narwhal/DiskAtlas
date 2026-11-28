#!/bin/sh
# Installs Disk Atlas under /usr (the polkit action and the portal service name absolute /usr paths).
# Packed into the Linux .tar.gz as install.sh.
#   sudo ./install.sh              install
#   sudo ./install.sh --uninstall  remove
#   DESTDIR=/some/root ./install.sh   into another root, no root rights needed (for packagers)
set -e
here=$(cd "$(dirname "$0")" && pwd)
d=${DESTDIR:-}
[ -n "$d" ] || [ "$(id -u)" = 0 ] || { echo "run as root: sudo $0" >&2; exit 1; }
files="usr/bin/disk-atlas usr/bin/atlas usr/bin/disk-atlas-helper usr/lib/disk-atlas/ffmpeg usr/lib/disk-atlas/ffprobe usr/lib/disk-atlas/libpdfium.so
usr/share/applications/disk-atlas.desktop usr/share/icons/hicolor/256x256/apps/disk-atlas.png
usr/share/polkit-1/actions/org.diskatlas.helper.policy usr/share/xdg-desktop-portal/portals/diskatlas.portal
usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.diskatlas.service"
if [ "${1:-}" = "--uninstall" ]; then
    for f in $files; do rm -f "$d/$f"; done
    rm -rf "$d/usr/share/doc/disk-atlas" "$d/usr/lib/disk-atlas"
    echo "Disk Atlas removed."
    exit 0
fi
for f in $files; do
    install -D -m "$(stat -c %a "$here/$f")" "$here/$f" "$d/$f"
done
mkdir -p "$d/usr/share/doc/disk-atlas"
cp -r "$here/usr/share/doc/disk-atlas/." "$d/usr/share/doc/disk-atlas/"
echo "Disk Atlas installed. Start it from the applications menu, or run: disk-atlas"
