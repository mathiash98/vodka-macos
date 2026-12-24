"""Build or probe a private CoreAudio driver for MetalSharp Wine v17.

Use trusted Wine source and generated headers. The original CoreAudio source
is https://github.com/metalsharp/MetalSharp-Wine/blob/dd674e68b19fa02d8c8fdc4d0da47112602b225c/dlls/winecoreaudio.drv/coreaudio.c
Only the locally compiled driver is ad hoc signed. Wine, the host audio
settings and the normal game prefix are never modified by this tool.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import packages
import setup

ROOT = setup.ROOT
TOOLS = ROOT / "tools/macos"
OUTPUT = ROOT / "target/macos/audio-follow"
DRIVER = OUTPUT / "aarch64-unix/winevodkaaudio.so"
PROBE = OUTPUT / "audio-probe.exe"
PATCH = TOOLS / "patches/coreaudio-follow-default.patch"
REVISION = "dd674e68b19fa02d8c8fdc4d0da47112602b225c"
SOURCE = f"https://codeload.github.com/metalsharp/MetalSharp-Wine/tar.gz/{REVISION}"
SOURCE_SHA256 = "aceb9893d5fe565e87b0c803bf614a865641f48105d8663840b1f7e12a672697"
# Header-only dependencies of mmdeviceapi and audioclient in this Wine revision.
INTERFACES = ("objidlbase audioclient mmdeviceapi wtypesbase wtypes unknwn objidl oleidl oaidl "
              "servprov ocidl urlmon msxml propidl propsys structuredquerycondition shtypes").split()
READY = "vodkaaudio: default render endpoint ready, gain and period verified"


def require(path, expected):
    if not path.is_file() or setup.digest(path) != expected:
        raise ValueError(f"Missing or incompatible MetalSharp Wine v17 file: {path}")


def runtime(wine):
    lib = wine.resolve().parent.parent / "lib/wine"
    found = packages.older(packages.WINE, wine.resolve().parent.parent.parent)
    if found:
        raise ValueError(f"Live audio switching needs MetalSharp Wine {packages.WINE.version}, not {found}. "
                         "Run ./start-macos.sh --setup-crossarch to update.")
    require(lib / "aarch64-windows/mmdevapi.dll",
            "c81ecc29cc09ee30ed979873bc5be3130ec8552ae23ff43edbf39c9257f6eb02")
    return lib / "aarch64-unix"


def verify(driver):
    # CLT lipo parses everything after -verify_arch as architecture names (#41).
    subprocess.run(["/usr/bin/lipo", driver, "-verify_arch", "arm64"], check=True)
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", driver], check=True)


def build(wine, source, headers, coreaudio):
    unix = runtime(wine)
    drv = source / "dlls/winecoreaudio.drv"
    original = coreaudio or drv / "coreaudio.c"
    require(original, "71d49ab3368b8c209aec6f6c3e95cc8c46c08e3e2368064d3fb39ef9d6466237")
    require(drv / "coremidi.c", "4026bd3dfc38900f4e98d24b4834e21cf0abb9010198241c978c9ffe40073994")
    require(drv / "unixlib.h", "272231f2cef86b6255691e5d2e648e459eebbbd242dbb45e97bafd7508a7ab4d")
    require(source / "dlls/mmdevapi/unixlib.h",
            "0de9fde40d091d82afb74df6d01628b87044fc4e0976289af8872919cea2fc21")
    for header in ("config.h", "mmdeviceapi.h", "audioclient.h"):
        if not (headers / "include" / header).is_file():
            raise ValueError(f"Missing generated Wine header {headers}/include/{header}")

    DRIVER.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=OUTPUT) as tmp:
        stage = Path(tmp)
        library, probe = stage / DRIVER.name, stage / PROBE.name
        shutil.copyfile(original, stage / "coreaudio.c")
        subprocess.run(["/usr/bin/patch", "-p3", "-i", PATCH], cwd=stage, check=True)
        subprocess.run(["/usr/bin/clang", "-arch", "arm64", "-dynamiclib", "-O2", "-fPIC",
                        "-fvisibility=hidden", "-fno-strict-aliasing", "-D__WINESRC__", "-DWINE_UNIX_LIB",
                        "-I", drv, "-I", headers / "include", "-I", source / "include",
                        stage / "coreaudio.c", drv / "coremidi.c", unix / "ntdll.so",
                        "-install_name", "@rpath/" + DRIVER.name, "-Wl,-rpath," + str(unix),
                        "-framework", "CoreFoundation", "-framework", "CoreAudio", "-framework", "AudioUnit",
                        "-framework", "AudioToolbox", "-framework", "CoreMIDI", "-o", library], check=True)
        subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", "--timestamp=none", library], check=True)
        verify(library)
        subprocess.run(["x86_64-w64-mingw32-gcc", "-O2", "-Wall", "-Werror", TOOLS / "audio-probe.c",
                        "-lole32", "-luuid", "-o", probe], check=True)
        probe.replace(PROBE)
        library.replace(DRIVER)
    print(f"Built and verified {DRIVER}. Run python3 tools/macos/audio_follow.py --probe.")


def build_pinned(wine, archive=None):
    """Use Wine's own IDL compiler. No full Wine build or external configure scripts."""
    runtime(wine)
    widl = wine.resolve().with_name("widl")
    if not os.access(widl, os.X_OK) or not shutil.which("x86_64-w64-mingw32-gcc"):
        raise ValueError("Run ./start-macos.sh --setup-crossarch first. Audio needs MetalSharp v17 and mingw-w64.")
    OUTPUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=OUTPUT) as tmp:
        work = Path(tmp)
        if archive is None:
            print(f"Wine source: {SOURCE}", flush=True)
            setup.approve("Download and verify 84 MB of MetalSharp Wine v17 source to build the audio driver")
            archive = work / "source.tar.gz"
            subprocess.run(["/usr/bin/curl", "-fL", "--proto", "=https", "--proto-redir", "=https",
                            "--retry", "2", "--connect-timeout", "20", "-o", archive, SOURCE], check=True)
        require(archive, SOURCE_SHA256)
        source = work / f"MetalSharp-Wine-{REVISION}"
        subprocess.run(["/usr/bin/tar", "-xzf", archive.resolve(), "-C", work,
                        f"{source.name}/include", f"{source.name}/dlls/winecoreaudio.drv",
                        f"{source.name}/dlls/mmdevapi/unixlib.h"], check=True)
        headers = work / "build"
        include = headers / "include"
        include.mkdir(parents=True)
        # The two Darwin Unix units only need Wine's config include guard.
        (include / "config.h").write_text("#define __WINE_CONFIG_H\n")
        for name in INTERFACES:
            subprocess.run([widl, "-m64", "-nostdinc", "-I", source / "include", "-h",
                            "-o", f"{name}.h", source / "include" / f"{name}.idl"], cwd=include, check=True)
        build(wine, source, headers, None)


def signature():
    return " ".join(setup.digest(p) for p in (DRIVER, PROBE, PATCH))


def current():
    """Whether the enabled driver is the one built from this checkout's patch, for this Wine."""
    try:
        return (OUTPUT / "enabled").read_text().strip() == signature()
    except OSError:
        return False


def install(wine, lib, archive=None):
    import translator
    build_pinned(wine, archive)
    home = OUTPUT / "check"
    enable(translator.settings(home, translator.CROSS, wine, lib), home, wine)
    (OUTPUT / "enabled").write_text(signature() + "\n")
    (OUTPUT / "declined").unlink(missing_ok=True)
    print("Enabled live audio switching for CrossArch play and benchmarks.", flush=True)


def setup_default(wine, lib):
    # Like the other CrossArch downloads, offer the pinned source once in
    # Terminal. Headless starts must never block on a prompt or record a refusal.
    mode = os.getenv("LARP_MACOS_AUDIO_FOLLOW_DEFAULT")
    if mode == "0" or current():
        return
    if mode == "1" and DRIVER.is_file() and PROBE.is_file():
        return  # Explicit developer build, checked by enable() at launch.
    declined = OUTPUT / "declined"
    if declined.is_file() and mode != "1":
        return
    if not sys.stdin.isatty():
        print("Live audio switching needs one interactive setup. Run ./start-macos.sh --setup-audio.", flush=True)
        return
    try:
        install(wine, lib)
    except SystemExit:
        # setup.approve exits on a declined download. Only audio is optional.
        if mode == "1":
            raise
        declined.touch()
        print("Using standard Wine audio. Run ./start-macos.sh --setup-audio to enable switching.", flush=True)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        if mode == "1":
            raise
        print(f"Live audio setup unavailable ({error}). Using standard Wine audio.", flush=True)


def configure_play(env, home, wine):
    # Rush Hour goes through the same device check as a regular game.
    mode = os.getenv("LARP_MACOS_AUDIO_FOLLOW_DEFAULT")
    if mode == "1":
        enable(env, home, wine)
        return
    marker = OUTPUT / "enabled"
    if mode == "0" or not marker.is_file():
        return
    try:
        if marker.read_text().strip() != signature():
            raise ValueError("The audio build has changed.")
        enable(env, home, wine)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Live output switching unavailable ({error}). Using standard Wine audio. "
              "Run ./start-macos.sh --setup-audio to retry.", flush=True)


def enable(env, home, wine):
    if env.get("VODKA_COMPARE_TRANSLATOR") != "crossarch" or ":" in str(OUTPUT):
        raise ValueError("Live audio switching requires CrossArch and a checkout path without a colon.")
    if not DRIVER.is_file() or not PROBE.is_file():
        raise ValueError("Live audio switching needs a local driver. Run python3 tools/macos/audio_follow.py --help "
                         "or unset LARP_MACOS_AUDIO_FOLLOW_DEFAULT.")
    runtime(wine)
    verify(DRIVER)
    # Wine stores the backend name persistently. Do not leave the stock
    # prefix pointing at an unavailable driver on the next regular launch.
    prefix = home / "prefix-follow-output"
    if prefix.is_symlink():
        raise ValueError(f"Refusing symlink for private audio prefix {prefix}")
    settings = dict(WINEPREFIX=str(prefix), LARP_TEST_WINEPREFIX=str(prefix),
                    VODKA_AUDIO_DRIVER_ROOT=str(OUTPUT))
    script = r"""
. tools/macos/env.sh
"$WINE" reg.exe add 'HKLM\Software\Microsoft\Wow64\amd64' /ve /t REG_SZ /d libcrossarchitecture.dll /f
"$WINE" reg.exe add 'HKCU\Software\Wine\Drivers' /v Audio /t REG_SZ /d vodkaaudio /f
exec "$WINE" "$1"
"""
    result = subprocess.run(["/bin/sh", "-ec", script, "tools/macos/audio_follow.py", PROBE],
                            cwd=ROOT, env=dict(env, **settings, VODKA_AUDIO_PROBE="1"),
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            encoding="utf-8", errors="replace", timeout=120)
    if (result.returncode or READY not in result.stdout
            or "VODKA audio probe passed" not in result.stdout):
        raise ValueError(f"Private CoreAudio driver did not activate. Rebuild it or unset LARP_MACOS_AUDIO_FOLLOW_DEFAULT "
                         f"for normal playback.\n{result.stdout[-1500:]}")
    env.update(settings)
    print("CrossArch audio verified. Shared playback follows macOS Sound output.", flush=True)


def main():
    import translator
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--install", action="store_true", help="Build, check and enable for CrossArch play and benchmarks")
    parser.add_argument("--archive", type=Path, help="Use a locally cached, checksum-verified v17 archive")
    mode.add_argument("--build", action="store_true", help="Build only the private driver and x64 WASAPI probe")
    mode.add_argument("--probe", action="store_true", help="Verify backend and default output without playing sound")
    parser.add_argument("--source", type=Path, help="Wine v17 source tree with dlls/ and include/")
    parser.add_argument("--headers", type=Path, help="ARM64 Wine build tree containing generated include/")
    parser.add_argument("--coreaudio", type=Path, help="Optional pristine MetalSharp v17 coreaudio.c")
    args = parser.parse_args()
    if args.build and not (args.source and args.headers):
        parser.error("--build requires --source and --headers")
    if args.archive and not args.install:
        parser.error("--archive needs --install")
    wine, lib, _ = translator.resolve_runtime(translator.CROSS, setup.load_paths())
    if args.build:
        build(wine, args.source, args.headers, args.coreaudio)
    elif args.install:
        install(wine, lib, args.archive)
    else:
        home = OUTPUT / "check"
        enable(translator.settings(home, translator.CROSS, wine, lib), home, wine)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        raise SystemExit(f"Audio setup failed. {exc}")
