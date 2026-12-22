"""Keep one CrossArch launcher in charge of setup, prewarming and play."""
import fcntl
import os
from pathlib import Path
import subprocess
import sys


def main():
    # Two Finder launches can both pass the running-process check before
    # either starts downloading Wine. Keep the lock until the game exits.
    home = Path(os.environ.get("LARP_MACOS_HOME", "~/.cache/vodka-macos")).expanduser()
    home.mkdir(parents=True, exist_ok=True)
    with (home / "play.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("VODKA is already starting or open. No second launch.")
        python = [sys.executable, "-B"]
        native = "--arm64ec" if "--arm64ec" in sys.argv[1:] else "--no-arm64ec"
        setup = subprocess.run([*python, "tools/macos/setup.py", "--setup-crossarch", "--if-needed", native])
        if setup.returncode:
            raise SystemExit(setup.returncode)
        print("Testing CrossArch and the GPU. Keep Terminal open until you finish playing.", flush=True)
        os.set_inheritable(lock.fileno(), True)
        os.execv(sys.executable, [*python, "tools/macos/translator.py", *sys.argv[1:]])


if __name__ == "__main__":
    try:
        main()
    except OSError as exc:
        raise SystemExit(f"VODKA launcher: {exc}")
