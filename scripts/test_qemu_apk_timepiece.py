"""Test Timepiece frame predicates and trace rejection without running APK code."""
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

from test_qemu_apk_defaults import review_card
from test_qemu_apk_members import log

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-timepiece.py")))
trace = case["trace"]


def sample(*, offset=0, width=170, y=524):
    # Synthetic unit-test patterns. No frame leaves the test process.
    pixels = bytearray(480 * 1040 * 3)
    left = (480 - width) // 2 + offset
    for row in range(y - 6, y + 6):
        for x in range(left, left + width, 2):
            pixels[3 * (480 * row + x) + 1] = 224
    return pixels


class Timepiece(unittest.TestCase):
    def test_signed_input_and_label_changes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as contents:
            dex = contents.read("classes.dex")
            for field in (b"currentTimeMillis", b"nanoTime", b"elapsedRealtime", b"uptimeMillis",
                          b"Clock check failed", case["PROMPT"].encode(), case["PASS"].encode()):
                self.assertIn(field, dex)
        visible = case["visible"]
        initial = sample()
        prompt = visible(initial, "clock", case["PROMPT"], {})
        passed = sample(offset=1)
        check = lambda pixels: visible(pixels, "clock", case["PASS"], prompt)
        self.assertIsNotNone(check(passed))
        self.assertIsNone(visible(passed, "clock", case["PASS"], {}))
        for wrong in (initial, passed[:-1], sample(width=156), sample(y=489), sample(offset=10)):
            self.assertIsNone(check(wrong))

    def test_both_samples_need_distinct_events_and_the_success_path(self):
        source = case["APK"].read_bytes()
        events = ((2, 2), (12, 14), (16, 30), (16, 30))
        with TemporaryDirectory() as folder:
            for arm in (False, True):
                phone = Mock(out=Path(folder))
                disk = {case["SOURCE"]: source}
                counts = [0]
                phone.log.read_text.side_effect = lambda **_: log(arm, events[:counts[0]])

                def frame(name, ready):
                    if name == "installed":
                        disk[case["SAVED"]] = source
                        return review_card(False)
                    pixels = sample(offset=int(name != "opened"))
                    self.assertFalse(ready(pixels))
                    counts[0] += 2 if name == "opened" else 1
                    self.assertTrue(ready(pixels))
                    if name != "opened":
                        self.assertFalse(ready(sample()))
                    return pixels

                phone.frame.side_effect = frame
                with patch.dict(trace.android, review=Mock(return_value=bytes(480 * 1040 * 3))), \
                        patch.object(trace, "tap") as tap, redirect_stdout(io.StringIO()):
                    case["exercise"](phone, disk.get, Mock(), source, arm=arm)
                self.assertEqual([c.args[2] for c in tap.call_args_list], [944, 944, 524, 524])
                report = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(report["event_count"], len(events))
                with self.assertRaises(RuntimeError), redirect_stdout(io.StringIO()):
                    trace.audit(log(arm, events[:-1] + ((16, 20),)), arm, events)
