import io
import subprocess
import sys
import unittest

import prewarm_progress as p


class Terminal(io.StringIO):
    def isatty(self):
        return True


class ProgressTest(unittest.TestCase):
    def test_estimate_uses_recent_speed(self):
        progress = p.Progress()
        self.assertIn("estimating", progress.update(0, 10000, 0))
        self.assertIn("about 15 s left", progress.update(4000, 10000, 10))
        for second in range(11, 60):
            text = progress.update(4000 + (second - 10) * 20, 10000, second)
        self.assertEqual(text, "Shaders 4,980 of 10,000 (49%), about 4 min 11 s left")
        self.assertEqual(progress.update(10000, 10000, 61), "Shaders 10,000 of 10,000 (100%)")

    def test_stalled_and_empty_counts(self):
        progress = p.Progress()
        progress.update(5, 10, 0)
        self.assertIn("estimating", progress.update(5, 10, 9))
        self.assertIn("100%", p.Progress().update(0, 0, 0))

    def test_duration(self):
        self.assertEqual([p.duration(s) for s in (0, 59, 60, 3725)],
                         ["1 s", "59 s", "1 min 00 s", "1 h 02 min"])

    def test_other_output_keeps_its_own_line(self):
        out = io.StringIO()
        p.relay(["start\n", "PROGRESS 1/2\n", "warning\n", "PROGRESS 2/2\n"], out, lambda: 0)
        self.assertEqual(out.getvalue(), "start\n\r\x1b[KShaders 1 of 2 (50%), estimating time left\nwarning\n"
                                         "\r\x1b[KShaders 2 of 2 (100%)\n")

    def test_child_output_and_failure(self):
        out = Terminal()
        with self.assertRaises(subprocess.CalledProcessError), p.display(out) as stdout:
            subprocess.run([sys.executable, "-c", "print('PROGRESS 3/3'); raise SystemExit(4)"],
                           stdout=stdout, check=True)
        self.assertIn("Shaders 3 of 3", out.getvalue())

    def test_redirected_output_is_unchanged(self):
        with p.display(io.StringIO()) as stdout:
            self.assertIsNone(stdout)


if __name__ == "__main__":
    unittest.main()
