#!/usr/bin/env python3
"""Diagnose VODKA host stalls offline. Use a clean, capture-free gameplay interval.

python3 tools/macos/hitch_report.py game.log --start 2026-12-13T01:35:00Z --seconds 60
A benchmark directory with game.log, start and rows.json selects the recorded window.
"""
import argparse
import datetime as dt
import json
import math
import re
from collections import Counter
from pathlib import Path

import rates
import host_pressure


HITCH = "hitch: frame interval exceeded threshold"
STALL = "pipeline: stall on draw/dispatch"
SUBMIT = "deferred lists: submission time on the calling thread"
COMMAND = "deferred lists: slow command"
SUBMIT_TIMERS = ("total", "closed", "inline", "sleep", "other")
SPACING = "macOS 2x Present spacing"
RATE = "macOS frame rates "
FIELDS = re.compile(r'(\w+)="?([\w.-]+)')
WORKER = re.compile(r'\bthread=Some\("(larp-list-\d+)"\)')
PHASES = ("prep", "gpu_wait", "thin_wait", "frame_wait", "pso_wait", "fg")


def timestamp(value):
    instant = rates.timestamp(value.strip())
    if instant.tzinfo is None:
        raise ValueError("Supply timestamps with explicit time zones")
    return instant


def compare_history(report, lines, prefix):
    """Compare with a saved snapshot or a known prefix of its append-only history."""
    keys = list(dict.fromkeys(line.strip() for line in lines if line.strip()))
    if prefix is None:
        prefix = len(keys)
    if not 0 <= prefix <= len(keys):
        raise ValueError("Prefix must fit the supplied unique pipeline keys")
    known = set(keys[:prefix])
    later = set(keys[prefix:])
    counts = Counter()
    for p in report["pipeline_keys"]:
        key = p["key"]
        group = "in_prefix" if key in known else "after_prefix" if key in later else "absent"
        p["history"] = group
        counts[group] += 1
    report["history"] = dict(prefix=prefix, total=len(keys), stalled_keys=dict(counts))


def window(lines, start, seconds, until=None):
    """Use rates.py's complete samples and GPU checks, stopping at the chosen row."""
    events = []
    rows = []
    current = {}

    def observe():
        nonlocal current
        for line in map(rates.plain_line, lines):
            if RATE in line:
                current = dict(FIELDS.findall(line))
            else:
                for tag in (HITCH, STALL, SPACING, SUBMIT, COMMAND):
                    if tag in line:
                        when = timestamp(line.split()[0])
                        if when >= start:
                            fields = dict(FIELDS.findall(line))
                            if tag == COMMAND and (match := WORKER.search(line)):
                                fields["worker"] = match[1]
                            events.append((when, tag, fields))
                        break
            yield line

    if not math.isfinite(seconds) or seconds <= 0:
        raise ValueError("Duration must be finite and positive")
    elapsed = 0
    previous = None
    for end, duration, counts, slow in rates.samples(observe(), start):
        if previous is not None and abs((end - previous).total_seconds() - duration) > 0.25:
            raise ValueError("Noncontiguous samples. Select an uninterrupted run")
        if until is not None and end > until:
            raise ValueError("Missing final benchmark row")
        if not rows:
            begin = end - dt.timedelta(seconds=duration)
        rows.append((counts, slow, current))
        previous = end
        elapsed += duration
        complete = end == until if until is not None else elapsed >= seconds
        if complete:
            return begin, end, elapsed, rows, [e for e in events if begin < e[0] <= end]
    raise ValueError(f"Incomplete benchmark window after {elapsed:.2f}s of samples")


def worker_overlap(edges):
    """Estimate wall time covered by slow commands, counting each worker once."""
    if not edges:
        return None
    # Worker logs can arrive out of order. At equal times process stops before
    # starts so two adjacent calls never create a false concurrency peak.
    active = Counter()
    last = covered = concurrent = peak = 0
    for when, delta, worker in sorted(edges):
        if active:
            covered += when - last
            if len(active) > 1:
                concurrent += when - last
        active[worker] += delta
        if not active[worker]:
            del active[worker]
        peak = max(peak, len(active))
        last = when
    return dict(covered_ms=covered / 1000, concurrent_ms=concurrent / 1000, peak_workers=peak)


def analyze(lines, start, seconds=60, until=None):
    begin, end, duration, rows, events = window(lines, start, seconds, until)
    frames, real, generated, dxr = map(sum, zip(*(counts for counts, _, _ in rows)))
    if not frames:
        raise ValueError("No game frames in selected window")
    exact = None
    if all(slow is not None for _, slow, _ in rows):
        exact = dict(zip(rates.HITCH_KEYS, map(sum, zip(*(slow for _, slow, _ in rows)))))
    phases = {}
    if all(row.get("timing_enabled") == "true" for _, _, row in rows):
        for phase in PHASES:
            key = phase + "_avg_ms"
            if all(key in row for _, _, row in rows):
                phases[phase] = round(sum(c[0] * float(r[key]) for c, _, r in rows) / frames, 3)

    # One draw can block several recording workers on the same pipeline.
    # Rank each key by its largest single wait. Never add overlapping waits.
    stalls = {}
    hitches = []
    batches = []
    # thin_wait covers the entire submission, including work the caller
    # does itself. Only count complete caller records. The last worker's
    # timeline overlaps the caller and adding it would double-count work.
    submissions = 0
    submit_us = Counter()
    commands = {}
    worker_edges = []
    for when, tag, fields in events:
        if tag == SUBMIT:
            values = [fields.get(k + "_us", "") for k in SUBMIT_TIMERS]
            if all(v.isdecimal() for v in values):
                submissions += 1
                submit_us.update(dict(zip(SUBMIT_TIMERS, map(int, values))))
        elif tag == COMMAND:
            name = fields.get("command")
            elapsed = fields.get("elapsed_us", "")
            if name and elapsed.isdecimal():
                # Workers run concurrently. Rank individual spikes without
                # claiming their sum would be saved by moving code to ARM64.
                command = commands.setdefault(name, dict(command=name, count=0, max_us=0))
                command["count"] += 1
                elapsed_us = int(elapsed)
                command["max_us"] = max(command["max_us"], elapsed_us)
                if (worker := fields.get("worker")) and elapsed_us > 0:
                    # Completion timestamps approximate the end of the timed
                    # call. Clip commands already in flight at the left edge.
                    stop = (when - begin) // dt.timedelta(microseconds=1)
                    worker_edges.extend(((max(0, stop - elapsed_us), 1, worker), (stop, -1, worker)))
        elif tag == STALL and fields.keys() >= {"key", "frame", "ms", "kind"}:
            key = fields["key"]
            entry = stalls.setdefault(key, dict(key=key, kind=fields["kind"], frames=set(), max_ms=0))
            entry["frames"].add(fields["frame"])
            entry["max_ms"] = max(entry["max_ms"], int(fields["ms"]))
        elif tag == HITCH and "dt_ms" in fields and float(fields["dt_ms"]) >= 100:
            hitches.append(dict(when=when.isoformat(), **{
                k: float(fields[k]) for k in ("dt_ms", "thin_wait_ms", "pso_wait_ms", "gpu_wait_ms")
                if k in fields
            }))
        elif tag == SPACING and fields.keys() >= {"pairs", "mean_midpoint_us", "worst_midpoint_us"}:
            batches.append(fields)
    ranked = sorted(stalls.values(), key=lambda s: (-s["max_ms"], s["key"]))
    for item in ranked:
        item["frames"] = len(item["frames"])
    hitches.sort(key=lambda h: -h["dt_ms"])
    measured = [h for h in hitches if "pso_wait_ms" in h and "thin_wait_ms" in h]
    correlated = [h for h in measured if h["pso_wait_ms"] > 0 and h["thin_wait_ms"] > h["dt_ms"] / 2]

    # The first batch can include pairs before the selected window.
    batches = batches[1:]
    pairs = sum(int(b["pairs"]) for b in batches)
    spacing = None
    if pairs:
        spacing = dict(pairs=pairs, worst_ms=max(int(b["worst_midpoint_us"]) for b in batches) / 1000,
                       mean_ms=round(sum(int(b["pairs"]) * int(b["mean_midpoint_us"]) for b in batches)
                                     / pairs / 1000, 3))
    logged_submissions = None
    if submissions:
        logged_submissions = dict(count=submissions, ms_per_frame={
            k: round(submit_us[k] / (1000 * frames), 3) for k in SUBMIT_TIMERS
        })
    return dict(start=begin.isoformat(), end=end.isoformat(), seconds=round(duration, 6),
                frames=frames, native_fps=round(frames / duration, 3), real_presents=real,
                generated_presents=generated, present_fps=round((real + generated) / duration, 3),
                dxr_builds=dxr, exact_hitches=exact, phase_avg_ms=phases or None,
                logged_submissions=logged_submissions,
                slow_worker_overlap=worker_overlap(worker_edges),
                slow_commands=sorted(commands.values(), key=lambda c: (-c["max_us"], c["command"])),
                logged_ge_100ms=len(hitches), with_wait_fields=len(measured),
                pso_and_thin_over_half=len(correlated), worst_logged=hitches[:5],
                pipeline_keys_by_kind=dict(Counter(item["kind"] for item in ranked)),
                keys_ge_250ms_by_kind=dict(Counter(p["kind"] for p in ranked if p["max_ms"] >= 250)),
                single_frame_keys=sum(p["frames"] == 1 for p in ranked),
                pipeline_keys=ranked, present_midpoint_error=spacing)


def display(report):
    r = report
    print(f"{r['start']} to {r['end']}  ({r['seconds']:.2f}s)")
    print(f"{r['native_fps']:.2f} native FPS, {r['present_fps']:.2f} successful Presents/s, "
          f"{r['dxr_builds']} DXR builds. Display timing unavailable.")
    if not r["dxr_builds"]:
        print("No DXR builds recorded. Check the scene and RT settings.")
    exact = r["exact_hitches"]
    print("Exact hitch counts", "unavailable" if exact is None else
          ", ".join(f">{key[5:]} {count}" for key, count in exact.items()))
    print(f"Logged intervals >=100 ms  {r['logged_ge_100ms']}, with wait fields {r['with_wait_fields']}, "
          f"any pipeline wait plus translation wait >50% of interval {r['pso_and_thin_over_half']}")
    if "host" in r:
        print("System-wide host samples", r["host"]["samples"], "peaks", r["host"]["peaks"])
        for hitch in r["worst_logged"]:
            if "host" in hitch:
                print(f"  {hitch['when']} {hitch['dt_ms']} ms", hitch["host"])
    if r["worst_logged"]:
        worst = r["worst_logged"][0]
        print(f"Longest logged interval >=100 ms  {worst['dt_ms']} ms at {worst['when']}")
    print("Host averages in ms/frame (overlap possible)", ", ".join(
        f"{key} {v:.3f}" for key, v in (r["phase_avg_ms"] or {}).items()) or "unavailable")
    if traced := r.get("logged_submissions"):
        print(f"Logged submissions only ({traced['count']}, ms/frame, included in thin_wait)",
              ", ".join(f"{key} {v:.3f}" for key, v in traced["ms_per_frame"].items()))
    if overlap := r.get("slow_worker_overlap"):
        print(f"Estimated slow worker command coverage {overlap['covered_ms']:.3f} ms, "
              f"including {overlap['concurrent_ms']:.3f} ms on multiple workers, "
              f"peak {overlap['peak_workers']} workers")
    for command in r.get("slow_commands", [])[:5]:
        print(f"Slow command {command['command']}  {command['count']} logged, "
              f"longest {command['max_us'] / 1000:.3f} ms")
    sp = r["present_midpoint_error"]
    if sp:
        print(f"Present midpoint error across {sp['pairs']} pairs  "
              f"mean {sp['mean_ms']:.3f} ms, worst {sp['worst_ms']:.3f} ms")
    print("Distinct stalled pipeline keys", r["pipeline_keys_by_kind"] or "none logged")
    if "history" in r:
        history = r["history"]
        print(f"Stalled keys vs supplied history (first {history['prefix']} of {history['total']} unique keys)  "
              f"{history['stalled_keys']}")
    if r["pipeline_keys"]:
        print(f"Keys stalled on just one frame  {r['single_frame_keys']} of {len(r['pipeline_keys'])}")
        print("Keys with a wait >=250 ms", r["keys_ge_250ms_by_kind"] or "none logged")
    for p in r["pipeline_keys"][:5]:
        print(f"  {p['key']}  {p['kind']}  max {p['max_ms']} ms  {p['frames']} distinct frames")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("log", type=Path)
    parser.add_argument("--start")
    parser.add_argument("--seconds", type=float)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--drawn-list", type=Path, help="Optional drawn-pipelines.txt from the same cache")
    parser.add_argument("--known-prefix", type=int, help="First N unique keys in an append-only history")
    args = parser.parse_args()
    try:
        path = args.log
        until = None
        if path.is_dir():
            if args.start or args.seconds is not None:
                parser.error("For a custom interval pass the log file directly")
            start = timestamp((path / "start").read_text())
            recorded = json.loads((path / "rows.json").read_text())
            if not recorded:
                parser.error("Empty benchmark window")
            until = timestamp(recorded[-1]["when"])
            path = path / "game.log"
        elif args.start:
            start = timestamp(args.start)
        else:
            parser.error("--start is required for a log file")
        with path.open(errors="replace") as stream:
            result = analyze(stream, start, 60 if args.seconds is None else args.seconds, until)
        samples = path.with_suffix(".host.jsonl")
        if samples.is_file():
            host_pressure.correlate(samples, result)
        if args.drawn_list:
            with args.drawn_list.open() as history:
                compare_history(result, history, args.known_prefix)
        elif args.known_prefix is not None:
            parser.error("--known-prefix requires --drawn-list")
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        display(result)


if __name__ == "__main__":
    main()
