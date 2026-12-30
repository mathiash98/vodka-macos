"""Optional one-second macOS host samples, independent of the game thread."""
from contextlib import contextmanager
import ctypes as C
import datetime as dt
import json
import mmap
import os
import struct
import subprocess
import sys
import threading
import time


class VM(C.Structure):
    # Public vm_statistics64 layout through HOST_VM_INFO64_REV1. Provide
    # room for later revisions and request words, not bytes.
    _fields_ = [
        ("counts", C.c_uint32 * 4), ("events", C.c_uint64 * 9),
        ("extra", C.c_uint32 * 2), ("decompressions", C.c_uint64),
        ("compressions", C.c_uint64), ("swapins", C.c_uint64),
        ("swapouts", C.c_uint64), ("compressor", C.c_uint32),
        ("tail", C.c_uint32 * 96),
    ]


class Host:
    def __init__(self):
        self.lib = C.CDLL("/usr/lib/libSystem.B.dylib")
        self.port = self.lib.mach_host_self()
        self.page = os.sysconf("SC_PAGE_SIZE")
        self.token = C.c_int()
        self.thermal = self.lib.notify_register_check(
            b"com.apple.system.thermalpressurelevel", C.byref(self.token)) == 0

    def close(self):
        if self.thermal:
            self.lib.notify_cancel(self.token)
        task = C.c_uint.in_dll(self.lib, "mach_task_self_")
        self.lib.mach_port_deallocate(task, self.port)

    def sample(self):
        # Missing readings stay null. These counters include all processes.
        level, pressure = C.c_uint64(), C.c_int()
        size = C.c_size_t(C.sizeof(pressure))
        heat = None
        if self.thermal and self.lib.notify_get_state(self.token, C.byref(level)) == 0:
            heat = level.value
        status = self.lib.sysctlbyname(b"kern.memorystatus_vm_pressure_level",
                                       C.byref(pressure), C.byref(size), None, 0)
        vm = VM()
        count = C.c_uint32(C.sizeof(vm) // 4)
        ok = self.lib.host_statistics64(self.port, 4, C.byref(vm), C.byref(count)) == 0
        ok = ok and count.value * 4 >= VM.compressor.offset + 4
        return dict(utc=dt.datetime.now(dt.timezone.utc).isoformat(), heat=heat,
                    pressure=pressure.value if status == 0 else None,
                    swap_in=vm.swapins * self.page if ok else None,
                    swap_out=vm.swapouts * self.page if ok else None,
                    compressed=vm.compressor * self.page if ok else None,
                    # A Mac can stall on these with no swap at all.
                    compressions=vm.compressions * self.page if ok else None,
                    decompressions=vm.decompressions * self.page if ok else None)


class UsageV0(C.Structure):
    # macOS sys/resource.h, struct rusage_info_v0. The task footprint can
    # include wired and compressed pages that Wine's working set misses.
    _fields_ = [
        ("uuid", C.c_uint8 * 16), ("times_wakeups_pageins", C.c_uint64 * 5),
        ("wired", C.c_uint64), ("resident", C.c_uint64), ("footprint", C.c_uint64),
        ("start", C.c_uint64), ("exit", C.c_uint64),
    ]


def game_footprint(pid):
    usage = UsageV0()
    try:
        status = C.CDLL("/usr/lib/libSystem.B.dylib").proc_pid_rusage(pid, 0, C.byref(usage))
    except (AttributeError, OSError):
        return None
    if status == 0 and not usage.exit and usage.footprint:
        return usage.footprint
    return None


# Reuse the benchmark's process scan. Never persist process IDs, arguments
# or unrelated names. A missing or ambiguous game process has no reading.
def competing(sample=None):
    try:
        snapshot = subprocess.check_output(["/bin/ps", "-Aco", "pid=,comm="], timeout=0.4,
                                           stderr=subprocess.DEVNULL).decode(errors="replace")
    except (OSError, subprocess.SubprocessError):
        return None
    names = set()
    games = []
    for line in snapshot.splitlines():
        fields = line.lower().split(None, 1)
        if len(fields) != 2 or not fields[0].isdecimal():
            continue
        name = fields[1].strip()
        names.add(name)
        if name == "vodka.exe":
            games.append(int(fields[0]))
    if sample is not None and len(games) == 1:
        sample["game_footprint_bytes"] = game_footprint(games[0])
    return sorted(name for name in names if name in {
        "rustc", "cargo", "clang", "clang++", "swiftc", "swift-frontend", "dotnet",
        "testhost", "pengvin", "pengvin.exe", "winmac", "winmac.exe",
    })


def wait_for_cooldown(timeout=180):
    """Delay replay only. After pressure, require two clear samples five seconds apart."""
    try:
        host = Host()
        try:
            deadline = time.monotonic() + timeout
            clear = 0
            while True:
                level = host.sample()["heat"]
                if level is None:
                    return "Thermal pressure unavailable before replay"
                if level == 0:
                    clear += 1
                    if clear == 2:
                        return None
                else:
                    clear = 0
                remaining = deadline - time.monotonic()
                if remaining < 5:
                    return "Thermal pressure did not settle before replay"
                if level and remaining > timeout - 5:
                    print("Waiting for macOS thermal pressure to clear before replay…", flush=True)
                time.sleep(5)
        finally:
            host.close()
    except (AttributeError, OSError, ValueError):
        return "Thermal pressure unavailable before replay"


def collect(path, stop, benchmark=False):
    try:
        with path.open("x") as out:
            host = Host()
            try:
                while True:
                    sample = host.sample()
                    if benchmark:
                        sample["competing"] = competing(sample)
                    print(json.dumps(sample), file=out, flush=True)
                    if stop.wait(.5 if benchmark else 1):
                        break
            finally:
                host.close()
    except (AttributeError, OSError, ValueError) as exc:
        print(f"Host measurements unavailable ({exc})", file=sys.stderr)


@contextmanager
def monitor(log, enabled, benchmark=False):
    if not enabled:
        yield
        return
    path = log.with_suffix(".host.jsonl")
    stop = threading.Event()
    sampler = threading.Thread(target=collect, args=(path, stop, benchmark), daemon=True)
    sampler.start()
    try:
        yield
    finally:
        stop.set()
        sampler.join(timeout=2)


def correlate(path, report, *, benchmark=False):
    """Join hitches to bracketing host samples. Never bridge a sampling gap."""
    start = dt.datetime.fromisoformat(report["start"])
    end = dt.datetime.fromisoformat(report["end"])
    hitches = [(dt.datetime.fromisoformat(h["when"]), h) for h in report["worst_logged"]]
    previous = None
    peak = {}
    count = 0
    checked = 0
    swap_out_bytes = 0
    swap_intervals = 0
    processes = set()
    with path.open() as stream:
        for line in stream:
            if not line.endswith("\n"):  # An in-flight append may be incomplete.
                break
            row = json.loads(line)
            when = dt.datetime.fromisoformat(row["utc"])
            if when > end + dt.timedelta(seconds=2):
                break
            if start <= when <= end and (not benchmark or when < end):
                count += 1
                if benchmark and isinstance(row.get("competing"), list):
                    processes.update(row["competing"])
                    checked += 1
                for key in ("heat", "pressure", "compressed", "game_footprint_bytes"):
                    if row.get(key) is not None:
                        peak[key] = max(peak.get(key, 0), row[key])
            if previous:
                before, old = previous
                seconds = (when - before).total_seconds()
                if 0 < seconds <= 2:
                    # Count only adjacent samples wholly inside the route.
                    # Skip counter resets and loading/teardown activity.
                    if benchmark and start <= before and when < end:
                        a, b = old.get("swap_out"), row.get("swap_out")
                        if a is not None and b is not None and 0 <= a <= b:
                            swap_out_bytes += b - a
                            swap_intervals += 1
                    for stamp, hitch in hitches:
                        if before < stamp <= when:
                            info = dict(heat=row["heat"], pressure=row["pressure"],
                                        interval_s=round(seconds, 3))
                            if row.get("game_footprint_bytes") is not None:
                                info["game_footprint_bytes"] = row["game_footprint_bytes"]
                            for key in ("swap_in", "swap_out", "compressions", "decompressions"):
                                a, b = old.get(key), row.get(key)
                                valid = a is not None and b is not None and a <= b
                                info[key + "_mib"] = round((b - a) / 2**20, 2) if valid else None
                            hitch["host"] = info
            previous = when, row
    report["host"] = dict(samples=count, peaks=peak)
    if benchmark:
        report["host"].update(process_samples=checked, competing=sorted(processes),
                              swap_out_bytes=swap_out_bytes if swap_intervals else None)


def overlay_memory(pid, directory):
    """Publish this launch's footprint in one shared record, without polling ps."""
    path = os.path.join(directory, "footprint")
    record = struct.Struct("<QQQQ")
    total = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE")
    with open(path, "x+b") as stream:
        stream.truncate(record.size)
        try:
            with mmap.mmap(stream.fileno(), record.size) as page:
                # vodka.sh execs Wine in place. Stop on reparenting, even
                # if a later process happens to reuse the same PID.
                while os.getppid() == pid:
                    used = game_footprint(pid) or 0
                    now = int(time.time())
                    page[:] = record.pack(now, used, total, now ^ used ^ total)
                    time.sleep(1)
        finally:
            os.unlink(path)
            os.rmdir(directory)


if __name__ == "__main__":
    overlay_memory(int(sys.argv[1]), sys.argv[2])
