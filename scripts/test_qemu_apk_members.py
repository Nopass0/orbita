"""Host-only checks for the Members APK test harness."""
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
    case = runpy.run_path(str(HERE / "qemu-apk-members.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]
EVENTS = ((5, 5), (10, 12), (10, 11), (10, 12), (10, 12), (10, 11), (10, 12), (10, 11))


def strokes(width, *, missing=None, pattern=3):
    """In-memory strokes for rejection tests, never saved as guest captures."""
    pixels = bytearray(480 * 1040 * 3)
    for y, span in [(459, width), (513, 105), (575, 86)]:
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


class MembersTests(unittest.TestCase):
    def test_signed_input_and_offline_invocation(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            self.assertNotIn("classes2.dex", archive.namelist())
            primary = archive.read("classes.dex")
            for literal in (b"Ljava/util/HashSet;", b"Ljava/util/Set;", b"contains", b"add",
                            b"Welcome, Ada", b"Checked in", b"Already here", b"No entry"):
                self.assertIn(literal, primary)
        for arm in (False, True):
            check = Mock()
            args = ["members", "--out", "target/members"] + (["--arm"] if arm else [])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", args):
                case["main"]()
            check.assert_called_once()
            parsed, _, source = check.call_args.args
            options = check.call_args.kwargs
            self.assertEqual((parsed.arm, source), (arm, apk))
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["seed"], "seed-android-members")
            self.assertEqual(options["source"], "/home/user/Загрузки/Members.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.members.apk")

    def test_visible_changes_and_distinct_guest_outcomes(self):
        visible = case["visible"]
        history = {}
        for step, (width, pattern) in zip(case["STEPS"], [
                (70, 3), (66, 4), (106, 3), (83, 4), (95, 5), (83, 4), (95, 5)], strict=True):
            title = step[3]
            frame = strokes(width, pattern=pattern)
            self.assertIsNotNone(visible(frame, "main", title, history))
            for missing in (459, 513, 575):
                self.assertIsNone(visible(strokes(width, missing=missing), "main", title, history))
            history.update(visible(frame, "main", title, history))
        self.assertIsNone(visible(strokes(70), "main", "No entry", history))
        self.assertIsNone(visible(strokes(95), "main", "Already here", history))
        self.assertIsNone(visible(strokes(106), "main", "Welcome, Ada", {"Checked in": history["Welcome, Ada"]}))

    def test_reject_repeated_add_returning_true_and_premature_events(self):
        self.assertEqual(tuple(event for step in case["STEPS"] for event in step[-1]), EVENTS)
        for arm in (False, True):
            with redirect_stdout(io.StringIO()):
                records = trace.audit(log(arm, EVENTS), arm, EVENTS)
                self.assertEqual(tuple(r[1:] for r in records), EVENTS)
                for bad in [EVENTS[1:], EVENTS + EVENTS[-1:], EVENTS[:5] + ((10, 12),) + EVENTS[6:]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        trace.audit(log(arm, bad), arm, EVENTS)
                with self.assertRaises((RuntimeError, ValueError)):
                    trace.audit(log(arm, EVENTS[:1]), arm, ())


if __name__ == "__main__":
    unittest.main()
