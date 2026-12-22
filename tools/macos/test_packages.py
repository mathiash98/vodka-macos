"""Test the launcher downloads with local fixtures and no network."""
import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import packages


class Packages(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="launcher tests ")
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name).resolve()
        for target in (patch.object(packages.setup, "HOME", self.home), patch("builtins.print"),
                       patch.dict(os.environ, {}, clear=True)):
            target.start()
            self.addCleanup(target.stop)

    def test_decline_and_noninteractive_do_not_download(self):
        for tty, answer in ((False, "yes"), (True, "n"), (True, EOFError)):
            with self.subTest(tty=tty, answer=answer), patch("sys.stdin.isatty", return_value=tty), \
                 patch("builtins.input", side_effect=[answer]) as prompt, \
                 patch.object(packages.subprocess, "run") as run:
                with self.assertRaises(SystemExit):
                    packages.install(packages.WINE)
                run.assert_not_called()
                self.assertEqual(prompt.called, tty)
                self.assertFalse((self.home / "tools").exists())

    def test_checksum_precedes_extraction_and_failures_leave_no_install(self):
        def corrupt(cmd, **kwargs):
            self.assertEqual(cmd[0], "/usr/bin/curl")
            cmd[cmd.index("-o") + 1].write_bytes(b"bad archive")

        with patch.object(packages.setup, "approve"), patch.object(packages.subprocess, "run", side_effect=corrupt), \
             self.assertRaisesRegex(ValueError, "Checksum mismatch"):
            packages.install(packages.WINE)
        self.assertEqual(list((self.home / "tools").iterdir()), [])

    def test_zip_and_tar_install_once_and_reuse_cache(self):
        digest = hashlib.sha256(b"verified archive").hexdigest()
        for original, extractor in ((packages.WINE, "/usr/bin/ditto"), (packages.LLVM, "/usr/bin/tar")):
            package = original._replace(sha256=digest)
            dest = packages.location(package)

            def fixture(cmd, **kwargs):
                self.assertTrue(kwargs["check"])
                if cmd[0] == "/usr/bin/curl":
                    self.assertEqual(cmd[-1], package.url)
                    cmd[cmd.index("-o") + 1].write_bytes(b"verified archive")
                    return
                self.assertEqual(cmd[0], extractor)
                self.assertFalse(dest.exists())
                exe = Path(cmd[-1]) / package.folder / package.executable
                exe.parent.mkdir(parents=True)
                exe.touch(mode=0o755)

            with self.subTest(package=original.label), patch.object(packages.setup, "approve") as approve, \
                 patch.object(packages.subprocess, "run", side_effect=fixture) as run:
                self.assertEqual(packages.install(package), dest)
                self.assertEqual(packages.install(package), dest)
                self.assertEqual(run.call_count, 2)
                approve.assert_called_once()
                (dest / package.executable).unlink()
                with self.assertRaisesRegex(ValueError, "Incomplete"):
                    packages.install(package)
                self.assertTrue(dest.exists())
                self.assertEqual(run.call_count, 2)

    def test_explicit_compiler_and_path_precede_download(self):
        with patch.object(packages, "install", return_value=self.home) as install, \
             patch.object(packages.shutil, "which", return_value="clang") as which, \
             patch.object(packages.subprocess, "run") as run:
            packages.build_arm64ec()
            self.assertNotIn("VODKA_LLVM_MINGW", run.call_args.kwargs["env"])
            os.environ["VODKA_LLVM_MINGW"] = str(self.home)
            with self.assertRaisesRegex(ValueError, "VODKA_LLVM_MINGW"):
                packages.build_arm64ec()
            exe = self.home / packages.LLVM.executable
            exe.parent.mkdir()
            exe.touch(mode=0o755)
            packages.build_arm64ec()
            self.assertEqual(run.call_args.kwargs["env"]["VODKA_LLVM_MINGW"], str(self.home))
            install.assert_not_called()
            del os.environ["VODKA_LLVM_MINGW"]
            which.return_value = None
            packages.build_arm64ec()
            install.assert_called_once_with(packages.LLVM)
            self.assertEqual(run.call_args.kwargs["env"]["VODKA_LLVM_MINGW"], str(self.home))
