#!/usr/bin/env bash
# Prints the CHANGELOG.md section for one version (X7 U4): the lines between its `## ` heading
# and the next one, for use as the GitHub release notes.
#
#   tools/changelog-notes.sh 26.1.0-beta [CHANGELOG.md]
#
# Exit 1 with no output when there is no such section, so the release workflow can say so.
set -euo pipefail
version=${1:?usage: changelog-notes.sh <version> [file]}
file=${2:-$(dirname "$0")/../CHANGELOG.md}
[ -f "$file" ] || exit 1
notes=$(awk -v v="$version" '
    /^## / {
        if (on) exit
        heading = $0
        sub(/^## +\[?/, "", heading)
        sub(/[] ].*$/, "", heading)
        if (heading == v) { on = 1; next }
    }
    on { print }
' "$file")
# Trim blank lines at both ends.
notes=$(printf '%s\n' "$notes" | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}')
[ -n "$notes" ] || exit 1
printf '%s\n' "$notes"
