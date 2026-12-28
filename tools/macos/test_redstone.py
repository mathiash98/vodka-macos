import contextlib
import io
from pathlib import Path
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
        for environ, output in (({}, "1600x900"), ({"LARP_MACOS_FSR4_INLINE": "1"}, "1920x1080")):
            with self.assertRaises(ValueError):
                rs.settings(self.home, environ, output, "2x")
        self.receipt.unlink()
        with self.assertRaisesRegex(ValueError, "--setup-redstone"):
            rs.settings(self.home, {}, "1920x1080", "2x")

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

    def test_with_fsr4_one_hook_serves_both(self):
        runtime = self.home / "runtime"
        with patch.object(fsr4, "installed_runtime", return_value=runtime):
            hook, env = self.launch("full-rg", "--installed-home", str(self.home))
        self.assertEqual(hook, self.folder / rs.HOOK)
        self.assertEqual((env["FSR4_ROOT"], env["FSR4_PROFILE"]), (str(runtime), "lossy2"))
        self.assertNotIn("FSR4_REPLACE", env)


if __name__ == "__main__":
    unittest.main()
