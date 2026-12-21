"""Install only Microsoft import libraries for the native CrossArch host.

The package list is fixed to MSVC 14.44 and Windows SDK 10.0.26100.
Like WinMac, use the hybrid ARM64 libraries with the ARM64EC linker.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

import setup

PINS = Path(__file__).parent / "arm64ec/sdk.json"
WINMAC = Path.home() / "Library/Caches/winmac-macos-arm64/arm64ec-sdk"
REQUIRED = ("crt/lib/arm64ec/msvcrt.lib", "crt/lib/arm64ec/libcmt.lib",
            "sdk/lib/um/arm64/kernel32.lib", "sdk/lib/ucrt/arm64/ucrt.lib")


def ready(root):
    return all((root / rel).is_file() and (root / rel).stat().st_size for rel in REQUIRED)


def unpack(work, files, stage):
    crt = stage / "crt/lib/arm64ec"
    crt.mkdir(parents=True)
    for name in files:
        if name.endswith(".vsix"):
            with zipfile.ZipFile(work / name) as package:
                for entry in package.namelist():
                    path = Path(entry.replace("\\", "/").lower())
                    if path.suffix == ".lib" and path.parent.parts[-2:] == ("lib", "arm64"):
                        with package.open(entry) as src, (crt / path.name).open("wb") as dst:
                            shutil.copyfileobj(src, dst)
        elif name.endswith(".msi"):
            extracted = work / "extracted"
            extracted.mkdir(exist_ok=True)
            subprocess.run(["msiextract", "-C", extracted, work / name],
                           stdout=subprocess.DEVNULL, check=True)
    for path in (work / "extracted").rglob("*"):
        kind, arch = path.parent.parts[-2:]
        if (path.suffix.lower() == ".lib" and arch.lower() == "arm64"
                and kind.lower() in ("um", "ucrt") and path.is_file()):
            dest = stage / "sdk/lib" / kind.lower() / "arm64"
            dest.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, dest / path.name.lower())
    if not ready(stage):
        raise ValueError("Incomplete ARM64EC libraries. Set VODKA_ARM64EC_SDK or use --no-arm64ec.")


def resolve():
    override = os.environ.get("VODKA_ARM64EC_SDK")
    if override:
        sdk = Path(override).expanduser().resolve()
        if not ready(sdk):
            raise ValueError(f"Incomplete VODKA_ARM64EC_SDK at {sdk}. Correct or unset it.")
        return sdk
    dest = setup.HOME / "tools/arm64ec-sdk"
    for existing in (dest, WINMAC):
        if ready(existing):
            print(f"Using existing ARM64EC import libraries (read only): {existing}", flush=True)
            return existing
    if os.path.lexists(dest):
        raise ValueError(f"Incomplete SDK at {dest}. Move it aside and retry.")
    if not shutil.which("msiextract"):
        if not shutil.which("brew"):
            raise ValueError("Install Homebrew msitools, provide VODKA_ARM64EC_SDK or use --no-arm64ec.")
        setup.approve("Install msitools with Homebrew to extract the Microsoft libraries")
        subprocess.run(["brew", "install", "msitools"], check=True)
    print("Microsoft Visual Studio 2022 CRT and Windows 11 SDK import libraries\n"
          "Source: https://download.visualstudio.microsoft.com/\n"
          f"Local installation: {dest}", flush=True)
    setup.approve("Download and verify the Microsoft build packages (289 MB)")
    pins = json.loads(PINS.read_text())
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent, prefix=".sdk-") as tmp:
        work = Path(tmp)
        for name, item in pins.items():
            if Path(name).name != name or not item["url"].startswith("https://download.visualstudio.microsoft.com/"):
                raise ValueError("Unexpected ARM64EC package location")
            print(f"Verifying {name}", flush=True)
            archive = work / name
            subprocess.run(["/usr/bin/curl", "-fsSL", "--proto", "=https", "--proto-redir",
                            "=https", "--retry", "2", "--connect-timeout", "20",
                            "-o", archive, item["url"]], check=True)
            if setup.digest(archive) != item["sha256"]:
                raise ValueError(f"Checksum mismatch for {name}. Nothing was installed.")
        unpack(work, pins, work / "sdk")
        (work / "sdk").rename(dest)
    return dest
