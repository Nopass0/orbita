"""Exercise the Intervals evidence checks without running a guest."""
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    case = runpy.run_path(str(HERE / "qemu-apk-intervals.py"))
finally:
    sys.path.pop(0)

trace = case["trace"]
EVENTS = tuple(record for step in case["STEPS"] for record in step[-1])


def serial(arm, records):
    lines = ([trace.arm_fixture.READY] if arm else
             ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(records, 17):
        cost = f"code=2008 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + cost if arm else
                     f"native: Android ring3 pid={pid} {cost} elapsed_ms=1")
    return "\n".join(lines)


def strokes(width, label_width):
    frame = bytearray(480 * 1040 * 3)
    for y, span in [(516, width), (582, label_width)]:
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % 3 == 0:
                    at = 3 * (480 * row + 240 - span // 2 + x)
                    frame[at:at + 3] = b"\xf0" * 3
    return frame


class IntervalsTests(unittest.TestCase):
    def test_offline_input_and_both_ports(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            self.assertIn(b"IntervalsActivity;", archive.read("classes.dex"))
            self.assertIn(b"Interval;", archive.read("classes2.dex"))
            self.assertIn(b"minutes", archive.read("classes2.dex"))
        for arm in (True, False):
            runner = Mock()
            argv = ["intervals", "--out", "test"]
            if arm:
                argv.append("--arm")
            with patch.dict(trace.release, check=runner), patch.object(sys, "argv", argv):
                case["main"]()
            args, params = runner.call_args
            self.assertEqual(args[0].arm, arm)
            self.assertEqual(args[2], apk)
            self.assertEqual(params["seed"], "seed-android-intervals")
            self.assertEqual(params["source"], "/home/user/Загрузки/Intervals.apk")
            self.assertEqual(params["saved"], "/home/user/Android/dev.orbita.intervals.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm})

    def test_new_value_and_caption_must_both_change_then_return(self):
        visible = case["visible"]
        first = visible(strokes(50, 108), "Show break", "50", {})
        self.assertEqual(set(first), {"50", "Show break"})
        self.assertIsNone(visible(strokes(50, 92), "Show total", "15", first))
        self.assertIsNone(visible(strokes(40, 108), "Show total", "15", first))
        second = visible(strokes(40, 92), "Show total", "15", first)
        self.assertIsNotNone(second)
        self.assertIsNone(visible(strokes(40, 92), "Show break", "50", first))
        self.assertEqual(visible(strokes(50, 108), "Show break", "50", first | second), first)

    def test_whole_event_prefix_and_approvals_on_both_ports(self):
        self.assertEqual(EVENTS, ((16, 20), (45, 52), (20, 28), (26, 36), (19, 24)))
        for arm in (True, False):
            with redirect_stdout(io.StringIO()):
                self.assertEqual(len(trace.audit(serial(arm, EVENTS), arm, EVENTS)), 5)
                for bad in [EVENTS[1:], EVENTS + EVENTS[-1:], EVENTS[::-1]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        trace.audit(serial(arm, bad), arm, EVENTS)
                with self.assertRaises((RuntimeError, ValueError)):
                    trace.audit(serial(arm, EVENTS[:1]), arm, ())


if __name__ == "__main__":
    unittest.main()
