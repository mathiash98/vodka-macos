"""Check private audio driver activation without running Wine or opening a device."""
from pathlib import Path
import os
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import audio_follow as audio


class AudioFollow(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name) / "private home"
        self.home.mkdir()
        self.driver = self.home / "winevodkaaudio.so"
        self.driver.touch()
        self.probe = self.home / "audio-probe.exe"
        self.probe.touch()
        self.original = dict(VODKA_COMPARE_TRANSLATOR="crossarch", WINEPREFIX=str(self.home / "prefix"))
        self.env = self.original.copy()
        for name, path in (("DRIVER", self.driver), ("PROBE", self.probe), ("OUTPUT", self.home)):
            change = patch.object(audio, name, path)
            change.start()
            self.addCleanup(change.stop)

    @patch("audio_follow.enable")
    def test_install_is_remembered_for_play_and_can_be_disabled(self, enable):
        with patch.dict(os.environ, {}, clear=True):
            audio.configure_play(self.env, self.home, Path("wine"))
            enable.assert_not_called()
            marker = self.home / "enabled"
            marker.write_text(audio.signature())
            audio.configure_play(self.env, self.home, Path("wine"))
            enable.assert_called_once_with(self.env, self.home, Path("wine"))
            enable.reset_mock()
            os.environ["LARP_MACOS_AUDIO_FOLLOW_DEFAULT"] = "0"
            audio.configure_play(self.env, self.home, Path("wine"))
            enable.assert_not_called()

    @patch("audio_follow.sys.stdin.isatty", return_value=True)
    @patch("audio_follow.build_pinned")
    @patch("audio_follow.enable")
    def test_default_setup_probes_once_and_reuses_verified_install(self, enable, build, tty):
        with patch.dict(os.environ, {}, clear=True):
            wine = Path("wine")
            for _ in range(2):
                audio.setup_default(wine, Path("lib"))
            build.assert_called_once_with(wine, None)
            enable.assert_called_once()
            self.assertEqual((self.home / "enabled").read_text().strip(), audio.signature())
            audio.configure_play(self.env, self.home, wine)
            self.assertEqual(enable.call_count, 2)

    @patch("audio_follow.sys.stdin.isatty", return_value=False)
    @patch("audio_follow.install", side_effect=SystemExit("declined"))
    def test_no_prompts_on_opt_out_headless_or_after_decline(self, install, tty):
        with patch.dict(os.environ, {}, clear=True):
            audio.setup_default(None, None)
            self.assertFalse((self.home / "declined").exists())
            tty.return_value = True
            with patch.dict(os.environ, LARP_MACOS_AUDIO_FOLLOW_DEFAULT="0"):
                audio.setup_default(None, None)
            install.assert_not_called()
            for _ in range(2):
                audio.setup_default(None, None)
            install.assert_called_once()
            self.assertTrue((self.home / "declined").is_file())

    @patch("audio_follow.sys.stdin.isatty", return_value=True)
    @patch("audio_follow.build_pinned")
    @patch("audio_follow.enable", side_effect=ValueError("probe failed"))
    def test_failed_setup_does_not_mark_driver_ready(self, enable, build, tty):
        with patch.dict(os.environ, {}, clear=True):
            audio.setup_default(Path("wine"), Path("lib"))
            self.assertFalse((self.home / "enabled").exists())
            self.assertFalse((self.home / "declined").exists())

    @patch("audio_follow.enable", side_effect=ValueError("device unavailable"))
    def test_auto_falls_back_but_explicit_activation_reports_error(self, enable):
        with patch.dict(os.environ, {}, clear=True):
            (self.home / "enabled").write_text(audio.signature())
            audio.configure_play(self.env, self.home, Path("wine"))
            enable.assert_called_once()
            self.assertEqual(self.env, self.original)
            self.driver.write_bytes(b"changed")
            audio.configure_play(self.env, self.home, Path("wine"))
            enable.assert_called_once()
            os.environ["LARP_MACOS_AUDIO_FOLLOW_DEFAULT"] = "1"
            with self.assertRaisesRegex(ValueError, "device unavailable"):
                audio.configure_play(self.env, self.home, Path("wine"))

    @patch("audio_follow.runtime")
    @patch("audio_follow.shutil.which", return_value="gcc")
    @patch("audio_follow.subprocess.run")
    def test_refuses_wrong_source_archive_before_extraction(self, run, which, runtime):
        (self.home / "widl").touch(mode=0o755)
        with self.assertRaisesRegex(ValueError, "incompatible MetalSharp"):
            audio.build_pinned(self.home / "wine", self.probe)
        run.assert_not_called()

    @patch("audio_follow.runtime")
    @patch("audio_follow.subprocess.run")
    def test_private_prefix_only_after_verified_activation(self, run, runtime):
        run.return_value = subprocess.CompletedProcess([], 0, stdout=(
            f"{audio.READY}\nVODKA audio probe passed (48000 Hz, 2 channels)\n"))
        audio.enable(self.env, self.home, Path("wine"))
        runtime.assert_called_once()
        arch, signature, launch = run.call_args_list
        self.assertEqual(arch.args[0][1:], ["-verify_arch", "arm64", self.driver])
        self.assertEqual(signature.args[0][1:], ["--verify", "--strict", self.driver])
        self.assertTrue(arch.kwargs["check"] and signature.kwargs["check"])
        self.assertIn("/v Audio /t REG_SZ /d vodkaaudio", launch.args[0][2])
        self.assertEqual(launch.args[0][-1], self.probe)
        self.assertEqual(launch.kwargs["env"]["VODKA_AUDIO_PROBE"], "1")
        self.assertNotIn("VODKA_AUDIO_PROBE", self.env)
        self.assertEqual(self.env["WINEPREFIX"], str(self.home / "prefix-follow-output"))
        self.assertEqual(self.env["LARP_TEST_WINEPREFIX"], self.env["WINEPREFIX"])
        self.assertEqual(self.env["VODKA_AUDIO_DRIVER_ROOT"], str(self.home))

    @patch("audio_follow.runtime")
    @patch("audio_follow.subprocess.run")
    def test_no_fallback_or_partial_activation(self, run, runtime):
        for status, output in [(0, "VODKA audio probe passed"),
                               (0, audio.READY),
                               (0, "vodkaaudio: default render endpoint ready\nVODKA audio probe passed"),
                               (1, f"{audio.READY}\nVODKA audio probe passed")]:
            run.return_value = subprocess.CompletedProcess([], status, stdout=output)
            with self.assertRaisesRegex(ValueError, "did not activate"):
                audio.enable(self.env, self.home, Path("wine"))
            self.assertEqual(self.env, self.original)

    @patch("audio_follow.runtime")
    @patch("audio_follow.subprocess.run")
    def test_refuses_redirected_prefix_before_wine(self, run, runtime):
        (self.home / "prefix-follow-output").symlink_to(self.home / "prefix")
        with self.assertRaisesRegex(ValueError, "symlink"):
            audio.enable(self.env, self.home, Path("wine"))
        self.assertFalse(any(call.args[0][0] == "/bin/sh" for call in run.call_args_list))

    @patch("audio_follow.subprocess.run")
    def test_incompatible_wine_or_missing_driver(self, run):
        with self.assertRaisesRegex(ValueError, "incompatible MetalSharp"):
            audio.enable(self.env, self.home, self.home / "bin/wine")
        self.driver.unlink()
        with self.assertRaisesRegex(ValueError, "needs a local driver"):
            audio.enable(self.env, self.home, Path("wine"))
        run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
