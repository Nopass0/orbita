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

import phone_apk_ci
from test_qemu_apk_defaults import review_card
from test_qemu_apk_members import log

case = runpy.run_path(str(Path(__file__).with_name("qemu-apk-panels.py")))
trace = case["trace"]


def sample(screen, status):
    pixels = bytearray(480 * 1040 * 3)
    rows = [(43, 158, 53), (75, 208, 72), (43, 258, 64), (43, 302, 68),
            (43, 346, 65), (57, 398, 66 if status == "Medium" else 45)]
    if screen == "choices":
        rows.extend([(55, 458, 65), (55, 518, 43)])
    for left, center, width in rows:
        for row in range(center - 6, center + 6):
            for x in range(left, left + width, 2):
                pixels[3 * (480 * row + x) + 1] = 252
    if screen in {"on", "choices"}:
        for row in range(200, 216):
            for x in range(51, 67):
                pixels[3 * (480 * row + x) + 2] = 241
    return pixels


class PanelsTests(unittest.TestCase):
    def test_apk_and_guest_target(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as package:
            dex = package.read("classes.dex")
            for symbol in (b"PreferenceFragment;", b"addPreferencesFromResource", b"findPreference",
                           b"PreferenceCategory;", b"removePreference", b"setSummary"):
                self.assertIn(symbol, dex)
            self.assertIn("res/xml/settings.xml", package.namelist())
        for arm in (False, True):
            argv = ["panels", "--out", "target/panels"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["runner"].keywords["arm"], arm)
            self.assertEqual(args.kwargs["seed"], "seed-android-panels")
            self.assertEqual(args.kwargs["source"], "/home/user/Загрузки/Panels.apk")
            self.assertEqual(args.kwargs["saved"], "/home/user/Android/dev.orbita.panels.apk")
        argv, frames, events = phone_apk_ci.scenario("panels")
        self.assertEqual(argv, ["qemu-apk-panels.py"])
        self.assertEqual(frames, ("opened", "wrapped", "choices", "large",
                                  "reopened", "unwrapped", "after-change"))
        self.assertEqual(events, ((2, 2), (31, 38)) * 3)

    def test_only_exact_committed_record_is_accepted(self):
        read, record = case["snapshot"], case["record"]
        store = b"\x1ddev.orbita.panels_preferences"
        checked = record(True, False)
        expected = (b"ORBPREF\x01\x11dev.orbita.panels" + bytes.fromhex(case["SHA256"])
                    + b"\x02" + store + b"\x04font\x02\x05\x00large"
                    + store + b"\x04wrap\x01\x01")
        self.assertEqual(record(True, True), expected)
        self.assertEqual(record(False, True), expected[:-1] + b"\0")
        for stage in ("review", "installed", "opened"):
            with self.assertRaises(RuntimeError):
                read(lambda _: checked, stage)
        for bad in [None, checked, expected[:-1], expected + b"!", expected.replace(b"large", b"Large"),
                    expected.replace(b"wrap", b"read"), expected.replace(bytes.fromhex(case["SHA256"]), bytes(32))]:
            with self.assertRaises(RuntimeError):
                read(lambda _: bad, "reopened")
        with patch("time.sleep"):
            reader = Mock(side_effect=[checked, expected])
            self.assertEqual(read(reader, "large")["bytes"], len(expected))
            self.assertEqual(reader.call_count, 2)

    def test_checkbox_selection_and_two_reopens(self):
        source = case["APK"].read_bytes()
        _, _, events = phone_apk_ci.scenario("panels")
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
                    checked = screen in {"choices", "on"}
                    if name != "opened":
                        disk[case["STATE"]] = case["record"](checked, status == "Large")
                    pixels = sample(screen, status)
                    self.assertTrue(ready(pixels))
                    self.assertFalse(ready(sample("off" if checked else "on", status)))
                    self.assertFalse(ready(sample(screen, "Medium" if status == "Large" else "Large")))
                    if screen == "choices":
                        self.assertFalse(ready(sample("on", status)))
                    return pixels

                phone.frame.side_effect = frame
                with patch.dict(trace.android, review=Mock(return_value=bytes(480 * 1040 * 3))), \
                        patch.object(trace, "tap") as tap, redirect_stdout(io.StringIO()):
                    case["exercise"](phone, disk.get, Mock(), source, arm=arm)
                self.assertEqual([c.args[2] for c in tap.call_args_list],
                                 [944, 944, 208, 398, 518, 90, 194, 944, 208, 90, 194, 944])
                report = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(report["event_count"], len(events))
                states = [s["private_state"] for s in report["steps"]]
                self.assertEqual(states, [None, states[1], states[1], states[3],
                                          states[3], states[5], states[5]])
                self.assertEqual(len({s["sha256"] for s in states if s}), 3)
