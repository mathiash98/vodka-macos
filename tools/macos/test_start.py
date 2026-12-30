"""Run the real entry points against fake setup and translator scripts."""
import json
import fcntl
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


@unittest.skipUnless(sys.platform == "darwin", "Apple silicon launcher")
class Start(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        home = Path(tmp.name)
        self.root = home/"VODKA checkout"
        tools = self.root/"tools/macos"
        tools.mkdir(parents=True)
        self.env = dict(HOME=str(home), PATH="/usr/bin:/bin:/usr/sbin:/sbin")
        for name in ("Start VODKA.command", "start-macos.sh"):
            shutil.copy2(Path(__file__).resolve().parents[2]/name, self.root/name)
        shutil.copy2(Path(__file__).with_name("play.py"), tools)
        for name in ("setup.py", "translator.py", "audio_follow.py", "redstone_setup.py"):
            (tools/name).write_text("import sys,json; print(json.dumps([%r, *sys.argv[1:]]))" % name)
        self.pref = self.root/".cache/default-runtime"
        self.pref.parent.mkdir()
        self.pref.write_text("crossarch\n")
        self.config = home/".cache/vodka-macos/launcher.json"
        self.config.parent.mkdir(parents=True)
        self.config.write_text("{}")
        self.binary = self.root/"target/x86_64-pc-windows-gnullvm/macdev/vodka.exe"
        self.binary.parent.mkdir(parents=True)
        self.binary.touch(mode=0o755)
        stub = home/".cargo/bin/ps"
        stub.parent.mkdir(parents=True)
        stub.write_text('#!/bin/sh\necho "$FAKE_PROCESS"\n')
        stub.chmod(0o755)
        version = stub.with_name("sw_vers")
        version.write_text('#!/bin/sh\necho "${FAKE_VERSION:-27.2.1}"\n')
        version.chmod(0o755)

    def invoke(self, *args, entry="start-macos.sh", **env):
        return subprocess.run([self.root/entry, *args], cwd=self.root.parent, env={**self.env, **env},
                              stdin=subprocess.DEVNULL, text=True, capture_output=True)

    def options(self, *args, **kwargs):
        result = self.invoke(*args, **kwargs)
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout.splitlines()[-1])

    def test_setup_audio_does_not_launch_a_game_or_replace_an_active_driver(self):
        self.assertEqual(self.options("--setup-audio"), ["audio_follow.py", "--install"])
        self.assertEqual(self.invoke("--setup-audio", FAKE_PROCESS="/a/vodka.exe").returncode, 1)

    def test_finder_and_shell_share_the_full_preset(self):
        expected = ["translator.py", "crossarch", "--thread-qos", "--output", "1080p",
                    "--play", "--arm64ec", "--auto-redstone", "--prewarm"]
        self.assertEqual(self.options(), expected)
        self.assertEqual(self.options(entry="Start VODKA.command"), expected)
        self.assertEqual(self.options("--play"), expected)
        self.assertEqual(self.options("--play", "--no-vsync"), expected)
        self.assertEqual(self.options("--play", "--vsync"), expected[:5] + ["--vsync"] + expected[5:])
        self.assertEqual(self.options("--play", "--4k"), expected[:4] + ["4k", "--play", "--arm64ec", "--auto-redstone"])

    def test_selective_skips_only_full_prewarm_and_keeps_the_launch_guard(self):
        full = self.options("--play")
        self.assertEqual(self.options("--play", "--selective"), full[:-1])
        self.assertEqual(self.options("--play", "--selective", "--fsr4", "off"), full[:-1])
        self.assertEqual(self.invoke("--play", "--selective", FAKE_PROCESS="/a/vodka.exe").returncode, 1)
        self.assertEqual(self.invoke("--play", "--selective", "--4k").returncode, 2)

    def test_auto_selects_crossarch_on_supported_macs_even_before_download(self):
        self.pref.unlink()
        self.assertEqual(self.options(), self.options("--play"))
        expected = self.options("--play")
        self.assertEqual(self.options(VODKA_ARM_WINE="/my Wine.app"), expected)
        loader = self.root/"target/macos/MetalSharp-Wine.app/Contents/MacOS/wine"
        loader.parent.mkdir(parents=True)
        loader.touch(mode=0o755)
        self.assertEqual(self.options(), expected)
        self.assertEqual(self.options(entry="Start VODKA.command"), expected)
        self.assertEqual(self.options(FAKE_VERSION="26.5"), ["setup.py"])
        self.assertEqual(self.options("--quick-start"), ["setup.py", "--quick-start"])
        self.pref.write_text("rosetta\n")
        self.assertEqual(self.options(), ["setup.py"])
        self.assertEqual(self.options("--play"), expected)

    def test_first_run_sets_up_missing_configuration_before_play(self):
        self.pref.unlink()
        self.config.unlink()
        loader = self.root/"MetalSharp-Wine.app/Contents/MacOS/wine"
        loader.parent.mkdir(parents=True)
        loader.touch(mode=0o755)
        self.assertEqual(self.options(FAKE_VERSION="26.5"), ["setup.py"])
        result = self.invoke(entry="Start VODKA.command")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("[")]
        self.assertEqual(calls[0], ["setup.py", "--setup-crossarch", "--if-needed", "--arm64ec"])
        self.assertEqual(calls[1], ["redstone_setup.py", "--if-needed"])
        self.assertEqual(calls[2][:2], ["translator.py", "crossarch"])

    def test_play_sets_up_only_what_it_uses(self):
        def prepared(*args, **env):
            result = self.invoke(*args, **env)
            self.assertEqual(result.returncode, 0, result.stderr)
            calls = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("[")]
            return next((c[2:] for c in calls if c[0] == "redstone_setup.py"), None), calls[-1]
        for args, setup, frames in [
                (["--play"], [], "--auto-redstone"), (["--play", "--series-x"], [], "--auto-redstone"),
                (["--play", "--series-x", "--fsr4", "off"], ["--no-fsr4"], "--auto-redstone"),
                (["--play", "--redstone3x"], [], "--redstone3x"),
                (["--play", "--redstone4x"], [], "--redstone4x"),
                (["--play", "--retina-display"], [], "--auto-redstone"),
                (["--play", "--series-x", "--no-framegen", "--retina-display"], [], "--no-framegen"),
                (["--play", "--series-x", "--framegen", "--fsr4", "off", "--retina-display"], ["--no-fsr4"], "--framegen"),
                (["--play", "--series-s"], ["--no-redstone"], None), (["--play", "--no-framegen"], ["--no-redstone"], "--no-framegen"),
                (["--play", "--series-x", "--no-framegen"], ["--no-redstone"], "--no-framegen"),
                (["--play", "--series-x", "--framegen", "--fsr4", "off"], None, "--framegen"),
                (["--benchmark", "--rush-hour"], None, None), (["--benchmark", "--rush-hour", "--redstone"], ["--no-fsr4"], "--redstone"),
                (["--benchmark", "--rush-hour", "--series-s", "--fsr4", "full-rg"], ["--no-redstone"], None)]:
            with self.subTest(args=args):
                got, launch = prepared(*args)
                self.assertEqual(got, setup)
                self.assertEqual([a for a in launch if "redstone" in a or "framegen" in a], [frames] if frames else [])
        self.assertIsNone(prepared("--play", LARP_MACOS_FSR4_INLINE="1")[0])
        for flags in (["--framegen"], ["--redstone"]):
            self.assertEqual(self.invoke("--play", "--series-x", "--no-framegen", *flags).returncode, 2)
        # A failed setup leaves the game to MetalFX.
        (self.root/"tools/macos/redstone_setup.py").write_text("raise SystemExit(1)")
        self.assertEqual(self.options("--play")[0], "translator.py")

    def test_benchmark_is_isolated_from_play_and_uses_series_x(self):
        route = ["translator.py", "crossarch", "--thread-qos", "--output", "1080p",
                 "--vsync", "--play", "--arm64ec", "--series-x", "--benchmark"]
        self.assertEqual(self.options("--benchmark"), route)
        self.assertEqual(self.options("--benchmark", "--rush-hour", "--series-s"),
                         [arg for arg in route if arg not in ("--vsync", "--series-x")] + ["--rush-hour", "--series-s"])
        opts = ["--name", "road", "--record", "drive", "--seconds", "36"]
        self.assertEqual(self.options("--benchmark", *opts), route + opts)
        self.assertEqual(self.invoke("--benchmark", FAKE_PROCESS="/a/vodka.exe").returncode, 1)
        self.assertEqual(self.invoke("--benchmark", FAKE_VERSION="26.5").returncode, 1)

    def test_uncapped_series_s_play_and_profile(self):
        for mode in (["--play"], ["--benchmark", "--rush-hour"]):
            opts = self.options(*mode, "--series-s", "--ram-profile", "16", "--draw-distance", "70")
            self.assertEqual(opts[opts.index("--draw-distance") + 1], "70")
            self.assertIn("--series-s", opts)
            self.assertNotIn("--vsync", opts)
            self.assertNotIn("--series-x", opts)
            self.assertEqual(opts[opts.index("--ram-profile") + 1], "16")
            self.assertEqual(opts[opts.index("--output") + 1], "1080p")
        for conflict in (["--series-x"], ["--4k"], ["--framegen"],
                         ["--low-memory"], ["--ram-profile", "unknown"], ["--draw-distance", "0"]):
            self.assertEqual(self.invoke("--play", "--series-s", *conflict).returncode, 2)
        self.assertEqual(self.invoke("--play", "--ram-profile", "16").returncode, 2)

    def test_series_s_memory_and_output_controls(self):
        opts = self.options("--play", "--low-memory", "--selective")
        self.assertIn("--low-memory", opts)
        self.assertNotIn("--prewarm", opts)
        opts = self.options("--play", "--qhd", "--no-framegen")
        self.assertIn("--no-framegen", opts)
        self.assertEqual(opts[opts.index("--output") + 1], "qhd")
        for flags in (["--series-x", "--low-memory"], ["--no-framegen", "--probe"]):
            self.assertEqual(self.invoke("--play", *flags).returncode, 2)

    def test_play_display_overrides(self):
        for series in ([], ["--series-x"]):
            opts = self.options("--play", "--borderless", *series, "--fps", "40")
            self.assertIn("--borderless", opts)
            self.assertEqual(opts[opts.index("--fps") + 1], "40")
            self.assertIn("--prewarm", opts)
        for flags in (["--fps"], ["--fps", "1001"], ["--fps", "30", "--check"], ["--probe", "--borderless"]):
            self.assertEqual(self.invoke("--play", *flags).returncode, 2)

    def test_custom_output_scale_and_fps_reach_every_play_preset(self):
        for series in ([], ["--series-s"], ["--series-x"]):
            for size in ("3440x1440", "1080x1920", "auto", "720p", "1080p", "qhd", "4k"):
                opts = self.options("--play", *series, "--output", size)
                self.assertEqual(opts[opts.index("--output") + 1], size)
                self.assertEqual(opts.count("--output"), 1)
                self.assertNotIn("--render-scale", opts)
                self.assertNotIn("--fps", opts)
                self.assertNotIn("--vsync", opts)
            for scale in ("native", "1", "1.0", "0.33", "0.5", "0.66666667"):
                opts = self.options("--play", *series, "--output", "5120x1440", "--render-scale", scale)
                self.assertEqual(opts[opts.index("--render-scale") + 1], scale)
            for value, cap in (("uncapped", "0"), ("0", "0"), ("1", "1"), ("144", "144"), ("1000", "1000")):
                opts = self.options("--play", *series, "--fps", value)
                self.assertEqual(opts[opts.index("--fps") + 1], cap)
                self.assertNotIn("--vsync", opts)
                self.assertIn("--vsync", self.options("--play", *series, "--fps", value, "--vsync"))
                self.assertNotIn("--vsync", self.options("--play", *series, "--fps", value, "--no-vsync"))

    def test_invalid_play_values_and_conflicts_stop_before_setup(self):
        for flags in (["--output"], ["--output", ""], ["--output", "1080"], ["--output", "0x1080"],
                      ["--output", "1920x"], ["--output", "x1080"], ["--output", "1920x1080x2"],
                      ["--output", "1920X1080"], ["--output", "-1920x1080"], ["--output", "16385x1080"],
                      ["--output", "999999999999x1080"], ["--output", "1440p"],
                      ["--render-scale"], ["--render-scale", "0.32"], ["--render-scale", "0.3"],
                      ["--render-scale", "1.1"], ["--render-scale", "0."], ["--render-scale", "67%"],
                      ["--render-scale", "nan"], ["--fps", ""], ["--fps", "-1"], ["--fps", "59.94"],
                      ["--fps", "off"], ["--output", "3440x1440", "--4k"], ["--qhd", "--output", "1080p"],
                      ["--series-x", "--1440p", "--output", "3440x1440"],
                      ["--output", "5120x2880"], ["--output", "639x1080"], ["--output", "640x4321"], ["--check", "--output", "auto"],
                      ["--probe", "--render-scale", "native"], ["--check", "--vsync"]):
            with self.subTest(flags=flags):
                result = self.invoke("--play", *flags)
                self.assertEqual(result.returncode, 2)
                self.assertTrue(result.stderr.strip())
                self.assertNotIn("setup.py", result.stdout)

    def test_benchmarks_reject_custom_play_switches_before_setup(self):
        for mode in ([], ["--rush-hour"], ["--rush-hour", "--series-s"]):
            for flags in (["--output", "3440x1440"], ["--output=auto"], ["--render-scale", "native"],
                          ["--fps", "uncapped"], ["--fps=60"]):
                # Only the Series X Rush Hour run can choose its size.
                if mode == ["--rush-hour"] and not flags[0].startswith("--fps"):
                    continue
                with self.subTest(mode=mode, flags=flags):
                    result = self.invoke("--benchmark", *mode, *flags)
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(flags[0].split("=")[0], result.stderr)
                    self.assertNotIn("setup.py", result.stdout)

    def test_native_series_x_is_explicit(self):
        self.assertEqual(self.options("--play", "--series-x"), [
            "translator.py", "crossarch", "--thread-qos", "--output", "1080p",
            "--play", "--arm64ec", "--series-x", "--auto-redstone", "--prewarm"])
        self.assertNotIn("--prewarm", self.options("--play", "--series-x", "--selective"))
        self.assertIn("--mvfg", self.options("--play", "--series-x", "--mvfg"))
        self.assertIn("--series-x", self.options("--play", "--series-x", "--fsr4", "full-rg"))
        for flags in (("--4k",), ("--check",), ("--mvfg", "--framegen")):
            result = self.invoke("--play", "--series-x", *flags)
            self.assertEqual(result.returncode, 2)
            self.assertNotIn("setup.py", result.stdout)

    def test_help_checks_and_unsupported_macos_skip_setup(self):
        for args in (["--help"], ["--play", "--help"]):
            help_text = self.invoke(*args)
            self.assertEqual(help_text.returncode, 0)
            self.assertIn("--setup-crossarch", help_text.stdout)
            for option in ("--output auto|720p|1080p|qhd|4k|WIDTHxHEIGHT", "--render-scale native|0.33..1",
                           "--fps uncapped|0|1..1000"):
                self.assertIn(option, help_text.stdout)
            self.assertNotIn("setup.py", help_text.stdout)
        for flag in ("--check", "--probe"):
            result = self.invoke("--play", flag)
            self.assertEqual(result.returncode, 0)
            self.assertNotIn("setup.py", result.stdout)
            self.assertEqual(self.invoke("--play", "--arm64ec", flag).returncode, 2)
        result = self.invoke("--play", FAKE_VERSION="26.5")
        self.assertEqual(result.returncode, 1)
        self.assertIn("--quick-start", result.stderr)
        self.assertNotIn("setup.py", result.stdout)

    def test_native_setup_and_play_use_the_same_flag(self):
        result = self.invoke("--play", "--arm64ec", "--selective")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("[")]
        self.assertEqual(calls[0], ["setup.py", "--setup-crossarch", "--if-needed", "--arm64ec"])
        self.assertEqual(calls[-1], self.options("--play", "--selective"))
        self.assertIn("--arm64ec", calls[-1])
        result = self.invoke("--play", "--no-arm64ec")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("[")]
        self.assertEqual(calls[0][-1], "--no-arm64ec")
        self.assertEqual(calls[-1], [a for a in self.options("--play") if a != "--arm64ec"])
        self.assertEqual(self.invoke("--play", "--no-arm64ec", "--arm64ec").returncode, 2)

    def test_parallel_launch_and_failed_setup_never_start_game(self):
        with (self.config.parent / "play.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            result = self.invoke(entry="Start VODKA.command")
            self.assertEqual(result.returncode, 1)
            self.assertIn("No second launch", result.stderr)
            self.assertNotIn("setup.py", result.stdout)
        (self.root / "tools/macos/setup.py").write_text("raise SystemExit(7)")
        result = self.invoke("--play")
        self.assertEqual(result.returncode, 7)
        self.assertNotIn("translator.py", result.stdout)

    def test_fsr4_preserves_play_preset_and_source_path(self):
        script = self.root/"tools/macos/translator.py"
        script.write_text("import os,sys,json\nprint(json.dumps([os.environ['VODKA_FSR4'], "
                          "os.environ['VODKA_FSR4_SRC'], *sys.argv[1:]]))")
        self.assertEqual(self.options("--play", "--fsr4", "full-rg", "--fsr4-src", "/a b/source"),
                         ["full-rg", "/a b/source", "crossarch", "--thread-qos", "--output", "1080p",
                          "--play", "--arm64ec", "--auto-redstone", "--prewarm"])
        self.assertEqual(self.invoke("--play", "--fsr4").returncode, 2)
        self.assertEqual(self.invoke("--play", "--fsr4", "invalid").returncode, 2)

    def test_explicit_options_and_custom_profiles_keep_their_route(self):
        self.assertEqual(self.options("--setup"), ["setup.py", "--setup"])
        self.assertEqual(self.options("--compare-runtime", "rosetta", "--check"),
                         ["translator.py", "rosetta", "--check"])
        for var in ("VODKA_GAME", "LARP_DATA_DIR", "LARP_MACOS_HOME", "WINE", "VODKA_GPTK_LIB"):
            self.assertEqual(self.options(**{var: "custom"}), ["setup.py"])
        self.pref.unlink()
        self.assertEqual(self.options(), self.options("--play"))

    def test_guard_includes_prewarm_but_allows_inspection(self):
        for process in ("/a/vodka.exe", "vodka.exe prepare-shaders --pipelines",
                        "/bin/Python -B /a/tools/macos/translator.py crossarch --play"):
            result = self.invoke(FAKE_PROCESS=process)
            self.assertEqual(result.returncode, 1)
            self.assertIn("No second launch", result.stderr)
        for mode in ("--check", "--probe"):
            args = self.options("--play", mode, FAKE_PROCESS="/a/vodka.exe")
            self.assertEqual(args[-1], mode)
            self.assertNotIn("--prewarm", args)
            self.assertNotIn("--arm64ec", args)
            self.assertNotIn("--play", args)
        self.assertEqual(self.invoke("--play", "--unknown").returncode, 2)
