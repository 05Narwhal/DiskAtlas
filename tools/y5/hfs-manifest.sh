#!/bin/bash
# Disk Atlas Y5 N4: run inside tools/y5/hfs-kernel.sh: the kernel's view of the mounted volume as
# a disk-atlas manifest (the format of tools/conformance/manifest-linux.sh, which forks several
# processes per file and takes many minutes in an emulated guest; this one reads them in batches).
# A file's resource fork length is what the Linux driver shows at <file>/rsrc.
set -eu
cd "$MNT"

enc() {
    local s="$1"
    s=${s//%/%25}
    s=${s//$'\t'/%09}
    s=${s//$'\n'/%0A}
    s=${s//$'\r'/%0D}
    ENC="$s"
}

# cksum of every regular file, in one process per batch: "<crc> <length> <path>". cksum marks a
# name holding a backslash with a leading '\' and doubles the backslashes.
declare -A SUM
while IFS= read -r line; do
    esc=
    [ "${line:0:1}" = '\' ] && { line="${line:1}"; esc=1; }
    crc="${line%% *}"
    rest="${line#* }"
    path="${rest#* }"
    [ -n "$esc" ] && path="${path//\\\\/\\}"
    SUM["$path"]="$crc ${rest%% *}"
done < <(find . -mindepth 1 -type f -print0 | xargs -0 -r cksum)

declare -A RSRC
while IFS= read -r -d '' path && IFS= read -r -d '' len; do
    RSRC["${path%/rsrc}"]="$len"
done < <(find . -mindepth 1 -type f -printf '%p/rsrc\0' | xargs -0 -r stat --printf '%n\0%s\0' 2>/dev/null || true)

{
printf '# disk-atlas manifest v1\t%s\n' native
find . -mindepth 1 -printf '%y\0%P\0%s\0%m\0%U\0%G\0%Ts\0%l\0' |
    while IFS= read -r -d '' y && IFS= read -r -d '' rel && IFS= read -r -d '' size &&
        IFS= read -r -d '' mode && IFS= read -r -d '' uid && IFS= read -r -d '' gid &&
        IFS= read -r -d '' mtime && IFS= read -r -d '' target; do
        case "$y" in f | d | l) ;; *) continue ;; esac
        rsrc=0 crc=- len=- tgt=-
        case "$y" in
            d) size=- rsrc=- ;;
            f)
                read -r crc len <<< "${SUM["./$rel"]}"
                rsrc="${RSRC["./$rel"]:-0}"
                ;;
            l)
                enc "$target"
                tgt="$ENC"
                ;;
        esac
        enc "$rel"
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
            "$y" "$ENC" "$size" "$rsrc" "$mode" "$uid" "$gid" "$mtime" "$crc" "$len" "$tgt"
    done | LC_ALL=C sort -t $'\t' -k2,2
} > "$OUT/manifest"
