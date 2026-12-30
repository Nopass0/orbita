"""Exercise the signed SharedQueue input and validate both event traces."""
import hashlib
from pathlib import Path
import runpy
import unittest
from zipfile import ZipFile

from test_qemu_apk_members import log

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-sharedqueue.py")))


class SharedQueue(unittest.TestCase):
    def test_two_signed_modules_and_the_callback(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as contents:
            first, second = contents.read("classes.dex"), contents.read("classes2.dex")
            for label in (b"postAtTime", b"postAtFrontOfQueue", b"removeCallbacksAndMessages",
                          b"SharedQueueActivity$Flush;", b"TASK", b"primary", b"Wrong order",
                          case["PROMPT"].encode(), case["PASS"].encode()):
                self.assertIn(label, first)
            for label in (b"SharedQueueApplication;", b"getMainLooper", b"primary"):
                self.assertIn(label, second)
            self.assertNotIn(b"SharedQueueActivity$Flush;", second)

    def test_only_the_first_click_can_enter_the_initializer(self):
        opened, first, second = (step[-1] for step in case["STEPS"])
        deliveries = ((6, 6), (12, 17), (12, 16))
        self.assertEqual(opened, ((11, 11), (2, 2), (13, 14)))
        self.assertEqual(first, ((43, 55),) + deliveries)
        self.assertEqual(second, ((39, 51),) + deliveries)
        expected = opened + first + second
        audit = case["trace"].audit
        for arm in (False, True):
            audit(log(arm, expected), arm, expected)
            for bad in (opened + second * 2, opened + first * 2,
                        opened + first + second[:1] + second[2:],
                        opened + first + second + deliveries,
                        expected[:-1], expected[:-2] + expected[-2:][::-1]):
                with self.assertRaises(RuntimeError):
                    audit(log(arm, bad), arm, expected)
