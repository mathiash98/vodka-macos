"""Local save and controller round trips. No real game or profile required."""
from pathlib import Path
import csv
import datetime as dt
import json
import tempfile
import unittest

import benchmark as b
from test_benchmark_score import log


def take():
    yield "build          Series X 1.0.2.1"
    yield "console        Xbox Series X"
    yield "settings frame_generation=off"
    yield "host ray tracing: on"
    yield "2027-01-15T07:59:50Z INFO MetalFX: first frame evaluated input=1920x1080 output=1920x1080"
    yield "2027-01-15T08:00:00Z INFO benchmark begin 999"
    yield "2027-01-15T08:00:00Z INFO macOS frame rates generated=0 dxr_builds_recorded=1"
    yield "2027-01-15T08:00:00Z INFO benchmark pad 999 0 0 1 0 0 0 0"
    yield from log()
    yield "2027-01-15T08:00:06Z INFO benchmark recorded 1"
    yield "2027-01-15T08:00:06Z INFO benchmark end complete"


class Route(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.save = self.home / "data" / "progress"
        self.save.parent.mkdir()
        self.save.write_text("story")

    def record(self):
        return b.Session(self.home, "van", "drive", 36)

    def test_rush_hour_uses_private_save_without_input_or_recording(self):
        session = b.Session(self.home, None, None, None, rush_hour=True)
        (session.data / "progress").write_text("autosave")
        self.assertEqual(self.save.read_text(), "story")
        env = {}
        session.configure(env, guided=True)
        self.assertEqual(env, dict(LARP_MACOS_BENCHMARK="1", LARP_HITCH_MS="1",
                                   LARP_MACOS_ROUTE="rush-hour", LARP_MACOS_ROUTE_SECONDS="150"))
        self.assertNotIn("LARP_CARRIERS", session.experiments)
        self.assertNotIn("LARP_THIN_STEAL_SMALLEST", session.experiments)
        session.configure({"LARP_CARRIERS": "1", "LARP_THIN_STEAL_SMALLEST": "surplus"}, guided=True)
        self.assertEqual(session.experiments["LARP_THIN_STEAL_SMALLEST"], "surplus")
        self.assertEqual(session.experiments["LARP_CARRIERS"], "1")
        # Keep the exact mapped-write mode. "1" still means serial.
        for value in ("1", "parallel"):
            session.configure({"LARP_HEAP_DIRECT": value, "LARP_MACOS_GI_PROBES": "1", "LARP_SUBMIT_AHEAD": "1"}, guided=True)
            self.assertEqual(session.experiments["LARP_HEAP_DIRECT"], value)
            self.assertEqual(session.experiments["LARP_MACOS_GI_PROBES"], "1")
            self.assertEqual(session.experiments["LARP_SUBMIT_AHEAD"], "1")
        # No input or pose capture here. The script itself validates motion.
        lines = list(take())[:7]
        start = dt.datetime(2027, 1, 15, 8, tzinfo=dt.timezone.utc)
        for i in range(1, 1501):
            t = start + dt.timedelta(milliseconds=i * 100)
            lines.append(f"{t.isoformat()} WARN hitch: frame interval exceeded threshold dt_ms=100 draws=4000")
        lines.append("2027-01-15T08:02:32Z INFO benchmark end complete")
        logfile = session.run / "game.log"
        logfile.write_text("\n".join(lines))
        session.finish(logfile, "binary")
        result = json.loads((session.run / "result.json").read_text())["result"]
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual(result["frames"], 1499)
        self.assertIsNone(result["distance_m"])
        self.assertFalse(session.receipt.exists())
        self.assertFalse(session.pad.exists())
        self.assertFalse((session.run / "steering.txt").exists())
        with self.assertRaisesRegex(ValueError, "incomplete"):
            b.inspect(lines[:-1], "rush-hour", 150, None)
        with self.assertRaisesRegex(ValueError, "Incomplete Rush Hour"):
            b.inspect(take(), "rush-hour", 150, None)
        gap = "2027-01-15T08:00:29Z INFO Rush hour: gap between script ticks t=29.42 dt=1.02"
        drift = "2027-01-15T08:00:29Z WARN Rush hour: route disturbance t=29.42 distance_m=28.43"
        result, _ = b.inspect(lines[:-1] + [gap, drift, lines[-1]], "rush-hour", 150, None)
        self.assertTrue(result["valid"])
        self.assertFalse(result["comparable"])
        self.assertEqual(result["frames"], 1499)
        self.assertEqual(result["disturbances"], [
            {"kind": "script gap", "t": 29.42, "dt": 1.02},
            {"kind": "route", "t": 29.42, "distance_m": 28.43}])
        pause = " INFO benchmark pose world=false inactive_reason=system_pause"
        before = "2027-01-15T07:59:59Z" + pause
        after = "2027-01-15T08:02:30Z" + pause
        during = "2027-01-15T08:02:20.530000Z" + pause
        result, _ = b.inspect([before] + lines[:-1] + [gap, after, lines[-1]], "rush-hour", 150, None)
        self.assertTrue(result["comparable"])
        self.assertEqual(len(result["disturbances"]), 1)
        result, _ = b.inspect(lines[:-1] + [during, lines[-1]], "rush-hour", 150, None)
        self.assertTrue(result["valid"])
        self.assertFalse(result["comparable"])
        self.assertEqual(result["frames"], 1499)
        self.assertEqual(result["disturbances"], [{"kind": "system pause", "t": 140.53}])
        unscored = lines[-1].replace("benchmark end complete", "benchmark end Rush Hour missed action")
        result, _ = b.inspect(lines[:-1] + [unscored], "rush-hour", 150, None)
        self.assertEqual(result["frames"], 1499)
        self.assertFalse(result["valid"])
        self.assertFalse(result["comparable"])
        self.assertEqual(result["disturbances"], [dict(kind="missed action")])
        for event, expected in (
                ("missed charge t=85.6 placed=2 expected=3",
                 dict(kind="missed charge", t=85.6, placed=2, expected=3)),
                ("missed pistol burst t=92.01 aim=89.25",
                 dict(kind="missed pistol burst", t=92.01, aim=89.25))):
            missed = "2027-01-15T08:01:32Z WARN Rush hour: " + event
            result, _ = b.inspect(lines[:-1] + [missed, unscored], "rush-hour", 150, None)
            self.assertEqual(result["frames"], 1499)
            self.assertFalse(result["valid"])
            self.assertFalse(result["comparable"])
            self.assertEqual(result["disturbances"], [expected])
        del lines[40]
        result, _ = b.inspect(lines, "rush-hour", 150, None)
        self.assertFalse(result["valid"])

    def test_series_s_requires_actual_uncapped_720p_and_hardware_rt(self):
        lines = [line.replace("Xbox Series X", "Xbox Series S").replace("input=1920x1080", "input=1280x720")
                 for line in list(take())[:7]]
        lines.extend(["settings the title's first settings apply: ours put in: frame_rate 0 (the title's 30)",
                      "swap chain: presenting to a window vsync=false sync_interval=0"])
        start = dt.datetime(2027, 1, 15, 8, tzinfo=dt.timezone.utc)
        for i in range(1, 1501):
            t = start + dt.timedelta(milliseconds=i * 100)
            lines.append(f"{t.isoformat()} WARN hitch: frame interval exceeded threshold dt_ms=100 draws=4000")
        lines.append("2027-01-15T08:02:32Z INFO benchmark end complete")
        def score(rows):
            return b.inspect(rows, b.RUSH_HOUR, 150, None, series_s=True)[0]
        result = score(lines)
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual(result["preset"], dict(console="Series S", render="1280x720", output="1920x1080",
                                                 fps_cap=0, upscaler="MetalFX", frame_generation="off",
                                                 ray_tracing="hardware"))
        session = b.Session(self.home, None, None, None, rush_hour=True)
        limits = {"profile": "16", "card_mib": 8192, "stream_mib": 2048}
        session.configure({}, series_s=True, memory=limits, draw_distance=70)
        self.assertFalse(b.inspect(lines, b.RUSH_HOUR, 150, None, series_s=True, draw_distance=70)[0]["valid"])
        scaled = [l.replace("frame_rate 0", "frame_rate 0, draw_scale 70%") for l in lines]
        self.assertFalse(b.inspect(scaled, b.RUSH_HOUR, 150, None, series_s=True, draw_distance=90)[0]["valid"])
        log = session.run / "game.log"
        log.write_text("\n".join(scaled))
        session.finish(log, "binary")
        saved = json.loads((session.run / "result.json").read_text())["result"]
        self.assertEqual(saved["preset"]["memory"], limits)
        self.assertEqual(saved["preset"]["draw_distance_pct"], 70)
        for before, after in [("Xbox Series S", "Xbox Series X"), ("frame_rate 0", "frame_rate 30"),
                              ("vsync=false", "vsync=true"), ("sync_interval=0", "sync_interval=1"),
                              ("input=1280", "input=1920"), ("output=1920", "output=1280"),
                              ("generated=0", "generated=2"), ("recorded=1", "recorded=0")]:
            with self.subTest(before=before):
                self.assertFalse(score([line.replace(before, after) for line in lines])["valid"])

    def test_rush_hour_named_seed_is_verified_and_read_only(self):
        take = self.home / "benchmarks" / "default"
        seed = take / "seed"
        seed.mkdir(parents=True)
        (seed / "progress").write_text("frozen")
        (take / "reference.json").write_text(json.dumps({"seed_sha256": b.fingerprint(seed)}))
        session = b.Session(self.home, "default", None, None, rush_hour=True)
        self.assertEqual((session.data / "progress").read_text(), "frozen")
        self.assertEqual(set(take.iterdir()), {seed, take / "reference.json"})
        (seed / "progress").write_text("changed")
        with self.assertRaisesRegex(ValueError, "save has changed"):
            b.Session(self.home, "default", None, None, rush_hour=True)

    def test_rush_hour_1440p_framegen_separates_game_intervals_from_presents(self):
        session = b.Session(self.home, None, None, None, rush_hour=True)
        session.configure({"LARP_RESOLUTION": "2304x1440", "LARP_FRAME_GENERATION": "2x"})
        lines = [line.replace("1920x1080", "2304x1440").replace("frame_generation=off", "frame_generation=2x")
                 for line in list(take())[:6]]
        lines.append('2027-01-15T08:00:00Z INFO macOS frame interpolation succeeded backend="MetalFX"')
        start = dt.datetime(2027, 1, 15, 8, tzinfo=dt.timezone.utc)
        for i in range(1, 1501):
            stamp = (start + dt.timedelta(milliseconds=i * 100)).isoformat()
            lines.append(f"{stamp} WARN hitch: frame interval exceeded threshold dt_ms=100 draws=4000")
            if i % 10 == 0:
                lines.append(f"{stamp} INFO macOS frame rates real=10 generated=9 frames=10 seconds=1 dxr_builds_recorded=10")
        lines.append("2027-01-15T08:02:32Z INFO benchmark end complete")
        logfile = session.run / "game.log"
        logfile.write_text("\n".join(lines))
        session.finish(logfile, "binary")
        result = json.loads((session.run / "result.json").read_text())["result"]
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual(result["preset"]["render"], "2304x1440")
        self.assertEqual(result["preset"]["output"], "2304x1440")
        self.assertEqual(result["preset"]["frame_generation"], "2x")
        self.assertEqual(result["frames"], 1499)
        self.assertEqual(result["presentation"]["native_fps"], 10)
        self.assertEqual(result["presentation"]["generated_fps"], 9)
        self.assertEqual(result["presentation"]["present_fps"], 19)
        for before, after in [('backend="MetalFX"', 'backend="MVFG"'), ("generated=9", "generated=0"),
                              ("input=2304x1440", "input=1920x1080"), ("output=2304", "output=2560"),
                              ("frames=10", "frames=19"), ("frame_generation=2x", "frame_generation=off")]:
            with self.subTest(before=before):
                changed = [line.replace(before, after) for line in lines]
                result, _ = b.inspect(changed, "rush-hour", 150, None, resolution="2304x1440", frame_generation="2x")
                self.assertFalse(result["valid"])

    def test_rush_hour_takes_any_output_size_and_checks_the_render_scale(self):
        for output, scale, seen, valid in [("3840x2160", "0.5", "1920x1080", True), ("3440x1440", "1.0", "3440x1440", True),
                                           ("3440x1440", "0.66666667", "2292x960", True), ("5120x1440", "1.0", "5120x1440", True),
                                           ("3840x2160", "0.5", "1280x720", False), ("3440x1440", "1.0", "3438x1440", False)]:
            with self.subTest(output=output, scale=scale, seen=seen):
                session = b.Session(self.home, None, None, None, rush_hour=True)
                session.configure({"LARP_RESOLUTION": output, "LARP_UPSCALER_SCALE": scale})
                lines = [line.replace("input=1920x1080", f"input={seen}").replace("output=1920x1080", f"output={output}")
                         for line in list(take())[:6]]
                start = dt.datetime(2027, 1, 15, 8, tzinfo=dt.timezone.utc)
                lines += [f"{(start + dt.timedelta(milliseconds=i * 100)).isoformat()} WARN hitch: frame interval exceeded threshold "
                          "dt_ms=100 draws=4000" for i in range(1, 1501)]
                lines.append("2027-01-15T08:01:00Z INFO macOS frame rates real=10 generated=0 frames=10 seconds=1 dxr_builds_recorded=10")
                lines.append("2027-01-15T08:02:32Z INFO benchmark end complete")
                result, _ = b.inspect(lines, "rush-hour", 150, None, resolution=session.resolution, render_scale=session.render_scale)
                missing = [r for r in result["reasons"] if r.startswith("Missing Series X")]
                self.assertEqual(not missing, valid, result["reasons"])
                if valid:
                    self.assertEqual((result["preset"]["render"], result["preset"]["output"]), (seen, output))
        for env in ({"LARP_RESOLUTION": "wide"}, {"LARP_UPSCALER_SCALE": "0.2"}):
            with self.assertRaisesRegex(ValueError, "Only Series X Rush Hour"):
                b.Session(self.home, None, None, None, rush_hour=True).configure(env)

    def test_incomplete_run_keeps_gpu_fault_and_route_reason(self):
        lines = ["[ERROR] ExecuteCL MTL4 completion error", "kIOGPUCommandBufferCallbackErrorPageFault",
                 "2027-01-15T08:00:00Z INFO benchmark begin 999",
                 "2027-01-15T08:00:18Z INFO benchmark end Rush Hour interrupted"]
        with self.assertRaisesRegex(ValueError, r"incomplete .*Rush Hour interrupted, GPU failure .*address fault"):
            b.inspect(lines, "rush-hour", 150, None)
        with self.assertRaisesRegex(ValueError, r"incomplete \(Rush Hour interrupted\)"):
            b.inspect(lines[2:], "rush-hour", 150, None)

    def test_gpu_fault_at_load_or_after_timing_invalidates_complete_run(self):
        for fault in ("[ERROR] ExecuteCL MTL4 completion error", "kIOGPUCommandBufferCallbackErrorPageFault"):
            # A post-window GPU failure can follow the closing interval.
            for lines in ([fault, *take()], [*take(), "2027-01-15T08:00:07Z INFO benchmark pose", fault]):
                result, _ = b.inspect(lines, "drive", 6, None)
                self.assertFalse(result["valid"])
                self.assertFalse(result["comparable"])
                self.assertTrue(any("GPU failure" in reason for reason in result["reasons"]))

    def test_visuals_only_on_replay_and_never_eligible_for_timing(self):
        session = self.record()
        recording = {}
        session.configure(recording, visuals=True, motion=True)
        self.assertNotIn("LARP_CAPTURE", recording)
        self.assertNotIn("LARP_CAPTURE_FRAMES", recording)
        session.reference = {"route": "drive"}
        normal = {}
        session.configure(normal, motion=True)
        self.assertNotIn("LARP_CAPTURE", normal)
        self.assertNotIn("LARP_CAPTURE_FRAMES", normal)
        direct = {"LARP_ONE_QUEUE": "1", "LARP_HEAP_DIRECT": "1", "LARP_OBJECT_DIRECT": "1",
                  "LARP_MACOS_RT_SPECIALIZE": "1", "LARP_MACOS_RT_VERTEX_COPY": "1", "LARP_MACOS_BARRIER_LOOKAHEAD": "1",
                  "LARP_MACOS_FOLIAGE": "1", "LARP_MACOS_FOLIAGE_V2": "1",
                  "LARP_TEXTURE_AT_CACHE": "1", "LARP_PIXEL_WAVE_SKIP": "1", "LARP_WATER_TAPS": "1",
                  "LARP_SUN_TILE_PACK": "1",
                  "LARP_MACOS_NATIVE_F16": "widen", "LARP_THIN_THREADS": "6",
                  "LARP_THIN_PRIORITY": "normal", "LARP_DSTORAGE_WORKERS": "8",
                  "LARP_MACOS_HITCH_REPLAY": "history", "LARP_INFLATE": "libdeflate"}
        session.configure(direct.copy())
        self.assertEqual(session.experiments, direct)
        session.configure({"LARP_MACOS_NATIVE_F16": "color"})
        self.assertEqual(session.experiments["LARP_MACOS_NATIVE_F16"], "color")
        streaming = {"LARP_HEAP_COALESCE": "1", "LARP_HEAP_GAP": "4096", "LARP_RT_FAST_TRACE": "all",
                     "D3DM_SAMPLE_NAN_TO_ZERO": "0", "D3DM_MIN_LOD_CLAMP": "0", "D3DM_FLUSH_POS_INF_TO_NAN": "1"}
        session.configure(streaming.copy())
        self.assertEqual(session.experiments, streaming)
        replay = {"LARP_MACOS_FAST_RCP": "1", "LARP_MACOS_NATIVE_F16": "extended",
                  "LARP_MACOS_FOLIAGE": "1", "LARP_MACOS_EC_RECORDS": "1",
                  "LARP_BARRIER_PRUNE": "1", "VODKA_BATCH_READBACKS": "1",
                  "LARP_MESH_DECLARED_PRUNE": "1", "LARP_MACOS_MESH_PACK": "1", "LARP_MACOS_MESH_DEPTH": "1",
                  "LARP_MACOS_SAT_MUL": "1", "LARP_MACOS_LATE_SRV": "1", "LARP_MACOS_WAVE_PAIR": "1", "LARP_MACOS_MASK32": "1"}
        replay.update(LARP_SHADER_PROFILES="*=wideloads", LARP_MACOS_VIEW_SCAN="1")
        session.configure(replay, visuals=True, motion=True)
        self.assertEqual(session.experiments["LARP_SHADER_PROFILES"], "*=wideloads")
        self.assertEqual(session.experiments["LARP_MACOS_VIEW_SCAN"], "1")
        self.assertEqual(replay["LARP_CAPTURE_FRAMES"], "24")
        self.assertEqual(session.experiments["VODKA_BENCHMARK_MOTION"], "1")
        folder = session.run / "visuals"
        self.assertTrue(folder.is_dir())
        self.assertEqual(replay["LARP_CAPTURE"], b.win_path(folder))
        self.assertEqual(replay["LARP_CAPTURE_FULLRES"], "1")
        self.assertEqual(session.experiments["LARP_MACOS_FAST_RCP"], "1")
        self.assertEqual(session.experiments["LARP_MACOS_NATIVE_F16"], "extended")
        self.assertEqual(session.experiments["LARP_MACOS_FOLIAGE"], "1")
        self.assertEqual(session.experiments["LARP_MACOS_EC_RECORDS"], "1")
        self.assertEqual(session.experiments["VODKA_BATCH_READBACKS"], "1")
        for key in ("LARP_MESH_DECLARED_PRUNE", "LARP_MACOS_MESH_PACK", "LARP_MACOS_MESH_DEPTH",
                    "LARP_MACOS_SAT_MUL", "LARP_MACOS_LATE_SRV", "LARP_MACOS_WAVE_PAIR", "LARP_MACOS_MASK32"):
            self.assertEqual(session.experiments[key], "1")
        result = dict(start="2027-01-15T08:00:00Z", end="2027-01-15T08:00:06Z",
                      comparable=True, reasons=[])
        b.check_conditions(result, session.run / "game.host.jsonl", session.experiments)
        self.assertFalse(result["comparable"])
        self.assertIn("Diagnostic frame capture enabled", result["reasons"])

    def test_frame_export_and_host_evidence_only_during_drive(self):
        session = self.record()
        session.seconds = 6
        session.configure({"LARP_MACOS_RT_REUSE": "1", "LARP_PHOTO_DIR": "private"})
        logfile = session.run / "game.log"
        logfile.write_text("\n".join(take()))
        sidecar = logfile.with_suffix(".host.jsonl")
        sidecar.write_text("".join(json.dumps(dict(utc=f"2027-01-15T08:00:0{t}+00:00",
                         heat=min(t, 2), pressure=1, compressed=1, competing=[name], swap_out=t * 2**20)) + "\n"
                         for t, name in [(1, "rustc"), (2, "rustc"), (5, "rustc"), (6, "cargo")]))
        session.finish(logfile, "binary")
        report = json.loads((session.destination / session.run.name / "result.json").read_text())
        self.assertEqual(report["experiments"], {"LARP_MACOS_RT_REUSE": "1"})
        result = report["result"]
        self.assertTrue(result["valid"])
        self.assertFalse(result["comparable"])
        self.assertEqual(result["host"]["competing"], ["rustc"])
        self.assertEqual(result["host"]["peaks"]["heat"], 2)
        self.assertEqual(result["host"]["swap_out_bytes"], 2**20)
        self.assertTrue(any("swapped out 1.00 MiB" in s for s in result["reasons"]))
        self.assertIn("Thermal pressure reached level 2 during gameplay", result["reasons"])
        with (session.destination / session.run.name / "frames.csv").open() as stream:
            frames = list(csv.DictReader(stream))
        self.assertEqual(len(frames), result["frames"])
        self.assertEqual(frames[0]["ms_per_1000_draws"], "")
        self.assertEqual(frames[1]["draws"], "102")
        self.assertAlmostEqual(float(frames[1]["ms_per_1000_draws"]), 33300 / 102, places=4)

    def test_require_active_console_real_frames_and_gameplay(self):
        result, events = b.inspect(take(), "drive", 6, None)
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual(events, "0 0 0 1 0 0 0 0\n")
        for before, after in [("Xbox Series X", "Xbox Series S"), ("generated=0", "generated=2"),
                              ("input=1920", "input=1280"), ("recorded=1", "recorded=0"),
                              ("07:59:50", "07:59:59")]:
            result, _ = b.inspect([l.replace(before, after) for l in take()], "drive", 6, None)
            self.assertFalse(result["valid"])

    def test_dropped_inputs_or_interrupted_game(self):
        for before, after in [("pad 999", "pad 1000"), ("recorded 1", "recorded 2"),
                              (" 0 0 1 0", " 0 0 nan 0"), ("settings", "[logging: dropped 1 events]")]:
            with self.assertRaises(ValueError):
                b.extract([l.replace(before, after) for l in take()], 999, 6)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            b.inspect(list(take())[:-1], "drive", 6, None)

    def test_first_pedal_excludes_loading_and_buttons_but_preserves_replay(self):
        events = "0 8 0 0 0 0 0 0\n2000000 0 1 0 0 0 0 0\n"
        lines = [l.replace("08:00:00Z INFO macOS", "08:00:03Z INFO macOS") for l in take()]
        result, replay = b.inspect(lines, "drive", 6, None, events)
        self.assertTrue(result["valid"], result["reasons"])
        self.assertEqual((result["recorded_seconds"], result["seconds"], result["frames"]), (6, 4, 120))
        self.assertEqual(replay, events)
        self.assertEqual(b.movement_offset("500000 0 0 0 0 0.6 0 0", "run"), 0.5)

    def test_fixed_opening_cannot_rescue_a_diverged_drive(self):
        lines = list(take())[:-2]
        for line in log(offset=72):
            plain = b.rates.plain_line(line)
            stamp, text = plain.split(" ", 1)
            later = b.rates.timestamp(stamp) + dt.timedelta(seconds=6)
            lines.append(later.isoformat() + " " + text)
        lines.extend(list(take())[-2:])
        reference, events = b.inspect(lines, "drive", 12, None)
        self.assertTrue(reference["valid"])
        self.assertEqual(reference["opening"]["frames"], 300)
        self.assertEqual(reference["opening"]["draws"]["frames"], 299)
        # Blocked by traffic at t=10, the last two seconds stop matching.
        changed = [s.replace("x=126.000", "x=100.000").replace("x=132.000", "x=90.000")
                    .replace("x=138.000", "x=80.000") for s in lines]
        result, _ = b.inspect(changed, "drive", 12, reference, events)
        self.assertEqual(result["opening_max_drift_m"], 0)
        self.assertEqual(result["opening"], reference["opening"])
        self.assertTrue(result["valid"])
        self.assertFalse(result["comparable"])

    def test_save_isolation_and_retry(self):
        first = self.record()
        (first.data / "progress").write_text("autosave")
        self.assertEqual(self.save.read_text(), "story")
        self.assertEqual((first.seed / "progress").read_text(), "story")
        session = self.record()
        self.assertNotEqual(first.run, session.run)
        with self.assertRaises(ValueError):
            b.Session(self.home, "../data", "drive", 36)
        (self.save.parent/"link").symlink_to(self.save)
        with self.assertRaisesRegex(ValueError, "links"):
            self.record()
