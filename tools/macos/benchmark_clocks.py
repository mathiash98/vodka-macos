"""Optional one-second Apple Silicon clock measurements for a private benchmark."""

from contextlib import contextmanager
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import threading

import rates


def reading(line):
    # Retain only timing-related fields. macmon also emits unrelated system
    # data such as network use, battery charge and disk traffic.
    raw = json.loads(line)
    stamp = rates.timestamp(raw["timestamp"])
    if stamp.tzinfo is None:
        raise ValueError("missing clock timezone")
    sample = dict(gpu_mhz=raw["gpu_freq_mhz"], gpu_active=raw["gpu_active_ratio"],
                  gpu_w=raw["gpu_power"], cpu_w=raw["cpu_power"],
                  gpu_c=raw["temp"]["gpu_temp_avg"], cpu_c=raw["temp"]["cpu_temp_avg"])
    if (not all(isinstance(x, (int, float)) and math.isfinite(x) and x >= 0 for x in sample.values())
            or sample["gpu_active"] > 1):
        raise ValueError("missing GPU clock data")
    # Fanless machines and older macmon versions omit this field. Retain
    # numeric fan indices only, regardless of the ordering of sensor rows.
    fans = raw.get("fans")
    if isinstance(fans, list):
        for row in fans:
            if not isinstance(row, dict):
                continue
            name, rpm = row.get("name"), row.get("rpm")
            if (isinstance(name, str) and name in ("fan0", "fan1")
                    and type(rpm) in (int, float) and 0 <= rpm <= 20000):
                sample[name + "_rpm"] = rpm
    return dict(utc=stamp.isoformat(), **sample)


def collect(stream, destination):
    try:
        with destination.open("x") as out:
            for line in stream:
                try:
                    sample = reading(line)
                except (ValueError, TypeError, KeyError, OverflowError):
                    continue
                print(json.dumps(sample), file=out, flush=True)
    except OSError as exc:
        print(f"Clock recording unavailable ({exc})", file=sys.stderr)


@contextmanager
def monitor(log, benchmark):
    if not benchmark or os.environ.get("VODKA_BENCHMARK_CLOCKS") != "1":
        yield
        return
    try:
        process = subprocess.Popen(["/opt/homebrew/bin/macmon", "pipe", "--interval", "1000", "--samples", "0"],
                                   stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    except OSError as exc:
        print(f"Clock sampling unavailable ({exc})", file=sys.stderr)
        yield
        return
    with process:
        worker = threading.Thread(target=collect, args=(process.stdout, log.with_suffix(".clocks.jsonl")),
                                  daemon=True)
        try:
            worker.start()
            yield
        finally:
            process.terminate()
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                process.kill()
            worker.join(timeout=2)


def summarize(log, result):
    """Omit samples spanning the movement boundary. Never infer a throttle flag."""
    path = Path(log).with_suffix(".clocks.jsonl")
    if not path.is_file():
        return
    start = rates.timestamp(result["start"]).timestamp()
    end = rates.timestamp(result["end"]).timestamp()
    try:
        with path.open() as f:
            samples = [s for s in map(json.loads, f)
                       if start + 1 <= rates.timestamp(s["utc"]).timestamp() < end]
        if not samples:
            return
        def span(name):
            values = [s[name] for s in samples]
            return dict(min=min(values), median=statistics.median(values), max=max(values))
        result["clocks"] = dict(samples=len(samples), **{name: span(name) for name in
                                ("gpu_mhz", "gpu_active", "gpu_w", "cpu_w", "gpu_c", "cpu_c")})
        for name in ("fan0_rpm", "fan1_rpm"):
            if all(name in s for s in samples):
                result["clocks"][name] = span(name)
    except (OSError, ValueError, TypeError, KeyError, OverflowError) as exc:
        print(f"Clock report unavailable ({exc})", file=sys.stderr)
