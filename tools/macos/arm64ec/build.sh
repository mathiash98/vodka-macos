#!/bin/sh
# Build just the native CrossArch DLL. No new Wine prefix or Microsoft SDK required.
set -eu
cd "$(dirname "$0")/../../.."
cc="${VODKA_LLVM_MINGW:+$VODKA_LLVM_MINGW/bin/}arm64ec-w64-mingw32-clang"
command -v "$cc" >/dev/null || { echo 'Set VODKA_LLVM_MINGW to an llvm-mingw installation with ARM64EC.' >&2; exit 1; }
root="${LARP_DEFLATE_SRC:-third-party/libdeflate-1.27}"
out=target/macos/arm64ec
mkdir -p "$out"
tmp=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
"$cc" -O3 -include tools/macos/arm64ec/arch.h -std=c11 -shared -static -I"$root" -o "$tmp/vodka_arm64ec.dll" \
    tools/macos/arm64ec/kernels.c "$root"/lib/utils.c "$root"/lib/arm/cpu_features.c \
    "$root"/lib/deflate_decompress.c "$root"/lib/zlib_decompress.c "$root"/lib/adler32.c
mv "$tmp/vodka_arm64ec.dll" "$out/"
