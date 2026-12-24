"""Pinned, optional downloads for the Apple silicon launcher."""
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
from typing import NamedTuple

import setup


class Package(NamedTuple):
    label: str
    url: str
    sha256: str
    folder: str
    executable: str
    version: str = ""


WINE = Package(
    "MetalSharp Wine 17.0 for ARM64 with GPTK (1.6 GB)",
    "https://github.com/metalsharp/MetalSharp-Wine/releases/download/v17.0/MetalSharp-Wine-17.0-arm64.zip",
    "58cf423adc02731d9ab285d2b47c30d16eb6826c834c2f0e4ba512dba08fe6a9",
    "MetalSharp-Wine.app", "Contents/MacOS/wine", "17.0",
)
LLVM = Package(
    "LLVM-MinGW for ARM64EC (125 MB)",
    "https://github.com/mstorsjo/llvm-mingw/releases/download/20261202/llvm-mingw-20261202-ucrt-macos-universal.tar.xz",
    "cbf33e0d169989c45f250c01e22f6db85471def1c53474a9b408419de2f2e4fa",
    "llvm-mingw-20261202-ucrt-macos-universal", "bin/arm64ec-w64-mingw32-clang",
)


def location(package):
    return setup.HOME / "tools" / package.folder


def older(package, app):
    """The version of an installed app when it is older than the pinned one, otherwise None."""
    try:
        with (app / "Contents/Info.plist").open("rb") as f:
            found = str(plistlib.load(f)["CFBundleShortVersionString"])
        number = lambda version: [int(part) for part in version.split(".")]
        return found if number(found) < number(package.version) else None
    except (OSError, ValueError, KeyError, plistlib.InvalidFileException):
        return None


def upgrade(package):
    """Install the pinned version. An older download of ours stays beside it under its version."""
    dest = location(package)
    found = None if dest.is_symlink() else older(package, dest)
    if not found:
        return install(package)
    kept = dest.with_name(f"{dest.stem}-{found}{dest.suffix}")
    if os.path.lexists(kept):
        raise ValueError(f"{kept} already exists. Move it aside and retry.")
    if not subprocess.run(["/usr/bin/pgrep", "-f", str(dest)], stdout=subprocess.DEVNULL).returncode:
        raise ValueError("Close the game before updating MetalSharp Wine, then retry.")
    return install(package, replace=kept)


def offer_newer(app, *, always=False):
    """Ask to update an older Wine. Playing asks once for each version and never fails on it."""
    found = older(WINE, app)
    if not found:
        return app
    declined = setup.HOME / "tools" / f".wine-{WINE.version}-declined"
    if not sys.stdin.isatty() or declined.is_file() and not always:
        print(f"MetalSharp Wine {WINE.version} is available, {found} is installed. "
              "Run ./start-macos.sh --setup-crossarch to update.", flush=True)
        return app
    print(f"MetalSharp Wine {found} is installed at {app}. Version {WINE.version} is available. "
          "The old app is kept.", flush=True)
    try:
        dest = upgrade(WINE)
        declined.unlink(missing_ok=True)
        return dest
    except SystemExit:  # answered no
        declined.parent.mkdir(parents=True, exist_ok=True)
        declined.touch()
        print(f"Keeping MetalSharp Wine {found}. To update later, run ./start-macos.sh --setup-crossarch.", flush=True)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        if always:
            raise
        print(f"The update did not work ({error}). Playing with MetalSharp Wine {found}.", flush=True)
    return app


def install(package, *, replace=None):
    dest = location(package)
    if os.path.lexists(dest) and not replace:
        if (dest / package.executable).is_file() and os.access(dest / package.executable, os.X_OK):
            return dest
        raise ValueError(f"Incomplete installation at {dest}. Move it aside and retry.")
    print(f"Source: {package.url}\nLocal installation: {dest}", flush=True)
    setup.approve(f"Download and verify {package.label}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent, prefix=".download-") as tmp:
        archive = Path(tmp) / "download"
        subprocess.run(["/usr/bin/curl", "-fL", "--progress-bar", "--proto", "=https", "--proto-redir",
                        "=https", "--retry", "2", "--connect-timeout", "20", "-o", archive, package.url],
                       check=True)
        print("Checking SHA-256 before extraction…", flush=True)
        if setup.digest(archive) != package.sha256:
            raise ValueError(f"Checksum mismatch for {package.label}. Nothing was installed.")
        if package.url.endswith(".zip"):
            subprocess.run(["/usr/bin/ditto", "-x", "-k", archive, tmp], check=True)
        else:
            subprocess.run(["/usr/bin/tar", "-xf", archive, "-C", tmp], check=True)
        stage = Path(tmp) / package.folder
        binary = stage / package.executable
        if stage.is_symlink() or not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError(f"Expected {package.executable} in {package.folder}. Nothing was installed.")
        if replace:
            dest.rename(replace)
        try:
            stage.rename(dest)
        except OSError:
            if replace:
                replace.rename(dest)
            raise
    return dest


def build_arm64ec():
    env = os.environ.copy()
    if env.get("VODKA_LLVM_MINGW"):
        path = Path(env["VODKA_LLVM_MINGW"]).expanduser().resolve()
        if not os.access(path / LLVM.executable, os.X_OK):
            raise ValueError(f"Missing {path / LLVM.executable}. Correct or unset VODKA_LLVM_MINGW.")
        env["VODKA_LLVM_MINGW"] = str(path)
    elif not shutil.which(Path(LLVM.executable).name):
        env["VODKA_LLVM_MINGW"] = str(install(LLVM))
    print("Building the ARM64EC DLL…", flush=True)
    subprocess.run(["sh", "tools/macos/arm64ec/build.sh"], cwd=setup.ROOT, env=env, check=True)


def build_arm64ec_host():
    import arm64ec_sdk
    import translator

    target = "arm64ec-pc-windows-msvc"
    env = os.environ.copy()
    targets = subprocess.check_output(["rustup", "target", "list", "--installed"],
                                      cwd=setup.ROOT, text=True)
    if target not in targets.splitlines():
        setup.approve(f"Install the Rust target {target} for this project's toolchain")
        subprocess.run(["rustup", "target", "add", target], cwd=setup.ROOT, check=True)
    compiler = shutil.which(Path(LLVM.executable).name)
    if env.get("VODKA_LLVM_MINGW"):
        llvm = Path(env["VODKA_LLVM_MINGW"]).expanduser().resolve()
    elif compiler:
        llvm = Path(compiler).absolute().parent.parent
    else:
        llvm = install(LLVM)
    for tool in [LLVM.executable, "bin/arm64ec-w64-mingw32-clang++", "bin/llvm-lib", "bin/lld-link"]:
        if not os.access(llvm / tool, os.X_OK):
            raise ValueError(f"Missing {llvm / tool}. Use a complete LLVM-MinGW installation with VODKA_LLVM_MINGW.")
    env.update(VODKA_LLVM_MINGW=str(llvm), VODKA_ARM64EC_SDK=str(arm64ec_sdk.resolve()),
               CARGO_TARGET_DIR=str(setup.ROOT / "target"))
    subprocess.run(["sh", "tools/macos/build.sh", "--arm64ec"],
                   cwd=setup.ROOT, env=env, check=True)
    source = setup.ROOT / "target" / target / "release/vodka.exe"
    dest = translator.EC_HOST
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent, prefix=".host-") as tmp:
        staged = Path(tmp) / "vodka.exe"
        shutil.copy2(source, staged)
        if not translator.binary_ready(True, binary=staged):
            raise ValueError("The release build is missing the ARM64EC host. Existing installation unchanged.")
        staged.replace(dest)
    print(f"Installed VODKA ARM64EC release host: {dest}", flush=True)
