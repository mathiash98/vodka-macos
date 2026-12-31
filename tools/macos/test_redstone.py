import contextlib
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fsr4
import redstone_setup as rs


class Redstone(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.folder = self.home / f"redstone-{rs.source_key()}"
        for name in rs.FILES_OF:
            (self.folder / name).parent.mkdir(parents=True, exist_ok=True)
            (self.folder / name).write_text(name)
        self.receipt = self.home / rs.RECEIPT
        self.receipt.write_text(" ".join([self.folder.name, *(rs.digest(self.folder / n) for n in rs.FILES_OF)]))

    def test_only_an_unchanged_install_is_used(self):
        self.assertEqual(rs.installed(self.home), self.folder)
        (self.folder / rs.HOOK).write_text("changed")
        self.assertIsNone(rs.installed(self.home))
        for text in ("", "../elsewhere a b c d", self.folder.name):
            self.receipt.write_text(text)
            self.assertIsNone(rs.installed(self.home))

    def test_settings_refuse_what_cannot_work(self):
        got = rs.settings(self.home, {}, "2520x1080", "3x")
        self.assertEqual(got, {"VODKA_REDSTONE_HOME": str(self.home), "FSR4_FG": "redstone3x"})
        got4x = rs.settings(self.home, {}, "1920x1080", "4x")
        self.assertEqual(got4x, {"VODKA_REDSTONE_HOME": str(self.home), "FSR4_FG": "redstone3x", "FSR4_REDSTONE_4X": "1"})
        engine = self.folder / "redstone-engine.dylib"
        with patch.object(rs, "ensure_ane", return_value=engine) as ane_mock:
            got_ane = rs.settings(self.home, {"FSR4_REDSTONE_ANE": "1"}, "1920x1080", "4x")
            ane_mock.assert_called_once_with(self.folder, "1920x1080")
            self.assertEqual(got_ane, {
                "VODKA_REDSTONE_HOME": str(self.home),
                "FSR4_FG": "redstone3x",
                "FSR4_REDSTONE_4X": "1",
                "FSR4_REDSTONE_ANE": "1",
                "FSR4_REDSTONE_ENGINE_LIB": str(engine),
            })
            two = {"VODKA_REDSTONE_HOME": str(self.home), "FSR4_FG": "redstone"}
            self.assertEqual(rs.settings(self.home, {"FSR4_REDSTONE_ANE": "1"}, "1920x1080", "2x"),
                             {**two, "FSR4_REDSTONE_ANE": "1", "FSR4_REDSTONE_ENGINE_LIB": str(engine)})
            ane_mock.reset_mock()
            # Off unless asked for. 2x has it with Metal 3 alone, and 3x not at all.
            self.assertEqual(rs.settings(self.home, {}, "1920x1080", "2x"), two)
            self.assertEqual(rs.settings(self.home, {"FSR4_REDSTONE_ANE": "1", "D3DM_MTL4": "1"}, "1920x1080", "2x"), two)
            self.assertNotIn("FSR4_REDSTONE_ANE", rs.settings(self.home, {"FSR4_REDSTONE_ANE": "1"}, "1920x1080", "3x"))
            ane_mock.assert_not_called()
        with patch.object(rs, "ensure_ane", return_value=None):
            got_fb = rs.settings(self.home, {"FSR4_REDSTONE_ANE": "1"}, "1920x1080", "4x")
            self.assertNotIn("FSR4_REDSTONE_ANE", got_fb)
            self.assertEqual(got_fb["FSR4_REDSTONE_4X"], "1")
        for environ, output in (({}, "1600x900"), ({"LARP_MACOS_FSR4_INLINE": "1"}, "1920x1080")):
            with self.assertRaises(ValueError):
                rs.settings(self.home, environ, output, "2x")
        self.receipt.unlink()
        with self.assertRaisesRegex(ValueError, "--setup-redstone"):
            rs.settings(self.home, {}, "1920x1080", "2x")

    def missing(self, **patches):
        with patch.multiple(rs, **patches), patch.object(fsr4, "installed_runtime", return_value=None), \
             contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(out):
            rs.install_missing(self.home, redstone=True, fsr4=True)
        return out.getvalue()

    def test_play_sets_up_what_is_missing_and_never_stops_the_game(self):
        with patch.object(rs, "install_both") as both:
            self.missing(install_both=both)
            both.assert_called_once_with(self.home, redstone=False, fsr4=True)
        (self.folder / rs.HOOK).write_text("changed")
        with patch.object(rs, "install_both", side_effect=subprocess.CalledProcessError(6, "curl")) as offline:
            for _ in range(2):  # Offline now does not mean offline next time.
                self.assertIn("MetalFX", self.missing(install_both=offline))
            self.assertEqual(offline.call_count, 2)
        with patch.object(rs, "install_both", side_effect=ValueError("pictures")) as broken:
            self.assertIn("pictures", self.missing(install_both=broken))
            self.assertIn("--setup-redstone", self.missing(install_both=broken))
            broken.assert_called_once()

    def launch(self, mode, *more):
        with patch.object(fsr4, "stage_patched_gptk", return_value=self.home / "gptk") as stage, \
             patch.object(fsr4.os, "execvpe") as run, contextlib.redirect_stderr(io.StringIO()), \
             patch.dict(fsr4.os.environ, FSR4_FG="redstone"), \
             patch.object(sys, "argv", ["fsr4.py", "--mode", mode, "--gptk", "/gptk", "--home", str(self.home),
                                        "--redstone-home", str(self.home), *more, "--", "wine", "game.exe"]):
            fsr4.main()
        return stage.call_args.args[1], run.call_args.args[2]

    def test_alone_it_leaves_the_upscaler_to_metalfx(self):
        hook, env = self.launch("off")
        self.assertEqual(hook, self.folder / rs.HOOK)
        self.assertEqual((env["FSR4_REPLACE"], env["FSR4_ROOT"], env["FSR4_FG"]), ("0", str(self.folder), "redstone"))
        self.assertEqual(env["FSR4_REDSTONE_ROOT"], str(self.folder / "network"))
        # Nothing from the last game may stand in the overlay.
        self.assertEqual(Path(env["VODKA_HOOK_STATUS"]).read_text(), "--")

    def test_with_fsr4_one_hook_serves_both(self):
        runtime = self.home / "runtime"
        with patch.object(fsr4, "installed_runtime", return_value=runtime):
            hook, env = self.launch("full-rg", "--installed-home", str(self.home))
        self.assertEqual(hook, self.folder / rs.HOOK)
        self.assertEqual((env["FSR4_ROOT"], env["FSR4_PROFILE"]), (str(runtime), "lossy2"))
        self.assertNotIn("FSR4_REPLACE", env)


if __name__ == "__main__":
    unittest.main()
