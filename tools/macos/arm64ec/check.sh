#!/bin/sh
# Run the x64 and ARM64EC implementations in one process with synthetic
# data. Keep Wine, the executable and the DLL away from any play profile.
set -eu
cd "$(dirname "$0")/../../.."
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:$PATH"
# Use the launcher's loader and GPTK lookup, including the cached Wine app.
runtime="$(/usr/bin/python3 -B -c '
import sys
sys.path.insert(0, "tools/macos")
import translator
try:
    wine, lib, _ = translator.resolve_runtime(translator.CROSS, {})
except (OSError, ValueError) as exc:
    sys.exit(str(exc))
print(wine)
print(lib)
')"
WINE="$(printf '%s\n' "$runtime" | head -n 1)"
VODKA_GPTK_LIB="$(printf '%s\n' "$runtime" | tail -n 1)"
export WINE VODKA_GPTK_LIB
export VODKA_COMPARE_TRANSLATOR=crossarch WINE_4K_PAGES=1 GRAPHICS_BACKEND=d3dmetal
export D3DMETAL_RUNTIME_DIR="$VODKA_GPTK_LIB"
export LARP_MACOS_HOME="$PWD/target/macos/arm64ec/check"
export WINEPREFIX="$LARP_MACOS_HOME/prefix"
. tools/macos/env.sh
target=x86_64-pc-windows-gnullvm
cargo build --locked --target "$target" -p larp-formats --example check_arm64ec
cp target/macos/arm64ec/vodka_arm64ec.dll "$LARP_MACOS_HOME/"
cp "target/$target/debug/examples/check_arm64ec.exe" "$LARP_MACOS_HOME/"
"$WINE" reg.exe add 'HKLM\Software\Microsoft\Wow64\amd64' /ve /t REG_SZ /d libcrossarchitecture.dll /f
export LARP_MACOS_EC_RECORDS=1
exec "$WINE" "$LARP_MACOS_HOME/check_arm64ec.exe"
