"""Compare x64 VODKA on two Wine hosts or play using a separate Wine prefix."""
import argparse
import json
import mmap
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time

import benchmark_clocks
import host_pressure
import packages
import prewarm_progress
import redstone_setup
import setup

ROOT = setup.ROOT
HOME = setup.HOME
PROFILE = "release" if os.getenv("VODKA_CROSSARCH_RELEASE") == "1" else "macdev"
BINARY = ROOT / "target/x86_64-pc-windows-gnullvm" / PROFILE / "vodka.exe"
CROSS = "crossarch"
KERNELS = ROOT / "target/macos/arm64ec/vodka_arm64ec.dll"
# Install a known host independently of Cargo's output. A private renderer
# experiment built under target/ must never replace a player's launch binary.
EC_HOST = KERNELS.with_name("vodka.exe")
EC_MARKER = b"ARM64EC host executable, x64 guest hooks"
DLL = "libcrossarchitecture.dll"
SETTINGS = dict(D3DM_MTL4="0", D3DM_ENABLE_METALFX="1", D3DM_SUPPORT_DXR="1",
                LARP_RT="hardware", LARP_RT_MISS="faulting", LARP_FRAME_RATE="30",
                LARP_PERF_OVERLAY="1", LARP_DISPLAY_MODE="windowed",
                LARP_RESOLUTION="1280x720", LARP_UPSCALER_SCALE="1.0",
                LARP_FRAME_GENERATOR="dlss", LARP_FRAME_GENERATION="2x",
                LARP_MACOS_INLINE_FG="0", LARP_MACOS_PACING="refresh", LARP_SUBRENDER_WORKERS="5",
                LARP_MACOS_QUICK_START="1", LARP_MACOS_MUTE="1",
                VODKA_VIEW_TREE="0", VODKA_SWITCH_PAD="0", VODKA_SKIP_BUILD="1",
                VODKA_PROFILE=PROFILE, MTL_HUD_ENABLED="0")


# Targets in MiB. Keep the title's required streaming pool available.
# The optional category target only affects replaceable geometry and texture detail.
RAM_PROFILES = {
    "16": dict(card_mib=8192, stream_mib=2048, kept_mips_mib=96),
    "24": dict(card_mib=12288, stream_mib=3072, kept_mips_mib=192),
    "full": {},
}


def series_s_memory(profile):
    if profile == "auto":
        # Choose by installed unified memory. Free memory varies with other apps.
        gib = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") // (1 << 30)
        if gib <= 0:
            raise ValueError("Cannot determine installed RAM. Choose --ram-profile 16, 24 or full.")
        profile = "16" if gib < 24 else "24" if gib < 32 else "full"
    return dict(profile=profile, **RAM_PROFILES[profile])


def binary_ready(native=False, history=False, *, paired=False, binary=None):
    # Both PE files advertise AMD64 for Windows compatibility. Only the
    # ARM64EC executable contains the target-gated host banner in main.rs.
    ec_host = native and not paired
    if binary is None:
        binary = EC_HOST if ec_host else BINARY
    # Old builds trust VirtualApple alone and can mislabel CrossArch. Check
    # for the requested controls before reusing an existing build.
    if not binary.is_file() or not os.access(binary, os.X_OK) or not binary.stat().st_size:
        return False
    with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
        return (image.find(b"VODKA_COMPARE_TRANSLATOR") >= 0
                and (paired or (image.find(b"VODKA_PLAY_PRESET") >= 0
                                and image.find(b"macOS display controls v3") >= 0))
                and ((image.find(EC_MARKER) >= 0) == ec_host)
                and (not native or image.find(b"VODKA_ARM64EC") >= 0)
                and (not history or image.find(b"LARP_MACOS_DRAW_HISTORY") >= 0))


def check_slice(binary, arch):
    if not binary.is_file():
        raise ValueError(f"Missing {binary}")
    info = subprocess.run(["/usr/bin/lipo", "-archs", binary], text=True, capture_output=True)
    if info.returncode or not set(arch.split("|")).intersection(info.stdout.split()):
        raise ValueError(f"Need {arch} in {binary} (found {info.stdout.strip() or 'no Mach-O slice'})")


def validate(translator, wine, lib):
    arm = translator == CROSS
    if arm and int(platform.mac_ver()[0].split(".")[0] or 0) < 27:
        raise ValueError("CrossArch requires macOS 27 or newer")
    loader = next((wine.with_name(name) for name in ("wineloader", "wine-launcher")
                   if wine.with_name(name).is_file()), wine)
    arch = "arm64" if arm else "x86_64"
    check_slice(loader, arch)
    version = setup.metal_version(lib, "aarch64" if arm else "x86_64")
    if not version or re.fullmatch(r"4\.0b0*[0-3]", version):
        raise ValueError("Both arms require the same GPTK 4.0 beta 4 or newer. " + setup.GPTK_LINK)
    unix = lib / "wine" / ("aarch64-unix" if arm else "x86_64-unix")
    for path in (lib/"external/D3DMetal.framework/Versions/A/D3DMetal",
                 lib/"external/libd3dshared.dylib", unix/"d3d12.so", unix/"dxgi.so"):
        check_slice(path, arch)
    if arm:
        check_slice(lib/"external/CrossArchitecture.framework/CrossArchitecture", "arm64|arm64e")
        check_slice(unix/"libcrossarchitecture.so", arch)
        client = lib/"wine/aarch64-windows"/DLL
        if not client.is_file():
            raise ValueError(f"Missing CrossArch client {client}")
    return version


def resolve_runtime(translator, saved, wine_arg=None, toolkit=None, *, install=False, upgrade=False):
    """Use the same loader and graphics libraries for initial setup and play."""
    arm = translator == CROSS
    name = "MetalSharp-Wine.app" if arm else "MetalSharp-Wine-x86_64.app"
    local = ROOT/"target/macos"/name
    wine_arg = wine_arg or (os.getenv("VODKA_ARM_WINE") if arm else None)
    if arm and not wine_arg:
        choices = (ROOT / name, local, packages.location(packages.WINE))
        apps = [p for p in choices if (p / packages.WINE.executable).is_file()]
        # An app placed by hand comes first unless a newer one has been installed since.
        wine_arg = next((p for p in apps if not packages.older(packages.WINE, p)), apps[0] if apps else None)
        if not wine_arg and install:
            wine_arg = packages.install(packages.WINE)
        if not wine_arg:
            raise ValueError("Run ./start-macos.sh --setup-crossarch to download MetalSharp Wine, "
                             "or place MetalSharp-Wine.app next to Start VODKA.command. " + packages.WINE.url)
        if install:
            wine_arg = packages.offer_newer(wine_arg, always=upgrade)
    if not wine_arg and local.is_dir():
        wine_arg = local
    root = Path(wine_arg or saved.get("wine") or setup.default_wine()).expanduser()
    app_loader = root / "Contents/MacOS/wine"
    try:
        wine = setup.wine_path(app_loader.resolve() if app_loader.is_file() else root)
    except ValueError as exc:
        if arm:
            raise ValueError(f"Missing ARM64 Wine loader in {root}. Check VODKA_ARM_WINE or "
                             "place the complete MetalSharp-Wine.app next to Start VODKA.command.") from exc
        raise
    pe_arch = "aarch64" if arm else "x86_64"
    toolkit = toolkit or os.getenv("VODKA_COMPARE_GPTK")
    bundled = wine.parent.parent / "share/metalsharp/runtime/d3dmetal-gptk4-beta4"
    if not toolkit and bundled.is_dir():
        toolkit = bundled
    if not toolkit:
        try:
            toolkit = setup.gptk_path(wine.parent.parent, pe_arch)
        except ValueError:
            toolkit = saved.get("gptk")
    if not toolkit:
        raise ValueError("Supply --gptk with GPTK 4 beta 4. " + setup.GPTK_LINK)
    lib = setup.gptk_path(toolkit, pe_arch)
    version = validate(translator, wine, lib)
    return wine, lib, version


def settings(home, translator, wine, lib):
    # A private home also isolates the lighting cache, NGX aliases and Wine server.
    env = {k: v for k, v in os.environ.items() if not k.startswith(
        ("VODKA_", "WINE", "CX_", "LARP_", "D3DM_", "MTL_", "ROSETTA_", "FSR4_"))}
    env.update(SETTINGS, GRAPHICS_BACKEND="d3dmetal", D3DMETAL_RUNTIME_DIR=str(lib))
    if translator == CROSS:
        env["WINE_4K_PAGES"] = "1"
    env.update(LARP_MACOS_HOME=str(home), WINEPREFIX=str(home/"prefix"),
               LARP_TEST_WINEPREFIX=str(home/"prefix"), WINE=str(wine),
               VODKA_GPTK_LIB=str(lib), VODKA_COMPARE_TRANSLATOR=translator)
    return env


def probe(env):
    # Use the exact env.sh Wine loader and prefix that vodka.sh will use.
    # reg.exe is native on ARM64 Wine. Never change the 32-bit x86 translator.
    script = r'''
. tools/macos/env.sh
if [ "$VODKA_COMPARE_TRANSLATOR" = crossarch ]; then
    "$WINE" reg.exe add 'HKLM\Software\Microsoft\Wow64\amd64' /ve /t REG_SZ /d libcrossarchitecture.dll /f
fi
exec "$WINE" "$1"
'''
    with tempfile.TemporaryDirectory(prefix="vodka-translator-") as temp:
        exe = Path(temp) / "probe.exe"
        subprocess.run(["x86_64-w64-mingw32-gcc", "-O2", "-Wall", "-Werror", ROOT/"tools/macos/probe.c",
                        "-o", exe, "-ld3d12", "-ldxgi"], env=env, check=True)
        result = subprocess.run(["/bin/sh", "-ec", script, "tools/macos/translator.py", exe],
                                cwd=ROOT, env=env, stdout=subprocess.PIPE, encoding="utf-8",
                                errors="replace", timeout=120)
    print(result.stdout, flush=True)
    marker = "CPU translator: " + env["VODKA_COMPARE_TRANSLATOR"] + " ("
    if (result.returncode or not any(line.startswith(marker) for line in result.stdout.splitlines())
            or not re.search(r"^4 KiB write watch passed ", result.stdout, re.M)
            or "D3D12 copy, fence and readback passed" not in result.stdout.splitlines()
            or not re.search(r"^DXR tier: [1-9]", result.stdout, re.M)):
        raise ValueError("Translator, write tracking, D3D12 readback or hardware RT check failed. No game launched.")
    return result.stdout


def pair_home(pair, translator, manifest, data):
    # Keep the seed immutable even if gameplay autosaves in the first run.
    pair.parent.mkdir(parents=True, exist_ok=True)
    if not pair.exists():
        if not data.is_dir():
            raise ValueError(f"Missing save directory {data}")
        with tempfile.TemporaryDirectory(dir=pair.parent) as tmp:
            new = Path(tmp)/"pair"
            new.mkdir()
            shutil.copytree(data, new/"seed")
            (new/"manifest.json").write_text(json.dumps(manifest, indent=2))
            new.rename(pair)
    if json.loads((pair/"manifest.json").read_text()) != manifest:
        raise ValueError("Binary, game, GPTK or settings changed. Use a new comparison name.")
    home = pair/translator
    if (home/"data").exists() or (home/"game.log").exists():
        raise ValueError(f"Already recorded {home}. Use a new comparison name.")
    return home


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("translator", choices=("rosetta", CROSS))
    parser.add_argument("--wine", help="Wine root, bin/wine, MetalSharp Wine or CrossOver application")
    parser.add_argument("--gptk", help="GPTK 4 beta 4 redist/lib or containing directory")
    parser.add_argument("--output", type=setup.play_output, default="720p",
                        metavar="auto|720p|1080p|qhd|4k|WIDTHxHEIGHT",
                        help="output size. Named Series S sizes render at 1280x720. For CrossArch --play, "
                             "auto uses the main display's native size, and auto and exact sizes render natively")
    parser.add_argument("--render-scale", type=setup.play_scale, metavar="native|0.33..1",
                        help="internal render size as a ratio of the output for CrossArch --play")
    parser.add_argument("--series-s", action="store_true",
                        help="Play or run Rush Hour at 720p to 1080p by default with hardware RT, uncapped and no frame generation")
    parser.add_argument("--draw-distance", type=int, choices=(70, 80, 90, 100),
                        help="Series S object and grass detail distance in percent. Omit to keep the game setting.")
    parser.add_argument("--ram-profile", choices=("auto", *RAM_PROFILES),
                        help="Series S unified memory profile. Full uses the standard game and driver budgets.")
    parser.add_argument("--series-x", action="store_true",
                        help="Series X, hardware RT, native 1080p and no generated frames by default. Benchmarks keep a 30 FPS cap")
    parser.add_argument("--1440p", dest="native_1440", action="store_true",
                        help="Series X play or Rush Hour at native 2304x1440 (16:10)")
    parser.add_argument("--framegen", action="store_true",
                        help="request MetalFX 2x for Series X play or Rush Hour")
    parser.add_argument("--mvfg", action="store_true",
                        help="use motion-vector frame generation at 2x for Series X play")
    parser.add_argument("--settle", action="store_true",
                        help="use WinMac's settle frame generation at 2x for Series S or Series X play")
    parser.add_argument("--redstone", dest="redstone", action="store_const", const="2x",
                        help="use AMD Redstone frame generation at 2x for Series S or Series X play")
    parser.add_argument("--redstone3x", dest="redstone", action="store_const", const="3x",
                        help="use AMD Redstone at 3x")
    parser.add_argument("--redstone4x", dest="redstone", action="store_const", const="4x",
                        help="use opt-in AMD Redstone recursive 4x (requires Metal 4; fewer artifacts and smoother motion)")
    parser.add_argument("--auto-redstone", action="store_true",
                        help="use Redstone at 2x where it can, and MetalFX at 2x otherwise (the default for --play)")
    parser.add_argument("--vsync", action="store_true",
                        help="synchronize presentation and disable tearing instead of refresh pacing")
    parser.add_argument("--no-vsync", action="store_true",
                        help="use refresh pacing for a Rush Hour MetalFX 2x experiment")
    parser.add_argument("--thread-qos", action="store_true",
                        help="request MetalSharp Wine's user-initiated thread QoS for both sides of a pair")
    parser.add_argument("--fsr4", choices=setup.FSR4_MODES, help="opt-in FSR 4 hook for --play")
    parser.add_argument("--fsr4-src", help="trusted FSR 4 source directory for --play")
    parser.add_argument("--arm64ec", action="store_true",
                        help="use the native host and DLL for play, or compare the DLL on the shared x64 host with --run")
    parser.add_argument("--low-memory", action="store_true",
                        help="Series S play with an 8192 MiB card budget and frame generation off")
    parser.add_argument("--no-framegen", action="store_true",
                        help="disable frame generation for Series S play")
    parser.add_argument("--fps", type=setup.play_fps, metavar="uncapped|0|1..1000",
                        help="game frame-rate cap for --play (CrossArch default uncapped). Rosetta accepts 20, 30, 40 or 60")
    parser.add_argument("--borderless", action="store_true",
                        help="start the --play window borderless fullscreen instead of windowed")
    parser.add_argument("--retina-display", action="store_true",
                        help="opt-in Retina Display Toggle: native Retina presentation with anti-ringing "
                             "Catmull-Rom scaling and smooth pacing (~0 FPS cost; works on 60 Hz and 120 Hz "
                             "Apple displays across Redstone 2x/3x/4x, MetalFX 2x, and --no-framegen)")
    parser.add_argument("--prewarm", action="store_true",
                        help="with --play, prepare all shaders first and preload all pipelines during startup")
    parser.add_argument("--draw-history", type=Path, metavar="DIR",
                        help="also queue exact pipeline keys from a prior pipelines directory during --play")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="check files only (default)")
    mode.add_argument("--probe", action="store_true", help="test translation and D3D12 without the game")
    mode.add_argument("--run", metavar="PAIR", help="launch one side of a named comparison")
    mode.add_argument("--play", action="store_true",
                      help="play with your regular save, sound and controller in a private Wine prefix")
    parser.add_argument("--benchmark", action="store_true", help="Run a private Series X benchmark")
    parser.add_argument("--rush-hour", action="store_true", help="Run PengVIn's scripted gameplay benchmark")
    parser.add_argument("--record", choices=("drive", "run"))
    parser.add_argument("--seconds", type=int)
    parser.add_argument("--name", help="Local benchmark name")
    args = parser.parse_args(argv)
    # Only interactive play may change the size, scale or cap freely.
    interactive = args.play and not args.benchmark
    if args.mvfg:
        if not (interactive and args.series_x and args.translator == CROSS) or args.framegen:
            parser.error("Use --mvfg with CrossArch --play --series-x instead of --framegen")
        args.framegen = True
    if args.settle:
        if (not interactive or args.translator != CROSS or args.framegen or args.series_s
                or args.low_memory or args.no_framegen):
            parser.error("Use --settle with CrossArch --play, alone or with --series-x, instead of --framegen or --mvfg")
        args.framegen = args.series_x
    if args.redstone:
        rush_hour = args.benchmark and args.rush_hour
        if (not (interactive or rush_hour) or args.translator != CROSS or args.framegen or args.settle
                or args.series_s and not rush_hour or args.low_memory or args.no_framegen):
            parser.error("Use --redstone with CrossArch --play or the Rush Hour benchmark, instead of another frame generator")
        args.framegen = args.series_x
    if args.auto_redstone:
        if (not interactive or args.translator != CROSS or args.framegen or args.settle or args.redstone
                or args.series_s or args.low_memory or args.no_framegen):
            parser.error("Use --auto-redstone with CrossArch --play alone or with --series-x")
        args.framegen = args.series_x
    custom_output = args.output not in (*setup.OUTPUT_SIZES, "qhd")
    sized_benchmark = args.benchmark and args.rush_hour and args.series_x
    if (custom_output or args.render_scale) and not (interactive or sized_benchmark):
        parser.error("--output auto, --output WIDTHxHEIGHT and --render-scale require normal --play or a Series X Rush Hour benchmark")
    if args.output == "qhd" and (not args.play or args.benchmark):
        parser.error("QHD requires normal play")
    if args.low_memory or args.no_framegen:
        if not args.play or args.benchmark or args.series_x and (args.low_memory or args.framegen):
            parser.error("--low-memory requires normal Series S play. --no-framegen requires normal play without a frame generator.")
    if (args.fps or args.borderless or args.retina_display) and (not args.play or args.benchmark):
        parser.error("--fps, --borderless and --retina-display are only available for normal play")
    if (args.ram_profile or args.draw_distance) and not args.series_s:
        parser.error("--ram-profile and --draw-distance require --series-s")
    if args.series_s and (not args.play or not args.arm64ec or args.series_x
                          or args.framegen or args.native_1440 or args.low_memory):
        parser.error("Use --series-s with ARM64EC --play or --benchmark --rush-hour. Omit --low-memory and Series X options.")
    if args.series_s and args.benchmark and (not args.rush_hour or args.vsync or args.output != "1080p"):
        parser.error("Use --benchmark --rush-hour --series-s without VSync, cap or resolution overrides")
    if args.series_s and args.benchmark and not args.fsr4 and (
            os.getenv("VODKA_FSR4", "off") not in ("", "off") or args.fsr4_src):
        parser.error("Name the FSR 4 mode with --fsr4 for a Series S benchmark")
    if args.no_vsync and not (args.benchmark and args.rush_hour and args.framegen):
        parser.error("Benchmark --no-vsync requires --rush-hour and --framegen")
    if args.benchmark:
        if not (args.play and args.arm64ec and args.thread_qos and (args.series_s or (args.series_x and args.vsync))):
            parser.error("Use ./start-macos.sh --benchmark to launch the benchmark preset")
        if args.rush_hour and (args.record or args.seconds is not None):
            parser.error("Rush Hour has a fixed route and duration. Omit --record and --seconds.")
    elif args.rush_hour or args.record or args.name is not None or args.seconds is not None:
        parser.error("--rush-hour, --record, --name and --seconds require --benchmark")
    if args.native_1440 or args.framegen:
        if not (args.play and args.series_x) or (args.benchmark and not args.rush_hour):
            parser.error("--1440p and --framegen require --play --series-x or --benchmark --rush-hour")
        if args.native_1440 and args.output != "1080p":
            parser.error("Choose --1440p or another --output size")
    if args.arm64ec:
        if args.translator != CROSS or not (args.play or args.run):
            parser.error("--arm64ec requires crossarch and --play or --run")
        if not KERNELS.is_file():
            raise ValueError("Build the ARM64EC DLL with ./start-macos.sh --setup-crossarch first.")
    # Explicit paired comparisons deliberately share one executable.
    native_host = args.arm64ec and args.play
    binary = EC_HOST if native_host else BINARY
    variant = "crossarch-ec" if args.arm64ec else args.translator
    if args.series_x:
        if not (args.play or args.run) or (args.output != "1080p" and not (interactive or sized_benchmark)):
            parser.error("--series-x requires --play or --run. Comparisons and recorded routes require --output 1080p.")
        # A Rush Hour run may name FSR 4 when it also draws below the output size.
        scaled = sized_benchmark and args.fsr4 and args.render_scale
        if not interactive and not scaled and (
                (args.fsr4 or os.getenv("VODKA_FSR4", "off")) not in ("", "off") or args.fsr4_src):
            parser.error("Use --fsr4 off for the native Series X measurement, or add --render-scale")
        # Keep the existing Series X prefix and cache. The pipeline manifest
        # still checks compatibility, including the selected resolution.
        variant += "-x1080"
    if (args.fsr4 or args.fsr4_src) and not args.play:
        parser.error("--fsr4 and --fsr4-src require --play")
    # Story play honors the F10 choice even at 1:1. Measurements ignore what the
    # player last selected and use MetalFX unless --fsr4 names a mode.
    fsr4_env = {}
    if (interactive and (args.fsr4 or os.getenv("VODKA_FSR4")) != "off"
            or args.benchmark and args.fsr4 not in (None, "off")):
        fsr4_env = setup.fsr4_settings(args.fsr4, args.fsr4_src)
    output_size = args.output
    if args.output == "auto":
        output_size = setup.launch_output("auto", None)
    if args.auto_redstone:
        size = ("2304x1440" if args.native_1440 else "2560x1440" if args.output == "qhd"
                else setup.OUTPUT_SIZES.get(output_size, output_size))
        why = redstone_setup.unavailable(HOME, os.environ, size)
        if why:
            print(f"{why} MetalFX makes the extra frames.", flush=True)
        else:
            args.redstone = "2x"
    if args.redstone:
        fsr4_env = {**fsr4_env, "VODKA_REDSTONE_HOME": str(HOME)}
    elif args.retina_display and redstone_setup.installed(HOME) is not None:
        # Load the patched hook dylib for Retina Display Toggle without enabling Redstone FG.
        fsr4_env = {**fsr4_env, "VODKA_REDSTONE_HOME": str(HOME)}
    if args.prewarm and not args.play:
        parser.error("--prewarm requires --play")
    history = None
    if args.draw_history is not None:
        if not args.play:
            parser.error("--draw-history requires --play and cannot affect comparison runs")
        history = args.draw_history.expanduser().resolve()
        if not (history/"drawn-pipelines.txt").is_file():
            parser.error("Choose a pipelines directory containing drawn-pipelines.txt")
    if args.run is not None and not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", args.run):
        parser.error("--run needs a new pair name using letters, numbers, underscores or hyphens")
    saved = setup.load_paths()
    wine, lib, version = resolve_runtime(args.translator, saved, args.wine, args.gptk)
    print(f"Runtime: {args.translator} with D3DMetal {version}\nWine: {wine}\nGraphics: {lib}", flush=True)
    launch = bool(args.run or args.play)
    if not args.probe and not launch:
        print("Files checked. Use --probe to verify the loaded translator without opening the game.")
        return

    if launch:
        build = "--setup-crossarch" if args.translator == CROSS else "--setup"
        if args.translator == CROSS and not native_host:
            build += " --no-arm64ec"
        if not binary.is_file() or not saved.get("game"):
            raise ValueError(f"Run ./start-macos.sh {build} first to prepare the requested host.")
        if not binary_ready(args.arm64ec, history, paired=bool(args.run), binary=binary):
            raise ValueError(f"Rebuild with ./start-macos.sh {build} for the requested launch options.")
        if args.mvfg:
            with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
                if image.find(b"LARP_MACOS_MVFG") < 0:
                    raise ValueError(f"Rebuild with ./start-macos.sh {build} for direct MVFG.")
        if args.settle:
            with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
                if image.find(b"LARP_MACOS_SETTLE") < 0:
                    raise ValueError(f"Rebuild with ./start-macos.sh {build} for settle frame generation.")

    session = None
    if args.benchmark:
        import benchmark
        # settings() scrubs ambient D3DM_* variables. Only opt an isolated
        # replay into these experiments. Do not change normal play or recording.
        sampling = {}
        if not args.record:
            for key in benchmark.SAMPLING_FLAGS:
                value = os.getenv(key)
                if value is not None:
                    if value not in ("0", "1"):
                        raise ValueError(f"Benchmark {key} must be 0 or 1.")
                    sampling[key] = value
        profiles = os.getenv("LARP_SHADER_PROFILES", "").strip()
        if profiles.startswith("@"):
            raise ValueError("Use inline LARP_SHADER_PROFILES rules for reproducible benchmarks")
        if os.getenv("VODKA_BATCH_READBACKS") == "1" and os.getenv("LARP_BARRIER_PRUNE") != "1":
            raise ValueError("VODKA_BATCH_READBACKS requires LARP_BARRIER_PRUNE=1")
        if os.getenv("LARP_MACOS_RT_VERTEX_COPY") == "1" and os.getenv("LARP_MACOS_RT_SPECIALIZE") != "1":
            raise ValueError("LARP_MACOS_RT_VERTEX_COPY requires LARP_MACOS_RT_SPECIALIZE=1")
        if os.getenv("LARP_MACOS_FOLIAGE_V2") == "1" and os.getenv("LARP_MACOS_FOLIAGE") != "1":
            raise ValueError("LARP_MACOS_FOLIAGE_V2 requires LARP_MACOS_FOLIAGE=1")
        with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
            if image.find(b"Rush Hour" if args.rush_hour else b"LARP_MACOS_ROUTE_FILE") < 0:
                raise ValueError("Update this build with ./start-macos.sh --setup-crossarch first.")
            if args.series_s and image.find(b"invalid Series S benchmark preset") < 0:
                raise ValueError("Rebuild for Series S Rush Hour with ./start-macos.sh --setup-crossarch")
            if any(image.find(key.encode()) < 0 for key in sampling):
                raise ValueError("Rebuild for isolated D3DMetal pipeline caches before testing sampling flags.")
            if (os.getenv("LARP_THIN_STEAL_SMALLEST") == "surplus"
                    and image.find(b"LARP_THIN_STEAL_SMALLEST=surplus") < 0):
                raise ValueError("Rebuild for LARP_THIN_STEAL_SMALLEST=surplus before measuring submitter work.")
            if os.environ.get("LARP_HEAP_DIRECT") == "parallel" and image.find(b"LARP_HEAP_DIRECT=parallel") < 0:
                raise ValueError("Rebuild for LARP_HEAP_DIRECT=parallel before measuring striped writes.")
            for key in ("LARP_MACOS_FOLIAGE", "LARP_MACOS_EC_RECORDS", "VODKA_BATCH_READBACKS",
                        "LARP_MACOS_GI_PROBES", "LARP_SUBMIT_AHEAD", "LARP_CARRIERS", "LARP_MACOS_FOLIAGE_V2", "LARP_TEXTURE_AT_CACHE",
                        "LARP_PIXEL_WAVE_SKIP", "LARP_WATER_TAPS", "LARP_SUN_TILE_PACK", "LARP_MACOS_VIEW_SCAN", "LARP_MACOS_SPLIT_UNORM",
                        "LARP_MACOS_RT_VERTEX_COPY", "LARP_MACOS_BARRIER_LOOKAHEAD",
                        "LARP_MESH_DECLARED_PRUNE", "LARP_MACOS_MESH_PACK", "LARP_MACOS_MESH_DEPTH",
                        "LARP_MACOS_SAT_MUL", "LARP_MACOS_LATE_SRV", "LARP_MACOS_WAVE_PAIR", "LARP_MACOS_MASK32", "LARP_ONE_QUEUE", "LARP_HEAP_DIRECT", "LARP_OBJECT_DIRECT"):
                if os.getenv(key) == "1" and image.find(key.encode()) < 0:
                    raise ValueError(f"Rebuild with ./start-macos.sh --setup-crossarch for {key}.")
    base = HOME/"translator-comparison"
    base.mkdir(parents=True, exist_ok=True)
    # Use the same scheduling request on both sides of a comparison. Never
    # inherit WINE_THREAD_QOS or change Wine's regular launcher environment.
    overrides = {"WINE_THREAD_QOS": "1"} if args.thread_qos else {}
    if args.output == "qhd":
        # Produce the 16:9 picture at panel height before Wine scales the window.
        overrides.update(LARP_RESOLUTION="2560x1440", LARP_UPSCALER_SCALE="0.5")
    elif custom_output:
        overrides.update(LARP_RESOLUTION=output_size, LARP_UPSCALER_SCALE=setup.RENDER_SCALES["native"])
    elif args.output != "720p":
        overrides.update(LARP_RESOLUTION=setup.OUTPUT_SIZES[args.output],
                         LARP_UPSCALER_SCALE=setup.SERIES_S_SCALES[args.output])
    if args.series_x:
        # Use the temporal scaler as 1:1 AA. Never count interpolated frames
        # or inherit a saved FSR mode when measuring native Series X.
        size = overrides.get("LARP_RESOLUTION", SETTINGS["LARP_RESOLUTION"])
        overrides.update(LARP_RESOLUTION="2304x1440" if args.native_1440 else size,
                         LARP_UPSCALER="dlss", LARP_UPSCALER_SCALE="1.0",
                         LARP_FRAME_GENERATOR="dlss", LARP_FRAME_GENERATION="2x" if args.framegen else "off",
                         LARP_FRAME_RATE="30", LARP_RT="hardware")
        # A user can enable 2x from F10 even if Series X starts with it off.
        if args.framegen or (args.play and not args.benchmark):
            overrides["LARP_MVFG_FALLBACK"] = "0"
        if args.mvfg:
            overrides["LARP_MACOS_MVFG"] = "1"
        if args.framegen and args.benchmark and os.getenv("LARP_MACOS_INLINE_FG") == "1":
            overrides["LARP_MACOS_INLINE_FG"] = "1"
    # DXGI can still impose a smaller card budget. These are not process RAM limits.
    budget = []
    memory = None
    if args.series_s:
        overrides.update(LARP_UPSCALER="dlss", LARP_FRAME_GENERATION="off",
                         LARP_FRAME_RATE="0", LARP_RT="hardware")
        memory = series_s_memory(args.ram_profile or "full")
        picture = "720p → 1080p • hardware RT • uncapped" if args.benchmark else "hardware RT"
        print(f"Series S • {picture} • frame generation {'Redstone' if args.redstone else 'off'} • RAM profile {memory['profile']}", flush=True)
        if args.draw_distance:
            # This is a visual tradeoff, independent of the Mac's memory size.
            overrides["LARP_DRAW_SCALE"] = f"{args.draw_distance}%"
            print(f"Draw distance {args.draw_distance}% for objects and grass", flush=True)
        if memory["profile"] != "full":
            budget = ["--card-budget", str(memory["card_mib"]), "--stream-budget", str(memory["stream_mib"])]
            # Keep vodka.sh's decoded zlib cache disabled on every memory profile.
            overrides["LARP_KEPT_MIPS_MB"] = str(memory["kept_mips_mib"])
            print(f"Card budget {memory['card_mib']} MiB • streaming target {memory['stream_mib']} MiB • "
                  "texture and geometry detail may drop", flush=True)
    if args.settle:
        overrides["LARP_MACOS_SETTLE"] = "1"
    if args.redstone:
        # The game asks for MetalFX. The hook in D3DMetal answers with Redstone.
        overrides["LARP_MACOS_SETTLE"] = "0"
        if args.series_s:
            overrides.update(LARP_FRAME_GENERATOR="dlss", LARP_FRAME_GENERATION="2x", LARP_MVFG_FALLBACK="0")
        overrides.update(redstone_setup.settings(HOME, os.environ, overrides.get("LARP_RESOLUTION", SETTINGS["LARP_RESOLUTION"]),
                                                 args.redstone))
    if args.low_memory or args.no_framegen:
        overrides["LARP_FRAME_GENERATION"] = "off"
    if args.low_memory:
        # The same limits as --series-s --ram-profile 16.
        small = RAM_PROFILES["16"]
        budget = ["--card-budget", str(small["card_mib"]), "--stream-budget", str(small["stream_mib"])]
        overrides["LARP_KEPT_MIPS_MB"] = str(small["kept_mips_mib"])
        print(f"Series S • {small['card_mib']} MiB card budget • {small['stream_mib']} MiB streaming target • "
              "frame generation off • total memory may be higher", flush=True)
    if args.vsync and not args.no_vsync:
        overrides.update(LARP_VSYNC="1", LARP_NO_TEARING="1")
    if args.render_scale:
        overrides["LARP_UPSCALER_SCALE"] = args.render_scale
    if args.fps:
        overrides["LARP_FRAME_RATE"] = args.fps
    elif interactive:
        overrides["LARP_FRAME_RATE"] = "0"
    if interactive:
        picture = {**SETTINGS, **overrides}
        cap = "uncapped" if picture["LARP_FRAME_RATE"] == "0" else picture["LARP_FRAME_RATE"] + " FPS cap"
        print(f"Output {picture['LARP_RESOLUTION']} • render scale {picture['LARP_UPSCALER_SCALE']} • {cap}", flush=True)
    if args.borderless:
        overrides["LARP_DISPLAY_MODE"] = "borderless"
    if args.retina_display:
        overrides.update(
            FSR4_RETINA_UPSCALE="1",
            FSR4_PRESENT_AT_TIME="1",
            FSR4_RETINA_FILTER=os.environ.get("FSR4_RETINA_FILTER") or "catmull",
            FSR4_HDR_XDR_CAP=os.environ.get("FSR4_HDR_XDR_CAP") or "0",
            LARP_MACOS_PACING="0",
        )
        if not args.redstone:
            overrides["FSR4_FG"] = "metalfx"
    if launch:
        if native_host:
            overrides["VODKA_PROFILE"] = "release"
            print("VODKA host: ARM64EC release • x64 game via CrossArch", flush=True)
        game = setup.resolve_game(saved["game"], interactive=False)
        fxc = setup.compiler(True)
        manifest = dict(binary=setup.digest(binary), game=str(game), game_hash=setup.GAME_HASH,
                        version=version, shared=setup.digest(lib/"external/libd3dshared.dylib"),
                        d3dmetal=setup.digest(lib/"external/D3DMetal.framework/Versions/A/D3DMetal"),
                        fxc=setup.digest(fxc), settings={**SETTINGS, **overrides})
        if args.play:
            home = base/".play"/variant
        else:
            pair = base/args.run
            home = pair_home(pair, variant, manifest, HOME/"data")
    else:
        home = base/".probes"/args.translator

    home.mkdir(parents=True, exist_ok=True)
    # setup.runtime stages private links without editing the selected application.
    env = settings(home, args.translator, setup.runtime(wine, lib, home=home), lib)
    env.update(overrides)
    if args.play and args.translator == CROSS:
        import audio_follow
        audio_follow.configure_play(env, home, wine)
    if args.thread_qos:
        print("Requesting WINE_THREAD_QOS=1 (requires Wine support)", flush=True)
    evidence = probe(env)
    if not launch:
        return
    # Keep NGX detection markers, compiler DLL, bindings and mods separate from
    # the normal executable. A comparison never loads the user's mods.
    private_bin = home/"bin"
    private_bin.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=private_bin) as temp:
        staged = Path(temp)/"vodka.exe"
        shutil.copy2(binary, staged)
        if setup.digest(staged) != manifest["binary"]:
            raise ValueError("Shared build changed during the probe. Retry with the finished build.")
        if args.arm64ec:
            # The x64 control and candidate share the same binary and seed.
            # Keep the native module and its identity in the candidate only.
            dll = Path(temp)/KERNELS.name
            shutil.copy2(KERNELS, dll)
            digest = setup.digest(dll)
            if digest != setup.digest(KERNELS):
                raise ValueError("ARM64EC DLL changed during staging. Retry after building.")
            dll.replace(private_bin/KERNELS.name)
            (home/"arm64ec.sha256").write_text(digest + "\n")
            env["VODKA_ARM64EC"] = "1"
        staged.replace(private_bin/"vodka.exe")
    (private_bin/"nvngx_dlss.dll").touch(exist_ok=True)
    env["VODKA_COMPARE_BIN"] = str(private_bin)
    (home/"probe.txt").write_text(f"{wine}\n{lib}\n{evidence}")
    env["VODKA_FXC"] = str(fxc)
    if args.play:
        env.update(fsr4_env)
        # Metal 3 has the steadier frame times. FSR 4 encoded inline, Redstone 4x, and Retina Display Toggle prefer Metal 4.
        metal4 = os.environ.get("D3DM_MTL4")
        if metal4 in ("0", "1"):
            env["D3DM_MTL4"] = metal4
        elif os.environ.get("LARP_MACOS_FSR4_INLINE") == "1" or args.redstone == "4x" or args.retina_display:
            env["D3DM_MTL4"] = "1"
        # On Metal 3 the MetalFX interpolator fails with 0xbad00000 without a real output.
        if env.get("D3DM_MTL4") == "0":
            env["LARP_METALFX_FG_OUTPUT_REAL"] = "1"
        # Forward play controls to both prewarm and the title. Keep probes
        # and paired comparisons isolated from these overrides.
        for key, value in os.environ.items():
            if key.startswith(("LARP_DS_", "LARP_PADSPEAKER")) or key in (
                "LARP_EXIT_GAME", "LARP_STREAMED_DISCARD", "LARP_RGB32_RAW", "VODKA_KEEP_AWAKE",
                "LARP_AUDIO_TIMING", "LARP_MACOS_STEREO", "LARP_PIPELINE_WORKERS",
                "LARP_THIN_THREADS", "LARP_SUBMIT_AHEAD", "LARP_DSTORAGE_WORKERS",
                "LARP_INFLATE", "LARP_INFLATE_CACHE_MB", "LARP_IN_WORLD_PIPELINE_WORKERS", "LARP_HEAP_DIRECT",
                "LARP_PHOTO_DIR", "LARP_ANISOTROPY", "LARP_BARRIER_PRUNE", "LARP_RAIN_FIX",
                "LARP_MACOS_FAST_WAIT", "LARP_MACOS_STREAMING", "LARP_MACOS_COMPOSITE",
                "LARP_HDR", "LARP_MACOS_HDR_COMPOSITE", "LARP_METALFX_FG_OUTPUT_REAL",
                "LARP_MACOS_DIRECT_RECORDS", "LARP_MACOS_NATIVE_F16", "LARP_MACOS_PAGE_READS",
                "LARP_MACOS_HITCH_REPLAY", "LARP_MACOS_TRACE_REPLAY", "LARP_MACOS_SHARE_STATES",
                "LARP_MACOS_CACHED_DRAWS", "LARP_MACOS_EC_RECORDS", "LARP_MACOS_LATE_SRV",
                "LARP_MACOS_FIRST_USE", "LARP_MACOS_SHARED_PSO", "LARP_MACOS_NATIVE_PREWARM",
                "LARP_MACOS_FSR4_INLINE", "LARP_SHARPEN_RCAS_TILE", "LARP_CARD_TIMES",
                "LARP_MACOS_RT_REUSE", "LARP_MACOS_RT_COPIES",
                "LARP_THIN_PRIORITY", "LARP_THIN_TRACE_MS", "LARP_THIN_COMMAND_MS",
                "LARP_MACOS_AUDIO_STEADY", "LARP_MACOS_FG_COLOR_GUARD", "LARP_METALFX_FG_GUARD",
                "FSR4_MODEL", "FSR4_RCAS", "FSR4_HOOK_LOG",
                "FSR4_FG", "FSR4_REDSTONE_ROOT", "FSR4_REDSTONE_WAY",
                "FSR4_ANR_PACING", "FSR4_REDSTONE3X_HAIR_GUARD",
                "FSR4_REDSTONE_4X", "FSR4_LOCK_60", "FSR4_OUTPUT_CAP",
                "FSR4_RETINA_UPSCALE", "FSR4_RETINA_FILTER", "FSR4_PRESENT_AT_TIME", "FSR4_HDR_XDR_CAP",
                "FSR4_ANR_WHITE_NITS", "FSR4_ANR_RUNTIME",
                "LARP_TEMPO_RT", "LARP_TEMPO_PACK", "LARP_TEMPO_REFLECT_RAYS",
                "LARP_RT_LIGHT_HISTORY", "LARP_RT_HIT_LIGHT", "LARP_RT_REFLECTION_HISTORY",
                "LARP_RT_CACHE_CELLS", "LARP_RT_YOUNG_LIGHT",
                "LARP_FULL_SUN_SHADOWS", "LARP_RAY_BIN_OPT", "LARP_FIDELITY_RT",
                "LARP_WATER_REFLECT_FIX", "LARP_LIGHT_LIMITS", "LARP_DEPTH16_BIAS",
                "LARP_CONSERVATIVE_GRID", "LARP_CONSERVATIVE_GRID_LAYERS", "LARP_WIRE_FIX",
                "LARP_GUARDED_SELECTS", "LARP_LDS_WAITS", "LARP_HALVES_LOCAL_FOR",
                "LARP_MACOS_AGX_FAST_VALU", "LARP_TWIN_STRIPS", "LARP_CLAMP_HOIST", "LARP_JOIN_EDGES",
                "LARP_SHARPER_TEXTURES", "LARP_SUN_SHADOW_DISTANCE", "LARP_SUN_SHADOW_SHARPNESS",
                "LARP_HIT_RECORD_ENDS", "LARP_SHADER_REPLACE", "LARP_TEQUILA_SHADERS", "LARP_FIDELITY_SHADERS",
                "LARP_ANTI_LAG", "LARP_INPUT_FRESH",
                "LARP_METALFX_FG_REPAIR", "LARP_DSTORAGE_STAGING_MB", "LARP_STREAM_WATCH",
                "LARP_WATCH_HOT", "LARP_HOT_WINDOW_MS", "LARP_GUARD_HOT",
                "LARP_TITLE_PRIORITY", "LARP_FRAME_PACING", "LARP_ASYNC_COMPUTE",
                "LARP_SWAPCHAIN_BUFFERS", "LARP_OWNED",
                "LARP_SUBRENDER_LPT", "LARP_HOST_QUERIES",
            ):
                env[key] = value
        if not args.benchmark:
            # Decoder diagnostics for #3. Keep timing comparisons isolated.
            for key in ("LARP_XMA_SIMD", "LARP_DSP_SIMD", "LARP_AUDIO_ASYNC"):
                if os.environ.get(key) in ("0", "1"):
                    env[key] = os.environ[key]
        if not args.benchmark and env.get("LARP_MACOS_NATIVE_F16") == "color":
            del env["LARP_MACOS_NATIVE_F16"]
        if args.benchmark:
            # VODKA 0.9's adaptive flip hold adds a second delay below the
            # preset cap on CrossArch. It can make Rush Hour miss timed inputs.
            # Keep the title cap and VSync, and leave interactive F10 editable.
            env["LARP_FRAME_PACING"] = "0"
            env.update(sampling)
            if profiles:
                env["LARP_SHADER_PROFILES"] = profiles
            if os.environ.get("LARP_HEAP_DIRECT") == "parallel":
                env["LARP_HEAP_DIRECT"] = "parallel"
            for key in ("LARP_MACOS_FAST_RCP", "LARP_CLZERO_STATS",
                        "LARP_MACOS_GI_PROBES", "LARP_SUBMIT_AHEAD", "LARP_CARRIERS", "LARP_MACOS_FOLIAGE_V2", "LARP_TEXTURE_AT_CACHE",
                        "LARP_PIXEL_WAVE_SKIP", "LARP_WATER_TAPS", "LARP_SUN_TILE_PACK", "LARP_MACOS_VIEW_SCAN", "LARP_MACOS_SPLIT_UNORM",
                        "LARP_IDLE_THREADS", "LARP_HEAP_SCATTER", "LARP_MACOS_RT_SPECIALIZE",
                        "LARP_MACOS_RT_VERTEX_COPY", "LARP_MACOS_BARRIER_LOOKAHEAD",
                        "LARP_NO_LIVE_QUADS", "LARP_MACOS_FOLIAGE", "LARP_MACOS_EC_RECORDS",
                        "VODKA_BATCH_READBACKS", "LARP_MESH_DECLARED_PRUNE",
                        "LARP_MACOS_MESH_PACK", "LARP_MACOS_MESH_DEPTH", "LARP_MACOS_SAT_MUL",
                        "LARP_MACOS_LATE_SRV", "LARP_MACOS_WAVE_PAIR", "LARP_MACOS_MASK32", "LARP_ONE_QUEUE", "LARP_HEAP_DIRECT", "LARP_OBJECT_DIRECT"):
                if os.environ.get(key) == "1":
                    env[key] = "1"
            # Restrict runtime experiments to isolated benchmark saves.
            # In particular, fast-trace BLAS may exceed fixed title slots.
            for key, choices in (("LARP_THIN_STEAL_SMALLEST", ("0", "1", "surplus")),
                                 ("LARP_THIN_THREADS", ("4", "5", "6", "7", "8")),
                                 ("LARP_DSTORAGE_WORKERS", ("4", "8", "12")),
                                 ("LARP_HEAP_COALESCE", ("0", "1")),
                                 ("LARP_HEAP_GAP", ("0", "2048", "4096")),
                                 ("LARP_RT_FAST_TRACE", ("0", "all")),
                                 ("LARP_INFLATE", ("zlib", "libdeflate"))):
                value = os.getenv(key)
                if value:
                    if value not in choices:
                        raise ValueError(f"Benchmark {key} must be one of {', '.join(choices)}.")
                    env[key] = value
            # Rush Hour experiments by name, as JSON: {"LARP_CARRIERS": "1"}. Benchmarks only.
            env.update(json.loads(os.getenv("VODKA_BENCHMARK_SET", "{}")))
            session = benchmark.Session(HOME, args.name, args.record, args.seconds, rush_hour=args.rush_hour)
            data = session.data
            session.configure(env, series_s=args.series_s, memory=memory, draw_distance=args.draw_distance,
                              visuals=os.environ.get("VODKA_BENCHMARK_VISUALS") == "1",
                              motion=os.environ.get("VODKA_BENCHMARK_MOTION") == "1",
                              guided=os.environ.get("VODKA_BENCHMARK_GUIDED") == "1")
        else:
            if args.translator == CROSS:
                # Only the interactive Mac menu may change launch defaults for
                # the current session. Keep measurements and probes pinned.
                compact = memory and memory["profile"] != "full"
                env["VODKA_PLAY_PRESET"] = "low-memory" if args.low_memory or compact else "standard"
            else:
                env["VODKA_PLAY_PRESET"] = "rosetta"
            data = HOME/"data"
            data.mkdir(exist_ok=True)
            print(f"Using your regular save folder {data}", flush=True)
        env["LARP_DATA_DIR"] = "Z:" + str(data).replace("/", "\\")
        if history:
            env["LARP_MACOS_DRAW_HISTORY"] = "Z:" + str(history).replace("/", "\\")
            print(f"Using read-only pipeline history from {history}", flush=True)
        env.pop("LARP_MACOS_MUTE")
        env.pop("VODKA_SWITCH_PAD")
        log = session.run/"game.log" if session else home/f"play-{time.time_ns()}.log"
        if args.prewarm:
            print("Prewarming shaders and pipelines before launch. This can take a long time.", flush=True)
            # The prewarm subcommand includes this prefix's captured shader containers.
            # Run it with the same executable, device, settings and cache as play.
            with prewarm_progress.display() as stdout:
                subprocess.run(["sh", "tools/macos/vodka.sh", "prewarm", str(game.parent),
                                "--console", "series-x" if args.series_x else "series-s"],
                               env=env.copy(), cwd=ROOT, stdout=stdout, check=True)
            env["LARP_LAZY_PIPELINES"] = "0"
            print("Shader preparation finished. Starting with full pipeline preloading.", flush=True)
        else:
            env["LARP_MACOS_OVERLAP_PREWARM"] = "extended"
            env["LARP_MACOS_WARM_REQUEST"] = "Z:" + str(log.with_suffix(".warm")).replace("/", "\\")
    else:
        shutil.copytree(pair/"seed", home/"data")
        log = home/"game.log"
    if session and not args.record:
        session.cooldown_warning = host_pressure.wait_for_cooldown()
        if session.cooldown_warning:
            print(session.cooldown_warning + ". Keeping a standalone result.", flush=True)
    print(f"Starting {variant}. If the game stops, check this log: {log}", flush=True)
    monitor = args.benchmark or (args.play and os.environ.get("VODKA_HOST_PRESSURE") == "1")
    with log.open("xb") as stream, host_pressure.monitor(log, monitor, benchmark=args.benchmark), \
            benchmark_clocks.monitor(log, args.benchmark):
        subprocess.run(["sh", "tools/macos/vodka.sh", "run", "--console", "series-x" if args.series_x else "series-s", str(game),
                        *budget, "--execute", "--", "-skipToIIS"], env=env, cwd=ROOT, stdout=stream,
                       stderr=subprocess.STDOUT, check=True)
    if session:
        session.finish(log, manifest["binary"])


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        sys.exit(f"VODKA runtime: {exc}")
