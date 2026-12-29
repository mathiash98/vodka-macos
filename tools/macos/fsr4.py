#!/usr/bin/env python3
"""Build and stage an opt-in native macOS FSR 4 MetalFX hook without editing CrossOver."""
from __future__ import annotations

import argparse
from datetime import datetime
import hashlib
import os
import re
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile

import redstone_setup

MH_MAGIC_64 = 0xFEEDFACF
FAT_MAGICS = (0xCAFEBABE, 0xBEBAFECA, 0xCAFEBABF, 0xBFBAFECA)
LC_LOAD_DYLIB = 0x0C
LC_SEGMENT_64 = 0x19
HOOK_INSTALL_NAME = "@loader_path/libfsr4hook.dylib"
# Cover linear/nonlinear HDR and auto-exposure on/off for inverted-depth low-res MV titles.
DEFAULT_VARIANTS = ("1,1,0,0,0", "1,1,0,0,1", "1,1,0,1,0", "1,1,0,1,1")

MODES = {
    "full": {
        "version": "4.1.1",
        "profile": "exact-fast",
        "lossy_grid": "0",
        "needs_lite": False,
        "label": "FSR 4.1.1 Full (exact-fast)",
    },
    "lossy": {
        "version": "4.1.1",
        "profile": "lossy",
        "lossy_grid": "0",
        "needs_lite": False,
        "label": "FSR 4.1.1 Lossy",
    },
    "full-rg": {
        "version": "4.1.1",
        "profile": "lossy2",
        "lossy_grid": "1",
        "needs_lite": False,
        "label": "FSR 4.1.1 Full Reduced Grid",
    },
    "lite": {
        "version": "4.1.2",
        "profile": "int8-lite",
        "lossy_grid": "0",
        "needs_lite": True,
        "label": "FSR 4.1.2 INT8 Lite",
    },
    "lite-rg": {
        "version": "4.1.2",
        "profile": "int8-lite-lossy",
        "lossy_grid": "1",
        "needs_lite": True,
        "label": "FSR 4.1.2 INT8 Lite Reduced Grid",
    },
}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_resolution_tiers(resolution: str) -> tuple[int, ...]:
    try:
        w_str, h_str = resolution.lower().split("x", 1)
        w, h = int(w_str), int(h_str)
    except (ValueError, AttributeError):
        return (1080,)
    if w > 1920 or h > 1080:
        return (1080, 2160)
    return (1080,)


def find_source_dir(explicit: str | None) -> Path:
    # This directory supplies executable build code. Never guess a different
    # checkout when an explicit path is missing or invalid.
    if not explicit:
        raise ValueError("Set up FSR 4 with ./start-macos.sh --setup-redstone, or give --fsr4-src PATH to a trusted source checkout")
    src = Path(explicit).expanduser().resolve()
    builder = src / "tools/native/build_runtime.py"
    if not builder.is_file() or src not in builder.resolve().parents:
        raise ValueError(f"Missing local FSR 4 builder inside {src}")
    return src


def has_lite_weights(src: Path) -> bool:
    return (src / "build/fsr412_model/initializers-lite.bin").is_file()


def source_fingerprint(src: Path, *, inline_build: bool = False) -> str:
    # Include uncommitted input bytes and locally imported model weights.
    # A Git revision or a list of dirty filenames alone can reuse stale code.
    h = hashlib.sha256()
    folders = ("tools", "src", "hook", "third_party") if inline_build else (
        "tools", "src", "hook", "third_party/fsr411", "build/fsr412_model", "build/fsr412_lossy", "build/fsr411_lossy2")
    for subdir in folders:
        for path in sorted((src / subdir).rglob("*")):
            if "__pycache__" in path.parts or not path.is_file():
                continue
            h.update(os.fsencode(path.relative_to(src)) + b"\0")
            h.update(bytes.fromhex(sha256_file(path)))
    return h.hexdigest() if inline_build else h.hexdigest()[:16]


def ensure_runtime(src: Path, home: Path, tiers: tuple[int, ...], mode: str, *, inline: bool = False,
                   rebuild: bool = False) -> Path:
    spec = MODES[mode]
    lite_ready = has_lite_weights(src)
    if spec["needs_lite"] and not lite_ready:
        raise ValueError(
            f"--fsr4 {mode} requires FSR 4.1.2 INT8 Lite weights (build/fsr412_model/initializers-lite.bin) "
            f"in {src}. Import amdvkffx64.dll via:\n"
            f"  python3 {src}/tools/fsr412/import_model.py --dll /path/to/amdvkffx64.dll --with-shaders\n"
            "Or benchmark immediately with --fsr4 full-rg, --fsr4 lossy, or --fsr4 full."
        )
    profiles = ["exact-fast", "lossy"]
    if spec["needs_lite"]:
        profiles.append("int8-lite")

    key_data = "|".join([
        "v1",
        source_fingerprint(src),
        ",".join(map(str, tiers)),
        ",".join(profiles),
        ";".join(DEFAULT_VARIANTS),
        "lite1" if lite_ready else "lite0",
    ])
    key = hashlib.sha256(key_data.encode()).hexdigest()[:16]
    runtime_dir = home / f"fsr4-runtime-{key}"
    if rebuild and runtime_dir.exists():
        shutil.rmtree(runtime_dir)
    if (runtime_dir / "libfsr4hook.dylib").is_file() and (runtime_dir / "build/runtime-msl-v1").is_file():
        # Never re-pin an altered hook simply because its cache key exists.
        if inline and installed_runtime(home, inline=True) != runtime_dir:
            raise ValueError(f"Unverified inline hook. Move {runtime_dir} aside and reinstall from trusted source.")
        return runtime_dir

    home.mkdir(parents=True, exist_ok=True)
    print(
        f"VODKA building universal FSR 4 runtime ({', '.join(profiles)}; tiers {','.join(map(str, tiers))}) "
        f"into {runtime_dir}...",
        file=sys.stderr, flush=True,
    )
    cmd = [
        sys.executable,
        str(src / "tools/native/build_runtime.py"),
        str(runtime_dir),
        "--tiers", *map(str, tiers),
        "--profiles", *profiles,
        "--variants", *DEFAULT_VARIANTS,
    ]
    result = subprocess.run(cmd, cwd=src, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if result.returncode != 0:
        if result.stdout:
            print(result.stdout, file=sys.stderr, end="")
        raise ValueError(f"build_runtime.py failed with exit code {result.returncode}")
    if result.stdout.strip():
        print(f"VODKA FSR 4 runtime ready: {result.stdout.strip().splitlines()[-1]}", file=sys.stderr, flush=True)
    return runtime_dir


def inline_runtime(home: Path, src: Path) -> Path:
    # Version 2f65640 already passes D3DMetal's buffer through to FSR. Keep
    # strict Metal 4 admission and diagnostics isolated from normal installs.
    home.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=home) as tmp:
        private = Path(tmp)
        for folder in ("tools", "src", "hook", "third_party"):
            shutil.copytree(src / folder, private / folder, ignore=shutil.ignore_patterns("__pycache__"))
        if source_fingerprint(private, inline_build=True) != "378b6ae0a55d965eb952f6729e259271fe425c3b7a0e033d31036d18ac46f120":
            raise ValueError("Inline Metal 4 requires a trusted clean fsr4-native-macos checkout at 2f65640")
        patch = Path(__file__).resolve().parent / "patches/fsr4-inline-metal4.patch"
        subprocess.run(["/usr/bin/patch", "-s", "-f", "-F", "0", "-p1", "-i", str(patch)],
                       cwd=private, check=True)
        return ensure_runtime(private, home, (1080, 2160), "full-rg", inline=True)


def receipt_name(inline: bool) -> str:
    return "fsr4-installed-inline" if inline else "fsr4-installed"


def install(home: Path, src: Path, inline: bool = False) -> None:
    """Pin a prebuilt hook. The in-game preference must never authorize a build."""
    # Build again what does not match its receipt. Never approve a changed hook.
    runtime = inline_runtime(home, src) if inline else ensure_runtime(
        src, home, (1080, 2160), "full-rg", rebuild=installed_runtime(home) is None)
    digest = sha256_file(runtime / "libfsr4hook.dylib")
    with tempfile.TemporaryDirectory(dir=home) as tmp:
        receipt = Path(tmp) / receipt_name(inline)
        receipt.write_text(f"{runtime.name} {digest}\n", encoding="ascii")
        receipt.replace(home / receipt.name)
    if inline:
        print("Inline Metal 4 hook installed. Launch with LARP_MACOS_FSR4_INLINE=1 and --fsr4 full-rg.")
    else:
        print("FSR 4 installed. It is the default upscaler. F10 > Graphics > Upscaler goes back to MetalFX.", flush=True)


def installed_runtime(home: Path, inline: bool = False) -> Path | None:
    try:
        name, digest = (home / receipt_name(inline)).read_text(encoding="ascii").split()
        if not re.fullmatch(r"fsr4-runtime-[0-9a-f]{16}", name):
            return None
        runtime = home / name
        hook = runtime / "libfsr4hook.dylib"
        if runtime.is_symlink() or hook.is_symlink() or not (runtime / "build/runtime-msl-v1").is_file():
            return None
        if sha256_file(hook) == digest:
            return runtime
    except (OSError, ValueError):
        pass
    return None


def menu_settings(home: Path) -> dict[str, str]:
    # Match settings/file.rs. Last valid entry wins, including a reset to default.
    path = home / "data/7952987A/settings.ini"
    try:
        lines = path.read_text(encoding="utf-8-sig").splitlines()
    except (OSError, UnicodeError):
        lines = []
    # default is FSR 4. Older builds wrote fsr4 for it, and default for MetalFX.
    choice = "default"
    for line in lines:
        key, _, value = line.partition("=")
        value = re.split("[;#]", value, 1)[0].strip().lower()
        if key.strip() == "macos_upscaler" and value in ("default", "fsr4", "metalfx"):
            choice = value
    if installed_runtime(home, os.getenv("LARP_MACOS_FSR4_INLINE") == "1") is None:
        if choice == "fsr4":
            print("FSR 4 installation missing or changed. Using MetalFX.", file=sys.stderr)
        return {}
    env = {"VODKA_FSR4_MENU": "1"}
    if choice != "metalfx":
        env.update(VODKA_FSR4="full-rg", VODKA_FSR4_INSTALLED_HOME=str(home))
    return env


def patch_thin_macho_bytes(data: bytearray, dylib_path: str) -> bool:
    """Append an LC_LOAD_DYLIB command into header padding of a 64-bit thin Mach-O binary."""
    if len(data) < 32:
        raise ValueError("Mach-O binary is truncated")
    magic = struct.unpack_from("<I", data, 0)[0]
    if magic != MH_MAGIC_64:
        raise ValueError(f"Expected 64-bit little-endian Mach-O (0xFEEDFACF), got {magic:#x}")
    ncmds, sizeofcmds = struct.unpack_from("<II", data, 16)
    pos = 32
    end = pos + sizeofcmds
    if end > len(data):
        raise ValueError("Mach-O load commands extend past end of file")

    first_sect_off = len(data)
    for _ in range(ncmds):
        if pos + 8 > end:
            raise ValueError("Mach-O load command header exceeds the command region")
        cmd, cmdsize = struct.unpack_from("<II", data, pos)
        if cmdsize < 8 or pos + cmdsize > end:
            raise ValueError(f"Invalid Mach-O load command size {cmdsize} at {pos}")
        if cmd == LC_LOAD_DYLIB:
            if cmdsize < 24:
                raise ValueError("Invalid Mach-O dylib command")
            name_off = struct.unpack_from("<I", data, pos + 8)[0]
            raw = bytes(data[pos + name_off : pos + cmdsize]).split(b"\x00", 1)[0]
            if raw.decode("utf-8", errors="ignore") == dylib_path:
                return False
        elif cmd == LC_SEGMENT_64:
            if cmdsize < 72:
                raise ValueError("Invalid Mach-O segment command")
            segname = bytes(data[pos + 8 : pos + 24]).split(b"\x00", 1)[0]
            nsects = struct.unpack_from("<I", data, pos + 64)[0]
            if 72 + nsects * 80 > cmdsize:
                raise ValueError("Mach-O sections exceed the segment command")
            if segname == b"__TEXT":
                sect_pos = pos + 72
                for _ in range(nsects):
                    sect_size, sect_off = struct.unpack_from("<QI", data, sect_pos + 40)
                    if sect_size > 0 and sect_off > 0:
                        first_sect_off = min(first_sect_off, sect_off)
                    sect_pos += 80
        pos += cmdsize

    if pos != end or first_sect_off >= len(data):
        raise ValueError("Missing or inconsistent Mach-O text layout")
    path_bytes = dylib_path.encode("utf-8") + b"\x00"
    new_cmdsize = (24 + len(path_bytes) + 7) & ~7
    if end + new_cmdsize > first_sect_off:
        raise ValueError(
            f"Not enough Mach-O header padding ({first_sect_off - end} B free, need {new_cmdsize} B) "
            f"to inject {dylib_path}"
        )
    if any(b != 0 for b in data[end : end + new_cmdsize]):
        raise ValueError("Mach-O header padding is non-zero; refusing to overwrite")

    load_cmd = struct.pack("<IIIIII", LC_LOAD_DYLIB, new_cmdsize, 24, 2, 0x00010000, 0x00010000)
    load_cmd += path_bytes.ljust(new_cmdsize - 24, b"\x00")
    data[end : end + new_cmdsize] = load_cmd
    struct.pack_into("<II", data, 16, ncmds + 1, sizeofcmds + new_cmdsize)
    return True


def patch_macho_file(binary: Path, dylib_path: str) -> None:
    """Inject LC_LOAD_DYLIB into every slice of a thin or universal Mach-O binary and re-sign."""
    binary.chmod(binary.stat().st_mode | 0o200)
    magic_be = struct.unpack(">I", binary.read_bytes()[:4])[0]
    magic_le = struct.unpack("<I", binary.read_bytes()[:4])[0]
    if magic_le == MH_MAGIC_64:
        buf = bytearray(binary.read_bytes())
        if patch_thin_macho_bytes(buf, dylib_path):
            binary.write_bytes(buf)
    elif magic_be in FAT_MAGICS or magic_le in FAT_MAGICS:
        archs_out = subprocess.run(
            ["lipo", "-archs", str(binary)],
            capture_output=True, text=True, check=True,
        ).stdout.split()
        if not archs_out:
            raise ValueError(f"No architectures reported by lipo for {binary}")
        with tempfile.TemporaryDirectory(dir=binary.parent) as tmp:
            tmp_dir = Path(tmp)
            patched_slices = []
            for arch in archs_out:
                slice_path = tmp_dir / f"slice.{arch}"
                subprocess.run(
                    ["lipo", str(binary), "-thin", arch, "-output", str(slice_path)],
                    check=True,
                )
                buf = bytearray(slice_path.read_bytes())
                patch_thin_macho_bytes(buf, dylib_path)
                slice_path.write_bytes(buf)
                patched_slices.append(str(slice_path))
            combined = tmp_dir / "combined"
            subprocess.run(["lipo", "-create", *patched_slices, "-output", str(combined)], check=True)
            combined.chmod(0o755)
            os.replace(combined, binary)
    else:
        raise ValueError(f"Unsupported Mach-O magic in {binary}")

    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(binary)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["codesign", "--verify", "--all-architectures", "--strict", str(binary)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def stage_patched_gptk(gptk_lib: Path, hook_dylib: Path, home: Path) -> Path:
    """Stage a private GPTK tree (external/ + wine/) with patched D3DMetal.framework in home."""
    external = gptk_lib / "external"
    orig_shared = external / "libd3dshared.dylib"
    orig_fw = external / "D3DMetal.framework"
    orig_bin = orig_fw / "Versions/A/D3DMetal"
    orig_res = (orig_fw / "Versions/A/Resources").resolve()
    orig_wine = (gptk_lib / "wine").resolve()
    for needed in (orig_shared, orig_bin, orig_res, orig_wine):
        if not needed.exists():
            raise ValueError(f"Missing GPTK component: {needed}")

    key_data = "|".join([
        "v3",
        sha256_file(orig_shared),
        sha256_file(orig_bin),
        sha256_file(hook_dylib),
        str(orig_res),
        str(orig_wine),
    ])
    key = hashlib.sha256(key_data.encode()).hexdigest()[:16]
    dest = home / f"fsr4-gptk-{key}"
    staged_shared = dest / "external/libd3dshared.dylib"
    staged_hook = dest / "external/D3DMetal.framework/Versions/A/libfsr4hook.dylib"
    if staged_shared.is_file() and staged_hook.is_file():
        if staged_hook.is_symlink() or sha256_file(staged_hook) != sha256_file(hook_dylib):
            raise ValueError(f"Staged FSR 4 hook changed in {dest}")
        return dest

    home.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(prefix=".fsr4-gptk-", dir=home))
    try:
        ext_dir = stage / "external"
        ext_dir.mkdir()
        # Copy libd3dshared.dylib as a real file (not a symlink) so @loader_path resolves here.
        shutil.copy2(orig_shared, ext_dir / "libd3dshared.dylib")
        # Patch and ad-hoc sign D3DMetal outside the .framework directory so codesign
        # signs the standalone universal Mach-O rather than attempting bundle sealing
        # over the symlinked Resources directory.
        tmp_bin = stage / "D3DMetal.patched"
        shutil.copy2(orig_bin, tmp_bin)
        patch_macho_file(tmp_bin, HOOK_INSTALL_NAME)

        fw_a = ext_dir / "D3DMetal.framework/Versions/A"
        fw_a.mkdir(parents=True)
        os.replace(tmp_bin, fw_a / "D3DMetal")
        shutil.copy2(hook_dylib, fw_a / "libfsr4hook.dylib")
        (fw_a / "Resources").symlink_to(orig_res)
        (ext_dir / "D3DMetal.framework/Versions/Current").symlink_to("A")
        (ext_dir / "D3DMetal.framework/D3DMetal").symlink_to("Versions/Current/D3DMetal")
        (ext_dir / "D3DMetal.framework/Resources").symlink_to("Versions/Current/Resources")

        # Preserve CrossArchitecture.framework and unrelated runtime libraries.
        for sibling in external.iterdir():
            if sibling.name not in ("libd3dshared.dylib", "D3DMetal.framework"):
                (ext_dir / sibling.name).symlink_to(sibling)
        # Only rewire aliases that actually target the original D3DMetal bridge.
        wine_dst = stage / "wine"
        wine_dst.mkdir()
        for arch_dir in orig_wine.iterdir():
            if not arch_dir.is_dir():
                (wine_dst / arch_dir.name).symlink_to(arch_dir)
                continue
            dst_arch = wine_dst / arch_dir.name
            dst_arch.mkdir()
            if arch_dir.name.endswith("-unix"):
                for entry in arch_dir.iterdir():
                    if entry.suffix == ".so" and entry.is_symlink() and entry.resolve() == orig_shared.resolve():
                        (dst_arch / entry.name).symlink_to("../../external/libd3dshared.dylib")
                    else:
                        (dst_arch / entry.name).symlink_to(entry)
                if not (dst_arch / "nvngx.so").exists():
                    (dst_arch / "nvngx.so").symlink_to("../../external/libd3dshared.dylib")
            else:
                for entry in arch_dir.iterdir():
                    (dst_arch / entry.name).symlink_to(entry)
                if arch_dir.name.endswith("-windows"):
                    meta = arch_dir / "nvngx-on-metalfx.dll"
                    if meta.is_file() and not (dst_arch / "nvngx.dll").exists():
                        (dst_arch / "nvngx.dll").symlink_to(meta)

        os.replace(stage, dest)
    except BaseException:
        shutil.rmtree(stage, ignore_errors=True)
        raise
    print(f"VODKA staged private FSR 4 D3DMetal hook in {dest}", file=sys.stderr, flush=True)
    return dest


def stage_private_cx_root(cx_root: Path, staged_gptk: Path, home: Path) -> Path:
    """Create a symlink-only private CX_ROOT pointing apple_gptk to staged_gptk."""
    cx = cx_root.resolve()
    key = hashlib.sha256(f"v1|{cx}|{staged_gptk}".encode()).hexdigest()[:16]
    dest = home / f"fsr4-cx-{key}"
    if dest.is_dir():
        return dest
    home.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(prefix=".fsr4-cx-", dir=home))
    try:
        for item in cx.iterdir():
            if item.name not in ("lib", "lib64"):
                (stage / item.name).symlink_to(item)
        for folder in ("lib", "lib64"):
            src_dir = cx / folder
            if not src_dir.is_dir():
                continue
            dst_dir = stage / folder
            dst_dir.mkdir()
            for item in src_dir.iterdir():
                if item.name not in ("apple_gptk", "external"):
                    (dst_dir / item.name).symlink_to(item)
            if (src_dir / "apple_gptk").exists() or folder == "lib":
                (dst_dir / "apple_gptk").symlink_to(staged_gptk)
            if folder == "lib":
                (dst_dir / "external").symlink_to(staged_gptk / "external")
        os.replace(stage, dest)
    except BaseException:
        shutil.rmtree(stage, ignore_errors=True)
        raise
    return dest


def env_for_mode(mode: str, runtime_dir: Path | None, staged_gptk: Path, home: Path,
                 cx_root: Path | None = None,
                 current_env: dict[str, str] | None = None) -> dict[str, str]:
    env = current_env if current_env is not None else os.environ
    log_path = env.get("FSR4_HOOK_LOG") or str(home / "fsr4-hook.log")
    exports = {
        "CX_APPLEGPTK_LIBD3DSHARED_PATH": str(staged_gptk / "external/libd3dshared.dylib"),
        "D3DMETAL_RUNTIME_DIR": str(staged_gptk),
        "WINEDLLPATH": os.pathsep.join(filter(None, [str(staged_gptk / "wine"), env.get("WINEDLLPATH")])),
        "FSR4_HOOK_LOG": log_path,
        "VODKA_HOOK_STATUS": str(home / "hook-status"),
    }
    if cx_root is not None:
        exports["CX_ROOT"] = str(cx_root)
    if mode == "off":  # Redstone alone. MetalFX keeps the upscaling.
        return exports
    spec = MODES[mode]
    exports.update({
        "VODKA_FSR4_ACTIVE": "1",
        "FSR4_ROOT": str(runtime_dir),
        "FSR4_VERSION": spec["version"],
        "FSR4_PROFILE": spec["profile"],
        "FSR4_LOSSY_GRID": spec["lossy_grid"],
        "FSR4_MODEL": env.get("FSR4_MODEL") or "auto",
        "FSR4_SETTINGS": "none",
        "FSR4_PANEL": "0",
        "FSR4_RCAS": env.get("FSR4_RCAS") or "0",
    })
    return exports


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    if sys.argv[1:2] == ["--install"]:
        parser.add_argument("--install", action="store_true")
        parser.add_argument("--source", required=True, help="trusted checkout whose build code will run")
        home = Path(os.getenv("LARP_MACOS_HOME", "~/.cache/vodka-macos")).expanduser().resolve()
        parser.add_argument("--inline-metal4", action="store_true", help="require direct Metal 4 encoding (2f65640)")
        args = parser.parse_args()
        install(home, find_source_dir(args.source), args.inline_metal4)
        return
    parser.add_argument("--installed-home", default="")
    parser.add_argument("--mode", required=True, choices=("off", *MODES))
    parser.add_argument("--redstone-home", default="", help="where redstone_setup.py installed AMD Redstone")
    parser.add_argument("--gptk", required=True, type=Path)
    parser.add_argument("--home", required=True, type=Path)
    parser.add_argument("--cx-root", default="", help="optional CrossOver CX_ROOT to mirror privately")
    parser.add_argument("--resolution", default="1920x1080")
    parser.add_argument("--source", default="")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if len(args.command) < 2 or args.command[0] != "--":
        parser.error("expected -- WINE EXE ...")

    home = args.home.expanduser().resolve()
    gptk = args.gptk.expanduser().resolve()
    tiers = parse_resolution_tiers(args.resolution)
    inline = os.getenv("LARP_MACOS_FSR4_INLINE") == "1"
    if inline and (not args.installed_home or os.getenv("D3DM_MTL4") != "1"):
        raise ValueError("Inline FSR 4 needs Metal 4 and a preinstalled --inline-metal4 runtime")
    redstone = redstone_setup.installed(Path(args.redstone_home)) if args.redstone_home else None
    if args.redstone_home and redstone is None:
        raise ValueError("Redstone installation is invalid or changed since launch")
    runtime_dir = None
    if args.mode == "off":
        if redstone is None:
            raise ValueError("Nothing to add to D3DMetal")
    elif args.installed_home:
        runtime_dir = installed_runtime(Path(args.installed_home), inline)
        if runtime_dir is None or args.mode != "full-rg":
            raise ValueError("FSR 4 installation is invalid or changed since launch")
    else:
        runtime_dir = ensure_runtime(find_source_dir(args.source), home, tiers, args.mode)
    # Redstone's hook is the same FSR 4 hook with Redstone added, so it can serve both.
    staged_gptk = stage_patched_gptk(gptk, (redstone or runtime_dir) / "libfsr4hook.dylib", home)
    private_cx = stage_private_cx_root(Path(args.cx_root), staged_gptk, home) if args.cx_root else None
    exports = env_for_mode(args.mode, runtime_dir, staged_gptk, home, cx_root=private_cx)

    if redstone is not None:
        exports.update(redstone_setup.launch_env(redstone, os.environ, upscaler=args.mode != "off"))
    label = MODES[args.mode]["label"] if args.mode != "off" else "MetalFX upscaling"
    if redstone is not None:
        label += f" + AMD Redstone ({exports['FSR4_FG']})"
    # The hook puts what really made each frame here, for the performance overlay.
    Path(exports["VODKA_HOOK_STATUS"]).write_text("--", encoding="ascii")
    log_file = Path(exports["FSR4_HOOK_LOG"])
    log_file.parent.mkdir(parents=True, exist_ok=True)
    with log_file.open("a", encoding="utf-8") as f:
        stamp = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        f.write(f"\n=== VODKA FSR4 launch {stamp} mode={args.mode} ({label}) ===\n")
    print(
        f"VODKA {label} staged (model={exports.get('FSR4_MODEL', 'none')}, "
        f"rcas={exports.get('FSR4_RCAS', '0')}, log={exports['FSR4_HOOK_LOG']})",
        file=sys.stderr, flush=True,
    )
    # Never evaluate build output as shell input.
    os.execvpe(args.command[1], args.command[1:], {**os.environ, **exports})


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        print(f"VODKA FSR 4 setup failed: {exc}", file=sys.stderr)
        sys.exit(1)
