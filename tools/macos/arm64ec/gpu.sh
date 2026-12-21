#!/bin/bash
# Experimental: link the real Rust upload planner and D3D12 command encoder
# into the CrossArch DLL. Never replace the launcher's installed DLL.
set -euo pipefail
cd "$(dirname "$0")/../../.."
: "${VODKA_LLVM_MINGW:?Set VODKA_LLVM_MINGW to the LLVM-MinGW installation}"
: "${VODKA_ARM64EC_SDK:?Set VODKA_ARM64EC_SDK to the extracted Windows import libraries}"
bin=$VODKA_LLVM_MINGW/bin
sdk=$VODKA_ARM64EC_SDK
export CC_arm64ec_pc_windows_msvc="$bin/arm64ec-w64-mingw32-clang"
export CXX_arm64ec_pc_windows_msvc="$bin/arm64ec-w64-mingw32-clang++"
export AR_arm64ec_pc_windows_msvc="$bin/llvm-lib"
export ARFLAGS_arm64ec_pc_windows_msvc="-machine:arm64ec"
export CARGO_TARGET_ARM64EC_PC_WINDOWS_MSVC_LINKER="$bin/lld-link"
target=arm64ec-pc-windows-msvc
out=target/macos/arm64ec/renderer
root=${LARP_DEFLATE_SRC:-third-party/libdeflate-1.27}
mkdir -p "$out"
tmp=$(mktemp -d "$PWD/$out/build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
# Use one CRT and one set of hybrid dispatch thunks. Microsoft's ARM64EC
# runtime supplies them, so linking libmingwex here would define them twice.
args=(-L "native=$sdk/crt/lib/arm64ec" -L "native=$sdk/sdk/lib/um/arm64" -L "native=$sdk/sdk/lib/ucrt/arm64")
for lib in libc++.a libc++abi.a libunwind.a libuuid.a; do
    args+=(-C "link-arg=$("$CXX_arm64ec_pc_windows_msvc" -print-file-name="$lib")")
done
args+=(-C link-arg=legacy_stdio_definitions.lib)
for src in tools/macos/arm64ec/kernels.c "$root"/lib/{utils,arm/cpu_features,deflate_decompress,zlib_decompress,adler32}.c; do
    obj="$tmp/${src##*/}.obj"
    "$CC_arm64ec_pc_windows_msvc" -O3 -include tools/macos/arm64ec/arch.h -std=c11 -I"$root" -c "$src" -o "$obj"
    args+=(-C "link-arg=$obj")
done
cargo rustc --locked --target "$target" -p larp-gpu --lib --release --crate-type cdylib -- "${args[@]}"
cp "${CARGO_TARGET_DIR:-target}/$target/release/larp_gpu.dll" "$tmp/vodka_arm64ec.dll"
mv "$tmp/vodka_arm64ec.dll" "$out/"
echo "$out/vodka_arm64ec.dll"
