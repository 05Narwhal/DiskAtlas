#!/usr/bin/env bash
# Disk Atlas: the Linux x86-64 packages (X7 U4, spec §3.1).
#
#   tools/package-linux.sh              uses target/release (run `cargo build --release -p disk-atlas
#                                       -p disk-atlas-helper` first), writes dist/
#   tools/package-linux.sh --build      builds first
#
# Writes, in dist/:
#   disk-atlas-<version>-linux-x86_64.tar.gz     run in place, or `sudo ./install.sh` for /usr
#   disk-atlas_<version>_amd64.deb               Debian, Ubuntu and relatives
#   disk-atlas-<version>-x86_64.AppImage         no install; the disk helper (polkit) is not part of it
#
# The layout is the one the files in packaging/linux assume: disk-atlas and disk-atlas-helper in
# /usr/bin, ffmpeg, ffprobe and libpdfium.so in /usr/lib/disk-atlas (the app looks there, see
# media/ffmpeg.rs), the polkit action, the portal files and the desktop entry under /usr/share.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
CACHE="${PACKAGE_CACHE:-$root/target/package-cache}"
# shellcheck source=dependencies.sh
. "$root/tools/dependencies.sh"

if [ "${1:-}" = "--build" ]; then
    cargo build --release --locked -p disk-atlas -p disk-atlas-helper
fi

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -1)
[ -n "$version" ] || { echo "no workspace version in Cargo.toml" >&2; exit 1; }
bin="${PACKAGE_BIN:-$root/target/release}"
for name in disk-atlas atlas disk-atlas-helper; do
    [ -x "$bin/$name" ] || { echo "missing $name in $bin" >&2; exit 1; }
done

dist="${PACKAGE_DIST:-$root/dist}"
work="$dist/linux-work"
rm -rf "$work"
mkdir -p "$work/unpack" "$dist"

# Downloads, verified.
pdfium=$(fetch "$PDFIUM_LINUX_X64_URL" "$PDFIUM_LINUX_X64_SHA256" pdfium-linux-x64.tgz)
ffmpeg=$(fetch "$FFMPEG_LINUX_X64_URL" "$FFMPEG_LINUX_X64_SHA256" ffmpeg-linux-x64-static.tar.xz)
tar --force-local -xzf "$pdfium" -C "$work/unpack" lib/libpdfium.so LICENSE
tar --force-local -xJf "$ffmpeg" -C "$work/unpack" --wildcards '*/ffmpeg' '*/ffprobe' '*/GPLv3.txt' '*/readme.txt'
ffdir=$(echo "$work"/unpack/ffmpeg-*-static)

# The tree for prefix /usr.
stage="$work/root"
install -d "$stage/usr/bin" "$stage/usr/lib/disk-atlas" "$stage/usr/share/doc/disk-atlas/licenses" \
    "$stage/usr/share/applications" "$stage/usr/share/icons/hicolor/256x256/apps" \
    "$stage/usr/share/polkit-1/actions" "$stage/usr/share/xdg-desktop-portal/portals" \
    "$stage/usr/share/dbus-1/services"
install -m 0755 "$bin/disk-atlas" "$bin/atlas" "$bin/disk-atlas-helper" "$stage/usr/bin/"
install -m 0755 "$ffdir/ffmpeg" "$ffdir/ffprobe" "$stage/usr/lib/disk-atlas/"
install -m 0755 "$work/unpack/lib/libpdfium.so" "$stage/usr/lib/disk-atlas/"
install -m 0644 packaging/linux/diskatlas.desktop "$stage/usr/share/applications/disk-atlas.desktop"
install -m 0644 packaging/linux/org.diskatlas.helper.policy "$stage/usr/share/polkit-1/actions/"
install -m 0644 packaging/linux/diskatlas.portal "$stage/usr/share/xdg-desktop-portal/portals/"
install -m 0644 packaging/linux/org.freedesktop.impl.portal.desktop.diskatlas.service "$stage/usr/share/dbus-1/services/"
icon="$stage/usr/share/icons/hicolor/256x256/apps/disk-atlas.png"
if command -v magick >/dev/null 2>&1; then
    magick assets/brand/logo.png -resize 256x256 "$icon"
elif command -v convert >/dev/null 2>&1; then
    convert assets/brand/logo.png -resize 256x256 "$icon"
else
    cp assets/brand/logo.png "$icon"
fi
lic="$stage/usr/share/doc/disk-atlas/licenses"
cp LICENSE "$lic/DiskAtlas-GPL-3.0.txt"
cp "$ffdir/GPLv3.txt" "$lic/ffmpeg-GPLv3.txt"
if [ -f "$ffdir/readme.txt" ]; then cp "$ffdir/readme.txt" "$lic/ffmpeg-readme.txt"; fi
cp "$work/unpack/LICENSE" "$lic/pdfium-LICENSE.txt"
cp THIRD-PARTY.md "$lic/THIRD-PARTY.md"

# --- tar.gz: the tree, an install script, and a run-in-place copy of the programs.
name="disk-atlas-$version-linux-x86_64"
tarroot="$work/$name"
mkdir -p "$tarroot"
cp -a "$stage/usr" "$tarroot/usr"
# Run in place: the program looks beside itself first.
cp "$stage/usr/lib/disk-atlas/ffmpeg" "$stage/usr/lib/disk-atlas/ffprobe" "$stage/usr/lib/disk-atlas/libpdfium.so" "$tarroot/usr/bin/"
cp tools/linux-install.sh "$tarroot/install.sh"
chmod 0755 "$tarroot/install.sh"
cp LICENSE README.md "$tarroot/"
tar --owner=0 --group=0 -czf "$dist/$name.tar.gz" -C "$work" "$name"

# --- deb.
debversion=$(printf '%s' "$version" | sed 's/-/~/')
deb="$work/deb"
cp -a "$stage" "$deb"
mkdir -p "$deb/DEBIAN"
size=$(du -sk "$stage" | cut -f1)
cat > "$deb/DEBIAN/control" <<CONTROL
Package: disk-atlas
Version: $debversion
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: $size
Depends: libc6 (>= 2.35), libxkbcommon0, libxkbcommon-x11-0, libxcb1, libfontconfig1, libvulkan1 | libgl1
Maintainer: Julian A. Loy <noreply@users.noreply.github.com>
Homepage: https://github.com/05Narwhal/DiskAtlas
Description: Fast file explorer that opens disks the system cannot
 Disk Atlas reads HFS, HFS+, APFS, NTFS, ext4, Btrfs, XFS and more, disk images
 and archives, without mounting them, and previews video, audio, PDF and code.
 Bundles ffmpeg (GPL) and PDFium. Licence: GPL-3.0-or-later.
CONTROL
dpkg-deb --root-owner-group --build "$deb" "$dist/disk-atlas_${debversion}_amd64.deb" >/dev/null

# --- AppImage: everything in usr/bin (the program looks beside itself first).
appdir="$work/DiskAtlas.AppDir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/doc/disk-atlas"
cp "$tarroot/usr/bin/"* "$appdir/usr/bin/"
cp -a "$stage/usr/share/doc/disk-atlas/." "$appdir/usr/share/doc/disk-atlas/"
cp packaging/linux/diskatlas.desktop "$appdir/disk-atlas.desktop"
cp "$icon" "$appdir/disk-atlas.png"
cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/bin/disk-atlas" "$@"
APPRUN
chmod 0755 "$appdir/AppRun"
tool=$(fetch "$APPIMAGETOOL_URL" "$APPIMAGETOOL_SHA256" appimagetool-1.9.1-x86_64.AppImage)
chmod +x "$tool"
# --appimage-extract-and-run: runners and containers have no FUSE.
ARCH=x86_64 "$tool" --appimage-extract-and-run --no-appstream "$appdir" "$dist/disk-atlas-$version-x86_64.AppImage" >/dev/null

rm -rf "$work"
ls -l "$dist/$name.tar.gz" "$dist/disk-atlas_${debversion}_amd64.deb" "$dist/disk-atlas-$version-x86_64.AppImage"
