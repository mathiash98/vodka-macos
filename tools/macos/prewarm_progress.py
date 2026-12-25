"""Show shader preparation as one updating Terminal line with the time left."""
from collections import deque
from contextlib import contextmanager
import os
import re
import sys
import threading
import time

LINE = re.compile(r"PROGRESS (\d+)/(\d+)\s*$")
WINDOW = 20  # Seconds. Cached shaders pass quickly, so only recent speed predicts the rest.
WARMUP = 3


def duration(seconds):
    seconds = max(1, round(seconds))
    if seconds < 60:
        return f"{seconds} s"
    minutes, seconds = divmod(seconds, 60)
    if minutes < 60:
        return f"{minutes} min {seconds:02} s"
    return "{} h {:02} min".format(*divmod(minutes, 60))


class Progress:
    def __init__(self):
        self.samples = deque()

    def update(self, done, total, now):
        """Return the text to show for this count."""
        samples = self.samples
        if samples and done < samples[-1][1]:
            samples.clear()
        samples.append((now, done))
        while len(samples) > 2 and now - samples[1][0] >= WINDOW:
            samples.popleft()
        text = f"Shaders {done:,} of {total:,} ({100 * done // total if total else 100}%)"
        if done >= total:
            return text
        elapsed, passed = now - samples[0][0], done - samples[0][1]
        if elapsed < WARMUP or not passed:
            return text + ", estimating time left"
        return text + f", about {duration((total - done) * elapsed / passed)} left"


def relay(source, out, clock=time.monotonic):
    progress, open_line = Progress(), False
    for line in source:
        match = LINE.match(line)
        if match:
            out.write("\r\x1b[K" + progress.update(int(match[1]), int(match[2]), clock()))
            open_line = True
        else:
            out.write(("\n" if open_line else "") + line)
            open_line = False
        out.flush()
    if open_line:
        out.write("\n")
        out.flush()


@contextmanager
def display(out=None):
    """Yield a stdout for the child, or None to keep plain lines outside a terminal."""
    out = out or sys.stdout
    if not out.isatty():
        yield None
        return
    read, write = os.pipe()
    source = os.fdopen(read, encoding="utf-8", errors="replace")

    def follow():
        with source:
            relay(source, out)

    thread = threading.Thread(target=follow, daemon=True)
    thread.start()
    try:
        yield write
    finally:
        os.close(write)
        # A Wine helper can keep the pipe open after preparation ends.
        thread.join(timeout=2)
