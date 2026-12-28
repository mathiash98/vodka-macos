#!/usr/bin/env python3
"""Install AMD Redstone frame generation for --redstone. AMD's file is read, never run, and nothing of it is part of VODKA."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent / "redstone"
PATCHES = [Path(__file__).resolve().parent / "patches" / name
           for name in ("fsr4-redstone-fg.patch", "fsr4-redstone-vodka.patch")]
HOOK = "libfsr4hook.dylib"
FILES_OF = (HOOK, "build/anr_helpers.metal", "network/redstone.json", "network/plan.json")
RECEIPT = "redstone-installed"
SDK = "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/7539ae8b6568ad29ed78a753404351daf3b5cca7/"
# The hook's own source, and the program that turns AMD's shaders into Metal, at crossover-v4.8.3.
HOOK_REPO, HOOK_TAG = "https://github.com/pikandchute/fsr4-native-macos.git", "crossover-v4.8.3"
HOOK_COMMIT = "2f65640865ff77e2b1267b3d9041097687097439"
HOOK_PATHS = ("hook", "src", "tools/native", "tools/bin/spirv-cross")
# Name: address, bytes, SHA-256. AMD's FidelityFX SDK 2.4.0 publishes both under the MIT licence.
FILES = {
    "dll": (SDK + "Kits/FidelityFX/signedbin/amd_fidelityfx_framegeneration_vk.dll", 36806928,
            "d002dabff8c5e71eaa715fc99438cd4dc81230262a7897b16bc402efec3498b4"),
    "license": (SDK + "docs/license.md", 65681, "410f9c138e766e846acf2dc93db768198def0293a017d7e3296815b451688dbe"),
}
MODES = {"2x": "redstone", "3x": "redstone3x"}
sys.path.insert(0, str(HERE))
import layout  # noqa: E402  (beside its converter)

SIZES = tuple(f"{w}x{h}" for w, h in layout.DISPLAYS)


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def source_key() -> str:
    h = hashlib.sha256()
    h.update(HOOK_COMMIT.encode())
    for path in [*sorted(HERE.iterdir()), *PATCHES]:
        if path.suffix in (".py", ".h", ".sh", ".patch"):
            h.update(path.name.encode() + b"\0" + bytes.fromhex(digest(path)))
    return h.hexdigest()[:16]


def fetch(name: str, folder: Path) -> Path:
    url, size, sha = FILES[name]
    path = folder / name
    print(f"Downloading {url.rsplit('/', 1)[1]} ({size / 1e6:.1f} MB) from AMD's FidelityFX SDK...", flush=True)
    subprocess.run(["/usr/bin/curl", "-fsSL", "--proto", "=https", "-o", str(path), url], check=True)
    if path.stat().st_size != size or digest(path) != sha:
        raise ValueError(f"{url.rsplit('/', 1)[1]} is not the expected file.")
    return path


def hook_source(source: Path | None, folder: Path) -> Path:
    """The hook's source at the pinned commit, with VODKA's patches. git checks its contents."""
    repo = source
    if repo is None:
        repo = folder / "clone"
        print("Downloading the FSR 4 hook's source...", flush=True)
        subprocess.run(["git", "clone", "-q", "--depth", "1", "--filter=blob:none", "--no-checkout", "-c", "advice.detachedHead=false",
                        "--branch", HOOK_TAG, os.getenv("VODKA_REDSTONE_HOOK_REPO") or HOOK_REPO, str(repo)], check=True)
        # One request for these files alone. A checkout of everything is far larger.
        subprocess.run(["git", "-C", str(repo), "checkout", "-q", HOOK_COMMIT, "--", *HOOK_PATHS], check=True)
    tree = folder / "source"
    tree.mkdir()
    packed = subprocess.run(["git", "-C", str(repo), "archive", HOOK_COMMIT, *HOOK_PATHS], capture_output=True)
    if packed.returncode:
        raise ValueError(f"{repo} does not hold fsr4-native-macos {HOOK_TAG} ({HOOK_COMMIT[:8]}).")
    subprocess.run(["/usr/bin/tar", "x", "-C", str(tree)], input=packed.stdout, check=True)
    # A repository of its own, or git apply would skip files it takes for the enclosing one's.
    subprocess.run(["git", "init", "-q", str(tree)], check=True)
    for change in PATCHES:
        subprocess.run(["git", "-C", str(tree), "apply", str(change)], check=True)
    return tree


def build_hook(tree: Path, out: Path) -> None:
    (out / "build").mkdir()
    code = ("import sys, tempfile; from pathlib import Path; sys.path.insert(0, 'tools/native'); import build_runtime\n"
            "with tempfile.TemporaryDirectory() as t: build_runtime.build_hook(Path(sys.argv[1]), Path(t))")
    made = subprocess.run([sys.executable, "-B", "-c", code, str(out)], cwd=tree, capture_output=True, text=True)
    if made.returncode:
        raise ValueError("The hook did not build:\n" + made.stderr[-1500:])


def install(home: Path, dll: Path | None, source: Path | None) -> Path:
    home.mkdir(parents=True, exist_ok=True)
    dest = home / f"redstone-{source_key()}"
    with tempfile.TemporaryDirectory(prefix=".redstone-", dir=home) as tmp:
        private = Path(tmp)
        license_text = None
        if dll is None:
            dll, license_text = fetch("dll", private), fetch("license", private)
        elif digest(dll) != FILES["dll"][2]:
            raise ValueError(f"{dll} is not amd_fidelityfx_framegeneration_vk.dll of FidelityFX SDK 2.4.0.")
        stage = private / "stage"
        stage.mkdir()
        tree = hook_source(source, private)
        print("Building the hook and converting AMD's network...", flush=True)
        build_hook(tree, stage)
        made = subprocess.run([sys.executable, "-E", "-s", "-B", str(HERE / "convert.py"), "--dll", str(dll),
                               "--to", str(stage / "network"), "--spirv-cross", str(tree / "tools/bin/spirv-cross")],
                              capture_output=True, text=True)
        if made.returncode:
            try:
                why = json.loads(made.stdout)["why"]
            except (ValueError, KeyError):
                why = made.stderr.strip()[-300:]
            raise ValueError(f"AMD's file could not be converted: {why}")
        if license_text:
            shutil.copyfile(license_text, stage / "AMD-LICENSE.md")
        print("Checking its pictures on this Mac...", flush=True)
        subprocess.run(["/bin/sh", str(HERE / "smoke.sh"), str(stage / "network")], check=True)
        if dest.exists():
            shutil.rmtree(dest)
        os.replace(stage, dest)
        receipt = private / RECEIPT
        receipt.write_text(" ".join([dest.name, *(digest(dest / name) for name in FILES_OF)]) + "\n", encoding="ascii")
        os.replace(receipt, home / RECEIPT)
    print("AMD Redstone installed. Play with ./start-macos.sh --play --series-x --redstone")
    return dest


def installed(home: Path) -> Path | None:
    """The folder with the hook and the network, if both are as they were installed."""
    try:
        name, *sums = (home / RECEIPT).read_text(encoding="ascii").split()
        folder = home / name
        if not re.fullmatch(r"redstone-[0-9a-f]{16}", name) or folder.is_symlink() or len(sums) != len(FILES_OF):
            return None
        # redstone.json holds the sums of the rest, which the hook checks before it uses them.
        return folder if all(digest(folder / f) == s for f, s in zip(FILES_OF, sums)) else None
    except (OSError, ValueError):
        return None


def launch_env(folder: Path, environ, *, upscaler: bool) -> dict[str, str]:
    env = {
        "FSR4_FG": environ.get("FSR4_FG") or "redstone",
        "FSR4_REDSTONE_ROOT": str(folder / "network"),
        "FSR4_REDSTONE_HELPERS": str(folder),
        "FSR4_REDSTONE3X_HAIR_GUARD": environ.get("FSR4_REDSTONE3X_HAIR_GUARD") or "1",
    }
    if not upscaler:
        # The hook needs a root to load. Tell it to leave MetalFX's upscaler alone.
        env.update(FSR4_ROOT=str(folder), FSR4_REPLACE="0", FSR4_SETTINGS="none", FSR4_PANEL="0")
    return env


def settings(home: Path, environ, output: str, mode: str) -> dict[str, str]:
    if environ.get("LARP_MACOS_FSR4_INLINE") == "1":
        raise ValueError("Redstone cannot be combined with LARP_MACOS_FSR4_INLINE=1. Unset it.")
    if output not in SIZES:
        raise ValueError(f"Redstone cannot make {output}. Choose --output with one of {', '.join(SIZES)}.")
    folder = installed(home)
    if folder is None:
        raise ValueError("Set up AMD Redstone first: ./start-macos.sh --setup-redstone")
    if folder.name != f"redstone-{source_key()}":
        print("This AMD Redstone is from another version of VODKA. ./start-macos.sh --setup-redstone updates it.", file=sys.stderr)
    return {"VODKA_REDSTONE_HOME": str(home), "FSR4_FG": MODES[mode]}


def main() -> None:
    parser = argparse.ArgumentParser(prog="start-macos.sh --setup-redstone", description=__doc__,
                                     epilog="Without options, both are downloaded: AMD's file (37 MB) and the hook's source (about 10 MB).")
    parser.add_argument("--dll", type=Path, help="your copy of amd_fidelityfx_framegeneration_vk.dll 4.0.2")
    parser.add_argument("--source", type=Path, help="your clone of fsr4-native-macos")
    args = parser.parse_args()
    home = Path(os.getenv("LARP_MACOS_HOME", "~/.cache/vodka-macos")).expanduser().resolve()
    install(home, *(path.expanduser().resolve() if path else None for path in (args.dll, args.source)))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        sys.exit(f"AMD Redstone setup failed: {exc}")
