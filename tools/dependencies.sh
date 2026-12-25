#!/usr/bin/env bash
# Downloads shared by package-linux.sh and package-macos.sh (Windows has tools/dependencies.ps1).
# Source it with $CACHE set to the download folder. To update one, change the URL and the hash
# together (the hash of a new download is printed on a mismatch).
#
# What ships, and why these builds:
#   PDFium     bblanchon/pdfium-binaries chromium/8165, the same release as the Windows installer.
#              macOS gets the universal build (arm64 + x64 in one library).
#   ffmpeg     Linux: John Van Sickle's static GPL build (the "release" address is rolling: when
#                      a new release replaces it the hash check below fails and the pin is updated).
#              macOS: evermeet.cx (x64) and osxexperts.net (arm64) static builds, 9.1.
#              Disk Atlas runs them as separate programs; THIRD-PARTY.md lists each source.

PDFIUM_LINUX_X64_URL='https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8165/pdfium-linux-x64.tgz'
PDFIUM_LINUX_X64_SHA256='ba7865e16c0271daab75256790be06c26272190afe6e2a70eae0bb39bb99089c'
PDFIUM_MAC_UNIV_URL='https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8165/pdfium-mac-univ.tgz'
PDFIUM_MAC_UNIV_SHA256='80d88c4bec1876e04448523b76d1a70ece00bbc33e15301419d4fb9d2f8cc895'

FFMPEG_LINUX_X64_URL='https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz'
FFMPEG_LINUX_X64_SHA256='abda8d77ce8309141f83ab8edf0596834087c52467f6badf376a6a2a4c87cf67'

FFMPEG_MAC_X64_URL='https://evermeet.cx/ffmpeg/ffmpeg-9.1.zip'
FFMPEG_MAC_X64_SHA256='9962f7b3c01af9ac89673c91df9ef998343a280ac0857c295e2d2a301820598a'
FFPROBE_MAC_X64_URL='https://evermeet.cx/ffmpeg/ffprobe-9.1.zip'
FFPROBE_MAC_X64_SHA256='fe81b028c213d6387a5c6b315692b3ceddcd31eb6dae55bbcae257a862573918'
FFMPEG_MAC_ARM64_URL='https://www.osxexperts.net/ffmpeg91arm.zip'
FFMPEG_MAC_ARM64_SHA256='2d645bb619ba294ae7a4f7a01aa251d549610bfdcd82c7ec03fc963afcb59d5a'
FFPROBE_MAC_ARM64_URL='https://www.osxexperts.net/ffprobe91arm.zip'
FFPROBE_MAC_ARM64_SHA256='32e8c86f5373dacdfddb30724342b11ef07dfdbfaa2f8062912e8d719f979c7e'

# The tool that turns an AppDir into an AppImage (Linux packaging only).
APPIMAGETOOL_URL='https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage'
APPIMAGETOOL_SHA256='ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0'

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# fetch <url> <sha256> <file name>: prints the path of the verified download in $CACHE.
fetch() {
    local url=$1 want=$2 name=$3 path try got
    mkdir -p "$CACHE"
    path="$CACHE/$name"
    for try in 1 2 3 4; do
        if [ ! -f "$path" ]; then
            echo "downloading $name (try $try)" >&2
            # Time limits: a host that stops answering must fail the job, not hang it (2026-12-14: 6 h
            # after a 429). --retry waits and tries again after a 429 or a 5xx; --retry-max-time bounds those
            # waits, which otherwise follow the server's Retry-After (26.2.0-beta: 38 min of silence).
            curl -fsSL --connect-timeout 30 --max-time 900 --speed-limit 10000 --speed-time 120 \
                --retry 4 --retry-delay 30 --retry-max-time 120 -o "$path" "$url" || { rm -f "$path"; continue; }
        fi
        got=$(sha256_of "$path")
        if [ "$got" = "$want" ]; then printf '%s\n' "$path"; return 0; fi
        echo "hash of $name is $got, expected $want" >&2
        rm -f "$path"
    done
    echo "could not fetch a verified $name" >&2
    return 1
}
