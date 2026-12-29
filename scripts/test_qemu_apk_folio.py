"""Host-only protocol checks. Synthetic frames and logs never stand in for a guest run."""
from contextlib import redirect_stdout
import hashlib
from io import StringIO
from pathlib import Path
import runpy
import sys
import tempfile
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

import apk_phone_document as doc
import phone_apk_ci

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-folio.py")))
flow, trace = case["flow"], case["trace"]


def sample(width, menu=False, extra=False):
    frame = bytearray(480 * 1040 * 3)
    for center, span in [(144, 109 if menu else 141), (203 if menu else 215, width),
                         (257, 79 if extra else 0)]:
        left = 240 - span // 2
        for y in range(center - 7, center + 8):
            for x in range(left, left + span, 2):
                frame[3 * (480 * y + x) + 1] = 255
    return frame


class Folio(TestCase):
    def test_signed_fragment_and_ci_routes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"ReaderFragment", b"onOptionsItemSelected", b"startActivityForResult",
                           b"OPEN_DOCUMENT", b"OPENABLE", b"onActivityResult", b"openInputStream"):
                self.assertIn(symbol, dex)
            self.assertNotIn(doc.DATA, dex)
        for arm in (True, False):
            argv = ["folio", "--out", "target/folio"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-folio")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Folio.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.folio.apk")
        argv, frames, events = phone_apk_ci.scenario("folio")
        self.assertEqual(argv, ["qemu-apk-folio.py"])
        self.assertEqual(frames, ("opened", "cancelled-menu", "cancelled-picker", "cancelled-confirm",
                                 "cancelled", "document-menu", "document-picker", "document-confirm",
                                 "document", "cleared"))
        self.assertEqual(events, ((2, 2), (28, 36), (11, 14), (4, 8), (11, 14), (31, 47), (4, 4)))

    def test_rows_and_restoration(self):
        initial = flow.visible(sample(111), "main", flow.initial, {})
        self.assertIsNotNone(initial)
        menu = flow.visible(sample(73, True), "menu", "Read text", initial)
        self.assertIsNotNone(menu)
        previous = initial | menu
        self.assertIsNotNone(flow.visible(sample(85), "main", "Cancelled", previous))
        self.assertIsNotNone(flow.visible(sample(141), "main", doc.DATA.decode(), previous))
        self.assertIsNone(flow.visible(sample(73, True, True), "menu", "Read text", previous))
        self.assertIsNone(flow.visible(sample(85), "main", doc.DATA.decode(), previous))
        self.assertIsNone(flow.visible(sample(113), "main", flow.initial, previous))
        self.assertIsNotNone(flow.visible(sample(111), "main", flow.initial, previous))

    def test_confirmations_cannot_publish_a_result_early(self):
        # Exercise the actual runner's checkpoint order with one injected error.
        def protocol(fault):
            expected = case["APK"].read_bytes()
            disk = {flow.source: expected, doc.FILE: doc.DATA}
            records = ["UEFI entry reached", "android offloaded to AP worker"]
            gestures = []

            def tap(phone, x, y, _):
                gestures.append((x, y))

            def frame(name, ready):
                group = dict(flow.steps).get(name, ())
                if name == "document-confirm":
                    if fault == "early":
                        group = ((31, 47),)
                    if fault == "write":
                        disk[doc.FILE] += b"!"
                for calls, steps in group:
                    records.append(f"native: Android ring3 pid={len(records)} code=128 "
                                   f"calls={calls} steps={steps} elapsed_ms=0")
                status = {"opened": 111, "cancelled": 85, "document": 141, "cleared": 111}
                image = sample(status.get(name, 73), name.endswith("-menu"))
                self.assertTrue(ready(image), name)
                return image

            with tempfile.TemporaryDirectory() as folder, redirect_stdout(StringIO()), \
                    patch.object(trace, "tap", tap), patch.object(trace, "fraction", return_value=1), \
                    patch.dict(trace.android, review=lambda *_: b"", contrast=lambda *_: 180), \
                    patch.dict(doc.content, choices=lambda _: [], primary=lambda *_: True,
                               bands=lambda *_: [640]):
                phone = SimpleNamespace(log=Mock(), out=Path(folder), frame=frame)
                phone.log.read_text.side_effect = lambda **_: "\n".join(records)
                flow.exercise(phone, disk.get, lambda: disk.update({flow.saved: expected}), expected, arm=False)
            self.assertEqual(gestures, [(340, 944), (340, 944), (405, 144), (405, 203), (196, 277),
                                        (126, 640), (405, 144), (405, 203), (196, 277), (352, 640),
                                        (405, 215)])

        protocol(None)
        for fault in ("early", "write"):
            with self.assertRaises(RuntimeError):
                protocol(fault)
