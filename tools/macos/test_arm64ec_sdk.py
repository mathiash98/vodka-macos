"""No installs or network. Exercise SDK selection and the release staging gate."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import arm64ec_sdk as sdk
import packages
import translator


class NativeHost(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.shared = self.root / "existing SDK"
        for mock in (patch.dict(os.environ, {}, clear=True), patch.object(sdk.setup, "HOME", self.root),
                     patch.object(sdk, "WINMAC", self.shared), patch("builtins.print")):
            mock.start()
            self.addCleanup(mock.stop)

    def test_reuse_and_invalid_override(self):
        for file in sdk.REQUIRED:
            path = self.shared / file
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"test")
        self.assertEqual(sdk.resolve(), self.shared)
        self.assertFalse((self.root / "tools").exists())
        os.environ["VODKA_ARM64EC_SDK"] = str(self.root / "absent")
        with self.assertRaisesRegex(ValueError, "VODKA_ARM64EC_SDK"):
            sdk.resolve()

    def test_downloads_require_consent_and_valid_hashes(self):
        with patch.object(sdk.shutil, "which", return_value="msiextract"), \
                patch.object(sdk.setup, "approve", side_effect=SystemExit) as approve, \
                patch.object(sdk.subprocess, "run") as run, patch.object(sdk, "unpack") as unpack:
            with self.assertRaises(SystemExit):
                sdk.resolve()
            run.assert_not_called()
            approve.side_effect = None
            run.side_effect = lambda args, **kw: args[-2].write_bytes(b"corrupt")
            with self.assertRaisesRegex(ValueError, "Checksum mismatch"):
                sdk.resolve()
            unpack.assert_not_called()
            self.assertFalse((self.root / "tools/arm64ec-sdk").exists())
        for name, info in json.loads(sdk.PINS.read_text()).items():
            self.assertEqual(name, Path(name).name)
            self.assertRegex(info["sha256"], r"^[a-f0-9]{64}$")
            self.assertTrue(info["url"].startswith("https://download.visualstudio.microsoft.com/"))

    def test_native_setup_never_replaces_installed_host_with_x64(self):
        dest = self.root / "installed.exe"
        dest.write_bytes(b"previous")
        source = self.root / "target/arm64ec-pc-windows-msvc/release/vodka.exe"
        source.parent.mkdir(parents=True)
        source.write_bytes(b"VODKA_PLAY_PRESET macOS display controls v3 VODKA_COMPARE_TRANSLATOR VODKA_ARM64EC")
        source.chmod(0o755)
        with patch.object(packages.setup, "ROOT", self.root), patch.object(translator, "EC_HOST", dest), \
                patch.object(packages.subprocess, "check_output", return_value="arm64ec-pc-windows-msvc\n"), \
                patch.object(packages.subprocess, "run") as run, patch.object(sdk, "resolve", return_value=self.shared), \
                patch.dict(os.environ, VODKA_LLVM_MINGW=str(self.root)), patch.object(os, "access", return_value=True):
            with self.assertRaisesRegex(ValueError, "ARM64EC host"):
                packages.build_arm64ec_host()
            self.assertEqual(dest.read_bytes(), b"previous")
            source.write_bytes(source.read_bytes() + translator.EC_MARKER)
            packages.build_arm64ec_host()
            self.assertEqual(dest.read_bytes(), source.read_bytes())
            self.assertEqual(run.call_args.args[0], ["sh", "tools/macos/build.sh", "--arm64ec"])
            self.assertEqual(run.call_args.kwargs["env"]["VODKA_ARM64EC_SDK"], str(self.shared))
