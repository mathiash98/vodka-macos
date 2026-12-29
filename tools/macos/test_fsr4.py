"""Unit tests for opt-in native FSR 4 staging and launcher wiring."""
import hashlib
import os
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import fsr4
import setup


def make_synthetic_macho64(text_offset=256):
    """Build a minimal 64-bit Mach-O header with a single __TEXT/__text segment and zero padding."""
    seg_cmdsize = 72 + 80
    hdr = struct.pack("<IIIIIIII", fsr4.MH_MAGIC_64, 0x0100000C, 0, 6, 1, seg_cmdsize, 0, 0)
    seg = struct.pack(
        "<II16sQQQQIIII",
        fsr4.LC_SEGMENT_64, seg_cmdsize, b"__TEXT".ljust(16, b"\x00"),
        0, 0x1000, 0, 0x1000, 5, 5, 1, 0,
    )
    sect = struct.pack(
        "<16s16sQQIIIIIIII",
        b"__text".ljust(16, b"\x00"), b"__TEXT".ljust(16, b"\x00"),
        text_offset, 16, text_offset, 2, 0, 0, 0, 0, 0, 0,
    )
    buf = bytearray(hdr + seg + sect)
    if len(buf) < text_offset + 16:
        buf.extend(b"\x00" * (text_offset + 16 - len(buf)))
    return buf


class Fsr4Tests(unittest.TestCase):
    def test_installed_menu_uses_only_the_pinned_hook(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, clear=True):
            home = Path(tmp)
            runtime = home / "fsr4-runtime-0123456789abcdef"
            (runtime / "build").mkdir(parents=True)
            hook = runtime / "libfsr4hook.dylib"
            hook.write_bytes(b"reviewed")
            (runtime / "build/runtime-msl-v1").touch()
            with patch.object(fsr4, "ensure_runtime", return_value=runtime) as build:
                fsr4.install(home, home / "trusted")
                self.assertEqual(fsr4.menu_settings(home)["VODKA_FSR4"], "full-rg")
                path = home / "data/7952987A/settings.ini"
                path.parent.mkdir(parents=True)
                path.write_text("\ufeffmacos_upscaler = default\r\nmacos_upscaler = FSR4 ; saved\r\n"
                                "macos_upscaler = /untrusted\n# macos_upscaler = default\n")
                with patch.object(setup, "HOME", home):
                    env = setup.fsr4_settings(None, None)
                    self.assertEqual(env["VODKA_FSR4"], "full-rg")
                    self.assertEqual(env["VODKA_FSR4_INSTALLED_HOME"], str(home))
                    self.assertNotIn("VODKA_FSR4_SRC", env)
                    self.assertEqual(setup.fsr4_settings("off", None), {})
                path.write_text("macos_upscaler=default\nmacos_upscaler=metalfx # chosen\n")
                self.assertEqual(fsr4.menu_settings(home), {"VODKA_FSR4_MENU": "1"})
                path.write_text("macos_upscaler=metalfx\nmacos_upscaler=default # reset\n")
                self.assertEqual(fsr4.menu_settings(home)["VODKA_FSR4"], "full-rg")
                hook.write_bytes(b"changed")
                self.assertEqual(fsr4.menu_settings(home), {})
                (home / "fsr4-installed").write_text("../outside " + fsr4.sha256_file(hook))
                self.assertIsNone(fsr4.installed_runtime(home))
                build.assert_called_once()

    def test_install_rebuilds_a_changed_hook_instead_of_approving_it(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(fsr4.subprocess, "run") as build:
            home = Path(tmp)
            def make(args, **_):
                runtime = Path(args[2])
                (runtime / "build").mkdir(parents=True)
                (runtime / "build/runtime-msl-v1").touch()
                (runtime / "libfsr4hook.dylib").write_bytes(b"built")
                return fsr4.subprocess.CompletedProcess(args, 0, stdout="ready")
            build.side_effect = make
            fsr4.install(home, home / "source")
            fsr4.install(home, home / "source")
            self.assertEqual(build.call_count, 1)
            hook = fsr4.installed_runtime(home) / "libfsr4hook.dylib"
            hook.write_bytes(b"changed")
            self.assertIsNone(fsr4.installed_runtime(home))
            fsr4.install(home, home / "source")
            self.assertEqual((build.call_count, hook.read_bytes()), (2, b"built"))

    def test_inline_requires_its_own_reviewed_receipt(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {"LARP_MACOS_FSR4_INLINE":"1"}, clear=True):
            home = Path(tmp)
            runtime = home / "fsr4-runtime-0123456789abcdef"
            (runtime / "build").mkdir(parents=True)
            (runtime / "build/runtime-msl-v1").touch()
            hook = runtime / "libfsr4hook.dylib"
            hook.write_bytes(b"reviewed")
            with patch.object(setup, "HOME", home), patch.object(fsr4, "inline_runtime", return_value=runtime) as build:
                with self.assertRaisesRegex(ValueError, "inline-metal4"):
                    setup.fsr4_settings("full-rg", None)
                fsr4.install(home, home / "trusted", inline=True)
                self.assertIsNone(fsr4.installed_runtime(home))
                self.assertEqual(setup.fsr4_settings("full-rg", None)["VODKA_FSR4_INSTALLED_HOME"], str(home))
                for mode, source in (("full-rg", "/unchecked"), ("lossy", None)):
                    with self.assertRaisesRegex(ValueError, "inline-metal4"):
                        setup.fsr4_settings(mode, source)
                path = home / "data/7952987A/settings.ini"
                path.parent.mkdir(parents=True)
                path.write_text("macos_upscaler=fsr4")
                self.assertEqual(fsr4.menu_settings(home)["VODKA_FSR4"], "full-rg")
                hook.write_bytes(b"changed")
                self.assertEqual(fsr4.menu_settings(home), {})
                build.assert_called_once()

    def test_inline_reinstall_never_repins_a_modified_hook(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(fsr4.subprocess, "run") as build:
            root = Path(tmp)
            def create(args, **kwargs):
                runtime = Path(args[2])
                (runtime / "build").mkdir(parents=True)
                (runtime / "libfsr4hook.dylib").write_bytes(b"trusted")
                (runtime / "build/runtime-msl-v1").touch()
                return fsr4.subprocess.CompletedProcess(args, 0, stdout="")
            build.side_effect = create
            def install():
                return fsr4.ensure_runtime(root / "source", root, (1080, 2160), "full-rg", inline=True)
            runtime = install()
            with self.assertRaisesRegex(ValueError, "Unverified"):
                install()
            with patch.object(fsr4, "inline_runtime", return_value=runtime):
                fsr4.install(root, root / "source", inline=True)
            self.assertEqual(install(), runtime)
            (runtime / "libfsr4hook.dylib").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "Unverified"):
                install()
            build.assert_called_once()

    def test_inline_rejects_source_drift_before_build(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(fsr4, "ensure_runtime") as build:
            home = Path(tmp)
            src = home / "trusted"
            for folder in ("src", "hook", "third_party", "tools"):
                (src / folder).mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, "2f65640"):
                fsr4.inline_runtime(home, src)
            build.assert_not_called()

    def test_resolution_tiers(self):
        self.assertEqual(fsr4.parse_resolution_tiers("1920x1080"), (1080,))
        self.assertEqual(fsr4.parse_resolution_tiers("1280x720"), (1080,))
        self.assertEqual(fsr4.parse_resolution_tiers("3840x2160"), (1080, 2160))
        self.assertEqual(fsr4.parse_resolution_tiers("3024x1964"), (1080, 2160))
        self.assertEqual(fsr4.parse_resolution_tiers("invalid"), (1080,))

    def test_env_for_modes_and_overrides(self):
        runtime = Path("/tmp/rt")
        staged_gptk = Path("/tmp/gptk")
        cx_root = Path("/tmp/cx")
        home = Path("/tmp/home")
        expected = {
            "full": ("4.1.1", "exact-fast", "0"),
            "lossy": ("4.1.1", "lossy", "0"),
            "full-rg": ("4.1.1", "lossy2", "1"),
            "lite": ("4.1.2", "int8-lite", "0"),
            "lite-rg": ("4.1.2", "int8-lite-lossy", "1"),
        }
        for mode, (ver, prof, grid) in expected.items():
            env = fsr4.env_for_mode(mode, runtime, staged_gptk, home, cx_root=cx_root, current_env={})
            self.assertEqual(env["FSR4_VERSION"], ver)
            self.assertEqual(env["FSR4_PROFILE"], prof)
            self.assertEqual(env["FSR4_LOSSY_GRID"], grid)
            self.assertEqual(env["FSR4_MODEL"], "auto")
            self.assertEqual(env["FSR4_RCAS"], "0")
            self.assertEqual(env["FSR4_SETTINGS"], "none")
            self.assertEqual(env["FSR4_PANEL"], "0")
            self.assertEqual(env["CX_ROOT"], str(cx_root))
            self.assertEqual(env["CX_APPLEGPTK_LIBD3DSHARED_PATH"], str(staged_gptk / "external/libd3dshared.dylib"))
            self.assertEqual(env["FSR4_HOOK_LOG"], str(home / "fsr4-hook.log"))

        override = fsr4.env_for_mode(
            "full-rg", runtime, staged_gptk, home,
            current_env={"FSR4_MODEL": "i8mpp", "FSR4_RCAS": "1", "FSR4_HOOK_LOG": "/tmp/custom.log"},
        )
        self.assertEqual(override["FSR4_MODEL"], "i8mpp")
        self.assertEqual(override["FSR4_RCAS"], "1")
        self.assertEqual(override["FSR4_HOOK_LOG"], "/tmp/custom.log")
        self.assertNotIn("CX_ROOT", override)

    def test_patch_thin_macho_idempotent_and_safe(self):
        buf = make_synthetic_macho64(text_offset=256)
        self.assertTrue(fsr4.patch_thin_macho_bytes(buf, fsr4.HOOK_INSTALL_NAME))
        ncmds, sizeofcmds = struct.unpack_from("<II", buf, 16)
        self.assertEqual(ncmds, 2)
        self.assertEqual(sizeofcmds, (72 + 80) + 56)
        # Re-patching is a no-op.
        self.assertFalse(fsr4.patch_thin_macho_bytes(buf, fsr4.HOOK_INSTALL_NAME))

        tight = make_synthetic_macho64(text_offset=200)
        with self.assertRaisesRegex(ValueError, "padding"):
            fsr4.patch_thin_macho_bytes(tight, fsr4.HOOK_INSTALL_NAME)

        dirty = make_synthetic_macho64(text_offset=256)
        dirty[32 + 72 + 80] = 0xAA
        with self.assertRaisesRegex(ValueError, "non-zero"):
            fsr4.patch_thin_macho_bytes(dirty, fsr4.HOOK_INSTALL_NAME)

    def test_lite_requires_imported_weights(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaisesRegex(ValueError, "initializers-lite.bin"):
                fsr4.ensure_runtime(root, root / "home", (1080,), "lite")
            with self.assertRaisesRegex(ValueError, "initializers-lite.bin"):
                fsr4.ensure_runtime(root, root / "home", (1080,), "lite-rg")

    def test_explicit_source_and_dirty_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            builder = root / "tools/native/build_runtime.py"
            builder.parent.mkdir(parents=True)
            builder.write_text("first")
            self.assertEqual(fsr4.find_source_dir(str(root)), root)
            with patch.dict(os.environ, VODKA_FSR4_SRC=str(root)):
                with self.assertRaises(ValueError):
                    fsr4.find_source_dir(str(root / "missing"))
            before = fsr4.source_fingerprint(root)
            builder.write_text("second")
            changed = fsr4.source_fingerprint(root)
            self.assertNotEqual(before, changed)
            weights = root / "build/fsr412_model/initializers-lite.bin"
            weights.parent.mkdir(parents=True)
            weights.write_bytes(b"a")
            first = fsr4.source_fingerprint(root)
            weights.write_bytes(b"b")
            self.assertNotEqual(first, fsr4.source_fingerprint(root))

    def test_crossarch_stage_preserves_translator_and_framework(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            lib = root / "runtime with spaces"
            ext = lib / "external"
            fw = ext / "D3DMetal.framework/Versions/A"
            (fw / "Resources").mkdir(parents=True)
            (fw / "D3DMetal").write_bytes(b"original")
            (ext / "libd3dshared.dylib").touch()
            (ext / "CrossArchitecture.framework").mkdir()
            unix = lib / "wine/aarch64-unix"
            unix.mkdir(parents=True)
            (unix / "d3d12.so").symlink_to("../../external/libd3dshared.dylib")
            (unix / "libcrossarchitecture.so").write_bytes(b"translator")
            hook = root / "fixture.dylib"
            hook.touch()
            with patch.object(fsr4, "patch_macho_file") as patcher:
                dest = fsr4.stage_patched_gptk(lib, hook, root / "cache")
                patcher.assert_called_once()
            modules = dest / "wine/aarch64-unix"
            self.assertEqual((modules / "libcrossarchitecture.so").read_bytes(), b"translator")
            self.assertEqual((modules / "d3d12.so").resolve(), dest / "external/libd3dshared.dylib")
            self.assertEqual((dest / "external/CrossArchitecture.framework").resolve(),
                             ext / "CrossArchitecture.framework")
            exports = fsr4.env_for_mode("full-rg", root, dest, root, current_env={"WINEDLLPATH": "stock"})
            self.assertEqual(exports["VODKA_FSR4_ACTIVE"], "1")
            (dest / "external/D3DMetal.framework/Versions/A/libfsr4hook.dylib").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "hook changed"):
                fsr4.stage_patched_gptk(lib, hook, root / "cache")
            self.assertEqual(exports["D3DMETAL_RUNTIME_DIR"], str(dest))
            self.assertEqual(exports["WINEDLLPATH"], str(dest / "wine") + ":stock")

    def test_setup_cli_fsr4_env(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            builder = root / "tools/native/build_runtime.py"
            builder.parent.mkdir(parents=True)
            builder.touch()
            game = root / "game.exe"
            game.write_bytes(b"fixture")
            for name in setup.NEEDED:
                (root / name).touch()
            for argv, pre_env, expected_fsr4 in [
                (["--gptk", str(root), "--fsr4", "full-rg", "--fsr4-src", str(root)], {}, "full-rg"),
                (["--gptk", str(root), "--fsr4", "off"], {"VODKA_FSR4": "lossy"}, None),
            ]:
                with self.subTest(argv=argv), \
                     patch.object(setup, "GAME_BYTES", 7), \
                     patch.object(setup, "GAME_HASH", hashlib.sha256(b"fixture").hexdigest()), \
                     patch.object(setup.sys, "argv", ["start-macos.sh", *argv, str(game)]), \
                     patch.object(setup, "CONFIG", root / "launcher.json"), \
                     patch.object(setup, "HOME", root), \
                     patch.object(setup, "require_tools"), \
                     patch.object(setup, "compiler", return_value=game), \
                     patch.object(setup, "wine_path", return_value=game), \
                     patch.object(setup, "gptk_path", return_value=root), \
                     patch.object(setup, "metal_version", return_value="4.0b4"), \
                     patch.object(setup, "runtime", return_value=game), \
                     patch.object(setup.os, "chdir"), \
                     patch.object(setup.os, "execl"), \
                     patch.dict(os.environ, pre_env, clear=True), \
                     patch.object(setup.sys, "stdout"):
                    setup.main()
                    self.assertEqual(os.environ.get("VODKA_FSR4"), expected_fsr4)


if __name__ == "__main__":
    unittest.main()
