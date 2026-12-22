#!/bin/sh
root="$(cd "$(dirname "$0")" && pwd -P)" || exit 1
/bin/sh "$root/start-macos.sh" "$@" || {
    printf '\nVODKA stopped. Check the message above, or run sh ./start-macos.sh --help from the VODKA folder.\n'
    if [ -t 0 ]; then
        printf 'Press Return to close this window. '
        read -r answer
    fi
    exit 1
}
