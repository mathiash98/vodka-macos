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
        for target in [patch("audio_follow.OUTPUT", self.root/"audio-follow"),
                       patch.object(t.setup, "CONFIG", self.config), patch.object(t, "HOME", self.root),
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
                        LARP_RESOLUTION="640x360", LARP_HEAP_SCATTER="1", ROSETTA_ADVERTISE_AVX="1",
                        D3DM_SAMPLE_NAN_TO_ZERO="0", D3DM_MIN_LOD_CLAMP="0", D3DM_FLUSH_POS_INF_TO_NAN="0"):
            env = t.settings(self.root, "crossarch", self.wine, self.lib)
        self.assertEqual(env["WINEPREFIX"], str(self.root/"prefix"))
        for key in ("WINE_THREAD_QOS", "LARP_DATA_DIR", "LARP_CACHE_DIR", "ROSETTA_ADVERTISE_AVX", "LARP_HEAP_SCATTER",
                    "D3DM_SAMPLE_NAN_TO_ZERO", "D3DM_MIN_LOD_CLAMP", "D3DM_FLUSH_POS_INF_TO_NAN"):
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

        # A fresh installation needs only the signed app next to the launcher.
        (self.root/"MetalSharp-Wine.app").symlink_to(app.parent)
        with patch.object(t, "ROOT", self.root), patch.dict(os.environ, {}, clear=True), \
             patch.object(t.subprocess, "run", side_effect=lipo):
            self.assertEqual(t.resolve_runtime("crossarch", {}), (wine.resolve(), lib.resolve(), "4.0b4"))

        (self.root/"MetalSharp-Wine.app").unlink()
        with patch.object(t, "ROOT", self.root), patch.dict(os.environ, {}, clear=True), \
             patch.object(t.setup, "HOME", self.root), patch.object(t.subprocess, "run", side_effect=lipo), \
             patch.object(t.packages, "install", return_value=app.parent) as install:
            with self.assertRaisesRegex(ValueError, "--setup-crossarch"):
                t.resolve_runtime("crossarch", {})
            install.assert_not_called()
            t.resolve_runtime("crossarch", {}, install=True)
            install.assert_called_once_with(t.packages.WINE)
            cached = t.packages.location(t.packages.WINE)
            cached.parent.mkdir()
            cached.symlink_to(app.parent)
            self.assertEqual(t.resolve_runtime("crossarch", {}), (wine.resolve(), lib.resolve(), "4.0b4"))
            with self.assertRaisesRegex(ValueError, "VODKA_ARM_WINE"):
                t.resolve_runtime("crossarch", {}, self.root/"missing", install=True)
            install.assert_called_once()

    def test_arm64ec_requires_explicit_crossarch_launch(self):
        for args in [["rosetta", "--play"], ["crossarch", "--probe"]]:
            with self.assertRaises(SystemExit), patch("sys.stderr"):
                t.main([*args, "--arm64ec"])
        with patch.object(t, "KERNELS", self.root/"missing.dll"), self.assertRaisesRegex(ValueError, "--setup-crossarch"):
            t.main(["crossarch", "--arm64ec", "--run", "test"])

    def test_old_host_missing_live_play_menu_needs_rebuild(self):
        binary = self.root/"old.exe"
        binary.write_bytes(t.EC_MARKER + b" VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC")
        binary.chmod(0o755)
        self.assertFalse(t.binary_ready(native=True, binary=binary))

        binary.write_bytes(t.EC_MARKER + b" VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC VODKA_PLAY_PRESET")
        self.assertFalse(t.binary_ready(native=True, binary=binary))

    def test_launch_uses_verified_prefix_and_snapshot(self):
        binary = self.root/"vodka.exe"
        binary.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR")
        binary.chmod(0o755)
        game = self.root/"game"
        self.config.write_text(json.dumps({"game": str(game), "wine": "wine", "gptk": "lib"}))
        (self.root/"data").mkdir()
        (self.root/"data/save").write_bytes(b"save")
        ec_host = self.root/"native.exe"
        with patch.multiple(t, BINARY=binary, EC_HOST=ec_host), patch("builtins.print"), \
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
                LARP_MACOS_DIRECT_RECORDS="1", LARP_MACOS_NATIVE_F16="1", LARP_MACOS_PAGE_READS="1",
                LARP_MACOS_HITCH_REPLAY="depth", LARP_MACOS_TRACE_REPLAY="1", LARP_MACOS_SHARE_STATES="1",
                LARP_MACOS_CACHED_DRAWS="1", LARP_METALFX_FG_OUTPUT_REAL="1",
                LARP_THIN_PRIORITY="normal-unthrottled", LARP_THIN_TRACE_MS="1", LARP_THIN_COMMAND_MS="5",
                LARP_MACOS_AUDIO_STEADY="1", LARP_MACOS_FG_COLOR_GUARD="1", LARP_METALFX_FG_GUARD="0",
                FSR4_MODEL="i8mpp", FSR4_RCAS="1", FSR4_HOOK_LOG="/tmp/hook.log",
                FSR4_FG="redstone3x", FSR4_ANR_PACING="120", FSR4_REDSTONE3X_HAIR_GUARD="1",
                FSR4_REDSTONE_4X="1", FSR4_LOCK_60="1", FSR4_OUTPUT_CAP="60",
                FSR4_REDSTONE_ROOT="/tmp/redstone-402",
                LARP_TEMPO_RT="1", LARP_TEMPO_PACK="1", LARP_RAY_BIN_OPT="1",
                LARP_HALVES_LOCAL_FOR="known", LARP_LDS_WAITS="1", LARP_GUARDED_SELECTS="1",
                LARP_WATER_REFLECT_FIX="1", LARP_FIDELITY_RT="1", LARP_LIGHT_LIMITS="1",
                LARP_DEPTH16_BIAS="1", LARP_CONSERVATIVE_GRID="hybrid", LARP_WIRE_FIX="1",
                LARP_FULL_SUN_SHADOWS="1", LARP_SHARPER_TEXTURES="1",
                LARP_ANTI_LAG="1", LARP_INPUT_FRESH="1",
                LARP_METALFX_FG_REPAIR="1", LARP_DSTORAGE_STAGING_MB="256", LARP_STREAM_WATCH="0",
                LARP_WATCH_HOT="1", LARP_HOT_WINDOW_MS="1000", LARP_GUARD_HOT="200",
                LARP_TITLE_PRIORITY="flat", LARP_FRAME_PACING="0", LARP_ASYNC_COMPUTE="0",
                LARP_SWAPCHAIN_BUFFERS="3", LARP_OWNED="TEST_ENTITLEMENT",
                LARP_SUBRENDER_LPT="dynamic", LARP_HOST_QUERIES="1",
                LARP_ANISOTROPY="16", LARP_PHOTO_DIR="/Volumes/Example/My Photos", LARP_RAIN_FIX="1",
                LARP_PADSPEAKER="0", LARP_PADSPEAKER_MOVE="1",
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

            dll = self.root/"vodka_arm64ec.dll"
            dll.write_bytes(b"native")
            with patch.object(t, "KERNELS", dll):
                args = ["crossarch", "--wine", "arm", "--thread-qos", "--run", "test"]
                with self.assertRaisesRegex(ValueError, "Rebuild.*--setup-crossarch"):
                    t.main([*args, "--arm64ec"])
                binary.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC")
                with patch.dict(os.environ, VODKA_ARM64EC="1"):
                    t.main(args)
                self.assertNotIn("VODKA_ARM64EC", run.call_args.kwargs["env"])
                t.main([*args, "--arm64ec"])
                candidate = home.parent/"crossarch-ec"
                self.assertEqual(run.call_args.kwargs["env"]["VODKA_ARM64EC"], "1")
                self.assertEqual((candidate/"bin"/dll.name).read_bytes(), b"native")
                self.assertEqual((candidate/"arm64ec.sha256").read_text().strip(), "digest")
                self.assertEqual((candidate/"data/save").read_bytes(), b"save")
                self.assertFalse((home.parent/"crossarch/bin"/dll.name).exists())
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
            story = ["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play", "--mvfg"]
            with patch.dict(os.environ, VODKA_FSR4=""), patch.object(t.setup, "fsr4_settings",
                    return_value={"VODKA_FSR4": "full-rg", "VODKA_FSR4_MENU": "1"}) as saved_scaler:
                with self.assertRaisesRegex(ValueError, "direct MVFG"):
                    t.main(story)
                binary.write_bytes(binary.read_bytes() + b" LARP_MACOS_MVFG")
                t.main(story)
                saved_scaler.assert_called_with(None, None)
                x = run.call_args.kwargs["env"]
                self.assertEqual((x["LARP_MACOS_MVFG"], x["LARP_FRAME_GENERATION"]), ("1", "2x"))
                self.assertEqual((x["LARP_RESOLUTION"], x["LARP_UPSCALER_SCALE"]), ("1920x1080", "1.0"))
                self.assertEqual(x["VODKA_FSR4"], "full-rg")
                with self.assertRaisesRegex(ValueError, "settle frame generation"):
                    t.main([*story[:-1], "--settle"])
                binary.write_bytes(binary.read_bytes() + b" LARP_MACOS_SETTLE")
                for series in (["--series-x"], []):
                    t.main(["crossarch", "--wine", "arm", "--output", "1080p", *series, "--play", "--settle"])
                    x = run.call_args.kwargs["env"]
                    self.assertEqual((x["LARP_MACOS_SETTLE"], x["LARP_FRAME_GENERATION"], x["LARP_FRAME_GENERATOR"]),
                                     ("1", "2x", "dlss"))
                    self.assertNotIn("LARP_MACOS_MVFG", x)
                for other in ("--framegen", "--mvfg", "--no-framegen"):
                    with self.assertRaises(SystemExit):
                        t.main([*story[:-1], "--settle", other])
                redstone = {"VODKA_REDSTONE_HOME": "/rs", "FSR4_FG": "redstone3x"}
                with patch.object(t.redstone_setup, "settings", return_value=redstone) as ready:
                    for series in (["--series-x"], []):
                        t.main(["crossarch", "--wine", "arm", "--output", "2520x1080", *series, "--play", "--redstone3x"])
                        x = run.call_args.kwargs["env"]
                        self.assertEqual(ready.call_args.args[2:], ("2520x1080", "3x"))
                        self.assertEqual((x["VODKA_REDSTONE_HOME"], x["FSR4_FG"]), (str(self.root), "redstone3x"))
                        self.assertEqual((x["LARP_FRAME_GENERATION"], x["LARP_FRAME_GENERATOR"]), ("2x", "dlss"))
                        self.assertEqual((x["LARP_MACOS_SETTLE"], x["VODKA_FSR4"]), ("0", "full-rg"))
                redstone4x = {"VODKA_REDSTONE_HOME": "/rs", "FSR4_FG": "redstone3x", "FSR4_REDSTONE_4X": "1"}
                with patch.object(t.redstone_setup, "settings", return_value=redstone4x) as ready4x:
                    t.main(["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play", "--redstone4x"])
                    x = run.call_args.kwargs["env"]
                    self.assertEqual(ready4x.call_args.args[2:], ("1920x1080", "4x"))
                    self.assertEqual((x["FSR4_FG"], x["FSR4_REDSTONE_4X"], x["D3DM_MTL4"]), ("redstone3x", "1", "1"))
                    # Retina Display Toggle works with Redstone 4x, Redstone 2x, MetalFX 2x, and --no-framegen
                    t.main(["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play", "--redstone4x", "--retina-display"])
                    x = run.call_args.kwargs["env"]
                    self.assertEqual((x["FSR4_RETINA_UPSCALE"], x["FSR4_PRESENT_AT_TIME"], x["FSR4_RETINA_FILTER"],
                                      x["FSR4_HDR_XDR_CAP"], x["LARP_MACOS_PACING"], x["D3DM_MTL4"], x["FSR4_FG"]),
                                     ("1", "1", "catmull", "0", "0", "1", "redstone3x"))
                redstone2x = {"VODKA_REDSTONE_HOME": "/rs", "FSR4_FG": "redstone"}
                with patch.object(t.redstone_setup, "settings", return_value=redstone2x):
                    t.main(["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play", "--redstone", "--retina-display"])
                    x = run.call_args.kwargs["env"]
                    self.assertEqual((x["FSR4_FG"], x["FSR4_RETINA_UPSCALE"], x["D3DM_MTL4"]), ("redstone", "1", "1"))
                with patch.object(t.redstone_setup, "installed", return_value=self.root / "redstone-test"):
                    for extra in (["--series-x", "--framegen"], ["--series-x", "--no-framegen"]):
                        t.main(["crossarch", "--wine", "arm", "--output", "1080p", *extra, "--play", "--retina-display"])
                        x = run.call_args.kwargs["env"]
                        self.assertEqual((x["VODKA_REDSTONE_HOME"], x["FSR4_FG"], x["FSR4_RETINA_UPSCALE"],
                                          x["FSR4_PRESENT_AT_TIME"], x["D3DM_MTL4"]),
                                         (str(self.root), "metalfx", "1", "1", "1"))
                with patch.object(t.redstone_setup, "settings", return_value=redstone) as ready:
                    for series, size, output in ((["--series-x"], "1080p", "1920x1080"), ([], "4k", "3840x2160"),
                                                 (["--series-x", "--1440p"], "1080p", "2304x1440"), ([], "qhd", "2560x1440")):
                        for why in (None, "Redstone cannot."):
                            with self.subTest(output=output, why=why), \
                                    patch.object(t.redstone_setup, "unavailable", return_value=why) as able:
                                t.main(["crossarch", "--wine", "arm", "--output", size, *series, "--play", "--auto-redstone"])
                                self.assertEqual(able.call_args.args[2], output)
                                x = run.call_args.kwargs["env"]
                                self.assertEqual(x.get("FSR4_FG"), None if why else "redstone3x")
                                self.assertEqual("VODKA_REDSTONE_HOME" in x, not why)
                                self.assertEqual((x["LARP_FRAME_GENERATION"], x["LARP_FRAME_GENERATOR"]), ("2x", "dlss"))
                    t.main([*story[:-1], "--no-framegen"])
                    self.assertEqual(run.call_args.kwargs["env"]["LARP_FRAME_GENERATION"], "off")
                    for other in ("--framegen", "--redstone", "--no-framegen", "--series-s"):
                        with self.assertRaises(SystemExit):
                            t.main([*story[:-1], "--auto-redstone", other])
                    for other in ("--framegen", "--settle", "--no-framegen", "--low-memory"):
                        with self.assertRaises(SystemExit):
                            t.main([*story[:-1], "--redstone", other])
                t.main([*story[:-1], "--framegen", "--fsr4", "off"])
                self.assertNotIn("LARP_MACOS_SETTLE", run.call_args.kwargs["env"])
                self.assertNotIn("LARP_MACOS_MVFG", run.call_args.kwargs["env"])
                self.assertNotIn("VODKA_FSR4", run.call_args.kwargs["env"])
            with patch.object(t.setup, "fsr4_settings", side_effect=AssertionError("saved scaler override")), \
                 patch.dict(os.environ, {"LARP_MACOS_FIRST_USE":"1", "LARP_MACOS_SHARED_PSO":"1",
                                         "LARP_MACOS_CACHED_DRAWS":"1",
                                         "LARP_MACOS_NATIVE_PREWARM":"1", "VODKA_FSR4":"off"}):
                t.main(["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play", "--prewarm"])
                self.assertIn("series-x", run.call_args.args[0])
                self.assertEqual(run.call_args_list[-2].args[0][-2:], ["--console", "series-x"])
                for stage in run.call_args_list[-2:]:
                    x = stage.kwargs["env"]
                    self.assertEqual(x["LARP_RESOLUTION"], "1920x1080")
                    self.assertEqual(x["LARP_UPSCALER_SCALE"], "1.0")
                    self.assertEqual(x["LARP_FRAME_GENERATION"], "off")
                    self.assertEqual(x["LARP_RT"], "hardware")
                    self.assertEqual(x["LARP_FRAME_RATE"], "0")
                    self.assertEqual(x["LARP_MVFG_FALLBACK"], "0")
                    self.assertTrue(x["WINEPREFIX"].endswith("crossarch-x1080/prefix"))
                    self.assertEqual(x["LARP_DATA_DIR"], env["LARP_DATA_DIR"])
                    for key in ("LARP_MACOS_FIRST_USE", "LARP_MACOS_SHARED_PSO", "LARP_MACOS_CACHED_DRAWS", "LARP_MACOS_NATIVE_PREWARM"):
                        self.assertEqual(x[key], "1")
                t.main(["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play",
                        "--fps", "40", "--borderless"])
                changed = run.call_args.kwargs["env"]
                self.assertEqual((changed["LARP_FRAME_RATE"], changed["LARP_DISPLAY_MODE"]), ("40", "borderless"))
                series = ["crossarch", "--wine", "arm", "--output", "1080p", "--series-x", "--play", "--1440p"]
                forwarded = dict(LARP_THIN_THREADS="6", LARP_DSTORAGE_WORKERS="8", LARP_INFLATE="libdeflate", LARP_SUBMIT_AHEAD="1",
                                 LARP_MACOS_EC_RECORDS="1", LARP_MACOS_LATE_SRV="1", LARP_HEAP_DIRECT="1",
                                 LARP_INFLATE_CACHE_MB="512")
                with patch.dict(os.environ, forwarded, LARP_THIN_STEAL_SMALLEST="surplus",
                                LARP_MACOS_RT_VERTEX_COPY="1", LARP_MACOS_RT_SPECIALIZE="1", LARP_MACOS_BARRIER_LOOKAHEAD="1", LARP_CARRIERS="1",
                                LARP_MACOS_NATIVE_F16="color"):
                    t.main(series)
                x = run.call_args.kwargs["env"]
                self.assertNotIn("LARP_MACOS_NATIVE_F16", x)
                self.assertNotIn("LARP_MACOS_RT_VERTEX_COPY", x)
                self.assertNotIn("LARP_CARRIERS", x)
                self.assertNotIn("LARP_MACOS_BARRIER_LOOKAHEAD", x)
                self.assertNotIn("LARP_THIN_STEAL_SMALLEST", x)
                for key, value in forwarded.items():
                    self.assertEqual(x[key], value)
                self.assertEqual(x["LARP_RESOLUTION"], "2304x1440")
                self.assertEqual(x["LARP_FRAME_GENERATION"], "off")
                self.assertTrue(x["WINEPREFIX"].endswith("crossarch-x1080/prefix"))
                bench = [*series, "--arm64ec", "--vsync", "--thread-qos", "--benchmark", "--rush-hour"]
                with patch.object(t, "KERNELS", dll), self.assertRaisesRegex(ValueError, "--setup-crossarch"):
                    t.main(bench)
                ec_host.write_bytes(t.EC_MARKER + b" VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC Rush Hour")
                ec_host.chmod(0o755)
                with patch.object(t, "KERNELS", dll), patch.dict(os.environ, VODKA_BATCH_READBACKS="1"):
                    with patch.dict(os.environ, LARP_BARRIER_PRUNE="0"), self.assertRaisesRegex(ValueError, "requires LARP_BARRIER_PRUNE"):
                        t.main(bench)
                    with patch.dict(os.environ, LARP_BARRIER_PRUNE="1"), self.assertRaisesRegex(ValueError, "Rebuild.*VODKA_BATCH_READBACKS"):
                        t.main(bench)
                with patch.object(t, "KERNELS", dll), patch.dict(os.environ, LARP_MACOS_RT_VERTEX_COPY="1"):
                    with patch.dict(os.environ, LARP_MACOS_RT_SPECIALIZE="0"), self.assertRaisesRegex(ValueError, "requires LARP_MACOS_RT_SPECIALIZE"):
                        t.main(bench)
                    with patch.dict(os.environ, LARP_MACOS_RT_SPECIALIZE="1"), self.assertRaisesRegex(ValueError, "Rebuild.*LARP_MACOS_RT_VERTEX_COPY"):
                        t.main(bench)
                with patch.object(t, "KERNELS", dll), patch.dict(os.environ, LARP_CARRIERS="1"), \
                        self.assertRaisesRegex(ValueError, "Rebuild.*LARP_CARRIERS"):
                    t.main(bench)
                with patch.object(t, "KERNELS", dll), patch.dict(os.environ, LARP_THIN_STEAL_SMALLEST="surplus"), \
                        self.assertRaisesRegex(ValueError, "Rebuild.*LARP_THIN_STEAL_SMALLEST"):
                    t.main(bench)
                shader_flags = ("LARP_MACOS_BARRIER_LOOKAHEAD", "LARP_MACOS_RT_VERTEX_COPY", "LARP_MACOS_RT_SPECIALIZE",
                                "LARP_MACOS_GI_PROBES", "LARP_SUBMIT_AHEAD", "LARP_CARRIERS", "LARP_MACOS_FOLIAGE_V2", "LARP_TEXTURE_AT_CACHE",
                                "LARP_PIXEL_WAVE_SKIP", "LARP_WATER_TAPS", "LARP_SUN_TILE_PACK", "LARP_MACOS_VIEW_SCAN", "LARP_MACOS_SPLIT_UNORM",
                                "LARP_MESH_DECLARED_PRUNE", "LARP_MACOS_MESH_PACK", "LARP_MACOS_MESH_DEPTH",
                                "LARP_MACOS_SAT_MUL", "LARP_MACOS_LATE_SRV", "LARP_MACOS_WAVE_PAIR", "LARP_MACOS_MASK32", "LARP_ONE_QUEUE", "LARP_HEAP_DIRECT", "LARP_OBJECT_DIRECT")
                ec_host.write_bytes(ec_host.read_bytes() + b" VODKA_BATCH_READBACKS LARP_MACOS_FOLIAGE LARP_MACOS_EC_RECORDS LARP_THIN_STEAL_SMALLEST=surplus "
                                   + " ".join(shader_flags).encode())
                with patch.object(t, "KERNELS", dll), patch.object(t.host_pressure, "wait_for_cooldown"), \
                        patch.object(t.host_pressure, "monitor"), patch.object(t.benchmark_clocks, "monitor"), \
                        patch("benchmark.Session.finish"), patch.dict(os.environ, dict.fromkeys(shader_flags, "1"), LARP_SHADER_PROFILES="*=wideloads",
                                                                      LARP_MACOS_INLINE_FG="1",
                                                                      LARP_MACOS_FOLIAGE="1", LARP_MACOS_EC_RECORDS="1",
                                                                      LARP_THIN_THREADS="6", LARP_THIN_STEAL_SMALLEST="surplus", LARP_DSTORAGE_WORKERS="8",
                                                                      LARP_INFLATE="libdeflate", LARP_MACOS_HITCH_REPLAY="history",
                                                                      VODKA_BATCH_READBACKS="1", LARP_BARRIER_PRUNE="1",
                                                                      LARP_MACOS_COMPOSITE="compact"):
                    with patch.dict(os.environ, LARP_MACOS_FOLIAGE="0"), self.assertRaisesRegex(ValueError, "requires LARP_MACOS_FOLIAGE"):
                        t.main(bench)
                    with patch.dict(os.environ, LARP_INFLATE="typo"), self.assertRaisesRegex(ValueError, "LARP_INFLATE"):
                        t.main(bench)
                    with patch.dict(os.environ, LARP_DSTORAGE_WORKERS="0"), self.assertRaisesRegex(ValueError, "LARP_DSTORAGE_WORKERS"):
                        t.main(bench)
                    for key in ("LARP_HEAP_COALESCE", "LARP_HEAP_GAP", "LARP_RT_FAST_TRACE",
                                "D3DM_SAMPLE_NAN_TO_ZERO", "D3DM_MIN_LOD_CLAMP", "D3DM_FLUSH_POS_INF_TO_NAN"):
                        with patch.dict(os.environ, {key: "typo"}):
                            self.assertRaisesRegex(ValueError, key, t.main, bench)
                    settings = dict(LARP_HEAP_COALESCE="1", LARP_HEAP_GAP="4096", LARP_RT_FAST_TRACE="all", LARP_MACOS_NATIVE_F16="color",
                                    D3DM_SAMPLE_NAN_TO_ZERO="0", D3DM_MIN_LOD_CLAMP="0", D3DM_FLUSH_POS_INF_TO_NAN="1")
                    with patch.dict(os.environ, LARP_HEAP_DIRECT="0", D3DM_BOUNDS_CHECK="0",
                                    D3DM_POSITION_INVARIANCE="0", **settings):
                        with self.assertRaisesRegex(ValueError, "isolated D3DMetal pipeline caches"):
                            t.main(bench)
                        ec_host.write_bytes(ec_host.read_bytes() + b" D3DM_SAMPLE_NAN_TO_ZERO D3DM_MIN_LOD_CLAMP D3DM_FLUSH_POS_INF_TO_NAN")
                        with patch("audio_follow.configure_play", autospec=True) as audio:
                            t.main(bench)
                            audio.assert_called_once()
                            self.assertIs(audio.call_args.args[0], run.call_args.kwargs["env"])
                        self.assertEqual({k: run.call_args.kwargs["env"][k] for k in settings}, settings)
                        self.assertNotIn("D3DM_BOUNDS_CHECK", run.call_args.kwargs["env"])
                        self.assertNotIn("D3DM_POSITION_INVARIANCE", run.call_args.kwargs["env"])
                    for chosen, metal4 in (({}, "0"), (dict(D3DM_MTL4="1"), "1"), (dict(D3DM_MTL4="typo"), "0"),
                                           (dict(LARP_MACOS_FSR4_INLINE="1"), "1"), (dict(LARP_MACOS_FSR4_INLINE="1", D3DM_MTL4="0"), "0")):
                        with self.subTest(chosen=chosen), patch.dict(os.environ, chosen):
                            t.main(bench)
                            self.assertEqual(run.call_args.kwargs["env"]["D3DM_MTL4"], metal4)
                            self.assertEqual(run.call_args.kwargs["env"].get("LARP_METALFX_FG_OUTPUT_REAL"),
                                             "1" if metal4 == "0" else None)
                    with patch.dict(os.environ, LARP_HEAP_DIRECT="parallel"):
                        with self.assertRaisesRegex(ValueError, "Rebuild for LARP_HEAP_DIRECT=parallel"):
                            t.main(bench)
                        ec_host.write_bytes(ec_host.read_bytes() + b" LARP_HEAP_DIRECT=parallel")
                        t.main(bench)
                        self.assertEqual(run.call_args.kwargs["env"]["LARP_HEAP_DIRECT"], "parallel")
                    series_s = [arg for arg in bench if arg not in ("--vsync", "--1440p", "--series-x")] + ["--series-s"]
                    with self.assertRaisesRegex(ValueError, "Series S Rush Hour"):
                        t.main(series_s)
                    ec_host.write_bytes(ec_host.read_bytes() + b" invalid Series S benchmark preset")
                    t.main(series_s)
                    self.assertIn("series-s", run.call_args.args[0])
                    preset = run.call_args.kwargs["env"]
                    self.assertNotIn("VODKA_PLAY_PRESET", preset)
                    self.assertEqual(preset["LARP_FRAME_PACING"], "0")
                    self.assertNotIn("LARP_VSYNC", preset)
                    self.assertNotIn("LARP_NO_TEARING", preset)
                    for key, expected in dict(LARP_RT="hardware", LARP_FRAME_RATE="0", LARP_FRAME_GENERATION="off",
                                              LARP_UPSCALER="dlss", LARP_UPSCALER_SCALE="0.66666667",
                                              LARP_RESOLUTION="1920x1080").items():
                        self.assertEqual(preset[key], expected)
                    self.assertNotIn("--card-budget", run.call_args.args[0])
                    self.assertNotIn("LARP_DRAW_SCALE", preset)
                    # Series S accepts FSR 4. A benchmark needs it named, story play also honors the F10 choice.
                    series_s_play = [arg for arg in series_s if arg not in ("--benchmark", "--rush-hour")]
                    with patch.dict(os.environ, VODKA_FSR4=""), patch.object(t.setup, "fsr4_settings",
                            return_value={"VODKA_FSR4": "full-rg"}) as scaler:
                        t.main(series_s)
                        scaler.assert_not_called()
                        self.assertNotIn("VODKA_FSR4", run.call_args.kwargs["env"])
                        t.main([*series_s, "--fsr4", "full-rg"])
                        scaler.assert_called_once_with("full-rg", None)
                        self.assertEqual(run.call_args.kwargs["env"]["VODKA_FSR4"], "full-rg")
                        self.assertEqual(run.call_args.kwargs["env"]["LARP_UPSCALER_SCALE"], "0.66666667")
                        t.main(series_s_play)
                        scaler.assert_called_with(None, None)
                        self.assertEqual(run.call_args.kwargs["env"]["VODKA_FSR4"], "full-rg")
                        t.main([*series_s_play, "--fsr4", "off"])
                        self.assertNotIn("VODKA_FSR4", run.call_args.kwargs["env"])
                    with patch.dict(os.environ, VODKA_FSR4="full-rg"), self.assertRaises(SystemExit):
                        t.main(series_s)
                    for ram, card, stream, mips in [("16", "8192", "2048", "96"), ("24", "12288", "3072", "192")]:
                        for launch_mode in [series_s, [a for a in series_s if a not in ("--benchmark", "--rush-hour")]]:
                            t.main([*launch_mode, "--ram-profile", ram, "--draw-distance", "70"])
                            flags = run.call_args.args[0]
                            self.assertEqual(flags[flags.index("--card-budget")+1], card)
                            self.assertEqual(flags[flags.index("--stream-budget")+1], stream)
                            preset = run.call_args.kwargs["env"]
                            self.assertEqual(preset["LARP_DRAW_SCALE"], "70%")
                            self.assertEqual(preset["LARP_KEPT_MIPS_MB"], mips)
                            self.assertNotIn("LARP_INFLATE_CACHE_MB", preset)
                            self.assertEqual(preset["LARP_FRAME_RATE"], "0")
                            self.assertEqual(preset["LARP_FRAME_GENERATION"], "off")
                            self.assertNotIn("LARP_VSYNC", preset)
                    t.main([*bench, "--framegen", "--no-vsync"])
                    self.assertNotIn("--card-budget", run.call_args.args[0])
                    self.assertNotIn("LARP_KEPT_MIPS_MB", run.call_args.kwargs["env"])
                x = run.call_args.kwargs["env"]
                self.assertEqual(x["LARP_SHADER_PROFILES"], "*=wideloads")
                self.assertEqual(x["LARP_THIN_THREADS"], "6")
                self.assertEqual(x["LARP_THIN_STEAL_SMALLEST"], "surplus")
                self.assertEqual(x["LARP_DSTORAGE_WORKERS"], "8")
                self.assertEqual(x["LARP_INFLATE"], "libdeflate")
                self.assertEqual(x["LARP_MACOS_HITCH_REPLAY"], "history")
                for key in (*shader_flags, "LARP_MACOS_FOLIAGE", "LARP_MACOS_EC_RECORDS", "VODKA_BATCH_READBACKS", "LARP_BARRIER_PRUNE"):
                    self.assertEqual(x[key], "1")
                self.assertNotIn("LARP_VSYNC", x)
                self.assertNotIn("LARP_NO_TEARING", x)
                self.assertEqual(x["LARP_MACOS_PACING"], "refresh")
                self.assertEqual(x["LARP_MACOS_INLINE_FG"], "1")
                self.assertEqual(x["LARP_MACOS_COMPOSITE"], "compact")
                self.assertTrue(x["WINEPREFIX"].endswith("crossarch-ec-x1080/prefix"))
                self.assertEqual(x["LARP_MACOS_ROUTE"], "rush-hour")
                self.assertNotEqual(x["LARP_DATA_DIR"], env["LARP_DATA_DIR"])
                self.assertEqual(x["LARP_RESOLUTION"], "2304x1440")
                self.assertEqual(x["LARP_UPSCALER_SCALE"], "1.0")
                self.assertEqual(x["LARP_FRAME_GENERATOR"], "dlss")
                self.assertEqual(x["LARP_FRAME_GENERATION"], "2x")
                self.assertEqual(x["LARP_MVFG_FALLBACK"], "0")
                self.assertEqual(x["VODKA_PROFILE"], "release")
                self.assertEqual((Path(x["VODKA_COMPARE_BIN"])/"vodka.exe").read_bytes(), ec_host.read_bytes())
                self.assertEqual(x["LARP_RT"], "hardware")
                self.assertEqual(x["LARP_FRAME_PACING"], "0")
                self.assertEqual(x["LARP_FRAME_RATE"], "30")
            history = self.root/"past session"/"pipelines"
            history.mkdir(parents=True)
            (history/"drawn-pipelines.txt").write_text("a"*32)
            args = ["crossarch", "--wine", "arm", "--play", "--draw-history", str(history)]
            with self.assertRaisesRegex(ValueError, "Rebuild"):
                t.main(args)
            binary.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR LARP_MACOS_DRAW_HISTORY")
            probed = {}
            probe.side_effect = lambda env: probed.update(env) or "passed"
            t.main(args)
            env = run.call_args.kwargs["env"]
            self.assertEqual(env["LARP_MACOS_DRAW_HISTORY"], "Z:" + str(history.resolve()).replace("/", "\\"))
            self.assertNotIn("LARP_MACOS_DRAW_HISTORY", probed)
            self.assertEqual(len(list(play.glob("play-*.log"))), 10)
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
            self.assertEqual(warm.args[0], ["sh", "tools/macos/vodka.sh", "prewarm", str(game.parent), "--console", "series-s"])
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
            for flags, budget, size, scale in [
                (["--low-memory"], ["--card-budget", "8192", "--stream-budget", "2048"], "1920x1080", "0.66666667"),
                (["--no-framegen", "--output", "qhd"], [], "2560x1440", "0.5"),
            ]:
                run.reset_mock()
                audio = dict(LARP_XMA_SIMD="0", LARP_DSP_SIMD="0", LARP_AUDIO_ASYNC="0")
                with patch.dict(os.environ, audio):
                    t.main([*args, *flags])
                warm, launch = run.call_args_list
                self.assertEqual(launch.args[0][2:], ["run", "--console", "series-s", str(game),
                                                      *budget, "--execute", "--", "-skipToIIS"])
                for step in (warm, launch):
                    config = step.kwargs["env"]
                    self.assertEqual(config["VODKA_PLAY_PRESET"], "low-memory" if budget else "standard")
                    self.assertNotIn("LARP_FRAME_PACING", config)
                    self.assertEqual(config.get("LARP_KEPT_MIPS_MB"), "96" if budget else None)
                    self.assertEqual(config["LARP_FRAME_GENERATION"], "off")
                    self.assertEqual(config["LARP_RESOLUTION"], size)
                    self.assertEqual(config["LARP_UPSCALER_SCALE"], scale)
                    self.assertEqual(config["LARP_RT"], "hardware")
                    self.assertEqual({k: config[k] for k in audio}, audio)
                for key in audio:
                    self.assertNotIn(key, probed)
            run.reset_mock()
            run.side_effect = subprocess.CalledProcessError(1, "prewarm")
            with self.assertRaises(subprocess.CalledProcessError):
                t.main(args)
            self.assertEqual(run.call_count, 1)
            self.assertEqual(run.call_args.args[0][2], "prewarm")

    def play_env(self, *args):
        """Return the title's environment for one interactive launch."""
        binary, dll = self.root/"play.exe", self.root/"play.dll"
        binary.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC"
                           + (t.EC_MARKER if "--arm64ec" in args else b""))
        binary.chmod(0o755)
        dll.write_bytes(b"native")
        saved = json.dumps({"game": str(self.root/"game")})
        self.config.write_text(saved)
        with patch.multiple(t, BINARY=binary, EC_HOST=binary, KERNELS=dll), patch("builtins.print"), \
                patch.object(t, "resolve_runtime", return_value=(self.wine, self.lib, "4.0b4")), \
                patch.object(t.setup, "runtime", return_value=self.wine), \
                patch.object(t.setup, "resolve_game", return_value=self.root/"game"), \
                patch.object(t.setup, "digest", return_value="digest"), \
                patch.object(t.setup, "compiler", return_value=self.root/"fxc"), \
                patch.object(t.setup, "fsr4_settings", return_value={}), \
                patch("audio_follow.configure_play"), patch.object(t, "probe", return_value="passed"), \
                patch.dict(os.environ, {"VODKA_FSR4": "off"}), patch.object(t.subprocess, "run") as run:
            t.main([*args, "--play"])
        self.assertEqual(self.config.read_text(), saved)
        return run.call_args.kwargs["env"]

    def test_custom_output_defaults_to_native_and_uncapped_in_every_preset(self):
        for preset in ([], ["--series-s", "--arm64ec"], ["--series-x", "--arm64ec"]):
            for size in ("3440x1440", "1080x1920", "1920x1080"):
                with self.subTest(preset=preset, size=size):
                    env = self.play_env("crossarch", *preset, "--output", size)
                    self.assertEqual(env["LARP_RESOLUTION"], size)
                    self.assertEqual(env["LARP_UPSCALER_SCALE"], "1.0")
                    self.assertEqual(env["LARP_FRAME_RATE"], "0")
                    self.assertEqual(env["LARP_FRAME_GENERATION"], "off" if preset else "2x")
                    self.assertEqual(env["VODKA_PLAY_PRESET"], "standard")
                    self.assertNotIn("LARP_VSYNC", env)
            env = self.play_env("crossarch", *preset, "--output", "3440x1440", "--render-scale", "0.5",
                                "--fps", "144", "--vsync")
            self.assertEqual((env["LARP_UPSCALER_SCALE"], env["LARP_FRAME_RATE"], env["LARP_VSYNC"]),
                             ("0.5", "144", "1"))

    def test_named_outputs_keep_their_scale_unless_overridden(self):
        for output, size, scale in (("720p", "1280x720", "1.0"), ("1080p", "1920x1080", "0.66666667"),
                                    ("qhd", "2560x1440", "0.5"), ("4k", "3840x2160", "0.33333334")):
            for preset in ([], ["--series-s", "--arm64ec"], ["--series-x", "--arm64ec"]):
                with self.subTest(output=output, preset=preset):
                    env = self.play_env("crossarch", *preset, "--output", output)
                    self.assertEqual(env["LARP_RESOLUTION"], size)
                    self.assertEqual(env["LARP_UPSCALER_SCALE"], "1.0" if "--series-x" in preset else scale)
                    env = self.play_env("crossarch", *preset, "--output", output, "--render-scale", "0.77")
                    self.assertEqual((env["LARP_RESOLUTION"], env["LARP_UPSCALER_SCALE"]), (size, "0.77"))

    def test_auto_output_uses_native_display_or_reports_an_error(self):
        with patch.object(t.setup, "native_display_size", return_value=(3024, 1964)):
            env = self.play_env("crossarch", "--output", "auto")
        self.assertEqual((env["LARP_RESOLUTION"], env["LARP_UPSCALER_SCALE"]), ("3024x1964", "1.0"))
        with patch.object(t.setup, "native_display_size", side_effect=ValueError("Cannot read the main display size")), \
                self.assertRaisesRegex(ValueError, "main display"):
            self.play_env("crossarch", "--output", "auto")

    def test_rosetta_and_low_memory_play_support_custom_displays(self):
        self.assertEqual(self.play_env("rosetta")["LARP_FRAME_RATE"], "0")
        for mode in (["rosetta"], ["crossarch", "--low-memory"]):
            env = self.play_env(*mode, "--fps", "97", "--output", "2732x2048", "--render-scale", "0.75")
            self.assertEqual((env["LARP_FRAME_RATE"], env["LARP_RESOLUTION"], env["LARP_UPSCALER_SCALE"]),
                             ("97", "2732x2048", "0.75"))

    def test_custom_display_switches_stay_out_of_measurements_and_probes(self):
        benchmark = ["--play", "--benchmark", "--thread-qos", "--arm64ec"]
        with patch("sys.stderr"), patch.object(t, "resolve_runtime") as resolve:
            for mode in ([*benchmark, "--series-x", "--vsync"], [*benchmark, "--rush-hour", "--series-s"], ["--run", "pair"], ["--check"], ["--probe"]):
                for flags in (["--output", "3440x1440"], ["--output", "1920x1080"], ["--output", "auto"],
                              ["--render-scale", "native"], ["--fps", "uncapped"], ["--fps", "144"]):
                    with self.subTest(mode=mode, flags=flags), self.assertRaises(SystemExit):
                        t.main(["crossarch", "--output", "1080p", *mode, *flags])
            for fps in ("uncapped", "144"):
                with self.assertRaises(SystemExit):
                    t.main(["crossarch", *benchmark, "--rush-hour", "--series-x", "--vsync", "--fps", fps])
            resolve.assert_not_called()

    def test_series_x_rush_hour_takes_any_output_size(self):
        class Reached(Exception):
            pass
        with patch.object(t, "KERNELS", Path(__file__)), patch.object(t, "resolve_runtime", side_effect=Reached):
            for flags in (["--output", "3440x1440"], ["--output", "4k", "--render-scale", "0.5"], ["--output", "5120x1440", "--framegen"]):
                with self.subTest(flags=flags), self.assertRaises(Reached):
                    t.main(["crossarch", "--output", "1080p", "--play", "--benchmark", "--thread-qos", "--arm64ec",
                            "--rush-hour", "--series-x", "--vsync", *flags])

    def test_prewarm_requires_play(self):
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for mode in [["--check"], ["--run", "pair"], ["--probe"], []]:
                with self.assertRaises(SystemExit):
                    t.main(["crossarch", "--prewarm", *mode])
            probe.assert_not_called()

    def test_rush_hour_requires_fixed_benchmark_preset(self):
        args = ["crossarch", "--play", "--thread-qos", "--output", "1080p", "--vsync",
                "--arm64ec", "--series-x", "--rush-hour"]
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for extra in [[], ["--benchmark", "--seconds", "10"], ["--benchmark", "--record", "run"]]:
                with self.assertRaises(SystemExit):
                    t.main([*args, *extra])
            probe.assert_not_called()

    def test_memory_profiles_use_installed_ram_and_require_series_s(self):
        for size, tier in ((16, "16"), (18, "16"), (24, "24"), (32, "full"), (48, "full")):
            with patch.object(os, "sysconf", side_effect={"SC_PHYS_PAGES": size << 16, "SC_PAGE_SIZE": 16384}.__getitem__):
                self.assertEqual(t.series_s_memory("auto"), t.series_s_memory(tier))
        with patch("sys.stderr"), self.assertRaises(SystemExit):
            t.main(["crossarch", "--play", "--output", "1080p", "--series-x", "--ram-profile", "16"])

    def test_series_s_controls_stay_out_of_benchmarks_and_series_x(self):
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for flags in (["--low-memory"], ["--no-framegen"], ["--output", "qhd"]):
                for mode in (["--play", "--series-x"], ["--play", "--benchmark", "--rush-hour",
                                                          "--series-s", "--thread-qos", "--arm64ec"]):
                    if flags[0] == "--output" and "--benchmark" not in mode:
                        continue  # Interactive Series X accepts every output size.
                    if flags[0] == "--no-framegen" and "--benchmark" not in mode:
                        continue  # It generates frames by default, so it can turn them off.
                    with self.assertRaises(SystemExit):
                        t.main(["crossarch", "--output", "1080p", *mode, *flags])
            probe.assert_not_called()

    def test_display_options_cannot_override_a_benchmark_or_comparison(self):
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for flags in (["--fps", "40"], ["--borderless"]):
                for mode in (["--run", "pair"], ["--play", "--benchmark", "--rush-hour",
                                                   "--series-x", "--thread-qos", "--vsync", "--arm64ec"]):
                    with self.assertRaises(SystemExit):
                        t.main(["crossarch", "--output", "1080p", *mode, *flags])
            probe.assert_not_called()

    def test_series_x_options_do_not_change_ordinary_replays_or_series_s(self):
        with patch("sys.stderr"), patch.object(t, "probe") as probe:
            for flag in ("--1440p", "--framegen", "--no-vsync"):
                for mode in (["--play"], ["--run", "pair", "--series-x"],
                             ["--play", "--arm64ec", "--series-x", "--vsync", "--thread-qos", "--benchmark"]):
                    with self.assertRaises(SystemExit):
                        t.main(["crossarch", "--output", "1080p", *mode, flag])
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
