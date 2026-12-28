"""Host checks for the SessionOwner phone test. These do not boot a guest."""
from contextlib import redirect_stderr, redirect_stdout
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
    owner = runpy.run_path(str(HERE / "qemu-apk-sessionowner.py"))
finally:
    sys.path.pop(0)

# Expected tap, button count, status width, protected returns. Keep the
# reference order independent of the script's labels and tap coordinates.
PATH = (
    (944, 3, 244, ((10, 12), (2, 2), (17, 21))),
    (482, 2, 170, ((5, 5), (2, 2), (16, 20))),
    (513, 2, 148, ((7, 8),)),
    (575, 3, 244, ((5, 6),)),
    (544, 3, 109, ((8, 10),)),
    (482, 2, 109, ((5, 5), (2, 2), (16, 19))),
    (575, 3, 109, ((5, 6),)),
    (606, 3, 244, ((17, 20),)),
    (606, 3, 244, ((16, 18),)),
    (482, 2, 170, ((5, 5), (2, 2), (16, 20))),
)
EVENTS = tuple(event for step in PATH for event in step[-1])
READY = "ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"
APK = owner["APK"].read_bytes()


def serial(arm, records):
    lines = [READY] if arm else ["UEFI entry reached", "android offloaded to AP worker"]
    for pid, (calls, steps) in enumerate(records, 41):
        info = f"code=832 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + info if arm else
                     f"native: Android ring3 pid={pid} {info} elapsed_ms=1")
    return "\n".join(lines)


def strokes(buttons, width, *, missing=None, offset=0):
    """In-memory strokes for the mask tests, never saved as screenshots."""
    frame = bytearray(480 * 1040 * 3)
    rows = ([(428, width), (482, 128), (544, 66), (606, 115)] if buttons == 3
            else [(459, width), (513, 116), (575, 142)])
    for index, (y, span) in enumerate(rows):
        if missing == index:
            continue
        for row in range(y - 7, y + 7):
            start = 3 * (480 * row + 240 - span // 2 + offset)
            frame[start:start + 3 * span] = b"\xeb" * (3 * span)
    return frame


class SessionOwnerTests(unittest.TestCase):
    def test_signed_multidex_seed_and_cli(self):
        for arm in (False, True):
            check = Mock()
            argv = ["sessionowner", "--out", "target/test"]
            if arm:
                argv.extend(["--arm", "--cpus", "2"])
            with patch.dict(owner["release"], check=check), patch.object(sys, "argv", argv):
                owner["main"]()
            check.assert_called_once()
            args, _, apk = check.call_args.args
            self.assertEqual(args.arm, arm)
            self.assertEqual(apk.name, "SessionOwner.apk")
            options = check.call_args.kwargs
            self.assertEqual(options["name"], "android_sessionowner")
            self.assertEqual(options["seed"], "seed-android-sessionowner")
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["source"], "/home/user/Загрузки/SessionOwner.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.sessionowner.apk")
            with ZipFile(apk) as archive:
                self.assertIn(b"HomeActivity;", archive.read("classes.dex"))
                self.assertIn(b"SessionActivity;", archive.read("classes.dex"))
                self.assertIn(b"Session;", archive.read("classes2.dex"))
            self.assertIn(b"APK Sig Block 42", APK)
        with patch.object(sys, "argv", ["test", "--out", "tmp", "--cpus", "2"]), \
                redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            owner["main"]()

    def test_complete_events_for_each_target_only(self):
        audit = owner["audit"]
        for arm in (False, True):
            with redirect_stdout(io.StringIO()):
                self.assertEqual(audit(serial(arm, ()), arm, ()), [])
                rows = audit(serial(arm, EVENTS), arm, EVENTS)
            self.assertEqual(tuple(r[1:] for r in rows), EVENTS)
            log = serial(arm, EVENTS)
            wrong = [
                serial(arm, EVENTS + EVENTS[-1:]),
                serial(arm, EVENTS[1:]),
                serial(arm, EVENTS[:3] + EVENTS[:3] + EVENTS[3:]),
                serial(arm, EVENTS[:5] + ((16, 19),) + EVENTS[6:]),
                serial(arm, EVENTS[:11] + ((16, 20),) + EVENTS[12:]),
                serial(arm, EVENTS[:14] + ((17, 20),) + EVENTS[15:]),
                log.replace("code=832", "code=836", 1),
                log.replace("calls=10", "calls=0", 1),
                log.split("\n", 1)[1], log + "\n" + serial(not arm, EVENTS),
            ]
            for text in wrong:
                with redirect_stdout(io.StringIO()), self.assertRaises((RuntimeError, ValueError)):
                    audit(text, arm, EVENTS)
            with self.assertRaises((RuntimeError, ValueError)):
                audit(log, arm, ())

    def test_reject_unrelated_pixels_and_wrong_restored_screen(self):
        visible = owner["visible"]
        first = visible(strokes(3, 244), "home", "package", {})
        self.assertEqual(set(first), {"package", "inspect", "refresh", "open"})
        same = visible(strokes(2, 170), "detail", "same", first)
        self.assertIsNotNone(same)
        for invalid in (strokes(3, 244), strokes(2, 170), strokes(2, 109),
                        strokes(2, 148, missing=1), strokes(2, 148, missing=2),
                        strokes(2, 148, offset=12), bytes(480 * 1040 * 3)):
            self.assertIsNone(visible(invalid, "detail", "closed", same))
        empty = visible(strokes(3, 109), "home", "empty", first)
        self.assertIsNotNone(visible(strokes(2, 109), "detail", "empty", empty))
        self.assertIsNone(visible(strokes(2, 109), "home", "empty", empty))
        shifted = strokes(3, 244)
        for y in range(422, 433):
            start = 3 * (480 * y + 182)
            shifted[start:start + 360] = bytes(360)
        self.assertIsNone(visible(shifted, "home", "package", first))

    def run_phone(self, arm, fault=None):
        with tempfile.TemporaryDirectory() as out:
            phone = Mock(out=Path(out))
            taps = []
            phone.tap.side_effect = lambda x, y: taps.append((x, y))
            phone.log.read_text.side_effect = lambda **_: serial(
                arm, EVENTS[:1] if fault == "early" else
                tuple(event for step in PATH[:max(0, len(taps) - 1)] for event in step[-1]))

            def read(path):
                if path == owner["SOURCE"]:
                    return b"changed" if fault == "changed" and len(taps) > 4 else APK
                self.assertEqual(path, owner["SAVED"])
                if fault == "preinstalled":
                    return APK
                if not taps:
                    return None
                return b"other" if fault == "wrong" else APK

            def capture(name, predicate):
                if name == "installed":
                    frame = b"\xf0" * (480 * 1040 * 3)
                else:
                    y, count, span, _ = PATH[len(taps) - 2]
                    self.assertEqual(taps[-1], (340 if y == 944 else 405, y))
                    frame = strokes(count, span)
                    if name == "already-open":
                        last = taps.pop()
                        self.assertFalse(predicate(frame))
                        taps.append(last)
                self.assertTrue(predicate(frame), name)
                return frame

            phone.frame.side_effect = capture
            wait = Mock()
            expected = b"other" if fault == "unpinned" else APK
            review = Mock(return_value=bytes(480 * 1040 * 3))
            with patch.dict(owner["android"], review=review), redirect_stdout(io.StringIO()):
                owner["exercise"](phone, read, wait, expected, arm=arm)
            wait.assert_called_once()
            self.assertEqual(len(taps), 11)
            report = json.loads((phone.out / "result.json").read_text())
            self.assertEqual(report["event_count"], len(EVENTS))
            self.assertEqual(report["target"], "arm64" if arm else "x86_64")
            self.assertEqual([s["events"] for s in report["steps"]],
                             [[list(pair) for pair in step[-1]] for step in PATH])

    def test_two_screens_close_refresh_and_reopen(self):
        for arm in (False, True):
            self.run_phone(arm)

    def test_reject_early_start_preinstall_and_package_changes(self):
        for fault in ("early", "unpinned", "preinstalled", "wrong", "changed"):
            for arm in (False, True):
                with self.subTest(fault=fault, arm=arm), self.assertRaises((RuntimeError, ValueError)):
                    self.run_phone(arm, fault)


if __name__ == "__main__":
    unittest.main()
