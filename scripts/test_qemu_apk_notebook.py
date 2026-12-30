"""Offline checks for the two-DEX Notebook test scenario."""
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import runpy
import sys
from unittest.mock import Mock, patch
import unittest
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    case = runpy.run_path(str(HERE / "qemu-apk-notebook.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]
START = ((9, 12), (2, 2), (10, 17))
DETAIL = ((5, 5), (2, 2), (11, 15))
DONE = ((2, 2),)
EVENTS = START + (DETAIL + DONE) * 2 + START + DETAIL


def strokes(rows, *, pattern=3):
    """Negative tests use only in-memory masks, never guest captures."""
    pixels = bytearray(480 * 1040 * 3)
    for y, span in rows:
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % (pattern if y == 512 else 3) == 0:
                    pixels[3 * (480 * row + 240 - span // 2 + x) + 1] = 240
    return pixels


def log(arm, events):
    lines = (["ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"]
             if arm else ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(events, 32):
        row = f"code=1640 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + row if arm else
                     f"native: Android ring3 pid={pid} {row} elapsed_ms=2")
    return "\n".join(lines)


class NotebookTests(unittest.TestCase):
    def test_signed_apk_selects_both_original_dex_files(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            first, second = archive.read("classes.dex"), archive.read("classes2.dex")
            for mod in [first, second]:
                for literal in [b"<clinit>", b"NotebookApplication;", b"Defaults;", b"enabled"]:
                    self.assertIn(literal, mod)
            self.assertIn(b"revision", first)
            self.assertIn(b"pageLimit", second)
        for arm in (False, True):
            check = Mock()
            args = ["notebook", "--out", "target/notebook"] + (["--arm"] if arm else [])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", args):
                case["main"]()
            check.assert_called_once()
            parsed, _, source = check.call_args.args
            options = check.call_args.kwargs
            self.assertEqual((parsed.arm, source), (arm, apk))
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["seed"], "seed-android-notebook")
            self.assertEqual(options["source"], "/home/user/Загрузки/Notebook.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.notebook.apk")

    def test_distinguish_the_error_messages_and_detect_changed_digits(self):
        visible = case["visible"]
        home = case["HOME"]
        # The 480 × 1040 ARM64 guest measures 127 px for the home
        # title. "Settings unavailable" spans about 148 px in Onest.
        normal = strokes([(490, 127), (544, 155)])
        self.assertIsNotNone(visible(normal, "home", home, {}))
        for width in (137, 148, 172):
            error = strokes([(490, width), (544, 155)])
            self.assertIsNone(visible(error, "home", home, {}))
        rows = [(468, 77), (512, 20), (566, 42)]
        first = visible(strokes(rows), "detail", "42", {})
        self.assertEqual(set(first), {"42", "Page limit", "Done"})
        self.assertIsNotNone(visible(strokes(rows), "detail", "42", first))
        self.assertIsNone(visible(strokes(rows, pattern=4), "detail", "42", first))
        for i in range(3):
            self.assertIsNone(visible(strokes(rows[:i] + rows[i + 1:]), "detail", "42", {}))
        for width in [9, 70]:
            self.assertIsNone(visible(strokes([rows[0], (512, width), rows[2]]), "detail", "42", {}))

    def test_detect_skipped_or_repeated_initializers(self):
        self.assertEqual(tuple(event for step in case["STEPS"] for event in step[-1]), EVENTS)
        for arm in (False, True):
            with redirect_stdout(io.StringIO()):
                records = trace.audit(log(arm, EVENTS), arm, EVENTS)
                self.assertEqual(tuple(r[1:] for r in records), EVENTS)
                for bad in [EVENTS[1:], START + START[:1] + EVENTS[len(START):], EVENTS[:-1]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        trace.audit(log(arm, bad), arm, EVENTS)
                with self.assertRaises((RuntimeError, ValueError)):
                    trace.audit(log(arm, EVENTS[:1]), arm, ())


if __name__ == "__main__":
    unittest.main()
