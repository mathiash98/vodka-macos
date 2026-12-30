#!/bin/sh
set -eu
root="$(cd "$(dirname "$0")" && pwd -P)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:/opt/homebrew/opt/mingw-w64/toolchain-x86_64/bin:$PATH"

usage() {
    cat <<'HELP'
VODKA for Apple silicon
  ./start-macos.sh                         Set up and play using the default runtime
  ./start-macos.sh --play                  CrossArch + ARM64EC host, 1080p, full prewarm
  ./start-macos.sh --play --series-x       Native 1080p, hardware RT, uncapped, AMD Redstone 2x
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
  --play [--series-x | --series-s] [--selective] [--no-arm64ec]
  --play [--output auto|720p|1080p|qhd|4k|WIDTHxHEIGHT] [--render-scale native|0.33..1]
      auto fits the main display within the 14.4 million pixel budget.
      auto and WIDTHxHEIGHT render natively at the selected output size.
      Named sizes render at 720p, or natively with --series-x. --render-scale is a
      ratio of the output size and overrides either default.
  --play [--fps uncapped|0|1..1000] [--vsync | --no-vsync] [--borderless] [--retina-display]
      Uncapped by default. Use --vsync to sync to the display independently.
      --retina-display enables the opt-in Retina Display Toggle (native Retina resolution
      scaling with ~0 FPS cost and smooth pacing on 60 Hz and 120 Hz Apple displays; works
      with Redstone 2x/3x/4x, MetalFX 2x, and --no-framegen).
  --play --series-s [--ram-profile auto|16|24|full] [--draw-distance 70|80|90|100]
                                           720p to 1080p by default, hardware RT, no frame generation
  --play --4k                              Series S, 720p to 3840x2160 (16:9)
  --play --low-memory                      Series S, 8 GiB card budget, no frame generation
  --play --no-framegen                     Turn off frame generation
  --play --qhd                             Series S, 720p to 2560x1440 (16:9)
  FSR 4 and AMD Redstone frame generation at 2x are the default for --play. The first
  launch sets them up (downloads 67 MB). MetalFX takes over where they cannot be used.
  --play --fsr4 off                        MetalFX upscaling
  --play [--series-x] --no-framegen        No generated frames. --series-s has none either.
  --play --series-x [--1440p] [--framegen | --mvfg]
      MetalFX or motion-vector frame generation at 2x instead of Redstone.
  --play [--series-x] --settle             WinMac's settle frame generation at 2x (experimental)
  ./start-macos.sh --setup-redstone        Set up AMD Redstone and FSR 4 now, or again
  --play [--series-x] --redstone           Redstone at 2x, or an error where it cannot be used
  --play [--series-x] --redstone3x         Redstone at 3x, two generated frames for each real one
  --play [--series-x] --redstone4x         Opt-in Redstone recursive 4x (three neural frames per real one)
  --play --fsr4 MODE [--fsr4-src PATH]     Optional upscaler, see docs/macos.md
  --play --check | --play --probe
Benchmark options
  --benchmark [--name NAME] [--record drive|run [--seconds 10-600]]
  --benchmark --rush-hour [--name NAME] [--1440p | --output SIZE] [--render-scale SCALE] [--framegen | --redstone] [--fsr4 MODE]
  --benchmark --rush-hour --series-s [--ram-profile auto|16|24|full] [--draw-distance 70|80|90|100] [--name NAME]
      Series S, 720p to 1080p, hardware RT, uncapped, no generated frames
  Benchmarks default to Series X, native 1080p, hardware RT and a private save.
  Rush Hour copies the current save or a named recording's starting save.
  --1440p selects 2304x1440 (16:10). --framegen requests MetalFX 2x.
  With --benchmark --rush-hour --framegen, add --no-vsync for refresh pacing.
  The Series X benchmark cap stays at 30 game frames per second with either option.
  Benchmarks do not accept --output, --render-scale or --fps.
For custom graphics and runtime comparisons see docs/macos-guide.md.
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
# Match setup.py's launch parsers so mistakes stop before setup or downloads.
whole_number() {
    case "$1" in ''|0*|*[!0-9]*|??????*) return 1 ;; esac
    [ "$1" -le "$2" ]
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
    sized=
    case " $* " in *" --series-s "*) ;; *" --rush-hour "*) sized=1 ;; esac
    for arg in "$@"; do
        case "$arg" in
            --output|--output=*|--render-scale|--render-scale=*)
                if [ -n "$sized" ]; then continue; fi
                echo "Only the Series X Rush Hour benchmark takes ${arg%%=*}." >&2
                exit 2 ;;
            --fps|--fps=*)
                echo "Benchmarks use a fixed cap. Omit ${arg%%=*}." >&2
                exit 2 ;;
        esac
    done
    check_running
    for arg in "$@"; do
        if [ "$arg" = --series-s ]; then
            exec /usr/bin/python3 -B tools/macos/play.py crossarch --thread-qos --output 1080p --play --arm64ec --benchmark "$@"
        fi
    done
    exec /usr/bin/python3 -B tools/macos/play.py crossarch --thread-qos --output 1080p --vsync --play --arm64ec --series-x --benchmark "$@"
fi
if [ "${1:-}" = --setup-redstone ]; then
    shift
    exec /usr/bin/python3 -B tools/macos/redstone_setup.py "$@"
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
    sized=
    scale=
    sync=
    vsync=
    mode=--play
    fps=
    borderless=
    retina_display=
    low_memory=
    no_framegen=
    option=
    native=
    series=
    series_s=
    ram_profile=
    draw_distance=
    wide=
    framegen=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --low-memory) low_memory=--low-memory; shift; continue ;;
            --no-framegen) no_framegen=--no-framegen; shift; continue ;;
            --series-x) series=--series-x; shift; continue ;;
            --series-s) series_s=--series-s; shift; continue ;;
            --vsync|--no-vsync) vsync=$1; shift; continue ;;
            --output)
                [ "$#" -ge 2 ] || { echo "Missing value for $1" >&2; exit 2; }
                valid=
                case "$2" in
                    auto|720p|1080p|qhd|4k) valid=1 ;;
                    *x*) if whole_number "${2%%x*}" 7680 && whole_number "${2#*x}" 4320 &&
                            [ "${2%%x*}" -ge 640 ] && [ "${2#*x}" -ge 360 ]; then
                            width=${2%%x*}
                            height=${2#*x}
                            if [ "$((width * height))" -le 14400000 ]; then valid=1; fi
                        fi ;;
                esac
                if [ -z "$valid" ]; then
                    echo "Use --output auto, 720p, 1080p, qhd, 4k or WIDTHxHEIGHT (640–7680 wide, 360–4320 high, up to 14.4 million pixels)." >&2
                    exit 2
                fi
                sized=$2
                shift 2
                continue ;;
            --render-scale)
                [ "$#" -ge 2 ] || { echo "Missing value for $1" >&2; exit 2; }
                valid=
                case "$2" in
                    native|1|1.0) valid=1 ;;
                    0.*) case "${2#0.}" in
                        ''|*[!0-9]*|[0-2]*|3|3[0-2]*) : ;;
                        *) valid=1 ;;
                    esac ;;
                esac
                if [ -z "$valid" ]; then
                    echo "Use --render-scale native or a ratio from 0.33 to 1." >&2
                    exit 2
                fi
                scale=$2
                shift 2
                continue ;;
            --draw-distance)
                [ "$#" -ge 2 ] || { echo "Missing value for --draw-distance" >&2; exit 2; }
                case "$2" in
                    70|80|90|100) draw_distance=$2 ;;
                    *) echo "Use --draw-distance 70, 80, 90 or 100." >&2; exit 2 ;;
                esac
                shift 2
                continue ;;
            --ram-profile)
                [ "$#" -ge 2 ] || { echo "Missing value for --ram-profile" >&2; exit 2; }
                case "$2" in
                    auto|16|24|full) ram_profile=$2 ;;
                    *) echo "Use --ram-profile auto, 16, 24 or full." >&2; exit 2 ;;
                esac
                shift 2
                continue ;;
            --1440p) wide=--1440p; shift; continue ;;
            --framegen|--mvfg|--settle|--redstone|--redstone3x|--redstone4x)
                if [ -n "$framegen" ] && [ "$framegen" != "$1" ]; then
                    echo "Choose one of --framegen, --mvfg, --settle, --redstone, --redstone3x or --redstone4x." >&2
                    exit 2
                fi
                framegen=$1; shift; continue ;;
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
                        *) echo "Unknown FSR 4 mode. See docs/macos.md for supported modes." >&2; exit 2 ;;
                    esac
                else
                    export VODKA_FSR4_SRC="$2"
                fi
                shift 2
                continue ;;
            --fps)
                [ "$#" -ge 2 ] || { echo "Missing value for $1" >&2; exit 2; }
                if [ "$2" = uncapped ] || [ "$2" = 0 ]; then
                    fps=0
                elif whole_number "$2" 1000; then
                    fps=$2
                else
                    echo "Use --fps uncapped, 0 or a whole number from 1 to 1000." >&2
                    exit 2
                fi
                shift 2
                continue ;;
            --borderless)
                borderless=--borderless
                shift
                continue ;;
            --retina-display)
                retina_display=--retina-display
                shift
                continue ;;
        esac
        if [ -n "$option" ]; then echo "Choose one of --4k, --qhd, --selective, --check or --probe." >&2; exit 2; fi
        option=$1
        case "$option" in
            --4k) output=4k ;;
            --qhd) output=qhd ;;
            --selective) : ;;
            --check|--probe) mode="$option" ;;
            *) echo "Unknown play option $option. Run ./start-macos.sh --help." >&2; exit 2 ;;
        esac
        shift
    done
    if [ -n "$ram_profile$draw_distance" ] && [ -z "$series_s" ]; then
        echo "Use --play --series-s with --ram-profile or --draw-distance." >&2
        exit 2
    fi
    # The --4k and --qhd shortcuts belong to the default Series S preset.
    if [ -n "$series_s" ] && { [ "$mode" != --play ] || [ "$output" != 1080p ] ||
        [ -n "$series$wide$framegen$low_memory" ] || [ "$native" = --no-arm64ec ]; }; then
        echo "Use --play --series-s with ARM64EC. Choose a size with --output. Omit --4k, --qhd, --low-memory and Series X options." >&2
        exit 2
    fi
    if [ -n "$low_memory$no_framegen" ] && { [ "$mode" != --play ] || { [ -n "$series" ] && [ -n "$low_memory$framegen" ]; }; }; then
        echo "--low-memory requires Series S play. --no-framegen requires --play without a frame generator." >&2
        exit 2
    fi
    if [ -n "$fps$borderless$retina_display$sized$scale$vsync" ] && [ "$mode" != --play ]; then
        echo "Omit --fps, --borderless, --retina-display, --output, --render-scale and VSync options for a check or probe." >&2
        exit 2
    fi
    if [ -n "$sized" ] && { [ -n "$wide" ] || [ "$output" != 1080p ]; }; then
        echo "Choose one of --output, --4k, --qhd or --1440p." >&2
        exit 2
    fi
    if [ "$framegen" = --settle ] || [ "${framegen#--redstone}" != "$framegen" ]; then
        if [ "$mode" != --play ] || [ -n "$series_s$low_memory$no_framegen" ]; then
            echo "Use $framegen with --play or --play --series-x. The other Series S options turn frame generation off." >&2
            exit 2
        fi
    elif [ -n "$framegen" ] && [ -z "$series" ]; then
        echo "Use --play --series-x for --framegen or --mvfg." >&2
        exit 2
    fi
    if [ -n "$wide" ] && [ -z "$series" ]; then
        echo "Use --play --series-x for --1440p." >&2
        exit 2
    fi
    if [ -n "$series" ]; then
        if [ "$mode" != --play ] || [ "$output" != 1080p ]; then
            echo "Use --series-x with --play. Choose a size with --output. Omit --4k, --qhd, --check and --probe." >&2
            exit 2
        fi
    fi
    if [ "$mode" = --play ]; then
        if [ "$native" = --no-arm64ec ]; then native=; else native=--arm64ec; fi
    elif [ -n "$native" ]; then
        echo "The runtime check and probe do not load the game DLL. Omit $native." >&2
        exit 2
    fi
    # Redstone where it can be used, MetalFX elsewhere. The other options choose for themselves.
    if [ "$mode" = --play ] && [ -z "$framegen$series_s$low_memory$no_framegen" ]; then framegen=--auto-redstone; fi
    output=${sized:-$output}
    if [ "$vsync" = --vsync ]; then sync=--vsync; fi
    set -- --compare-runtime crossarch --thread-qos --output "$output" ${sync:+"$sync"} "$mode" ${native:+"$native"} ${series:+"$series"}
    if [ -n "$wide" ]; then set -- "$@" "$wide"; fi
    if [ -n "$framegen" ]; then set -- "$@" "$framegen"; fi
    if [ "$mode" = --play ]; then
        check_running
        rate=uncapped
        if [ "${fps:-0}" != 0 ]; then rate="$fps FPS cap"; fi
        case "$output" in
            auto|*x*) render="native render" ;;
            *) render="720p render" ;;
        esac
        if [ -n "$series" ]; then render="native render"; fi
        if [ -n "$scale" ]; then render="render scale $scale"; fi
        if [ -n "$series" ]; then
            size=$output
            frames="no generated frames"
            if [ -n "$wide" ]; then size=2304x1440; fi
            if [ "$framegen" = --framegen ]; then frames="MetalFX 2x requested"; fi
            if [ "$framegen" = --mvfg ]; then frames="MVFG 2x requested"; fi
            if [ "$framegen" = --settle ]; then frames="settle 2x requested"; fi
            if [ "$framegen" = --redstone ] || [ "$framegen" = --auto-redstone ]; then frames="AMD Redstone 2x requested"; fi
            if [ "$framegen" = --redstone3x ]; then frames="AMD Redstone 3x requested"; fi
            if [ "$framegen" = --redstone4x ]; then frames="AMD Redstone 4x requested"; fi
            echo "Series X • CrossArch${native:+ + ARM64EC} • output $size • $render • hardware RT • $rate • $frames"
        else
            if [ -n "$series_s" ]; then
                set -- "$@" --series-s
                if [ -n "$draw_distance" ]; then set -- "$@" --draw-distance "$draw_distance"; fi
                if [ -n "$ram_profile" ]; then set -- "$@" --ram-profile "$ram_profile"; fi
            fi
            echo "Series S • CrossArch${native:+ + ARM64EC} • Metal 4 • output $output • $render • $rate"
        fi
        if [ -n "$scale" ]; then set -- "$@" --render-scale "$scale"; fi
        if [ -n "$low_memory" ]; then set -- "$@" --low-memory; fi
        if [ -n "$no_framegen" ]; then set -- "$@" --no-framegen; fi
        if [ -n "$fps" ]; then set -- "$@" --fps "$fps"; fi
        if [ -n "$borderless" ]; then set -- "$@" --borderless; fi
        if [ -n "$retina_display" ]; then set -- "$@" --retina-display; fi
        history="${LARP_MACOS_HOME:-$HOME/.cache/vodka-macos}/cache/d3dmetal-4.0b3/pipelines"
        case "$output" in
            4k|qhd)
                if [ -f "$history/drawn-pipelines.txt" ]; then set -- "$@" --draw-history "$history"; fi ;;
            *)
                if [ "$option" != --selective ]; then set -- "$@" --prewarm; fi ;;
        esac
        shift  # Drop --compare-runtime. Play owns setup and the launch lock.
        exec /usr/bin/python3 -B tools/macos/play.py "$@"
    fi
fi
if [ "${1:-}" = --compare-runtime ]; then
    shift
    exec /usr/bin/python3 -B "$root/tools/macos/translator.py" "$@"
fi
exec /usr/bin/python3 -B "$root/tools/macos/setup.py" "$@"
