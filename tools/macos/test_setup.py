"""Exercise file selection with temporary fake executables and no game data."""
import hashlib
import plistlib
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

import setup


class Paths(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.game = self.root / "Games & stuff" / "Nested ❄" / "New Name.EXE"
        self.game.parent.mkdir(parents=True)
        self.game.write_bytes(b"fixture")
        for name in setup.NEEDED:
            (self.game.parent / name.upper()).touch()
        fixture = patch.multiple(setup, GAME_BYTES=7, GAME_HASH=hashlib.sha256(b"fixture").hexdigest(),
                                 HOME=self.root)  # Not the FSR 4 installed on this Mac.
        fixture.start()
        self.addCleanup(fixture.stop)

    def test_select_folder_exe_or_manifest(self):
        for path in [self.root, self.game.parent, self.game, self.game.parent / "MICROSOFTGAME.CONFIG"]:
            self.assertEqual(setup.resolve_game(path), self.game)

    def test_arbitrary_executable_name_and_package_files(self):
        renamed = self.game.rename(self.game.with_name("My Game"))
        for path in [self.root, renamed, renamed.parent / "COMMON.RPF", renamed.parent / "XBOXBVHBUILDER.DLL"]:
            self.assertEqual(setup.resolve_game(path), renamed)

    def test_picker_recovers_after_moving_installation(self):
        with patch.object(setup, "pick", side_effect=[self.root / "wrong", self.game]) as choose, \
             patch.object(setup.sys, "stderr"):
            self.assertEqual(setup.select_game(self.root / "gone"), self.game)
            self.assertEqual(choose.call_count, 2)

    def test_picker_falls_back_to_terminal(self):
        for status, error in [(1, "User canceled. (-128)"), (0, ""), (1, "AppleScript error")]:
            result = setup.subprocess.CompletedProcess([], status, "", error)
            with self.subTest(status=status, error=error), \
                 patch.object(setup.sys.stdin, "isatty", return_value=True), \
                 patch.object(setup.sys, "stderr"), patch.object(setup.sys, "stdout"), \
                 patch.object(setup.subprocess, "run", return_value=result), \
                 patch("builtins.input", return_value=str(self.game.parent).replace(" ", r"\ ").replace("&", r"\&")):
                self.assertEqual(setup.select_game(None), self.game)

    def test_manual_paths_and_retry_without_picker(self):
        for value in [str(self.game), shlex.quote(str(self.game.parent))]:
            with patch.object(setup.subprocess, "run") as run, patch.object(setup.sys, "stderr"), \
                 patch("builtins.input", side_effect=["~unknown_user_123/missing", "missing", value]):
                self.assertEqual(setup.select_game(None, manual=True), self.game)
                run.assert_not_called()

    def test_manual_multiple_installations(self):
        (self.game.parent / "Another.exe").write_bytes(self.game.read_bytes())
        with patch.object(setup.sys, "stderr"), patch.object(setup.subprocess, "run") as run, \
             patch("builtins.input", side_effect=["0", "3", "2"]):
            self.assertEqual(setup.select_game(self.root, manual=True), self.game)
            run.assert_not_called()

    def test_missing_picker_without_terminal_does_not_read_input(self):
        with patch.object(setup.sys.stdin, "isatty", return_value=False), \
             patch.object(setup.sys, "stderr"), patch.object(setup.sys, "stdout"), \
             patch.object(setup.subprocess, "run", side_effect=FileNotFoundError), \
             patch("builtins.input") as read, self.assertRaisesRegex(SystemExit, "--manual"):
            setup.pick("Select GPTK")
        read.assert_not_called()

    def test_manual_blank_quits(self):
        with patch.object(setup.sys, "stderr"), patch("builtins.input", return_value=""), \
             self.assertRaisesRegex(SystemExit, "Setup stopped"):
            setup.select_game(None, manual=True)

    def test_check_never_opens_picker(self):
        (self.game.parent / "Another.exe").write_bytes(self.game.read_bytes())
        with patch.object(setup, "pick") as choose:
            with self.assertRaisesRegex(ValueError, "Multiple installations"):
                setup.select_game(self.root, check=True)
            choose.assert_not_called()

    def test_auto_display_handles_retina_and_keeps_explicit_resolutions(self):
        with patch.object(setup, "native_display_size", return_value=(3024, 1964)) as detect:
            self.assertIsNone(setup.launch_output(None, None))
            self.assertEqual(setup.launch_output("auto", "1920x1080"), "1920x1080")
            self.assertEqual(setup.launch_output("1080p", "auto"), "1920x1080")
            detect.assert_not_called()
            self.assertEqual(setup.launch_output("auto", None), "3024x1964")
            self.assertEqual(setup.launch_output(None, "auto"), "3024x1964")

    def test_play_parsers_accept_exact_values_and_reject_mistakes(self):
        for parse, accepted, rejected in (
            (setup.play_output, {"auto": "auto", "qhd": "qhd", "4k": "4k", "3440x1440": "3440x1440",
                                 "1080x1920": "1080x1920", "640x360": "640x360", "7680x1080": "7680x1080"},
             ("", "1080", "0x1080", "1920x", "1920X1080", "1920x1080x2", "7681x1080", "639x720", "1080x359", "1080x4321", "-1x720", "1920x1080\n")),
            (setup.play_scale, {"native": "1.0", "1": "1.0", "1.0": "1.0", "0.33": "0.33", "0.5": "0.5"},
             ("", "0", "0.32", "0.3", "1.1", "nan", "67%", "-0.5", "0.")),
            (setup.play_fps, {"uncapped": "0", "0": "0", "1": "1", "144": "144", "1000": "1000"},
             ("", "-1", "1001", "59.94", "off", "060")),
        ):
            for value, expected in accepted.items():
                with self.subTest(parser=parse.__name__, value=value):
                    self.assertEqual(parse(value), expected)
            for value in rejected:
                with self.subTest(parser=parse.__name__, value=value), \
                     self.assertRaises(setup.argparse.ArgumentTypeError):
                    parse(value)

    def test_auto_preserves_5k_aspect_but_explicit_sizes_never_shrink(self):
        with patch.object(setup, "native_display_size", return_value=(5120, 2880)):
            self.assertEqual(setup.launch_output("auto", None), "5056x2844")
        with self.assertRaisesRegex(ValueError, "pixel budget"):
            setup.launch_output("5120x2880", None)
        self.assertEqual(setup.launch_output("4800x3000", None), "4800x3000")

    def test_native_display_size_prefers_panel_pixels_and_never_guesses(self):
        # Mode 1 is a scaled desktop, 2 is the panel and 3 is its area below the notch.
        sizes = {1: (3600, 2338), 2: (3024, 1964), 3: (3024, 1890)}
        for native, current, expected in (((2, 3), 1, (3024, 1964)), ((), 1, (3600, 2338)), ((), None, None)):
            cg, cf = MagicMock(), MagicMock()
            cg.CGDisplayCopyAllDisplayModes.return_value = 10
            cg.CGDisplayCopyDisplayMode.return_value = current
            cg.CGDisplayModeGetIOFlags.side_effect = lambda mode: 0x02000000 if mode in native else 3
            cg.CGDisplayModeGetPixelWidth.side_effect = lambda mode: sizes[mode][0]
            cg.CGDisplayModeGetPixelHeight.side_effect = lambda mode: sizes[mode][1]
            cf.CFArrayGetCount.return_value = len(sizes)
            cf.CFArrayGetValueAtIndex.side_effect = lambda modes, i: i + 1
            with self.subTest(native=native, current=current), patch("ctypes.CDLL", side_effect=[cg, cf]):
                if expected:
                    self.assertEqual(setup.native_display_size(), expected)
                else:
                    with self.assertRaisesRegex(ValueError, "--output WIDTHxHEIGHT"):
                        setup.native_display_size()
                cf.CFRelease.assert_any_call(10)
        with patch("ctypes.CDLL", side_effect=OSError), self.assertRaisesRegex(ValueError, "main display"):
            setup.native_display_size()

    def test_graphics_choices_apply_to_one_launch(self):
        for args, console, env_scale, scale, fps in (
            ([], [], "0.8", "0.8", "40"),
            (["--render-mode", "quality", "--fps", "30"], [], "0.8", "0.66666667", "30"),
            (["--render-mode", "native", "--fps", "25", "--console", "series-x"], ["--console", "series-x"], "0.8", "1.0", "25"),
            (["--quick-start", "--console", "series-s"], ["--console", "series-s"], "0.8", "0.8", "40"),
            (["--skip-intro"], [], "0.8", "0.8", "40"),
            (["--no-quick-start"], [], "0.8", "0.8", "40"),
            (["--output", "auto"], [], "0.8", "0.8", "40"),
            (["--output", "3016x1777", "--fps", "uncapped"], [], None, "1.0", "0"),
            (["--output", "qhd", "--fps", "97"], [], None, "0.5", "97"),
            (["--quick-start", "--output", "720p"], [], "0.8", "1.0", "40"),
            (["--output", "1080p", "--render-mode", "native"], [], "0.8", "1.0", "40"),
            (["--quick-start", "--output", "4k", "--console", "series-s"], ["--console", "series-s"], None, "0.33333334", "40"),
            (["--output", "4k"], [], "0.8", "0.8", "40"),
            (["--output", "4k", "--render-mode", "quality"], [], "0.8", "0.66666667", "40"),
        ):
            with self.subTest(args=args), patch.object(setup.sys, "argv", ["start-macos.sh", *args, str(self.game)]), \
                 patch.object(setup, "CONFIG", self.root/"launcher.json"), patch.object(setup, "HOME", self.root), \
                 patch.object(setup, "require_tools"), patch.object(setup, "compiler", return_value=self.game), \
                 patch.object(setup, "wine_path", return_value=self.game), patch.object(setup, "gptk_path", return_value=self.root), \
                 patch.object(setup, "runtime", return_value=self.game), patch.object(setup.os, "chdir"), \
                 patch.object(setup.os, "execl") as launch, patch("builtins.print"), \
                 patch.dict(setup.os.environ, WINE=str(self.game), VODKA_GPTK_LIB=str(self.root),
                            LARP_FRAME_RATE="40", LARP_RESOLUTION="2560x1440"):
                manual = "--skip-intro" in args or "--no-quick-start" in args
                setup.os.environ.pop("LARP_MACOS_OVERLAP_PREWARM", None)
                if manual:
                    setup.os.environ["LARP_MACOS_QUICK_START"] = "1"
                else:
                    setup.os.environ.pop("LARP_MACOS_QUICK_START", None)
                if env_scale is None:
                    setup.os.environ.pop("LARP_UPSCALER_SCALE", None)
                else:
                    setup.os.environ["LARP_UPSCALER_SCALE"] = env_scale
                setup.main()
                title = [] if "--no-quick-start" in args else ["--", "-skipToIIS"]
                launch.assert_called_once_with("tools/macos/vodka.sh", "tools/macos/vodka.sh",
                                               "run", *console, str(self.game), "--execute", *title)
                self.assertEqual(setup.os.getenv("LARP_MACOS_QUICK_START"), None if manual else "1")
                self.assertEqual(setup.os.getenv("LARP_MACOS_OVERLAP_PREWARM"), None if manual else "extended")
                self.assertEqual(setup.os.environ["LARP_UPSCALER_SCALE"], scale)
                sizes = {"3016x1777": "3016x1777", "720p": "1280x720", "1080p": "1920x1080", "4k": "3840x2160"}
                expected = next((size for name, size in sizes.items() if name in args), "2560x1440")
                self.assertEqual(setup.os.environ["LARP_RESOLUTION"], expected)
                self.assertEqual(setup.os.environ["LARP_FRAME_RATE"], fps)
                self.assertEqual(set(setup.json.loads(setup.CONFIG.read_text())), {"game", "wine", "gptk"})

    def test_crossarch_setup_skips_x64_picker_and_preserves_fallback(self):
        config = self.root/"launcher.json"
        wine = self.root/"ARM Wine"
        lib = self.root/"ARM GPTK"
        for saved in ({}, {"wine": "existing loader", "gptk": "existing toolkit"}):
            if saved:
                config.write_text(setup.json.dumps(saved))
            with self.subTest(saved=saved), patch.object(setup, "CONFIG", config), \
                 patch.object(setup, "HOME", self.root), patch.dict(setup.os.environ, {}, clear=True), \
                 patch.object(setup.platform, "mac_ver", return_value=("27.2.1",)), \
                 patch.object(sys, "argv", ["setup.py", "--setup-crossarch", str(self.game)]), \
                 patch.object(setup, "require_tools"), patch.object(setup, "compiler", return_value=self.game), \
                 patch("translator.resolve_runtime", return_value=(wine, lib, "4.0b4")) as resolve, \
                 patch("audio_follow.setup_default") as audio, \
                 patch("packages.build_arm64ec_host") as host, patch("packages.build_arm64ec") as native, \
                 patch.object(setup, "pick", side_effect=AssertionError("unexpected picker")), \
                 patch.object(setup.os, "chdir"), patch.object(setup.subprocess, "run") as build, patch("builtins.print"):
                setup.main()
                resolve.assert_called_once_with("crossarch", saved, install=True, upgrade=True)
                audio.assert_called_once_with(wine, lib)
                native.assert_called_once_with()
                host.assert_called_once_with()
                build.assert_not_called()
                self.assertEqual(setup.json.loads(config.read_text()), dict(saved, game=str(self.game)))
                self.assertEqual(setup.os.environ["VODKA_COMPARE_TRANSLATOR"], "crossarch")
                self.assertEqual(setup.os.environ["VODKA_GPTK_LIB"], str(lib))
                self.assertEqual(setup.os.environ["WINE"], str(wine))

    def test_warm_crossarch_repairs_old_binary_and_missing_native_dll(self):
        binary = self.root / "vodka.exe"
        dll = self.root / "native.dll"
        config = self.root / "launcher.json"
        config.write_text(setup.json.dumps({"game": str(self.game)}))
        with patch.object(setup, "CONFIG", config), patch.dict(setup.os.environ, {}, clear=True), \
             patch.object(setup.platform, "mac_ver", return_value=("27.2.1",)), \
             patch.object(sys, "argv", ["setup.py", "--setup-crossarch", "--if-needed"]), \
             patch.object(setup, "compiler", return_value=self.game), patch.object(setup, "save_paths") as save, \
             patch("audio_follow.setup_default"), \
             patch("translator.resolve_runtime", return_value=(self.game, self.root, "4.0b4")), \
             patch("translator.BINARY", binary), patch("translator.EC_HOST", binary), patch("translator.KERNELS", dll), \
             patch("packages.build_arm64ec_host") as host, \
             patch("packages.build_arm64ec") as native, patch.object(setup, "require_tools") as require, \
             patch.object(setup.os, "chdir"), patch.object(setup.subprocess, "run") as build, patch("builtins.print"):
            with patch.object(sys, "argv", [*sys.argv, "--no-arm64ec"]):
                setup.main()
                host.assert_not_called()
                native.assert_not_called()
                build.assert_called_once_with(["sh", "tools/macos/build.sh"], check=True)
                build.reset_mock()
                require.reset_mock()
                binary.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC")
                binary.chmod(0o755)
                setup.main()
                native.assert_not_called()
                build.assert_not_called()
                require.assert_called_once_with(False, build=False)
                require.reset_mock()
            setup.main()
            require.assert_called_once_with(False, build=True)
            host.assert_called_once()
            build.assert_not_called()
            native.assert_called_once()
            binary.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC ARM64EC host executable, x64 guest hooks")
            setup.main()
            require.assert_called_with(False, build=False)
            self.assertEqual(native.call_count, 2)
            dll.write_bytes(b"installed")
            setup.main()
            self.assertEqual(native.call_count, 2)
            host.assert_called_once()
            build.assert_not_called()
            save.assert_not_called()

    def test_ready_binary_only_needs_probe_compiler(self):
        with patch.object(setup.shutil, "which", return_value="gcc") as which, \
             patch.object(setup.subprocess, "run") as run:
            setup.require_tools(False, build=False)
            which.assert_called_once_with("x86_64-w64-mingw32-gcc")
            run.assert_not_called()

    def test_missing_homebrew_needs_consent_before_opening_the_website(self):
        with patch.object(setup.shutil, "which", return_value=None), \
             patch.object(setup.subprocess, "run") as run, patch("builtins.print"), \
             patch.object(sys.stdin, "isatty", return_value=True), patch("builtins.input", return_value="y") as prompt:
            with self.assertRaisesRegex(ValueError, "brew.sh"):
                setup.require_tools(True, build=False)
            run.assert_not_called()
            prompt.assert_not_called()
            with self.assertRaisesRegex(ValueError, "brew.sh"):
                setup.require_tools(False, build=False)
            prompt.assert_called_once()
            run.assert_called_once_with(["/usr/bin/open", "https://brew.sh/"], check=True)

    def test_bad_config_keeps_the_original_file(self):
        config = self.root / "launcher.json"
        with patch.object(setup, "CONFIG", config):
            for value in ("[]", "{", '{"game": 12}'):
                config.write_text(value)
                with self.assertRaisesRegex(ValueError, "launcher.json"):
                    setup.load_paths()
                self.assertEqual(config.read_text(), value)

    def test_no_upscaling_from_below_720p(self):
        for mode in ("quality", "ultra-quality"):
            with self.subTest(mode=mode), patch.object(setup.sys, "argv", [
                "start-macos.sh", "--output", "720p", "--render-mode", mode,
            ]), patch.object(setup.sys, "stderr"), self.assertRaises(SystemExit) as exit_code:
                setup.main()
            self.assertEqual(exit_code.exception.code, 2)

    def test_prewarm_then_launch_and_stop_on_failure(self):
        for args in (["--prewarm", str(self.game)], ["--prewarm"], ["--prewarm", "--render-mode", "quality"],
                     ["--prewarm", "--console", "series-x"]):
            with self.subTest(args=args), patch.object(setup.sys, "argv", ["start-macos.sh", *args]), \
                 patch.object(setup, "HOME", self.root), patch.object(setup, "CONFIG", self.root/"launcher.json"), \
                 patch.object(setup, "require_tools"), patch.object(setup, "compiler", return_value=self.game), \
                 patch.object(setup, "wine_path", return_value=self.game), \
                 patch.object(setup, "gptk_path", return_value=self.root), \
                 patch.object(setup, "runtime", return_value=self.game), \
                 patch.object(setup.os, "chdir"), patch.object(setup.os, "execl") as launch, \
                 patch.dict(setup.os.environ, WINE=str(self.game), VODKA_GPTK_LIB=str(self.root), VODKA_GAME=""), \
                 patch.object(setup.subprocess, "run") as prepare, patch("builtins.print"):
                setup.main()
                console = ["--console", "series-x"] if "--console" in args else []
                prepare.assert_called_once_with(
                    ["tools/macos/vodka.sh", "prewarm", str(self.game.parent), *console], check=True)
                launch.assert_called_once_with("tools/macos/vodka.sh", "tools/macos/vodka.sh",
                                               "run", *console, str(self.game), "--execute", "--", "-skipToIIS")
                self.assertEqual(setup.os.environ["LARP_MACOS_QUICK_START"], "1")
                self.assertEqual(setup.os.environ["LARP_LAZY_PIPELINES"], "0")
                self.assertEqual(setup.os.environ["VODKA_SKIP_BUILD"], "1")
                if "--render-mode" in args:
                    self.assertEqual(setup.os.environ["LARP_UPSCALER_SCALE"], "0.66666667")
                launch.reset_mock()
                prepare.side_effect = setup.subprocess.CalledProcessError(1, "prewarm")
                with self.assertRaises(setup.subprocess.CalledProcessError):
                    setup.main()
                launch.assert_not_called()

    def test_not_a_game(self):
        self.game.write_bytes(b"another")
        with self.assertRaisesRegex(ValueError, "No supported"):
            setup.resolve_game(self.root)

    def test_missing_archive(self):
        (self.game.parent / "COMMON.RPF").unlink()
        with self.assertRaisesRegex(ValueError, "common.rpf"):
            setup.resolve_game(self.root)

    def test_choose_multiple(self):
        other = self.game.parent / "Another.exe"
        other.write_bytes(self.game.read_bytes())
        with patch.object(setup, "pick", return_value=other) as choose:
            self.assertEqual(setup.resolve_game(self.root), other)
            self.assertEqual(set(choose.call_args.args[1]), {other, self.game})

    def test_preview_with_external_gptk_bypasses_default_bottle(self):
        app = self.root / "CrossOver Preview.app"
        cx = app / "Contents/SharedSupport/CrossOver Preview"
        (cx / "bin").mkdir(parents=True)
        (cx / "lib").mkdir()
        for executable in ("wine", "wineserver"):
            binary = cx / "bin" / executable
            binary.touch()
            binary.chmod(0o755)
        lib = self.root / "GPTK/redist/lib"
        (lib / "external").mkdir(parents=True)
        stable = self.root / "CrossOver.app"
        with patch.multiple(setup, ROOT=self.root, CROSSOVER=stable, HOME=self.root):
            self.assertEqual(setup.default_wine(), app)
            wine = setup.wine_path(app)
            with self.assertRaisesRegex(ValueError, "CrossOver loader"):
                setup.runtime(wine, lib)
            loader = cx / "bin/wineloader"
            loader.touch()
            loader.chmod(0o755)
            staged = setup.runtime(wine, lib)
            self.assertEqual(staged.with_name("wineloader").resolve(), loader)
            self.assertEqual((staged.parent.parent / "lib64/apple_gptk").resolve(), lib)
            self.assertFalse((cx / "lib64").exists())
            stable.mkdir()
            self.assertEqual(setup.default_wine(), stable)

    @unittest.skipUnless(sys.platform == "darwin", "requires macOS plutil")
    def test_preview_shell_loader_and_ngx_markers(self):
        script = Path(__file__).resolve().with_name("env.sh")
        cx = self.root / "CrossOver Preview.app/Contents/SharedSupport/CrossOver Preview"
        (cx / "bin").mkdir(parents=True)
        for file in ("wine", "wineloader"):
            exe = cx / "bin" / file
            exe.write_text("#!/bin/sh\necho " + file + "\n")
            exe.chmod(0o755)
        lib = self.root / "external GPTK"
        info = lib / "external/D3DMetal.framework/Versions/A/Resources/Info.plist"
        info.parent.mkdir(parents=True)
        info.write_bytes(plistlib.dumps({"CFBundleShortVersionString": "4.0b4"}))
        home = self.root / "private home"
        env = dict(WINE=str(cx / "bin/wine"), VODKA_GPTK_LIB=str(lib),
                   LARP_MACOS_HOME=str(home), HOME=str(self.root), PATH="/usr/bin:/bin")
        def stage():
            result = subprocess.run(["/bin/sh", "-ec",
                                     '. "$0"; "$WINE"; vodka_ngx_markers "$LARP_MACOS_HOME"',
                                     str(script)], env=env, capture_output=True, text=True, check=True)
            self.assertEqual(result.stdout.strip(), "wineloader")
        stage()
        dlss, fg = home / "nvngx_dlss.dll", home / "nvngx_dlssg.dll"
        self.assertEqual((dlss.read_bytes(), fg.read_bytes()), (b"", b""))
        dlss.write_bytes(b"existing")
        fg.unlink()
        fg.symlink_to(home / "missing")
        stage()
        self.assertEqual(dlss.read_bytes(), b"existing")
        self.assertTrue(fg.is_symlink())
        self.assertFalse((home / "missing").exists())

    def test_standalone_wine_stays_standalone(self):
        wine = self.root / "Standalone/bin/wine"
        wine.parent.mkdir(parents=True)
        wine.touch()
        wine.chmod(0o755)
        self.assertEqual(setup.runtime(setup.wine_path(wine), self.root), wine)

    def test_gptk_version_and_missing_runtime(self):
        lib = self.root / "redist/lib"
        resources = lib / "external/D3DMetal.framework/Versions/A/Resources"
        resources.mkdir(parents=True)
        (resources / "libdxcompiler.dylib").touch()
        (lib / "external/libd3dshared.dylib").touch()
        wine = lib / "wine/x86_64-windows"
        wine.mkdir(parents=True)
        (wine / "d3d12.dll").touch()
        (wine / "dxgi.dll").touch()
        for version, ok in (("3.0", False), ("4.0b2", False), ("4.0b3", True), ("4.0", True)):
            (resources / "Info.plist").write_bytes(plistlib.dumps({"CFBundleShortVersionString": version}))
            self.assertEqual(setup.metal_version(lib), version if ok else None)
        self.assertEqual(setup.gptk_path(self.root), lib)
        (wine / "dxgi.dll").unlink()
        self.assertIsNone(setup.metal_version(lib))


if __name__ == "__main__":
    unittest.main()
