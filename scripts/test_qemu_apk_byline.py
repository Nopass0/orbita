"""Host checks for the signed document query and its offline guest route."""
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

import phone_apk_ci

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-byline.py")))
flow, trace = case["flow"], case["trace"]


def sample(width, y=167):
    frame = bytearray(480 * 1040 * 3)
    left = 240 - width // 2
    for row in range(y - 7, y + 8):
        for x in range(left, left + width, 2):
            frame[3 * (480 * row + x) + 1] = 255
    return frame


class Byline(TestCase):
    def test_listener_and_both_guest_routes(self):
        apk = case["APK"]
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"Lactions/Open;", b"ReaderFragment", b"setOnClickListener",
                           b"getClass", b"startActivityForResult", b"onActivityResult",
                           b"FileName", b"_display_name", b"query", b"moveToFirst", b"getString", b"close"):
                self.assertIn(symbol, dex)
            self.assertNotIn(case["DATA"], dex)
            self.assertNotIn(b"Note.txt", dex)
            self.assertNotIn(b"onOptionsItemSelected", dex)
        for arm in (True, False):
            argv = ["byline", "--out", "target/byline"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-byline")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Byline.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.byline.apk")
        argv, frames, events = phone_apk_ci.scenario("byline")
        self.assertEqual(argv, ["qemu-apk-byline.py"])
        self.assertEqual(frames, ("opened", "cancelled-picker", "cancelled-confirm", "cancelled",
                                 "document-picker", "document-confirm", "document"))
        self.assertEqual(events, ((2, 2), (30, 37), (11, 12), (7, 11), (11, 12), (46, 73)))

    def test_approval_needs_both_name_and_data_and_cancellation_needs_neither(self):
        self.assertFalse(flow.menu)
        self.assertEqual(flow.select_y, 167)
        prior = flow.visible(sample(111), "main", flow.initial, {})
        self.assertIsNotNone(prior)
        self.assertIsNotNone(flow.visible(sample(85), "main", "Cancelled", prior))
        text = case["DATA"].decode()
        body = sample(123, 221)
        name = sample(69)
        for bad in (sample(111), sample(85), name, body):
            self.assertIsNone(flow.visible(bad, "main", text, prior))
        for frame in (sample(111), sample(85), name):
            frame[3 * 480 * 195:] = body[3 * 480 * 195:]
            self.assertIsNone(flow.visible(frame, "main", "Cancelled", prior))
            if frame is name:
                result = flow.visible(frame, "main", text, prior)
                self.assertEqual(set(result), {"Note.txt", text})
            else:
                self.assertIsNone(flow.visible(frame, "main", text, prior))
