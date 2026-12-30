"""Unit checks of display predicates and the guest protocol. No APK code runs here."""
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

from test_qemu_apk_defaults import review_card
from test_qemu_apk_members import log

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-margin.py")))
trace = case["trace"]


def sample(screen, *, height=48, title=167, missing=0, offset=0):
    # Geometry sentinels for the predicate only. Never saved as device output.
    pixels = bytearray(480 * 1040 * 3)
    top = 524 - (214 + height) // 2
    for y in range(top, top + 214 + height):
        pixels[3 * (480 * y + 25):3 * (480 * y + 455)] = bytes([245] * 430 * 3)
    rows = [(43, 476, 52), (75, 526, 70), (43, 576, 62), (43, 620, 68)]
    for left, y, width in rows:
        if y == missing:
            continue
        y += (height - 48) // 2
        for row in range(y - 6, y + 6):
            for x in range(left + offset, left + width + offset, 2):
                pixels[3 * (480 * row + x) + 1] = 33
    for row in range(82, 96):
        for x in range(65 + offset, 65 + title + offset, 2):
            pixels[3 * (480 * row + x) + 1] = 250
    if screen == "on":
        for row in range(518, 534):
            for x in range(51, 67):
                pixels[3 * (480 * row + x):3 * (480 * row + x + 1)] = bytes((7, 95, 202))
    return pixels


class MarginTests(unittest.TestCase):
    def test_apk_and_guest_target(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"PreferenceFragment;", b"addPreferencesFromResource", b"onViewCreated",
                           b"TypedValue;", b"resourceId", b"getTheme", b"resolveAttribute",
                           b"getDimensionPixelSize", b"setPadding", b"onResume", b"setTitle",
                           b"Reading preferences"):
                self.assertIn(symbol, dex)
            self.assertIn("res/xml/settings.xml", package.namelist())
        for arm in (False, True):
            argv = ["margin", "--out", "target/margin"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-margin")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Margin.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.margin.apk")
        self.assertEqual(case["START"], ((2, 2), (41, 50)))
        self.assertEqual([row[0] for row in case["STEPS"]],
                         ["opened", "wrapped", "reopened", "unwrapped", "after-change"])

    def test_reject_clipped_inset_wrong_title_and_stale_rows(self):
        check = case["visible"]
        valid = sample("off")
        previous = check(valid, "off", case["TITLE"], {})
        self.assertEqual(len(previous), 5)
        for changed in [valid[:-1], sample("on"), sample("off", height=40),
                        sample("off", height=0), sample("off", height=56),
                        sample("off", title=54), sample("off", offset=1),
                        *(sample("off", missing=y) for y in [476, 526, 576, 620])]:
            self.assertIsNone(check(changed, "off", case["TITLE"], previous))

    def test_private_record_needs_actual_package_digest_store_and_key(self):
        snapshot, record = case["snapshot"], case["record"]
        expected = (b"ORBPREF\x01\x11dev.orbita.margin" + bytes.fromhex(case["SHA256"])
                    + b"\x01\x1ddev.orbita.margin_preferences\x04wrap\x01\x01")
        self.assertEqual(record(True), expected)
        self.assertEqual(record(False), expected[:-1] + b"\x00")
        for stage in ("review", "installed", "opened"):
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: expected, stage)
        for bad in [None, record(False), expected[:-1], expected + b"!",
                    expected.replace(b"wrap", b"read"), expected.replace(b"margin", b"panels"),
                    expected.replace(bytes.fromhex(case["SHA256"]), bytes(32))]:
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: bad, "reopened")
        with patch("time.sleep"):
            reader = Mock(side_effect=[None, expected])
            self.assertEqual(snapshot(reader, "wrapped")["bytes"], len(expected))
            self.assertEqual(reader.call_count, 2)

    def test_checkbox_selection_and_two_reopens(self):
        source = case["APK"].read_bytes()
        events = ((2, 2), (41, 50)) * 3
        with TemporaryDirectory() as tmp:
            for arm in (False, True):
                phone = Mock(out=Path(tmp))
                disk = {case["SOURCE"]: source}
                counts = [0]
                phone.log.read_text.side_effect = lambda **_: log(arm, events[:counts[0]])

                def frame(name, ready):
                    if name == "installed":
                        disk[case["SAVED"]] = source
                    if name == "installed" or name.endswith("-review"):
                        card = review_card(name == "installed" and arm)
                        self.assertTrue(ready(card))
                        self.assertFalse(ready(review_card(remove=False)))
                        return card
                    _, _, screen, status, group = next(row for row in case["STEPS"] if row[0] == name)
                    counts[0] += len(group)
                    checked = screen == "on"
                    if name != "opened":
                        disk[case["STATE"]] = case["record"](checked)
                    pixels = sample(screen)
                    self.assertTrue(ready(pixels))
                    self.assertFalse(ready(sample("off" if checked else "on")))
                    self.assertFalse(ready(sample(screen, height=40)))
                    return pixels

                phone.frame.side_effect = frame
                with patch.dict(trace.android, review=Mock(return_value=bytes(480 * 1040 * 3))), \
                        patch.object(trace, "tap") as tap, redirect_stdout(io.StringIO()):
                    case["exercise"](phone, disk.get, Mock(), source, arm=arm)
                self.assertEqual([c.args[2] for c in tap.call_args_list],
                                 [944, 944, 526, 90, 194, 944, 526, 90, 194, 944])
                report = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(report["event_count"], len(events))
                states = [s["private_state"] for s in report["steps"]]
                self.assertEqual(states, [None, states[1], states[1], states[3], states[3]])
                self.assertEqual(len({s["sha256"] for s in states if s}), 2)
