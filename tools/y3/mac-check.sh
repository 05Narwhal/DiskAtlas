#!/bin/bash
# Mac run for the APFS writer (design y3-apfs-write.md 9.3). NOT DRIVEN: written on Windows,
# never run on a Mac yet. APFS writing stays behind Experimental until this run is clean.
#
#   tools/y3/mac-check.sh <folder>            check every <name>.img with a <name>.expect.json in it
#   tools/y3/mac-check.sh --make <folder>     make containers on this Mac (clones, hard links,
#                                             extended attributes, a snapshot when the system can)
#                                             for the measurements of the design's 7.3, with
#                                             their .expect.json, to be read in Disk Atlas
#
# A check: attach the image read-only without mounting, fsck_apfs -n on every volume, mount each
# volume read-only, list it (path, kind, size, POSIX cksum) the way Disk Atlas's harness did
# (`atlas-apfs`, write::macqueue) and compare with the .expect.json, detach. Any difference or any
# fsck_apfs complaint is a failure; the exit code is the number of failed images.
set -u

list_tree() {  # list_tree <mount point> -> sorted entry lines, as the .expect.json has them
    local root="$1"
    (cd "$root" && find . -mindepth 1 \
        ! -path './.fseventsd*' ! -path './.Spotlight-V100*' ! -path './.Trashes*' \
        ! -path './.DocumentRevisions-V100*' ! -path './.TemporaryItems*' | sed 's|^\./||' |
        while IFS= read -r path; do
            if [ -L "$path" ]; then
                printf '{"path":"%s","kind":"other"}\n' "$path"
            elif [ -d "$path" ]; then
                printf '{"path":"%s","kind":"dir"}\n' "$path"
            else
                size=$(stat -f %z "$path")
                sum=$(cksum < "$path" | awk '{print $1}')
                printf '{"path":"%s","kind":"file","size":%s,"cksum":%s}\n' "$path" "$size" "$sum"
            fi
        done) | LC_ALL=C sort
}

expect_lines() {  # expect_lines <file> -> the entries of an .expect.json, sorted, no commas
    grep '^{"path"' "$1" | sed 's/,$//' | LC_ALL=C sort
}

check_one() {
    local img="$1" expect="${1%.img}.expect.json" fail=0 attach disk id mp
    [ -f "$expect" ] || { echo "SKIP $img: no .expect.json"; return 0; }
    attach=$(hdiutil attach -readonly -nomount -imagekey diskimage-class=CRawDiskImage "$img") || {
        echo "FAIL $img: hdiutil attach"; return 1; }
    disk=$(echo "$attach" | awk 'NR==1{print $1}')
    # The container's volumes: every APFS Volume line diskutil lists under the image.
    local ids
    ids=$(diskutil list "$disk" | awk '/APFS Volume/ {print $NF}')
    if [ -z "$ids" ]; then
        echo "FAIL $img: no APFS volume under $disk"; fail=1
    fi
    for id in $ids; do
        if ! fsck_apfs -n "/dev/$id"; then echo "FAIL $img: fsck_apfs -n /dev/$id"; fail=1; fi
        diskutil mount readOnly "/dev/$id" > /dev/null || { echo "FAIL $img: mount $id"; fail=1; continue; }
        mp=$(diskutil info "$id" | awk -F': *' '/Mount Point/ {print $2}')
        if [ -z "$mp" ]; then echo "FAIL $img: $id has no mount point"; fail=1; continue; fi
        if ! diff <(list_tree "$mp") <(expect_lines "$expect"); then
            echo "FAIL $img: the files of $id differ from $expect (< Mac, > expected)"; fail=1
        fi
        diskutil unmount "/dev/$id" > /dev/null
    done
    hdiutil detach "$disk" > /dev/null
    [ "$fail" -eq 0 ] && echo "ok   $img"
    return "$fail"
}

make_containers() {
    local out="$1" name img disk mp
    mkdir -p "$out"
    name="mac-made"
    img="$out/$name.dmg"
    rm -f "$img"
    hdiutil create -size 64m -fs APFS -volname MacMade -type UDIF "$img" > /dev/null || exit 1
    disk=$(hdiutil attach "$img" | awk '/APFS/ {print $1; exit}')
    mp=$(diskutil info "$disk" | awk -F': *' '/Mount Point/ {print $2}')
    [ -n "$mp" ] || { echo "no mount point for $disk"; exit 1; }
    mkdir -p "$mp/Documents/Deep"
    printf 'hello from a Mac\n' > "$mp/Documents/hello.txt"
    cp -c "$mp/Documents/hello.txt" "$mp/Documents/hello clone.txt"        # a clone
    ln "$mp/Documents/hello.txt" "$mp/Documents/Deep/hello link"           # a hard link
    ln -s hello.txt "$mp/Documents/symlink"                                # a symbolic link
    xattr -w user.note 'a note' "$mp/Documents/hello.txt"                  # an extended attribute
    head -c 300000 /dev/urandom > "$mp/data.bin"
    cp -c "$mp/data.bin" "$mp/data clone.bin"
    # A snapshot (macOS 12 and later); the measurement of 7.3 wants one made before a delete.
    diskutil apfs addSnapshot "$disk" -name before-delete 2>/dev/null ||
        echo "note: this macOS could not take a snapshot; make one by hand if the measurement needs it"
    rm "$mp/data.bin" "$mp/Documents/hello.txt"                            # data a snapshot keeps
    sync
    list_tree "$mp" > "$out/$name.lines"
    {
        printf '{"volume":"MacMade","entries":[\n'
        sed '$!s/$/,/' "$out/$name.lines"
        printf ']}\n'
    } > "$out/$name.expect.json"
    rm -f "$out/$name.lines"
    hdiutil detach "$disk" > /dev/null
    echo "made $img and its .expect.json; open the .dmg in Disk Atlas and compare"
}

if [ "${1:-}" = "--make" ]; then
    [ -n "${2:-}" ] || { echo "usage: $0 --make <folder>"; exit 2; }
    make_containers "$2"
    exit 0
fi
[ -d "${1:-}" ] || { echo "usage: $0 [--make] <folder>"; exit 2; }
failed=0
for img in "$1"/*.img; do
    [ -e "$img" ] || { echo "no .img in $1"; exit 2; }
    check_one "$img" || failed=$((failed + 1))
done
echo "$failed image(s) failed"
exit "$failed"
