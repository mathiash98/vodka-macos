#!/bin/sh
# Build the Windows CLI and forward arguments to it under Wine.
set -eu
. "$(dirname "$0")/env.sh"
if [ "${VODKA_SKIP_BUILD:-0}" != 1 ]; then
    "$ROOT/tools/macos/build.sh"
fi
bin="$ROOT/target/$TARGET/${VODKA_PROFILE:-release}"
if [ -n "${VODKA_COMPARE_TRANSLATOR:-}" ] && [ -n "${VODKA_COMPARE_BIN:-}" ]; then
    bin="$VODKA_COMPARE_BIN"
fi
windows() { printf 'Z:%s' "$1" | tr / '\134'; }
mkdir -p "$LARP_MACOS_HOME/cache/d3dmetal-$metal_version/pipelines" "$LARP_MACOS_HOME/data"
export LARP_CACHE_DIR="${LARP_CACHE_DIR:-$(windows "$LARP_MACOS_HOME/cache/d3dmetal-$metal_version")}"
export LARP_DATA_DIR="${LARP_DATA_DIR:-$(windows "$LARP_MACOS_HOME/data")}"
if [ -n "${LARP_PHOTO_DIR:-}" ]; then
    case "$LARP_PHOTO_DIR" in
        /*)
            # The title checks the repository boundary before creating this folder.
            export LARP_PHOTO_DIR="$(windows "$LARP_PHOTO_DIR")"
            ;;
    esac
fi
export LARP_SHADER_REPLACE="${LARP_SHADER_REPLACE:-$(windows "$ROOT/target/shader-replace")}"

default_console=series-s
if [ "${1:-}" = run ]; then
    # The regular Rosetta launcher bypasses translator.py. Never mark a
    # translator comparison or a measured route as interactive play.
    if [ -z "${VODKA_COMPARE_TRANSLATOR:-}" ] && [ -z "${LARP_MACOS_BENCHMARK:-}" ]; then
        export VODKA_PLAY_PRESET=rosetta
    fi
    # Insert the default before any title arguments following "--".
    console=$default_console
    for arg do
        case "$arg" in
            --console|--console=*) console=; break ;;
            --) break ;;
        esac
    done
    if [ -n "$console" ]; then
        shift
        set -- run --console "$console" "$@"
    fi
fi
# Only this launcher may request a binary stdin stream. A normal launch
# must not block on stdin inherited from Terminal or an unrelated pipeline.
unset LARP_MACOS_PREWARM_STREAM
native_game=
if [ "${1:-}" = prewarm ]; then
    # VODKA 0.9 keys prepared pipelines by console. Match the run default
    # instead of inheriting prepare-shaders' Series X default.
    case "$#/${3:-}/${4:-}" in
        2//) console=$default_console ;;
        4/--console/series-s|4/--console/series-x) console=$4 ;;
        *) echo 'Usage: vodka.sh prewarm GAME [--console series-s|series-x]' >&2; exit 2 ;;
    esac
    if [ "${LARP_MACOS_NATIVE_PREWARM:-0}" = 1 ]; then
        native_game=$2
    fi
    # Include containers captured in previous runs. The scanner deduplicates
    # these against the unpacked game and any packed SGD5 records.
    set -- prepare-shaders --pipelines --console "$console" "$2" "$LARP_CACHE_DIR\pipelines\created-shaders.bin"
fi
if [ "${1:-}" = run ] || [ "${1:-}" = prepare-shaders ]; then
    # CrossOver resolves the stock server relative to its signed loader.
    # Opt in to the indexed server for the VODKA prefix only.
    server="$ROOT/target/macos/wine-view-tree/build/server/wineserver"
    if [ "${VODKA_VIEW_TREE:-0}" = 1 ] && [ -x "$server" ] &&
        [ "$WINEPREFIX" = "$LARP_MACOS_HOME/wineprefix" ] &&
        [ "$("$WINE" --version)" = wine-11.0-8726-g2e2f5fca349 ]; then
        if "$server" -p10; then
            echo "VODKA started the indexed Wine server for this prefix" >&2
        elif [ "$?" = 2 ]; then
            echo "VODKA reusing the active Wine server for this prefix" >&2
        else
            echo "Indexed Wine server could not start" >&2
            exit 1
        fi
    fi
    # On the M5 Pro with GPTK 4.0b3, Metal 4 queue faults stopped
    # presentation in the world. Metal 3 retains DXR and MetalFX.
    export D3DM_MTL4="${D3DM_MTL4:-0}"
    # A successful resource creation alone doesn't prove the SRV reads
    # the right bits. Test in a separate process before entering the title.
    case "${1:-}/${LARP_MACOS_LIGHTING_VIEWS:-auto}/$D3DM_MTL4" in
        # The verified result includes the selected D3DM_MTL4 value.
        run/auto/0|run/auto/1)
            if /usr/bin/python3 -B "$ROOT/tools/macos/lighting.py" "$WINE_LIB"; then
                export LARP_MACOS_LIGHTING_VIEWS=extended
            else
                echo "Packed lighting unverified. Keeping the regular texture copies." >&2
                export LARP_MACOS_LIGHTING_VIEWS=0
            fi
            ;;
        run/1/*|run/extended/*)
            if ! sh "$ROOT/tools/macos/probe.sh" --lighting; then
                echo "Packed lighting check failed. Keeping the regular texture copies." >&2
                export LARP_MACOS_LIGHTING_VIEWS=0
            fi
            ;;
    esac
    # A frozen relay can be followed by a title exception at 20 s.
    # Leave room for the bounded suspend callbacks before that point.
    export LARP_CARD_WAIT_BOUND_S="${LARP_CARD_WAIT_BOUND_S:-15}"
    echo "VODKA requested D3DM_MTL4=$D3DM_MTL4, GPU wait bound ${LARP_CARD_WAIT_BOUND_S}s" >&2
    # These settings loaded both save profiles after repeated streaming
    # crashes. Keep them independently overridable for controlled tests.
    export LARP_INFLATE="${LARP_INFLATE:-zlib}"
    export LARP_INFLATE_CACHE_MB="${LARP_INFLATE_CACHE_MB:-0}"
    # Keep streaming concurrent. Wait for first-use geometry pipelines
    # so a car or character does not disappear while its shader compiles.
    export LARP_DSTORAGE_WORKERS="${LARP_DSTORAGE_WORKERS:-4}"
    export LARP_WAIT_PIPELINES="${LARP_WAIT_PIPELINES:-1}"
    export LARP_COALESCE_SENDS="${LARP_COALESCE_SENDS:-0}"
    export LARP_LAZY_PIPELINES="${LARP_LAZY_PIPELINES:-1}"
    export LARP_RT="${LARP_RT:-hardware}"
    # Upstream RT guards. Avoid walking structures before their first build
    # and bound indirect lighting arguments on the GPU before dispatch.
    export LARP_DROP_UNBUILT_RT="${LARP_DROP_UNBUILT_RT:-1}"
    export LARP_GUARD_RT_DISPATCH="${LARP_GUARD_RT_DISPATCH:-1}"
    export LARP_RESOLUTION="${LARP_RESOLUTION:-1920x1080}"
    export LARP_DISPLAY_MODE="${LARP_DISPLAY_MODE:-windowed}"
    export LARP_FRAME_RATE="${LARP_FRAME_RATE:-0}"
    export D3DM_ENABLE_METALFX="${D3DM_ENABLE_METALFX:-1}"
    if [ "$D3DM_ENABLE_METALFX" = 1 ]; then
        export LARP_UPSCALER="${LARP_UPSCALER:-dlss}"
        export LARP_UPSCALER_SCALE="${LARP_UPSCALER_SCALE:-0.66666667}"
        export LARP_FRAME_GENERATOR="${LARP_FRAME_GENERATOR:-dlss}"
        export LARP_FRAME_GENERATION="${LARP_FRAME_GENERATION:-2x}"
        # Fuse the scene copy and HUD blend on eligible 2x SDR frames.
        # The presenter falls back if the format, layout or pipeline differs.
        # Sample the 4K HUD once for both pictures. The presenter keeps
        # full precision for the four-texel blends at 1080p.
        if [ "$LARP_RESOLUTION" = 1280x720 ] || [ "$LARP_RESOLUTION" = 1920x1080 ]; then
            export LARP_MACOS_COMPOSITE="${LARP_MACOS_COMPOSITE:-compact}"
        else
            export LARP_MACOS_COMPOSITE="${LARP_MACOS_COMPOSITE:-1}"
        fi
        vodka_ngx_markers "$bin"
        export WINEDLLOVERRIDES="nvngx=b;$WINEDLLOVERRIDES"
    elif [ "$D3DM_ENABLE_METALFX" = 0 ]; then
        # Ensure the fallback also wins over saved DLSS preferences.
        export LARP_UPSCALER="${LARP_UPSCALER:-off}"
        export LARP_FRAME_GENERATION="${LARP_FRAME_GENERATION:-off}"
    fi
    # Reuse only a known x64 compiler. Wine's built-in FXC rejects the
    # indirect clamp and the packed-index shader for ray tracing.
    compiler="${VODKA_FXC:-$LARP_MACOS_HOME/bin/d3dcompiler_47.dll}"
    if [ -z "${VODKA_FXC:-}" ] && [ ! -f "$compiler" ]; then
        compiler="$ROOT/../zzoko-larp-macos/macos/preload/d3dcompiler_47.dll"
    fi
    command_fxc() {
        shasum -a 256 "$1" | cut -d' ' -f1
    }
    trusted_fxc() {
        [ -f "$1" ] || return 1
        case "$(command_fxc "$1")" in
            33e3aa69151c9094153924c1e9b4b44faeb221d185947f92e4910cc1c4e6f801|4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3) return 0 ;;
            *) return 1 ;;
        esac
    }
    if [ ! -e "$bin/d3dcompiler_47.dll" ] && trusted_fxc "$compiler"; then
        cp -n "$compiler" "$bin/d3dcompiler_47.dll"
    fi
    if trusted_fxc "$bin/d3dcompiler_47.dll"; then
        export WINEDLLOVERRIDES="d3dcompiler_47=n,b;$WINEDLLOVERRIDES"
    else
        echo 'Missing or unrecognized d3dcompiler_47.dll. Run ./start-macos.sh --setup.' >&2
        exit 1
    fi
fi
if [ "${1:-}" = run ]; then
    # Keep Apple's optional HUD separate from F9 and the interval log.
    if [ "${MTL_HUD_ENABLED:-0}" = 1 ] && [ -z "${MTL_HUD_CONFIG_FILE:-}" ]; then
        export MTL_HUD_SCALE="${MTL_HUD_SCALE:-0.13}"
        export MTL_HUD_OPACITY="${MTL_HUD_OPACITY:-0.7}"
        export MTL_HUD_ELEMENTS="${MTL_HUD_ELEMENTS:-fps,gputime,frameinterval}"
        export MTL_HUD_ALIGNMENT="${MTL_HUD_ALIGNMENT:-topright}"
    fi
    . "$ROOT/tools/macos/pad.sh"
    vodka_start_pad || echo 'Switch Pro helper unavailable. Continuing with Wine input.' >&2
fi
for arg do
    shift
    case "$arg" in
        /*) arg="$(windows "$arg")" ;;
    esac
    set -- "$@" "$arg"
done
# Both helpers follow this PID through exec and exit with the game.
unset VODKA_MACOS_MEMORY
if [ "${1:-}" = run ] && [ "${VODKA_TEST_STAND_IN:-0}" != 1 ]; then
    for arg do
        case "$arg" in
            --) break ;;
            --execute)
                if [ "${VODKA_KEEP_AWAKE:-1}" = 1 ] && [ -x /usr/bin/caffeinate ]; then
                    /usr/bin/caffeinate -di -w "$$" &
                fi
                if ram_dir=$(mktemp -d "${TMPDIR:-/tmp}/vodka-ram.XXXXXXXX"); then
                    export VODKA_MACOS_MEMORY="$(windows "$ram_dir/footprint")"
                    /usr/bin/python3 -B "$ROOT/tools/macos/host_pressure.py" "$$" "$ram_dir" </dev/null >/dev/null 2>&1 &
                fi
                break ;;
        esac
    done
fi
unset VODKA_FSR4_ACTIVE
if [ "${1:-}" = run ] && { [ "${VODKA_FSR4:-off}" != off ] || [ -n "${VODKA_REDSTONE_HOME:-}" ]; }; then
    if [ "$D3DM_ENABLE_METALFX" != 1 ]; then
        echo "VODKA --fsr4 and --redstone require D3DM_ENABLE_METALFX=1." >&2
        exit 1
    fi
    exec /usr/bin/python3 -B "$ROOT/tools/macos/fsr4.py" \
        --mode "${VODKA_FSR4:-off}" --redstone-home "${VODKA_REDSTONE_HOME:-}" --gptk "$WINE_LIB" --home "$LARP_MACOS_HOME" \
        --resolution "$LARP_RESOLUTION" --cx-root "${CX_ROOT:-}" \
        --installed-home "${VODKA_FSR4_INSTALLED_HOME:-}" \
        --source "${VODKA_FSR4_SRC:-}" -- "$WINE" "$bin/vodka.exe" "$@"
fi
if [ -n "$native_game" ]; then
    cache="$LARP_MACOS_HOME/cache/d3dmetal-$metal_version"
    scanner="$ROOT/target/aarch64-apple-darwin/macdev/examples/native-prewarm"
    # Require the matching PE consumer, host paths and shader history. Older
    # binaries and nonstandard Wine paths retain their original discovery.
    if [ -d "$native_game" ] && [ "$LARP_CACHE_DIR" = "$(windows "$cache")" ] &&
        LC_ALL=C grep -aq LARP_MACOS_PREWARM_STREAM "$bin/vodka.exe" &&
        (cd "$ROOT" && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" cargo build --locked \
            --profile macdev -p larp --target aarch64-apple-darwin --target-dir "$ROOT/target" \
            --example native-prewarm) && [ -x "$scanner" ]; then
        echo 'VODKA scanning shaders on native ARM64. Wine handles translation and pipelines.' >&2
        # Wine owns the final exit status. The consumer detects a missing
        # trailer and resumes locally, preserving worker and driver errors.
        "$scanner" "$cache" "$native_game" |
            LARP_MACOS_PREWARM_STREAM=1 "$WINE" "$bin/vodka.exe" "$@"
        exit $?
    fi
    echo 'Native shader scanner unavailable. Using Wine for discovery.' >&2
fi
exec "$WINE" "$bin/vodka.exe" "$@"
