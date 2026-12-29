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


def review_card(hover=False, *, remove=True, offset=0, identity=0):
    pixels = bytearray(480 * 1040 * 3)

    def band(x, y, w, h, color):
        for row in range(y, y + h):
            at = 3 * (row * 480 + x)
            pixels[at:at + 3 * w] = bytes(color) * w

    white = (235, 235, 250)
    band(219, 922, 244, 47, (39, 84, 209) if hover else (35, 98, 229))
    band(313 + offset, 943, 56, 3, white)
    if remove:
        band(183, 942, 9, 3, white)
    band(96 + identity, 146, 90, 6, white)
    band(35 + identity, 308, 198, 5, white)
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

    def test_reopening_normalizes_only_open_hover_and_rejects_a_stale_or_different_screen(self):
        hover, normal = review_card(True), review_card()
        self.assertGreater(trace.fraction(normal, hover, trace.SHEET, 35), 0.22)
        for first, second in ((hover, normal), (normal, hover), (normal, normal)):
            self.assertTrue(trace.same_review(second, first))
        wrong_sheet = review_card()
        for y in range(930, 952):
            at = 3 * (480 * y + 52)
            wrong_sheet[at:at + 180] = b"\xff" * 180
        for invalid in (strokes(True), review_card(remove=False), review_card(offset=1),
                        review_card(identity=28), wrong_sheet, bytes(len(normal)), normal[:-1]):
            self.assertFalse(trace.same_review(invalid, hover))
        self.assertFalse(trace.same_review(strokes(True), strokes(True)))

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
                        card = review_card(not arm)
                        self.assertTrue(ready(card))
                        self.assertFalse(ready(strokes(True)))
                        return card
                    if name.endswith("-review"):
                        # Exercise the real card predicate with a resting
                        # pointer, before adding any new native events.
                        card = review_card()
                        self.assertTrue(ready(card))
                        self.assertFalse(ready(review_card(remove=False)))
                        self.assertFalse(ready(strokes(True)))
                        return card
                    counts[0] += 3 if name in ("opened", "reopened", "after-reset") else 1
                    blue = name in ("saved", "reopened")
                    disk[case["STATE"]] = case["record"](blue)
                    pixels = strokes(blue)
                    self.assertTrue(ready(pixels))
                    self.assertFalse(ready(strokes(not blue)))
                    return pixels

                phone.frame.side_effect = frame
                with patch.dict(trace.android, review=Mock(return_value=bytes(480 * 1040 * 3))), \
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
