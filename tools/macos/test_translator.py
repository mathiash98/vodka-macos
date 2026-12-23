"""Exercise the comparison launcher without Wine, game data or a GPU."""
from contextlib import ExitStack
from pathlib import Path
import json
import os
import plistlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import translator as t


class Comparison(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.wine = self.root/"Wine with spaces/bin/wine"
        self.lib = self.root/"Apple GPTK/redist/lib"
        self.data = self.root/"normal/data"
        self.data.mkdir(parents=True)
        (self.data/"slot").write_bytes(b"original")
        self.config = self.root/"launcher.json"
        self.config.write_text("{}")
        for target in [patch.object(t.setup, "CONFIG", self.config), patch.object(t, "HOME", self.root),
                       patch.object(t.setup, "HOME", self.root), patch.object(t.platform, "mac_ver", return_value=("27.2.1",))]:
            target.start()
            self.addCleanup(target.stop)

    def test_separate_seed_and_reject_stale_or_repeated_runs(self):
        pair = self.root/"pair"
        a = t.pair_home(pair, "rosetta", {"binary":"same"}, self.data)
        a.mkdir()
        # A failed probe can be retried in the same private prefix.
        self.assertEqual(t.pair_home(pair, "rosetta", {"binary":"same"}, self.data), a)
        (a/"data").mkdir()
        (self.data/"slot").write_bytes(b"changed")
        b = t.pair_home(pair, "crossarch", {"binary":"same"}, self.data)
        self.assertNotEqual(a, b)
        self.assertEqual((pair/"seed/slot").read_bytes(), b"original")
        with self.assertRaisesRegex(ValueError, "Already recorded"):
            t.pair_home(pair, "rosetta", {"binary":"same"}, self.data)
        with self.assertRaisesRegex(ValueError, "changed"):
            t.pair_home(pair, "crossarch", {"binary":"new"}, self.data)

    def test_prefix_and_paths_cannot_inherit_session(self):
        with patch.dict(os.environ, WINE_THREAD_QOS="2", WINEPREFIX="regular", LARP_DATA_DIR="regular", LARP_CACHE_DIR="regular",
                        LARP_RESOLUTION="640x360", LARP_HEAP_SCATTER="1", ROSETTA_ADVERTISE_AVX="1"):
            env = t.settings(self.root, "crossarch", self.wine, self.lib)
        self.assertEqual(env["WINEPREFIX"], str(self.root/"prefix"))
        for key in ("WINE_THREAD_QOS", "LARP_DATA_DIR", "LARP_CACHE_DIR", "ROSETTA_ADVERTISE_AVX", "LARP_HEAP_SCATTER"):
            self.assertNotIn(key, env)
        self.assertEqual(env["LARP_RESOLUTION"], "1280x720")
        self.assertEqual(env["LARP_PERF_OVERLAY"], "1")
        self.assertEqual(env["VODKA_VIEW_TREE"], "0")
        self.assertEqual(env["WINE_4K_PAGES"], "1")
        self.assertEqual(env["D3DMETAL_RUNTIME_DIR"], str(self.lib))
        self.assertNotIn("WINE_4K_PAGES", t.settings(self.root, "rosetta", self.wine, self.lib))

    def test_wrong_loader_or_old_gptk(self):
        loader = self.wine.with_name("wineloader")
        loader.parent.mkdir(parents=True)
        loader.touch()
        with patch.object(t.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "x86_64")):
            with self.assertRaisesRegex(ValueError, "arm64"):
                t.validate("crossarch", self.wine, self.lib)
            with patch.object(t.setup, "metal_version", return_value="4.0b3"):
                with self.assertRaisesRegex(ValueError, "beta 4"):
                    t.validate("rosetta", self.wine, self.lib)

    def test_crossarch_components(self):
        with patch.object(t, "check_slice") as check, patch.object(t.setup, "metal_version", return_value="4.0b4"):
            with self.assertRaisesRegex(ValueError, "client"):
                t.validate("crossarch", self.wine, self.lib)
            dll = self.lib/"wine/aarch64-windows"/t.DLL
            dll.parent.mkdir(parents=True)
            dll.touch()
            self.assertEqual(t.validate("crossarch", self.wine, self.lib), "4.0b4")
            check.assert_any_call(self.lib/"wine/aarch64-unix/libcrossarchitecture.so", "arm64")
            check.assert_any_call(self.lib/"external/CrossArchitecture.framework/CrossArchitecture", "arm64|arm64e")

    def test_arm_bundle_and_signed_framework_slice(self):
        app = self.root/"Wine App.app/Contents"
        wine = app/"MacOS/wine"
        wine.parent.mkdir(parents=True)
        wine.touch(mode=0o755)
        lib = app/"share/metalsharp/runtime/d3dmetal-gptk4-beta4"
        resources = lib/"external/D3DMetal.framework/Versions/A/Resources"
        resources.mkdir(parents=True)
        (resources/"Info.plist").write_bytes(plistlib.dumps({"CFBundleShortVersionString": "4.0b4"}))
        (resources/"libdxcompiler.dylib").touch()
        (resources.parent/"D3DMetal").touch()
        for name in ["external/libd3dshared.dylib", "external/CrossArchitecture.framework/CrossArchitecture",
                     "wine/aarch64-windows/d3d12.dll", "wine/aarch64-windows/dxgi.dll",
                     "wine/aarch64-windows/libcrossarchitecture.dll", "wine/aarch64-unix/libcrossarchitecture.so",
                     "wine/aarch64-unix/d3d12.so", "wine/aarch64-unix/dxgi.so"]:
            (lib/name).parent.mkdir(exist_ok=True, parents=True)
            (lib/name).touch()
        def lipo(cmd, **kwargs):
            self.assertEqual(cmd[:2], ["/usr/bin/lipo", "-archs"])
            arch = "arm64e" if cmd[-1].name == "CrossArchitecture" else "arm64"
            return subprocess.CompletedProcess(cmd, 0, arch)
        with patch.object(t.subprocess, "run", side_effect=lipo), patch("builtins.print"):
            t.main(["crossarch", "--wine", str(app.parent)])
        self.assertIsNone(t.setup.metal_version(lib))

    def test_launch_uses_verified_prefix_and_snapshot(self):
        binary = self.root/"vodka.exe"
        binary.write_bytes(b"VODKA_COMPARE_TRANSLATOR")
        game = self.root/"game"
        self.config.write_text(json.dumps({"game": str(game), "wine": "wine", "gptk": "lib"}))
        (self.root/"data").mkdir()
        (self.root/"data/save").write_bytes(b"save")
        with patch.object(t, "BINARY", binary), patch("builtins.print"), \
                patch.object(t.setup, "wine_path", return_value=self.wine), \
                patch.object(t.setup, "resolve_game", return_value=game), \
                patch.object(t.setup, "gptk_path", return_value=self.lib), \
                patch.object(t.setup, "digest", return_value="digest"), \
                patch.object(t.setup, "compiler", return_value=self.root/"fxc"), \
                ExitStack() as runtime:
            # Keep the deeper benchmark cases within Python's static block limit.
            runtime.enter_context(patch.object(t, "validate", return_value="4.0b4"))
            probe = runtime.enter_context(patch.object(t, "probe", return_value="passed"))
            run = runtime.enter_context(patch.object(t.subprocess, "run"))
            overrides = dict(
                LARP_AUDIO_TIMING="1", LARP_MACOS_STEREO="1", LARP_PIPELINE_WORKERS="6",
                LARP_MACOS_FAST_WAIT="spin", LARP_MACOS_STREAMING="1", LARP_BARRIER_PRUNE="1",
                LARP_MACOS_COMPOSITE="compact", LARP_MACOS_HDR_COMPOSITE="1", LARP_HDR="1",
                LARP_MACOS_NATIVE_F16="1", LARP_MACOS_PAGE_READS="1",
                LARP_MACOS_HITCH_REPLAY="1", LARP_MACOS_TRACE_REPLAY="1",
                LARP_MACOS_AUDIO_STEADY="1", LARP_MACOS_FG_COLOR_GUARD="1", LARP_METALFX_FG_GUARD="0",
                LARP_ANISOTROPY="16", LARP_PHOTO_DIR="/Volumes/Example/My Photos", LARP_RAIN_FIX="1",
            )
            with patch.dict(os.environ, overrides):
                t.main(["rosetta", "--thread-qos", "--run", "test"])
            for key in overrides:
                self.assertNotIn(key, run.call_args.kwargs["env"])
            self.assertEqual(run.call_args.kwargs["env"]["WINE_THREAD_QOS"], "1")
            with self.assertRaisesRegex(ValueError, "settings changed"):
                t.main(["crossarch", "--wine", "arm", "--run", "test"])
            with self.assertRaisesRegex(ValueError, "settings changed"):
                t.main(["crossarch", "--wine", "arm", "--thread-qos", "--output", "1080p", "--run", "test"])
            home = self.root/"translator-comparison/test/rosetta"
            self.assertEqual((home/"data/save").read_bytes(), b"save")
            env = run.call_args.kwargs["env"]
            self.assertEqual(Path(env["VODKA_COMPARE_BIN"]), home/"bin")
            self.assertEqual((home/"bin/vodka.exe").read_bytes(), binary.read_bytes())
            self.assertTrue((home/"bin/nvngx_dlss.dll").is_file())
            self.assertFalse((binary.parent/"nvngx_dlss.dll").exists())
            self.assertEqual(env["WINEPREFIX"], str(home/"prefix"))
            self.assertEqual(env["WINEPREFIX"], probe.call_args.args[0]["WINEPREFIX"])
            self.assertIn("series-s", run.call_args.args[0])
            self.assertIn("passed", (home/"probe.txt").read_text())
            self.assertEqual(json.loads(self.config.read_text())["wine"], "wine")
            self.assertNotIn("LARP_DATA_DIR", env)
            self.assertEqual(env["LARP_MACOS_MUTE"], "1")
            self.assertNotIn("LARP_MACOS_WARM_REQUEST", env)
            self.assertNotIn("LARP_MACOS_OVERLAP_PREWARM", env)
            self.assertEqual(env["VODKA_SWITCH_PAD"], "0")

            for output, size, scale in [("4k", "3840x2160", "0.33333334"),
                                        ("1080p", "1920x1080", "0.66666667"),
                                        ("720p", "1280x720", "1.0")]:
                sync = ["--vsync"] if output == "4k" else []
                t.main(["crossarch", "--wine", "arm", "--thread-qos", "--output", output, "--play", *sync])
                env = run.call_args.kwargs["env"]
                self.assertEqual(env["LARP_RESOLUTION"], size)
                self.assertEqual(env["LARP_UPSCALER_SCALE"], scale)
                self.assertEqual([round(int(n) * float(scale)) for n in size.split("x")], [1280, 720])
                self.assertEqual(env["LARP_PERF_OVERLAY"], "1")
                self.assertEqual(env["LARP_FRAME_GENERATION"], "2x")
                for key in ("LARP_VSYNC", "LARP_NO_TEARING"):
                    self.assertEqual(env.get(key), "1" if sync else None)
                play = self.root/"translator-comparison/.play/crossarch"
                self.assertEqual(env["WINEPREFIX"], str(play/"prefix"))
                self.assertEqual(env["LARP_MACOS_QUICK_START"], "1")
                self.assertEqual(run.call_args.args[0][-2:], ["--", "-skipToIIS"])
                self.assertEqual(env["LARP_MACOS_OVERLAP_PREWARM"], "extended")
                log = Path(run.call_args.kwargs["stdout"].name)
                self.assertEqual(env["LARP_MACOS_WARM_REQUEST"], "Z:" + str(log.with_suffix(".warm")).replace("/", "\\"))
                self.assertEqual(env["LARP_DATA_DIR"], "Z:" + str(self.root/"data").replace("/", "\\"))
                self.assertNotIn("LARP_MACOS_MUTE", env)
                self.assertNotIn("VODKA_SWITCH_PAD", env)
                self.assertEqual(env["WINE_THREAD_QOS"], "1")
                self.assertEqual((self.root/"data/save").read_bytes(), b"save")
            self.assertNotIn("LARP_MACOS_DRAW_HISTORY", env)
            history = self.root/"past session"/"pipelines"
            history.mkdir(parents=True)
            (history/"drawn-pipelines.txt").write_text("a"*32)
            args = ["crossarch", "--wine", "arm", "--play", "--draw-history", str(history)]
            with self.assertRaisesRegex(ValueError, "Rebuild"):
                t.main(args)
            binary.write_bytes(b"VODKA_COMPARE_TRANSLATOR LARP_MACOS_DRAW_HISTORY")
            probed = {}
            probe.side_effect = lambda env: probed.update(env) or "passed"
            t.main(args)
            env = run.call_args.kwargs["env"]
            self.assertEqual(env["LARP_MACOS_DRAW_HISTORY"], "Z:" + str(history.resolve()).replace("/", "\\"))
            self.assertNotIn("LARP_MACOS_DRAW_HISTORY", probed)
            self.assertEqual(len(list(play.glob("play-*.log"))), 4)
            self.assertFalse((play/"data").exists())

            run.reset_mock()
            args = ["crossarch", "--wine", "arm", "--output", "1080p", "--vsync", "--play", "--prewarm"]
            builder = self.root/"source"/"tools/native/build_runtime.py"
            builder.parent.mkdir(parents=True)
            builder.touch()
            controls = dict(VODKA_FSR4="full-rg", VODKA_FSR4_SRC=str((self.root/"source").resolve()),
                            LARP_STREAMED_DISCARD="0", LARP_EXIT_GAME="0", LARP_DS_CRASH_FLOOR="0.6",
                            LARP_RGB32_RAW="1", VODKA_KEEP_AWAKE="0", **overrides)
            probed.clear()
            with patch.dict(os.environ, controls):
                t.main(args)
            for key, value in controls.items():
                self.assertNotIn(key, probed)
                self.assertEqual(run.call_args.kwargs["env"][key], value)
            self.assertEqual(run.call_count, 2)
            warm, launch = run.call_args_list
            self.assertEqual(warm.args[0], ["sh", "tools/macos/vodka.sh", "prewarm", str(game.parent)])
            self.assertTrue(warm.kwargs["check"])
            self.assertEqual(launch.args[0][2:], ["run", "--console", "series-s", str(game),
                                                  "--execute", "--", "-skipToIIS"])
            game_env = launch.kwargs["env"]
            self.assertEqual(game_env, dict(warm.kwargs["env"], LARP_LAZY_PIPELINES="0"))
            self.assertEqual(game_env["LARP_RESOLUTION"], "1920x1080")
            self.assertEqual(game_env["LARP_UPSCALER_SCALE"], "0.66666667")
            self.assertEqual(game_env["LARP_MACOS_QUICK_START"], "1")
            self.assertEqual(game_env["LARP_VSYNC"], "1")
            self.assertNotIn("LARP_MACOS_WARM_REQUEST", game_env)
            self.assertNotIn("LARP_MACOS_OVERLAP_PREWARM", game_env)
            run.reset_mock()
            run.side_effect = subprocess.CalledProcessError(1, "prewarm")
            with self.assertRaises(subprocess.CalledProcessError):
                t.main(args)
            self.assertEqual(run.call_count, 1)
            self.assertEqual(run.call_args.args[0][2], "prewarm")

    def test_prewarm_requires_play(self):
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for mode in [["--check"], ["--run", "pair"], ["--probe"], []]:
                with self.assertRaises(SystemExit):
                    t.main(["crossarch", "--prewarm", *mode])
            probe.assert_not_called()

    def test_history_requires_play_and_an_existing_draw_list(self):
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for mode in [["--check"], ["--run", "pair"], ["--probe"], ["--play"]]:
                with self.assertRaises(SystemExit):
                    t.main(["crossarch", "--draw-history", str(self.root), *mode])
            probe.assert_not_called()

    def test_check_and_default_never_launch(self):
        for extra in ([], ["--check"]):
            with patch.object(t.setup, "wine_path", return_value=self.wine), \
                    patch.object(t.setup, "gptk_path", return_value=self.lib), \
                    patch.object(t, "validate", return_value="4.0b4"), patch.object(t, "probe") as probe, \
                    patch.object(t.subprocess, "run") as run, patch("builtins.print"):
                t.main(["crossarch", "--wine", "arm", "--gptk", "B4", *extra])
                probe.assert_not_called()
                run.assert_not_called()
        self.assertFalse((self.root/"translator-comparison").exists())

    def test_probe_tolerates_localized_registry_output(self):
        env = t.settings(self.root, "crossarch", self.wine, self.lib)
        real_run = subprocess.run

        def invoke(command, **kwargs):
            if command[0] == "x86_64-w64-mingw32-gcc":
                return subprocess.CompletedProcess(command, 0)
            data = (b"reg: op\x82ration termin\x82e\nCPU translator: crossarch (CPU)\n"
                    b"4 KiB write watch passed (7.3 us per first write)\nDXR tier: 1.1\n"
                    b"D3D12 copy, fence and readback passed\n")
            return real_run(["/usr/bin/python3", "-c", f"import sys; sys.stdout.buffer.write({data!r})"], **kwargs)

        with patch("builtins.print"), patch.object(t.subprocess, "run", side_effect=invoke):
            self.assertIn("D3D12 copy, fence and readback passed", t.probe(env))

    def test_probe_rejects_fallback_missing_dxr_or_missing_readback(self):
        env = t.settings(self.root, "crossarch", self.wine, self.lib)
        ok = ("CPU translator: crossarch (CPU)\n4 KiB write watch passed (7.3 us per first write)\n"
              "DXR tier: 1.1\nD3D12 copy, fence and readback passed\n")
        with patch("builtins.print"), patch.object(t.subprocess, "run") as run:
            for text in [ok.replace("crossarch", "rosetta"), ok.replace("4 KiB", "16 KiB"),
                         ok.replace("1.1", "0.0"), ok.split("D3D12")[0]]:
                run.return_value = subprocess.CompletedProcess([], 0, text)
                with self.assertRaisesRegex(ValueError, "No game launched"):
                    t.probe(env)
            run.return_value = subprocess.CompletedProcess([], 0, ok)
            t.probe(env)

    def test_reject_traversal(self):
        with patch("sys.stderr"), self.assertRaises(SystemExit):
            t.main(["crossarch", "--run", "../ordinary"])


if __name__ == "__main__":
    unittest.main()
