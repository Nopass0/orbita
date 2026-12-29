"""Review and exact saved-URL checks for an offline native preference launch."""
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

import phone_apk_ci

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-voyage.py")))
trace = case["trace"]


def captions(widths, top=457):
    frame = bytearray(480 * 1040 * 3)
    for i, width in enumerate(widths):
        center = top + 44 * i
        for y in range(center - 7, center + 8):
            for x in range(40, 40 + width, 2):
                frame[3 * (480 * y + x) + 1] = 255
    return frame


class Voyage(TestCase):
    def test_static_dex_and_both_guest_routes(self):
        apk = case["APK"]
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"onPreferenceClick", b"setOnPreferenceClickListener", b"PreferenceFragment",
                           b"android.intent.action.VIEW", case["URL"], b"startActivity", b"setData"):
                self.assertIn(symbol, dex)
            self.assertNotIn(b"ClipboardManager", dex)
            self.assertNotIn(b"android.intent.action.SEND", dex)
        for arm in (True, False):
            argv = ["voyage", "--out", "target/voyage"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-voyage")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Voyage.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.voyage.apk")
        argv, frames, events = phone_apk_ci.scenario("voyage")
        self.assertEqual(argv, ["qemu-apk-voyage.py"])
        self.assertEqual(frames, ("opened", "review-link", "cancelled", "confirm-link",
                                 "browser", "address", "editor", "pasted", "saved"))
        self.assertEqual(events, ((2, 2), (24, 29), (10, 11), (10, 11)))

    def test_rejects_missing_caption_stale_summary_and_partial_frame(self):
        match = case["settings"]
        rows = [45, 63, 95, 87]
        reference = match(captions(rows))
        self.assertIsNotNone(reference)
        self.assertIsNotNone(match(captions(rows, 460), reference))
        for i in range(4):
            altered = rows.copy()
            altered[i] = 0
            self.assertIsNone(match(captions(altered), reference))
        self.assertIsNone(match(captions([45, 63, 95, 105]), reference))
        self.assertIsNone(match(b""))
        self.assertIsNone(case["review"](captions(rows)))

    def test_early_save_different_url_installation_and_network_fail(self):
        check = case["storage"]
        files = {case["SOURCE"]: b"apk"}
        check(files.get, b"apk", False, False)
        with self.assertRaises(RuntimeError):
            check(files.get, b"apk", True, False)
        files[case["SAVED"]] = b"apk"
        check(files.get, b"apk", True, False)
        files[case["DOCUMENT"]] = case["URL"]
        check(files.get, b"apk", True, True)
        with self.assertRaises(RuntimeError):
            check(files.get, b"apk", True, False)
        for name, bad in (("DOCUMENT", case["URL"] + b"\n"), ("STATE", b"x"), ("SOURCE", b"y")):
            broken = {**files, case[name]: bad}
            with self.assertRaises(RuntimeError):
                check(broken.get, b"apk", True, True)
        with patch.object(trace, "audit") as audit:
            for marker in ("virtio-net", "e1000 up", "DHCP bound", "ARM64 HTTP ", "disk error"):
                with self.assertRaises(RuntimeError):
                    case["offline"](marker, True, ())
            audit.assert_not_called()
