"""Keep one CrossArch launcher in charge of setup, prewarming and play."""
import fcntl
import os
from pathlib import Path
import subprocess
import sys


def prepare_graphics(python, args):
    """Set up what this launch uses by default. Benchmarks only get what they name."""
    redstone = any(flag in args for flag in ("--auto-redstone", "--redstone", "--redstone3x", "--redstone4x", "--retina-display"))
    if "--benchmark" in args:
        fsr4 = "--fsr4" in args and args[args.index("--fsr4") + 1:][:1] == ["full-rg"] and "--fsr4-src" not in args
    else:
        fsr4 = os.environ.get("VODKA_FSR4", "") in ("", "full-rg") and not os.environ.get("VODKA_FSR4_SRC")
    if os.environ.get("LARP_MACOS_FSR4_INLINE") == "1":
        redstone = fsr4 = False
    if redstone or fsr4:
        # It says what went wrong, and MetalFX does the work instead.
        subprocess.run([*python, "tools/macos/redstone_setup.py", "--if-needed",
                        *([] if redstone else ["--no-redstone"]), *([] if fsr4 else ["--no-fsr4"])])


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
        prepare_graphics(python, sys.argv[1:])
        print("Testing CrossArch and the GPU. Keep Terminal open until you finish playing.", flush=True)
        os.set_inheritable(lock.fileno(), True)
        os.execv(sys.executable, [*python, "tools/macos/translator.py", *sys.argv[1:]])


if __name__ == "__main__":
    try:
        main()
    except OSError as exc:
        raise SystemExit(f"VODKA launcher: {exc}")
