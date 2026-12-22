import tempfile
import unittest
from pathlib import Path

from warm_now import request


class LiveRequest(unittest.TestCase):
    def test_native_and_legacy_profiles_target_only_latest_play(self):
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder)
            native, legacy = home / "crossarch-ec", home / "crossarch"
            for profile in (native, legacy):
                profile.mkdir()
                (profile / "play-100.log").write_bytes(b"pipelines: live prewarm available")
            for active in (legacy, native):
                log = active / "play-200.log"
                log.write_bytes(b"pipelines: live prewarm available")
                marker = request(native, log.stat().st_mtime, legacy)
                self.assertEqual(marker, log.with_suffix(".warm"))
                marker.unlink()
                log.unlink()

    def test_only_current_supported_session_receives_one_request(self):
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder)
            with self.assertRaisesRegex(ValueError, "No recent"):
                request(home, 0)
            (home/"play-100.log").write_bytes(b"pipelines: live prewarm available")
            log = home/"play-101.log"
            log.write_bytes(b"old binary")
            now = log.stat().st_mtime
            with self.assertRaisesRegex(ValueError, "no live prewarm"):
                request(home, now)
            log.write_bytes(b"pipelines: live prewarm available")
            with self.assertRaisesRegex(ValueError, "No recent"):
                request(home, log.stat().st_mtime + 11)
            marker = request(home, now)
            self.assertEqual(marker, home/"play-101.warm")
            self.assertEqual(list(home.glob("*.warm")), [marker])
            with self.assertRaises(FileExistsError):
                request(home, now)
