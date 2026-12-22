#!/bin/sh
# Sourced from the tools/macos entry points.
ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
export TARGET=x86_64-pc-windows-gnullvm
export PATH="$HOME/.cargo/bin:$PATH"
export LARP_MACOS_HOME="${LARP_MACOS_HOME:-$HOME/.cache/vodka-macos}"
export WINEPREFIX="${WINEPREFIX:-$LARP_MACOS_HOME/wineprefix}"
mkdir -p "$LARP_MACOS_HOME" "$(dirname "$WINEPREFIX")"

if [ -z "${WINE:-}" ]; then
    for candidate in "$ROOT/target/wine-cx/bin/wine" \
        "$ROOT/../zzoko-larp-macos/macos/cxroot-gptk4/Contents/SharedSupport/CrossOver/bin/wine"; do
        if [ -x "$candidate" ]; then WINE="$candidate"; break; fi
    done
fi
[ -x "${WINE:-}" ] || { echo "Set WINE to a Wine executable with D3DMetal 4.0b3 or newer" >&2; exit 1; }
wine_root="$(cd "$(dirname "$WINE")/.." && pwd -P)"
WINE_LIB="${VODKA_GPTK_LIB:-$wine_root/lib}"
case "$wine_root" in
    */Contents/SharedSupport/CrossOver|*/Contents/SharedSupport/"CrossOver Preview"|*/Contents/SharedSupport/CrossOver-Preview)
        cx_bundle=1 ;;
    *) cx_bundle=0 ;;
esac
if [ -d "$wine_root/lib64/apple_gptk" ] || [ "$cx_bundle" = 1 ]; then
    [ -x "$wine_root/bin/wineloader" ] || {
        echo "Missing executable CrossOver loader in $wine_root/bin" >&2
        exit 1
    }
    WINE_LIB="${VODKA_GPTK_LIB:-$wine_root/lib64/apple_gptk}"
    # Use the loader directly. CrossOver's Perl front end selects a managed
    # bottle and resets DLL overrides, even with WINEPREFIX set.
    WINE="$wine_root/bin/wineloader"
    export CX_ROOT="$wine_root" CX_HOME="$LARP_MACOS_HOME" CX_GRAPHICS_BACKEND=d3dmetal
    export CX_APPLEGPTK_LIBD3DSHARED_PATH="$WINE_LIB/external/libd3dshared.dylib"
    export WINEDLLPATH="$WINE_LIB/wine:$wine_root/lib/wine"
    export WINELOADER="$WINE" WINESERVER="$wine_root/bin/wineserver"
elif [ -n "${VODKA_GPTK_LIB:-}" ]; then
    export WINEDLLPATH="$WINE_LIB/wine:$wine_root/lib/wine"
fi
export WINE
resources="$WINE_LIB/external/D3DMetal.framework/Versions/A/Resources"
metal_version="$(plutil -extract CFBundleShortVersionString raw "$resources/Info.plist" 2>/dev/null || true)"
if ! printf '%s\n' "$metal_version" | awk -F '[.b]' '
    /^[0-9]+\.[0-9]+(b[0-9]+)?$/ && ($1 > 4 || ($1 == 4 && ($2 > 0 || NF == 2 || $3 >= 3))) { ok=1 }
    END {exit !ok}'; then
    echo "Need D3DMetal 4.0b3 or newer in $WINE_LIB (found $metal_version)" >&2
    exit 1
fi
export LARP_D3DMETAL_VERSION="$metal_version"
# Apple's evaluator may ship the NGX implementation under a descriptive
# name only. Stage its loader aliases outside the mounted redistributable.
unix_arch=x86_64
if [ "${VODKA_COMPARE_TRANSLATOR:-}" = crossarch ]; then
    unix_arch=aarch64
    unset ROSETTA_ADVERTISE_AVX
else
    export ROSETTA_ADVERTISE_AVX=1
fi
core="$WINE_LIB/wine/$unix_arch-windows/nvngx-on-metalfx.dll"
if [ -f "$core" ] && [ ! -f "$WINE_LIB/wine/$unix_arch-windows/nvngx.dll" ]; then
    aliases="$LARP_MACOS_HOME/gptk-aliases/$metal_version"
    mkdir -p "$aliases/$unix_arch-windows" "$aliases/$unix_arch-unix"
    ln -sf "$core" "$aliases/$unix_arch-windows/nvngx.dll"
    ln -sf "$WINE_LIB/external/libd3dshared.dylib" "$aliases/$unix_arch-unix/nvngx.so"
    export WINEDLLPATH="$aliases${WINEDLLPATH:+:$WINEDLLPATH}"
fi
if [ "$unix_arch" = aarch64 ] && [ -n "${VODKA_AUDIO_DRIVER_ROOT:-}" ]; then
    export WINEDLLPATH="$VODKA_AUDIO_DRIVER_ROOT${WINEDLLPATH:+:$WINEDLLPATH}"
fi
export WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d;d3d12,d3d12core,dxgi=b;winemenubuilder.exe=d${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
export WINEDEBUG="${WINEDEBUG:--all}" WINEMSYNC="${WINEMSYNC:-1}"
export D3DM_SUPPORT_DXR="${D3DM_SUPPORT_DXR:-1}"

# D3DMetal checks for names next to the executable. It supplies the actual
# NGX code itself. Never truncate a DLL or follow a dangling symlink.
vodka_ngx_markers() {
    for marker in "$1/nvngx_dlss.dll" "$1/nvngx_dlssg.dll"; do
        if [ ! -e "$marker" ] && [ ! -L "$marker" ]; then
            (set -C; : > "$marker") || [ -f "$marker" ] || return 1
        fi
    done
}

vodka_toolchain() {
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS="${CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS:--C target-cpu=x86-64-v3}"
    export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
    if [ -z "${DXC:-}" ]; then
        export DXC_LIB="${DXC_LIB:-$resources/libdxcompiler.dylib}"
        export DXC="$ROOT/target/macos/dxc-d3dmetal"
        src="$ROOT/tools/macos/dxc-d3dmetal.cpp"
        if [ ! -x "$DXC" ] || [ "$src" -nt "$DXC" ]; then
            mkdir -p "$ROOT/target/macos"
            /usr/bin/clang++ -arch x86_64 -std=c++17 -O2 -o "$DXC" "$src"
        fi
    fi
}
