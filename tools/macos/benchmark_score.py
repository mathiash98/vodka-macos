"""Score [start, end) from native Present intervals and in-world player samples.

Use LARP_HITCH_MS=1 and LARP_MACOS_BENCHMARK=1. A reference is an earlier
score() result, never a target FPS. A complete active run may be valid for
a smoke test even when reference drift prevents a comparable measurement.
"""
from __future__ import annotations

import math
import re
import statistics
from bisect import bisect_left
from collections import defaultdict
from typing import Iterable

import rates


HITCH = "hitch: frame interval exceeded threshold"
POSE = "benchmark pose "
FIELD = re.compile(r'\b(\w+)="?([^"\s]+)')
OPEN_TAIL = 1 / 30 + .000002  # one capped frame plus timestamp rounding
OPENING_SECONDS = 10
RUSH_HOUR = "rush-hour"


def _pose(fields, t, missing):
    sample = dict(t=round(t, 6), **{k: float(fields[k]) for k in "xyz"})
    if any(not math.isfinite(sample[k]) for k in "xyz"):
        raise ValueError
    h, m = int(fields["hour"]), int(fields["minute"])
    if not (0 <= h < 24 and 0 <= m < 60):
        raise ValueError
    sample.update(hour=h, minute=m)
    if all(fields[k] == "unknown" for k in ("weather", "next", "blend")):
        missing.add("Unknown weather, incomplete route evidence")
        return dict(sample, weather=None, next=None, blend=None)
    prev, nxt, blend = int(fields["weather"]), int(fields["next"]), float(fields["blend"])
    if not (0 <= prev < 512 and -1 <= nxt < 512 and 0 <= blend <= 1):
        raise ValueError
    return dict(sample, weather=prev, next=nxt, blend=blend)


def _xyz(p):
    return (p["x"], p["y"], p["z"])


def _compare(result, ref, reasons):
    if not ref["valid"] or ref["route"] != result["route"] or abs(ref["seconds"] - result["seconds"]) > .1:
        reasons.add("Reference must be valid and use the same route and duration")
        return
    drive = result["route"] == "drive"
    # Some lane variation and traffic are expected. Distance alone also
    # accepts turning down the wrong street at exactly the right speed.
    if abs(result["distance_m"] - ref["distance_m"]) > max(6 if drive else 2, .12 * ref["distance_m"]):
        reasons.add("Distance differs from reference")
    times = [p["t"] for p in ref["samples"]]
    offsets = []
    opening_offsets = []
    for sample in result["samples"]:
        t = sample["t"]
        if not times[0] <= t <= times[-1]:
            continue
        i = max(1, bisect_left(times, t))
        a, b = ref["samples"][i-1:i+1]
        fraction = (t - a["t"]) / (b["t"] - a["t"])
        # Interpolate the reference at the actual poll time. Half a second
        # of sampling phase alone can otherwise look like a lane change.
        position = [a[k] + fraction * (b[k] - a[k]) for k in "xyz"]
        offsets.append(math.dist(position, _xyz(sample)))
        if t < OPENING_SECONDS:
            opening_offsets.append(offsets[-1])
        nearest = a if fraction < .5 else b
        minutes = (sample["hour"] - nearest["hour"]) * 60 + sample["minute"] - nearest["minute"]
        if abs((minutes + 720) % 1440 - 720) > 2:
            reasons.add("Game clock differs from reference")
        if (sample["weather"] != nearest["weather"] or sample["next"] != nearest["next"]
                or abs(sample["blend"] - nearest["blend"]) > .1):
            reasons.add("Weather differs from reference")
    if not offsets:
        reasons.add("No overlapping reference samples")
        return
    if opening_offsets:
        result["opening_max_drift_m"] = round(max(opening_offsets), 3)
    if offsets[0] > (6 if drive else 3):
        reasons.add("Start position differs from reference")
    tolerance = 15 if drive else 5
    if max(offsets) > 2 * tolerance or sum(x > tolerance for x in offsets) > .1 * len(offsets):
        reasons.add("Motion diverges from reference")


def draw_timing(rows):
    """Group whole Present intervals by the draw counter sampled alongside dt_ms."""
    bands = defaultdict(list)
    missing = zero = partial = 0
    for row in rows:
        draws = row["draws"]
        if not row["whole_frame"]:
            partial += 1
        elif draws is None:
            missing += 1
        elif draws == 0:
            zero += 1
        else:
            bands[draws // 1000].append(row)

    def summarize(group):
        times = sorted(r["frame_ms"] for r in group)
        total = sum(r["draws"] for r in group)
        n = len(group)
        # Use the ratio of sums. Averaging frame ratios gives sparse
        # frames disproportionate influence on a draw-weighted metric.
        return dict(frames=n, mean_draws_per_frame=round(total / n, 2) if n else None,
                    mean_frame_ms=round(math.fsum(times) / n, 3) if n else None,
                    p50_ms=round(statistics.median(times), 3) if n else None,
                    p95_ms=times[math.ceil(.95 * n) - 1] if n else None,
                    ms_per_1000_draws=round(1000 * math.fsum(times) / total, 4) if n else None)

    return dict(**summarize([r for group in bands.values() for r in group]),
                partial_frames=partial, missing_frames=missing, zero_frames=zero,
                bands=[dict(min_draws=max(1, k * 1000), max_draws=k * 1000 + 999, **summarize(group))
                       for k, group in sorted(bands.items())])


def score(lines: Iterable[str], start: float, end: float, route: str, reference: dict | None = None,
          *, frame_rows=None) -> dict:
    seconds = end - start
    if route not in ("drive", "run", RUSH_HOUR) or not math.isfinite(seconds) or seconds <= 0:
        raise ValueError("Expected a known benchmark route and a finite positive duration")
    # Rush Hour changes vehicles and goes on foot. Its script checks the
    # live player and camera against the route before allowing completion.
    scripted = route == RUSH_HOUR
    if scripted and reference is not None:
        raise ValueError("Rush Hour does not use a recorded input reference")
    drive = route == "drive"
    frames, poses, rows = [], [], []
    closing = None
    missing, reasons = set(), set()
    try:
        for line in rates.checked_lines(lines):
            if HITCH not in line and (scripted or POSE not in line):
                continue
            try:
                stamp = rates.timestamp(line.split()[0])
                if stamp.tzinfo is None:
                    raise ValueError
                t = stamp.timestamp() - start
                if t < 0:
                    continue
                if t >= seconds:
                    # Only look beyond the route to verify a long final gap.
                    if not frames or seconds - frames[-1][0] <= OPEN_TAIL:
                        break
                    if HITCH not in line:
                        continue
                fields = dict(FIELD.findall(line))
                if HITCH in line:
                    ms = float(fields["dt_ms"])
                    if not math.isfinite(ms) or ms < 1:
                        raise ValueError
                    if t >= seconds:
                        closing = (t, ms)
                        break
                    # Older logs can lack counters. Preserve the interval for
                    # pacing even if its draw ratio is undefined.
                    raw = fields.get("draws", "")
                    draws = int(raw) if re.fullmatch(r"[0-9]{1,20}", raw) else None
                    whole = bool(frames) or t * 1000 + .05 >= ms
                    rows.append(dict(seconds=round(t, 6), frame_ms=ms, draws=draws,
                                     whole_frame=whole,
                                     ms_per_1000_draws=round(1000 * ms / draws, 4) if whole and draws else None))
                    frames.append((t, ms))
                else:
                    if fields["world"] != "true" or fields["seated"] != ("true" if drive else "false"):
                        reasons.add("Expected active gameplay " + ("in a vehicle" if drive else "on foot"))
                    poses.append(_pose(fields, t, missing))
            except (ValueError, KeyError, OverflowError):
                missing.add("Malformed or unavailable frame or pose data")
    except rates.GPUFailure as exc:
        missing.add(str(exc))

    # dt_ms is rounded to 0.1 ms and describes the interval ENDING at
    # this record. Verify time coverage, not a minimum frame rate, so a
    # logged one-second freeze isn't mistaken for a dropped log window.
    tail = seconds - frames[-1][0] if frames else seconds
    if (not frames or frames[0][0] - frames[0][1] / 1000 > .025
            or (tail > OPEN_TAIL and
                (closing is None or abs(closing[0] - frames[-1][0] - closing[1] / 1000) > .025))
            or any(t <= prev or abs(t - prev - ms / 1000) > .025
                   for (prev, _), (t, ms) in zip(frames, frames[1:]))):
        missing.add("Incomplete frame intervals, capture every frame with LARP_HITCH_MS=1")
    if not scripted and (len(poses) < max(2, 1.5 * seconds) or poses[0]["t"] > .8 or seconds - poses[-1]["t"] > .8
            or any(not .4 <= b["t"] - a["t"] <= 1.25 for a, b in zip(poses, poses[1:]))):
        missing.add("Incomplete 2 Hz pose capture")
    distance = moving = 0.0
    for a, b in zip(poses, poses[1:]):
        elapsed = b["t"] - a["t"]
        step = math.dist(_xyz(a), _xyz(b))
        if step > (100 if drive else 15) * elapsed:
            reasons.add("Implausible motion or teleport")
        distance += step
        if step > elapsed:
            moving += elapsed
    if not scripted and (distance < (3 if drive else 1.5) * seconds or moving < .5 * seconds):
        reasons.add("Insufficient sustained motion")

    # Count Presents in [start, end) for throughput. For latency count
    # just the part of each interval inside the window. A Present exactly
    # at start earns a frame but its preceding wait is outside the route.
    intervals = [ms for _, ms in frames]
    if frames:
        intervals[0] = min(intervals[0], round(frames[0][0] * 1000, 3))
        if not intervals[0]:
            intervals.pop(0)
    if closing:
        intervals.append(round(tail * 1000, 3))
    intervals.sort()
    count = len(intervals)
    per_second = [0] * math.ceil(seconds)
    for t, _ in frames:
        per_second[int(t)] += 1
    if frame_rows is not None:
        frame_rows.extend(rows)
    result = dict(route=route, seconds=round(seconds, 6), frames=len(frames), samples=poses,
                  draws=draw_timing(rows),
                  distance_m=None if scripted else round(distance, 3), complete=not missing, fps_by_second=per_second,
                  fps=round(len(frames) / seconds, 3),
                  p95_ms=intervals[math.ceil(.95 * count) - 1] if count else 0.0,
                  p99_ms=intervals[math.ceil(.99 * count) - 1] if count else 0.0,
                  worst_ms=intervals[-1] if count else 0.0,
                  over_250_ms=sum(x > 250 for x in intervals),
                  over_1000_ms=sum(x > 1000 for x in intervals))
    reasons.update(missing)
    valid = not reasons
    if reference is not None and valid:
        try:
            _compare(result, reference, reasons)
        except (KeyError, IndexError, TypeError, ValueError, ZeroDivisionError):
            reasons.add("Malformed reference")
    return dict(result, reasons=sorted(reasons), valid=valid, comparable=not reasons)
