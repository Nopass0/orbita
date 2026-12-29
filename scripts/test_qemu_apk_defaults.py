"""Static APK and in-memory test doubles only. No code from the APK runs here."""
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    from test_qemu_apk_members import log
    case = runpy.run_path(str(HERE / "qemu-apk-defaults.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]
start = ((13, 13), (2, 2), (19, 22))
events = start + ((18, 19),) + start + ((20, 21),) + start


def strokes(blue=False):
    pixels = bytearray(480 * 1040 * 3)
    for y, span in [(459, 102 if blue else 78), (513, 104), (575, 113)]:
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x % 3 == 0 or x == span - 1:
                    pixels[3 * (480 * row + 240 - span // 2 + x) + 1] = 240
    return pixels


class DefaultsTests(unittest.TestCase):
    def test_reviewed_apk_and_both_guest_options(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as z:
            code = z.read("classes.dex")
            for marker in (b"Landroid/preference/PreferenceManager;", b"getDefaultSharedPreferences",
                           b"getSharedPreferences", b"dev.orbita.defaults_preferences",
                           b"Blue selected", b"App ready", b"remove", b"apply"):
                self.assertIn(marker, code)
        for arm in (False, True):
            check = Mock()
            argv = ["defaults", "--out", "target/defaults"] + (["--arm"] if arm else [])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            check.assert_called_once()
            parsed, _, source = check.call_args.args
            options = check.call_args.kwargs
            self.assertEqual((parsed.arm, source), (arm, apk))
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["seed"], "seed-android-defaults")
            self.assertEqual(options["source"], "/home/user/Загрузки/Defaults.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.defaults.apk")

    def test_exact_private_state_and_rejections(self):
        snapshot, record = case["snapshot"], case["record"]
        boot = (b"ORBPREF\x01\x13dev.orbita.defaults" + bytes.fromhex(case["SHA256"])
                + b"\x01\x1fdev.orbita.defaults_preferences\x04boot\x02\x09\x00App ready")
        self.assertEqual(record(False), boot)
        saved = record(True)
        self.assertTrue(saved.endswith(b"\x1fdev.orbita.defaults_preferences\x06choice\x02\r\x00Blue selected"))
        for stage in ["review", "installed"]:
            self.assertIsNone(snapshot(lambda _: None, stage))
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: boot, stage)
        for bad in [None, boot, saved[:-1], saved + b"!", saved.replace(b"dev.", b"foo."),
                    saved.replace(bytes.fromhex(case["SHA256"]), bytes(32))]:
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: bad, "reopened")
        with patch("time.sleep"):
            read = Mock(side_effect=[boot, saved])
            self.assertEqual(snapshot(read, "saved")["bytes"], len(saved))
            self.assertEqual(read.call_count, 2)
            with patch("time.monotonic", side_effect=[0, 1, 50]), self.assertRaises(TimeoutError):
                snapshot(lambda _: boot, "saved")

    def test_review_open_save_reopen_reset_and_second_reopen(self):
        self.assertEqual(tuple(r for step in case["STEPS"] for r in step[-1]), events)
        expected = case["APK"].read_bytes()
        with TemporaryDirectory() as tmp:
            for arm in (False, True):
                phone = Mock(out=Path(tmp))
                disk = {case["SOURCE"]: expected}
                counts = [0]
                phone.log.read_text.side_effect = lambda **_: log(arm, events[:counts[0]])

                def frame(name, ready):
                    if name == "installed":
                        disk[case["SAVED"]] = expected
                    elif not name.endswith("-review"):
                        counts[0] += 3 if name in ("opened", "reopened", "after-reset") else 1
                        blue = name in ("saved", "reopened")
                        disk[case["STATE"]] = case["record"](blue)
                        pixels = strokes(blue)
                        self.assertTrue(ready(pixels))
                        self.assertFalse(ready(strokes(not blue)))
                        return pixels
                    return bytes(1)

                phone.frame.side_effect = frame
                with patch.dict(trace.android, review=Mock()), patch.object(trace, "fraction", return_value=1), \
                        patch.object(trace, "tap") as tap, redirect_stdout(io.StringIO()):
                    case["exercise"](phone, disk.get, Mock(), expected, arm=arm)
                self.assertEqual([c.args[2] for c in tap.call_args_list],
                                 [944, 944, 513, 90, 194, 944, 575, 90, 194, 944])
                report = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(report["event_count"], len(events))
                states = [s["private_state"] for s in report["steps"]]
                self.assertEqual(states, [states[0], states[1], states[1], states[0], states[0]])
                self.assertNotEqual(states[0], states[1])


if __name__ == "__main__":
    unittest.main()
