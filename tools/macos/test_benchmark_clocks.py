"""Clock recording is optional and must not invalidate a drive."""
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import benchmark_clocks as clocks


def sample(second, mhz):
    return json.dumps(dict(timestamp=f"2026-12-21T04:50:{second:02}+00:00",
                           gpu_freq_mhz=mhz, gpu_active_ratio=.98, gpu_power=14, cpu_power=22,
                           temp=dict(cpu_temp_avg=87, gpu_temp_avg=89), unrelated="private"))


class ClockCapture(unittest.TestCase):
    def test_optional_fans_preserve_index_and_ignore_unusable_readings(self):
        raw = json.loads(sample(2, 1400))
        raw["fans"] = [{"name": "fan1", "rpm": 6100}, {"name": "fan0", "rpm": -1},
                       {"name": "private", "rpm": 3210}, None, {"name": "fan0", "rpm": True}]
        row = clocks.reading(json.dumps(raw))
        self.assertEqual(row["fan1_rpm"], 6100)
        self.assertNotIn("fan0_rpm", row)
        self.assertNotIn("private", json.dumps(row))

    def test_metrics_only_and_whole_in_window_samples(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "game.log"
            output = path.with_suffix(".clocks.jsonl")
            rows = [sample(1, 338), "partial", sample(2, 1440), sample(3, 1480), sample(4, 338)]
            clocks.collect(rows, output)
            self.assertNotIn("private", output.read_text())
            report = dict(start="2026-12-21T04:50:01Z", end="2026-12-21T04:50:04Z")
            clocks.summarize(path, report)
            self.assertEqual(report["clocks"]["samples"], 2)
            self.assertEqual(report["clocks"]["gpu_mhz"], dict(min=1440, median=1460, max=1480))

    def test_only_explicit_benchmarks_can_start_a_sampler(self):
        with patch.object(clocks.subprocess, "Popen") as launch:
            for enabled, benchmark in [("0", True), ("1", False)]:
                with patch.dict(os.environ, VODKA_BENCHMARK_CLOCKS=enabled), clocks.monitor(None, benchmark):
                    pass
            launch.assert_not_called()

    def test_sampler_exits_if_game_exits_early(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(clocks.subprocess, "Popen") as launch:
            process = launch.return_value
            process.stdout = io.StringIO(sample(3, 1450))
            path = Path(folder) / "game.log"
            with patch.dict(os.environ, VODKA_BENCHMARK_CLOCKS="1"), self.assertRaisesRegex(ValueError, "stop"):
                with clocks.monitor(path, True):
                    raise ValueError("stop")
            process.terminate.assert_called_once()
            process.wait.assert_called_once()
            self.assertEqual(json.loads(path.with_suffix(".clocks.jsonl").read_text())["gpu_mhz"], 1450)

    def test_missing_tool_allows_game_to_continue(self):
        with patch.object(clocks.subprocess, "Popen", side_effect=FileNotFoundError), \
                patch.dict(os.environ, VODKA_BENCHMARK_CLOCKS="1"), patch("sys.stderr", io.StringIO()) as err:
            with clocks.monitor(None, True):
                pass
            self.assertIn("sampling unavailable", err.getvalue())
