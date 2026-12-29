"""Host-only checks for the ClassPath APK test harness."""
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
    case = runpy.run_path(str(HERE / "qemu-apk-classpath.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]
EVENTS = ((2, 2), (10, 12), (10, 10), (11, 13), (10, 10), (11, 13))


def strokes(width, *, missing=None, pattern=3):
    """In-memory strokes for rejection tests, never saved as guest captures."""
    pixels = bytearray(480 * 1040 * 3)
    for y, span in [(459, width), (513, 105), (575, 66)]:
        if y == missing:
            continue
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % (pattern if y == 459 else 3) == 0:
                    pixels[3 * (480 * row + 240 - span // 2 + x) + 1] = 240
    return pixels


def log(arm, events):
    lines = (["ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"]
             if arm else ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(events, 21):
        row = f"code=940 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + row if arm else
                     f"native: Android ring3 pid={pid} {row} elapsed_ms=2")
    return "\n".join(lines)


class ClassPathTests(unittest.TestCase):
    def test_signed_input_and_offline_invocation(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            primary, secondary = archive.read("classes.dex"), archive.read("classes2.dex")
            for literal in (b"getClassLoader", b"loadClass", b"getName", b"dev.orbita.classpath.Helper"):
                self.assertIn(literal, primary)
            helper = b"Ldev/orbita/classpath/Helper;"
            self.assertNotIn(helper, primary)
            self.assertIn(helper, secondary)
        for arm in (False, True):
            check = Mock()
            args = ["classpath", "--out", "target/classpath"] + (["--arm"] if arm else [])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", args):
                case["main"]()
            check.assert_called_once()
            parsed, _, source = check.call_args.args
            options = check.call_args.kwargs
            self.assertEqual((parsed.arm, source), (arm, apk))
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["seed"], "seed-android-classpath")
            self.assertEqual(options["source"], "/home/user/Загрузки/ClassPath.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.classpath.apk")

    def test_two_visible_names_and_both_controls(self):
        visible = case["visible"]
        first, helper, activity = case["FIRST"], case["HELPER"], case["ACTIVITY"]
        opened = visible(strokes(112), "main", first, {})
        selected = visible(strokes(203), "main", helper, opened)
        self.assertEqual(set(selected), {helper, "Second DEX", "Activity"})
        self.assertIsNotNone(visible(strokes(266), "main", activity, selected))
        self.assertIsNone(visible(strokes(266), "main", activity, opened))
        for bad in [strokes(91), strokes(266, pattern=7), strokes(203),
                    *(strokes(266, missing=y) for y in (459, 513, 575))]:
            self.assertIsNone(visible(bad, "main", activity, selected))

    def test_reject_wrong_class_path_and_premature_events(self):
        self.assertEqual(tuple(event for step in case["STEPS"] for event in step[-1]), EVENTS)
        for arm in (False, True):
            with redirect_stdout(io.StringIO()):
                records = trace.audit(log(arm, EVENTS), arm, EVENTS)
                self.assertEqual(tuple(r[1:] for r in records), EVENTS)
                for bad in [EVENTS[1:], EVENTS + EVENTS[-1:], EVENTS[:3] + ((10, 11),) + EVENTS[4:]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        trace.audit(log(arm, bad), arm, EVENTS)
                with self.assertRaises((RuntimeError, ValueError)):
                    trace.audit(log(arm, EVENTS[:1]), arm, ())


if __name__ == "__main__":
    unittest.main()
