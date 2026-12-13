#!/usr/bin/env bash
# Run cargo for the workspace inside WSL, where its `X:/...` path dependencies do not resolve.
#   wsl -d kali-linux -u julian -- bash /mnt/x/.../tools/y4/wsl-cargo.sh test -p disk-atlas-lib --lib cdrom
# The workspace names its atlas-* crates with absolute Windows paths ("X:/Documents/..."). Cargo reads
# those as paths relative to the manifest, so a copy of the tracked files under $WS with a symlink
# `X:` -> /mnt/x makes every one of them resolve to the same crates. The copy is refreshed on each
# run (tracked and new files, not ignored ones; a file removed from the tree stays in the copy); the target directory stays in $HOME.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
WS="${WSL_CARGO_WS:-$HOME/y4-ws}"
mkdir -p "$WS"
# A worktree's .git file names its parent with an `X:/` path, so WSL's git cannot read it: use the Windows git.
git.exe -C "$(wslpath -w "$here")" ls-files -z --cached --others --exclude-standard | rsync -a --from0 --files-from=- "$here/" "$WS/"
ln -sfn /mnt/x "$WS/X:"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/y4-ws-target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}"
cd "$WS"
exec cargo "$@"
