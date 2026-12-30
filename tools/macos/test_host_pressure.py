"""Host telemetry can be absent, partially written or reset while sampling."""
from pathlib import Path
import json
import struct
import tempfile
import unittest
from unittest.mock import patch

import host_pressure as hp


class Pressure(unittest.TestCase):
    def test_overlay_samples_only_its_parent_then_cleans_up(self):
        with tempfile.TemporaryDirectory() as root:
            folder = Path(root) / "launch"
            folder.mkdir()
            samples = []

            def inspect(seconds):
                self.assertEqual(seconds, 1)
                samples.append(struct.unpack("<QQQQ", (folder / "footprint").read_bytes()))

            with patch.object(hp.os, "getppid", side_effect=[42, 42, 1]), \
                 patch.object(hp.os, "sysconf", side_effect=[48 << 16, 16384]), \
                 patch.object(hp, "game_footprint", side_effect=[27 << 30, None]) as read, \
                 patch.object(hp.time, "time", side_effect=[100, 101]), \
                 patch.object(hp.time, "sleep", side_effect=inspect):
                hp.overlay_memory(42, folder)
            self.assertEqual(samples, [(100, 27 << 30, 48 << 30, 100 ^ (27 << 30) ^ (48 << 30)),
                                       (101, 0, 48 << 30, 101 ^ (48 << 30))])
            self.assertEqual([call.args for call in read.call_args_list], [(42,), (42,)])
            self.assertFalse(folder.exists())

    def test_replay_waits_for_two_consecutive_clear_readings(self):
        with patch.object(hp, "Host") as create, patch.object(hp.time, "sleep") as wait:
            host = create.return_value
            host.sample.side_effect = [dict(heat=x) for x in [2, 0, 1, 0, 0]]
            self.assertIsNone(hp.wait_for_cooldown())
            self.assertEqual(wait.call_count, 4)
            host.close.assert_called_once()

    def test_unavailable_or_timed_out_pressure_warns_without_hanging(self):
        with patch.object(hp, "Host") as create, patch.object(hp.time, "sleep") as wait:
            host = create.return_value
            host.sample.side_effect = [dict(heat=None), dict(heat=2)]
            self.assertIn("unavailable", hp.wait_for_cooldown())
            self.assertIn("did not settle", hp.wait_for_cooldown(timeout=0))
            wait.assert_not_called()
            self.assertEqual(host.close.call_count, 2)

    def test_competitors_are_limited_to_known_process_names(self):
        with patch.object(hp.subprocess, "check_output", return_value=b" 1 rustc\n2 PengVin.exe\n3 rustc\n4 other\n"):
            self.assertEqual(hp.competing(), ["pengvin.exe", "rustc"])
        with patch.object(hp.subprocess, "check_output", side_effect=OSError):
            self.assertIsNone(hp.competing())

    def test_disabled_monitor_does_not_launch_a_sampler(self):
        with patch.object(hp.threading, "Thread") as worker:
            with hp.monitor(None, False):
                pass
            worker.assert_not_called()

    def test_only_a_unique_vodka_process_is_sampled(self):
        sample = {}
        with patch.object(hp, "game_footprint", return_value=23 * 2**30) as read, \
                patch.object(hp.subprocess, "check_output") as ps:
            ps.return_value = b" 10 Wine\n 11 VODKA.exe\n 12 dotnet\n 13 App Name\n"
            self.assertEqual(hp.competing(sample), ["dotnet"])
            self.assertEqual(sample, {"game_footprint_bytes": 23 * 2**30})
            ps.return_value += b"14 vodka.exe\n"
            ambiguous = {}
            self.assertEqual(hp.competing(ambiguous), ["dotnet"])
            self.assertEqual(ambiguous, {})
            read.assert_called_once_with(11)

    def test_footprint_excludes_loading_and_shutdown(self):
        def utc(s):
            return f"2026-12-18T22:30:0{s}+00:00"

        report = dict(start=utc(1), end=utc(4), worst_logged=[dict(when=utc(2))])
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/"play.host.jsonl"
            path.write_text("".join(json.dumps(dict(
                utc=utc(i), heat=0, pressure=1, compressed=0, competing=[],
                swap_in=0, swap_out=0, game_footprint_bytes=n)) + "\n"
                for i, n in enumerate([80, 25, 22, None, 90])))
            hp.correlate(path, report, benchmark=True)
        self.assertEqual(report["host"]["peaks"]["game_footprint_bytes"], 25)
        self.assertEqual(report["worst_logged"][0]["host"]["game_footprint_bytes"], 22)

    def test_bracket_hitches_without_bridging_gaps_or_counter_resets(self):
        def utc(seconds):
            return f"2026-12-18T22:30:{seconds:09.6f}+00:00"

        def row(seconds, heat, swap, pressure):
            return json.dumps(dict(utc=utc(seconds), heat=heat, pressure=pressure,
                                   swap_in=None, swap_out=swap * 2**20, compressed=2**30,
                                   decompressions=swap * 2**21)) + "\n"

        hitches = [dict(when=utc(s)) for s in (1.5, 2.5, 3.5)]
        report = dict(start=utc(1), end=utc(5), worst_logged=hitches)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/"play.host.jsonl"
            path.write_text(row(0, 4, 0, 4) + row(1, 1, 1, 1) + row(2, 2, 10, 2)
                            + row(3, None, 0, None) + row(6, 4, 17, 4) + '{"utc":')
            hp.correlate(path, report)
        self.assertEqual(report["host"], dict(samples=3, peaks=dict(heat=2, pressure=2, compressed=2**30)))
        self.assertEqual(hitches[0]["host"]["swap_out_mib"], 9)
        self.assertIsNone(hitches[0]["host"]["swap_in_mib"])
        self.assertEqual(hitches[0]["host"]["decompressions_mib"], 18)
        self.assertIsNone(hitches[0]["host"]["compressions_mib"])  # older logs have none
        self.assertIsNone(hitches[1]["host"]["swap_out_mib"])
        self.assertIsNone(hitches[1]["host"]["heat"])
        self.assertNotIn("host", hitches[2])

    def test_no_samples_are_reported_as_unknown(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/"play.host.jsonl"
            path.touch()
            report = dict(start="2026-12-19T00:00:00+00:00", end="2026-12-19T00:00:10+00:00", worst_logged=[])
            hp.correlate(path, report)
            self.assertEqual(report["host"], dict(samples=0, peaks={}))
