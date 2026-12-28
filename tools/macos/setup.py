"""First-run setup and game selection. The selected paths stay on this Mac."""
import argparse
import hashlib
import json
import math
import os
import platform
from pathlib import Path
import plistlib
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
HOME = Path(os.environ.get("LARP_MACOS_HOME", "~/.cache/vodka-macos")).expanduser().absolute()
CONFIG = HOME / "launcher.json"
CROSSOVER = Path("/Applications/CrossOver.app")
CX_NAMES = ("CrossOver", "CrossOver Preview", "CrossOver-Preview")
GAME_BYTES = 120181760
GAME_HASH = "e95020b2fa4a721db3df59fdecf75621730ac559d8835252f6c3b658d5a08993"
NEEDED = ("MicrosoftGame.config", "XboxBvhBuilder.dll", "amd_fidelityfx_loader_xbox.dll",
          "libHttpClient.GDK.dll", "Bink2Scarlett.dll", "common.rpf")
FXC_SHA = "4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3"
FXC_URL = "https://raw.githubusercontent.com/mozilla/fxc2/807d26f4e4e9e9d0d0d6c1e05493b28eafb20e91/dll/d3dcompiler_47.dll"
GPTK_LINK = "https://developer.apple.com/download/all/?q=Game%20Porting%20Toolkit"
# At 1080p output, keep launcher presets at 720p internal or above.
RENDER_SCALES = {"quality": "0.66666667", "ultra-quality": "0.77", "native": "1.0"}
OUTPUT_SIZES = {"720p": "1280x720", "1080p": "1920x1080", "4k": "3840x2160"}
MAX_OUTPUT_PIXELS = 14_400_000  # hosted render-target heap, see larp-ultrawide
FSR4_MODES = ("off", "full", "lossy", "full-rg", "lite", "lite-rg")
SERIES_S_SCALES = {"720p": "1.0", "1080p": RENDER_SCALES["quality"], "4k": "0.33333334"}


def native_display_size():
    """Read the main display's physical pixels for CrossArch --output auto."""
    import ctypes
    try:
        cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        ref = ctypes.c_void_p
        for query, result, arguments in (
            (cg.CGMainDisplayID, ctypes.c_uint32, []),
            (cg.CGDisplayCopyAllDisplayModes, ref, [ctypes.c_uint32, ref]),
            (cg.CGDisplayCopyDisplayMode, ref, [ctypes.c_uint32]),
            (cg.CGDisplayModeGetIOFlags, ctypes.c_uint32, [ref]),
            (cg.CGDisplayModeGetPixelWidth, ctypes.c_size_t, [ref]),
            (cg.CGDisplayModeGetPixelHeight, ctypes.c_size_t, [ref]),
            (cf.CFArrayGetCount, ctypes.c_long, [ref]),
            (cf.CFArrayGetValueAtIndex, ref, [ref, ctypes.c_long]),
            (cf.CFRelease, None, [ref]),
        ):
            query.restype, query.argtypes = result, arguments

        def pixels(mode):
            return cg.CGDisplayModeGetPixelWidth(mode), cg.CGDisplayModeGetPixelHeight(mode)

        display = cg.CGMainDisplayID()
        native = []
        modes = cg.CGDisplayCopyAllDisplayModes(display, None)
        if modes:
            try:
                for i in range(cf.CFArrayGetCount(modes)):
                    mode = cf.CFArrayGetValueAtIndex(modes, i)
                    if cg.CGDisplayModeGetIOFlags(mode) & 0x02000000:  # kDisplayModeNativeFlag
                        native.append(pixels(mode))
            finally:
                cf.CFRelease(modes)
        if not native:
            # Some external and virtual displays do not mark a native mode.
            mode = cg.CGDisplayCopyDisplayMode(display)
            if mode:
                try:
                    native.append(pixels(mode))
                finally:
                    cf.CFRelease(mode)
        width, height = max(native, key=lambda size: size[0] * size[1], default=(0, 0))
        if width > 0 and height > 0:
            return width, height
    except (OSError, AttributeError):
        pass
    raise ValueError("Cannot read the main display size. Use --output WIDTHxHEIGHT instead of auto.")


def play_output(value):
    """Parse a CrossArch output alias or exact size without changing its aspect."""
    if value in (*OUTPUT_SIZES, "qhd", "auto"):
        return value
    match = re.fullmatch(r"([1-9][0-9]{0,4})x([1-9][0-9]{0,4})", value)
    # Match the title patcher's side limits. The runtime also checks the
    # render-target and HUD budgets before it starts the title.
    if not match or not (640 <= int(match[1]) <= 7680 and 360 <= int(match[2]) <= 4320):
        raise argparse.ArgumentTypeError(
            "use auto, 720p, 1080p, qhd, 4k or WIDTHxHEIGHT (640–7680 wide, 360–4320 high)")
    if int(match[1]) * int(match[2]) > MAX_OUTPUT_PIXELS:
        raise argparse.ArgumentTypeError("the output exceeds the 14.4 million pixel budget")
    return value


def play_scale(value):
    """Parse the CrossArch render scale as a ratio of the output size."""
    if value in ("native", "1", "1.0"):
        return RENDER_SCALES["native"]
    if not re.fullmatch(r"0\.[0-9]+", value) or float(value) < 0.33:
        raise argparse.ArgumentTypeError("use native or a ratio from 0.33 to 1")
    return value


def play_fps(value):
    """Parse the CrossArch frame cap. Zero is VODKA's uncapped setting."""
    if value in ("uncapped", "0"):
        return "0"
    if not re.fullmatch(r"[1-9][0-9]{0,3}", value) or int(value) > 1000:
        raise argparse.ArgumentTypeError("use uncapped, 0 or a whole number from 1 to 1000")
    return value


def launch_output(option, configured):
    if not option or option == "auto":
        option = (configured or option or "").strip().lower()
        if not option:
            return None
    if option == "auto":
        width, height = native_display_size()
        option = f"{width}x{height}"
        if width > 7680 or height > 4320 or width * height > MAX_OUTPUT_PIXELS:
            # Only auto can reduce an oversize request. Use whole multiples
            # of the aspect ratio so neither the camera nor the HUD stretches.
            divisor = math.gcd(width, height)
            w, h = width // divisor, height // divisor
            count = min(7680 // w, 4320 // h, math.isqrt(MAX_OUTPUT_PIXELS // (w * h)))
            if w * count < 640 or h * count < 360:
                raise ValueError(f"No supported size matches {option} exactly. Use --output WIDTHxHEIGHT.")
            option = f"{w * count}x{h * count}"
        print(f"Main display {width}x{height}, requesting {option}", flush=True)
    if option == "qhd":
        return "2560x1440"
    if option in OUTPUT_SIZES:
        return OUTPUT_SIZES[option]
    try:
        return play_output(option)
    except argparse.ArgumentTypeError as exc:
        raise ValueError(f"Cannot use output {option!r}. {exc}") from exc


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def terminal_pick(prompt, paths=None):
    print(prompt, file=sys.stderr)
    if paths:
        for i, path in enumerate(paths, 1):
            print(f"  {i}. {path}", file=sys.stderr)
    while True:
        try:
            raw = input("Installation number (Return to quit) > " if paths else
                        "Drag a file or folder here, or paste its path (Return to quit) > ").strip()
        except EOFError:
            raw = ""
        if not raw:
            raise SystemExit("Setup stopped. Reopen Start VODKA.command to try again.")
        if paths:
            if raw.isdecimal() and len(raw) <= 10 and 1 <= int(raw) <= len(paths):
                return paths[int(raw) - 1]
            print(f"Enter a number from 1 to {len(paths)}.", file=sys.stderr)
            continue
        # Finder drops shell-escaped paths. Accept plain pasted paths too.
        # Never evaluate a pasted command or expand shell substitutions.
        try:
            parts = shlex.split(raw)
        except ValueError:
            parts = []
        for candidate in [raw] + (parts if len(parts) == 1 and parts[0] else []):
            try:
                path = Path(candidate).expanduser()
                if path.exists():
                    return path
            except (RuntimeError, ValueError, OSError):
                continue
        print(f"Location not found: {raw}. Try a single file or folder.", file=sys.stderr)


def pick(prompt, paths=None, *, manual=False):
    if manual:
        return terminal_pick(prompt, paths)
    if paths:
        script = '''on run itemsList
            set selected to choose from list itemsList with prompt "Select a VODKA game installation"
            if selected is false then error number -128
            return item 1 of selected
        end run'''
    else:
        script = '''use framework "AppKit"
        on run args
            set panel to current application's NSOpenPanel's openPanel()
            panel's setCanChooseFiles:true
            panel's setCanChooseDirectories:true
            panel's setMessage:(item 1 of args)
            panel's setPrompt:"Use this location"
            current application's NSApplication's sharedApplication()'s activateIgnoringOtherApps:true
            set response to panel's runModal()
            if (response as integer) is not 1 then return ""
            set locationURL to panel's |URL|()
            return locationURL's |path|() as text
        end run'''
    args = [str(p) for p in paths] if paths else [prompt]
    print(prompt, flush=True)
    try:
        result = subprocess.run(["osascript", "-e", script, *args], text=True, capture_output=True)
        selected = result.stdout.rstrip("\n")
        if result.returncode == 0 and selected:
            return Path(selected)
        if result.returncode and "(-128)" not in result.stderr:
            print(result.stderr.strip(), file=sys.stderr)
    except OSError as exc:
        print(f"Cannot open macOS picker: {exc}", file=sys.stderr)
    if not sys.stdin.isatty():
        raise SystemExit(f"No selection for: {prompt}\nReopen Start VODKA.command or run setup with --manual in Terminal.")
    print("No selection from the macOS picker. Continuing in Terminal.", file=sys.stderr)
    return terminal_pick(prompt, paths)


def resolve_game(value, *, interactive=True, manual=False):
    path = Path(value).expanduser().resolve()
    if not path.exists():
        raise ValueError(f"Game location is missing: {path}. Use --choose to select it again.")
    # A package file anchors discovery to its own folder. Only a folder
    # selection should trigger a recursive search through a library.
    single = path.is_file()
    anchor = single and (path.name.lower() in {name.lower() for name in NEEDED}
                         or path.suffix.lower() == ".rpf")
    matches, problems = [], []
    if anchor:
        entries = [(path.parent, [f.name for f in path.parent.iterdir() if f.is_file()])]
    elif single:
        entries = [(path.parent, [path.name])]
    else:
        if path == Path("/") or path == Path.home() or path == Path("/Volumes"):
            raise ValueError("Select a specific game or library folder.")
        def walk():
            for base, dirs, files in os.walk(path):
                dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d not in ("node_modules", "target"))
                yield Path(base), files
        entries = walk()
    for folder, files in entries:
        package = any(name.lower() in ("microsoftgame.config", "common.rpf") for name in files)
        for name in files:
            # Avoid stat-ing every asset on a large external drive. In
            # a package folder even an extensionless rename is fine.
            if not package and not single and not name.lower().endswith(".exe"):
                continue
            exe = folder / name
            if not exe.is_file() or exe.stat().st_size != GAME_BYTES or digest(exe) != GAME_HASH:
                continue
            available = {f.name.lower() for f in folder.iterdir() if f.is_file()}
            missing = [f for f in NEEDED if f.lower() not in available]
            if missing:
                problems.append(f"{exe} needs these files alongside it: {', '.join(missing)}")
            else:
                matches.append(exe)
    if not matches:
        raise ValueError("\n".join(problems) or
                         f"No supported 1.0.2.1 executable in {path}. Select the unpacked Xbox Series game.")
    if len(matches) == 1:
        return matches[0]
    if not interactive:
        raise ValueError("Multiple installations found. Pass one executable:\n" +
                         "\n".join(map(str, sorted(matches))))
    return pick("Select an installation", sorted(matches), manual=manual)


def select_game(value, *, check=False, manual=False):
    prompt = "Select the unpacked 1.0.2.1 game folder containing MicrosoftGame.config and common.rpf"
    if check:
        if not value:
            raise ValueError("Pass the game path or run without --check for the picker.")
        return resolve_game(value, interactive=False)
    while True:
        candidate = value or pick(prompt, manual=manual)
        try:
            return resolve_game(candidate, manual=manual)
        except (ValueError, OSError) as exc:
            print(exc, file=sys.stderr)
            prompt = f"{exc}\nChoose another location or cancel."
            value = None


def default_wine():
    local = ROOT / "target/wine-cx/bin/wine"
    if local.is_file():
        return local
    return next((app for name in CX_NAMES if (app := CROSSOVER.with_name(name + ".app")).is_dir()), CROSSOVER)


def wine_path(value):
    p = Path(value).expanduser().absolute()
    bundled = [p / "Contents/SharedSupport" / name / "bin/wine" for name in CX_NAMES]
    for f in (*bundled, p / "bin/wine", p):
        if f.is_file() and os.access(f, os.X_OK):
            return f
    raise ValueError(f"Select CrossOver.app or the path to bin/wine. Tried {p}.")


def metal_version(lib, arch="x86_64"):
    res = lib / "external/D3DMetal.framework/Versions/A/Resources"
    try:
        with (res / "Info.plist").open("rb") as f:
            version = str(plistlib.load(f)["CFBundleShortVersionString"])
    except (OSError, KeyError, plistlib.InvalidFileException):
        return None
    m = re.fullmatch(r"(\d+)\.(\d+)(?:b(\d+))?", version)
    if not m or tuple(int(x or 9999) for x in m.groups()) < (4, 0, 3):
        return None
    if not all(p.is_file() for p in (res / "libdxcompiler.dylib", lib / "external/libd3dshared.dylib",
                                      lib / f"wine/{arch}-windows/d3d12.dll", lib / f"wine/{arch}-windows/dxgi.dll")):
        return None
    return version


def gptk_path(value, arch="x86_64"):
    p = Path(value).expanduser().resolve()
    bundled = [f"Contents/SharedSupport/{name}/{sub}" for name in CX_NAMES
               for sub in ("lib64/apple_gptk", "lib/apple_gptk", "lib")]
    for sub in (".", "lib", "redist/lib", "lib64/apple_gptk", "lib/apple_gptk", *bundled):
        if metal_version(p / sub, arch):
            return (p / sub).resolve()
    raise ValueError(f"Select GPTK 4.0 beta 3 or later's complete redist/lib folder (external and wine).\n{GPTK_LINK}")



def runtime(wine, lib, *, home=None):
    # CrossOver resolves its graphics backend relative to CX_ROOT, even
    # when WINEDLLPATH includes a different GPTK. Link a private layout
    # to the signed loader and the selected redist without editing either.
    cx = wine.parent.parent
    # Preview can use an external GPTK without a lib64/apple_gptk folder.
    # Passing its bin/wine wrapper to Wine would open the default bottle.
    bundle = cx.parent.name == "SharedSupport" and cx.name in CX_NAMES
    if not bundle and not (cx / "lib64/apple_gptk").is_dir():
        return wine
    if not os.access(cx / "bin/wineloader", os.X_OK):
        if bundle:
            raise ValueError(f"Missing executable CrossOver loader in {cx}/bin. Select a complete installation.")
        return wine
    key = hashlib.sha256(os.fsencode(cx) + b"\0" + os.fsencode(lib)).hexdigest()[:16]
    home = home or HOME
    root = home / ("cx-" + key)
    if not root.exists():
        stage = Path(tempfile.mkdtemp(prefix=".cx-", dir=home))
        try:
            for item in cx.iterdir():
                if item.name not in ("lib", "lib64", "bin"):
                    (stage / item.name).symlink_to(item)
            for directory in ("bin", "lib", "lib64"):
                dest = stage / directory
                dest.mkdir()
                if directory in ("lib", "lib64") and not (cx / directory).is_dir():
                    continue
                for item in (cx / directory).iterdir():
                    if item.name not in ("apple_gptk", "external"):
                        (dest / item.name).symlink_to(item)
            for folder in ("lib", "lib64"):
                (stage / folder / "apple_gptk").symlink_to(lib)
            (stage / "lib/external").symlink_to(lib / "external")
            stage.rename(root)
        finally:
            if stage.exists():
                shutil.rmtree(stage)
    return root / "bin/wine"

def load_paths():
    if not CONFIG.exists():
        return {}
    try:
        saved = json.loads(CONFIG.read_text())
        if not isinstance(saved, dict) or not all(isinstance(v, str) for v in saved.values()):
            raise ValueError
        return saved
    except ValueError as exc:
        raise ValueError(f"Invalid settings in {CONFIG}. Move just launcher.json aside and restart "
                         "to select the game again. Keep your data folder.") from exc


def save_paths(paths):
    HOME.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=HOME, delete=False) as f:
        json.dump({k: str(v) for k, v in paths.items()}, f, indent=2)
        f.write("\n")
    os.replace(f.name, CONFIG)


def approve(action):
    if sys.stdin.isatty():
        try:
            if input(f"{action}? [y/N] ").strip().lower() in ("y", "yes"):
                return
        except EOFError:
            pass
    raise SystemExit(f"Setup stopped. Still needed: {action}")


def require_tools(check, *, build=True):
    if build and subprocess.run(["/usr/bin/arch", "-x86_64", "/usr/bin/true"], stderr=subprocess.DEVNULL).returncode:
        if check:
            raise ValueError("Rosetta is missing. https://support.apple.com/en-us/102527")
        approve("Open Apple's Rosetta installer")
        subprocess.run(["/usr/sbin/softwareupdate", "--install-rosetta"], check=True)
    # The runtime probe compiles a small x64 test even on a warm launch.
    packages = []
    mingw = Path(os.environ.get("MINGW_PREFIX", "/opt/homebrew/opt/mingw-w64/toolchain-x86_64"))
    if not shutil.which("x86_64-w64-mingw32-gcc") or (build and not (mingw/"bin/x86_64-w64-mingw32-gcc").is_file()):
        packages.append("mingw-w64")
    if build:
        for pkg, file in (("llvm", "llvm/bin/clang++"), ("lld", "lld/bin/ld.lld")):
            if not (Path("/opt/homebrew/opt") / file).is_file():
                packages.append(pkg)
        if not shutil.which("rustup"):
            packages.append("rustup")
    if packages:
        if not shutil.which("brew"):
            message = "Install Apple silicon Homebrew from https://brew.sh/ and reopen Start VODKA.command."
            if not check and sys.stdin.isatty():
                print(message, flush=True)
                approve("Open the official Homebrew installation page")
                subprocess.run(["/usr/bin/open", "https://brew.sh/"], check=True)
            raise ValueError(message)
        if check:
            raise ValueError("Missing Homebrew tools: " + ", ".join(packages))
        approve("Install with Homebrew: " + ", ".join(packages))
        subprocess.run(["brew", "install", *packages], check=True)
    if not build:
        return
    version = re.search(r'channel = "([^"]+)"', (ROOT / "rust-toolchain.toml").read_text()).group(1)
    target = "x86_64-pc-windows-gnullvm"
    query = ["rustup", "target", "list", "--toolchain", version, "--installed"]
    installed = subprocess.run(query, cwd=ROOT, capture_output=True, text=True,
                               env=dict(os.environ, RUSTUP_AUTO_INSTALL="0"))
    if installed.returncode or target not in installed.stdout.splitlines():
        if check:
            raise ValueError(f"Missing rustup toolchain {version} or target {target}")
        approve(f"Install Rust {version} and the targets in rust-toolchain.toml")
        subprocess.run(["rustup", "toolchain", "install"], cwd=ROOT, check=True)
    print(f"Rosetta, LLVM, lld, MinGW and Rust {version} available.", flush=True)


def compiler(check):
    choices = [HOME/"bin/d3dcompiler_47.dll", ROOT/"../zzoko-larp-macos/macos/preload/d3dcompiler_47.dll"]
    if os.environ.get("VODKA_FXC"):
        choices = [Path(os.environ["VODKA_FXC"]).expanduser().absolute()]
    for candidate in choices:
        if candidate.is_file():
            if digest(candidate) not in (FXC_SHA, "33e3aa69151c9094153924c1e9b4b44faeb221d185947f92e4910cc1c4e6f801"):
                raise ValueError(f"Unrecognized SHA-256 for {candidate}. Set VODKA_FXC to a verified x64 compiler.")
            return candidate
    if check or os.environ.get("VODKA_FXC"):
        raise ValueError("Missing Microsoft d3dcompiler_47.dll. Run --setup-crossarch or --setup, or correct VODKA_FXC.")
    approve("Download the SHA-256 pinned Microsoft x64 compiler from Mozilla's fxc2 repository")
    dest = choices[0]
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as f:
        temp = Path(f.name)
    try:
        subprocess.run(["/usr/bin/curl", "-fsSL", "--proto", "=https", "-o", str(temp), FXC_URL], check=True)
        if digest(temp) != FXC_SHA:
            raise ValueError("Microsoft compiler checksum failed.")
        os.replace(temp, dest)
    finally:
        temp.unlink(missing_ok=True)
    return dest


def fsr4_settings(mode, source):
    import fsr4
    mode = mode or os.getenv("VODKA_FSR4")
    if not mode:
        return fsr4.menu_settings(HOME)
    if mode == "off":
        return {}
    if mode not in FSR4_MODES:
        raise ValueError("Unknown FSR 4 mode")
    if os.getenv("LARP_MACOS_FSR4_INLINE") == "1":
        if mode != "full-rg" or source or os.getenv("VODKA_FSR4_SRC") or not fsr4.installed_runtime(HOME, True):
            raise ValueError("Install FSR 4 with --inline-metal4 first, then use --fsr4 full-rg without --fsr4-src")
        return {"VODKA_FSR4": mode, "VODKA_FSR4_INSTALLED_HOME": str(HOME)}
    if mode == "full-rg" and not (source or os.getenv("VODKA_FSR4_SRC")) and fsr4.installed_runtime(HOME):
        return {"VODKA_FSR4": mode, "VODKA_FSR4_INSTALLED_HOME": str(HOME)}
    src = fsr4.find_source_dir(source or os.getenv("VODKA_FSR4_SRC"))
    return {"VODKA_FSR4": mode, "VODKA_FSR4_SRC": str(src)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", nargs="?", help="game folder, executable, MicrosoftGame.config or .rpf")
    parser.add_argument("--manual", action="store_true", help="enter paths in Terminal without a macOS picker")
    parser.add_argument("--choose", action="store_true", help="forget the current game selection and pick again")
    parser.add_argument("--wine", help="CrossOver.app, Wine root or bin/wine")
    parser.add_argument("--gptk", help="GPTK redist/lib or a folder containing it")
    parser.add_argument("--console", choices=("series-s", "series-x"), help="console profile for this launch")
    parser.add_argument("--output", type=play_output, help="720p, 1080p, qhd, 4k, WIDTHxHEIGHT or auto for the main display")
    parser.add_argument("--render-mode", choices=RENDER_SCALES, help="internal render scale for this launch")
    parser.add_argument("--fps", type=play_fps, help="uncapped (default), 0 or a game FPS limit from 1 to 1000")
    parser.add_argument("--fsr4", choices=FSR4_MODES, help="replace MetalFX temporal upscaling with native FSR 4 for this launch")
    parser.add_argument("--fsr4-src", help="path to cloned pikandchute/fsr4-native-macos repository")
    intro = parser.add_mutually_exclusive_group()
    parser.set_defaults(start_mode="quick")
    intro.add_argument("--quick-start", dest="start_mode", action="store_const", const="quick",
                       help="skip the intro and confirm the initial Player A prompt once (default)")
    intro.add_argument("--skip-intro", dest="start_mode", action="store_const", const="manual",
                       help="skip the intro video and choose the player manually")
    intro.add_argument("--no-quick-start", dest="start_mode", action="store_const", const="full",
                       help="show the intro and choose the player manually")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="validate paths and dependencies only")
    parser.add_argument("--if-needed", action="store_true", help=argparse.SUPPRESS)
    native = parser.add_mutually_exclusive_group()
    native.add_argument("--arm64ec", action="store_true", default=None,
                        help="build the ARM64EC release host and DLL (default for --setup-crossarch)")
    native.add_argument("--no-arm64ec", dest="arm64ec", action="store_false",
                        help="build the x64 host without the ARM64EC SDK or DLL")
    mode.add_argument("--setup-crossarch", action="store_true",
                      help="save the game and build using ARM64 MetalSharp Wine and its bundled GPTK")
    mode.add_argument("--setup", action="store_true", help="save paths and build without launching")
    mode.add_argument("--prewarm", action="store_true", help="compile discoverable shaders, then launch with full pipeline preloading")
    mode.add_argument("--pad-test", action="store_true", help="check Switch Pro input for 15 seconds")
    args = parser.parse_args()
    os.environ.pop("VODKA_FSR4_INSTALLED_HOME", None)
    os.environ.pop("VODKA_FSR4_MENU", None)
    if (args.arm64ec is not None or args.if_needed) and not args.setup_crossarch:
        parser.error("Use ARM64EC options with --play or --setup-crossarch.")
    if args.arm64ec is None:
        args.arm64ec = args.setup_crossarch
    if args.setup_crossarch and int(platform.mac_ver()[0].split(".")[0] or 0) < 27:
        parser.error("CrossArch needs macOS 27 or later. Use --setup for x64 Wine.")
    if args.setup_crossarch and (args.console or args.output or args.render_mode or args.fps or args.fsr4
                                  or args.fsr4_src or args.start_mode != "quick"):
        parser.error("--setup-crossarch only prepares the installation. Use --play for launch options.")
    if args.setup_crossarch and (args.wine or args.gptk):
        parser.error("Use VODKA_ARM_WINE and VODKA_COMPARE_GPTK for CrossArch runtime overrides.")
    if args.fsr4 == "off":
        os.environ.pop("VODKA_FSR4", None)
    use_menu = (not os.getenv("LARP_DATA_DIR") and os.getenv("D3DM_ENABLE_METALFX", "1") == "1"
                and os.getenv("LARP_UPSCALER", "dlss") in ("dlss", "1"))
    if not args.setup_crossarch and (args.fsr4 or os.getenv("VODKA_FSR4") or use_menu):
        os.environ.update(fsr4_settings(args.fsr4, args.fsr4_src))
    if args.output == "720p":
        if args.render_mode not in (None, "native"):
            parser.error("720p output requires native rendering. Use --output 1080p for upscaling.")
        args.render_mode = "native"
    if args.pad_test:
        os.chdir(ROOT)
        os.execl("/bin/sh", "sh", "-ec", 'ROOT="$PWD"; . tools/macos/pad.sh; vodka_pad_tool; exec "$pad_tool" --test')
    saved = load_paths()
    if args.setup_crossarch and (not args.if_needed or not saved.get("game")):
        print("CrossArch setup • No CrossOver installation needed.\n"
              "Setup checks your game and asks before installing missing tools or downloading Wine.",
              flush=True)
    supplied = args.game or os.getenv("VODKA_GAME")
    if args.choose and (args.game or args.check):
        parser.error("--choose opens the picker. Omit the game path and --check.")
    if supplied and not args.choose:
        exe = resolve_game(supplied, interactive=not args.check, manual=args.manual)
    else:
        choose = args.choose or (args.manual and not args.check)
        exe = select_game(None if choose else saved.get("game"), check=args.check, manual=args.manual)
    print(f"Game 1.0.2.1: {exe}", flush=True)
    if args.setup_crossarch:
        import translator
        ready = args.if_needed and translator.binary_ready(args.arm64ec)
        require_tools(False, build=not ready)
        wine, lib, version = translator.resolve_runtime(translator.CROSS, saved, install=True, upgrade=not args.if_needed)
        # Rosetta has separate loader and GPTK choices. Keep those intact.
        paths = dict(saved, game=exe)
        os.environ.update(VODKA_COMPARE_TRANSLATOR=translator.CROSS, VODKA_PROFILE=translator.PROFILE)
    else:
        require_tools(args.check)
        wine = args.wine or os.getenv("WINE") or saved.get("wine")
        if not wine:
            wine = default_wine()
        if not args.check and not Path(wine).expanduser().exists():
            wine = pick("Select CrossOver.app or bin/wine. Download CrossOver from codeweavers.com/crossover/download", manual=args.manual)
        wine = wine_path(wine)
        gptk = args.gptk or os.getenv("VODKA_GPTK_LIB") or saved.get("gptk")
        if not gptk:
            bundled = [wine.parent.parent / "lib64/apple_gptk", wine.parent.parent / "lib/apple_gptk",
                       wine.parent.parent / "lib",
                       HOME/"gptk/redist/lib", ROOT/"../zzoko-larp-macos/macos/cxroot-gptk4/Contents/SharedSupport/CrossOver/lib64/apple_gptk"]
            gptk = next((p for p in bundled if metal_version(p)), None)
        if not args.check and (not gptk or not Path(gptk).expanduser().exists()):
            print("Download the evaluation environment from " + GPTK_LINK, flush=True)
            gptk = pick("Select Apple's GPTK 4 evaluation environment folder containing redist/lib", manual=args.manual)
        if not gptk:
            raise ValueError("Supply --gptk PATH to the GPTK 4 redist/lib folder. " + GPTK_LINK)
        lib = gptk_path(gptk)
        version = metal_version(lib)
        paths = dict(game=exe, wine=wine, gptk=lib)
    fxc = compiler(args.check)
    print(f"Wine: {wine}\nD3DMetal {version}: {lib}\nFXC: {fxc}", flush=True)
    if args.check:
        return
    if {k: str(v) for k, v in paths.items()} != saved:
        save_paths(paths)
    os.environ.update(WINE=str(runtime(wine, lib)), VODKA_GPTK_LIB=str(lib), VODKA_FXC=str(fxc))
    os.environ.setdefault("VODKA_PROFILE", "macdev")
    os.chdir(ROOT)
    if args.setup_crossarch:
        import packages
        if args.arm64ec:
            if not ready:
                print("Building the ARM64EC release host. For the x64 host, use "
                      "./start-macos.sh --play --no-arm64ec.", flush=True)
                packages.build_arm64ec_host()
            if not ready or not translator.KERNELS.is_file() or not translator.KERNELS.stat().st_size:
                packages.build_arm64ec()
        elif not ready:
            print("Building the x64 VODKA host.", flush=True)
            subprocess.run(["sh", "tools/macos/build.sh"], check=True)
        import audio_follow
        audio_follow.setup_default(wine, lib)
        if not args.if_needed:
            flag = "" if args.arm64ec else " --no-arm64ec"
            print(f"Setup complete. Play with ./start-macos.sh --play{flag}", flush=True)
        return
    if args.setup:
        return os.execl("tools/macos/build.sh", "tools/macos/build.sh")
    console = ["--console", args.console] if args.console else []
    if args.prewarm:
        print("Prewarming shaders. This can take a long time. The game will start automatically.", flush=True)
        subprocess.run(["tools/macos/vodka.sh", "prewarm", str(exe.parent), *console], check=True)
        # The first invocation already built this profile. Replay the real
        # render states at launch in addition to the offline shader scan.
        os.environ.update(VODKA_SKIP_BUILD="1", LARP_LAZY_PIPELINES="0")
        print("Starting VODKA with full pipeline preloading for this launch.", flush=True)
    # Only explicit choices override the environment. Keep these settings
    # out of launcher.json and the offline shader scanner.
    output = launch_output(args.output, os.getenv("LARP_RESOLUTION"))
    if output:
        os.environ["LARP_RESOLUTION"] = output
    if args.render_mode:
        os.environ["LARP_UPSCALER_SCALE"] = RENDER_SCALES[args.render_mode]
    elif args.output == "qhd" and not os.getenv("LARP_UPSCALER_SCALE"):
        os.environ["LARP_UPSCALER_SCALE"] = "0.5"
    elif args.output and args.output not in (*OUTPUT_SIZES, "qhd") and not os.getenv("LARP_UPSCALER_SCALE"):
        os.environ["LARP_UPSCALER_SCALE"] = RENDER_SCALES["native"]
    elif args.output == "4k" and not os.getenv("LARP_UPSCALER_SCALE"):
        # Keep the same 1280x720 input as the default 1080p launch.
        os.environ["LARP_UPSCALER_SCALE"] = SERIES_S_SCALES["4k"]
    if args.fps:
        os.environ["LARP_FRAME_RATE"] = args.fps
    title_args = [] if args.start_mode == "full" else ["--", "-skipToIIS"]
    if args.start_mode == "quick":
        os.environ["LARP_MACOS_QUICK_START"] = "1"
        os.environ.setdefault("LARP_MACOS_OVERLAP_PREWARM", "extended")
    else:
        os.environ.pop("LARP_MACOS_QUICK_START", None)
    os.execl("tools/macos/vodka.sh", "tools/macos/vodka.sh", "run", *console, str(exe), "--execute", *title_args)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        raise SystemExit(f"VODKA setup: {exc}")
