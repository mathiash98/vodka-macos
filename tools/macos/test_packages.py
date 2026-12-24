"""Test the launcher downloads with local fixtures and no network."""
import hashlib
import os
from pathlib import Path
import plistlib
import subprocess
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

    def test_upgrade_keeps_the_old_app_and_only_when_older(self):
        package = packages.WINE._replace(sha256=hashlib.sha256(b"verified archive").hexdigest())
        dest = packages.location(package)
        kept = dest.with_name("MetalSharp-Wine-15.0.app")

        def app(folder, version):
            exe = folder / package.executable
            exe.parent.mkdir(parents=True)
            exe.touch(mode=0o755)
            (folder / "Contents/Info.plist").write_bytes(plistlib.dumps(dict(CFBundleShortVersionString=version)))

        running = 0

        def fixture(cmd, **kwargs):
            if cmd[0] == "/usr/bin/pgrep":
                return subprocess.CompletedProcess(cmd, 0 if running else 1)
            if cmd[0] == "/usr/bin/curl":
                cmd[cmd.index("-o") + 1].write_bytes(b"verified archive")
            else:
                app(Path(cmd[-1]) / package.folder, package.version)

        app(dest, "15.0")
        with patch.object(packages.subprocess, "run", side_effect=fixture) as run:
            running = 1
            with self.assertRaisesRegex(ValueError, "Close the game"):
                packages.upgrade(package)
            running = 0
            with patch("sys.stdin.isatty", return_value=False), self.assertRaises(SystemExit):
                packages.upgrade(package)
            self.assertEqual(packages.older(package, dest), "15.0")
            self.assertFalse(kept.exists())
            with patch.object(packages.setup, "approve") as approve:
                self.assertEqual(packages.upgrade(package), dest)
                approve.assert_called_once()
                self.assertIsNone(packages.older(package, dest))
                self.assertEqual(packages.older(package, kept), "15.0")
                calls = run.call_count
                self.assertEqual(packages.offer_newer(dest, always=True), dest)
                self.assertEqual(run.call_count, calls)
        for version, expected in (("9.0", "9.0"), ("16.0", "16.0"), ("17.0", None), ("17.0.1", None), ("18", None), ("dev", None)):
            other = self.home / version / "Wine.app"
            app(other, version)
            self.assertEqual(packages.older(package, other), expected)
        self.assertIsNone(packages.older(package, self.home / "missing"))

    def test_play_offers_a_newer_wine_once_and_never_fails_on_it(self):
        placed = self.home / "placed/MetalSharp-Wine.app"
        (placed / "Contents").mkdir(parents=True)
        (placed / "Contents/Info.plist").write_bytes(plistlib.dumps(dict(CFBundleShortVersionString="15.0")))
        new = packages.location(packages.WINE)
        with patch("sys.stdin.isatty", return_value=False) as tty, \
             patch.object(packages, "install", return_value=new) as install:
            self.assertEqual(packages.offer_newer(placed), placed)
            install.assert_not_called()
            tty.return_value = True
            self.assertEqual(packages.offer_newer(placed), new)
            install.assert_called_once_with(packages.WINE)
            install.side_effect = ValueError("no network")
            self.assertEqual(packages.offer_newer(placed), placed)
            with self.assertRaisesRegex(ValueError, "no network"):
                packages.offer_newer(placed, always=True)
            install.reset_mock()
            install.side_effect = SystemExit("declined")
            for _ in range(2):
                self.assertEqual(packages.offer_newer(placed), placed)
            install.assert_called_once()
            self.assertEqual(packages.offer_newer(placed, always=True), placed)
            self.assertEqual(install.call_count, 2)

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
