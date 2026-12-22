"""Offline checks for VODKA's timing windows and overlapping worker waits."""
import unittest

import hitch_report as report
import rates


def line(time, message):
    return f"2026-12-13T00:00:{time}Z INFO {message}\n"


def row(time, frames=25, extra=""):
    return line(time, f"macOS frame rates frames={frames} seconds=1 real={frames} generated={frames} "
                      f"dxr_builds_recorded=17 {extra}")


class HitchReport(unittest.TestCase):
    start = report.timestamp("2026-12-13T00:00:00Z")
    fault = "ExecuteCL MTL4 completion error"
    hitch = "hitch: frame interval exceeded threshold dt_ms=130 pso_wait_ms=360 thin_wait_ms=101"

    def test_terminal_styling_preserves_hitches_and_phase_fields(self):
        phases = "timing_enabled=true " + " ".join(f"{key}_avg_ms=1.2" for key in report.PHASES)
        plain = [line("00.5", self.hitch), row("01", extra=phases)]
        styled = ["\x1b[2m" + s.replace("Z ", "Z\x1b[0m ").replace("=", "\x1b[0m\x1b[2m=\x1b[0m") for s in plain]
        self.assertEqual(report.analyze(styled, self.start, 1), report.analyze(plain, self.start, 1))

    def test_full_windows_exclude_loading_and_stop_before_later_fault(self):
        lines = [row("01"), line("01.8", self.hitch), row("02"),
                 line("02.7", self.hitch), row("03"), self.fault]
        result = report.analyze(lines, report.timestamp("2026-12-13T00:00:01.1Z"), 1)
        self.assertEqual(result["frames"], 25)
        self.assertEqual(result["logged_ge_100ms"], 1)
        self.assertEqual(result["pso_and_thin_over_half"], 1)
        self.assertIsNone(result["exact_hitches"])
        self.assertIsNone(result["phase_avg_ms"])

    def test_gpu_fault_before_or_inside_invalidates_results(self):
        for lines in ([self.fault, row("01"), row("02")], [row("01"), self.fault, row("02")]):
            with self.assertRaises(rates.GPUFailure):
                report.analyze(lines, report.timestamp("2026-12-13T00:00:01Z"), 1)

    def test_gaps_and_missing_end_are_rejected(self):
        with self.assertRaisesRegex(ValueError, "Noncontiguous"):
            report.analyze([row("01"), row("03")], self.start, 2)
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            report.analyze([row("01")], self.start, until=report.timestamp("2026-12-13T00:00:02Z"))

    def test_end_matches_recorded_benchmark_and_weights_by_frame(self):
        counts = "over_100ms=1 over_250ms=0 over_500ms=0 over_1s=0 timing_enabled=true"
        result = report.analyze([row("01", 10, counts + " prep_avg_ms=3"),
                                 row("02", 30, counts + " prep_avg_ms=1"), row("03")],
                                self.start, until=report.timestamp("2026-12-13T00:00:02Z"))
        self.assertEqual(result["native_fps"], 20)
        self.assertEqual(result["present_fps"], 40)
        self.assertEqual(result["phase_avg_ms"], {"prep": 1.5})
        self.assertEqual(result["exact_hitches"]["over_100ms"], 2)
        self.assertEqual(result["logged_ge_100ms"], 0)

    def test_submission_breakdown_uses_only_complete_caller_rows_and_native_frames(self):
        msg = (report.SUBMIT + " total_us=5000 closed_us=100 inline_us=1800 sleep_us=3000 "
               "inline_lists=3 waits=1 incomplete=8 lists=20 other_us=100")
        lines = [line("00", msg), line("00.2", msg), line("00.3", report.SUBMIT + " total_us=1000"),
                 line("00.4", "deferred lists: last recording during submission translate_overlap_us=5000"),
                 row("01", 10), line("01.5", msg), row("02", 30), line("02.1", msg)]
        result = report.analyze(lines, self.start, 2)
        self.assertEqual(result["logged_submissions"], dict(
            count=2, ms_per_frame=dict(total=0.25, closed=0.005, inline=0.09, sleep=0.15, other=0.005)))
        self.assertIsNone(report.analyze([row("01")], self.start, 1)["logged_submissions"])

    def test_concurrent_slow_commands_rank_by_largest_single_call(self):
        def command(name, us):
            return line("00.5", f'{report.COMMAND} elapsed_us={us} command="{name}" frame=12')
        result = report.analyze([command("close", 1200), command("close", 1300),
                                 command("barrier", 1600), row("01")], self.start, 1)
        self.assertEqual(result["slow_commands"], [
            dict(command="barrier", count=1, max_us=1600), dict(command="close", count=2, max_us=1300)])
        self.assertIsNone(result["logged_submissions"])

    def test_worker_overlap_counts_distinct_workers_and_clips_at_start(self):
        def slow(when, worker, us):
            return line(when, f'{report.COMMAND} elapsed_us={us} command="draw" thread=Some("{worker}")')
        lines = [slow("00.003", "larp-list-3", 2000), slow("00.002", "larp-list-1", 4000),
                 slow("00.002", "larp-list-1", 1500), slow("00.005", "larp-list-2", 2000),
                 slow("00.006", "submitter", 6000), row("01")]
        self.assertEqual(report.analyze(lines, self.start, 1)["slow_worker_overlap"],
                         dict(covered_ms=5, concurrent_ms=1, peak_workers=2))
        self.assertIsNone(report.analyze(lines[-2:], self.start, 1)["slow_worker_overlap"])

    def test_worker_duplicates_never_add_waits(self):
        stall = 'pipeline: stall on draw/dispatch kind="graphics_depth" '
        result = report.analyze([line("00.1", stall + "key=abc frame=5 ms=180"),
                                 line("00.1", stall + "key=abc frame=5 ms=190"),
                                 line("00.4", stall + "key=abc frame=6 ms=90"),
                                 line("00.6", stall + "key=123 frame=7 ms=251"), row("01")],
                                self.start, 1)
        self.assertEqual(result["pipeline_keys_by_kind"], {"graphics_depth": 2})
        self.assertEqual(result["keys_ge_250ms_by_kind"], {"graphics_depth": 1})
        self.assertEqual(result["single_frame_keys"], 1)
        self.assertEqual([(k["frames"], k["max_ms"]) for k in result["pipeline_keys"]], [(1, 251), (2, 190)])

    def test_midpoint_estimate_excludes_partial_first_batch(self):
        spacing = "macOS 2x Present spacing "
        result = report.analyze([line("00.1", spacing + "pairs=20 mean_midpoint_us=8000 worst_midpoint_us=12000"),
                                 line("00.4", spacing + "pairs=10 mean_midpoint_us=1000 worst_midpoint_us=2000"),
                                 line("00.7", spacing + "pairs=30 mean_midpoint_us=3000 worst_midpoint_us=5000"),
                                 row("01")], self.start, 1)
        self.assertEqual(result["present_midpoint_error"], dict(pairs=40, mean_ms=2.5, worst_ms=5.0))

    def test_disabled_timing_is_unknown_even_when_zero_logged(self):
        result = report.analyze([row("01", extra="timing_enabled=false fg_avg_ms=0")], self.start, 1)
        self.assertIsNone(result["phase_avg_ms"])
        self.assertIsNone(result["present_midpoint_error"])

    def test_history_distinguishes_new_and_missing_keys_without_counting_duplicates(self):
        result = dict(pipeline_keys=[dict(key=k) for k in ("a", "b", "c", "d")])
        report.compare_history(result, ["a", "a", "b", "c"], 2)
        self.assertEqual(result["history"]["stalled_keys"], dict(in_prefix=2, after_prefix=1, absent=1))
        with self.assertRaises(ValueError):
            report.compare_history(result, ["a"], 2)


if __name__ == "__main__":
    unittest.main()
