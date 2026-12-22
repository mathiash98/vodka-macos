#!/bin/sh
# Apply to a source checkout BEFORE building Wine. Never modify an installed app.
set -eu
usage() {
    echo "Usage: $0 --check|--apply /path/to/wine-source" >&2
    exit 2
}
[ "$#" -eq 2 ] || usage
case "$1" in --check|--apply) ;; *) usage ;; esac
file="$(cd "$(dirname "$0")" && pwd -P)/patches/ntdll-wait-backoff.patch"
cd "$2"
[ -f dlls/ntdll/sync.c ] && [ ! -L dlls/ntdll/sync.c ] || usage
if git apply --reverse --check "$file" 2>/dev/null; then
    echo 'Address queue backoff is already present.'
    exit 0
fi
git apply --check "$file"
if [ "$1" = --apply ]; then
    git apply "$file"
    git apply --reverse --check "$file"
    echo 'Address queue backoff applied to Wine source. Rebuild the matching Wine runtime.'
else
    echo 'Wine source accepts the address queue backoff.'
fi
