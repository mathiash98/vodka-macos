"""A private, reproducible Series X run. Never load a route into regular play."""
import csv
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import shutil
import time
import tempfile

import benchmark_clocks
import benchmark_score
from benchmark_score import RUSH_HOUR
import host_pressure
import rates

# PengVIn's 8-second warmup and 2-second cooldown fall outside this window.
RUSH_SECONDS = 150

# D3DMetal reads these at device creation. Keep explicit zeroes in the run
# record so a replay with relaxed sampling rules cannot look like a control.
SAMPLING_FLAGS = ("D3DM_SAMPLE_NAN_TO_ZERO", "D3DM_MIN_LOD_CLAMP", "D3DM_FLUSH_POS_INF_TO_NAN")

EXPERIMENTS = (*SAMPLING_FLAGS, "LARP_CARD_TIMES", "LARP_MACOS_NATIVE_F16", "LARP_MACOS_PAGE_READS",
               "LARP_MACOS_DIRECT_RECORDS", "LARP_MACOS_FIRST_USE", "LARP_MACOS_NATIVE_PREWARM",
               "LARP_MACOS_SHARED_PSO", "LARP_SHARPEN_RCAS_TILE", "LARP_MACOS_RT_REUSE",
               "LARP_MACOS_RT_COPIES", "LARP_MACOS_SHARE_STATES", "LARP_BARRIER_PRUNE",
               "LARP_MACOS_FAST_RCP", "LARP_CLZERO_STATS",
               "LARP_IDLE_THREADS", "LARP_HEAP_SCATTER", "LARP_MACOS_RT_SPECIALIZE", "LARP_NO_LIVE_QUADS",
               "LARP_MACOS_RT_VERTEX_COPY", "LARP_MACOS_BARRIER_LOOKAHEAD",
               "LARP_MACOS_GI_PROBES", "LARP_SUBMIT_AHEAD", "LARP_CARRIERS", "LARP_MACOS_FOLIAGE_V2", "LARP_TEXTURE_AT_CACHE",
               "LARP_PIXEL_WAVE_SKIP", "LARP_WATER_TAPS", "LARP_SUN_TILE_PACK", "LARP_MACOS_VIEW_SCAN", "LARP_MACOS_SPLIT_UNORM",
               "LARP_MACOS_FOLIAGE", "LARP_MACOS_EC_RECORDS", "VODKA_BATCH_READBACKS",
               "LARP_MESH_DECLARED_PRUNE", "LARP_MACOS_MESH_PACK", "LARP_MACOS_MESH_DEPTH",
               "LARP_MACOS_SAT_MUL", "LARP_MACOS_LATE_SRV", "LARP_MACOS_WAVE_PAIR", "LARP_MACOS_MASK32", "LARP_ONE_QUEUE", "LARP_HEAP_DIRECT", "LARP_OBJECT_DIRECT")


def fingerprint(folder):
    digest = hashlib.sha256()
    files = 0
    if folder.is_symlink() or not folder.is_dir():
        raise ValueError("Expected a local save directory")
    for path in sorted(folder.rglob("*")):
        if path.is_symlink() or not (path.is_file() or path.is_dir()):
            raise ValueError("The benchmark requires a save without links or special files")
        if path.is_file():
            files += 1
            digest.update(path.relative_to(folder).as_posix().encode() + b"\0")
            digest.update(hashlib.sha256(path.read_bytes()).digest())
    if not files:
        raise ValueError("Play and save once before recording a benchmark")
    return digest.hexdigest()


def extract(lines, start_us, seconds):
    events = []
    last = -1
    expected = None
    for line in lines:
        if "benchmark recorded " in line:
            expected = int(line.split()[-1])
        if "[logging: dropped" in line:
            raise ValueError("Dropped log events while recording")
        if "benchmark pad " not in line:
            continue
        us, *values = line.partition("benchmark pad ")[2].split()
        offset = int(us) - start_us
        if not 0 <= offset < seconds * 1_000_000:
            continue
        if (offset <= last or not events and offset != 0 or len(values) != 7
                or not 0 <= int(values[0]) <= 0x3fff or len(events) >= 100_000
                or any(not (0 if i < 2 else -1) <= float(v) <= 1 for i, v in enumerate(values[1:]))):
            raise ValueError("Malformed gamepad log")
        last = offset
        events.append(f"{offset} {' '.join(values)}\n")
    if not events or len(events) != expected:
        raise ValueError("Incomplete gamepad recording")
    return "".join(events)


def movement_offset(events, route):
    # Keep the recorded timing (including camera and button setup), but
    # exclude time parked before the first deliberate pedal or stick input.
    for row in events.splitlines():
        us, _, lt, rt, x, y, _, _ = row.split()
        effort = max(float(lt), float(rt)) if route == "drive" else float(x)**2 + float(y)**2
        if effort >= (0.25 if route == "drive" else 0.25**2):
            return int(us) / 1_000_000
    raise ValueError("No movement input in recording")


def interpolation_counts(lines, start, end):
    """Verify one native interval per game frame, independent of the MetalFX pacer."""
    # Meter::frame logs a hitch row per title present, even when the pacer
    # submits two pictures. Check the count between consecutive rate reports.
    # The first and last partial seconds are outside this output sample.
    previous = None
    hitches = native = real = generated = 0
    elapsed = 0.
    for line in lines:
        if benchmark_score.HITCH in line:
            hitches += 1
        if "macOS frame rates " not in line:
            continue
        stamp = rates.timestamp(line.split()[0]).timestamp()
        if stamp >= end:
            break
        if previous is not None and previous >= start:
            fields = dict(benchmark_score.FIELD.findall(line))
            try:
                game, shown, extra = (int(fields[k]) for k in ("frames", "real", "generated"))
                duration = float(fields["seconds"])
            except (KeyError, ValueError):
                return None
            if (game != hitches or min(game, shown, extra) <= 0
                    or not 0 < duration <= stamp - previous + .025):
                return None
            native += game
            real += shown
            generated += extra
            elapsed += duration
        previous, hitches = stamp, 0
    # Disallow a one-off interpolated loading frame or incomplete telemetry.
    if not elapsed or elapsed < end - start - 2.5:
        return None
    return dict(seconds=round(elapsed, 6), native_frames=native, real_presents=real,
                generated_presents=generated, native_fps=round(native / elapsed, 3),
                generated_fps=round(generated / elapsed, 3), present_fps=round((real + generated) / elapsed, 3))


def scaled_size(output, scale):
    return "x".join(str(round(int(side) * scale)) for side in output.split("x"))


def inspect(lines, route, seconds, reference, playback=None, *, frame_rows=None,
            resolution="1920x1080", frame_generation="off", series_s=False, draw_distance=None, render_scale=1.0):
    lines = [rates.plain_line(line) for line in lines]
    # Metal may recover at load and keep presenting. Report the fault even
    # if the route controller later stops before there is a score to reject.
    failure = ""
    try:
        for _ in rates.checked_lines(lines):
            pass
    except rates.GPUFailure:
        failure = ("GPU failure (address fault)" if any("kIOGPUCommandBufferCallbackErrorPageFault" in line
                                                        for line in lines) else "GPU failure")
    starts = [line for line in lines if "benchmark begin " in line]
    # This terminal marker is emitted only after the full drive and cooldown.
    # Keep the measurements even if the individual warnings were filtered.
    missed_action = route == RUSH_HOUR and any("benchmark end Rush Hour missed action" in line for line in lines)
    if len(starts) != 1 or not (missed_action or any("benchmark end complete" in line for line in lines)):
        stop = next((line.partition("benchmark end ")[2].strip() for line in lines if "benchmark end " in line), "game closed")
        if failure:
            stop = f"{stop}, {failure}"
        raise ValueError(f"Benchmark incomplete ({stop}). No score saved.")
    start = rates.timestamp(starts[0].split()[0]).timestamp()
    start_us = int(starts[0].split()[-1])
    if route == RUSH_HOUR:
        ends = [line for line in lines if "benchmark end " in line]
        if (len(ends) != 1 or seconds != RUSH_SECONDS
                or rates.timestamp(ends[0].split()[0]).timestamp() - start < seconds):
            raise ValueError("Incomplete Rush Hour measurement. No score saved.")
        events, skip = None, 0
    else:
        events = playback if playback is not None else extract(lines, start_us, seconds)
        skip = movement_offset(events, route)
    if skip < 0 or seconds - skip < 2:
        raise ValueError("Too little driving or running after the first input")
    result = benchmark_score.score(lines, start + skip, start + seconds, route, reference,
                                   frame_rows=frame_rows)
    result.update(recorded_seconds=seconds, lead_in_seconds=skip,
                  start=dt.datetime.fromtimestamp(start + skip, dt.timezone.utc).isoformat(),
                  end=dt.datetime.fromtimestamp(start + seconds, dt.timezone.utc).isoformat())
    rates_in_run = [line for line in lines if "macOS frame rates " in line
                    and start + skip <= rates.timestamp(line.split()[0]).timestamp() < start + seconds]
    console = "Series S" if series_s else "Series X"
    render = "1280x720" if series_s else scaled_size(resolution, render_scale)
    result["preset"] = dict(console=console, render=render, output=resolution,
                            upscaler="MetalFX", fps_cap=0 if series_s else 30, ray_tracing="hardware",
                            frame_generation=frame_generation)

    def reject(reason):
        result["valid"] = result["comparable"] = False
        if reason not in result["reasons"]:
            result["reasons"].append(reason)

    if failure:
        reject(f"{failure} during this launch. Discard the run.")
    if route == RUSH_HOUR:
        # Keep every elapsed frame, even when the car needs time to catch up.
        # A script gap is a timing observation. A route miss changes the workload.
        result["disturbances"] = []
        for line in lines:
            # A title pause can let the route clock advance while the car stops.
            # Ignore loading and cooldown samples outside the measured drive.
            if "benchmark pose " in line and "inactive_reason=system_pause" in line:
                elapsed = rates.timestamp(line.split()[0]).timestamp() - start
                if 0 <= elapsed < seconds:
                    result["disturbances"].append(dict(kind="system pause", t=round(elapsed, 6)))
                continue
            if "Rush hour: route disturbance" in line:
                kind = "route"
            elif "Rush hour: gap between script ticks" in line:
                kind = "script gap"
            elif "Rush hour: missed pistol burst" in line:
                kind = "missed pistol burst"
                reject("Rush Hour missed a scripted pistol burst")
            elif "Rush hour: missed charge" in line:
                kind = "missed charge"
                reject("Rush Hour missed a scripted charge")
            else:
                continue
            fields = {k: float(v) for k, v in re.findall(
                r"\b(t|dt|distance_m|lost_kmh|fast_seconds|aim|placed|expected)=([0-9]+(?:\.[0-9]+)?)\b", line)}
            result["disturbances"].append(dict(kind=kind, **fields))
        kinds = {event["kind"] for event in result["disturbances"]}
        if missed_action and not kinds & {"missed pistol burst", "missed charge"}:
            result["disturbances"].append(dict(kind="missed action"))
            reject("Rush Hour missed a scripted action")
        if "route" in kinds:
            result["reasons"].append("Rush Hour route disturbed")
        if "system pause" in kinds:
            result["reasons"].append("Game paused during Rush Hour")
        if kinds & {"route", "system pause"}:
            result["comparable"] = False
    evaluated = [line for line in lines if "MetalFX: first frame evaluated " in line]
    sizes = re.search(rf"\binput=(\d+)x(\d+) output={resolution}\b", evaluated[0]) if len(evaluated) == 1 else None
    # The title rounds a scaled render size itself, so allow a few pixels. Native has to be exact.
    slack = 0 if series_s or render_scale == 1 else 8
    rendered = (sizes and all(abs(int(got) - int(want)) <= slack for got, want in zip(sizes.groups(), render.split("x")))
                and rates.timestamp(evaluated[0].split()[0]).timestamp() <= start - 3)
    if rendered:
        result["preset"]["render"] = f"{sizes[1]}x{sizes[2]}"
    if not (any(line.startswith("console ") and f"Xbox {console}" in line for line in lines)
            and rendered
            and any("host ray tracing: on" in line for line in lines)
            and any(re.search(rf"\bframe_generation={frame_generation}\b", line) for line in lines)
            and any(re.search(r"\bdxr_builds_recorded=[1-9]", line) for line in rates_in_run)):
        reject(f"Missing {console} {render} to {resolution}, hardware RT or frame generation evidence")
    if series_s:
        applied = [line for line in lines if "the title's first settings apply" in line]
        # Use the title's applied setting even when it came from a saved F10 choice.
        scales = [int(m[1]) for line in applied if (m := re.search(r"\bdraw_scale (\d+)%", line))]
        if scales:
            result["preset"]["draw_distance_pct"] = scales[0]
        if ((scales and any(value != scales[0] for value in scales))
                or (draw_distance is not None and scales != [draw_distance])):
            reject("Series S draw distance did not match the requested preset")
        swaps = [line for line in lines if "swap chain: presenting to a window" in line]
        if (route != RUSH_HOUR or resolution != "1920x1080"
                or not applied or not all(re.search(r"\bframe_rate 0\b", line) for line in applied)
                or not swaps or not all(re.search(r"\bvsync=false sync_interval=0\b", line) for line in swaps)):
            reject("Series S requires uncapped Rush Hour with VSync off")
    if frame_generation == "2x":
        counts = interpolation_counts(lines, start + skip, start + seconds)
        if counts is None:
            reject("Missing generated output or unverified native frame intervals with frame generation")
        else:
            result["presentation"] = counts
        successes = [line for line in lines if "macOS frame interpolation succeeded" in line]
        if (not successes or not all(re.search(r'\bbackend="?MetalFX\b', line) for line in successes)
                or any("switching to MVFG" in line or "frame generation is off for the rest" in line
                       for line in lines)):
            reject("MetalFX 2x unavailable or switched to another generator")
    elif not all(re.search(r"\bgenerated=0\b", line) for line in rates_in_run):
        reject("Expected zero generated frames")
    # Traffic can change the route at an intersection. Keep a fixed opening
    # split for diagnosis without changing the complete run's verdict.
    split = benchmark_score.OPENING_SECONDS
    if result["valid"] and result["seconds"] > split:
        opening = benchmark_score.score(lines, start + skip, start + skip + split, route)
        if opening["valid"]:
            result["opening"] = {k: opening[k] for k in (
                "seconds", "frames", "fps", "distance_m", "p95_ms", "p99_ms", "worst_ms",
                "over_250_ms", "over_1000_ms", "draws")}
    return result, events


def check_conditions(result, path, experiments):
    """Keep standalone scores when a profiler or another app could affect timing."""
    report = dict(start=result["start"], end=result["end"], worst_logged=[])
    try:
        host_pressure.correlate(path, report, benchmark=True)
    except (OSError, ValueError, TypeError, KeyError):
        result["host"] = None
    else:
        result["host"] = report["host"]
    host = result["host"]
    if not host or not host["process_samples"]:
        result["reasons"].append("Host process sampling unavailable")
    elif host["competing"]:
        result["reasons"].append("Other processes observed during gameplay: " + ", ".join(host["competing"]))
    heat = host["peaks"].get("heat") if host else None
    if heat is None:
        result["reasons"].append("Thermal pressure unavailable during gameplay")
    elif heat:
        result["reasons"].append(f"Thermal pressure reached level {heat} during gameplay")
    if host and host.get("swap_out_bytes"):
        result["reasons"].append(f"System swapped out {host['swap_out_bytes'] / 2**20:.2f} MiB during gameplay")
    if experiments.get("LARP_CLZERO_STATS") == "1":
        result["reasons"].append("Console instruction counters enabled")
    if experiments.get("LARP_CARD_TIMES") == "1":
        result["reasons"].append("GPU timing diagnostic enabled")
    if experiments.get("VODKA_BENCHMARK_VISUALS") == "1":
        result["reasons"].append("Diagnostic frame capture enabled")
    if result["reasons"]:
        result["comparable"] = False


def win_path(path):
    return "Z:" + str(path).replace("/", "\\")


def file_digest(path):
    """Detect accidental edits to a recorded input file before playing it."""
    if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= 16_000_000:
        raise ValueError(f"Missing or invalid benchmark file {path}")
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Session:
    def __init__(self, home, name, record, seconds, *, rush_hour=False):
        if name is not None and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}", name):
            raise ValueError("Use a simple benchmark name containing only letters, numbers, - and _")
        root = home / "benchmarks"
        self.destination = self.folder = root / (".rush-hour" if rush_hour else name or "default")
        if root.is_symlink() or self.folder.is_symlink():
            raise ValueError("Benchmark folders cannot be links")
        root.mkdir(mode=0o700, exist_ok=True)
        if rush_hour:
            if record or seconds is not None:
                raise ValueError("Rush Hour uses a fixed route and duration")
            self.folder.mkdir(mode=0o700, exist_ok=True)
        elif record:
            if self.destination.exists():
                raise ValueError("Recording already exists. Choose another --name to keep both.")
            # Publishing a route is the last step. Interrupted takes never
            # occupy the requested name or replace a known working route.
            self.folder = Path(tempfile.mkdtemp(dir=root, prefix=".take-"))
        self.pad = self.folder / "route.pad"
        self.seed = self.folder / "seed"
        self.receipt = self.folder / "reference.json"
        self.reference = None
        self.experiments = {}
        if rush_hour:
            self.route = RUSH_HOUR
            self.seconds = RUSH_SECONDS
            # A named take supplies only the frozen save. Never read its
            # controller input or write a new report into its folder.
            if name is None:
                self.seed = home / "data"
                self.seed_hash = fingerprint(self.seed)
            else:
                take = root / name
                if take.is_symlink():
                    raise ValueError("Benchmark folders cannot be links")
                receipt = take / "reference.json"
                file_digest(receipt)
                self.seed = take / "seed"
                self.seed_hash = json.loads(receipt.read_text())["seed_sha256"]
        elif record:
            self.seconds = seconds if seconds is not None else 36
            if not 10 <= self.seconds <= 600 or record not in ("drive", "run"):
                raise ValueError("Choose drive or run and a duration of 10 to 600 seconds")
            self.route = record
            self.seed_hash = fingerprint(home / "data")
            shutil.copytree(home / "data", self.seed)
        else:
            if seconds is not None:
                raise ValueError("Replay uses the recorded duration. Omit --seconds.")
            if not self.receipt.is_file():
                raise ValueError(f"No recording named {self.folder.name}. Use --benchmark --record drive --name {self.folder.name} first.")
            file_digest(self.receipt)
            saved = json.loads(self.receipt.read_text())
            if saved.get("version") != 1 or file_digest(self.pad) != saved.get("pad_sha256"):
                raise ValueError("Recording format or input file changed")
            self.reference = saved["result"]
            self.route = self.reference["route"]
            if "recorded_seconds" not in self.reference:
                raise ValueError("This route predates driving-only timing. Record again under a new --name.")
            self.seconds = int(self.reference["recorded_seconds"])
            self.seed_hash = saved["seed_sha256"]
            if (not self.reference["valid"] or self.route not in ("run", "drive")
                    or not 10 <= self.seconds <= 600 or self.seconds != self.reference["recorded_seconds"]):
                raise ValueError("Invalid benchmark reference")
        if fingerprint(self.seed) != self.seed_hash:
            raise ValueError("The starting save has changed")
        self.run = self.folder / f"run-{time.time_ns()}"
        self.run.mkdir(mode=0o700)
        self.data = self.run / "data"
        shutil.copytree(self.seed, self.data)
        if fingerprint(self.data) != self.seed_hash:
            raise ValueError("Benchmark save copy failed verification")

    def configure(self, env, *, visuals=False, guided=False, motion=False, series_s=False,
                  memory=None, draw_distance=None):
        self.memory = memory
        self.draw_distance = draw_distance
        self.series_s = series_s
        self.resolution = env.get("LARP_RESOLUTION", "1920x1080")
        self.frame_generation = env.get("LARP_FRAME_GENERATION", "off")
        self.render_scale = 1.0 if series_s else float(env.get("LARP_UPSCALER_SCALE", "1.0"))
        if (not re.fullmatch(r"[1-9]\d*x[1-9]\d*", self.resolution)
                or series_s and self.resolution != "1920x1080"
                or not 0.33 <= self.render_scale <= 1
                or self.frame_generation not in ("2x", "off")
                or self.route != RUSH_HOUR and (self.resolution != "1920x1080" or self.render_scale != 1
                                                or self.frame_generation != "off")):
            raise ValueError("Only Series X Rush Hour supports another output size, render scale or MetalFX 2x")
        self.experiments = {k: env[k] for k in EXPERIMENTS if env.get(k) in ("0", "1")}
        if env.get("LARP_MACOS_NATIVE_F16") in ("extended", "widen", "color"):
            self.experiments["LARP_MACOS_NATIVE_F16"] = env["LARP_MACOS_NATIVE_F16"]
        if env.get("LARP_HEAP_DIRECT") == "parallel":
            self.experiments["LARP_HEAP_DIRECT"] = "parallel"
        for key in ("LARP_SHADER_PROFILES", "LARP_THIN_THREADS", "LARP_THIN_STEAL_SMALLEST", "LARP_THIN_PRIORITY", "LARP_DSTORAGE_WORKERS", "LARP_INFLATE",
                    "LARP_HEAP_COALESCE", "LARP_HEAP_GAP", "LARP_RT_FAST_TRACE",
                    "LARP_MACOS_FAST_WAIT", "VODKA_PROFILE",
                    "LARP_MACOS_PACING", "LARP_MACOS_INLINE_FG", "LARP_MACOS_COMPOSITE", "LARP_VSYNC",
                    "LARP_MACOS_HITCH_REPLAY", "LARP_MACOS_TRACE_REPLAY", "VODKA_FSR4", "FSR4_FG"):
            if key in env:
                self.experiments[key] = env[key]
        self.cooldown_warning = None
        if env.get("LARP_CARD_TIMES") not in (None, "", "0"):
            self.experiments["LARP_CARD_TIMES"] = "1"
        env.update(LARP_MACOS_BENCHMARK="1", LARP_HITCH_MS="1", LARP_MACOS_ROUTE=self.route,
                   LARP_MACOS_ROUTE_SECONDS=str(self.seconds))
        if self.route == RUSH_HOUR:
            action = "PengVIn Rush Hour"
        elif self.reference is None:
            env["LARP_MACOS_RECORD_PAD"] = "1"
            action = "Record"
        else:
            env["LARP_MACOS_ROUTE_FILE"] = win_path(self.pad)
            if guided and self.route == "drive":
                path = self.run / "steering.txt"
                lead = movement_offset(self.pad.read_text(), self.route)
                with path.open("x") as points:
                    for p in self.reference["samples"]:
                        us = round((p["t"] + lead) * 1_000_000)
                        print(us, p["x"], p["y"], file=points)
                env["LARP_MACOS_GUIDE_FILE"] = win_path(path)
                self.experiments["VODKA_BENCHMARK_GUIDED"] = "1"
            action = "Replay"
        if visuals and (self.reference is not None or self.route == RUSH_HOUR):
            # GPU readbacks change the submission path. Keep screenshots in
            # this run's private folder and exclude its timings from A/B.
            folder = self.run / "visuals"
            folder.mkdir()
            self.experiments["VODKA_BENCHMARK_VISUALS"] = "1"
            env.update(LARP_CAPTURE=win_path(folder), LARP_CAPTURE_FULLRES="1",
                       LARP_CAPTURE_WORLD="1", LARP_CAPTURE_WORLD_EVERY="150")
            # A "now" request in this run's private folder captures a short
            # sequence for motion checks. Never arm captures on a timed run.
            if motion:
                self.experiments["VODKA_BENCHMARK_MOTION"] = "1"
                env["LARP_CAPTURE_FRAMES"] = "24"
        display = "Series S 1280x720 to 1920x1080 uncapped" if series_s else (
            f"Series X {scaled_size(self.resolution, self.render_scale)} to {self.resolution}" if self.render_scale < 1 else f"Series X {self.resolution} native")
        print(f"{action} • {self.route} • {self.seconds} seconds • {display} • "
              f"{'AMD Redstone' if env.get('FSR4_FG') else 'MetalFX'} frame generation {self.frame_generation} • separate save copy", flush=True)

    def finish(self, log, binary):
        with log.open(errors="replace") as stream:
            lines = list(map(rates.plain_line, stream))
        playback = self.pad.read_text() if self.reference else None
        frames = []
        result, events = inspect(lines, self.route, self.seconds, self.reference, playback, frame_rows=frames,
                                 resolution=self.resolution, frame_generation=self.frame_generation,
                                 series_s=self.series_s, draw_distance=self.draw_distance,
                                 render_scale=self.render_scale)
        if self.memory is not None:
            result["preset"]["memory"] = self.memory
        if self.cooldown_warning:
            result["reasons"].append(self.cooldown_warning)
        if self.experiments.get("VODKA_BENCHMARK_GUIDED"):
            updates = [int(line.split()[-1]) for line in lines if "benchmark steering updates " in line]
            if len(updates) != 1 or not updates[0]:
                result["reasons"].append("No verified steering corrections")
            else:
                result["steering_updates"] = updates[0]
        check_conditions(result, log.with_suffix(".host.jsonl"), self.experiments)
        benchmark_clocks.summarize(log, result)
        with (self.run / "frames.csv").open("x", newline="") as stream:
            writer = csv.DictWriter(stream, ("seconds", "frame_ms", "draws", "whole_frame", "ms_per_1000_draws"))
            writer.writeheader()
            writer.writerows(frames)
        report = dict(version=1, binary_sha256=binary, seed_sha256=self.seed_hash,
                      experiments=self.experiments, result=result)
        publish_take = self.route != RUSH_HOUR and self.reference is None and result["valid"]
        if publish_take:
            with self.pad.open("x") as f:
                f.write(events)
            report.update(pad_sha256=file_digest(self.pad), events=len(events.splitlines()))
            with self.receipt.open("x") as f:
                json.dump(report, f, indent=2)
        report_path = self.run / "result.json"
        with report_path.open("x") as f:
            json.dump(report, f, indent=2)
        if publish_take:
            if self.destination.exists() or self.destination.is_symlink():
                raise ValueError("Recording name was taken while the game was running")
            self.folder.rename(self.destination)
            report_path = self.destination / self.run.name / report_path.name
        draws = result["draws"]
        for event in result.get("disturbances", []):
            details = " ".join(f"{k}={v:.3f}" for k, v in event.items() if k != "kind")
            print(f"Rush Hour • {event['kind']} • {details}")
        if result.get("host"):
            peak = result["host"]["peaks"].get("game_footprint_bytes")
            if peak:
                print(f"VODKA process peak during gameplay {peak / 2**30:.2f} GiB", flush=True)
        if "clocks" in result:
            clocks = result["clocks"]
            print(f"GPU median {clocks['gpu_mhz']['median']:,.0f} MHz • "
                  f"{clocks['gpu_active']['median']:.1%} active • "
                  f"{clocks['samples']} clock samples", flush=True)
        if draws["frames"]:
            print(f"{draws['mean_draws_per_frame']:,.0f} draws/frame • "
                  f"{draws['ms_per_1000_draws']:.3f} ms per 1,000 draws • "
                  f"{draws['frames']} whole frames with draws", flush=True)
        if not result["valid"]:
            raise ValueError(f"Unscored benchmark. {'. '.join(result['reasons'])}\nReport: {report_path}")
        if "presentation" in result:
            shown = result["presentation"]
            print(f"MetalFX 2x • {shown['generated_fps']:.2f} generated frames/s • "
                  f"{shown['present_fps']:.2f} successful presents/s over {shown['seconds']:.2f} s", flush=True)
        summary = ("Rush Hour" if self.route == RUSH_HOUR else
                   f"{result['distance_m']:.0f} m after {result['lead_in_seconds']:.2f} s of setup")
        print(f"Measured {result['seconds']:.2f} s • {summary} • "
              f"{result['fps']:.2f} native FPS • "
              f"p95 {result['p95_ms']:.1f} ms • p99 {result['p99_ms']:.1f} ms • "
              f"worst {result['worst_ms']:.1f} ms\n"
              f"Over 250 ms: {result['over_250_ms']}    Over 1 s: {result['over_1000_ms']}\n"
              f"Report: {report_path}", flush=True)
        if not result["comparable"]:
            print("Keep as a standalone run. " + ". ".join(r.rstrip(".") for r in result["reasons"]) + ".")
        elif self.reference is not None:
            print("Route matches reference.")
