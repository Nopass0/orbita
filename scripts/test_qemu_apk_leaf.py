"""Host checks for the signed Fragment listener and its offline guest route."""
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

import phone_apk_ci

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-leaf.py")))
flow, trace = case["flow"], case["trace"]


def sample(width, y=167):
    frame = bytearray(480 * 1040 * 3)
    left = 240 - width // 2
    for row in range(y - 7, y + 8):
        for x in range(left, left + width, 2):
            frame[3 * (480 * row + x) + 1] = 255
    return frame


class Leaf(TestCase):
    def test_listener_and_both_guest_routes(self):
        apk = case["APK"]
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"Lactions/Open;", b"ReaderFragment", b"setOnClickListener",
                           b"getClass", b"startActivityForResult", b"onActivityResult"):
                self.assertIn(symbol, dex)
            self.assertNotIn(case["DATA"], dex)
            self.assertNotIn(b"onOptionsItemSelected", dex)
        for arm in (True, False):
            argv = ["leaf", "--out", "target/leaf"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-leaf")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Leaf.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.leaf.apk")
        argv, frames, events = phone_apk_ci.scenario("leaf")
        self.assertEqual(argv, ["qemu-apk-leaf.py"])
        self.assertEqual(frames, ("opened", "cancelled-picker", "cancelled-confirm", "cancelled",
                                 "document-picker", "document-confirm", "document"))
        self.assertEqual(events, ((2, 2), (26, 32), (11, 12), (4, 8), (11, 12), (31, 47)))

    def test_only_the_button_changes_and_stale_captions_fail(self):
        self.assertFalse(flow.menu)
        self.assertEqual(flow.select_y, 167)
        prior = flow.visible(sample(111), "main", flow.initial, {})
        self.assertIsNotNone(prior)
        self.assertIsNotNone(flow.visible(sample(85), "main", "Cancelled", prior))
        text = case["DATA"].decode()
        self.assertIsNotNone(flow.visible(sample(141), "main", text, prior))
        for bad in (sample(111), sample(85), sample(141, 215)):
            self.assertIsNone(flow.visible(bad, "main", text, prior))
