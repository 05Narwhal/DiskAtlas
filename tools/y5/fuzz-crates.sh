#!/bin/bash
# Disk Atlas Y5 A2: runs the crate-own cargo-fuzz targets of atlas-partition, atlas-archive,
# atlas-luks and atlas-veracrypt (the four crates that had their targets only in the app's fuzz
# folder) in WSL, from a native copy (the sanitizer build is slow on /mnt/x).
#
#   wsl -d kali-linux -u julian --exec bash <repo>/tools/y5/fuzz-crates.sh [seconds, default 600] [seeds dir] [one target name]
#
# Copies the Libraries/Rust crates it needs (no target folders, no .git) to ~/y5a-fuzz, builds
# each target with nightly and cargo-fuzz and runs it for the time given. Corpus, logs and
# artifacts stay in ~/y5a-fuzz (never in a repository). A seed folder holds <target>/<file>
# (the app's `write_fuzz_seeds` test makes them: partition_map, luks_mount, veracrypt_mount).
# One summary line per target in ~/y5a-fuzz/summary.txt; exit 1 when any target failed.
set -u
export PATH="$HOME/.cargo/bin:$PATH"
SECS="${1:-600}"
SEEDS="${2:-}"
ONLY="${3:-}" # optional: one target name (partition read, ...) to run alone
SRC="${RUST_LIBS:-/mnt/x/Documents/Coding/Projects/Libraries/Rust}"
WS="$HOME/y5a-fuzz"
mkdir -p "$WS"
copy() { # copy <source folder name> <name in the workspace>
    mkdir -p "$WS/$2"
    rsync -a --delete --exclude target --exclude .git --exclude corpus --exclude artifacts "$SRC/$1/" "$WS/$2/"
}
copy atlas-fs-core-y5a atlas-fs-core
: > "$WS/summary.txt"
FAILED=0
run() { # run <crate> <target> <seed folder name>
    local crate="$1" target="$2" seeds="$3"
    [ -n "$ONLY" ] && [ "$ONLY" != "$target" ] && return 0
    copy "$crate-y5a" "$crate"
    local dir="$WS/$crate/fuzz" corpus="$WS/corpus/$crate-$target"
    mkdir -p "$corpus"
    local extra=() sd="$SEEDS"
    # A crate with its own seed generator (tests/fuzz_seeds.rs, `write_fuzz_seeds`) makes its seeds here (Y5 A6).
    if [ -f "$WS/$crate/tests/fuzz_seeds.rs" ]; then
        ( cd "$WS/$crate" && DISK_ATLAS_FUZZ_SEEDS="$WS/seeds" cargo test --features test-util --test fuzz_seeds -- --ignored write_fuzz_seeds ) \
            > "$WS/$crate-seeds.log" 2>&1 < /dev/null && { sd="$WS/seeds"; seeds="${crate#atlas-}_$target"; }
    fi
    [ -n "$sd" ] && [ -d "$sd/$seeds" ] && extra=("$sd/$seeds")
    ( cd "$WS/$crate" && cargo fuzz run --fuzz-dir fuzz "$target" "$corpus" "${extra[@]}" \
        -- -max_total_time="$SECS" -max_len=1048576 -timeout=10 -rss_limit_mb=2048 ) \
        > "$WS/$crate-$target.log" 2>&1 < /dev/null
    local rc=$?
    local stats
    stats=$(grep -E '^#[0-9]+.*(DONE|cov:)' "$WS/$crate-$target.log" | tail -1 | cut -c1-110)
    if [ "$rc" -eq 0 ]; then
        echo "ok     $crate $target ($SECS s) $stats" | tee -a "$WS/summary.txt"
    else
        echo "FAILED $crate $target (rc $rc) see $WS/$crate-$target.log" | tee -a "$WS/summary.txt"
        FAILED=1
    fi
}
run atlas-partition read partition_map
run atlas-archive parse archive_misc
run atlas-luks unlock luks_mount
run atlas-veracrypt unlock veracrypt_mount # its own generator (tests/fuzz_seeds.rs) wins: veracrypt_unlock
run atlas-veracrypt header veracrypt_header # no key derivation: the decrypted-header parser with its CRCs fixed up (fast)
exit "$FAILED"
