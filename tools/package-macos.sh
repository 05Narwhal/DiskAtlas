#!/usr/bin/env bash
# Disk Atlas: the macOS app bundle and disk image (X7 U4, spec §3.1). Runs on macOS only.
#
#   tools/package-macos.sh arm64      uses target/release (a native `cargo build --release -p disk-atlas`),
#   tools/package-macos.sh x86_64     writes dist/disk-atlas-<version>-macos-<arch>.dmg
#
# The .app holds disk-atlas, ffmpeg, ffprobe and libpdfium.dylib in Contents/MacOS (the program
# looks beside itself first) and the licences in Contents/Resources. It is signed ad hoc
# (`codesign -s -`) because an arm64 Mac refuses unsigned code; that is not a Developer ID
# signature, so macOS still asks the user to approve the first launch (see README).
set -euo pipefail

arch=${1:?usage: package-macos.sh arm64|x86_64}
case "$arch" in arm64|x86_64) ;; *) echo "arch must be arm64 or x86_64" >&2; exit 2 ;; esac

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
CACHE="${PACKAGE_CACHE:-$root/target/package-cache}"
# shellcheck source=dependencies.sh
. "$root/tools/dependencies.sh"

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -1)
[ -n "$version" ] || { echo "no workspace version in Cargo.toml" >&2; exit 1; }
base=${version%%-*} # CFBundleShortVersionString takes digits and dots only
bin="${PACKAGE_BIN:-$root/target/release}"
[ -x "$bin/disk-atlas" ] || { echo "missing disk-atlas in $bin" >&2; exit 1; }

dist="${PACKAGE_DIST:-$root/dist}"
work="$dist/macos-work-$arch"
rm -rf "$work"
mkdir -p "$work/unpack" "$dist"

if [ "$arch" = arm64 ]; then
    ffmpeg_zip=$(fetch "$FFMPEG_MAC_ARM64_URL" "$FFMPEG_MAC_ARM64_SHA256" ffmpeg-mac-arm64.zip)
    ffprobe_zip=$(fetch "$FFPROBE_MAC_ARM64_URL" "$FFPROBE_MAC_ARM64_SHA256" ffprobe-mac-arm64.zip)
else
    ffmpeg_zip=$(fetch "$FFMPEG_MAC_X64_URL" "$FFMPEG_MAC_X64_SHA256" ffmpeg-mac-x64.zip)
    ffprobe_zip=$(fetch "$FFPROBE_MAC_X64_URL" "$FFPROBE_MAC_X64_SHA256" ffprobe-mac-x64.zip)
fi
pdfium=$(fetch "$PDFIUM_MAC_UNIV_URL" "$PDFIUM_MAC_UNIV_SHA256" pdfium-mac-univ.tgz)
unzip -q -o "$ffmpeg_zip" ffmpeg -d "$work/unpack"
unzip -q -o "$ffprobe_zip" ffprobe -d "$work/unpack"
tar -xzf "$pdfium" -C "$work/unpack" lib/libpdfium.dylib LICENSE

app="$work/dmg/Disk Atlas.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/licenses"
install -m 0755 "$bin/disk-atlas" "$bin/atlas" "$work/unpack/ffmpeg" "$work/unpack/ffprobe" "$app/Contents/MacOS/"
install -m 0755 "$work/unpack/lib/libpdfium.dylib" "$app/Contents/MacOS/"
cp LICENSE "$app/Contents/Resources/licenses/DiskAtlas-GPL-3.0.txt"
cp "$work/unpack/LICENSE" "$app/Contents/Resources/licenses/pdfium-LICENSE.txt"
cp THIRD-PARTY.md "$app/Contents/Resources/licenses/THIRD-PARTY.md"

# The icon: an iconset from the brand logo.
iconset="$work/DiskAtlas.iconset"
mkdir -p "$iconset"
for size in 16 32 64 128 256 512; do
    sips -z "$size" "$size" assets/brand/logo.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
done
for size in 16 32 128 256; do
    cp "$iconset/icon_$((size * 2))x$((size * 2)).png" "$iconset/icon_${size}x${size}@2x.png"
done
cp "$iconset/icon_512x512.png" "$iconset/icon_512x512@2x.png"
rm -f "$iconset/icon_64x64.png"
iconutil -c icns "$iconset" -o "$app/Contents/Resources/DiskAtlas.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Disk Atlas</string>
    <key>CFBundleDisplayName</key><string>Disk Atlas</string>
    <key>CFBundleIdentifier</key><string>org.diskatlas.app</string>
    <key>CFBundleExecutable</key><string>disk-atlas</string>
    <key>CFBundleIconFile</key><string>DiskAtlas</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$base</string>
    <key>CFBundleVersion</key><string>$base</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key><string>Folder</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array><string>public.folder</string></array>
        </dict>
    </array>
    <key>NSHighResolutionCapable</key><true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHumanReadableCopyright</key><string>Copyright (C) 2026 Julian A. Loy. GPL-3.0-or-later.</string>
</dict>
</plist>
PLIST

codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$work/dmg/Applications"
out="$dist/disk-atlas-$version-macos-$arch.dmg"
rm -f "$out"
hdiutil create -quiet -volname "Disk Atlas" -srcfolder "$work/dmg" -ov -format UDZO "$out"
rm -rf "$work"
ls -l "$out"
