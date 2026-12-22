#!/bin/sh
set -eu
. "$(dirname "$0")/env.sh"
vodka_toolchain
cd "$ROOT"
# Both host architectures compile replacement shaders with the selected
# D3DMetal compiler. Set up DXC even on a first build with no shader cache.
if [ "${1:-}" = --arm64ec ]; then
    exec bash tools/macos/arm64ec/host.sh release
fi
profile="${VODKA_PROFILE:-release}"
# Cargo profiles select code generation. The diagnostic counters also
# require the matching feature, in their own output directory.
set -- --locked --profile "$profile" --target "$TARGET" -p larp --bin vodka
if [ "$profile" = diag ]; then
    set -- "$@" --features diagnostics
fi
cargo build "$@"
