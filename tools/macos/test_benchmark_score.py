"""Synthetic play log windows, without a game, launcher or platform dependencies."""
import datetime as dt
import json
import unittest

from benchmark_score import score


START = 1_800_000_000
END = START + 6


def log(route="drive", speed=12, offset=0, phase=0, slow=False):
    entries = []
    for i in range(12):
        t = i / 2 + phase
        entries.append((t, "INFO benchmark pose world=true seated="
                        + ("true" if route == "drive" else "false")
                        + f" x={offset + speed*t:.3f} y=-3.210 z=2.000 hour=14 minute=9"
                          " weather=7 next=8 blend=0.125"))
    previous = -1
    for i in range(180):
        if slow and (7 < i < 16 or 17 < i < 50 or 51 < i < 81):
            continue
        interval = (i - previous) * 1000 / 30
        entries.append((i / 30, "WARN hitch: frame interval exceeded threshold "
                        f"\x1b[2mdt_ms\x1b[0m\x1b[2m=\x1b[0m{interval:.1f} draws=102"))
        previous = i
    for t, text in sorted(entries):
        stamp = dt.datetime.fromtimestamp(START+t, dt.timezone.utc).isoformat().replace("+00:00", "Z")
        yield f"\x1b[2m{stamp}\x1b[0m {text}\n"


class BenchmarkScore(unittest.TestCase):
    def test_weighted_draw_ratios_bands_and_missing_counters(self):
        counts = iter(["10", "999", "1000", "2000", "0", "-1", "bad"])
        lines = (s.replace("draws=102", "draws=" + next(counts, "")) if "draws=" in s else s
                 for s in log())
        rows = []
        result = score(lines, START, END, "drive", frame_rows=rows)
        self.assertTrue(result["valid"])
        self.assertEqual(len(rows), 180)
        self.assertFalse(rows[0]["whole_frame"])
        self.assertIsNone(rows[0]["ms_per_1000_draws"])
        self.assertEqual(rows[2]["ms_per_1000_draws"], 33.3)
        self.assertIsNone(rows[4]["ms_per_1000_draws"])
        self.assertIsNone(rows[5]["draws"])
        draws = result["draws"]
        self.assertEqual((draws["frames"], draws["zero_frames"], draws["missing_frames"],
                          draws["partial_frames"]), (3, 1, 175, 1))
        self.assertEqual(draws["ms_per_1000_draws"], round(99900 / 3999, 4))
        self.assertEqual([g["min_draws"] for g in draws["bands"]], [1, 1000, 2000])
        self.assertEqual(draws["bands"][0]["p50_ms"], 33.3)

    def test_zero_draw_stalls_remain_in_frame_pacing(self):
        result = score((s.replace("draws=102", "draws=0") for s in log(slow=True)), START, END, "drive")
        self.assertEqual((result["over_250_ms"], result["over_1000_ms"]), (3, 1))
        self.assertIsNone(result["draws"]["ms_per_1000_draws"])
        self.assertEqual(result["draws"]["bands"], [])

    def test_styled_native_frames_and_outside_window(self):
        rows = ["2026-01-01T00:00:00Z INFO benchmark pose world=false", *log(),
                "2030-01-01T00:00:00Z INFO benchmark pose world=false"]
        result = score(iter(rows), START, END, "drive")
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual(result["fps"], 30)
        self.assertEqual(result["frames"], 180)
        self.assertEqual(result["fps_by_second"], [30] * 6)
        self.assertEqual(result["distance_m"], 66)
        self.assertEqual(result["samples"][0]["y"], -3.21)

    def test_logged_stalls_count_and_use_strict_thresholds(self):
        result = score(log(slow=True), START, END, "drive")
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual((result["over_250_ms"], result["over_1000_ms"]), (3, 1))
        self.assertEqual((result["p95_ms"], result["p99_ms"], result["worst_ms"]),
                         (33.3, 1000, 1100))

    def test_missing_rows_are_not_fast_frames(self):
        rows = list(log())
        for lines in ([], rows[10:], rows[:-9], rows[:60] + rows[62:],
                      [r for r in rows if "pose" not in r], ["MTL4 completion error", *rows]):
            result = score(lines, START, END, "drive")
            self.assertFalse(result["valid"])
            self.assertFalse(result["complete"])
            self.assertTrue(result["reasons"])

    def test_unconfirmed_tail_and_unrelated_later_frame_are_incomplete(self):
        rows = list(log())[:-2]
        stamp = dt.datetime.fromtimestamp(END, dt.timezone.utc).isoformat()
        for extra in ([], [f"{stamp} WARN hitch: frame interval exceeded threshold dt_ms=33.3"]):
            result = score(rows + extra, START, END, "drive")
            self.assertFalse(result["valid"])
            self.assertFalse(result["complete"])
            self.assertEqual(result["frames"], 178)
            self.assertEqual(result["fps"], round(178 / 6, 3))

    def test_first_interval_excludes_wait_before_route(self):
        rows = list(log())
        # Replace the first interval with a 1.5 s wait ending at either
        # t=0 or t=0.3. Only the latter includes an in-route freeze.
        for skipped, worst, freezes in ((0, 33.3, 0), (9, 300, 1)):
            first = rows[1 + skipped].replace("33.3 draws", "1500.0 draws")
            result = score([rows[0], first, *rows[2+skipped:]], START, END, "drive")
            self.assertTrue(result["valid"], result["reasons"])
            self.assertEqual(result["fps"], (180 - skipped) / 6)
            self.assertEqual(result["worst_ms"], worst)
            self.assertEqual((result["over_250_ms"], result["over_1000_ms"]), (freezes, 0))

    def test_closing_present_proves_and_clips_a_long_final_freeze(self):
        # Last in-window Present at 5.6 s, next Present at 6.7 s.
        rows = list(log())[:-11]
        stamp = dt.datetime.fromtimestamp(END + .7, dt.timezone.utc).isoformat()
        rows.extend([f"{stamp} INFO benchmark pose world=false",
                     f"{stamp} WARN hitch: frame interval exceeded threshold dt_ms=1100.0"])
        result = score(rows, START, END, "drive")
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual(result["frames"], 169)
        self.assertEqual(result["worst_ms"], 400)
        self.assertEqual((result["over_250_ms"], result["over_1000_ms"]), (1, 0))

    def test_wrong_route_idle_and_unavailable_world(self):
        self.assertTrue(score(log("run", speed=4), START, END, "run")["valid"])
        for lines in (log("run"), log(speed=.1), log(speed=140),
                      (s.replace("world=true", "world=false") for s in log()),
                      (s.replace("x=0.000", "x=unknown") for s in log())):
            self.assertFalse(score(lines, START, END, "drive")["valid"])

    def test_unknown_weather_never_validates_an_incomplete_reference(self):
        rows = (s.replace("weather=7 next=8 blend=0.125", "weather=unknown next=unknown blend=unknown")
                for s in log())
        result = score(rows, START, END, "drive")
        self.assertFalse(result["complete"])
        self.assertFalse(result["comparable"])
        self.assertGreater(result["fps"], 29)
        repeat = score(log(), START, END, "drive", result)
        self.assertTrue(repeat["valid"])
        self.assertFalse(repeat["comparable"])
        self.assertTrue(repeat["reasons"])

    def test_repeat_allows_poll_phase_and_noise_but_checks_pose_clock_and_motion(self):
        reference = json.loads(json.dumps(score(log(), START, END, "drive")))
        repeat = score(log(offset=1, phase=.35), START, END, "drive", reference)
        self.assertTrue(repeat["valid"], repeat["reasons"])
        self.assertTrue(repeat["comparable"], repeat["reasons"])
        for lines in (log(offset=8), log(speed=-12), log(speed=7),
                      (s.replace("weather=7", "weather=6") for s in log()),
                      (s.replace("hour=14", "hour=15") for s in log())):
            result = score(lines, START, END, "drive", reference)
            self.assertTrue(result["valid"], result["reasons"])
            self.assertFalse(result["comparable"])
            self.assertTrue(result["reasons"])
