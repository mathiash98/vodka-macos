#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the library that runs AMD Redstone's two networks on the Neural Engine (tools/metal/bridge/redstone-neural.h):
#   tools/macos/redstone/engine.sh FILE.dylib
# Only for arm64: under Rosetta macOS gives the Neural Engine to nobody. It stands alone, so that Core ML is only loaded by who opens it (redstone-engine.h).
set -e
to="$1"
[ -n "$to" ] || { echo "usage: $0 FILE.dylib" >&2; exit 2; }
here="$(cd "$(dirname "$0")" && pwd)"
echo '#include "redstone-neural.h"' | /usr/bin/clang++ -arch arm64 -std=c++20 -mmacosx-version-min=15.0 -O2 -fobjc-arc -fvisibility=hidden -Wall -Wextra -DREDSTONE_ENGINE \
    -I"$here" -dynamiclib -install_name @rpath/redstone-engine.dylib -x objective-c++ - -framework CoreML -framework CoreVideo -framework IOSurface \
    -framework Foundation -o "$to"
