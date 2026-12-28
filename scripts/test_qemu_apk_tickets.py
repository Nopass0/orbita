"""Check input and assertion logic for the signed ticket fixture on the host."""
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    tickets = runpy.run_path(str(HERE / "qemu-apk-tickets.py"))
finally:
    sys.path.pop(0)

EVENTS = ((8, 9), (34, 35), (12, 16), (8, 14), (5, 7), (10, 15), (12, 16))
READY = "ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"


def serial(arm, records):
    lines = [READY] if arm else ["UEFI entry reached", "android offloaded to AP worker"]
    for pid, (calls, steps) in enumerate(records, 31):
        info = f"code=472 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + info if arm else
                     f"native: Android ring3 pid={pid} {info} elapsed_ms=1")
    return "\n".join(lines)


def regions_frame(number, paused=False, blank=False):
    # Synthetic strokes for the region detector only. No screenshot files.
    data = bytearray(480 * 1040 * 3)
    if not blank:
        for left, top, width in [(37, 451, 9), (55 + 10 * number, 451, 6),
                                 (192, 505, 60), (221 if paused else 181, 570, 23)]:
            for y in range(top, top + 10):
                at = 3 * (480 * y + left)
                data[at:at + width * 3] = b"\xe8" * (width * 3)
    return data


class TicketsTests(unittest.TestCase):
    def test_exact_approval_and_activity_record_counts(self):
        check = tickets["audit"]
        for arm in (True, False):
            for n in range(6):
                with redirect_stdout(io.StringIO()):
                    rows = check(serial(arm, EVENTS[:2+n]), arm, n)
                self.assertEqual([r[1:] for r in rows], list(EVENTS[:2+n]))
            invalid = [
                serial(arm, EVENTS[:-1]),
                serial(arm, EVENTS + EVENTS[-1:]),
                serial(arm, EVENTS[:4] + (EVENTS[2],) + EVENTS[5:]),
                serial(arm, EVENTS).replace("code=472", "code=480", 1),
                serial(arm, EVENTS).replace("calls=8", "calls=0", 1),
                serial(arm, EVENTS).split("\n", 1)[1],
            ]
            for text in invalid:
                with self.assertRaises((ValueError, RuntimeError)), redirect_stdout(io.StringIO()):
                    check(text, arm, 5)

    def test_frozen_wrong_or_unrelated_pixels_cannot_pass_as_a_new_number(self):
        first = regions_frame(0)
        opened = tickets["regions"](first)
        self.assertIsNotNone(opened)
        changed = [opened[0], tickets["regions"](regions_frame(1))[0]]
        paused = tickets["regions"](regions_frame(1, True))[2]
        match = tickets["matches"]
        for frame in [first, regions_frame(1), regions_frame(1, True),
                      regions_frame(2, True), regions_frame(2, blank=True)]:
            self.assertFalse(match(frame, changed, opened, paused, "next", "running"))
        stopped = regions_frame(1, True)
        self.assertTrue(match(stopped, changed, opened, paused, "same", "paused"))
        self.assertFalse(match(regions_frame(2, True), changed, opened, paused, "same", "paused"))
        self.assertFalse(match(regions_frame(1), changed, opened, paused, "same", "paused"))
        cursor = 3 * (480 * 458 + 83)
        stopped[cursor:cursor+3] = b"\x01\x01\x01"
        self.assertFalse(match(stopped, changed, opened, paused, "next", "paused"))
        self.assertTrue(match(regions_frame(2), changed, opened, paused, "next", "running"))
        unrelated = regions_frame(2)
        for y in range(505, 515):
            at = 3 * (y * 480 + 192)
            unrelated[at:at+180] = bytes(180)
        self.assertFalse(match(unrelated, changed, opened, paused, "next", "running"))

    def test_selects_the_tickets_image_and_seed_only(self):
        for arm in (True, False):
            check = Mock()
            args = ["tickets", "--out", "target/test"]
            if arm:
                args.extend(["--arm", "--cpus", "2"])
            with patch.dict(tickets["release"], check=check), patch.object(sys, "argv", args):
                tickets["main"]()
            check.assert_called_once()
            parsed, _, apk = check.call_args.args
            options = check.call_args.kwargs
            self.assertEqual(parsed.arm, arm)
            self.assertEqual(apk.name, "Tickets.apk")
            self.assertEqual(options["source"], "/home/user/Загрузки/Tickets.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.atomic.apk")
            self.assertEqual(options["seed"], "seed-android-tickets")
            self.assertEqual(options["name"], "android_tickets")
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            with ZipFile(apk) as package:
                self.assertTrue(package.read("classes.dex").startswith(b"dex\n"))
                self.assertNotIn("classes2.dex", package.namelist())

    def test_each_tap_uses_the_expected_control_and_native_path(self):
        for arm in (True, False):
            with tempfile.TemporaryDirectory() as out:
                phone = Mock()
                phone.out = Path(out)
                expected = b"fixture"
                inputs = []
                states = {
                    "tickets": (0, False), "advance": (1, False),
                    "pause": (1, True), "held": (1, True),
                    "resume": (1, False), "advance-again": (2, False),
                }

                def read(path):
                    if path == tickets["SOURCE"]:
                        return expected
                    self.assertEqual(path, tickets["SAVED"])
                    return expected if inputs else None

                def frame(name, predicate):
                    if name == "installed":
                        image = b"\xf0" * (480 * 1040 * 3)
                    else:
                        image = regions_frame(*states[name])
                    if name == "held":
                        # Until the event appears the old paused frame also matches.
                        last = inputs.pop()
                        self.assertFalse(predicate(image))
                        inputs.append(last)
                    self.assertTrue(predicate(image), name)
                    return image

                phone.tap.side_effect = lambda x, y: inputs.append((x, y))
                phone.frame.side_effect = frame
                phone.log.read_text.side_effect = lambda **_: serial(
                    arm, EVENTS[:len(inputs)] if len(inputs) >= 2 else [])
                wait = Mock()
                review = Mock(return_value=bytes(480 * 1040 * 3))
                with patch.dict(tickets["android"], review=review), redirect_stdout(io.StringIO()):
                    tickets["exercise"](phone, read, wait, expected, arm=arm)
                wait.assert_called_once()
                self.assertEqual(inputs, [(340, 944)] * 2 + [
                    (367, 513), (367, 575), (367, 513), (367, 575), (367, 513)])
                result = json.loads((phone.out / "result.json").read_text())
                self.assertEqual(result["events"], [list(event) for event in EVENTS])
                self.assertEqual(result["frames"], list(states))
                self.assertEqual(result["distinct_numbers"], 3)
                self.assertEqual(result["number_mask_changes"], [120, 0, 0, 0, 120])
                self.assertTrue(result["paused_advance_unchanged"])


if __name__ == "__main__":
    unittest.main()
