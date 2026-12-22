#!/bin/sh
set -eu
root="$(cd "$(dirname "$0")" && pwd -P)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:/opt/homebrew/opt/mingw-w64/toolchain-x86_64/bin:$PATH"

usage() {
    cat <<'HELP'
VODKA for Apple silicon
  ./start-macos.sh                         Set up and play using the default runtime
  ./start-macos.sh --play                  CrossArch + ARM64EC host, 1080p, full prewarm
  ./start-macos.sh --play --series-x       Native 1080p, hardware RT, 30 FPS cap, no frame generation
  ./start-macos.sh --play --series-x --1440p    Native 2304x1440 (16:10), hardware RT
  ./start-macos.sh --benchmark --record drive    Record a 36-second drive from a save copy
  ./start-macos.sh --benchmark             Replay your saved benchmark automatically
  ./start-macos.sh --benchmark --rush-hour Run PengVIn's scripted 150-second benchmark
  ./start-macos.sh --play --selective      Start sooner with selective prewarming
  ./start-macos.sh --play --no-arm64ec     Use the x64 host without the native DLL
  ./start-macos.sh --setup-audio           Retry live output setup for CrossArch play and benchmarks
  ./start-macos.sh --setup-crossarch       Set up CrossArch + ARM64EC host and DLL
  ./start-macos.sh --setup-crossarch --choose   Select a moved game
  ./start-macos.sh --play --check          Check CrossArch runtime files only
  ./start-macos.sh --play --probe          Test CrossArch and GPU without the game
  ./start-macos.sh --quick-start           Use x64 Wine with Rosetta instead
  ./start-macos.sh --setup                 Set up or rebuild x64 Wine without playing
  ./start-macos.sh --setup --help          All standard launcher options

CrossArch requires macOS 27 or newer. First launch needs your unpacked
game (1.0.2.1), Apple Command Line Tools and Homebrew (https://brew.sh/).
Setup asks before installing missing tools or downloading MetalSharp Wine
and LLVM-MinGW. Keep Terminal open through shader preparation.

CrossArch play options
  --play [--series-x] [--4k | --selective | --no-vsync] [--no-arm64ec]
  --play --low-memory                      Series S, 8 GiB card budget, no frame generation
  --play --no-framegen                     Turn off Series S frame generation
  --play --qhd                             Series S, 720p to 2560x1440 (16:9)
  --play --series-x [--1440p] [--framegen]
  --play --fsr4 MODE [--fsr4-src PATH]     Optional upscaler, see README.md
  --play [--fps 20|30|40|60] [--borderless]   Override the cap or start in borderless fullscreen
  --play --check | --play --probe
Benchmark options
  --benchmark [--name NAME] [--record drive|run [--seconds 10-600]]
  --benchmark --rush-hour [--name NAME] [--1440p] [--framegen]
  --benchmark --rush-hour --series-s [--name NAME]
      Series S, 720p to 1080p, hardware RT, uncapped, no generated frames
  Benchmarks default to Series X, native 1080p, hardware RT and a private save.
  Rush Hour copies the current save or a named recording's starting save.
  --1440p selects 2304x1440 (16:10). --framegen requests MetalFX 2x.
  With --benchmark --rush-hour --framegen, add --no-vsync for refresh pacing.
  The cap stays at 30 game frames per second with either option.
For custom graphics and runtime comparisons see README.md.
HELP
}
case "${1:-}" in
    -h|--help) usage; exit 0 ;;
    --play|--benchmark) case "${2:-}" in -h|--help) usage; exit 0 ;; esac ;;
esac
if [ "$(uname -s)" != Darwin ] || [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" != 1 ]; then
    echo "This launcher requires an Apple silicon Mac." >&2
    exit 1
fi
if ! xcode-select -p >/dev/null 2>&1 || ! xcrun --find clang >/dev/null 2>&1; then
    echo "Install Apple's Command Line Tools with xcode-select --install, then reopen Start VODKA.command." >&2
    case " $* " in
        *" --check "*|*" --probe "*|*" --help "*) ;;
        *) if [ -t 0 ]; then
            printf 'Open the Apple installer now? [y/N] '
            read -r answer
            case "$answer" in y|Y|yes|YES) xcode-select --install ;; esac
        fi ;;
    esac
    exit 1
fi

# Keep explicit paths and custom save profiles on the standard launcher.
version="$(sw_vers -productVersion)"
if [ "$#" -eq 0 ] && [ -z "${LARP_MACOS_HOME:-}${LARP_DATA_DIR:-}${VODKA_GAME:-}${WINE:-}${VODKA_GPTK_LIB:-}" ]; then
    preference="$root/.cache/default-runtime"
    if [ -f "$preference" ]; then
        if grep -qx crossarch "$preference"; then set -- --play; fi
    elif [ "${version%%.*}" -ge 27 ]; then
        set -- --play
    fi
fi
check_running() {
    if ps -axo comm= | grep -qiE '(^|[/\\])vodka\.exe$' ||
       ps -axww -o args= | grep -qiE '(^|[/\\ ])vodka[.]exe[[:space:]]+(run|prepare-shaders)([[:space:]]|$)|^[^ ]*[Pp]ython[^ ]* .*tools/macos/translator[.]py .*--play'; then
        echo "VODKA is already starting or open. No second launch." >&2
        exit 1
    fi
}
if [ "${1:-}" = --setup-audio ]; then
    shift
    cd "$root"
    check_running
    exec /usr/bin/python3 -B tools/macos/audio_follow.py --install "$@"
fi
if [ "${1:-}" = --benchmark ]; then
    shift
    cd "$root"
    if [ "${version%%.*}" -lt 27 ]; then
        echo "The CrossArch benchmark requires macOS 27 or later." >&2
        exit 1
    fi
    check_running
    for arg in "$@"; do
        if [ "$arg" = --series-s ]; then
            exec /usr/bin/python3 -B tools/macos/play.py crossarch --thread-qos --output 1080p --play --arm64ec --benchmark "$@"
        fi
    done
    exec /usr/bin/python3 -B tools/macos/play.py crossarch --thread-qos --output 1080p --vsync --play --arm64ec --series-x --benchmark "$@"
fi
if [ "${1:-}" = --play ]; then
    shift
    cd "$root"
    if [ "${version%%.*}" -lt 27 ]; then
        echo "CrossArch needs macOS 27 or later. Use ./start-macos.sh --quick-start with x64 Wine." >&2
        exit 1
    fi
    if [ -e .git ] && [ "$(git branch --show-current)" != main ]; then
        echo "Switch to main before launching the CrossArch play preset." >&2
        exit 1
    fi
    output=1080p
    sync=--vsync
    mode=--play
    fps=
    borderless=
    low_memory=
    no_framegen=
    option=
    native=
    series=
    wide=
    framegen=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --low-memory) low_memory=--low-memory; shift; continue ;;
            --no-framegen) no_framegen=--no-framegen; shift; continue ;;
            --series-x) series=--series-x; shift; continue ;;
            --1440p) wide=--1440p; shift; continue ;;
            --framegen) framegen=--framegen; shift; continue ;;
            --arm64ec|--no-arm64ec)
                if [ -n "$native" ]; then echo "Choose one ARM64EC option." >&2; exit 2; fi
                native=$1
                shift
                continue ;;
            --fsr4|--fsr4-src)
                [ "$#" -ge 2 ] || { echo "Missing value for $1" >&2; exit 2; }
                if [ "$1" = --fsr4 ]; then
                    case "$2" in
                        off|full|lossy|full-rg|lite|lite-rg) export VODKA_FSR4="$2" ;;
                        *) echo "Unknown FSR 4 mode. See README.md for supported modes." >&2; exit 2 ;;
                    esac
                else
                    export VODKA_FSR4_SRC="$2"
                fi
                shift 2
                continue ;;
            --fps)
                [ "$#" -ge 2 ] || { echo "Missing value for $1" >&2; exit 2; }
                case "$2" in
                    20|30|40|60) fps=$2 ;;
                    *) echo "Use --fps 20, 30, 40 or 60" >&2; exit 2 ;;
                esac
                shift 2
                continue ;;
            --borderless)
                borderless=--borderless
                shift
                continue ;;
        esac
        if [ -n "$option" ]; then echo "Choose one of --4k, --qhd, --selective, --no-vsync, --check or --probe." >&2; exit 2; fi
        option=$1
        case "$option" in
            --4k) output=4k ;;
            --qhd) output=qhd ;;
            --selective) : ;;
            --no-vsync) sync= ;;
            --check|--probe) mode="$option" ;;
            *) echo "Unknown play option $option. Run ./start-macos.sh --help." >&2; exit 2 ;;
        esac
        shift
    done
    if [ -n "$low_memory$no_framegen" ] && { [ "$mode" != --play ] || [ -n "$series" ]; }; then
        echo "--low-memory and --no-framegen require Series S play." >&2
        exit 2
    fi
    if [ -n "$low_memory" ] && [ "$output" != 1080p ]; then
        echo "Use --low-memory at the default 1080p output." >&2
        exit 2
    fi
    if [ -n "$fps$borderless" ] && [ "$mode" != --play ]; then
        echo "Omit --fps and --borderless for a check or probe." >&2
        exit 2
    fi
    if [ -n "$wide$framegen" ] && [ -z "$series" ]; then
        echo "--1440p and --framegen require --play --series-x or --benchmark --rush-hour." >&2
        exit 2
    fi
    if [ -n "$series" ]; then
        if [ "$mode" != --play ] || [ "$output" != 1080p ]; then
            echo "Use --series-x with --play. Omit --4k, --qhd, --check and --probe." >&2
            exit 2
        fi
        case "${VODKA_FSR4:-off}" in
            off) : ;;
            *) echo "Native Series X uses MetalFX at 1:1. Omit --fsr4 or specify --fsr4 off." >&2; exit 2 ;;
        esac
    fi
    if [ "$mode" = --play ]; then
        if [ "$native" = --no-arm64ec ]; then native=; else native=--arm64ec; fi
    elif [ -n "$native" ]; then
        echo "The runtime check and probe do not load the game DLL. Omit $native." >&2
        exit 2
    fi
    set -- --compare-runtime crossarch --thread-qos --output "$output" ${sync:+"$sync"} "$mode" ${native:+"$native"} ${series:+"$series"}
    if [ -n "$wide" ]; then set -- "$@" "$wide"; fi
    if [ -n "$framegen" ]; then set -- "$@" "$framegen"; fi
    if [ "$mode" = --play ]; then
        check_running
        if [ -n "$series" ]; then
            size=1920x1080
            frames="no generated frames"
            if [ -n "$wide" ]; then size=2304x1440; fi
            if [ -n "$framegen" ]; then frames="MetalFX 2x requested"; fi
            echo "Series X • CrossArch${native:+ + ARM64EC} • native $size • hardware RT • ${fps:-30} FPS cap • $frames"
        else
            echo "Series S • CrossArch${native:+ + ARM64EC} • Metal 4 • 720p to $output"
        fi
        if [ -n "$low_memory" ]; then set -- "$@" --low-memory; fi
        if [ -n "$no_framegen" ]; then set -- "$@" --no-framegen; fi
        if [ -n "$fps" ]; then set -- "$@" --fps "$fps"; fi
        if [ -n "$borderless" ]; then set -- "$@" --borderless; fi
        history="${LARP_MACOS_HOME:-$HOME/.cache/vodka-macos}/cache/d3dmetal-4.0b3/pipelines"
        if [ "$output" = 1080p ]; then
            if [ "$option" != --selective ]; then set -- "$@" --prewarm; fi
        elif [ -f "$history/drawn-pipelines.txt" ]; then
            set -- "$@" --draw-history "$history"
        fi
        shift  # Drop --compare-runtime. Play owns setup and the launch lock.
        exec /usr/bin/python3 -B tools/macos/play.py "$@"
    fi
fi
if [ "${1:-}" = --compare-runtime ]; then
    shift
    exec /usr/bin/python3 -B "$root/tools/macos/translator.py" "$@"
fi
exec /usr/bin/python3 -B "$root/tools/macos/setup.py" "$@"
