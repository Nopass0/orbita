"""Test MainQueue frame predicates and trace rejection without running APK code."""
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

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-mainqueue.py")))
trace = case["trace"]


def sample(*, offset=0, width=140, y=524):
    # Synthetic unit-test patterns. No frame leaves the test process.
    pixels = bytearray(480 * 1040 * 3)
    left = (480 - width) // 2 + offset
    for row in range(y - 6, y + 6):
        for x in range(left, left + width, 2):
            pixels[3 * (480 * row + x) + 1] = 224
    return pixels


class MainQueue(unittest.TestCase):
    def test_signed_input_and_label_changes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as contents:
            dex = contents.read("classes.dex")
            for field in (b"post", b"postDelayed", b"removeCallbacks", b"myLooper", b"getMainLooper",
                          b"First callback", b"Wrong order", case["PROMPT"].encode(), case["PASS"].encode()):
                self.assertIn(field, dex)
        visible = case["visible"]
        initial = sample()
        prompt = visible(initial, "queue", case["PROMPT"], {})
        passed = sample(width=120, offset=1)
        check = lambda pixels: visible(pixels, "queue", case["PASS"], prompt)
        self.assertIsNotNone(check(passed))
        self.assertIsNone(visible(passed, "queue", case["PASS"], {}))
        for wrong in (initial, passed[:-1], sample(width=156), sample(y=489), sample(offset=10)):
            self.assertIsNone(check(wrong))

    def test_both_samples_need_distinct_events_and_the_success_path(self):
        source = case["APK"].read_bytes()
        group = ((36, 47), (12, 17), (12, 16))
        events = ((2, 2), (18, 19)) + group * 2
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
                    pixels = sample() if name == "opened" else sample(width=120, offset=1)
                    self.assertFalse(ready(pixels))
                    if name != "opened":
                        counts[0] += 2
                        self.assertFalse(ready(pixels))
                        counts[0] += 1
                    else:
                        counts[0] += 2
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
                for bad in (events[:-1], events[:-2] + group[:2], events + group[1:],
                            events[:-2] + group[:0:-1]):
                    with self.assertRaises(RuntimeError), redirect_stdout(io.StringIO()):
                        trace.audit(log(arm, bad), arm, events)
