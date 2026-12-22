"""Exercise the prewarm pipeline with temporary stand-ins, no Wine or device."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class NativePrewarm(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve() / "root with spaces"
        self.root.mkdir()
        self.game = self.root / "game folder"
        self.game.mkdir()
        shutil.copyfile(Path(__file__).with_name("vodka.sh"), self.root / "vodka.sh")
        (self.root / "env.sh").write_text("""
ROOT=$PWD
WINE=$ROOT/wine
TARGET=fixture
metal_version=4.0
WINEDLLOVERRIDES=
LARP_MACOS_HOME=$ROOT
VODKA_SKIP_BUILD=1
vodka_ngx_markers() { :; }
shasum() { echo 33e3aa69151c9094153924c1e9b4b44faeb221d185947f92e4910cc1c4e6f801; }
cargo() { echo "$@" > "$ROOT/build"; return "$BUILD_STATUS"; }
""")
        folder = self.root / "target/fixture/release"
        folder.mkdir(parents=True)
        (folder / "d3dcompiler_47.dll").touch()
        self.binary = folder / "vodka.exe"
        self.binary.write_bytes(b"\0LARP_MACOS_PREWARM_STREAM\0")
        self.executable("wine", """
printf '%s\\n' "$@" > arguments
if [ "$LARP_MACOS_PREWARM_STREAM" = 1 ]; then cat > consumed; fi
exit "$WINE_STATUS"
""")
        self.executable("target/aarch64-apple-darwin/macdev/examples/native-prewarm",
                        'printf "%s\\n" "$@"')

    def executable(self, name, contents):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("#!/bin/sh\n" + contents + "\n")
        path.chmod(0o700)

    def launch(self, **env):
        return subprocess.run(
            ["sh", "vodka.sh", "prewarm", str(self.game)], cwd=self.root,
            env={"PATH": "/usr/bin:/bin", "BUILD_STATUS": "0", "WINE_STATUS": "0",
                 "LARP_MACOS_PREWARM_STREAM": "1", **env},
            stdin=subprocess.DEVNULL, capture_output=True, timeout=10,
        )

    def test_native_scanner_preserves_history_and_wine_status(self):
        result = self.launch(LARP_MACOS_NATIVE_PREWARM="1", WINE_STATUS="7")
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertIn("--target aarch64-apple-darwin", (self.root / "build").read_text())
        cache = self.root / "cache/d3dmetal-4.0"
        self.assertEqual((self.root / "consumed").read_text().splitlines(), [str(cache), str(self.game)])
        def windows(path):
            return "Z:" + str(path).replace("/", "\\")
        self.assertEqual((self.root / "arguments").read_text().splitlines(),
                         [str(self.binary), "prepare-shaders", "--pipelines", windows(self.game),
                          windows(cache / "pipelines/created-shaders.bin")])

    def test_default_failed_build_and_older_binary_retain_wine_discovery(self):
        result = self.launch()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.root / "build").exists())
        args = (self.root / "arguments").read_bytes()
        result = self.launch(LARP_MACOS_NATIVE_PREWARM="1", BUILD_STATUS="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "arguments").read_bytes(), args)
        (self.root / "build").unlink()
        self.binary.write_bytes(b"older")
        result = self.launch(LARP_MACOS_NATIVE_PREWARM="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.root / "build").exists())
        self.assertFalse((self.root / "consumed").exists())
