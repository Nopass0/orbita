"""Host checks for TypeNames input, text regions and protected event order."""
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    case = runpy.run_path(str(HERE / "qemu-apk-typenames.py"))
finally:
    sys.path.pop(0)

trace = case["trace"]
ACTIVITY = "dev.orbita.typenames.NameActivity"
APPLICATION = "dev.orbita.typenames.NameApplication"
STRING = "java.lang.String"
EXPECTED = (
    ("activity", 944, ACTIVITY, 266, ((7, 7), (2, 2), (16, 21))),
    ("application", 482, APPLICATION, 292, ((10, 12),)),
    ("activity-again", 544, ACTIVITY, 266, ((8, 10),)),
    ("string", 606, STRING, 114, ((10, 12),)),
    ("application-again", 482, APPLICATION, 292, ((10, 12),)),
)
EVENTS = tuple(event for step in EXPECTED for event in step[-1])
APK = case["APK"].read_bytes()


def serial(arm, events):
    lines = (["ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"]
             if arm else ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(events, 21):
        row = f"code=940 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + row if arm else
                     f"native: Android ring3 pid={pid} {row} elapsed_ms=2")
    return "\n".join(lines)


def strokes(width, *, blank=None, unrelated=False):
    """Exercise masks using in-memory strokes, without any guest capture."""
    frame = bytearray(480 * 1040 * 3)
    for y, span in [(428, width), (482, 96), (544, 66), (606, 51)]:
        if y == blank:
            continue
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % (7 if unrelated and y == 428 else 3) == 0:
                    at = 3 * (480 * row + 240 - span // 2 + x)
                    frame[at:at + 3] = b"\xf0" * 3
    return frame


class TypeNamesTests(unittest.TestCase):
    def test_both_cli_targets_pin_the_same_two_dex_apk(self):
        for arm in (False, True):
            check = Mock()
            args = ["typenames", "--out", "target/typenames"]
            if arm:
                args.extend(["--arm", "--cpus", "2"])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", args):
                case["main"]()
            check.assert_called_once()
            parsed, _, apk = check.call_args.args
            kw = check.call_args.kwargs
            self.assertEqual(parsed.arm, arm)
            self.assertEqual(kw["name"], "android_typenames")
            self.assertEqual(kw["source"], "/home/user/Загрузки/TypeNames.apk")
            self.assertEqual(kw["saved"], "/home/user/Android/dev.orbita.typenames.apk")
            self.assertEqual(kw["seed"], "seed-android-typenames")
            self.assertEqual(kw["runner"].keywords, {"arm": arm})
            with ZipFile(apk) as archive:
                self.assertIn(b"NameActivity;", archive.read("classes.dex"))
                self.assertIn(b"NameApplication;", archive.read("classes2.dex"))
                self.assertIn(b"getClass", archive.read("classes2.dex"))
                self.assertIn(b"getName", archive.read("classes.dex"))

    def test_common_prefix_buttons_and_repeated_labels(self):
        visible = case["visible"]
        first = visible(strokes(266), "main", ACTIVITY, {})
        self.assertEqual(set(first), {ACTIVITY, "Application", "Activity", "String"})
        self.assertIsNone(visible(strokes(292), "main", APPLICATION, {}))
        self.assertIsNotNone(visible(strokes(292), "main", APPLICATION, first))
        for bad in [strokes(266), strokes(114), strokes(292, unrelated=True),
                    *(strokes(292, blank=y) for y in [428, 482, 544, 606])]:
            self.assertIsNone(visible(bad, "main", APPLICATION, first))
        self.assertIsNone(visible(strokes(266, unrelated=True), "main", ACTIVITY, first))
        self.assertIsNone(visible(strokes(292), "main", STRING, first))

    def test_wrong_class_branch_duplicate_and_premature_calls(self):
        for arm in (True, False):
            with redirect_stdout(io.StringIO()):
                records = trace.audit(serial(arm, EVENTS), arm, EVENTS)
            self.assertEqual(tuple(r[1:] for r in records), EVENTS)
            for wrong in [EVENTS[:-1], EVENTS + EVENTS[-1:], EVENTS[:3] + ((9, 10),) + EVENTS[4:],
                          EVENTS[:4] + ((7, 8),) + EVENTS[5:], EVENTS[:3] + EVENTS]:
                with redirect_stdout(io.StringIO()), self.assertRaises((RuntimeError, ValueError)):
                    trace.audit(serial(arm, wrong), arm, EVENTS)
            with self.assertRaises((RuntimeError, ValueError)):
                trace.audit(serial(arm, EVENTS[:1]), arm, ())

    def test_inputs_frames_and_report_match_all_five_states(self):
        for arm in (False, True):
            with tempfile.TemporaryDirectory() as temp:
                phone = Mock(out=Path(temp))
                taps = []
                phone.tap.side_effect = lambda x, y: taps.append((x, y))

                def read(path):
                    if path == case["SOURCE"]:
                        return APK
                    self.assertEqual(path, case["SAVED"])
                    return APK if taps else None

                def capture(name, predicate):
                    if name == "installed":
                        data = b"\xee" * (480 * 1040 * 3)
                    else:
                        step, y, _, width, _ = EXPECTED[len(taps) - 2]
                        self.assertEqual(name, step)
                        self.assertEqual(taps[-1], (340 if y == 944 else 405, y))
                        data = strokes(width)
                        pending = taps.pop()
                        self.assertFalse(predicate(data))
                        taps.append(pending)
                    self.assertTrue(predicate(data), name)
                    return data

                def log(**_):
                    group = EXPECTED[:max(len(taps) - 1, 0)]
                    return serial(arm, [r for step in group for r in step[-1]])

                phone.log.read_text.side_effect = log
                phone.frame.side_effect = capture
                wait = Mock()
                review = Mock(return_value=bytes(480 * 1040 * 3))
                with patch.dict(trace.android, review=review), redirect_stdout(io.StringIO()):
                    case["exercise"](phone, read, wait, APK, arm=arm)
                wait.assert_called_once()
                report = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(report["event_count"], 7)
                self.assertEqual(report["target"], "arm64" if arm else "x86_64")
                self.assertEqual([r["status"] for r in report["steps"]], [s[2] for s in EXPECTED])
                self.assertEqual([r["events"] for r in report["steps"]],
                                 [[list(event) for event in s[-1]] for s in EXPECTED])

    def test_signature_pin_rejects_a_different_package_before_review(self):
        phone = Mock()
        with self.assertRaises(RuntimeError):
            case["exercise"](phone, Mock(), Mock(), b"other", arm=False)
        phone.tap.assert_not_called()


if __name__ == "__main__":
    unittest.main()
