"""Host-only checks for the ClassLinks APK test harness."""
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
    case = runpy.run_path(str(HERE / "qemu-apk-classlinks.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]
EVENTS = ((2, 2), (10, 12), (15, 24), (17, 28), (15, 24), (17, 28))


def strokes(width, *, missing=None, pattern=3):
    """In-memory strokes for rejection tests, never saved as guest captures."""
    pixels = bytearray(480 * 1040 * 3)
    for y, span in [(459, width), (513, 91), (575, 112)]:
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


class ClassLinksTests(unittest.TestCase):
    def test_signed_input_and_offline_invocation(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            primary, secondary = archive.read("classes.dex"), archive.read("classes2.dex")
            for literal in (b"getClassLoader", b"loadClass", b"empty", b"dev.orbita.classlinks.Helper"):
                self.assertIn(literal, primary)
            helper = b"Ldev/orbita/classlinks/Helper;"
            self.assertIn(helper, primary)
            self.assertIn(helper, secondary)
            for entry in (primary, secondary):
                for value in (b"[I", b"[B", b"empty"):
                    self.assertIn(value, entry)
        for arm in (False, True):
            check = Mock()
            args = ["classlinks", "--out", "target/classlinks"] + (["--arm"] if arm else [])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", args):
                case["main"]()
            check.assert_called_once()
            parsed, _, source = check.call_args.args
            options = check.call_args.kwargs
            self.assertEqual((parsed.arm, source), (arm, apk))
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["seed"], "seed-android-classlinks")
            self.assertEqual(options["source"], "/home/user/Загрузки/ClassLinks.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.classlinks.apk")

    def test_two_successes_have_distinct_masks_and_reject_the_error_message(self):
        visible = case["visible"]
        first, byte, integer = case["FIRST"], case["BYTES"], case["INTS"]
        opened = visible(strokes(123), "main", first, {})
        selected = visible(strokes(68), "main", byte, opened)
        self.assertEqual(set(selected), {byte, "Byte array", "Integer array"})
        self.assertIsNotNone(visible(strokes(108), "main", integer, selected))
        self.assertIsNone(visible(strokes(69, pattern=6), "main", byte, selected))
        for status in (first, byte, integer):
            self.assertIsNone(visible(strokes(92), "main", status, {}))
        for row in (459, 513, 575):
            self.assertIsNone(visible(strokes(108, missing=row), "main", integer, selected))

    def test_reject_wrong_class_path_and_premature_events(self):
        self.assertEqual(tuple(event for step in case["STEPS"] for event in step[-1]), EVENTS)
        for arm in (False, True):
            with redirect_stdout(io.StringIO()):
                records = trace.audit(log(arm, EVENTS), arm, EVENTS)
                self.assertEqual(tuple(r[1:] for r in records), EVENTS)
                for bad in [EVENTS[1:], EVENTS + EVENTS[-1:], EVENTS[:3] + ((12, 18),) + EVENTS[4:], EVENTS[:2] + ((10, 13),) + EVENTS[3:]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        trace.audit(log(arm, bad), arm, EVENTS)
                with self.assertRaises((RuntimeError, ValueError)):
                    trace.audit(log(arm, EVENTS[:1]), arm, ())


if __name__ == "__main__":
    unittest.main()
